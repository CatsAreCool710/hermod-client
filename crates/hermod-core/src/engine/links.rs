//! Invite links to invite-only channels, and the join tickets in them.
//!
//! The key of an invite-only channel lets nobody new in by itself: the
//! server that hosts the channel takes a new member only with a join
//! ticket it knows. This device makes a ticket for each link and each
//! invitation, tells that server its hash, and keeps the ticket only as
//! long as it takes to hand the link over.

use hermod_proto::moderation::Level;
use hermod_proto::{ChannelLink, JoinTicket, RoomRequest, TicketInfo, TicketRefusal};

use super::{Mic, Out, Session, Speaker, Target, one_line, room};

/// How long an invite link lasts and how many people it lets in, with a
/// label for those who list the links.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LinkTerms {
    /// Seconds it lasts; none for a link that does not end.
    pub expires_in: Option<u32>,
    /// Accounts it lets in; none for any number.
    pub uses: Option<u32>,
    pub label: Option<String>,
    /// A guest pass: whoever joins with the link is a member for this
    /// many seconds from joining, 30 days at most. None for a member
    /// whose time does not end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest: Option<u32>,
    /// Listen-only: whoever joins with the link is a Listener, who
    /// hears and reads and does not talk, write or react.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub listener: bool,
}

impl LinkTerms {
    /// These as the channel's server takes them and its staff sign
    /// them, checked as every server and app checks them.
    pub fn ticket_terms(&self) -> Result<hermod_proto::TicketTerms, hermod_proto::BadTicketTerms> {
        hermod_proto::TicketTerms {
            label: self.label.as_deref().map(|l| one_line(l, 256)),
            expires_in: self.expires_in,
            uses: self.uses,
            guest: self.guest,
            listener: self.listener,
        }
        .checked()
    }
}

impl Default for LinkTerms {
    /// 7 days, 25 people, no label, full members.
    fn default() -> Self {
        LinkTerms {
            expires_in: Some(7 * 86_400),
            uses: Some(25),
            label: None,
            guest: None,
            listener: false,
        }
    }
}

/// How long whoever joins with a link stays, as the apps offer it, with
/// the words for each choice. An app also offers a number of days, up
/// to 30.
pub const LINK_GUEST: [(Option<u32>, &str); 4] = [
    (None, "A member"),
    (Some(3600), "A guest for 1 hour"),
    (Some(86_400), "A guest for 1 day"),
    (Some(7 * 86_400), "A guest for 1 week"),
];

/// How long a link can last, as the apps offer it, with the words for
/// each choice.
pub const LINK_LASTS: [(Option<u32>, &str); 4] = [
    (Some(3600), "1 hour"),
    (Some(86_400), "1 day"),
    (Some(7 * 86_400), "7 days"),
    (None, "Does not end"),
];

/// How many people a link can let in, as the apps offer it, with the
/// words for each choice.
pub const LINK_USES: [(Option<u32>, &str); 4] = [
    (Some(1), "1 person"),
    (Some(5), "5 people"),
    (Some(25), "25 people"),
    (None, "Any number of people"),
];

/// A stretch of time in words, in its largest unit and rounded down:
/// "7 days", "1 hour", "45 minutes". Less than a minute is "1 minute".
/// jiff rounds it and writes it, as it does every span the apps say.
pub(super) fn span_words(seconds: u64) -> String {
    let unit = match seconds {
        86_400.. => jiff::Unit::Day,
        3600.. => jiff::Unit::Hour,
        _ => jiff::Unit::Minute,
    };
    jiff::Span::new()
        .seconds(
            i64::try_from(seconds)
                .unwrap_or(i64::MAX)
                .clamp(60, 3_000_000_000),
        )
        .round(
            jiff::SpanRound::new()
                .largest(unit)
                .smallest(unit)
                .mode(jiff::RoundMode::Trunc)
                .days_are_24_hours(),
        )
        .map_or_else(
            |_| format!("{} minutes", seconds / 60),
            |span| super::span_words(&span),
        )
}

