//! Reports: showing this account's server's moderators what was said,
//! and the moderators' side of them.
//!
//! A report holds only what its reporter chose: plain text copied out
//! of this device's history, and plain recordings made from what this
//! device played ([`crate::ogg_opus`]). Never a signed message, a
//! signature, a key or a message's own id, so a report proves nothing
//! about who said what. It goes to this account's own server over the
//! connection the device already has.
//!
//! Sending takes two steps, so that nothing is sent that was not read
//! first: [`Command::ReportReview`] makes the report and gives it back
//! in words ([`Event::ReportReview`]), and [`Command::Report`] with the
//! same request sends it.

use heimdall_proto::report::MAX_REPORT_AUDIO;
use heimdall_proto::{
    AdminRequest, ClientMessage, MAX_REPORT_ITEMS, MAX_REPORT_NOTE, MAX_REPORT_TEXT, NewReport,
    Report, ReportAbout, ReportCategory, ReportOutcome, ReportState, ReportedItem, ReportedKind,
    SentReport, Target, is_echo, same_address, split_address,
};
use serde::{Deserialize, Serialize};

use super::{
    Command, Event, MAX_SERVER_TEXT, Mic, Out, ReportForward, Session, Speaker, account, domain_of,
    one_line, target_name,
};
use crate::audio::Codec;
use crate::history::{HistoryItem, ItemKind};

/// Whom or what a report is about, as the person names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportWho {
    /// A person: a contact's name or a full address.
    Person(String),
    /// A channel in this account's lists, by name.
    Channel(String),
}

/// One item of this device's history that goes in a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportPick {
    /// This device's number for the item ([`HistoryItem::id`]).
    pub item: i64,
    /// For a voice message: its recording goes too, if this device has
    /// it. Without it the report says only that there was one, and how
    /// long.
    #[serde(default = "yes")]
    pub audio: bool,
}

fn yes() -> bool {
    true
}

/// A report as the person filled it in. Its `Debug` leaves out the
/// note.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportRequest {
    pub about: ReportWho,
    /// The conversation it happened in, which the items are from.
    #[serde(default)]
    pub conversation: Option<Target>,
    /// What happened. Without one: spam for a person who is not a
    /// contact, harassment or threats otherwise.
    #[serde(default)]
    pub category: Option<ReportCategory>,
    /// What the reporter adds in their own words, or empty.
    #[serde(default)]
    pub note: String,
    /// The items that go with it, from `conversation`: nothing else of
    /// the conversation is sent.
    #[serde(default)]
    pub items: Vec<ReportPick>,
    /// For a report about a channel: its welcome message goes too.
    #[serde(default)]
    pub welcome: bool,
    /// Whether the moderators may pass it on to another server's, and
    /// whether with the reporter's address. Counts only when the person,
    /// the channel or the conversation is on another server.
    #[serde(default)]
    pub forward: ReportForward,
    /// If it is passed on, the note goes with it.
    #[serde(default)]
    pub forward_note: bool,
}

impl std::fmt::Debug for ReportRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReportRequest")
            .field("about", &self.about)
            .field("conversation", &self.conversation)
            .field("category", &self.category)
            .field("note", &self.note.chars().count())
            .field("items", &self.items.len())
            .field("welcome", &self.welcome)
            .field("forward", &self.forward)
            .field("forward_note", &self.forward_note)
            .finish()
    }
}

impl ReportRequest {
    /// A report about `about` with nothing else filled in.
    pub fn about(about: ReportWho, conversation: Option<Target>) -> Self {
        ReportRequest {
            about,
            conversation,
            category: None,
            note: String::new(),
            items: Vec::new(),
            welcome: false,
            forward: ReportForward::default(),
            forward_note: false,
        }
    }
}

/// What a moderator does with a report, named by its number in the list
/// this device was last shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportAct {
    /// Say it in full.
    Show,
    /// Close it, saying what was made of it.
    Resolve(ReportOutcome),
    /// Delete it and what it holds.
    Delete,
    /// Pass it on to the moderators of the other server it concerns.
    Forward,
}

