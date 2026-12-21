//! Channel moderation on this device: who the channel's admins are, its
//! signed rules, and what admins can do with them.
//!
//! A channel's admins are named, with their accounts' identity keys, in a
//! chain of signed rosters. Each admin signs what they do with their own
//! identity key, so another server, or a member, can check it without
//! trusting the server that keeps it, and can tell which admin did it.
//! Bans and server rules are enforced here, by every member: anyone they
//! rule out is taken out of the encrypted group.

use hermod_e2ee::AccountSecret;
use hermod_proto::RoomRequest;
use hermod_proto::moderation::{
    Admin, ChannelState, Level, Listed, MAX_KEPT, NextRoster, Policy, RosterPin, SignedRoster,
};

use super::{Mic, Out, Session, Speaker, Target, room};

/// How long after saying that a server's staff keep this account out of
/// public channels it is not said again: the channels open at the time
/// are closed one after another.
const RESTRICTED_QUIET: std::time::Duration = std::time::Duration::from_secs(10);

/// The newest roster of a channel's admins this account accepted: kept in
/// the vault, so every device follows the channel's chain of rosters on
/// from it, and knows the admins' keys before the server says anything.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct TrustedRoster {
    pub pin: RosterPin,
    pub admins: Vec<Admin>,
}

impl TrustedRoster {
    /// A move to a public room needs signed rules bound to that
    /// destination. The lookup's original Owner signature alone proves
    /// the predecessor, not the wider reach.
    pub(super) fn authorizes_open(
        &self,
        state: &ChannelState,
        room: &str,
        host: &str,
        private: bool,
    ) -> bool {
        state.admins_at(Some(&self.pin), host, private).is_some()
            && (private
                || self.pin.origin == room
                || state
                    .rules_for(room, Some(&self.pin))
                    .is_some_and(|p| !p.private && p.local_to.is_none()))
    }
}

#[test]
fn widening_a_public_channel_needs_signed_rules_for_the_destination() {
    let host = "example.org";
    let local = hermod_proto::channel_room_id("Den", host, hermod_proto::Reach::Local);
    let destination = hermod_proto::channel_room_id("Den", host, hermod_proto::Reach::Federated);
    let owner = AccountSecret::generate();
    let first = NextRoster::first(&local).roster(vec![Admin {
        address: "Sam@example.org".into(),
        key: owner.identity_key(),
        level: Level::Owner,
    }]);
    let mut state = ChannelState::start(&local, owner.sign_roster(&first)).unwrap();
    let known = lookup_roster(&state, &local, host, None).unwrap();
    assert!(known.authorizes_open(&state, &local, host, false));
    assert!(!known.authorizes_open(&state, &destination, host, false));
    let mut policy = Policy {
        room: destination.clone(),
        version: 2,
        roster: 1,
        local_to: Some(host.to_string()),
        ..Default::default()
    };
    state.policy = Some(owner.sign_policy(&policy));
    assert!(!known.authorizes_open(&state, &destination, host, false));
    policy.local_to = None;
    state.policy = Some(owner.sign_policy(&policy));
    assert!(known.authorizes_open(&state, &destination, host, false));
}

/// A signed lookup can introduce a channel, never reset its saved pin.
pub(super) fn lookup_roster(
    state: &ChannelState,
    origin: &str,
    host: &str,
    known: Option<&TrustedRoster>,
) -> Option<TrustedRoster> {
    let checked = match known {
        Some(staff) => state.admins_at(Some(&staff.pin), host, false),
        None => state.public_start(origin, host),
    }?;
    Some(TrustedRoster {
        // Until the first open ties this pin to the channel state, the
        // lookup alone grants no roles or power to discard local history.
        pin: checked.pin,
        admins: vec![],
    })
}

#[test]
fn a_missing_or_different_start_does_not_introduce_staff() {
    let host = "example.org";
    let origin = hermod_proto::channel_room_id("Den", host, hermod_proto::Reach::Federated);
    let make = || {
        let owner = AccountSecret::generate();
        let first = NextRoster::first(&origin).roster(vec![Admin {
            address: "Kim@example.org".into(),
            key: owner.identity_key(),
            level: Level::Owner,
        }]);
        ChannelState::start(&origin, owner.sign_roster(&first)).unwrap()
    };
    let state = make();
    let pin = lookup_roster(&state, &origin, host, None).unwrap();
    assert!(pin.admins.is_empty());
    assert!(lookup_roster(&ChannelState::default(), &origin, host, None).is_none());
    assert!(lookup_roster(&state, "other", host, None).is_none());
    assert!(lookup_roster(&state, &origin, host, Some(&pin)).is_some());
    assert!(lookup_roster(&make(), &origin, host, Some(&pin)).is_none());
}

/// What this device knows of a channel's moderation in this session. Who
/// its admins are is in the vault ([`TrustedRoster`]).
#[derive(Debug, Clone, Default)]
pub(super) struct ChannelInfo {
    /// Keep the signed chain alongside the checked effective rules.
    pub signed: ChannelState,
    /// The number of the roster the rules must be signed under; 0 while
    /// the channel has no admins that this device knows of.
    pub roster: u64,
    /// Where the next roster goes in the channel's chain. Only there when
    /// the server's chain is the one this device follows: without it no
    /// admin action is signed.
    pub next: Option<NextRoster>,
    /// The server's chain of rosters did not follow from the one this
    /// account accepted, and the user was told.
    pub broken: bool,
    /// The rules, as signed by one of the admins.
    pub rules: Option<Policy>,
    /// The longest turn, in seconds.
    pub talk_limit: u32,
    /// The server gave older rules than this account has seen, or none,
    /// and no newer ones are known here: a ban may be missing from them,
    /// so no audio goes to the channel until they come.
    pub missing: bool,
}

/// A change to a channel's rules. Kept until the server takes it, so
/// that if another admin changed the rules first it can be made again on
/// top of theirs. Each one gives the same result when made twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RuleChange {
    TalkLimit(u32),
    Ban(String),
    Unban(String),
    /// Someone on the staff, new or at a new level: their address,
    /// identity key and level.
    SetStaff(Admin),
    RemoveAdmin(String),
    /// Nothing but a new version: a new channel's first rules.
    Start,
    History(hermod_proto::Retention),
    NewcomerHistory(hermod_proto::moderation::NewcomerHistory),
    GuestHistory(bool),
    Quality(Option<hermod_proto::moderation::QualityRange>),
    /// The hash of the sealed welcome message, or none.
    Welcome(Option<Vec<u8>>),
    /// One more server the channel takes people from. If the channel had
    /// no list, the list starts with `home`, the channel's own server
    /// and this account's, and the servers of its staff.
    AllowServer {
        server: String,
        home: Vec<String>,
    },
    /// A server taken off the channel's list, with its people on the
    /// staff.
    RemoveServer(String),
    /// No list: the channel takes people from any server.
    AnyServer,
    /// Whether members may send reports to the channel's staff.
    Reports(bool),
    /// Whether members who are not on the staff may invite people to
    /// an invite-only channel.
    MemberInvites(bool),
    /// Whether people who see the channel on the public list may ask to
    /// join it.
    JoinRequests(bool),
    /// Someone made a Listener, or a full member again: their address.
    /// The rules list a mark of it.
    Listener(String, bool),
    /// A guest made a member whose time does not end, and when: their
    /// address. A pass they signed for before then takes them out of
    /// nothing.
    Kept(String, u64),
}

/// Puts `domain` on a list of servers, in lower case, once.
fn list_server(servers: &mut Vec<String>, domain: &str) {
    let domain = domain.trim().to_ascii_lowercase();
    if !domain.is_empty() && !servers.contains(&domain) {
        servers.push(domain);
    }
}

impl RuleChange {
    /// Whether the one setting this change sets is not what it was in
    /// `base`, in `newest`: another admin changed it in between. Only
    /// settings with one value: a change to a list (bans, staff,
    /// servers, Listeners) is made again on top.
    fn moved_under(&self, base: &Policy, newest: &Policy) -> bool {
        match self {
            RuleChange::TalkLimit(_) => base.talk_limit != newest.talk_limit,
            RuleChange::History(_) => base.history != newest.history,
            RuleChange::NewcomerHistory(_) => {
                base.history_for_newcomers != newest.history_for_newcomers
            }
            RuleChange::GuestHistory(_) => base.guest_history != newest.guest_history,
            RuleChange::Quality(_) => base.quality != newest.quality,
            RuleChange::Welcome(_) => base.welcome != newest.welcome,
            RuleChange::Reports(_) => base.no_reports != newest.no_reports,
            RuleChange::MemberInvites(_) => base.no_member_invites != newest.no_member_invites,
            RuleChange::JoinRequests(_) => base.no_join_requests != newest.no_join_requests,
            _ => false,
        }
    }

    /// What is said when another admin's change to the same setting of
    /// channel `name` came first ([`Self::moved_under`]), with what it is
    /// now where that is short.
    fn lost_words(&self, name: &str, newest: &Policy) -> Option<String> {
        let changed = match self {
            RuleChange::TalkLimit(_) if newest.talk_limit == 0 => {
                format!("set {name} back to the server's talk time limit")
            }
            RuleChange::TalkLimit(_) => format!(
                "changed the talk time limit of {name} to {} seconds",
                newest.talk_limit
            ),
            RuleChange::History(_) => format!("changed how long {name} keeps its history"),
            RuleChange::NewcomerHistory(_) => {
                format!("changed how far back people who join {name} can read and hear")
            }
            RuleChange::GuestHistory(_) => format!(
                "{} history for guests of {name}",
                if newest.guest_history {
                    "turned on"
                } else {
                    "turned off"
                }
            ),
            RuleChange::Quality(_) => format!("changed the voice quality of {name}"),
            RuleChange::Welcome(_) => format!("changed the welcome message of {name}"),
            RuleChange::Reports(_) => format!(
                "{} reports to the staff of {name}",
                if newest.no_reports {
                    "turned off"
                } else {
                    "turned on"
                }
            ),
            RuleChange::MemberInvites(_) => format!(
                "{} members inviting people to {name}",
                if newest.no_member_invites {
                    "turned off"
                } else {
                    "turned on"
                }
            ),
            RuleChange::JoinRequests(_) => format!(
                "{} requests to join {name}",
                if newest.no_join_requests {
                    "turned off"
                } else {
                    "turned on"
                }
            ),
            _ => return None,
        };
        Some(format!("Someone else {changed}. Yours was not saved."))
    }