/// What a new link is told with: "It lasts 7 days and lets 25 people in."
pub fn link_terms_words(terms: &LinkTerms) -> String {
    let lasts = match terms.expires_in {
        Some(seconds) => format!("lasts {}", span_words(seconds.into())),
        None => "does not end".to_string(),
    };
    let lets = match terms.uses {
        Some(1) => "1 person".to_string(),
        Some(n) => format!("{n} people"),
        None => "any number of people".to_string(),
    };
    let joins = match (terms.guest, terms.listener) {
        (None, false) => String::new(),
        (Some(seconds), false) => format!(
            " Whoever joins with it is a guest for {}.",
            span_words(seconds.into())
        ),
        (None, true) => " Whoever joins with it only listens.".to_string(),
        (Some(seconds), true) => format!(
            " Whoever joins with it is a guest for {}, and only listens.",
            span_words(seconds.into())
        ),
    };
    format!("It {lasts} and lets {lets} in.{joins}")
}

/// An open invite link as the lists say it, at time `now`: "Link 12:
/// made by kim@example.org, label Choir, ends in 6 days, 3 uses left,
/// used 2 times."
pub fn link_line(link: &TicketInfo, now: u64) -> String {
    format!(
        "Link {}: made by {}{}",
        link.id,
        link.by,
        link_rest(link, now)
    )
}

/// What a link's line says after whose it is: ", label Choir, ends in
/// 6 days, 3 uses left, used 2 times."
pub(super) fn link_rest(link: &TicketInfo, now: u64) -> String {
    let mut line = String::new();
    if let Some(label) = &link.label {
        line.push_str(&format!(", label {label}"));
    }
    if let Some(seconds) = link.guest {
        line.push_str(&format!(", guest pass for {}", span_words(seconds.into())));
    }
    if link.listener {
        line.push_str(", listen-only");
    }
    line.push_str(&match link.expires_at {
        Some(at) if at.saturating_sub(now) < 60 => ", ends in less than a minute".to_string(),
        Some(at) => format!(", ends in {}", span_words(at - now)),
        None => ", does not end".to_string(),
    });
    line.push_str(&match link.uses_left {
        Some(1) => ", 1 use left".to_string(),
        Some(n) => format!(", {n} uses left"),
        None => ", any number of uses".to_string(),
    });
    line.push_str(&match link.used {
        0 => ", not used yet.".to_string(),
        1 => ", used 1 time.".to_string(),
        n => format!(", used {n} times."),
    });
    line
}

/// The lines of a channel's open invite links: all of them for one of
/// its admins or owners, otherwise those this account made.
pub fn link_lines(channel: &str, links: &[TicketInfo], all: bool, now: u64) -> Vec<String> {
    let shown = super::channel_words(channel);
    let head = match (links.len(), all) {
        (0, true) => return vec![format!("{shown} has no open invite links.")],
        (0, false) => return vec![format!("You have no open invite links to {shown}.")],
        (1, true) => format!("{shown} has 1 open invite link:"),
        (n, true) => format!("{shown} has {n} open invite links:"),
        (1, false) => format!("You have 1 open invite link to {shown}:"),
        (n, false) => format!("You have {n} open invite links to {shown}:"),
    };
    std::iter::once(head)
        .chain(links.iter().map(|link| link_line(link, now)))
        .collect()
}

/// What someone is told whose invite to `channel` let them in nowhere.
pub fn ticket_refused_words(channel: &str, why: TicketRefusal, invited: bool) -> String {
    let what = if invited { "invite" } else { "invite link" };
    let problem = match why {
        TicketRefusal::Expired => format!("This {what} has expired."),
        TicketRefusal::UsedUp => format!("This {what} has been used up."),
        TicketRefusal::Unknown => format!("This {what} no longer works."),
        TicketRefusal::Needed => {
            format!("This {what} is not complete, and lets nobody in.")
        }
        // A guest pass the channel's server could not match with what
        // this device signed for it: the link said another length than
        // the pass has, or the clocks are far apart.
        TicketRefusal::Terms => format!(
            "This {what} did not check out: it does not say what the channel's server has for it, or this device's clock is more than 5 minutes off."
        ),
    };
    format!("{problem} Ask one of the Admins of {channel} for a new one.")
}