/// What server staff do to an account ([`Command::StaffAccount`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountAct {
    /// Send it a warning from the admins, shown once.
    Warn { text: String },
    /// Keep it from logging in for this many seconds. The person is
    /// told the reason, if there is one.
    Suspend { seconds: u64, reason: String },
    /// End its suspension early.
    Unsuspend,
    /// Keep it out of public channels. The reason is for the record.
    Restrict { reason: String },
    /// Let it into public channels again.
    Unrestrict,
}

/// The items listed for a report that starts from item `chosen` of
/// `shown`, a conversation's history oldest first: the item and up to
/// `before` items before it. Each comes with whether it is ticked at
/// first: the chosen item, and up to 4 earlier ones from the same person
/// within 24 hours. Items of anyone else are listed and not ticked.
pub fn listed_for(shown: &[HistoryItem], chosen: i64, before: usize) -> Vec<(HistoryItem, bool)> {
    const SAME_PERSON: usize = 4;
    const WITHIN: i64 = 24 * 60 * 60;
    let Some(at) = shown.iter().position(|i| i.id == chosen) else {
        return Vec::new();
    };
    let item = &shown[at];
    let start = at.saturating_sub(before);
    let mut earlier = 0;
    let mut listed: Vec<(HistoryItem, bool)> = shown[start..at]
        .iter()
        .rev()
        .filter(|i| !i.from.is_empty())
        .map(|i| {
            let ticked = earlier < SAME_PERSON
                && same_address(&i.from, &item.from)
                && (item.at - i.at).abs() <= WITHIN;
            earlier += usize::from(ticked);
            (i.clone(), ticked)
        })
        .collect();
    listed.reverse();
    listed.push((item.clone(), true));
    listed
}

/// A report made from a request: what goes to the server, and what the
/// person reads first.
pub(super) struct Made {
    pub report: NewReport,
    pub review: String,
}

/// How a recording stands in a report's review.
fn recording_words(audio: Option<&Vec<u8>>, asked: bool, why_not: &str) -> String {
    match audio {
        Some(_) => "recording included".into(),
        None if !asked => "recording left out".into(),
        None => why_not.into(),
    }
}

fn seconds_words(millis: u32) -> String {
    let secs = millis.div_ceil(1000);
    format!("{secs} second{}", if secs == 1 { "" } else { "s" })
}

/// A reported item as a line: "Kim, 10 December 14:03: you will regret
/// it". `name` is how its sender reads.
pub fn item_line(name: &str, item: &ReportedItem, recording: &str) -> String {
    let when = crate::history::when_full(item.at);
    match &item.kind {
        ReportedKind::Text { text } => format!("{name}, {when}: {text}"),
        ReportedKind::Welcome { text } => format!("The channel's welcome message: {text}"),
        ReportedKind::Voice { millis, .. } => {
            format!(
                "{name}, {when}, voice, {}, {recording}",
                seconds_words(*millis)
            )
        }
    }
}

/// "1 item" or "3 items".
pub fn items_words(n: usize) -> String {
    match n {
        1 => "1 item".into(),
        n => format!("{n} items"),
    }
}

/// What a report's review ends with about other servers.
pub fn forward_words(own: &str, other: Option<&str>, forward: ReportForward, note: bool) -> String {
    match (other, forward) {
        (None, _) | (_, ReportForward::No) => "Not passed on to other servers.".into(),
        (Some(other), forward) => format!(
            "{own}'s moderators may pass this on to {other}'s moderators, {} your name and {} your note.",
            if forward == ReportForward::WithName {
                "with"
            } else {
                "without"
            },
            if note { "with" } else { "without" },
        ),
    }
}