    /// Makes the change to the rules and to the list of admins.
    fn apply(&self, p: &mut Policy, admins: &mut Vec<Admin>) {
        use hermod_proto::same_address;
        match self {
            RuleChange::TalkLimit(seconds) => p.talk_limit = *seconds,
            RuleChange::Ban(address) => {
                if !p.banned.iter().any(|b| same_address(b, address)) {
                    p.banned.push(address.clone());
                }
                // A ban of a whole server takes its people off the staff.
                admins.retain(|a| !hermod_proto::moderation::ban_covers(address, &a.address));
            }
            RuleChange::Unban(address) => p.banned.retain(|b| !same_address(b, address)),
            RuleChange::SetStaff(admin) => {
                match admins
                    .iter_mut()
                    .find(|a| a.key == admin.key || same_address(&a.address, &admin.address))
                {
                    Some(a) if a.key == admin.key => a.level = admin.level,
                    // Another key at that address: theirs is the one
                    // checked now.
                    Some(a) => *a = admin.clone(),
                    None => admins.push(admin.clone()),
                }
            }
            RuleChange::RemoveAdmin(address) => {
                admins.retain(|a| !same_address(&a.address, address))
            }
            RuleChange::Start => {}
            RuleChange::History(r) => p.history = Some(*r),
            RuleChange::NewcomerHistory(n) => p.history_for_newcomers = Some(*n),
            RuleChange::GuestHistory(on) => p.guest_history = *on,
            RuleChange::Quality(range) => p.quality = *range,
            RuleChange::Welcome(hash) => p.welcome = hash.clone(),
            RuleChange::AllowServer { server, home } => {
                if p.servers.is_empty() {
                    // The list starts: nobody on the staff is shut out
                    // by it.
                    for domain in home {
                        list_server(&mut p.servers, domain);
                    }
                    for admin in admins.iter() {
                        if let Some(domain) = hermod_proto::split_address(&admin.address).1 {
                            list_server(&mut p.servers, domain);
                        }
                    }
                }
                list_server(&mut p.servers, server);
            }
            RuleChange::RemoveServer(server) => {
                // Another admin may have deleted the list meanwhile.
                if !p.servers.is_empty() {
                    p.servers.retain(|s| !s.eq_ignore_ascii_case(server));
                    admins.retain(|a| {
                        hermod_proto::split_address(&a.address)
                            .1
                            .is_none_or(|d| !d.eq_ignore_ascii_case(server))
                    });
                }
            }
            RuleChange::AnyServer => p.servers.clear(),
            RuleChange::Reports(taken) => p.no_reports = !taken,
            RuleChange::MemberInvites(may) => p.no_member_invites = !may,
            RuleChange::JoinRequests(taken) => p.no_join_requests = !taken,
            RuleChange::Listener(address, on) => {
                let mark = hermod_proto::moderation::listener_mark(address);
                p.listeners.retain(|l| *l != mark);
                if *on {
                    p.listeners.push(mark);
                }
            }
            RuleChange::Kept(address, since) => {
                // One entry for an account: the newest. No entry
                // goes for its age: what an account signed to listen
                // never ends, so what frees it must not either. When
                // the list is full the oldest go.
                p.kept.retain(|k| !same_address(&k.address, address));
                let room = p.kept.len().saturating_sub(MAX_KEPT - 1);
                p.kept.drain(..room);
                p.kept.push(Listed {
                    address: address.clone(),
                    since: *since,
                });
            }
        }
    }
}

/// How often changes are made again on top of other admins' newer rules
/// before giving up.
const MAX_RULE_RETRIES: u32 = 3;

/// This device's rule changes for one channel that the server has not
/// taken yet. Only one set is in flight at a time, so a change is never
/// built on rules another admin has already replaced.
#[derive(Debug, Default)]
pub(super) struct PendingRules {
    pub(super) deadline: Option<tokio::time::Instant>,
    changes: Vec<QueuedRule>,
    sent: Option<SentRules>,
    retries: u32,
    /// Say the summary once our edits settle, including any retry.
    show: bool,
}

#[derive(Debug)]
struct QueuedRule {
    change: RuleChange,
    words: Option<String>,
    rekey: bool,
}

#[derive(Debug)]
struct SentRules {
    /// Only a lost connection can substitute an Opened state for the
    /// original receipt. Ordinary refreshes race replies on this session.
    previous_connection: bool,
    edit: hermod_proto::binding::Id,
    policy: hermod_proto::moderation::SignedPolicy,
    staff: Option<hermod_proto::moderation::SignedRoster>,
    count: usize,
    request: &'static str,
    /// The checked rules before this edit, for conflicts or refusal.
    base: Option<Policy>,
}

impl PendingRules {
    pub(super) fn connection_lost(&mut self) {
        if let Some(sent) = &mut self.sent {
            sent.previous_connection = true;
        }
    }

    /// Changes are waiting or on their way.
    pub(super) fn is_busy(&self) -> bool {
        self.sent.is_some() || !self.changes.is_empty()
    }
}

/// A moderation command, for the channel named.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Moderate {
    /// The longest turn, in seconds; 0 for the server's.
    TalkLimit(u32),
    /// Put someone out now; they can come back.
    Kick(String),
    /// Put someone out of an invite-only channel and move the channel
    /// to a new key at once. The move's ticket is sealed for the
    /// members who are left, and the tickets of the room the channel
    /// leaves are for nothing in the new one: so the channel's server
    /// cannot let them back in, as it could after a kick alone, with
    /// the ticket they once joined with. They come back only with a
    /// new invite link.
    KickRekey(String),
    /// Put someone out and keep them out.
    Ban(String),
    Unban(String),
    /// Put someone on the channel's staff at a level, or change theirs;
    /// `None` takes them off. Their identity key goes on the roster.
    Staff(String, Option<Level>),
    /// Close the channel for everyone: owners only.
    Close,
    /// How long the server keeps the channel's history.
    History(hermod_proto::Retention),
    /// How far back people who join can read and hear (**History for
    /// newcomers**).
    NewcomerHistory(hermod_proto::moderation::NewcomerHistory),
    /// Whether guests get the history newcomers get (**Guests get it
    /// too**).
    GuestHistory(bool),
    /// The least and most voice quality members send at; `None` for any.
    Quality(Option<hermod_proto::moderation::QualityRange>),
    /// What people joining are told; empty for nothing.
    Welcome(String),
    /// Open a channel that lives on its own server only to other
    /// servers: it moves to a new room, and its address changes from
    /// `&General` to `#General@example.org`. Owners only. Nothing makes
    /// it local again.
    OpenToServers,
    /// Take people from a server, by its domain. The first one starts
    /// the channel's list of servers: from then on only people on the
    /// servers on it can be in the channel.
    AllowServer(String),
    /// Take a server off the channel's list of servers.
    RemoveServer(String),
    /// Delete the channel's list of servers: it takes people from any
    /// server.
    AnyServer,
    /// Whether members may send reports to the channel's staff.
    Reports(bool),
    /// Whether members who are not on the staff may invite people to
    /// an invite-only channel.
    MemberInvites(bool),
    /// Put an invite-only channel on its server's public list, with a
    /// short description, or change the description: owners only. The
    /// server and everyone who sees the list learn the channel's name
    /// and the description.
    List {
        description: Option<String>,
    },
    /// Take the channel off the public list: owners only.
    Unlist,
    /// Whether people who see the channel on the public list may ask to
    /// join it.
    JoinRequests(bool),
    /// Make someone a Listener, who hears and reads and does not talk,
    /// write or react, or a full member again.
    Listener(String, bool),
    /// Make a guest a member whose time does not end.
    KeepGuest(String),
    /// Say who the admins are and what the rules are.
    Show,
}