/// A join ticket this account joined an invite-only channel with, kept
/// in the vault until the channel's room opens or the ticket is refused.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PendingTicket {
    /// The ticket as a link has it; empty for a link or an invitation
    /// from before there were tickets.
    pub(super) ticket: String,
    /// It came in an invitation, not a link.
    #[serde(default)]
    pub(super) invited: bool,
    /// The link said the ticket is a guest pass, for this many seconds
    /// from joining: this device signs for that when it opens the
    /// channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) guest: Option<u32>,
    /// The link said the ticket is listen-only: this device signs for
    /// that too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) listener: bool,
    /// The channel was in this account's list already, closed, when
    /// the ticket came: someone who was kicked, or who left, comes
    /// back with a new invite. If the ticket is refused the channel
    /// stays in the list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) again: bool,
}

impl std::fmt::Debug for PendingTicket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingTicket")
            .field("invited", &self.invited)
            .finish_non_exhaustive()
    }
}

impl PendingTicket {
    pub(super) fn new(ticket: Option<&JoinTicket>, invited: bool) -> PendingTicket {
        PendingTicket {
            ticket: ticket.map(JoinTicket::to_text).unwrap_or_default(),
            invited,
            guest: None,
            listener: false,
            again: false,
        }
    }
}

/// A ticket whose hash went to the channel's server, and what happens
/// when that server says it has it.
pub(super) struct PendingLink {
    pub(super) deadline: tokio::time::Instant,
    room: String,
    then: Then,
}

enum Then {
    /// The link is given to the person who asked for it.
    Link {
        channel: String,
        link: ChannelLink,
        terms: LinkTerms,
    },
    /// The sealed invitation that carries the ticket is sent.
    Invite {
        to: String,
        data: Vec<u8>,
        said: String,
    },
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Why this account can make no join ticket for invite-only
    /// `channel` now, if it cannot.
    fn cannot_invite(&self, channel: &str, id: &str) -> Option<String> {
        let shown = super::channel_words(channel);
        if self
            .channel_rules(id)
            .is_some_and(|rules| rules.no_member_invites)
            && !self.is_admin_of(channel)
        {
            return Some(format!("Only {shown}'s staff can invite people to it."));
        }
        if !self.rooms.get(id).is_some_and(|r| r.opened) {
            return Some(format!(
                "{shown} is not open right now, so nobody can be invited to it. Try again when it is."
            ));
        }
        None
    }

    /// What asks the channel's server to take `ticket`, which has
    /// `terms`, by its hash and the public half of its key: the ticket
    /// itself stays here. None, and said, before this device has the
    /// account's key.
    fn create_ticket(
        &mut self,
        id: &str,
        ticket: &JoinTicket,
        terms: hermod_proto::TicketTerms,
    ) -> Option<Out> {
        // Signed by this device with the account's key, over the room,
        // this account, the hash, the ticket's key, every one of the
        // terms and the time.
        // The channel's server takes a ticket from the staff only as a
        // key on the signed staff list signed it. A member's it keeps as
        // it comes, and the members' devices check it against the
        // member's key in the encrypted group when someone joins with
        // it. So no server on the way changes a ticket or makes one in
        // this account's name.
        let Some(secret) = self.keys.secret() else {
            self.say("Still connecting for conversations. Try again in a moment.");
            return None;
        };
        let made = self.sign_time();
        let (hash, key) = (ticket.hash().to_vec(), ticket.key());
        let record = secret.sign_ticket(id, &self.address, (&hash, &key), &terms, made);
        let hermod_proto::TicketTerms {
            label,
            expires_in,
            uses,
            guest,
            listener,
        } = terms;
        Some(room(RoomRequest::CreateTicket {
            room: id.to_string(),
            hash,
            key,
            label,
            expires_in,
            uses,
            guest,
            listener,
            made,
            signature: record.signature,
        }))
    }

