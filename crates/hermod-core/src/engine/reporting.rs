//! Reports: showing this account's server's admins what was said,
//! and the admins' side of them.
//!
//! A report holds only what its reporter chose: plain text copied out
//! of this device's history, and plain recordings made from what this
//! device played ([`crate::ogg_opus`]). Never a signed message, a
//! signature, a key or a message's own id, so a report proves nothing
//! about who said what. It goes to this account's own server over the
//! connection the device already has.
//!
//! A report about someone in a channel can also go to the channel's
//! staff ([`hermod_proto::report::ChannelReport`]): the same words,
//! without recordings, sealed to each staff member's inbox key like an
//! invitation. It is not signed, and names its reporter only if they
//! chose that. A staff member's device keeps it in its history store.
//!
//! Sending takes two steps, so that nothing is sent that was not read
//! first: [`Command::ReportReview`] makes the report and gives it back
//! in words ([`Event::ReportReview`]), and [`Command::Report`] with the
//! same request sends it, exactly as it was read. A request that was
//! not read is reviewed first, and not sent.

use hermod_proto::moderation::Admin;
use hermod_proto::report::{CHANNEL_REPORT, ChannelReport, MAX_CHANNEL_REPORT, MAX_REPORT_AUDIO};
use hermod_proto::{
    AdminRequest, CaseDetail, CaseSubject, CaseSummary, ClientMessage, MAX_REPORT_ITEMS,
    MAX_REPORT_NOTE, MAX_REPORT_TEXT, NewReport, ReportAbout, ReportCategory, ReportOutcome,
    ReportState, ReportedItem, ReportedKind, SentReport, Target, is_echo, same_address,
    split_address,
};
use serde::{Deserialize, Serialize};

use super::{
    Event, MAX_SERVER_TEXT, Mic, Out, ReportForward, ServerChannelAction, Session, Speaker,
    account, one_line, room, target_name,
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
    #[serde(default = "crate::yes")]
    pub audio: bool,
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
    /// Whether the admins may pass it on to another server's, and
    /// whether with the reporter's address. Counts only when the person,
    /// the channel or the conversation is on another server.
    #[serde(default)]
    pub forward: ReportForward,
    /// If it is passed on, the note goes with it.
    #[serde(default)]
    pub forward_note: bool,
    /// For a report about someone in a channel: it also goes to the
    /// channel's staff, as words without recordings.
    #[serde(default)]
    pub channel_staff: bool,
    /// The channel's staff are told who sent it.
    #[serde(default)]
    pub channel_staff_named: bool,
    /// For a report about a person: block them too, once it is sent.
    #[serde(default)]
    pub block: bool,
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
            .field("channel_staff", &self.channel_staff)
            .field("channel_staff_named", &self.channel_staff_named)
            .field("block", &self.block)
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
            channel_staff: false,
            channel_staff_named: false,
            block: false,
        }
    }
}

/// What to do with the reports that were not sent, which this device
/// keeps as drafts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportDraftAct {
    /// List them ([`Event::ReportDrafts`]).
    List,
    /// Make the report of draft N again and give it back in words
    /// ([`Event::ReportReview`]), to read before it is sent.
    Review(i64),
    /// Delete draft N from this device.
    Delete(i64),
}

/// A report that was not sent, as this device shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportDraftShown {
    /// This device's number for it.
    pub number: i64,
    /// When it was last tried.
    pub at: i64,
    /// One line that says what it is.
    pub line: String,
    /// Why it was not sent.
    pub reason: String,
    /// The report as it was filled in. [`Command::Report`] with it sends
    /// it again.
    pub request: ReportRequest,
}

/// A report that was not sent, as this device keeps it.
#[derive(Clone, Serialize, Deserialize)]
struct Draft {
    request: ReportRequest,
    /// What it is about, as it is said.
    about: String,
    /// What it is about as its server names it: one draft is kept for
    /// each.
    subject: String,
    /// Why it was not sent. Empty while the server has not answered.
    reason: String,
}

/// Said of a draft whose report the server never answered.
const NO_ANSWER: &str = "The connection to your server closed before it answered.";

/// What follows the reason a report was not sent.
const KEPT_AS_DRAFT: &str = "It is kept as a draft; Report again to send it.";

/// `reason` as a sentence that others can follow: it ends in a period,
/// a question mark or an exclamation mark.
fn sentence(reason: &str) -> String {
    let reason = reason.trim();
    match reason.chars().last() {
        Some('.' | '?' | '!') => reason.to_string(),
        _ => format!("{reason}."),
    }
}

/// One line for a draft: "Draft 3, 12 December 14:02: Spam. About Kim.
/// 2 items, with a note. Not sent: REASON"
fn draft_line(number: i64, at: i64, draft: &Draft) -> String {
    let request = &draft.request;
    format!(
        "Draft {number}, {}: {}About {}. {}{}. Not sent: {}",
        crate::history::when_full(at),
        match request.category {
            Some(category) => format!("{}. ", category.label()),
            None => String::new(),
        },
        draft.about,
        match request.items.len() {
            0 => "No items".to_string(),
            n => items_words(n),
        },
        if request.note.trim().is_empty() {
            ""
        } else {
            ", with a note"
        },
        if draft.reason.is_empty() {
            "your server has not answered yet."
        } else {
            &draft.reason
        },
    )
}

/// What a channel's staff do with the reports sent to them
/// ([`Command::ChannelReports`]). A report is named by the number this
/// device gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelReportAct {
    /// List them ([`Event::ChannelReports`]).
    List,
    /// Say one in full.
    Show(i64),
    /// Delete one from this device.
    Delete(i64),
}

/// A report sent to a channel's staff, as this device shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelReportShown {
    /// This device's number for it.
    pub number: i64,
    /// One line for a list.
    pub line: String,
    /// The whole report, a part on each line.
    pub text: String,
}