impl Moderate {
    /// The least level on a channel's staff that may do this. Choosing
    /// staff needs an admin, and an owner for anyone above a moderator.
    pub fn needs(&self) -> Level {
        match self {
            Moderate::Show | Moderate::Kick(_) => Level::Moderator,
            Moderate::TalkLimit(_)
            | Moderate::KickRekey(_)
            | Moderate::Ban(_)
            | Moderate::Unban(_)
            | Moderate::History(_)
            | Moderate::NewcomerHistory(_)
            | Moderate::GuestHistory(_)
            | Moderate::Quality(_)
            | Moderate::Welcome(_)
            | Moderate::AllowServer(_)
            | Moderate::RemoveServer(_)
            | Moderate::AnyServer
            | Moderate::Reports(_)
            | Moderate::MemberInvites(_)
            | Moderate::JoinRequests(_)
            | Moderate::Listener(..)
            | Moderate::KeepGuest(_)
            | Moderate::Staff(..) => Level::Admin,
            Moderate::OpenToServers
            | Moderate::List { .. }
            | Moderate::Unlist
            | Moderate::Close => Level::Owner,
        }
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(super) fn channel_id(&self, channel: &str) -> String {
        self.channel_room(channel).id()
    }

    fn channel_key(channel: &str) -> String {
        hermod_proto::channel_key(channel)
    }

    /// The admins this account trusts for `channel`: the newest roster it
    /// accepted.
    pub(super) fn channel_admins(&self, channel: &str) -> Vec<Admin> {
        self.vault
            .channel_rosters
            .get(&Self::channel_key(channel))
            .map(|t| t.admins.clone())
            .unwrap_or_default()
    }

    /// The identity keys of the admins trusted for the channel in room
    /// `id`; none for a contact's room.
    pub(super) fn admin_keys(&self, id: &str) -> Vec<Vec<u8>> {
        match self.rooms.get(id).map(|r| &r.conversation) {
            Some(Target::Channel(name)) => self
                .channel_admins(name)
                .into_iter()
                .map(|a| a.key)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// This account's level on `channel`'s staff: its identity key on the
    /// roster trusted for it.
    pub(super) fn my_level(&self, channel: &str) -> Option<Level> {
        let mine = self.keys.secret().map(|s| s.identity_key())?;
        self.channel_admins(channel)
            .iter()
            .find(|a| a.key == mine)
            .map(|a| a.level)
    }

    /// Whether this account is on `channel`'s staff at any level.
    pub(super) fn is_admin_of(&self, channel: &str) -> bool {
        self.my_level(channel).is_some()
    }

    /// The level of whoever is at `address` on `channel`'s staff.
    fn level_of(&self, channel: &str, address: &str) -> Option<Level> {
        self.channel_admins(channel)
            .iter()
            .find(|a| hermod_proto::same_address(&a.address, address))
            .map(|a| a.level)
    }

    /// The account secret to sign admin actions in room `id` with: there
    /// when this account is an admin of the channel and the server's chain
    /// of rosters is the one this device follows.
    pub(super) fn acting_admin(&self, id: &str) -> Option<AccountSecret> {
        let r = self.rooms.get(id)?;
        let Target::Channel(name) = &r.conversation else {
            return None;
        };
        r.channel.as_ref()?.next.as_ref()?;
        if !self.is_admin_of(name) {
            return None;
        }
        self.keys.secret().cloned()
    }

    /// The rules this device trusts for the room, if it is a channel's.
    pub(super) fn channel_rules(&self, id: &str) -> Option<Policy> {
        self.rooms.get(id)?.channel.as_ref()?.rules.clone()
    }

    /// For a channel this device is an admin of: the signature that lets
    /// a turn take the floor from whoever has it.
    pub(super) fn takeover(&self, id: &str) -> Option<Vec<u8>> {
        self.admin_signature(id, "talk")
    }

    /// This account's admin signature on `action` in a channel, if it is
    /// an admin there.
    pub(super) fn admin_signature(&self, id: &str, action: &str) -> Option<Vec<u8>> {
        let secret = self.acting_admin(id)?;
        let challenge = self.challenge.as_ref()?;
        Some(self.staff_signature(&secret, challenge, id, action))
    }

    /// `admin`'s signed `kind` of action on the account at `address` in
    /// room `id`, bound to the group and epoch this device is at: the
    /// server checks it, and every member's device checks it again
    /// ([`hermod_proto::due::SignedChannelAction`]). None while this
    /// device is not in the room's group.
    pub(super) fn channel_action(
        &mut self,
        id: &str,
        admin: &AccountSecret,
        address: &str,
        kind: hermod_proto::due::ActionKind,
    ) -> Option<hermod_proto::due::SignedChannelAction> {
        let (group, epoch) = self.keys.group_epoch(id)?;
        Some(admin.sign_channel_action(id, (&group, epoch), address, kind, self.sign_time()))
    }

    /// `admin`'s signature on `action` in room `id`, as its server
    /// takes it. For a channel that another server hosts it also covers
    /// that server, this account's address and the time, so this
    /// account's own server, which passes it on, can use it for nothing
    /// else.
    pub(super) fn staff_signature(
        &self,
        admin: &AccountSecret,
        challenge: &[u8],
        id: &str,
        action: &str,
    ) -> Vec<u8> {
        match self.rooms.get(id).and_then(|r| r.hub.as_deref()) {
            Some(hub) => admin.sign_remote_admin_action(
                challenge,
                id,
                (&hub.to_ascii_lowercase(), &self.address),
                self.sign_time(),
                action,
            ),
            None => admin.sign_admin_action(challenge, id, action),
        }
    }

    /// This account's admin signature for deleting the stored item `seq`
    /// of room `id`. The server that hosts a channel elsewhere numbers
    /// the item itself, so for it the signature names the item by
    /// `sealed`, the hash of what the servers keep of it: this
    /// account's own server passes the request on, and cannot point it
    /// at another item. None there if this device did not note the hash.
    pub(super) fn remove_signature(
        &self,
        id: &str,
        seq: u64,
        sealed: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        let elsewhere = self.rooms.get(id).is_some_and(|r| r.hub.is_some());
        if elsewhere {
            let action = hermod_proto::keys::remote_remove_action(sealed?);
            self.admin_signature(id, &action)
        } else {
            self.admin_signature(id, &format!("remove {seq}"))
        }
    }

    /// The first roster of a channel made in `room`, naming this account
    /// as its one admin, with what to remember of it.
    pub(super) fn first_roster(&self, room: &str) -> Option<(SignedRoster, TrustedRoster)> {
        let secret = self.keys.secret()?;
        let admins = vec![Admin {
            address: self.address.clone(),
            key: secret.identity_key(),
            level: Level::Owner,
        }];
        let signed = secret.sign_roster(&NextRoster::first(room).roster(admins.clone()));
        let pin = RosterPin {
            origin: room.to_string(),
            index: 1,
            hash: signed.hash().to_vec(),
        };
        Some((signed, TrustedRoster { pin, admins }))
    }

    /// The channel `name` was made from `query`: this account is its admin.
    pub(super) fn channel_created(&mut self, query: &str, name: &str) -> Vec<Out> {
        let Some(trusted) = self.creating.remove(query) else {
            return Vec::new();
        };
        let key = Self::channel_key(name);
        self.edit(move |v| {
            v.channel_rosters.insert(key.clone(), trusted.clone());
        })
    }

    /// The server told us a channel's admins and rules, on opening its
    /// room or when they changed.
    pub(super) fn channel_state(
        &mut self,
        id: &str,
        state: Option<ChannelState>,
        talk_limit: u32,
    ) -> Vec<Out> {
        if let Some(r) = self.rooms.get_mut(id) {
            r.talk_limit = talk_limit;
        }
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        let key = Self::channel_key(&name);
        let mut out = Vec::new();
        let state = state.unwrap_or_default();
        let before = self
            .rooms
            .get(id)
            .and_then(|r| r.channel.clone())
            .unwrap_or_default();
        let was_level = self.my_level(&name);
        let staff_before = self.channel_admins(&name);
        // A lookup, a local creation or an invitation supplies the pin.
        // A room event cannot establish its own authority.
        let trusted = self.vault.channel_rosters.get(&key).cloned();
        let host = self
            .rooms
            .get(id)
            .and_then(|r| r.hub.as_deref())
            .unwrap_or(&self.domain);
        let found = trusted
            .as_ref()
            .and_then(|t| state.admins_at(Some(&t.pin), host, self.private_room(id)));
        // Who made it: the owner who signed its first staff list, where
        // the lists kept still start there and check out.
        if found.is_some()
            && let Some(maker) = state.maker()
            && self.vault.channel_makers.get(&key) != Some(&maker)
        {
            let k = key.clone();
            out.extend(self.edit(move |v| {
                v.channel_makers.insert(k.clone(), maker.clone());
            }));
            // Its row says who made it.
            self.lists_changed();
        }
        let mut broken = false;
        let (admins, roster, next) = match (found, trusted) {
            (Some(found), trusted) => {
                if trusted
                    .as_ref()
                    .is_none_or(|t| t.pin != found.pin || t.admins != found.roster.admins)
                {
                    let newest = TrustedRoster {
                        pin: found.pin.clone(),
                        admins: found.roster.admins.clone(),
                    };
                    let k = key.clone();
                    out.extend(self.edit(move |v| {
                        v.channel_rosters.insert(k.clone(), newest.clone());
                    }));
                }
                let next = found.next();
                (found.roster.admins, found.roster.index, next)
            }
            (None, None) => {
                if !state.rosters.is_empty() {
                    tracing::warn!(channel = %name, "a list of admins that does not check out");
                }
                (Vec::new(), 0, None)
            }
            (None, Some(known)) => {
                broken = true;
                tracing::warn!(channel = %name, "admins that do not follow from the known ones");
                if !before.broken {
                    self.say(format!(
                        "The server gave {name} a staff list that does not follow from the one you knew, so it and its rules are ignored."
                    ));
                }
                (known.admins, known.pin.index, None)
            }
        };
        let rules = next
            .as_ref()
            .zip(state.policy.as_ref())
            .and_then(|(_, p)| p.open(&admins, roster))
            .filter(|p| p.room == id);
        // Rules never go back to an older version: not to one older than
        // this session has, nor than this account has accepted before, on
        // any device (the vault keeps that). Once there were rules, none
        // is not taken either. Otherwise the server could undo a ban.
        let seen = self.vault.rules_versions.get(&key).copied();
        let incoming = rules.as_ref().map(|p| p.version);
        let (rules, rolled_back) = match (rules, before.rules.clone()) {
            (Some(new), old) if seen.is_some_and(|v| new.version < v) => (old, true),
            (None, old) if seen.is_some() => (old, true),
            (Some(new), Some(old)) if new.version < old.version => (Some(old), false),
            (new, old) => (new.or(old), false),
        };
        let missing = seen.is_some_and(|v| rules.as_ref().is_none_or(|r| r.version < v));
        if rolled_back {
            tracing::warn!(channel = %name, ?incoming, ?seen, "channel rules rolled back");
            if missing && !before.missing {
                self.say(format!(
                    "The server gave {name} older rules than you have seen, or none, perhaps to undo a ban. Nothing you say goes to {name} until the newest rules come back."
                ));
            } else if !missing && !before.missing && incoming.is_some() {
                self.say(format!(
                    "The server gave {name} older rules than you have seen, so they are ignored."
                ));
            }
        } else if let Some(version) = incoming
            && rules.as_ref().is_some_and(|r| r.version == version)
            && seen.is_none_or(|v| version > v)
        {
            // The newest rules accepted, remembered for every device.
            let k = key.clone();
            out.extend(self.edit(move |v| {
                let at = v.rules_versions.entry(k.clone()).or_default();
                *at = (*at).max(version);
            }));
        }
        let first_rules = rules.is_none() && seen.is_none();
        if let Some(r) = self.rooms.get_mut(id) {
            r.channel = Some(super::moderation::ChannelInfo {
                signed: state.clone(),
                roster,
                next,
                broken,
                rules,
                talk_limit,
                missing,
            });
        }
        // A change arrives before the matching group announcement.
        // Apply restrictions immediately. Announce restored access only
        // after the group is checked under the new signed rules.
        if before.signed != state
            && let Some(room) = self.rooms.get_mut(id)
            && room.opened
            && !room.fetching
            && let Some(refresh) = room.group.refresh_rules(id)
        {
            room.clean = false;
            self.keys.hold_output(id);
            out.extend(self.pause_speech(id));
            out.push(refresh);
        }
        self.listener_told(id);
        // The lists say whether a channel takes reports to its staff.
        let takes_none = |rules: Option<&Policy>| rules.is_some_and(|r| r.no_reports);
        if takes_none(before.rules.as_ref()) != takes_none(self.channel_rules(id).as_ref()) {
            self.lists_changed();
        }
        let quality_now = self.channel_rules(id).and_then(|r| r.quality);
        if let Some(earlier) = &before.rules
            && earlier.quality != quality_now
        {
            self.say(format!(
                "Voice in {name} is now sent at {}.",
                super::describe_quality_range(quality_now)
            ));
        }
        if before.talk_limit != 0 && before.talk_limit != talk_limit {
            self.say(format!(
                "Talk time limit in {name} is now {talk_limit} seconds."
            ));
        }
        // The roster changed who the staff are: perhaps us.
        let level = self.my_level(&name);
        if level != was_level {
            self.say(match level {
                Some(level) => format!("You are now {} of {name}.", article(Some(level))),
                None => format!("You no longer have a role in {name}."),
            });
            // The lists say which channels we admin.
            self.lists_changed();
        }
        // An app showing the channel's staff shows the new ones.
        if self.channel_admins(&name) != staff_before {
            out.extend(self.channel_staff(&name));
        }
        // A channel we made, with no rules yet: its first ones.
        if first_rules && self.acting_admin(id).is_some() {
            out.extend(self.publish_edit(id, RuleChange::Start, None, false));
        }
        // A channel just made: how it was asked to start.
        out.extend(self.set_up_channel(id));
        // Changes that waited for the channel's state can go now.
        out.extend(self.send_rules(id));
        // New rules may rule members out.
        out.extend(self.tidy(id));
        // The rules may pin a new welcome message, or none.
        out.extend(self.check_welcome(id));
        // A move said before the admins were known can be checked now.
        out.extend(self.check_moved(id));
        // So can reports to the channel's staff that waited for its
        // staff list as it stands now.
        out.extend(self.held_channel_reports(id));
        out
    }

    /// A channel that cannot reopen cannot reconcile our edits.
    pub(super) fn cancel_rules(&mut self, id: &str) {
        self.stop_room_setup(id);
        if self.pending_rules.remove(id).is_some_and(|p| p.is_busy()) {
            self.welcome_waiting.remove(id);
            self.say("The channel closed before your changes were confirmed. Check the rules before trying again.");
        }
    }

    pub(super) fn rule_deadline(&self) -> Option<tokio::time::Instant> {
        self.pending_rules
            .values()
            .filter_map(|p| p.deadline)
            .chain(self.welcome_waiting.values().map(|w| w.deadline))
            .chain(self.channel_setup.values().map(|(at, _)| *at))
            .chain(self.pending_links.values().map(|link| link.deadline))
            .min()
    }

    pub(super) fn expire_rules(&mut self, all: bool) {
        self.expire_setup(all);
        let now = tokio::time::Instant::now();
        let messages: Vec<_> = self
            .welcome_waiting
            .iter()
            .filter(|(_, w)| all || w.deadline <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in messages {
            self.stop_room_setup(&id);
            self.welcome_waiting.remove(&id);
            self.say("Could not confirm the welcome message. Check the channel and try again.");
        }
        let expired: Vec<_> = self
            .pending_rules
            .iter()
            .filter(|(_, p)| all || p.deadline.is_some_and(|t| t <= now))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.stop_room_setup(&id);
            let who = match self.conversation_of(&id) {
                Some(Target::Channel(n)) => n,
                _ => "the channel".into(),
            };
            self.say(format!("Could not confirm your changes to {who}. Check its rules before trying again. Any changes still queued were canceled."));
            self.welcome_waiting.remove(&id);
            self.finish_rules(&id);
        }
    }

    /// Changes the rules of a channel this device is an admin of: sends
    /// them now, or once the change before it is taken.
    pub(super) fn publish_edit(
        &mut self,
        id: &str,
        change: RuleChange,
        words: Option<String>,
        rekey: bool,
    ) -> Vec<Out> {
        let pending = self.pending_rules.entry(id.to_string()).or_default();
        let announce = words.is_some();
        pending.changes.push(QueuedRule {
            change,
            words,
            rekey,
        });
        pending.deadline.get_or_insert_with(|| {
            tokio::time::Instant::now() + std::time::Duration::from_secs(30)
        });
        if announce && let Some(Target::Channel(name)) = self.conversation_of(id) {
            self.say(format!("Change pending for {name}."));
        }
        self.send_rules(id)
    }

    /// Signs and sends the channel's newest known rules with this device's
    /// waiting changes made on top, unless some are on their way already.
    /// A change to who the admins are goes as the channel's next roster,
    /// with the rules signed again under it.
    pub(super) fn send_rules(&mut self, id: &str) -> Vec<Out> {
        if !self.pending_rules.contains_key(id) {
            return Vec::new();
        }
        // Rules are an admin's or an owner's to sign.
        let name = match self.rooms.get(id).map(|r| r.conversation.clone()) {
            Some(Target::Channel(name)) if self.my_level(&name) >= Some(Level::Admin) => name,
            _ => {
                // No longer an admin, or no longer in the channel.
                if self.pending_rules.get(id).is_some_and(|p| p.is_busy()) {
                    self.say(
                        "You can no longer change these rules. Check which changes were applied.",
                    );
                }
                self.finish_rules(id);
                return Vec::new();
            }
        };
        // The channel's state must have come, to sign under its roster.
        let Some(secret) = self.acting_admin(id) else {
            return Vec::new();
        };
        let Some((roster, Some(next))) = self
            .rooms
            .get(id)
            .and_then(|r| r.channel.as_ref())
            .map(|c| (c.roster, c.next.clone()))
        else {
            return Vec::new();
        };
        let base = self.channel_rules(id);
        let mut rules = base.clone().unwrap_or_else(|| Policy {
            room: id.to_string(),
            ..Policy::default()
        });
        // Made invite-only or not, and it stays so.
        let private = self.private_room(id);
        let before = self.channel_admins(&name);
        // A channel on this server only says so in its rules, so its
        // members' apps take nobody from another server into it.
        let local_to =
            (self.reach_of(&name) == hermod_proto::Reach::Local).then(|| self.domain.clone());
        let Some(pending) = self.pending_rules.get_mut(id) else {
            return Vec::new();
        };
        if pending.sent.is_some() || pending.changes.is_empty() {
            return Vec::new();
        }
        rules.version += 1;
        rules.private = private;
        rules.local_to = local_to;
        let mut admins = before.clone();
        for QueuedRule { change, .. } in &pending.changes {
            change.apply(&mut rules, &mut admins);
        }
        // A channel is never left without an owner.
        if !admins.iter().any(|a| a.level == Level::Owner)
            || admins.len() > hermod_proto::moderation::MAX_ADMINS
        {
            self.say(format!(
                "Could not apply these changes to {name}. Check the staff list and try again."
            ));
            self.finish_rules(id);
            return Vec::new();
        }
        let same_staff = admins == before;
        rules.roster = if same_staff { roster } else { next.index };
        let policy = secret.sign_policy(&rules);
        let edit = hermod_proto::binding::Id::fresh();
        let staff = (!same_staff).then(|| secret.sign_roster(&next.roster(admins)));
        pending.sent = Some(SentRules {
            previous_connection: false,
            edit,
            staff: staff.clone(),
            policy: policy.clone(),
            count: pending.changes.len(),
            request: if same_staff {
                "set_policy"
            } else {
                "set_admins"
            },
            base,
        });
        let request = match staff {
            Some(roster) => RoomRequest::SetAdmins {
                room: id.into(),
                edit,
                roster,
                policy,
            },
            None => RoomRequest::SetPolicy {
                room: id.into(),
                edit,
                policy,
            },
        };
        vec![room(request)]
    }

    /// A channel's rules or admins changed: take them in, and if they
    /// are the ones this device sent, send any changes waiting behind them.
    pub(super) fn rules_changed(
        &mut self,
        id: &str,
        state: ChannelState,
        talk_limit: u32,
        edit: Option<hermod_proto::binding::Id>,
    ) -> Vec<Out> {
        // An id correlates replies. Only the exact checked state can
        // confirm a change, including a reconnect that missed the reply.
        let sent = self.pending_rules.get(id).and_then(|p| p.sent.as_ref());
        let matching = sent.is_some_and(|s| {
            Some(s.edit) == edit
                && state.policy.as_ref() == Some(&s.policy)
                && s.staff
                    .as_ref()
                    .is_none_or(|r| state.rosters.last() == Some(r))
        });
        let checked = matching
            && self.rooms.get(id).is_some_and(|r| {
                let Target::Channel(name) = &r.conversation else {
                    return false;
                };
                let key = hermod_proto::channel_key(name);
                self.vault.channel_rosters.get(&key).is_some_and(|t| {
                    let host = r.hub.as_deref().unwrap_or(&self.domain);
                    state
                        .admins_at(Some(&t.pin), host, self.private_room(id))
                        .is_some()
                        && state.rules_for(id, Some(&t.pin)).is_some_and(|p| {
                            self.vault
                                .rules_versions
                                .get(&key)
                                .is_none_or(|v| *v <= p.version)
                        })
                })
            });
        let mut rekey = false;
        if checked
            && let Some(pending) = self.pending_rules.get_mut(id)
            && let Some(sent) = pending.sent.take()
        {
            let words: Vec<_> = pending
                .changes
                .drain(..sent.count)
                .filter_map(|q| {
                    rekey |= q.rekey;
                    q.words
                })
                .collect();
            pending.retries = 0;
            for line in words {
                self.say(line);
            }
        }
        let mut out = self.channel_state(id, Some(state), talk_limit);
        if rekey
            && let Some(Target::Channel(name)) = self.conversation_of(id)
            && self.is_private(&name)
        {
            out.extend(self.start_move(id, &name));
        }
        if checked && self.pending_rules.get(id).is_some_and(|p| !p.is_busy()) {
            self.finish_rules(id);
            out.extend(self.set_up_channel(id));
        }
        // Only the host applies the accepted policy to occupied devices.
        out.extend(self.send_waiting_welcome(id));
        // A move waiting for the rules to settle, such as after a ban, can
        // go once they have.
        out.extend(self.try_move(id));
        out
    }

    /// Reconcile a lost reply against the newly opened state. Never
    /// repeat an unconfirmed edit on top of a different policy.
    pub(super) fn opened_rules(
        &mut self,
        id: &str,
        state: Option<ChannelState>,
        limit: u32,
    ) -> Vec<Out> {
        let Some(edit) = self
            .pending_rules
            .get(id)
            .and_then(|p| p.sent.as_ref())
            .filter(|s| s.previous_connection)
            .map(|s| s.edit)
        else {
            return self.channel_state(id, state, limit);
        };
        let mut out = self.rules_changed(id, state.unwrap_or_default(), limit, Some(edit));
        out.extend(self.rules_refused(id,"edit_unknown",edit,"The connection ended before the change was confirmed. Check the channel rules and try again if needed.".into()));
        out
    }

    /// The summary reads the checked roster and rules together. A
    /// change that removes an admin can reach that admin before us.
    fn finish_rules(&mut self, id: &str) {
        if self.pending_rules.remove(id).is_some_and(|p| p.show)
            && let Some(Target::Channel(name)) = self.conversation_of(id)
        {
            self.show_rules(&name, id);
        }
    }

    /// Only a refusal for the edit in flight ends its wait. Keep any
    /// newer rules received while the edit was on its way.
    pub(super) fn rules_refused(
        &mut self,
        id: &str,
        request: &str,
        edit: hermod_proto::binding::Id,
        message: String,
    ) -> Vec<Out> {
        let Some(pending) = self.pending_rules.get_mut(id) else {
            return vec![];
        };
        let Some(sent) = pending
            .sent
            .take_if(|s| s.edit == edit && (s.request == request || request == "edit_unknown"))
        else {
            return vec![];
        };
        pending.changes.drain(..sent.count);
        pending.retries = 0;
        let done = pending.changes.is_empty();
        self.stop_room_setup(id);
        self.say(message);
        if done {
            self.welcome_waiting.remove(id);
            self.finish_rules(id);
            Vec::new()
        } else {
            self.send_rules(id)
        }
    }

    /// The rules this device sent were not newer than the channel's:
    /// another admin changed them first. Take theirs and make this
    /// device's changes again on top.
    pub(super) fn rules_outdated(
        &mut self,
        id: &str,
        state: ChannelState,
        talk_limit: u32,
        edit: hermod_proto::binding::Id,
    ) -> Vec<Out> {
        if self
            .pending_rules
            .get(id)
            .and_then(|p| p.sent.as_ref())
            .is_none_or(|s| s.edit != edit)
        {
            return vec![];
        }
        let mut out = self.channel_state(id, Some(state), talk_limit);
        let newest = self.channel_rules(id);
        let Some(pending) = self.pending_rules.get_mut(id) else {
            return out;
        };
        // A setting another admin changed under one of this device's is
        // theirs: this device's change of it is dropped, and the person
        // told. Other changes are made again on top of their rules.
        let mut lost = Vec::new();
        if let (Some(sent), Some(newest)) = (pending.sent.take(), &newest) {
            let base = sent.base.unwrap_or_default();
            let changes = std::mem::take(&mut pending.changes);
            for (i, q) in changes.into_iter().enumerate() {
                if i < sent.count && q.change.moved_under(&base, newest) {
                    lost.push(q.change);
                } else {
                    pending.changes.push(q);
                }
            }
        }
        let nothing_left = pending.changes.is_empty();
        pending.retries += 1;
        if let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone())
            && let Some(newest) = &newest
        {
            for change in &lost {
                if let Some(said) = change.lost_words(&name, newest) {
                    self.say(said);
                }
            }
        }
        if nothing_left {
            self.finish_rules(id);
            out.extend(self.try_move(id));
            return out;
        }
        let Some(pending) = self.pending_rules.get_mut(id) else {
            return out;
        };
        if pending.retries > MAX_RULE_RETRIES {
            self.finish_rules(id);
            if let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone())
            {
                self.say(format!(
                    "Could not change the rules of {name}: other staff kept changing them at the same time. Try again."
                ));
            }
            return out;
        }
        tracing::debug!("another admin changed the rules first; making ours again on top");
        out.extend(self.send_rules(id));
        out.extend(self.try_move(id));
        out
    }

    /// The server put this connection out of a channel. On its word
    /// alone nothing goes: the channel, its key and its history stay, and
    /// the room is left closed for this session, as for a ban the signed
    /// rules do not show.
    pub(super) fn kicked(&mut self, id: &str) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        self.cancel_rules(id);
        self.room_gone(id);
        if let Some(r) = self.rooms.get_mut(id) {
            r.opened = false;
        }
        // An invite-only channel takes nobody back without a new
        // invite link: the kick ended this account's membership.
        if self.is_private(&name) {
            let shown = super::channel_words(&name);
            self.say(format!(
                "You were kicked from {shown}. It stays in your channels, closed, with its history. To come back, ask a member for a new invite link, and join with it."
            ));
            self.ticket_said.insert(id.to_string());
            self.join_notes.remove(id);
            self.join_accepts.remove(id);
            let room = id.to_string();
            return self.edit(move |v| {
                v.move_passes.remove(&room);
            });
        }
        self.say(format!(
            "You were kicked from {name}. It stays in your channels, with its history; it opens again when you next connect, unless you were banned."
        ));
        Vec::new()
    }