    /// A link to a channel, for the user to share: for an invite-only
    /// one, with a new join ticket that lasts and lets in what `terms`
    /// say.
    pub(super) fn create_link(&mut self, channel: &str, terms: LinkTerms) -> Vec<Out> {
        if !self.has_channel(channel) {
            self.say(format!("{channel} is not in your channels."));
            return Vec::new();
        }
        let (local, hub) = super::channel_parts(channel);
        let domain = hub.map_or_else(|| self.domain.clone(), str::to_ascii_lowercase);
        if !self.is_private(channel) {
            if terms.guest.is_some() || terms.listener {
                self.say(format!(
                    "{} is a public channel: anyone can join it, so a link to it makes nobody a guest or a Listener.",
                    super::channel_words(channel)
                ));
                return Vec::new();
            }
            let link = ChannelLink {
                pin: None,
                domain,
                name: local.to_string(),
                key: None,
                ticket: None,
                local: self.reach_of(channel) == hermod_proto::Reach::Local,
                maker: self.maker_of(channel),
                guest: None,
                listener: false,
            };
            self.emit(super::Event::ChannelLink {
                channel: channel.to_string(),
                private: false,
                link: link.share(self.web.share.as_deref()),
                app_link: None,
                about: String::new(),
            });
            return Vec::new();
        }
        let id = self.channel_id(channel);
        if let Some(problem) = self.cannot_invite(channel, &id) {
            self.say(problem);
            return Vec::new();
        }
        let checked = match terms.ticket_terms() {
            Ok(checked) => checked,
            Err(why) => {
                self.say(why.to_string());
                return Vec::new();
            }
        };
        let ticket = JoinTicket::random();
        let hash = ticket.hash().to_vec();
        // The link says what the ticket makes of whoever joins with it:
        // a guest's device signs for the pass it was shown.
        let Some(staff) = self
            .vault
            .channel_rosters
            .get(&hermod_proto::channel_key(channel))
            .filter(|s| !s.admins.is_empty())
        else {
            self.say("Wait for the channel's verified staff list before making a link.");
            return Vec::new();
        };
        let link = ChannelLink {
            pin: Some(staff.pin.clone()),
            domain,
            name: local.to_string(),
            key: Some(self.channel_room(channel).to_bytes()),
            ticket: Some(ticket.clone()),
            local: self.reach_of(channel) == hermod_proto::Reach::Local,
            maker: self.maker_of(channel),
            guest: checked.guest,
            listener: checked.listener,
        };
        let terms = LinkTerms {
            label: checked.label.clone(),
            ..terms
        };
        let Some(request) = self.create_ticket(&id, &ticket, checked) else {
            return Vec::new();
        };
        self.pending_links.insert(
            hash,
            PendingLink {
                deadline: tokio::time::Instant::now() + super::ANSWER_WAIT,
                room: id,
                then: Then::Link {
                    channel: channel.to_string(),
                    link,
                    terms,
                },
            },
        );
        vec![request]
    }

    /// Why nobody can be invited to `channel` now, said, if so; else a
    /// new ticket for one account, to go in a sealed invitation.
    pub(super) fn invitation_ticket(&mut self, channel: &str) -> Result<Option<JoinTicket>, ()> {
        if !self.is_private(channel) {
            return Ok(None);
        }
        let id = self.channel_id(channel);
        match self.cannot_invite(channel, &id) {
            Some(problem) => {
                self.say(problem);
                Err(())
            }
            None => Ok(Some(JoinTicket::random())),
        }
    }

    /// Sends the sealed invitation `data` to `to` once the channel's
    /// server has taken its ticket, and says `said` then.
    pub(super) fn invite_with_ticket(
        &mut self,
        channel: &str,
        ticket: &JoinTicket,
        to: String,
        data: Vec<u8>,
        said: String,
    ) -> Vec<Out> {
        let id = self.channel_id(channel);
        let hash = ticket.hash().to_vec();
        let Some(request) = self.create_ticket(
            &id,
            ticket,
            hermod_proto::TicketTerms {
                label: Some("Invitation".into()),
                expires_in: Some(hermod_proto::INVITATION_TICKET_DAYS * 86_400),
                uses: Some(1),
                guest: None,
                listener: false,
            },
        ) else {
            return Vec::new();
        };
        self.pending_links.insert(
            hash,
            PendingLink {
                deadline: tokio::time::Instant::now() + super::ANSWER_WAIT,
                room: id,
                then: Then::Invite { to, data, said },
            },
        );
        vec![request]
    }

    /// A ticket alone cannot deliver the invitation. Never retain
    /// sealed invitations or links for a different connection.
    pub(super) fn expire_links(&mut self, all: bool) {
        let now = tokio::time::Instant::now();
        let expired: Vec<_> = self
            .pending_links
            .iter()
            .filter(|(_, p)| all || p.deadline <= now)
            .map(|(k, _)| k.clone())
            .collect();
        for k in expired {
            if let Some(pending) = self.pending_links.remove(&k) {
                self.unfinished_link(pending);
            }
        }
    }