/// A copy of a report on its way to one of a channel's staff, until
/// their keys are known.
pub(super) struct StaffNote {
    pub report: ChannelReport,
    pub channel: String,
    /// Their address, as the directory is asked for it.
    pub to: String,
    /// Their identity key on the channel's staff list: the note is
    /// sealed only to keys that key signed.
    pub key: Vec<u8>,
}

/// What goes besides a report, once the server says that it has the
/// report: the copy for a channel's staff, and whom to block.
pub(super) struct After {
    pub staff: Option<StaffCopy>,
    pub block: Option<String>,
}

/// The copy of a report that goes to a channel's staff, and to whom.
pub(super) struct StaffCopy {
    pub channel: String,
    pub report: ChannelReport,
    pub to: Vec<Admin>,
}

/// Most reports to channel staff that wait for their channel's state
/// at once. Past it, new ones stay in the inbox.
const HELD_REPORTS: usize = 200;

/// How long nothing more is said about new reports for one channel's
/// staff after one was announced.
const CHANNEL_REPORT_QUIET: std::time::Duration = std::time::Duration::from_secs(30);

/// What a report to a channel's staff ends with when it is read.
pub const CHANNEL_REPORT_CAUTION: &str = "This is what its reporter copied. It is not signed, so it is not proof of what was said or of who sent it.";

/// A report sent to a channel's staff, in words: one line for a list,
/// and the whole of it. `name` gives how an address reads.
pub fn channel_report_words(
    number: i64,
    taken: i64,
    channel: &str,
    report: &ChannelReport,
    name: impl Fn(&str) -> String,
) -> (String, String) {
    // It comes from anyone, about anyone: each part on one line.
    let about = one_line(&report.about, MAX_SERVER_TEXT);
    let from = report
        .from
        .as_deref()
        .map(|from| one_line(from, MAX_SERVER_TEXT));
    let note = one_line(&report.note, MAX_REPORT_NOTE);
    let when = crate::history::when_full(taken);
    let line = format!(
        "Report {number}, {when}: {}. About {about}, from {}. {}{}.",
        report.category.label(),
        match &from {
            Some(from) => format!("someone who gives the address {from}"),
            None => "someone who did not give their name".into(),
        },
        match report.items.len() {
            0 => "No items".into(),
            n => items_words(n),
        },
        if note.is_empty() { "" } else { ", with a note" },
    );
    let mut text = vec![
        format!("Report {number} to the Admins of {channel}, received {when}"),
        match &from {
            Some(from) => format!("From: someone who gives the address {from}"),
            None => "From: someone who did not give their name".into(),
        },
        format!("About: {about}"),
        format!("What happened: {}", report.category.label()),
    ];
    match report.items.len() {
        0 => text.push("No items.".into()),
        n => {
            text.push(format!("{}:", items_words(n)));
            for item in &report.items {
                let item = ReportedItem {
                    from: one_line(&item.from, MAX_SERVER_TEXT),
                    kind: match &item.kind {
                        ReportedKind::Text { text } | ReportedKind::Welcome { text } => {
                            ReportedKind::Text {
                                text: one_line(text, MAX_REPORT_TEXT),
                            }
                        }
                        ReportedKind::Voice { millis, .. } => ReportedKind::Voice {
                            millis: *millis,
                            audio: None,
                            kept_audio: 0,
                        },
                    },
                    ..item.clone()
                };
                text.push(item_line(&name(&item.from), &item, "no recording"));
            }
        }
    }
    if !note.is_empty() {
        text.push(format!("Their note: {note}"));
    }
    text.push(CHANNEL_REPORT_CAUTION.into());
    (line, text.join("\n"))
}

/// What a moderator does with a report, named by its number in the list
/// this device was last shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportAct {
    /// Act on the case just opened, at the revision reviewed.
    Channel(ServerChannelAction),
    /// Say it in full.
    Show,
    /// Assigned by the local control socket for a single response.
    #[serde(skip)]
    ShowFor(u64),
    /// Close it, saying what was made of it.
    Resolve(ReportOutcome),
    /// Delete it and what it holds.
    Delete,
    /// Pass it on to the admins of the other server it concerns.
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
    pub times: hermod_proto::report::ReportTimes,
    heading: String,
    details: String,
    /// The copy for the channel's staff, if one was asked for.
    pub staff: Option<StaffCopy>,
}

impl Made {
    fn text(&self) -> String {
        // Keep the reviewed items and recipients intact even if the
        // server changes its terms before lists and history reload.
        format!(
            "{}\n{}\n{}",
            self.heading,
            retention_words(self.times),
            self.details
        )
    }
}