/// How a sent report stands, in a word or two.
pub fn state_words(state: ReportState) -> &'static str {
    match state {
        ReportState::Open => "received",
        ReportState::Resolved => "looked at",
        ReportState::Withdrawn => "taken back",
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// What a report is about as its server names it, and the name to
    /// say for it.
    fn report_about(&self, request: &ReportRequest) -> Result<(ReportAbout, String), String> {
        match &request.about {
            ReportWho::Person(who) => {
                let who = who.trim();
                if who.is_empty() {
                    return Err("Say whom you are reporting.".into());
                }
                if is_echo(split_address(who).0) {
                    return Err("Echo cannot be reported.".into());
                }
                let address = self.full_address(who);
                if same_address(&address, &self.address) {
                    return Err("You cannot report yourself.".into());
                }
                let name = self.display(&address);
                Ok((ReportAbout::Person { address }, name))
            }
            ReportWho::Channel(name) => {
                let name = name.trim();
                if name.is_empty() {
                    return Err("Say which channel you are reporting.".into());
                }
                let said = format!("the channel {name}");
                if self.is_private(name) {
                    let room = self
                        .room_of(&Target::Channel(name.to_string()))
                        .ok_or("You are not in that channel.")?;
                    return Ok((ReportAbout::PrivateChannel { room }, said));
                }
                let (local, domain) = split_address(name);
                let address = format!("{local}@{}", domain.unwrap_or(&self.domain));
                Ok((ReportAbout::Channel { address }, said))
            }
        }
    }

    /// The name of what a report is about, for telling its reporter of
    /// it later.
    fn about_said(&self, about: &ReportAbout) -> String {
        match about {
            ReportAbout::Person { address } => self.display(address),
            ReportAbout::Channel { address } => {
                let (local, domain) = split_address(address);
                match domain.filter(|d| !d.eq_ignore_ascii_case(&self.domain)) {
                    Some(_) => format!("the channel {address}"),
                    None => format!("the channel {local}"),
                }
            }
            ReportAbout::PrivateChannel { room } => match self.rooms.get(room) {
                Some(r) => format!("the channel {}", target_name(&r.conversation)),
                None => "an invite-only channel".into(),
            },
        }
    }

    /// Makes the report a request asks for, or says what is wrong with
    /// the request. `id` is the report's id.
    pub(super) fn make_report(
        &mut self,
        request: &ReportRequest,
        id: String,
    ) -> Result<Made, String> {
        let (about, about_said) = self.report_about(request)?;
        let note = request.note.trim().to_string();
        if note.chars().count() > MAX_REPORT_NOTE {
            return Err("The note is too long: at most 1,000 characters.".into());
        }
        if request.items.len() > MAX_REPORT_ITEMS {
            return Err("A report holds at most 50 items.".into());
        }
        let own = self.domain.clone();
        let room = match &request.conversation {
            Some(target) => Some(
                self.room_of(target)
                    .ok_or("That conversation is not in your lists.")?,
            ),
            None => match &about {
                ReportAbout::PrivateChannel { room } => Some(room.clone()),
                ReportAbout::Channel { .. } => match &request.about {
                    ReportWho::Channel(name) => self.room_of(&Target::Channel(name.clone())),
                    ReportWho::Person(_) => None,
                },
                ReportAbout::Person { .. } => None,
            },
        };
        if !request.items.is_empty() && room.is_none() {
            return Err("Say which conversation the items are from.".into());
        }
        // The server that hosts the conversation, if another.
        let hub = room
            .as_ref()
            .and_then(|id| self.rooms.get(id))
            .and_then(|r| r.hub.clone());
        let other = about
            .domain()
            .map(str::to_ascii_lowercase)
            .filter(|d| !d.eq_ignore_ascii_case(&own))
            .or_else(|| hub.clone());
        // Nothing is passed on when nothing is on another server.
        let forward = match other {
            Some(_) => request.forward,
            None => ReportForward::No,
        };
        let category = request.category.unwrap_or_else(|| match &about {
            ReportAbout::Person { address }
                if !self
                    .vault
                    .contacts
                    .iter()
                    .any(|c| same_address(&self.contact_address(&c.name), address)) =>
            {
                ReportCategory::Spam
            }
            _ => ReportCategory::Harassment,
        });

        let mut items = Vec::new();
        let mut lines = Vec::new();
        let mut audio_bytes = 0;
        if request.welcome
            && let Some(id) = &room
            && let Some(text) = self.welcome_text(id)
        {
            let item = ReportedItem {
                seq: None,
                from: match &about {
                    ReportAbout::Channel { address } => address.clone(),
                    _ => "The channel".into(),
                },
                at: super::unix_now() as i64,
                kind: ReportedKind::Welcome {
                    text: crate::history::cut(&text, MAX_REPORT_TEXT).to_string(),
                },
            };
            lines.push(item_line("", &item, ""));
            items.push(item);
        }
        let mut seen = std::collections::HashSet::new();
        for pick in request.items.iter().filter(|p| seen.insert(p.item)) {
            let kept = self.history.item(pick.item).ok().flatten();
            let Some(kept) = kept.filter(|i| Some(&i.room) == room.as_ref() && !i.from.is_empty())
            else {
                return Err("An item you chose is no longer in this device's history.".into());
            };
            let kept = self.named(kept);
            let from = if kept.own {
                self.address.clone()
            } else {
                self.full_address(&kept.from)
            };
            let mut recording = String::new();
            let kind = match &kept.kind {
                ItemKind::Text { text } => ReportedKind::Text {
                    text: crate::history::cut(text, MAX_REPORT_TEXT).to_string(),
                },
                ItemKind::Voice { millis, .. } => {
                    let mut why_not = "recording not on this device";
                    let audio = if !pick.audio {
                        None
                    } else if self.history.codec(kept.id) != Codec::Opus {
                        why_not = "recording cannot be included at its sound quality";
                        None
                    } else {
                        self.history
                            .frames(kept.id)
                            .ok()
                            .flatten()
                            .and_then(|frames| crate::ogg_opus::file(&frames))
                    };
                    audio_bytes += audio.as_ref().map_or(0, Vec::len);
                    recording = recording_words(audio.as_ref(), pick.audio, why_not);
                    ReportedKind::Voice {
                        millis: *millis,
                        audio,
                        kept_audio: 0,
                    }
                }
            };
            let item = ReportedItem {
                seq: (kept.seq > 0).then_some(kept.seq),
                from,
                at: kept.at,
                kind,
            };
            lines.push(item_line(&kept.name, &item, &recording));
            items.push(item);
        }
        if audio_bytes > MAX_REPORT_AUDIO {
            return Err(format!(
                "The recordings are too large for one report: {} kilobytes, and at most {} fit. Leave a recording out.",
                audio_bytes.div_ceil(1024),
                MAX_REPORT_AUDIO / 1024
            ));
        }
        let report = NewReport {
            id,
            about,
            category,
            note,
            items,
            room,
            hub,
            forward: forward != ReportForward::No,
            forward_with_name: forward == ReportForward::WithName,
            forward_note: forward != ReportForward::No && request.forward_note,
        };
        report.check()?;

        let mut review = vec![
            format!("To: the moderators of {own}"),
            format!("From: you, {}", self.address),
            format!(
                "About: {}",
                match &report.about {
                    ReportAbout::PrivateChannel { .. } => about_said.clone(),
                    about => about.name().to_string(),
                }
            ),
            format!("What happened: {}", category.label()),
        ];
        match &request.conversation {
            Some(Target::Contact(name)) => {
                review.push(format!("In: your conversation with {name}"));
            }
            Some(Target::Channel(name)) => review.push(format!("In: the channel {name}")),
            None => {}
        }
        match lines.len() {
            0 => review.push("No items.".into()),
            n => {
                review.push(format!("{}:", items_words(n)));
                review.extend(lines);
            }
        }
        if !report.note.is_empty() {
            review.push(format!("Your note: {}", report.note));
        }
        review.push(forward_words(
            &own,
            other.as_deref(),
            forward,
            report.forward_note,
        ));
        Ok(Made {
            report,
            review: review.join("\n"),
        })
    }

    /// [`Command::ReportReview`]: the report in words, to read before it
    /// is sent.
    pub(super) fn review_report(&mut self, request: ReportRequest) {
        // The id is made when the report is sent: this one only stands
        // in, so that the report is checked whole.
        match self.make_report(&request, new_report_id()) {
            Ok(made) => self.emit(Event::ReportReview {
                request,
                text: made.review,
            }),
            Err(problem) => self.say(problem),
        }
    }

    /// [`Command::Report`]: sends the report.
    pub(super) fn send_report(&mut self, request: ReportRequest) -> Vec<Out> {
        match self.make_report(&request, new_report_id()) {
            Ok(made) => {
                let about = self.about_said(&made.report.about);
                self.reports_out.insert(made.report.id.clone(), about);
                vec![account(ClientMessage::Report {
                    report: made.report,
                })]
            }
            Err(problem) => {
                self.say(format!("The report was not sent: {problem}"));
                Vec::new()
            }
        }
    }

    /// The server keeps a report this device sent: by itself, or
    /// `added` to the open report this account sent about the same
    /// person or channel within the last day.
    pub(super) fn report_sent(&mut self, id: &str, added: bool) {
        let about = self.reports_out.remove(id);
        let own = self.domain.clone();
        self.say(report_sent_words(&own, about.as_deref(), added));
    }

    /// The moderators looked at a report this account sent.
    pub(super) fn report_reviewed(&mut self, about: &ReportAbout) {
        let about = one_line(&self.about_said(about), MAX_SERVER_TEXT);
        let own = self.domain.clone();
        self.say(format!(
            "{own}'s moderators have looked at your report about {about}."
        ));
    }

    /// The reports this account sent, as its server lists them.
    pub(super) fn sent_reports(&mut self, reports: Vec<SentReport>) {
        self.sent_reports = reports.iter().map(|r| r.id.clone()).collect();
        let own = self.domain.clone();
        let lines = reports
            .iter()
            .enumerate()
            .map(|(n, r)| {
                format!(
                    "{}. To {own}, about {}, {}, {}",
                    n + 1,
                    one_line(&self.about_said(&r.about), MAX_SERVER_TEXT),
                    crate::history::when_full(r.at),
                    state_words(r.state)
                )
            })
            .collect();
        self.emit(Event::SentReports { reports, lines });
    }

    /// [`Command::WithdrawReport`]: takes back report `number` of the
    /// list last shown.
    pub(super) fn withdraw_report(&mut self, number: usize) -> Vec<Out> {
        match number.checked_sub(1).and_then(|n| self.sent_reports.get(n)) {
            Some(id) => vec![account(ClientMessage::ReportWithdraw { id: id.clone() })],
            None => {
                self.say(format!(
                    "There is no report {number} in the list of reports you sent. Type account reports for the list."
                ));
                Vec::new()
            }
        }
    }

    /// A report this account sent is taken back.
    pub(super) fn report_withdrawn(&mut self) {
        let own = self.domain.clone();
        self.say(format!(
            "Report taken back. What it held is deleted from {own}."
        ));
    }

    /// The reports waiting for this server's moderators, made safe to
    /// show, each with a number that stays its own while the app runs.
    pub(super) fn staff_reports(&mut self, reports: Vec<Report>) -> (Vec<Report>, Vec<u32>) {
        // Reports come from anyone, about anyone: each part on one
        // line, so none can pass as another line in a terminal.
        let line = |text: &str| one_line(text, MAX_SERVER_TEXT);
        let reports: Vec<Report> = reports
            .into_iter()
            .map(|r| Report {
                id: line(&r.id),
                from: line(&r.from),
                about: match r.about {
                    ReportAbout::Person { address } => ReportAbout::Person {
                        address: line(&address),
                    },
                    ReportAbout::Channel { address } => ReportAbout::Channel {
                        address: line(&address),
                    },
                    ReportAbout::PrivateChannel { room } => {
                        ReportAbout::PrivateChannel { room: line(&room) }
                    }
                },
                note: one_line(&r.note, MAX_REPORT_NOTE),
                items: r
                    .items
                    .into_iter()
                    .map(|i| ReportedItem {
                        from: line(&i.from),
                        kind: match i.kind {
                            ReportedKind::Text { text } => ReportedKind::Text {
                                text: one_line(&text, MAX_REPORT_TEXT),
                            },
                            ReportedKind::Welcome { text } => ReportedKind::Welcome {
                                text: one_line(&text, MAX_REPORT_TEXT),
                            },
                            voice @ ReportedKind::Voice { .. } => voice,
                        },
                        ..i
                    })
                    // A staff member's app is sent no recording, and
                    // keeps none.
                    .map(ReportedItem::without_audio)
                    .collect(),
                channel: r.channel.map(|c| line(&c)),
                hub: r.hub.map(|d| line(&d)),
                forwarded_by: r.forwarded_by.map(|d| line(&d)),
                passed_to: r.passed_to.map(|d| line(&d)),
                ..r
            })
            .collect();
        let numbers = reports
            .iter()
            .map(|r| {
                let at = match self.report_numbers.iter().position(|id| *id == r.id) {
                    Some(at) => at,
                    None => {
                        self.report_numbers.push(r.id.clone());
                        self.report_numbers.len() - 1
                    }
                };
                at as u32 + 1
            })
            .collect();
        self.staff_reports = reports.clone();
        (reports, numbers)
    }

    /// What the server said, with each report's id replaced by the
    /// number this device gave it: the server names a report by its id,
    /// which is long and says nothing when read out.
    pub(super) fn with_report_numbers(&self, said: String) -> String {
        self.report_numbers
            .iter()
            .enumerate()
            .fold(said, |said, (at, id)| {
                if said.contains(id.as_str()) {
                    said.replace(id.as_str(), &(at + 1).to_string())
                } else {
                    said
                }
            })
    }

    /// [`Command::StaffReport`]: reads, resolves, deletes or passes on
    /// the report this device numbered `number`.
    pub(super) fn staff_report(&mut self, number: u32, act: ReportAct) -> Vec<Out> {
        let id = (number as usize)
            .checked_sub(1)
            .and_then(|n| self.report_numbers.get(n))
            .cloned();
        let report = id.and_then(|id| self.staff_reports.iter().find(|r| r.id == id).cloned());
        let Some(report) = report else {
            self.say(format!(
                "There is no report {number} waiting. Type server reports for the list."
            ));
            return Vec::new();
        };
        let admin = |request| vec![account(ClientMessage::Admin(request))];
        match act {
            ReportAct::Show => {
                let own = domain_of(&self.address).unwrap_or_default();
                for line in crate::commands::report_in_full(&report, number, &own) {
                    self.say(line);
                }
                Vec::new()
            }
            ReportAct::Resolve(outcome) => admin(AdminRequest::ResolveReport {
                id: report.id,
                outcome,
            }),
            ReportAct::Delete => admin(AdminRequest::DeleteReport { id: report.id }),
            ReportAct::Forward => admin(AdminRequest::ForwardReport { id: report.id }),
        }
    }

    /// [`Command::StaffAccount`]: warns or suspends an account, keeps it
    /// out of public channels, or undoes that. The server says what
    /// came of it.
    pub(super) fn staff_account(&mut self, who: &str, act: AccountAct) -> Vec<Out> {
        let who = who.trim();
        let (name, report) = match who.strip_prefix('#') {
            Some(number) => {
                let report = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|n| self.report_numbers.get(n))
                    .and_then(|id| self.staff_reports.iter().find(|r| &r.id == id));
                let Some(report) = report else {
                    self.say(format!(
                        "There is no report {number} waiting. Type server reports for the list."
                    ));
                    return Vec::new();
                };
                let ReportAbout::Person { address } = &report.about else {
                    self.say(format!("Report {number} is about a channel, not a person."));
                    return Vec::new();
                };
                (address.clone(), Some(report.id.clone()))
            }
            None => (who.to_string(), None),
        };
        if name.is_empty() {
            self.say("Say which account.");
            return Vec::new();
        }
        let request = match act {
            AccountAct::Warn { text } => AdminRequest::Warn { name, text, report },
            AccountAct::Suspend { seconds, reason } => AdminRequest::Suspend {
                name,
                seconds,
                reason,
                report,
            },
            AccountAct::Unsuspend => AdminRequest::Unsuspend { name },
            AccountAct::Restrict { reason } => AdminRequest::Restrict {
                name,
                reason,
                report,
            },
            AccountAct::Unrestrict => AdminRequest::Unrestrict { name },
        };
        vec![account(ClientMessage::Admin(request))]
    }
}