    fn unfinished_link(&mut self, pending: PendingLink) {
        let channel = self.room_name(&pending.room);
        match pending.then{
            Then::Invite{..}=>self.say(format!("An invitation to {channel} was not sent. Check the channel before inviting again.")),
            Then::Link{..}=>self.say(format!("Could not confirm the new link for {channel}. Check the channel's links before making another.")),
        }
    }

    /// The channel's server took a ticket this device made.
    pub(super) fn ticket_created(&mut self, hash: &[u8]) -> Vec<Out> {
        let Some(pending) = self.pending_links.remove(hash) else {
            return Vec::new();
        };
        if pending.deadline <= tokio::time::Instant::now() {
            self.unfinished_link(pending);
            return Vec::new();
        }
        match pending.then {
            Then::Link {
                channel,
                link,
                terms,
            } => {
                let shared = link.share(self.web.share.as_deref());
                self.emit(super::Event::ChannelLink {
                    channel,
                    private: true,
                    app_link: shared.starts_with("https://").then(|| link.to_string()),
                    link: shared,
                    about: link_terms_words(&terms),
                });
                Vec::new()
            }
            Then::Invite { to, data, said } => {
                self.say(said);
                vec![room(RoomRequest::Deliver { to, data })]
            }
        }
    }

    /// The channel's server refused a ticket: what waited for it is
    /// dropped, and the server's words are said.
    pub(super) fn ticket_not_created(&mut self, id: &str) {
        self.pending_links.retain(|_, p| p.room != id);
    }

    /// The private channel `channel`'s room, if its invite links can be
    /// asked about now; otherwise says why not.
    fn links_room(&mut self, channel: &str) -> Option<String> {
        if !self.has_channel(channel) {
            self.say(format!("{channel} is not in your channels."));
            return None;
        }
        let shown = super::channel_words(channel);
        if !self.is_private(channel) {
            self.say(format!(
                "{shown} is a public channel: anyone can join it, and it has no invite links to list or revoke."
            ));
            return None;
        }
        let id = self.channel_id(channel);
        if !self.rooms.get(&id).is_some_and(|r| r.opened) {
            self.say(format!(
                "{shown} is not open right now. Try again when it is."
            ));
            return None;
        }
        Some(id)
    }

    fn admin_of(&self, channel: &str) -> bool {
        self.my_level(channel) >= Some(Level::Admin)
    }

    /// Asks for the channel's open invite links: all of them as one of
    /// its admins or owners, otherwise this account's own.
    pub(super) fn list_links(&mut self, channel: &str) -> Vec<Out> {
        let Some(id) = self.links_room(channel) else {
            return Vec::new();
        };
        let signature = self
            .admin_of(channel)
            .then(|| self.admin_signature(&id, hermod_proto::TICKET_LIST_ACTION))
            .flatten();
        vec![room(RoomRequest::ListTickets {
            room: id,
            signature,
        })]
    }

    pub(super) fn links_listed(&mut self, id: &str, links: Vec<TicketInfo>) {
        let Some(Target::Channel(channel)) = self.rooms.get(id).map(|r| r.conversation.clone())
        else {
            return;
        };
        let links: Vec<TicketInfo> = links
            .into_iter()
            .take(hermod_proto::MOST_JOIN_TICKETS as usize)
            .map(|link| TicketInfo {
                by: one_line(&link.by, 320),
                label: link
                    .label
                    .map(|l| one_line(&l, hermod_proto::MAX_TICKET_LABEL))
                    .filter(|l| !l.is_empty()),
                ..link
            })
            .collect();
        let lines = link_lines(&channel, &links, self.admin_of(&channel), super::unix_now());
        self.emit(super::Event::ChannelLinks {
            channel,
            links,
            lines,
        });
    }

    /// Revokes one invite link: this account's own, or any as one of
    /// the channel's admins or owners.
    pub(super) fn revoke_link(&mut self, channel: &str, link: u64) -> Vec<Out> {
        let Some(id) = self.links_room(channel) else {
            return Vec::new();
        };
        let signature = self
            .admin_of(channel)
            .then(|| self.admin_signature(&id, &hermod_proto::ticket_revoke_action(link)))
            .flatten();
        vec![room(RoomRequest::RevokeTicket {
            room: id,
            id: link,
            signature,
        })]
    }