    /// The server says the channel's rules do not allow this account, and
    /// closed its room for us. If the admins' signed rules say so too, it
    /// comes off our channels: the rules this device holds, or those the
    /// server gave with its refusal (`state`), when they follow from the
    /// staff this account trusts and are no older than it has seen. On
    /// the server's word alone nothing goes: the channel, its key and its
    /// history stay, and the room is left closed for this session, until
    /// the account adds the channel again ([`Engine::add_kept_channel`]).
    pub(super) fn banned(&mut self, id: &str, state: Option<ChannelState>) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        let signed = self
            .channel_rules(id)
            .is_some_and(|p| !p.allows(&self.address))
            || state.is_some_and(|state| self.rules_ban_us(id, &name, &state));
        self.cancel_rules(id);
        self.room_gone(id);
        if !signed {
            if let Some(r) = self.rooms.get_mut(id) {
                r.opened = false;
                r.shut_out = true;
            }
            tracing::warn!(channel = %name, "the server shut us out of a channel its rules do not");
            self.say(format!(
                "The server says you are not allowed in {name}, but the rules its staff signed do not say so. It stays in your channels, with its history; leave it if you no longer want it."
            ));
            return Vec::new();
        }
        self.rooms.remove(id);
        self.keys.forget(id);
        self.say(format!(
            "You are not allowed in {name}: banned, or your server is not allowed there. It was taken off your channels."
        ));
        let room = id.to_string();
        self.edit(move |v| super::channels::forget_channel(v, &name, &room))
    }

    /// Whether `state`, a channel's signed state that its server gave,
    /// holds rules that keep this account out: rules signed under a staff
    /// list that follows from the one this account trusts, for this room,
    /// and no older than this account has seen. Nothing is kept of it.
    fn rules_ban_us(&self, id: &str, name: &str, state: &ChannelState) -> bool {
        let key = Self::channel_key(name);
        let Some(trusted) = self.vault.channel_rosters.get(&key) else {
            return false;
        };
        if trusted.admins.is_empty() {
            return false;
        }
        let Some(found) = state.admins(Some(&trusted.pin)) else {
            return false;
        };
        if found.next().is_none() {
            return false;
        }
        let Some(rules) = state
            .policy
            .as_ref()
            .and_then(|p| p.open(&found.roster.admins, found.roster.index))
            .filter(|p| p.room == id)
        else {
            return false;
        };
        let seen = self.vault.rules_versions.get(&key).copied();
        if seen.is_some_and(|v| rules.version < v) {
            return false;
        }
        !rules.allows(&self.address)
    }

    /// A server's staff keep this account out of public channels, and the
    /// room was closed for us: the staff of this account's own server,
    /// or of `server`, which hosts the channel. The channel stays in the
    /// list with its key and its history, and its room is left closed
    /// for this session.
    pub(super) fn restricted(&mut self, id: &str, server: &str) {
        let Some(r) = self.rooms.get_mut(id) else {
            return;
        };
        r.opened = false;
        self.cancel_rules(id);
        self.room_gone(id);
        let server = super::one_line(server, 253).to_lowercase();
        let now = std::time::Instant::now();
        let said = self.restricted_said.get(&server);
        if said.is_some_and(|at| now.duration_since(*at) < RESTRICTED_QUIET) {
            return;
        }
        self.restricted_said.insert(server.clone(), now);
        let words = super::restricted_words(&server, &self.domain);
        self.say(words);
    }

    /// The staff of `server`, which hosts the channel, suspended it:
    /// its room is closed for everyone until they lift that. The channel
    /// stays in the list with its key and its history, and opens again
    /// at a later connection once the suspension is lifted.
    pub(super) fn channel_suspended(&mut self, id: &str, server: &str) {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return;
        };
        self.cancel_rules(id);
        self.room_gone(id);
        if let Some(r) = self.rooms.get_mut(id) {
            r.opened = false;
        }
        // Said once, not at every connection while it lasts.
        if !self.suspended_said.insert(id.to_string()) {
            return;
        }
        let server = match super::one_line(server, 253).to_lowercase() {
            server if server.is_empty() => self.domain.clone(),
            server => server,
        };
        self.say(super::channel_suspended_words(&name, &server));
    }

    /// The channel has as many members as the server that hosts it
    /// allows, and this account is not one of them: its room did not
    /// open. The channel stays in the list, and opens at a later
    /// connection once there is room.
    pub(super) fn channel_full(&mut self, id: &str, members: u32, from_server: bool) {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return;
        };
        self.cancel_rules(id);
        self.room_gone(id);
        if let Some(r) = self.rooms.get_mut(id) {
            r.opened = false;
        }
        if self.full_said.insert(id.to_string()) {
            self.say(if from_server {
                let own = super::domain_of(&self.address).unwrap_or_default();
                super::server_share_words(&name, &own, members)
            } else {
                super::channel_full_words(&name, members)
            });
        }
    }

    /// Runs a moderation command for `channel`.
    pub(super) fn moderate(&mut self, channel: &str, what: Moderate) -> Vec<Out> {
        let id = self.channel_id(channel);
        if !self.rooms.contains_key(&id) {
            self.say(format!("{channel} is not in your channels."));
            return Vec::new();
        }
        if what == Moderate::Close && self.offer_closed_copy(&id, channel) {
            return Vec::new();
        }
        if what == Moderate::Show {
            if let Some(pending) = self.pending_rules.get_mut(&id)
                && pending.is_busy()
            {
                pending.show = true;
                self.say(format!(
                    "Waiting for the server to confirm your changes to {channel}."
                ));
            } else {
                self.show_rules(channel, &id);
            }
            return Vec::new();
        }
        let Some(mine) = self.my_level(channel) else {
            self.say(format!(
                "Only {channel}'s Owners, Admins and Moderators can do that."
            ));
            return Vec::new();
        };
        let needs = what.needs();
        if mine < needs {
            self.say(format!(
                "Only {} of {channel} can do that.",
                match needs {
                    Level::Admin => "Admins and Owners",
                    _ => "Owners",
                }
            ));
            return Vec::new();
        }
        // Nobody acts on someone above them, or of their own rank.
        if let Moderate::Kick(name) | Moderate::KickRekey(name) | Moderate::Ban(name) = &what {
            let address = self.contact_address(name);
            let theirs = self.level_of(channel, &address);
            if theirs >= Some(mine) && address != self.address {
                self.say(not_below(name, theirs, mine, channel));
                return Vec::new();
            }
        }
        let (Some(admin), Some(_)) = (self.acting_admin(&id), self.challenge.as_ref()) else {
            self.say("Still connecting for conversations. Try again in a moment.");
            return Vec::new();
        };
        // A whole server, written as an at sign and its domain.
        if let Moderate::Ban(name) | Moderate::Unban(name) = &what
            && let Some(server) = name.trim().strip_prefix('@')
        {
            let ban = matches!(what, Moderate::Ban(_));
            return self.ban_server(channel, &id, server, ban, mine);
        }
        let me = self.address.clone();
        match what {
            Moderate::Show => unreachable!(),
            Moderate::TalkLimit(seconds) => {
                let words = if seconds == 0 {
                    format!("{channel} now uses the server's talk time limit.")
                } else {
                    format!("Talk time limit in {channel}: {seconds} seconds.")
                };
                self.publish_edit(&id, RuleChange::TalkLimit(seconds), Some(words), false)
            }
            Moderate::Kick(name) | Moderate::KickRekey(name) | Moderate::Ban(name)
                if self.contact_address(&name) == me =>
            {
                self.say("You cannot kick yourself.");
                Vec::new()
            }
            Moderate::KickRekey(name) if !self.is_private(channel) => {
                self.say(format!(
                    "{channel} is public: anyone can join it by its name, so a new key keeps nobody out. Kick {name}, or ban them to keep them out."
                ));
                Vec::new()
            }
            Moderate::KickRekey(name)
                if {
                    let address = self.contact_address(&name);
                    self.rules_as_sent(&id, channel)
                        .1
                        .iter()
                        .any(|a| hermod_proto::same_address(&a.address, &address))
                } =>
            {
                // The staff need no invite link: the signed staff list
                // lets them into the new room too. The staff as this
                // device's changes on their way leave them: someone just
                // made staff here counts.
                self.say(format!(
                    "{name} is on {channel}'s staff, and the staff come into the channel without an invite link, whatever its key. Take them off the staff first."
                ));
                Vec::new()
            }
            Moderate::KickRekey(name) => {
                let address = self.contact_address(&name);
                // As for a kick: whether any device of theirs is
                // connected to the channel or in its encrypted group.
                let there = self.keys.members(&id).iter().any(|m| m.address == address)
                    || self.rooms.get(&id).is_some_and(|r| {
                        r.subs
                            .values()
                            .flatten()
                            .any(|who| hermod_proto::same_address(who, &address))
                    });
                let mut out = self.put_out(&id, &address, &admin);
                // Kept until the move is made: the new key is sealed
                // for the group, and they must be out of it first.
                let (room, who) = (id.clone(), address.clone());
                out.extend(self.edit(move |v| {
                    v.move_without
                        .entry(room.clone())
                        .or_default()
                        .insert(who.clone());
                }));
                // The kick ends a membership whether or not they are
                // connected, and the key they hold is the old one
                // either way.
                let first = if there {
                    format!("Kicked {name} from {channel}.")
                } else {
                    format!(
                        "{name} is not in {channel} right now. If they were a member, they are one no longer."
                    )
                };
                self.say(format!(
                    "{first} The channel's key changes: every member's device moves to the new key, and {name} cannot come back with the old key or an old invite link. They need a new invite link."
                ));
                out.extend(self.tidy(&id));
                out.extend(self.start_move(&id, channel));
                out
            }
            Moderate::Kick(name) => {
                let address = self.contact_address(&name);
                // Whether any device of theirs is connected to the
                // channel or in its encrypted group.
                let there = self.keys.members(&id).iter().any(|m| m.address == address)
                    || self.rooms.get(&id).is_some_and(|r| {
                        r.subs
                            .values()
                            .flatten()
                            .any(|who| hermod_proto::same_address(who, &address))
                    });
                let mut out = self.put_out(&id, &address, &admin);
                if out.is_empty() {
                    self.say(format!("{name} is not in {channel} right now."));
                } else if there {
                    self.say(format!("Kicked {name} from {channel}."));
                } else {
                    // An invite-only channel: the kick ends a
                    // membership whether or not they are connected.
                    self.say(format!(
                        "{name} is not in {channel} right now. If they were a member, they now need a new invite link to come back."
                    ));
                }
                out.extend(self.tidy(&id));
                out
            }
            Moderate::Ban(name) => {
                let address = self.contact_address(&name);
                // The signed policy already covers every device. A separate
                // kick would compete with the same ban at the next revision.
                let private = self.is_private(channel);
                let tail = if private {
                    " The channel's key changes, so they cannot rejoin with the old key or a link."
                } else {
                    ""
                };
                let words = format!("Banned {name} from {channel}.{tail}");

                self.publish_edit(&id, RuleChange::Ban(address), Some(words), private)
            }
            Moderate::Listener(name, on) => self.set_listener(channel, &id, &name, on),
            Moderate::KeepGuest(name) => self.keep_guest(channel, &id, &name),
            Moderate::Unban(name) => {
                let address = self.contact_address(&name);
                let words = format!("Unbanned {name} from {channel}: they can join again.");
                self.publish_edit(&id, RuleChange::Unban(address), Some(words), false)
            }
            // Nobody on another server is on the staff of a channel that
            // is on this server only: they could not open it.
            Moderate::Staff(name, Some(_))
                if self.reach_of(channel) == hermod_proto::Reach::Local
                    && self.elsewhere(&self.contact_address(&name)).is_some() =>
            {
                self.say(self.local_only(channel));
                Vec::new()
            }
            Moderate::Staff(name, level) => self.set_staff(channel, &id, &name, level, mine),
            Moderate::AllowServer(_) | Moderate::RemoveServer(_) | Moderate::AnyServer
                if self.reach_of(channel) == hermod_proto::Reach::Local =>
            {
                self.say(self.local_only(channel));
                Vec::new()
            }
            what @ (Moderate::AllowServer(_) | Moderate::RemoveServer(_) | Moderate::AnyServer) => {
                self.set_servers(channel, &id, what, mine)
            }
            Moderate::Close => self.close_everyone(&id),
            Moderate::History(retention) => {
                let words = format!(
                    "{channel} now keeps {}.",
                    super::describe_retention(&retention)
                );
                self.publish_edit(&id, RuleChange::History(retention), Some(words), false)
            }
            Moderate::NewcomerHistory(n) => {
                let words = format!(
                    "People who join {channel} {}.",
                    super::handoff::newcomer_words(n)
                );
                self.publish_edit(&id, RuleChange::NewcomerHistory(n), Some(words), false)
            }
            Moderate::GuestHistory(on) => {
                let words = if on {
                    format!("Guests in {channel} get the history other newcomers get.")
                } else {
                    format!("Guests in {channel} get no history from before they joined.")
                };
                self.publish_edit(&id, RuleChange::GuestHistory(on), Some(words), false)
            }
            Moderate::Quality(Some(range)) if range.highest > self.most_quality(&id) => {
                let server = match self.rooms.get(&id).and_then(|r| r.hub.clone()) {
                    Some(hub) => hub,
                    None => self.domain.clone(),
                };
                self.say(format!(
                    "The highest voice quality on {server} is {}. Choose a highest quality for {channel} that is no higher.",
                    self.most_quality(&id).name().replace('-', " ")
                ));
                Vec::new()
            }
            Moderate::Quality(range) => {
                let words = format!(
                    "Setting voice in {channel} to {}.",
                    super::describe_quality_range(range)
                );
                self.publish_edit(&id, RuleChange::Quality(range), Some(words), false)
            }
            Moderate::Welcome(text) => self.set_welcome(channel, &id, text),
            Moderate::Reports(taken) => {
                let words = if taken {
                    format!("Members of {channel} can send reports to its Admins.")
                } else {
                    format!(
                        "{channel} no longer takes reports to its Admins. Members can still report to their own server."
                    )
                };
                self.publish_edit(&id, RuleChange::Reports(taken), Some(words), false)
            }
            Moderate::MemberInvites(_) if !self.is_private(channel) => {
                self.say(format!(
                    "{channel} is a public channel: anyone can join it, so there is nobody to invite."
                ));
                Vec::new()
            }
            Moderate::MemberInvites(may) => {
                let words = if may {
                    format!("Members of {channel} can invite people to it.")
                } else {
                    format!(
                        "Only the staff of {channel} can invite people to it now. Invite links that members made before keep working until they end or are revoked."
                    )
                };
                self.publish_edit(&id, RuleChange::MemberInvites(may), Some(words), false)
            }
            Moderate::List { .. } | Moderate::Unlist | Moderate::JoinRequests(_)
                if !self.is_private(channel) =>
            {
                self.say(format!(
                    "{channel} is a public channel: it is on the public list by its name, and anyone can join it."
                ));
                Vec::new()
            }
            Moderate::List { description } => self.list_channel(channel, &id, description),
            Moderate::Unlist => self.unlist_channel(channel, &id),
            Moderate::JoinRequests(taken) => {
                let words = if taken {
                    format!("People who see {channel} on the public list can ask to join it.")
                } else {
                    format!(
                        "{channel} takes no requests to join now. Requests that wait stay until an Admin answers them."
                    )
                };
                self.publish_edit(&id, RuleChange::JoinRequests(taken), Some(words), false)
            }
            Moderate::OpenToServers if self.reach_of(channel) == hermod_proto::Reach::Federated => {
                self.say(format!(
                    "{} is open to other servers already.",
                    super::channel_words(channel)
                ));
                Vec::new()
            }
            Moderate::OpenToServers => {
                self.say(format!(
                    "Opening {channel} to other servers: it moves to {}.",
                    hermod_proto::channel_address(channel, &self.domain)
                ));
                self.open_to_servers(&id, channel)
            }
        }
    }

    /// Bans everyone on the server of domain `server` from `channel`, or
    /// lifts that ban: one entry in the rules, an at sign and the domain.
    fn ban_server(
        &mut self,
        channel: &str,
        id: &str,
        server: &str,
        ban: bool,
        mine: Level,
    ) -> Vec<Out> {
        let Ok(domain) = hermod_proto::validate_domain(server) else {
            self.say(format!(
                "{server} is not a server's domain. To ban a whole server, type an at sign and its domain, like @example.org."
            ));
            return Vec::new();
        };
        let entry = format!("@{domain}");
        if !ban {
            let words =
                format!("Unbanned everyone on {domain} from {channel}: they can join again.");
            return self.publish_edit(id, RuleChange::Unban(entry), Some(words), false);
        }
        if domain.eq_ignore_ascii_case(&self.domain) {
            self.say("You cannot ban your own server.");
            return Vec::new();
        }
        let covers = |address: &str| hermod_proto::moderation::ban_covers(&entry, address);
        // Nobody acts on someone above them, or of their own rank: the
        // staff as this device's changes on their way leave them.
        if let Some(above) = self
            .rules_as_sent(id, channel)
            .1
            .into_iter()
            .find(|a| a.level >= mine && a.address != self.address && covers(&a.address))
        {
            self.say(not_below(
                &self.display(&above.address),
                Some(above.level),
                mine,
                channel,
            ));
            return Vec::new();
        }
        let private = self.is_private(channel);
        let tail = if private {
            " The channel's key changes, so they cannot rejoin with the old key or a link."
        } else {
            ""
        };
        let words = format!("Banned everyone on {domain} from {channel}.{tail}");

        self.publish_edit(id, RuleChange::Ban(entry), Some(words), private)
    }

    /// The channel's rules and admins as they will be once the server
    /// takes this device's changes still waiting for it, made in order on
    /// the newest it has taken.
    fn rules_as_sent(&self, id: &str, channel: &str) -> (Policy, Vec<Admin>) {
        let mut rules = self.channel_rules(id).unwrap_or_default();
        let mut staff = self.channel_admins(channel);
        for change in self
            .pending_rules
            .get(id)
            .into_iter()
            .flat_map(|p| p.changes.iter().map(|q| &q.change))
        {
            change.apply(&mut rules, &mut staff);
        }
        (rules, staff)
    }

    /// Changes which servers `channel` takes people from: one more, one
    /// fewer, or any. People on a server the list then leaves out go.
    /// The list is worked out on the rules and staff as this device's
    /// changes still on their way leave them: an admin just added keeps
    /// their server on it.
    fn set_servers(&mut self, channel: &str, id: &str, what: Moderate, mine: Level) -> Vec<Out> {
        let (mut rules, mut staff) = self.rules_as_sent(id, channel);
        let listed = rules.servers.clone();
        // The server the channel is on.
        let hub = self
            .rooms
            .get(id)
            .and_then(|r| r.hub.clone())
            .unwrap_or_else(|| self.domain.clone());
        let domain_of = |server: &str| {
            hermod_proto::validate_domain(server.trim().trim_start_matches('@'))
                .map(|d| d.to_ascii_lowercase())
        };
        let change = match &what {
            Moderate::AnyServer => {
                if listed.is_empty() {
                    self.say(format!(
                        "{channel} has no list of servers: it takes people from any server."
                    ));
                    return Vec::new();
                }
                let words = format!("{channel} takes people from any server again.");
                return self.publish_edit(id, RuleChange::AnyServer, Some(words), false);
            }
            Moderate::AllowServer(server) => {
                let Ok(domain) = domain_of(server) else {
                    self.say(format!(
                        "{server} is not a server's domain. Type a domain, like example.org."
                    ));
                    return Vec::new();
                };
                if listed.iter().any(|s| s.eq_ignore_ascii_case(&domain)) {
                    self.say(format!(
                        "{domain} is on {channel}'s list of servers already."
                    ));
                    return Vec::new();
                }
                RuleChange::AllowServer {
                    server: domain,
                    home: vec![hub.clone(), self.domain.clone()],
                }
            }
            Moderate::RemoveServer(server) => {
                let Ok(domain) = domain_of(server) else {
                    self.say(format!(
                        "{server} is not a server's domain. Type a domain, like example.org."
                    ));
                    return Vec::new();
                };
                if listed.is_empty() {
                    self.say(format!(
                        "{channel} has no list of servers: it takes people from any server. To keep one server out, ban it: an at sign and its domain, like @example.org."
                    ));
                    return Vec::new();
                }
                if !listed.iter().any(|s| s.eq_ignore_ascii_case(&domain)) {
                    self.say(format!("{domain} is not on {channel}'s list of servers."));
                    return Vec::new();
                }
                if domain.eq_ignore_ascii_case(&hub) {
                    self.say(format!(
                        "{channel} is on {hub}. A channel's own server stays on its list."
                    ));
                    return Vec::new();
                }
                if domain.eq_ignore_ascii_case(&self.domain) {
                    self.say("You cannot take your own server off the list.");
                    return Vec::new();
                }
                // Nobody acts on someone above them, or of their own
                // rank.
                let on_it = |address: &str| {
                    hermod_proto::split_address(address)
                        .1
                        .is_some_and(|d| d.eq_ignore_ascii_case(&domain))
                };
                if let Some(above) = staff
                    .iter()
                    .find(|a| a.level >= mine && a.address != self.address && on_it(&a.address))
                    .cloned()
                {
                    self.say(not_below(
                        &self.display(&above.address),
                        Some(above.level),
                        mine,
                        channel,
                    ));
                    return Vec::new();
                }
                RuleChange::RemoveServer(domain)
            }
            _ => return Vec::new(),
        };
        // The list as it will be, to say it and to see who goes.
        change.apply(&mut rules, &mut staff);
        if rules.servers.len() > hermod_proto::moderation::MAX_SERVERS {
            self.say(format!(
                "A channel lists at most {} servers.",
                hermod_proto::moderation::MAX_SERVERS
            ));
            return Vec::new();
        }
        let gone = self
            .keys
            .members(id)
            .iter()
            .map(|m| m.address.clone())
            .chain(
                self.rooms
                    .get(id)
                    .into_iter()
                    .flat_map(|r| r.subs.values().flatten().cloned()),
            )
            .any(|address| !rules.allows(&address));
        let words = match &change {
            RuleChange::AllowServer { .. } if listed.is_empty() => format!(
                "{channel} now takes people only from these servers: {}. The list starts with the channel's own server, yours and its staff's. People on other servers are removed and cannot rejoin.",
                rules.servers.join(", ")
            ),
            RuleChange::AllowServer { server, .. } => {
                format!("{channel} takes people from {server} too.")
            }
            RuleChange::RemoveServer(server) => format!(
                "Took {server} off {channel}'s list of servers. People there are removed and cannot rejoin."
            ),
            _ => String::new(),
        };

        self.publish_edit(id, change, Some(words), gone && self.is_private(channel))
    }

    /// Puts `name` on `channel`'s staff at `level`, changes theirs, or
    /// (`None`) takes them off, as someone at level `mine`: an owner any,
    /// an admin only moderators.
    fn set_staff(
        &mut self,
        channel: &str,
        id: &str,
        name: &str,
        level: Option<Level>,
        mine: Level,
    ) -> Vec<Out> {
        let address = self.contact_address(name);
        let now = self.level_of(channel, &address);
        if now == level {
            self.say(match level {
                Some(l) => format!("{name} is {} of {channel} already.", article(Some(l))),
                None => format!("{name} is not on the staff of {channel}."),
            });
            return Vec::new();
        }
        if mine < Level::Owner && (now > Some(Level::Moderator) || level > Some(Level::Moderator)) {
            self.say(format!(
                "Admins choose Moderators; only Owners of {channel} choose its Admins and Owners."
            ));
            return Vec::new();
        }
        if level == Some(Level::Owner) {
            if self.is_private(channel) {
                self.say(format!(
                    "{channel} has one Owner. Offer a handover to transfer it."
                ));
                return Vec::new();
            }
            return self.ownership(channel, super::Ownership::Promote(address));
        }
        let admins = self.channel_admins(channel);
        let owners_left = admins
            .iter()
            .filter(|a| {
                a.level == Level::Owner && !hermod_proto::same_address(&a.address, &address)
            })
            .count();
        if now == Some(Level::Owner) && level != Some(Level::Owner) && owners_left == 0 {
            self.say(format!(
                "{channel} needs at least one Owner. Make someone else an Owner first."
            ));
            return Vec::new();
        }
        let Some(level) = level else {
            // One more roster, without them: what they sign as staff from
            // now on counts for nothing.
            let words = format!("{name} is no longer on the staff of {channel}.");
            return self.publish_edit(id, RuleChange::RemoveAdmin(address), Some(words), false);
        };
        let key = match admins
            .iter()
            .find(|a| hermod_proto::same_address(&a.address, &address))
        {
            Some(a) => a.key.clone(),
            None => {
                // Their identity key goes on the roster: never one that
                // is not the key trusted for a contact.
                let (identity, trust) = match self.sealing_identity(&address, name) {
                    Ok(found) => found,
                    Err(out) => return out,
                };
                if trust == super::channels::Trust::Stranger {
                    self.say(format!(
                        "{name} is not in your contacts, so nobody has verified the keys this goes to. Add {name} and compare safety words to be sure."
                    ));
                }
                identity.identity_key
            }
        };
        let mut out = Vec::new();
        // Someone not in the channel yet gets an invitation too.
        if !self.keys.members(id).iter().any(|m| m.address == address) {
            out.extend(self.invite_to_channel(channel, name));
        }
        let words = format!("{name} is now {} of {channel}.", article(Some(level)));
        out.extend(self.publish_edit(
            id,
            RuleChange::SetStaff(Admin {
                address,
                key,
                level,
            }),
            Some(words),
            false,
        ));
        out
    }

    /// Asks the server to put the account at `address` out of the room,
    /// every connection of it, with a kick signed for the members: the
    /// server makes it a due, and a member's device takes the account's
    /// devices out of the group on it. In an invite-only channel the
    /// server ends the membership too, connected or not, so the request
    /// goes whether or not the account has the channel open. In a
    /// public channel it goes only for an account that is there.
    fn put_out(&mut self, id: &str, address: &str, admin: &AccountSecret) -> Vec<Out> {
        let here = self.rooms.get(id).is_some_and(|r| {
            r.subs
                .values()
                .flatten()
                .any(|who| hermod_proto::same_address(who, address))
        });
        let private = match self.rooms.get(id).map(|r| &r.conversation) {
            Some(Target::Channel(name)) => self.is_private(name),
            _ => false,
        };
        let had = self.keys.members(id).iter().any(|m| m.address == address);
        if !(here || private || had) {
            return Vec::new();
        }
        let kind = hermod_proto::due::ActionKind::Kick;
        let Some(action) = self.channel_action(id, admin, address, kind) else {
            self.say("Still connecting for conversations. Try again in a moment.");
            return Vec::new();
        };
        vec![room(RoomRequest::Kick {
            room: id.to_string(),
            action,
        })]
    }

    fn show_rules(&mut self, channel: &str, id: &str) {
        let (_, summary) = self.rules_summary(channel, id);
        self.say(summary);
    }

    /// The staff of `channel`, as [`super::Event::ChannelStaff`], without saying
    /// anything: for an app's channel settings, when asked and when the
    /// staff change.
    pub(super) fn channel_staff(&mut self, channel: &str) -> Vec<Out> {
        let id = self.channel_id(channel);
        if !self.rooms.contains_key(&id) {
            self.say(format!("{channel} is not in your channels."));
            return Vec::new();
        }
        let (staff, summary) = self.rules_summary(channel, &id);
        let welcome = if self.my_level(channel) >= Some(Level::Admin) {
            match self.channel_rules(&id) {
                Some(rules) if rules.welcome.is_some() => self.welcome_text(&id),
                Some(_) => Some(String::new()),
                None => None,
            }
        } else {
            None
        };
        self.emit(super::Event::ChannelStaff {
            channel: channel.to_string(),
            welcome,
            staff,
            summary,
        });
        Vec::new()
    }

    /// Who is on `channel`'s staff, at what level, and its rules in words,
    /// as `channel info` says them.
    fn rules_summary(&mut self, channel: &str, id: &str) -> (Vec<super::StaffMember>, String) {
        let info = self
            .rooms
            .get(id)
            .and_then(|r| r.channel.clone())
            .unwrap_or_default();
        let mut parts = Vec::new();
        let admins = self.channel_admins(channel);
        if admins.is_empty() {
            parts.push("No staff.".into());
        }
        for (level, heading) in [
            (Level::Owner, "Owners"),
            (Level::Admin, "Admins"),
            (Level::Moderator, "Moderators"),
        ] {
            let names: Vec<String> = admins
                .iter()
                .filter(|a| a.level == level)
                .map(|a| self.display(&a.address))
                .collect();
            if !names.is_empty() {
                parts.push(format!("{heading}: {}.", names.join(", ")));
            }
        }
        if let Some(level) = self.my_level(channel) {
            parts.push(format!("You are {}.", article(Some(level))));
        }
        if info.talk_limit > 0 {
            parts.push(format!("Talk time limit: {} seconds.", info.talk_limit));
        }
        if let Some(r) = &info.rules
            && !r.banned.is_empty()
        {
            let names: Vec<String> = r
                .banned
                .iter()
                .map(|a| match a.strip_prefix('@') {
                    Some(server) => format!("everyone on {server}"),
                    None => self.display(a),
                })
                .collect();
            parts.push(format!("Banned: {}.", names.join(", ")));
        }
        parts.extend(self.passes_summary(id));
        // How far it reaches. Its sign is never said.
        parts.push(match super::channel_parts(channel) {
            (_, Some(domain)) => format!("On {domain}, open to people on other servers."),
            _ if self.reach_of(channel) == hermod_proto::Reach::Local => {
                "On this server only: people on other servers cannot find or join it.".into()
            }
            _ => format!("On {}, open to people on other servers.", self.domain),
        });
        match info.rules.as_ref().map(|r| r.servers.as_slice()) {
            Some([]) | None => {}
            Some(servers) => parts.push(format!(
                "Takes people only from these servers: {}.",
                servers.join(", ")
            )),
        }
        if let Some(range) = info.rules.as_ref().and_then(|r| r.quality) {
            parts.push(format!(
                "Voice is sent at {}.",
                super::describe_quality_range(Some(range))
            ));
        }
        let most = self.most_quality(id);
        if most < crate::audio::Quality::High {
            parts.push(format!(
                "Its server takes voice up to {} quality.",
                most.name().replace('-', " ")
            ));
        }
        if let Some(text) = self.welcome_text(id) {
            parts.push(format!("Welcome message: {text}"));
        }
        if let Some(r) = &info.rules {
            parts.push(format!(
                "People who join {}{}.",
                super::handoff::newcomer_words(r.newcomer_history()),
                if r.guest_history { ", guests too" } else { "" }
            ));
        }
        if info.rules.as_ref().is_some_and(|r| r.no_reports) {
            parts.push("Takes no reports to its Admins.".into());
        }
        if self.is_private(channel) {
            let invites = if info.rules.as_ref().is_some_and(|r| r.no_member_invites) {
                "only its staff invite others"
            } else {
                "members invite others"
            };
            match self.listing_words(channel, id) {
                Some(listing) => {
                    parts.push(format!("Invite-only: {invites}."));
                    parts.push(listing);
                }
                None => parts.push(format!(
                    "Invite-only: {invites}, and the server does not know its name."
                )),
            }
        }
        let kept = self.rooms.get(id).map(|r| r.retention);
        if let Some(kept) = kept {
            parts.push(format!(
                "The server keeps {}.",
                super::describe_retention(&kept)
            ));
        }
        // What the channel may keep at most, the server's own limit: said
        // only when it keeps less than that.
        if kept != Some(self.server_retention) {
            parts.push(format!(
                "Channels here keep at most {}.",
                super::describe_retention(&self.server_retention)
            ));
        }
        let mut staff: Vec<super::StaffMember> = admins
            .iter()
            .map(|a| super::StaffMember {
                address: a.address.clone(),
                name: self.display(&a.address),
                level: a.level,
            })
            .collect();
        staff.sort_by_key(|m| std::cmp::Reverse(m.level));
        (staff, format!("{channel}: {}", parts.join(" ")))
    }
}