/// What is said when the server `own` has a report: that it was sent,
/// or `added` to the earlier one about `about`.
fn report_sent_words(own: &str, about: Option<&str>, added: bool) -> String {
    match (added, about) {
        (true, Some(about)) => format!(
            "Added to your earlier report about {}.",
            one_line(about, MAX_SERVER_TEXT)
        ),
        (true, None) => "Added to your earlier report.".into(),
        (false, _) => format!("Report sent to {own}'s moderators."),
    }
}

/// An id for a new report: a UUID of version 7, as the server asks.
fn new_report_id() -> String {
    uuid::Uuid::now_v7().as_hyphenated().to_string()
}

impl Command {
    /// Whether it sends or reads a report: for an app that asks before a
    /// report goes.
    pub fn is_report(&self) -> bool {
        matches!(self, Command::Report(_) | Command::ReportReview(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i64, from: &str, at: i64) -> HistoryItem {
        HistoryItem {
            id,
            room: "r".into(),
            seq: id as u64,
            uid: format!("u{id}"),
            at,
            from: from.into(),
            name: from.into(),
            own: false,
            kind: ItemKind::Text {
                text: format!("text {id}"),
            },
            reply: None,
            reactions: Vec::new(),
            unsent: None,
            spoken: None,
        }
    }

    #[test]
    fn a_report_is_said_to_be_sent_or_added_to_an_earlier_one() {
        assert_eq!(
            report_sent_words("example.org", Some("Kim"), false),
            "Report sent to example.org's moderators."
        );
        assert_eq!(
            report_sent_words("example.org", Some("the channel Lobby"), true),
            "Added to your earlier report about the channel Lobby."
        );
        // Sent by another of this account's sessions: nothing is known
        // of it here.
        assert_eq!(
            report_sent_words("example.org", None, true),
            "Added to your earlier report."
        );
        // A name is said on one line, whatever it holds.
        assert_eq!(
            report_sent_words("example.org", Some("Kim\nReport sent"), true),
            "Added to your earlier report about Kim Report sent."
        );
    }

    #[test]
    fn a_report_from_an_item_ticks_it_and_a_few_earlier_ones_of_its_sender() {
        let day = 24 * 60 * 60;
        let shown = vec![
            item(1, "kim@example.org", 100),
            item(2, "kim@example.org", 2 * day),
            item(3, "kim@example.org", 2 * day + 10),
            item(4, "sam@example.org", 2 * day + 20),
            item(5, "Kim@example.org", 2 * day + 30),
            item(6, "kim@example.org", 2 * day + 40),
            item(7, "kim@example.org", 2 * day + 50),
            item(8, "kim@example.org", 2 * day + 60),
            item(9, "kim@example.org", 2 * day + 70),
        ];
        let ticked = |chosen, before| -> Vec<(i64, bool)> {
            listed_for(&shown, chosen, before)
                .into_iter()
                .map(|(i, t)| (i.id, t))
                .collect()
        };
        // The item itself, the four before it from the same person, and
        // nobody else's.
        assert_eq!(
            ticked(9, 10),
            [
                (1, false),
                (2, false),
                (3, false),
                (4, false),
                (5, true),
                (6, true),
                (7, true),
                (8, true),
                (9, true)
            ]
        );
        // Nothing from more than a day before.
        assert_eq!(ticked(3, 10), [(1, false), (2, true), (3, true)]);
        // Only as many as are listed.
        assert_eq!(ticked(9, 2), [(7, true), (8, true), (9, true)]);
        assert!(ticked(42, 10).is_empty());
    }

    #[test]
    fn a_review_says_where_a_report_may_go() {
        let own = "example.org";
        assert_eq!(
            forward_words(own, None, ReportForward::Allowed, true),
            "Not passed on to other servers."
        );
        assert_eq!(
            forward_words(own, Some("example.net"), ReportForward::No, false),
            "Not passed on to other servers."
        );
        assert_eq!(
            forward_words(own, Some("example.net"), ReportForward::Allowed, false),
            "example.org's moderators may pass this on to example.net's moderators, without your name and without your note."
        );
        assert_eq!(
            forward_words(own, Some("example.net"), ReportForward::WithName, true),
            "example.org's moderators may pass this on to example.net's moderators, with your name and with your note."
        );
    }

    #[test]
    fn a_request_is_logged_without_its_note() {
        let mut request = ReportRequest::about(ReportWho::Person("Kim".into()), None);
        request.note = "something private".into();
        let logged = format!("{request:?}");
        assert!(!logged.contains("private"), "{logged}");
        assert!(logged.contains("note: 17"), "{logged}");
    }
}