    /// Revokes every invite link of a channel, as one of its admins or
    /// owners.
    pub(super) fn revoke_links(&mut self, channel: &str) -> Vec<Out> {
        let Some(id) = self.links_room(channel) else {
            return Vec::new();
        };
        let signature = self
            .admin_of(channel)
            .then(|| self.admin_signature(&id, hermod_proto::TICKET_REVOKE_ALL_ACTION))
            .flatten();
        let Some(signature) = signature else {
            self.say(format!(
                "Only Admins and Owners of {} can revoke all its invite links.",
                super::channel_words(channel)
            ));
            return Vec::new();
        };
        self.revoking_all.insert(id.clone());
        vec![room(RoomRequest::RevokeTickets {
            room: id,
            signature,
        })]
    }

    pub(super) fn links_revoked(&mut self, id: &str, count: u32) {
        let Some(Target::Channel(channel)) = self.rooms.get(id).map(|r| r.conversation.clone())
        else {
            return;
        };
        let shown = super::channel_words(&channel);
        let all = self.revoking_all.remove(id);
        self.say(match (all, count) {
            (true, 0) => format!("{shown} has no open invite links."),
            (true, 1) => format!(
                "Revoked 1 invite link to {shown}. Its key did not change, nobody is banned, and its members stay."
            ),
            (true, n) => format!(
                "Revoked {n} invite links to {shown}. Its key did not change, nobody is banned, and its members stay."
            ),
            (false, _) => format!(
                "Revoked that invite link to {shown}. Nobody can join with it now. Those who joined with it stay."
            ),
        });
    }