/// "an Owner", "an Admin", "a Moderator", or "a member".
/// What one of a channel's staff at level `mine` is told who tries to
/// kick, ban or keep out `name`, who is on the staff at `level` and
/// not below them.
pub(super) fn not_below(name: &str, level: Option<Level>, mine: Level, channel: &str) -> String {
    if level > Some(mine) {
        format!("{name} is {} of {channel}, above you.", article(level))
    } else {
        format!(
            "{name} is {} of {channel}, like you. You can act only on those below you.",
            article(level)
        )
    }
}

pub(super) fn article(level: Option<Level>) -> &'static str {
    match level {
        Some(Level::Owner) => "an Owner",
        Some(Level::Admin) => "an Admin",
        Some(Level::Moderator) => "a Moderator",
        None => "a member",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What frees a Listener stays in the rules. An account that
    /// joined with a listen-only link signed that for good, and the
    /// channel's server hands it on again and again. Before, the next
    /// change to the list left out every entry over 31 days old, so a
    /// Listener made a full member was a Listener again a month later.
    #[test]
    fn what_frees_a_listener_does_not_go_for_its_age() {
        let (mut rules, mut admins) = (Policy::default(), Vec::new());
        let day = 86_400;
        let at = 1_800_000_000;
        let keep = |rules: &mut Policy, admins: &mut Vec<Admin>, who: &str, since: u64| {
            RuleChange::Kept(who.into(), since).apply(rules, admins);
        };
        keep(&mut rules, &mut admins, "kim@example.org", at);
        keep(&mut rules, &mut admins, "sam@example.org", at + 40 * day);
        assert!(rules.keeps("kim@example.org", at - 60));
        assert!(rules.keeps("sam@example.org", at));
        // One entry for an account, the newest, however the address
        // is written.
        keep(&mut rules, &mut admins, "KIM@example.org", at + 50 * day);
        assert_eq!(rules.kept.len(), 2);
        assert!(rules.keeps("kim@example.org", at + 45 * day));
        // A full list leaves out the oldest.
        for n in 0..MAX_KEPT as u64 - 1 {
            let who = format!("guest{n}@example.org");
            keep(&mut rules, &mut admins, &who, at + 60 * day + n);
        }
        assert_eq!(rules.kept.len(), MAX_KEPT);
        assert!(!rules.keeps("sam@example.org", at));
        assert!(rules.keeps("kim@example.org", at));
    }
}