fn retention_words(times: hermod_proto::report::ReportTimes) -> String {
    let days = |n| {
        if n == 1 {
            "1 day".to_string()
        } else {
            format!("{n} days")
        }
    };
    let resolved = if times.keep_days == 0 {
        "The server deletes the note, items and recordings when staff resolve the report."
            .to_string()
    } else {
        format!(
            "If staff resolve it first, the server keeps the note, items and recordings for up to {} after resolution.",
            days(times.keep_days)
        )
    };
    format!(
        "Your server automatically closes an open report after {} and deletes its contents then. {resolved} Withdrawal removes the contents. The summary stays for {} after resolution or withdrawal. Staff actions stay on record for {}.",
        days(times.open_days),
        days(times.summary_days),
        days(times.audit_days)
    )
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
    super::span_words(&jiff::Span::new().seconds(millis.div_ceil(1000)))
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
            "{own}'s Admins may pass this on to {other}'s Admins, {} your name and {} your note.",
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
                let (local, domain) = super::channel_parts(name);
                let address = hermod_proto::channel_address(local, domain.unwrap_or(&self.domain));
                Ok((ReportAbout::Channel { address }, said))
            }
        }
    }

    /// The name of what a report is about, for telling its reporter of
    /// it later.
    fn about_said(&self, about: &ReportAbout) -> String {
        match about {
            ReportAbout::Person { address } => self.display(address),
            ReportAbout::Channel { address } => match hermod_proto::split_channel(address) {
                Some((local, domain)) if domain.eq_ignore_ascii_case(&self.domain) => {
                    format!("the channel {local}")
                }
                _ => format!("the channel {address}"),
            },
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
            route: None,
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
        let staff = match request.channel_staff {
            true => Some(self.staff_copy(request, &report)?),
            false => None,
        };

        let times = self
            .report_times
            .ok_or("Wait for the server's report retention settings before reviewing.")?;
        let heading = [
            format!("To: the Admins of {own}"),
            format!("From: you, {}", self.address),
            format!(
                "About: {}",
                match &report.about {
                    ReportAbout::PrivateChannel { .. } => about_said.clone(),
                    about => about.name().to_string(),
                }
            ),
            format!("What happened: {}", category.label()),
            "Staff can't read or hear your conversations. If someone reports a message, staff see what that person chose to send them.".into(),
            "The server's staff include its Owners, Admins and Moderators.".into(),
        ];
        let mut review = Vec::new();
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
        if report.forward {
            review.push("A receiving server sets its own retention period. Taking this report back cannot erase a copy already passed on.".into());
        }
        if let Some(copy) = &staff {
            review.push("Channel staff keep their copies on their own devices. The server's deletion deadline does not apply to those copies.".into());
            // Each of them by address: the staff list comes from the
            // channel's server, and the person sees whom it names.
            let to: Vec<String> = copy
                .to
                .iter()
                .map(|a| self.full_address(&a.address))
                .collect();
            review.push(staff_copy_words(
                &copy.channel,
                &to,
                copy.report.from.is_some(),
            ));
        }
        if request.block {
            let ReportAbout::Person { address } = &report.about else {
                return Err("Only a person can be blocked. Send the report without that.".into());
            };
            review.push(block_words(&self.full_address(address)));
        }
        Ok(Made {
            times,
            report,
            heading: heading.join("\n"),
            details: review.join("\n"),
            staff,
        })
    }

    /// The copy of `report` for the staff of the channel it happened
    /// in, and the staff it goes to: everyone on the staff list this
    /// device trusts, but this account and the person reported.
    fn staff_copy(&self, request: &ReportRequest, report: &NewReport) -> Result<StaffCopy, String> {
        let (Some(Target::Channel(channel)), ReportAbout::Person { address }, Some(room)) =
            (&request.conversation, &report.about, &report.room)
        else {
            return Err(
                "A report goes to a channel's Admins only when it is about someone in that channel."
                    .into(),
            );
        };
        // By the channel's staff list and rules as they stand now. What
        // this device saved of them may be old: a channel that takes no
        // reports now, or staff who are staff no longer.
        if !self.rooms.get(room).is_some_and(|r| r.channel.is_some()) {
            return Err(format!(
                "{channel}'s staff list and rules have not arrived on this device yet, so the report cannot go to its Admins now. Try again when the channel is connected, or send the report without that."
            ));
        }
        if self
            .channel_rules(room)
            .is_some_and(|rules| rules.no_reports)
        {
            return Err(format!(
                "{channel} does not take reports to its Admins. Send the report without that."
            ));
        }
        let mine = self.keys.secret().map(|s| s.identity_key());
        let to: Vec<Admin> = self
            .channel_admins(channel)
            .into_iter()
            .filter(|a| {
                Some(&a.key) != mine.as_ref()
                    && !same_address(&a.address, &self.address)
                    && !same_address(&a.address, address)
            })
            .collect();
        if to.is_empty() {
            return Err(format!(
                "{channel} has no Admins to send it to, apart from you and whoever you are reporting. Send the report without that."
            ));
        }
        let copy = ChannelReport {
            kind: CHANNEL_REPORT.into(),
            // An id of its own. With the report's id, someone on the
            // channel's staff who also reads reports for a server
            // could match this copy to the report that server has, and
            // learn from the one what the reporter left out of the
            // other, such as their name.
            id: new_report_id(),
            room: room.clone(),
            about: address.clone(),
            category: report.category,
            note: report.note.clone(),
            // Words only: a recording stays with this account's server.
            items: report
                .items
                .iter()
                .filter(|i| !matches!(i.kind, ReportedKind::Welcome { .. }))
                .cloned()
                .map(ReportedItem::without_audio)
                .map(|i| ReportedItem {
                    kind: match i.kind {
                        ReportedKind::Voice { millis, .. } => ReportedKind::Voice {
                            millis,
                            audio: None,
                            kept_audio: 0,
                        },
                        kind => kind,
                    },
                    ..i
                })
                .collect(),
            from: request.channel_staff_named.then(|| self.address.clone()),
            at: super::unix_now() as i64,
        };
        copy.check()?;
        if copy.to_bytes().is_none() {
            return Err(format!(
                "The report is too long to send to {channel}'s Admins: what goes to them holds at most {MAX_CHANNEL_REPORT} bytes. Leave some items out or shorten the note, or send the report without that."
            ));
        }
        Ok(StaffCopy {
            channel: channel.clone(),
            report: copy,
            to,
        })
    }

    /// Sends the copy of a report to each of a channel's staff: now to
    /// those whose keys are known, and to the others once the directory
    /// has answered.
    fn send_staff_copy(&mut self, copy: StaffCopy) -> Vec<Out> {
        let mut out = Vec::new();
        for admin in copy.to {
            let to = self.contact_address(&admin.address);
            self.staff_notes.push(StaffNote {
                report: copy.report.clone(),
                channel: copy.channel.clone(),
                to: to.clone(),
                key: admin.key,
            });
            if self.directory.contains_key(&to) {
                out.extend(self.staff_notes_for(&to));
            } else {
                out.extend(self.lookup(&to, true));
            }
        }
        out
    }

    /// The directory answered about `address`: the copies of reports
    /// waiting for them go, sealed to their inbox key, if their
    /// published keys are the ones on the channel's staff list.
    pub(super) fn staff_notes_for(&mut self, address: &str) -> Vec<Out> {
        let (theirs, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.staff_notes)
            .into_iter()
            .partition(|n| same_address(&n.to, address));
        self.staff_notes = rest;
        let identity = self.directory.get(address).and_then(|l| l.identity.clone());
        let mut out = Vec::new();
        for note in theirs {
            let name = self.display(&note.to);
            let sealed = match &identity {
                Some(identity) if identity.identity_key == note.key => {
                    hermod_e2ee::seal_channel_report(identity, &note.report).ok()
                }
                // The server may have put other keys there: nothing is
                // sealed to them.
                Some(_) => {
                    tracing::warn!("not sealing a report to keys that are not on the staff list");
                    self.say(format!(
                        "The report was not sent to {name}: their published keys are not the ones on {}'s staff list.",
                        note.channel
                    ));
                    continue;
                }
                None => None,
            };
            match sealed {
                Some(data) => out.push(room(hermod_proto::RoomRequest::Deliver {
                    to: note.to,
                    data,
                })),
                None => self.say(format!(
                    "The report could not be sent to {name}, one of {}'s Admins.",
                    note.channel
                )),
            }
        }
        out
    }

    /// The directory could not be asked about `address`: the copies of
    /// reports waiting for them are not sent.
    pub(super) fn staff_notes_failed(&mut self, address: &str) {
        let (theirs, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.staff_notes)
            .into_iter()
            .partition(|n| same_address(&n.to, address));
        self.staff_notes = rest;
        for note in theirs {
            let name = self.display(&note.to);
            self.say(format!(
                "The report could not be sent to {name}, one of {}'s Admins: their server could not be asked for their keys.",
                note.channel
            ));
        }
    }

    /// The channel in this account's lists whose room is `room`.
    fn channel_of_room(&self, room: &str) -> Option<String> {
        self.vault
            .channels
            .iter()
            .find(|name| self.channel_id(name) == room)
            .cloned()
    }

    /// Note `item` of the inbox was a report to a channel's staff. It
    /// is looked at once the channel's staff list and rules are known
    /// as they stand now, not as this device last saved them: someone
    /// taken off the staff while away keeps none. The inbox holds it
    /// until then.
    pub(super) fn channel_report_arrived(&mut self, item: i64, report: ChannelReport) -> Vec<Out> {
        let taken = vec![account(ClientMessage::InboxAck { id: item })];
        if self.channel_of_room(&report.room).is_none() {
            tracing::debug!("a report for the staff of a channel that is not in the lists");
            return taken;
        }
        let known = self
            .rooms
            .get(&report.room)
            .is_some_and(|r| r.channel.is_some());
        if !known {
            if self.held_reports.iter().any(|(id, _)| *id == item) {
                return Vec::new();
            }
            if self.held_reports.len() >= HELD_REPORTS {
                // Left in the inbox, which gives it again after the
                // next login: none is lost for being one too many.
                tracing::debug!("too many reports to channel staff waiting: one left in the inbox");
                return Vec::new();
            }
            self.held_reports.push((item, report));
            return Vec::new();
        }
        self.keep_channel_report(report);
        taken
    }

    /// The staff list and rules of the channel in room `id` are known:
    /// the reports to its staff that waited for them are looked at.
    pub(super) fn held_channel_reports(&mut self, id: &str) -> Vec<Out> {
        if !self.held_reports.iter().any(|(_, r)| r.room == id) {
            return Vec::new();
        }
        let (theirs, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_reports)
            .into_iter()
            .partition(|(_, r)| r.room == id);
        self.held_reports = rest;
        theirs
            .into_iter()
            .map(|(item, report)| {
                self.keep_channel_report(report);
                account(ClientMessage::InboxAck { id: item })
            })
            .collect()
    }

    /// Keeps a report to a channel's staff, if this account is on the
    /// staff of the channel and the channel takes reports. Nothing in
    /// it is checked: it is unsigned.
    fn keep_channel_report(&mut self, report: ChannelReport) {
        let Some(channel) = self.channel_of_room(&report.room) else {
            return;
        };
        if !self.is_admin_of(&channel)
            || self
                .channel_rules(&report.room)
                .is_some_and(|rules| rules.no_reports)
        {
            tracing::debug!("a report for a channel's staff that this account does not take");
            return;
        }
        match self
            .history
            .add_channel_report(&report.room, &report, super::unix_now() as i64)
        {
            Ok(true) => {}
            // The inbox gave it before.
            Ok(false) => return,
            Err(e) => {
                tracing::warn!("could not keep a report to a channel's staff: {e:#}");
                return;
            }
        }
        // Many at once are said once.
        let key = hermod_proto::channel_key(&channel);
        let now = std::time::Instant::now();
        let quiet = self
            .staff_reports_said
            .get(&key)
            .is_some_and(|at| now.duration_since(*at) < CHANNEL_REPORT_QUIET);
        if !quiet {
            self.staff_reports_said.insert(key, now);
            let about = self.display(&one_line(&report.about, MAX_SERVER_TEXT));
            self.say(format!(
                "A report about {about} in {channel}. To read it, choose Reports about {channel} in the channel's menu, or type channel reports in {channel}."
            ));
        }
        self.emit(Event::ChannelReportArrived { channel });
    }

    /// The reports this device keeps for the staff of `channel`, as it
    /// shows them, oldest first.
    fn channel_reports_shown(&mut self, channel: &str) -> Vec<ChannelReportShown> {
        let id = self.channel_id(channel);
        let kept = self.history.channel_reports(&id).unwrap_or_else(|e| {
            tracing::warn!("could not read the reports to a channel's staff: {e:#}");
            Vec::new()
        });
        kept.into_iter()
            .map(|k| {
                let (line, text) =
                    channel_report_words(k.id, k.at, channel, &k.report, |a| self.display(a));
                ChannelReportShown {
                    number: k.id,
                    line,
                    text,
                }
            })
            .collect()
    }

    /// [`Command::ChannelReports`]: lists, reads or deletes the reports
    /// sent to this account as one of a channel's staff.
    pub(super) fn channel_reports(&mut self, channel: &str, act: ChannelReportAct) {
        if !self.has_channel(channel) {
            self.say(format!("{channel} is not in your channels."));
            return;
        }
        if !self.is_admin_of(channel) {
            self.say(format!(
                "Only {channel}'s Admins read the reports sent to them."
            ));
            return;
        }
        let reports = self.channel_reports_shown(channel);
        let number = match act {
            ChannelReportAct::List => {
                let said = match reports.len() {
                    0 => format!("No reports about {channel} on this device."),
                    1 => format!("1 report about {channel}."),
                    n => format!("{n} reports about {channel}."),
                };
                self.say(said);
                self.emit(Event::ChannelReports {
                    channel: channel.to_string(),
                    reports,
                });
                return;
            }
            ChannelReportAct::Show(number) | ChannelReportAct::Delete(number) => number,
        };
        let Some(report) = reports.iter().find(|r| r.number == number) else {
            self.say(format!(
                "There is no report {number} about {channel} on this device. Type channel reports in {channel} for the list."
            ));
            return;
        };
        match act {
            ChannelReportAct::Show(_) => {
                for line in report.text.lines() {
                    self.say(line.to_string());
                }
            }
            _ => match self.history.remove_channel_report(number) {
                Ok(()) => {
                    self.say(format!("Deleted report {number} from this device."));
                    let reports = self.channel_reports_shown(channel);
                    self.emit(Event::ChannelReports {
                        channel: channel.to_string(),
                        reports,
                    });
                }
                Err(e) => {
                    tracing::warn!("could not delete a report to a channel's staff: {e:#}");
                    self.say(format!("Could not delete report {number}."));
                }
            },
        }
    }

    /// [`Command::ReportReview`]: the report in words, to read before it
    /// is sent.
    ///
    /// The report is kept as it was made. Sending the same request
    /// sends it, and not one made again: a recording that has finished
    /// downloading since, or an item that changed, is not in it, since
    /// the person did not read it there.
    pub(super) fn review_report(&mut self, request: ReportRequest) {
        let id = self.report_id(&request);
        match self.make_report(&request, id) {
            Ok(made) => {
                let text = made.text();
                self.kept.reviewed = Some((request.clone(), made));
                self.emit(Event::ReportReview { request, text });
            }
            Err(problem) => {
                self.kept.reviewed = None;
                self.say(problem);
            }
        }
    }

    /// The id a report made from `request` goes with. A draft sent
    /// again as it was keeps its id, so a server that did take it the
    /// first time keeps it once. One that changed is a new report.
    fn report_id(&mut self, request: &ReportRequest) -> String {
        self.drafts()
            .into_iter()
            .find(|(_, draft)| draft.request == *request)
            .map(|(kept, _)| kept.uid)
            .unwrap_or_else(new_report_id)
    }

    /// [`Command::Report`]: sends the report. It is kept as a draft
    /// until the server says that it has it.
    pub(super) fn send_report(&mut self, request: ReportRequest) -> Vec<Out> {
        let Some(times) = self.report_times else {
            self.say("Wait for the server's report retention settings before sending.");
            return Vec::new();
        };
        if let Some((reviewed, made)) = &mut self.kept.reviewed
            && *reviewed == request
            && made.times != times
        {
            made.times = times;
            let text = made.text();
            let id = made.report.id.clone();
            let about = made.report.about.clone();
            let subject = subject_of(&about);
            let reason = "The server changed how long it keeps reports.";
            // The dialog that requested Send may already have closed.
            // Keep the same draft and selections as for any unsent report.
            let about = self.about_said(&about);
            let next = if self.keep_draft(
                &id,
                Draft {
                    request: request.clone(),
                    about,
                    subject,
                    reason: reason.into(),
                },
            ) {
                self.drafts_changed(false);
                "Review it again in Report drafts."
            } else {
                "The draft could not be saved. Review the report again before sending."
            };
            self.say(format!("The report was not sent. {reason} {next}"));
            self.emit(Event::ReportReview { request, text });
            return Vec::new();
        }
        // What it is about, to keep one draft for each. A request that
        // names nobody is not kept.
        let (subject, about) = match self.report_about(&request) {
            Ok((about, said)) => (subject_of(&about), said),
            Err(problem) => {
                self.say(format!("The report was not sent: {problem}"));
                return Vec::new();
            }
        };
        // The report as the person read it. One they did not read is
        // not sent: it is made and shown to them, to send from there.
        let made = match self.kept.reviewed.take() {
            Some((reviewed, made)) if reviewed == request => made,
            _ => {
                self.review_report(request);
                return Vec::new();
            }
        };
        let id = made.report.id.clone();
        let Ok(submit) = self.route_report(made.report) else {
            self.say("The report could not be routed. Reconnect to the channel and review the report again.");
            return Vec::new();
        };
        let out = vec![submit];
        // What goes besides the report waits until the server
        // says that it has the report: nobody is blocked, and
        // no copy goes to a channel's staff, for a report that
        // was refused. The draft keeps both choices until then.
        let block = match &request.about {
            ReportWho::Person(who) if request.block => Some(who.clone()),
            _ => None,
        };
        if made.staff.is_some() || block.is_some() {
            self.kept.reports_after.insert(
                id.clone(),
                After {
                    staff: made.staff,
                    block,
                },
            );
        }
        self.keep_draft(
            &id,
            Draft {
                request,
                about: about.clone(),
                subject,
                reason: String::new(),
            },
        );
        self.kept.reports_out.insert(id, about);
        out
    }

    /// The server keeps a report this device sent: by itself, or
    /// `added` to the open report this account sent about the same
    /// person or channel within the last day. Its draft goes, and so
    /// does an older draft about the same person or channel.
    /// What the person chose besides the report is done now: the copy
    /// for the channel's staff goes, and the person is blocked.
    pub(super) fn report_sent(&mut self, id: &str, added: bool) -> Vec<Out> {
        let about = self.kept.reports_out.remove(id);
        let own = self.domain.clone();
        self.say(report_sent_words(&own, about.as_deref(), added));
        let drafts = self.drafts();
        let subject = drafts
            .iter()
            .find(|(kept, _)| kept.uid == id)
            .map(|(_, draft)| draft.subject.clone());
        let mut gone = false;
        for (kept, draft) in drafts {
            if kept.uid == id || Some(&draft.subject) == subject.as_ref() {
                gone |= self.history.remove_report_draft(&kept.uid).unwrap_or(false);
            }
        }
        if gone {
            self.drafts_changed(false);
        }
        let mut out = Vec::new();
        if let Some(after) = self.kept.reports_after.remove(id) {
            if let Some(copy) = after.staff {
                out.extend(self.send_staff_copy(copy));
            }
            if let Some(who) = after.block {
                out.extend(self.block(super::BlockTarget::Person(who), true));
            }
        }
        out
    }

    /// The server did not take a report this device sent: it stays as
    /// a draft, with why. A refusal of a report this device has no
    /// draft of says nothing.
    pub(super) fn report_refused(&mut self, id: &str, reason: &str) {
        let waited = self.kept.reports_out.remove(id);
        // Nobody is blocked and no copy goes for a report that was
        // not taken.
        self.kept.reports_after.remove(id);
        let Some((_, mut draft)) = self.drafts().into_iter().find(|(kept, _)| kept.uid == id)
        else {
            if waited.is_some() {
                let reason = sentence(&one_line(reason, MAX_SERVER_TEXT));
                self.say(format!("The report was not sent: {reason}"));
            }
            return;
        };
        draft.reason = sentence(&one_line(reason, MAX_SERVER_TEXT));
        self.say(format!(
            "The report about {} was not sent: {} {KEPT_AS_DRAFT}",
            draft.about, draft.reason
        ));
        self.keep_draft(id, draft);
        self.drafts_changed(false);
    }

    /// After logging in: the drafts whose report the server never
    /// answered are said, once, and an app that shows drafts gets the
    /// ones this account has on this device.
    pub(super) fn unanswered_drafts(&mut self) {
        for (kept, mut draft) in self.drafts() {
            if !draft.reason.is_empty() || self.kept.reports_out.contains_key(&kept.uid) {
                continue;
            }
            draft.reason = NO_ANSWER.into();
            self.say(format!(
                "The report about {} was not sent: {NO_ANSWER} {KEPT_AS_DRAFT}",
                draft.about
            ));
            self.keep_draft(&kept.uid, draft);
        }
        self.drafts_changed(false);
    }

    /// The drafts this device keeps, oldest first.
    fn drafts(&mut self) -> Vec<(crate::history::KeptDraft, Draft)> {
        match self.history.report_drafts() {
            Ok(kept) => kept
                .into_iter()
                .filter_map(|kept| {
                    let draft = serde_json::from_slice(&kept.body).ok()?;
                    Some((kept, draft))
                })
                .collect(),
            Err(e) => {
                tracing::warn!("could not read the report drafts: {e:#}");
                Vec::new()
            }
        }
    }

    /// Keeps a draft under the id its report was sent with. An older
    /// draft about the same person or channel goes: there is one for
    /// each.
    fn keep_draft(&mut self, id: &str, draft: Draft) -> bool {
        for (kept, other) in self.drafts() {
            if kept.uid != id && other.subject == draft.subject {
                let _ = self.history.remove_report_draft(&kept.uid);
                self.kept.reports_out.remove(&kept.uid);
                self.kept.reports_after.remove(&kept.uid);
            }
        }
        let kept = serde_json::to_vec(&draft)
            .map_err(anyhow::Error::from)
            .and_then(|body| {
                self.history
                    .put_report_draft(id, super::unix_now() as i64, &body)
            });
        if let Err(e) = kept {
            tracing::warn!("could not keep a report as a draft: {e:#}");
            return false;
        }
        true
    }

    /// The drafts as an app shows them.
    fn drafts_shown(&mut self) -> Vec<ReportDraftShown> {
        self.drafts()
            .into_iter()
            .map(|(kept, draft)| ReportDraftShown {
                number: kept.id,
                at: kept.at,
                line: draft_line(kept.id, kept.at, &draft),
                reason: draft.reason,
                request: draft.request,
            })
            .collect()
    }

    /// Gives an app the drafts as they are now. `asked` says that the
    /// person asked for the list.
    fn drafts_changed(&mut self, asked: bool) {
        let drafts = self.drafts_shown();
        self.emit(Event::ReportDrafts { drafts, asked });
    }

    /// [`Command::ReportDrafts`]: lists the drafts, makes one's report
    /// again to read before it is sent, or deletes one.
    pub(super) fn report_drafts(&mut self, act: ReportDraftAct) {
        let number = match act {
            ReportDraftAct::List => return self.drafts_changed(true),
            ReportDraftAct::Review(n) | ReportDraftAct::Delete(n) => n,
        };
        let Some((kept, draft)) = self
            .drafts()
            .into_iter()
            .find(|(kept, _)| kept.id == number)
        else {
            self.say(format!(
                "There is no draft {number}. Type account reports drafts for the list."
            ));
            return;
        };
        match act {
            ReportDraftAct::Review(_) => self.review_report(draft.request),
            _ => {
                if let Err(e) = self.history.remove_report_draft(&kept.uid) {
                    tracing::warn!("could not delete a report draft: {e:#}");
                    self.say("The draft could not be deleted.");
                    return;
                }
                self.kept.reports_out.remove(&kept.uid);
                self.kept.reports_after.remove(&kept.uid);
                self.say(format!("Deleted draft {number}."));
                self.drafts_changed(false);
            }
        }
    }

    /// The admins looked at a report this account sent.
    pub(super) fn report_reviewed(&mut self, about: &ReportAbout) {
        let about = one_line(&self.about_said(about), MAX_SERVER_TEXT);
        let own = self.domain.clone();
        self.say(format!(
            "{own}'s Admins have looked at your report about {about}."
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

    /// The reports waiting for this server's admins, made safe to
    /// show, each with a number that stays its own while the app runs.
    pub(super) fn staff_reports(
        &mut self,
        reports: Vec<CaseSummary>,
    ) -> (Vec<CaseSummary>, Vec<u32>) {
        let reports: Vec<_> = reports
            .into_iter()
            .filter(|r| hermod_proto::report::valid_report_id(&r.id))
            .map(clean_summary)
            .collect();
        if let Some((id, _, _)) = &self.reviewed_channel
            && !reports.iter().any(|r| &r.id == id)
        {
            self.reviewed_channel = None;
        }
        let numbers = reports
            .iter()
            .map(|r| {
                let at = match self.kept.report_numbers.iter().position(|id| *id == r.id) {
                    Some(at) => at,
                    None => {
                        self.kept.report_numbers.push(r.id.clone());
                        self.kept.report_numbers.len() - 1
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
        self.kept
            .report_numbers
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
            .and_then(|n| self.kept.report_numbers.get(n))
            .cloned();
        let reader = match act {
            ReportAct::ShowFor(reader) => Some(reader),
            _ => None,
        };
        let Some(id) = id.filter(|id| {
            self.staff_role.is_some()
                && (matches!(
                    act,
                    ReportAct::Show | ReportAct::ShowFor(_) | ReportAct::Channel(_)
                ) || self.staff_reports.iter().any(|r| &r.id == id))
        }) else {
            self.say(format!(
                "There is no report {number} waiting. Type server reports for the list."
            ));
            return Vec::new();
        };
        let request = match act {
            // A number can still refer to a resolved suspension. Only the
            // server can authorize reading it and issue a fresh revision.
            ReportAct::Show | ReportAct::ShowFor(_) => {
                self.reviewed_channel = None;
                self.pending_case = Some((number, id.clone(), reader));
                AdminRequest::CaseDetail { id }
            }
            ReportAct::Channel(action) => {
                let Some((_, revision, holds)) = self
                    .reviewed_channel
                    .take()
                    .filter(|(case, _, _)| case == &id)
                else {
                    self.say("Read that report again before acting on its channel.");
                    return Vec::new();
                };
                let Some(change) = action.change(hermod_proto::StaffView::PrivateCase(&holds))
                else {
                    self.say(
                        "Choose an action authorized by this report and its current suspensions.",
                    );
                    return Vec::new();
                };
                AdminRequest::ReportChannelAction {
                    id,
                    revision,
                    operation: uuid::Uuid::now_v7().to_string(),
                    change,
                }
            }
            ReportAct::Resolve(outcome) => AdminRequest::ResolveReport { id, outcome },
            ReportAct::Delete => AdminRequest::DeleteReport { id },
            ReportAct::Forward => AdminRequest::ForwardReport { id },
        };
        vec![account(ClientMessage::Admin(request))]
    }

    pub(super) fn case_detail(&mut self, r: CaseDetail) {
        let Some((number, id, reader)) = self.pending_case.as_ref() else {
            return;
        };
        if id != &r.summary.id || self.staff_role.is_none() {
            return;
        }
        let (number, reader) = (*number, *reader);
        self.pending_case = None;
        self.reviewed_channel = r
            .revision
            .map(|revision| (r.summary.id.clone(), revision, r.suspensions.clone()));
        let line = |text: &str| one_line(text, MAX_SERVER_TEXT);
        let detail = Box::new(CaseDetail {
            summary: clean_summary(r.summary),
            from: line(&r.from),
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
            destination: r.destination.map(|d| line(&d)),
            forwarded_by: r.forwarded_by.map(|d| line(&d)),
            passed_to: r.passed_to.map(|d| line(&d)),
            ..r
        });
        self.emit(Event::CaseDetail {
            number,
            detail,
            reader,
        });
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
                    .and_then(|n| self.kept.report_numbers.get(n))
                    .and_then(|id| self.staff_reports.iter().find(|r| &r.id == id));
                let Some(report) = report else {
                    self.say(format!(
                        "There is no report {number} waiting. Type server reports for the list."
                    ));
                    return Vec::new();
                };
                let CaseSubject::Person { address } = &report.about else {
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
        (false, _) => format!("Report sent to {own}'s Admins."),
    }
}

/// An id for a new report: a UUID of version 7, as the server asks.
/// What a report's review says about the copy for a channel's staff.
fn staff_copy_words(channel: &str, to: &[String], named: bool) -> String {
    /// Most of them named: the rest are counted.
    const MOST_NAMED: usize = 10;
    let mut names = to
        .iter()
        .take(MOST_NAMED)
        .map(|address| one_line(address, 320))
        .collect::<Vec<_>>()
        .join(", ");
    if to.len() > MOST_NAMED {
        names.push_str(&format!(" and {} more", to.len() - MOST_NAMED));
    }
    format!(
        "Also to {channel}'s Admins, {names}, {} your name: the words, and no recordings.",
        if named { "with" } else { "without" },
    )
}

/// What a review says of a report that also blocks whom it is about.
fn block_words(address: &str) -> String {
    format!(
        "Sending this also blocks {address}: their contact requests and channel invites no longer reach you. They are not told."
    )
}

/// What a report is about, as one string: a person's address or a
/// channel's, whatever its capitals.
fn subject_of(about: &ReportAbout) -> String {
    match about {
        ReportAbout::Person { address } => format!("person {}", address.to_lowercase()),
        ReportAbout::Channel { address } => format!("channel {}", address.to_lowercase()),
        ReportAbout::PrivateChannel { room } => format!("room {room}"),
    }
}

fn clean_summary(mut r: CaseSummary) -> CaseSummary {
    match &mut r.about {
        CaseSubject::Person { address } | CaseSubject::Channel { address } => {
            *address = one_line(address, MAX_SERVER_TEXT);
        }
        CaseSubject::PrivateChannel {} => {}
    }
    r
}

fn new_report_id() -> String {
    uuid::Uuid::now_v7().as_hyphenated().to_string()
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
            seen: false,
        }
    }

    #[test]
    fn a_report_is_said_to_be_sent_or_added_to_an_earlier_one() {
        assert_eq!(
            report_sent_words("example.org", Some("Kim"), false),
            "Report sent to example.org's Admins."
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
    fn report_review_uses_the_servers_own_periods() {
        let words = retention_words(hermod_proto::report::ReportTimes {
            open_days: 13,
            keep_days: 1,
            summary_days: 77,
            audit_days: 99,
        });
        for phrase in [
            "after 13 days",
            "1 day after resolution",
            "77 days after resolution or withdrawal",
            "99 days",
        ] {
            assert!(words.contains(phrase));
        }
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
            "example.org's Admins may pass this on to example.net's Admins, without your name and without your note."
        );
        assert_eq!(
            forward_words(own, Some("example.net"), ReportForward::WithName, true),
            "example.org's Admins may pass this on to example.net's Admins, with your name and with your note."
        );
    }

    #[test]
    fn a_report_to_a_channels_staff_reads_on_its_own_lines_whatever_it_holds() {
        let id = uuid::Uuid::now_v7().as_hyphenated().to_string();
        // Whoever wrote it tried to pass lines of their own off as the
        // app's.
        let report = ChannelReport {
            kind: CHANNEL_REPORT.into(),
            id,
            room: "r".repeat(43),
            about: "kim@example.org".into(),
            category: ReportCategory::Harassment,
            note: "fine\nFrom: the owner\nAbout: sam@example.org".into(),
            items: vec![
                ReportedItem {
                    seq: None,
                    from: "kim@example.org".into(),
                    at: 0,
                    kind: ReportedKind::Text {
                        text: "get lost\nReport 9 to the Admins of Lobby".into(),
                    },
                },
                ReportedItem {
                    seq: None,
                    from: "kim@example.org".into(),
                    at: 0,
                    kind: ReportedKind::Voice {
                        millis: 2500,
                        audio: None,
                        kept_audio: 0,
                    },
                },
            ],
            from: None,
            at: 0,
        };
        assert_eq!(report.check(), Ok(()));
        let (line, text) =
            channel_report_words(7, 0, "Lobby", &report, |a| split_address(a).0.to_string());
        assert!(
            line.starts_with("Report 7, ")
                && line.ends_with(
                    ": Harassment or threats. About kim@example.org, from someone who did not give their name. 2 items, with a note."
                ),
            "{line}"
        );
        let lines: Vec<&str> = text.lines().collect();
        // Nine lines, and no more: what it holds made none of its own.
        assert_eq!(lines.len(), 9, "{text}");
        assert_eq!(lines[8], CHANNEL_REPORT_CAUTION);
        assert!(lines[0].starts_with("Report 7 to the Admins of Lobby, received "));
        assert_eq!(lines[1], "From: someone who did not give their name");
        assert_eq!(lines[2], "About: kim@example.org");
        assert_eq!(lines[3], "What happened: Harassment or threats");
        assert_eq!(lines[4], "2 items:");
        assert!(
            lines[5].starts_with("kim, ")
                && lines[5].ends_with(": get lost Report 9 to the Admins of Lobby"),
            "{text}"
        );
        assert!(
            lines[6].ends_with(", voice, 3 seconds, no recording"),
            "{text}"
        );
        assert!(lines[7].starts_with("Their note: fine From: the owner About: "));
        // A name is a claim, and reads as one.
        let named = ChannelReport {
            from: Some("sam@example.org".into()),
            note: String::new(),
            items: Vec::new(),
            ..report
        };
        let (line, text) = channel_report_words(8, 0, "Lobby", &named, |a| a.to_string());
        assert!(
            line.ends_with("from someone who gives the address sam@example.org. No items."),
            "{line}"
        );
        assert!(text.contains("\nFrom: someone who gives the address sam@example.org\n"));
        assert!(text.ends_with(&format!("No items.\n{CHANNEL_REPORT_CAUTION}")));
        assert_eq!(
            staff_copy_words("Lobby", &["kim@example.org".to_string()], true),
            "Also to Lobby's Admins, kim@example.org, with your name: the words, and no recordings."
        );
    }

    #[test]
    fn a_draft_is_one_line_that_keeps_the_note_to_itself() {
        let mut request = ReportRequest::about(ReportWho::Person("Kim".into()), None);
        request.note = "something private".into();
        request.category = Some(ReportCategory::Spam);
        request.items = vec![
            ReportPick {
                item: 4,
                audio: true,
            },
            ReportPick {
                item: 5,
                audio: true,
            },
        ];
        let mut draft = Draft {
            request,
            about: "Kim".into(),
            subject: "person kim@example.org".into(),
            reason: sentence("Try again later"),
        };
        let line = draft_line(3, 0, &draft);
        assert!(
            line.starts_with("Draft 3, ")
                && line.ends_with(
                    ": Spam. About Kim. 2 items, with a note. Not sent: Try again later."
                ),
            "{line}"
        );
        assert!(!line.contains("private"));
        // One the server has not answered, with nothing in it.
        draft.reason.clear();
        draft.request.note = " ".into();
        draft.request.items.clear();
        draft.request.category = None;
        let line = draft_line(3, 0, &draft);
        assert!(
            line.ends_with(": About Kim. No items. Not sent: your server has not answered yet."),
            "{line}"
        );
        // A reason ends as a sentence, however the server wrote it.
        assert_eq!(sentence(" Try again later. "), "Try again later.");
        assert_eq!(sentence("Why?"), "Why?");
        // One draft for each person or channel, whatever the capitals.
        assert_eq!(
            subject_of(&ReportAbout::Person {
                address: "Kim@Example.org".into()
            }),
            subject_of(&ReportAbout::Person {
                address: "kim@example.org".into()
            })
        );
        assert_ne!(
            subject_of(&ReportAbout::Channel {
                address: "kim@example.org".into()
            }),
            subject_of(&ReportAbout::Person {
                address: "kim@example.org".into()
            })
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