    /// The channel's server did not let this account in: it is not a
    /// member, and its join ticket, or the lack of one, did not do.
    pub(super) fn ticket_refused(&mut self, id: &str, why: TicketRefusal) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        // A bare reopen can still be in flight when the person brings
        // a fresh invitation. Needed answers only an Open without an
        // acceptance. It cannot settle the new signed attempt.
        if why == TicketRefusal::Needed
            && self.vault.join_tickets.get(id).is_some_and(|t| {
                t.again && hermod_proto::JoinTicket::from_text(&t.ticket).is_some()
            })
            && self.keys.secret().is_some()
            && self.private_room(id)
        {
            return Vec::new();
        }
        self.cancel_rules(id);
        self.room_gone(id);
        if let Some(r) = self.rooms.get_mut(id) {
            r.opened = false;
        }
        let shown = super::channel_words(&name);
        let Some(pending) = self.vault.join_tickets.get(id).cloned() else {
            // A channel this account was in: it stays in the list, with
            // its history, and opens with a new invite.
            if self.ticket_said.insert(id.to_string()) {
                self.say(format!(
                    "{shown} did not open: this account is no longer one of its members. Ask one of its Admins for a new invite link, and join with it."
                ));
            }
            // What the account showed to come into the channel's group
            // is of no use to someone who is no member.
            self.join_notes.remove(id);
            self.join_accepts.remove(id);
            let room = id.to_string();
            return self.edit(move |v| {
                v.move_passes.remove(&room);
            });
        };
        self.say(ticket_refused_words(&shown, why, pending.invited));
        if pending.again {
            // One this account was in before: it stays in the list,
            // closed, with its history.
            self.ticket_said.insert(id.to_string());
            let room = id.to_string();
            return self.edit(move |v| {
                v.join_tickets.remove(&room);
            });
        }
        // One this account never got into: it goes from the list.
        self.rooms.remove(id);
        self.keys.forget(id);
        let room = id.to_string();
        self.edit(move |v| {
            v.join_tickets.remove(&room);
            super::channels::forget_channel(v, &name, &room);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_link_says_how_long_it_lasts_and_how_many_it_lets_in() {
        assert_eq!(
            link_terms_words(&LinkTerms::default()),
            "It lasts 7 days and lets 25 people in."
        );
        let terms = |expires_in, uses| LinkTerms {
            expires_in,
            uses,
            label: None,
            guest: None,
            listener: false,
        };
        let pass = |guest, listener| LinkTerms {
            guest,
            listener,
            ..LinkTerms::default()
        };
        assert_eq!(
            link_terms_words(&pass(Some(86_400), false)),
            "It lasts 7 days and lets 25 people in. Whoever joins with it is a guest for 1 day."
        );
        assert_eq!(
            link_terms_words(&pass(None, true)),
            "It lasts 7 days and lets 25 people in. Whoever joins with it only listens."
        );
        assert_eq!(
            link_terms_words(&pass(Some(3600), true)),
            "It lasts 7 days and lets 25 people in. Whoever joins with it is a guest for 1 hour, and only listens."
        );
        assert_eq!(
            link_terms_words(&terms(Some(3600), Some(1))),
            "It lasts 1 hour and lets 1 person in."
        );
        assert_eq!(
            link_terms_words(&terms(Some(86_400), None)),
            "It lasts 1 day and lets any number of people in."
        );
        assert_eq!(
            link_terms_words(&terms(None, Some(5))),
            "It does not end and lets 5 people in."
        );
        assert_eq!(
            link_terms_words(&terms(Some(2700), Some(5))),
            "It lasts 45 minutes and lets 5 people in."
        );
        // What the apps offer is what the default is among.
        assert!(
            LINK_LASTS
                .iter()
                .any(|(s, _)| *s == LinkTerms::default().expires_in)
        );
        assert!(
            LINK_USES
                .iter()
                .any(|(n, _)| *n == LinkTerms::default().uses)
        );
    }

    #[test]
    fn open_links_read_as_a_line_each() {
        let link = |id, label: Option<&str>, expires_at, uses_left, used| TicketInfo {
            id,
            by: "kim@example.org".into(),
            label: label.map(str::to_string),
            created_at: 1000,
            expires_at,
            uses_left,
            used,
            guest: None,
            listener: false,
        };
        let pass = TicketInfo {
            guest: Some(7 * 86_400),
            listener: true,
            ..link(15, Some("Open day"), None, Some(5), 0)
        };
        assert_eq!(
            link_line(&pass, 1000),
            "Link 15: made by kim@example.org, label Open day, guest pass for 7 days, listen-only, does not end, 5 uses left, not used yet."
        );
        let links = [
            link(12, Some("Choir"), Some(1000 + 6 * 86_400 + 5), Some(3), 2),
            link(13, None, None, None, 0),
            link(14, None, Some(1030), Some(1), 1),
        ];
        let lines = link_lines("Den", &links, true, 1000);
        assert_eq!(
            lines,
            [
                "Den has 3 open invite links:",
                "Link 12: made by kim@example.org, label Choir, ends in 6 days, 3 uses left, used 2 times.",
                "Link 13: made by kim@example.org, does not end, any number of uses, not used yet.",
                "Link 14: made by kim@example.org, ends in less than a minute, 1 use left, used 1 time.",
            ]
        );
        assert_eq!(
            link_lines("#Den@example.net", &links[..1], false, 1000)[0],
            "You have 1 open invite link to Den on example.net:"
        );
        assert_eq!(
            link_lines("Den", &[], true, 0),
            ["Den has no open invite links."]
        );
        assert_eq!(
            link_lines("Den", &[], false, 0),
            ["You have no open invite links to Den."]
        );
    }

    #[test]
    fn a_refused_invite_says_why_and_whom_to_ask() {
        assert_eq!(
            ticket_refused_words("Den", TicketRefusal::Expired, false),
            "This invite link has expired. Ask one of the Admins of Den for a new one."
        );
        assert_eq!(
            ticket_refused_words("Den", TicketRefusal::UsedUp, false),
            "This invite link has been used up. Ask one of the Admins of Den for a new one."
        );
        assert_eq!(
            ticket_refused_words("Den on example.net", TicketRefusal::Unknown, true),
            "This invite no longer works. Ask one of the Admins of Den on example.net for a new one."
        );
        assert!(
            ticket_refused_words("Den", TicketRefusal::Needed, false)
                .starts_with("This invite link is not complete, and lets nobody in.")
        );
        // A ticket waiting in the vault is not shown.
        let pending = PendingTicket::new(Some(&JoinTicket::random()), true);
        assert!(!format!("{pending:?}").contains(&pending.ticket));
    }
}
