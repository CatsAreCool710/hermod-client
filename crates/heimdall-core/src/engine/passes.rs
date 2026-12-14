//! Guest passes and Listeners, as this device sees them.
//!
//! A guest is a member of an invite-only channel until a guest pass
//! ends. The guest's device signs for the pass when it joins. The
//! server that hosts the channel says who is a guest and until when,
//! puts a guest out at the end, and tells the room, with what the
//! guest signed. Each device takes the guest out of the encrypted
//! group on that signature, once its time is over by the device's own
//! clock: the server's word alone takes nobody out. The guests who
//! left still hold the room's key, so one of the channel's admins or
//! owners moves it to a new key when the server says that is due.
//!
//! A Listener hears and reads in a channel, and does not talk, write or
//! react. The channel's signed rules list a mark of each Listener's
//! address. Nothing new is taken from one of those here, live or kept
//! by a server, whatever the server lets through: no clock decides it,
//! so a Listener's device that lies about the time gains nothing. What
//! this device already has from them stays.
//!
//! Someone who joined with a listen-only ticket signed for that
//! ([`JoinAccept`]). The server that hosts the channel hands the
//! signature on, with the list of passes and with the change that
//! brought the account into the encrypted group. This device holds the
//! account to listening on that signature, checked against the
//! account's key, until the channel's signed rules say an admin made
//! the account a full member since. It keeps what it was handed from
//! one connection to the next: a server that ends the connection and
//! then stops naming the account frees nobody. What the account signed
//! names the room. When the channel moves to a new key, the Admin's
//! device that moves it lists the account as a Listener in the new
//! room's signed rules ([`Session::try_move`]), and each device that
//! followed the move still holds the account to what it signed for the
//! room the channel left. A guest's pass is held through a move the
//! same way.

use std::time::{Duration, Instant};

use heimdall_proto::moderation::Level;
use heimdall_proto::{GuestInfo, JoinAccept, RoomRequest, same_address};

use super::moderation::RuleChange;
use super::{Mic, Out, Session, Speaker, Target, channel_words, one_line, room};

/// How long this device keeps a guest whose pass the server said ended
/// out of a channel's group, if they are not out of it sooner.
const ENDED_FOR: Duration = Duration::from_secs(300);

/// The longest a device waits before it moves a channel whose move to
/// a new key is due, in milliseconds. Each device waits its own part of
/// it, so that the staff's devices connected now do not all move the
/// channel at the same moment.
const MOVE_WITHIN_MS: u64 = 10_000;

/// The shortest time between two changes of a channel's key that this
/// device makes because the channel's server said a guest left. The
/// server's word alone asks for these, so a server could otherwise
/// keep a channel changing keys. A change that is due sooner waits.
pub(super) const KEY_MOVE_EVERY: Duration = Duration::from_secs(300);

/// Most guests, Listeners or ended passes taken from one message of the
/// server's.
const MOST_NAMED: usize = 5000;

/// Most signatures for joining kept for one account in one channel:
/// the newest count.
const JOINS_EACH: usize = 4;

/// Most rooms a channel moved from that what an account signed for
/// still counts in.
const ROOMS_BACK: usize = 16;

/// What the server that hosts a channel said of its guests and of those
/// who joined it with a listen-only ticket, and what this device said
/// of that to its user.
#[derive(Default)]
pub(super) struct Passes {
    guests: Vec<GuestInfo>,
    /// Guests whose passes ended: the address, when this device heard,
    /// and when the guest signed for the pass. Taken out of the group.
    ended: Vec<(String, Instant, u64)>,
    /// The end of this account's own pass, as last said to the user.
    said_until: Option<u64>,
    /// The user was told this account is a Listener here.
    said_listener: bool,
}

/// "at 18:00" for a time today, "on Mon 18:00" or "on 3 Mar 18:00" for
/// a later one, in the user's time zone.
pub(super) fn ends_words(until: u64) -> String {
    let when = crate::history::when(i64::try_from(until).unwrap_or(i64::MAX));
    if when.contains(' ') {
        format!("on {when}")
    } else {
        format!("at {when}")
    }
}

/// How a guest reads in a list of members: "guest until 18:00".
pub fn guest_words(until: u64) -> String {
    format!(
        "guest until {}",
        crate::history::when(i64::try_from(until).unwrap_or(i64::MAX))
    )
}

/// What a guest is told of their pass: "Your guest pass for General
/// ends at 18:00."
pub fn guest_pass_words(channel: &str, until: u64) -> String {
    format!("Your guest pass for {channel} ends {}.", ends_words(until))
}

/// What a Listener is told who tries to talk, write or react.
pub fn listener_words(channel: &str) -> String {
    format!(
        "You are a listener in {channel}: you hear and read there, and cannot talk, write or react."
    )
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Until when the account at `address` is a guest in room `id`, if
    /// the server that hosts it says it is one.
    pub(super) fn guest_until(&self, id: &str, address: &str) -> Option<u64> {
        self.passes
            .get(id)?
            .guests
            .iter()
            .find(|g| same_address(&g.address, address))
            .map(|g| g.until)
    }

    /// The identity keys the account at `address` may have signed
    /// with, as this device knows them: the one its server lists, those
    /// pinned for a contact, and this account's own. A member of a
    /// channel's group is looked up as it comes in, so its key is
    /// there.
    fn signing_keys(&self, address: &str) -> Vec<Vec<u8>> {
        let mut keys = self.identity_keys(address);
        if same_address(address, &self.address)
            && let Some(identity) = &self.identity
        {
            keys.push(identity.identity_key.clone());
        }
        keys
    }

    /// Whether the account at `address` joined room `id` with a
    /// listen-only ticket and is held to it: something it signed to
    /// join that this device was handed, and that checks out against a
    /// key of the account's, says so, and the channel's signed rules
    /// do not say an admin made it a full member since. A server's
    /// word alone makes nobody a Listener, and frees nobody. Nor does
    /// anything the account signs later free it.
    pub(super) fn ticket_listener(&self, id: &str, address: &str) -> bool {
        let Some(joins) = self.kept.joins.get(id) else {
            return false;
        };
        if !joins
            .iter()
            .any(|a| a.listener && same_address(&a.address, address))
        {
            return false;
        }
        let keys = self.signing_keys(address);
        listens_by_ticket(
            joins,
            &self.rooms_back(id),
            address,
            &keys,
            self.channel_rules(id).as_ref(),
        )
    }

    /// Keeps what an account signed to join room `id` with a ticket, as
    /// the server that hosts it handed it on. Nothing is believed of it
    /// here: [`Session::ticket_listener`] checks it when it counts.
    /// It is kept from one connection to the next
    /// ([`super::Kept::joins`]): a server that ends the connection and
    /// then hands it on no more frees nobody.
    pub(super) fn joined_with(&mut self, id: &str, accept: JoinAccept) {
        keep_join(self.kept.joins.entry(id.to_string()).or_default(), accept);
    }

    /// Forgets what accounts signed to join room `id`: this account is
    /// out of it.
    pub(super) fn forget_joins(&mut self, id: &str) {
        self.kept.joins.remove(id);
        self.kept.rejoined.remove(id);
    }

    /// Room `id` and the rooms its channel moved from to get there,
    /// newest first, as this device followed the moves: what an
    /// account signed to join one of them holds it in the channel.
    pub(super) fn rooms_back(&self, id: &str) -> Vec<String> {
        let mut rooms = vec![id.to_string()];
        while rooms.len() < ROOMS_BACK {
            match rooms.last().and_then(|r| self.kept.moved_from.get(r)) {
                Some(old) if !rooms.contains(old) => rooms.push(old.clone()),
                _ => break,
            }
        }
        rooms
    }

    /// The channel in room `old` moved to room `new`: what accounts
    /// signed to join it, and who joined it since, go along.
    pub(super) fn joins_moved(&mut self, old: &str, new: &str) {
        self.kept
            .moved_from
            .insert(new.to_string(), old.to_string());
        if let Some(joins) = self.kept.joins.remove(old) {
            let to = self.kept.joins.entry(new.to_string()).or_default();
            for accept in joins {
                keep_join(to, accept);
            }
        }
        if let Some(rejoined) = self.kept.rejoined.remove(old) {
            self.kept
                .rejoined
                .entry(new.to_string())
                .or_default()
                .extend(rejoined);
        }
    }

    /// This device let the account at `address` into room `id`'s group
    /// by a link that checks out, which it signed for at `at`. The
    /// ticket a move carried is not counted: every member who followed
    /// the move signs for it, guests too.
    pub(super) fn rejoined(&mut self, id: &str, address: &str, at: u64) {
        let list = self.kept.rejoined.entry(id.to_string()).or_default();
        let key = heimdall_proto::account_key(address);
        if list.iter().any(|(a, t)| *a == key && *t >= at) {
            return;
        }
        list.retain(|(a, _)| *a != key);
        if list.len() >= MOST_NAMED {
            list.remove(0);
        }
        list.push((key, at));
    }

    /// Whether nothing new is taken from the account at `address` in
    /// room `id`, live or kept by a server, because it is a Listener
    /// there: the channel's signed rules list it, or it signed to join
    /// with a listen-only ticket. Never by what the server says alone.
    /// What this device already has from the account stays.
    pub(super) fn listener_drops(&self, id: &str, address: &str) -> bool {
        self.is_listener(id, address)
    }

    /// Whether the account at `address` is a Listener in room `id`, as
    /// it is shown and as this account is told of itself: the
    /// channel's signed rules list it, or it signed to join with a
    /// listen-only ticket. Nobody on the channel's staff is one.
    pub(super) fn is_listener(&self, id: &str, address: &str) -> bool {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| &r.conversation) else {
            return false;
        };
        (self
            .channel_rules(id)
            .is_some_and(|rules| rules.lists_listener(address))
            || self.ticket_listener(id, address))
            && !self
                .channel_admins(name)
                .iter()
                .any(|a| same_address(&a.address, address))
    }

    /// Whether this account is a Listener in room `id`.
    pub(super) fn listens_only(&self, id: &str) -> bool {
        self.is_listener(id, &self.address)
    }

    /// Why this account sends nothing to `to`, if it is a Listener
    /// there.
    pub(super) fn listener_why(&self, to: &Target) -> Option<String> {
        let id = self.room_of(to)?;
        self.listens_only(&id)
            .then(|| listener_words(&self.said_name(to)))
    }

    /// The guests of room `id` whose passes ended a short while ago:
    /// they do not belong in its group. Not one the channel's rules
    /// say an admin made a member since they signed for the pass.
    pub(super) fn ended_guests(&self, id: &str) -> Vec<String> {
        let rules = self.channel_rules(id);
        self.passes
            .get(id)
            .map(|p| {
                p.ended
                    .iter()
                    .filter(|(address, heard, signed)| {
                        heard.elapsed() < ENDED_FOR
                            && !rules.as_ref().is_some_and(|r| r.keeps(address, *signed))
                    })
                    .map(|(address, ..)| address.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The identity keys this device knows the account at `address`
    /// by: the one its server lists, and those pinned for a contact.
    fn identity_keys(&self, address: &str) -> Vec<Vec<u8>> {
        let mut keys: Vec<Vec<u8>> = self
            .directory
            .iter()
            .filter(|(listed, _)| same_address(listed, address))
            .filter_map(|(_, l)| l.identity.as_ref().map(|i| i.identity_key.clone()))
            .collect();
        for c in &self.vault.contacts {
            if same_address(&self.contact_address(&c.name), address) {
                keys.extend(c.keys());
            }
        }
        keys
    }

    /// Room `id`'s group holds nobody the rules or an ended pass shut
    /// out: the passes that ended are done with. Someone who comes
    /// back with a new ticket afterwards is a member like any other.
    pub(super) fn ended_settled(&mut self, id: &str) {
        if let Some(p) = self.passes.get_mut(id) {
            p.ended.clear();
        }
    }

    /// The server that hosts channel `id` says who is a guest there and
    /// until when, and hands on what those who joined with a
    /// listen-only ticket signed.
    pub(super) fn passes_arrived(
        &mut self,
        id: &str,
        guests: Vec<GuestInfo>,
        listeners: Vec<JoinAccept>,
    ) {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return;
        };
        let guests: Vec<GuestInfo> = guests
            .into_iter()
            .take(MOST_NAMED)
            .map(|g| GuestInfo {
                address: one_line(&g.address, 320).to_lowercase(),
                until: g.until,
                accept: g.accept,
            })
            .collect();
        // What each signed is kept beside what this device has already:
        // an account the server names no more stays held to what it
        // signed.
        for accept in listeners.into_iter().take(MOST_NAMED) {
            self.joined_with(id, accept);
        }
        for accept in guests.iter().map(|g| g.accept.clone()) {
            self.joined_with(id, accept);
        }
        let mine = guests
            .iter()
            .find(|g| same_address(&g.address, &self.address))
            .map(|g| g.until);
        let p = self.passes.entry(id.to_string()).or_default();
        // Someone back with a new pass is not one whose pass ended.
        p.ended
            .retain(|(a, ..)| !guests.iter().any(|g| same_address(&g.address, a)));
        let said = std::mem::replace(&mut p.said_until, mine);
        p.guests = guests;
        let shown = channel_words(&name);
        match (said, mine) {
            (was, Some(until)) if was != Some(until) => {
                self.say(guest_pass_words(&shown, until));
            }
            (Some(_), None) => self.say(format!(
                "You are now a member of {shown}: your guest pass no longer ends."
            )),
            _ => {}
        }
        self.listener_told(id);
        // The lists say how this account stands in each channel.
        self.lists_changed();
    }

    /// Says so when this account became a Listener in channel `id`, or
    /// stopped being one, since it was last said.
    pub(super) fn listener_told(&mut self, id: &str) {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return;
        };
        let now = self.listens_only(id);
        let said = self.passes.get(id).is_some_and(|p| p.said_listener);
        if now == said {
            return;
        }
        self.passes.entry(id.to_string()).or_default().said_listener = now;
        let shown = channel_words(&name);
        if now {
            // Whatever this account was saying there stops.
            if self.talk_to == Some(super::Source::Room(id.to_string()))
                && self.talk != super::Talk::Idle
            {
                self.cut_off(Some("you are a listener there now".into()));
            }
            self.say(listener_words(&shown));
        } else {
            self.say(format!(
                "You are a full member of {shown} again: you can talk, write and react there."
            ));
        }
        self.lists_changed();
    }

    /// The server that hosts channel `id` says the guest passes of
    /// `who` ended, and hands on what each of them signed for the pass
    /// (`accepted`). A guest is taken out of the channel's group, as
    /// someone the rules ban is, only on the guest's own signature:
    /// it checks out against a key this device knows the account by,
    /// its time is over by this device's clock, and the rules do not
    /// say that an admin made the guest a member since. So the server's
    /// word puts nobody out of the group who did not sign for a pass
    /// that is over. Nobody on the channel's staff goes, nor does this
    /// account.
    pub(super) fn guests_ended(
        &mut self,
        id: &str,
        who: Vec<String>,
        accepted: Vec<JoinAccept>,
    ) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        let staff = self.channel_admins(&name);
        let rules = self.channel_rules(id);
        let me = self.address.clone();
        let now = Instant::now();
        let clock = super::unix_now();
        let rooms = self.rooms_back(id);
        let rejoined = self.kept.rejoined.get(id).cloned().unwrap_or_default();
        let mut out_of_group = Vec::new();
        for accept in accepted.into_iter().take(MOST_NAMED) {
            let address = one_line(&accept.address, 320).to_lowercase();
            if same_address(&address, &me)
                || staff.iter().any(|a| same_address(&a.address, &address))
                || !pass_is_over(
                    &accept,
                    &rooms,
                    &self.identity_keys(&address),
                    (rules.as_ref(), &rejoined),
                    clock,
                )
            {
                continue;
            }
            out_of_group.push((address, accept.at));
        }
        let p = self.passes.entry(id.to_string()).or_default();
        p.ended.retain(|(_, at, _)| at.elapsed() < ENDED_FOR);
        // Who the server no longer counts as a guest is its to say: the
        // lists show it. That takes nobody out of the group.
        for address in who.into_iter().take(MOST_NAMED) {
            let address = one_line(&address, 320).to_lowercase();
            if same_address(&address, &me) {
                continue;
            }
            p.guests.retain(|g| !same_address(&g.address, &address));
        }
        let any = !out_of_group.is_empty();
        for (address, signed) in out_of_group {
            if let Some(joins) = self.kept.joins.get_mut(id) {
                joins.retain(|l| !same_address(&l.address, &address));
            }
            if !p.ended.iter().any(|(a, ..)| same_address(a, &address)) {
                p.ended.push((address, now, signed));
            }
        }
        self.lists_changed();
        if !any {
            return Vec::new();
        }
        self.tidy(id)
    }

    /// This account's own guest pass for channel `id` ended, and the
    /// server put it out. The channel stays in the list with its
    /// history, closed until the account joins it again with a new
    /// invite.
    pub(super) fn guest_ended(&mut self, id: &str) {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return;
        };
        self.pending_rules.remove(id);
        self.room_gone(id);
        if let Some(r) = self.rooms.get_mut(id) {
            r.opened = false;
        }
        self.passes.remove(id);
        self.forget_joins(id);
        self.key_moves.remove(id);
        // Said here: not again when the channel does not open.
        self.ticket_said.insert(id.to_string());
        self.say(format!(
            "Your guest pass for {} ended. It stays in your channels, with its history. To join again, ask one of its admins for a new invite link.",
            channel_words(&name)
        ));
        self.lists_changed();
    }

    /// The server that hosts channel `id` refused this account the
    /// floor, a message or a nudge: it is a Listener there.
    pub(super) fn listen_only(&mut self, id: &str) {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return;
        };
        let why = listener_words(&channel_words(&name));
        if self.talk_to == Some(super::Source::Room(id.to_string())) && self.awaiting_floor() {
            self.refused(why);
        } else {
            self.say(why);
        }
    }

    /// The server that hosts channel `id` says a move to a new key is
    /// due: guests left who still hold the key. One of the channel's
    /// admins or owners moves it. This device does after a short wait of
    /// its own, unless another has by then.
    pub(super) fn key_move_due(&mut self, id: &str) {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return;
        };
        if !self.is_private(&name)
            || self.my_level(&name) < Some(Level::Admin)
            || self.moves.contains_key(id)
            || self.vault.pending_moves.contains_key(id)
            || self.key_moves.contains_key(id)
        {
            return;
        }
        let wait = Duration::from_millis(rand::random_range(0..MOVE_WITHIN_MS));
        // Not sooner after this device's last such change than
        // KEY_MOVE_EVERY: the server's word is all that asks for it.
        let now = tokio::time::Instant::now();
        let at = self
            .kept
            .key_moved
            .get(&heimdall_proto::channel_key(&name))
            .map_or(now, |last| (*last + KEY_MOVE_EVERY).max(now));
        self.key_moves.insert(id.to_string(), at + wait);
        self.key_move_at = self.key_moves.values().min().copied();
    }

    /// Moves the channels whose wait is over to a new key, where nobody
    /// else has meanwhile.
    pub(super) fn key_moves_due(&mut self) -> Vec<Out> {
        let now = tokio::time::Instant::now();
        let due: Vec<String> = self
            .key_moves
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| id.clone())
            .collect();
        let mut out = Vec::new();
        for id in due {
            self.key_moves.remove(&id);
            let Some(r) = self.rooms.get(&id) else {
                continue;
            };
            let Target::Channel(name) = r.conversation.clone() else {
                continue;
            };
            if r.moved.is_some()
                || !r.opened
                || self.moves.contains_key(&id)
                || !self.is_private(&name)
                || self.my_level(&name) < Some(Level::Admin)
            {
                continue;
            }
            self.say(format!(
                "A guest pass for {} ended. The channel's key changes, so the guests who left cannot rejoin with the old key.",
                channel_words(&name)
            ));
            self.kept
                .key_moved
                .insert(heimdall_proto::channel_key(&name), now);
            out.extend(self.start_move(&id, &name, false));
        }
        self.key_move_at = self.key_moves.values().min().copied();
        out
    }

    /// Makes `name` a Listener in `channel`, or a full member again:
    /// one of its admins or owners does, in the channel's signed rules.
    pub(super) fn set_listener(
        &mut self,
        channel: &str,
        id: &str,
        name: &str,
        on: bool,
    ) -> Vec<Out> {
        let address = self.contact_address(name);
        let listed = self
            .channel_rules(id)
            .is_some_and(|rules| rules.lists_listener(&address));
        let by_ticket = self.ticket_listener(id, &address);
        if on {
            if self
                .channel_admins(channel)
                .iter()
                .any(|a| same_address(&a.address, &address))
            {
                self.say(format!(
                    "{name} is on {channel}'s staff, and nobody on the staff is a listener. Take them off the staff first."
                ));
                return Vec::new();
            }
            if listed {
                self.say(format!("{name} is a listener in {channel} already."));
                return Vec::new();
            }
            if self.channel_rules(id).is_some_and(|rules| {
                rules.listeners.len() >= heimdall_proto::moderation::MAX_LISTENERS
            }) {
                self.say(format!(
                    "{channel} has {} listeners, which is the most a channel can have.",
                    heimdall_proto::moderation::MAX_LISTENERS
                ));
                return Vec::new();
            }
            self.say(format!(
                "{name} is now a listener in {channel}: they hear and read there, and cannot talk, write or react."
            ));
            return self.publish(id, RuleChange::Listener(address, true));
        }
        if !listed && !by_ticket {
            self.say(format!("{name} is not a listener in {channel}."));
            return Vec::new();
        }
        let mut out = Vec::new();
        // After a change of key, someone who joined with a listen-only
        // link is on the rules' list, and what they signed is for the
        // room the channel left: this device no longer sees the ticket,
        // and the channel's server still holds them to it. So the
        // server is told for anyone listed in an invite-only channel,
        // where such links are made. It changes nothing for a Listener
        // the staff made.
        if by_ticket || (listed && self.is_private(channel)) {
            // They joined with a listen-only ticket. The server holds
            // them to it until one of the staff says otherwise, and so
            // does every member's device, by what they signed: the
            // signed rules say, with the time, that it holds no more.
            let action = heimdall_proto::listener_clear_action(&address);
            let Some(signature) = self.admin_signature(id, &action) else {
                self.say("Still connecting for conversations. Try again in a moment.");
                return Vec::new();
            };
            out.push(room(RoomRequest::ClearListener {
                room: id.to_string(),
                who: address.clone(),
                signature,
            }));
        }
        self.say(format!(
            "{name} is a full member of {channel} again: they can talk, write and react there."
        ));
        if listed {
            out.extend(self.publish(id, RuleChange::Listener(address.clone(), false)));
        }
        if by_ticket {
            let since = self.sign_time();
            out.extend(self.publish(id, RuleChange::Kept(address, since)));
        }
        out
    }

    /// Makes the guest `name` a member of `channel` whose time does not
    /// end: one of its admins or owners does.
    pub(super) fn keep_guest(&mut self, channel: &str, id: &str, name: &str) -> Vec<Out> {
        let address = self.contact_address(name);
        if self.guest_until(id, &address).is_none() {
            self.say(format!("{name} is not a guest in {channel}."));
            return Vec::new();
        }
        let action = heimdall_proto::guest_keep_action(&address);
        let Some(signature) = self.admin_signature(id, &action) else {
            self.say("Still connecting for conversations. Try again in a moment.");
            return Vec::new();
        };
        self.say(format!(
            "{name} is now a member of {channel}: their guest pass no longer ends."
        ));
        let mut out = vec![room(RoomRequest::KeepGuest {
            room: id.to_string(),
            who: address.clone(),
            signature,
        })];
        // And in the signed rules, with the time: what the guest
        // signed for the pass takes them out of no device's group
        // afterwards, whatever a server says.
        let since = self.sign_time();
        out.extend(self.publish(id, RuleChange::Kept(address, since)));
        out
    }

    /// The guests and Listeners of channel `id` in words, for the
    /// channel's summary: "Guests: Sam until 18:00." and "Listeners:
    /// Ana." None of either says nothing.
    pub(super) fn passes_summary(&mut self, id: &str) -> Vec<String> {
        let mut parts = Vec::new();
        let guests: Vec<String> = self
            .passes
            .get(id)
            .map(|p| {
                p.guests
                    .iter()
                    .map(|g| {
                        format!(
                            "{} until {}",
                            self.display(&g.address),
                            crate::history::when(i64::try_from(g.until).unwrap_or(i64::MAX))
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !guests.is_empty() {
            parts.push(format!("Guests: {}.", guests.join(", ")));
        }
        // The rules list marks, not addresses: a Listener is named
        // here if this device knows the account, from the channel's
        // group or from what the account signed to join.
        let mut known: Vec<String> = Vec::new();
        let members = self.keys.members(id).into_iter().map(|m| m.address);
        let signed = self
            .kept
            .joins
            .get(id)
            .into_iter()
            .flat_map(|j| j.iter().map(|a| a.address.to_lowercase()));
        for address in members.chain(signed) {
            if !known.iter().any(|k| same_address(k, &address)) {
                known.push(address);
            }
        }
        let listeners: Vec<String> = known
            .iter()
            .filter(|l| !same_address(l, &self.address) && self.is_listener(id, l))
            .map(|l| self.display(l))
            .collect();
        let listed = self
            .channel_rules(id)
            .map_or(0, |rules| rules.listeners.len());
        let unnamed = listed.saturating_sub(
            known
                .iter()
                .filter(|l| {
                    self.channel_rules(id)
                        .is_some_and(|rules| rules.lists_listener(l))
                })
                .count(),
        );
        if !listeners.is_empty() {
            parts.push(format!("Listeners: {}.", listeners.join(", ")));
        }
        if unnamed > 0 {
            parts.push(format!(
                "{unnamed} more {} listed as listeners and {} no device in the channel now.",
                if unnamed == 1 {
                    "account is"
                } else {
                    "accounts are"
                },
                if unnamed == 1 { "has" } else { "have" },
            ));
        }
        if !listeners.is_empty() {
            parts.push(format!("Listeners: {}.", listeners.join(", ")));
        }
        if let Some(until) = self.guest_until(id, &self.address) {
            parts.push(format!("You are a guest {}.", guest_until_words(until)));
        }
        if self.listens_only(id) {
            parts.push(
                "You are a listener: you hear and read, and cannot talk, write or react.".into(),
            );
        }
        parts
    }
}

/// Whether what a guest signed for a pass to `room` takes the guest
/// out of the room's group at `now`, by this device's clock: the
/// signature is by one of `keys`, the identity keys this device knows
/// the account by, the time signed for is over and has not been for
/// more than a day, and `rules`, the channel's, do not say that an
/// admin made the guest a member since.
///
/// The signature may be for one of `rooms`: the room the channel is in
/// and those it moved from. A guest signed for the room the channel
/// was in when they joined, and a move carries them along. And
/// `rejoined`, who this device let in by a link since, as addresses
/// are compared and when they signed for it, says the pass is not the
/// last word: an account that joined again after it is not put out by
/// the old pass played again.
fn pass_is_over(
    accept: &JoinAccept,
    rooms: &[String],
    keys: &[Vec<u8>],
    (rules, rejoined): (
        Option<&heimdall_proto::moderation::Policy>,
        &[(String, u64)],
    ),
    now: u64,
) -> bool {
    let account = heimdall_proto::account_key(&accept.address);
    accept.ended(now)
        && !rules.is_some_and(|r| r.keeps(&accept.address, accept.at))
        && !rejoined
            .iter()
            .any(|(a, at)| *a == account && *at > accept.at)
        && signed_in(accept, rooms, keys)
}

/// Whether `accept` checks out against one of `keys` for one of
/// `rooms`.
fn signed_in(accept: &JoinAccept, rooms: &[String], keys: &[Vec<u8>]) -> bool {
    rooms
        .iter()
        .any(|room| keys.iter().any(|key| accept.holds(room, key)))
}

/// Puts what an account signed to join a room among `joins`, what is
/// kept of the room. Only what holds the account to something is
/// kept: listening, or a guest pass.
fn keep_join(joins: &mut Vec<JoinAccept>, accept: JoinAccept) {
    if heimdall_proto::split_address(&accept.address).1.is_none()
        || accept.address.len() > 320
        || accept.signature.len() != 64
        || (!accept.listener && accept.seconds == 0)
        || joins.iter().any(|a| a.signature == accept.signature)
    {
        return;
    }
    // The newest few of one account and one kind count: an old one
    // played again pushes out nothing newer, and what an account signs
    // for a guest pass pushes out nothing it signed to listen.
    let alike =
        |a: &JoinAccept| same_address(&a.address, &accept.address) && a.listener == accept.listener;
    let mut same: Vec<u64> = joins.iter().filter(|a| alike(a)).map(|a| a.at).collect();
    if same.len() >= JOINS_EACH {
        same.sort_unstable();
        let oldest = same[0];
        if accept.at <= oldest {
            return;
        }
        if let Some(i) = joins.iter().position(|a| alike(a) && a.at == oldest) {
            joins.remove(i);
        }
    }
    if joins.len() >= MOST_NAMED {
        joins.remove(0);
    }
    joins.push(accept);
}

/// Whether the account at `address` is held to listening in a channel
/// by what it signed to join: of `joins`, what this device was handed,
/// one of the account's that checks out for one of `rooms`, the room
/// the channel is in or one it moved from, against one of `keys`, the
/// identity keys this device knows the account by, is for a
/// listen-only ticket, and `rules`, the channel's, do not say that an
/// admin made the account a full member since.
///
/// Nothing the account signs later frees it. Anyone can sign that
/// they joined with another ticket, at any time they like, so the
/// newest thing an account signed says only what the account wants.
/// The staff's signature frees a Listener, and nothing else does.
fn listens_by_ticket(
    joins: &[JoinAccept],
    rooms: &[String],
    address: &str,
    keys: &[Vec<u8>],
    rules: Option<&heimdall_proto::moderation::Policy>,
) -> bool {
    joins.iter().any(|a| {
        a.listener
            && same_address(&a.address, address)
            && !rules.is_some_and(|r| r.keeps(address, a.at))
            && signed_in(a, rooms, keys)
    })
}

/// "until 18:00", for this account's own pass.
fn guest_until_words(until: u64) -> String {
    format!(
        "until {}",
        crate::history::when(i64::try_from(until).unwrap_or(i64::MAX))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A join ticket for the tests: the same for the same number.
    fn ticket(n: u8) -> heimdall_proto::JoinTicket {
        heimdall_proto::JoinTicket::from_text(&heimdall_proto::to_b64(&[n; 16])).unwrap()
    }

    /// Someone who joined with a listen-only ticket is held to
    /// listening by what their own device signed, as the server handed
    /// it on, and by nothing the server says besides: not by a
    /// signature of another key, for another room or another account.
    /// The newest thing the account signed counts, and the channel's
    /// signed rules free the account once an admin kept it.
    #[test]
    fn a_ticket_listener_is_held_by_their_own_signature() {
        use heimdall_proto::moderation::{Listed, Policy};
        let (sam, other) = (
            heimdall_e2ee::AccountSecret::generate(),
            heimdall_e2ee::AccountSecret::generate(),
        );
        let keys = [sam.identity_key()];
        let at = 1_800_000_000;
        let listens = sam.sign_join_accept("room", "sam@example.org", &ticket(7), 0, true, at);
        let held = |joins: &[JoinAccept], keys: &[Vec<u8>], rules: Option<&Policy>| {
            listens_by_ticket(joins, &["room".to_string()], "Sam@example.org", keys, rules)
        };
        assert!(held(std::slice::from_ref(&listens), &keys, None));
        // Handed nothing, a server's word makes nobody a Listener.
        assert!(!held(&[], &keys, None));
        // Nor does a signature by a key that is not the account's, one
        // for another channel, or one whose terms were changed since.
        assert!(!held(
            std::slice::from_ref(&listens),
            &[other.identity_key()],
            None
        ));
        let forged = other.sign_join_accept("room", "sam@example.org", &ticket(7), 0, true, at);
        assert!(!held(std::slice::from_ref(&forged), &keys, None));
        let elsewhere =
            sam.sign_join_accept("other room", "sam@example.org", &ticket(7), 0, true, at);
        assert!(!held(&[elsewhere], &keys, None));
        let of_another = sam.sign_join_accept("room", "ana@example.org", &ticket(7), 0, true, at);
        assert!(!held(&[of_another], &keys, None));
        // A member who signed for a ticket that lets them talk is none,
        // though the server hands on the signature with the bit set.
        let talks = sam.sign_join_accept("room", "sam@example.org", &ticket(8), 0, false, at);
        let changed = JoinAccept {
            listener: true,
            ..talks.clone()
        };
        assert!(!held(std::slice::from_ref(&talks), &keys, None));
        assert!(!held(&[changed], &keys, None));
        // Nothing the account signs later frees it: not for a ticket
        // that lets them talk, signed a minute later or dated as far
        // ahead as a time goes. Before, the newest counted, so a
        // Listener freed itself with one signature.
        for when in [at + 60, u64::MAX] {
            let later = sam.sign_join_accept("room", "sam@example.org", &ticket(9), 0, false, when);
            assert!(held(&[listens.clone(), later.clone()], &keys, None));
            assert!(held(&[later, listens.clone()], &keys, None));
        }
        let earlier =
            sam.sign_join_accept("room", "sam@example.org", &ticket(9), 0, false, at - 60);
        assert!(held(&[earlier, listens.clone()], &keys, None));
        // A forged one that claims to be newer does not hide the real
        // one.
        let newer_forged =
            other.sign_join_accept("room", "sam@example.org", &ticket(7), 0, false, at + 600);
        assert!(held(&[listens.clone(), newer_forged], &keys, None));
        // Until the rules say an admin made them a full member after
        // they joined. Kept long before, and back with a listen-only
        // ticket: a Listener.
        let kept = |since| Policy {
            kept: vec![Listed {
                address: "sam@example.org".into(),
                since,
            }],
            ..Policy::default()
        };
        let one = std::slice::from_ref(&listens);
        assert!(!held(one, &keys, Some(&kept(at + 10))));
        assert!(held(one, &keys, Some(&kept(at - 86_400))));
        assert!(held(one, &keys, Some(&Policy::default())));
    }

    /// What an account signed to listen stays among what a device
    /// keeps of a room, whatever the account signs after it. Before,
    /// the newest four of an account were kept, of any kind, so four
    /// later signatures pushed the listen-only one out.
    #[test]
    fn what_an_account_signed_to_listen_is_not_pushed_out() {
        let sam = heimdall_e2ee::AccountSecret::generate();
        let keys = [sam.identity_key()];
        let at = 1_800_000_000;
        let sign = |n: u8, seconds: u32, listener: bool, at: u64| {
            sam.sign_join_accept("room", "sam@example.org", &ticket(n), seconds, listener, at)
        };
        let mut joins = Vec::new();
        keep_join(&mut joins, sign(1, 0, true, at));
        // For tickets that hold the account to nothing: not kept.
        for n in 2..12 {
            keep_join(&mut joins, sign(n, 0, false, at + u64::from(n)));
        }
        assert_eq!(joins.len(), 1);
        // For guest passes: the newest few are kept, beside it.
        for n in 12..22 {
            keep_join(&mut joins, sign(n, 3600, false, at + u64::from(n)));
        }
        assert_eq!(joins.len(), 1 + JOINS_EACH);
        assert!(listens_by_ticket(
            &joins,
            &["room".to_string()],
            "sam@example.org",
            &keys,
            None
        ));
        // The same one handed on again is kept once.
        keep_join(&mut joins, sign(1, 0, true, at));
        assert_eq!(joins.len(), 1 + JOINS_EACH);
        // Of many signed to listen, the newest few stay, and an older
        // one played again pushes out none of them.
        for n in 30..40 {
            keep_join(&mut joins, sign(n, 0, true, at + u64::from(n)));
        }
        keep_join(&mut joins, sign(29, 0, true, at + 1));
        let listens: Vec<u64> = joins.iter().filter(|a| a.listener).map(|a| a.at).collect();
        assert_eq!(listens, [at + 36, at + 37, at + 38, at + 39]);
        assert!(listens_by_ticket(
            &joins,
            &["room".to_string()],
            "sam@example.org",
            &keys,
            None
        ));
    }

    /// A server's word that a pass ended takes a guest out of the
    /// group only with the guest's own signature for a pass that is
    /// over: not one by another key, for another room or another
    /// account, not before its time, not long after, and not once an
    /// admin made the guest a member.
    #[test]
    fn a_guest_goes_only_on_their_own_signature_for_a_pass_that_is_over() {
        use heimdall_proto::moderation::{Listed, Policy};
        let (sam, other) = (
            heimdall_e2ee::AccountSecret::generate(),
            heimdall_e2ee::AccountSecret::generate(),
        );
        let keys = [sam.identity_key()];
        let (start, hour) = (1_800_000_000, 3600);
        let end = start + u64::from(hour);
        let signed =
            sam.sign_join_accept("room", "sam@example.org", &ticket(7), hour, false, start);
        assert!(pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (None, &[]),
            end
        ));
        assert!(pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (None, &[]),
            end + 86_400
        ));
        // A device that pins an older key and knows the listed one too.
        let both = [other.identity_key(), sam.identity_key()];
        assert!(pass_is_over(
            &signed,
            &["room".to_string()],
            &both,
            (None, &[]),
            end
        ));

        // The server names someone who signed for nothing, or hands on
        // a signature by a key that is not the account's.
        assert!(!pass_is_over(
            &signed,
            &["room".to_string()],
            &[],
            (None, &[]),
            end
        ));
        assert!(!pass_is_over(
            &signed,
            &["room".to_string()],
            &[other.identity_key()],
            (None, &[]),
            end
        ));
        let forged =
            other.sign_join_accept("room", "sam@example.org", &ticket(7), hour, false, start);
        assert!(!pass_is_over(
            &forged,
            &["room".to_string()],
            &keys,
            (None, &[]),
            end
        ));
        // What Sam signed for another channel, or what was changed
        // since: another account, a shorter pass, an earlier start.
        assert!(!pass_is_over(
            &signed,
            &["other room".to_string()],
            &keys,
            (None, &[]),
            end
        ));
        for changed in [
            JoinAccept {
                address: "ana@example.org".into(),
                ..signed.clone()
            },
            JoinAccept {
                seconds: 60,
                ..signed.clone()
            },
            JoinAccept {
                at: start - 86_400,
                ..signed.clone()
            },
        ] {
            assert!(!pass_is_over(
                &changed,
                &["room".to_string()],
                &keys,
                (None, &[]),
                end
            ));
        }
        // Not while the pass lasts, by this device's clock, whatever
        // the server's says. The clocks may be five minutes apart.
        assert!(!pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (None, &[]),
            start + 60
        ));
        assert!(!pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (None, &[]),
            end - 301
        ));
        assert!(pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (None, &[]),
            end - 300
        ));
        // Nor more than a day after: a server that kept the signature
        // cannot use it against a member who joined again since.
        assert!(!pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (None, &[]),
            end + 86_401
        ));
        // Nor once the rules say an admin made the guest a member.
        let kept = |since| Policy {
            kept: vec![Listed {
                address: "Sam@example.org".into(),
                since,
            }],
            ..Policy::default()
        };
        assert!(!pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (Some(&kept(start + 10)), &[]),
            end
        ));
        // Someone kept long before, who came back as a guest, goes.
        assert!(pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (Some(&kept(start - 86_400)), &[]),
            end
        ));
        assert!(pass_is_over(
            &signed,
            &["room".to_string()],
            &keys,
            (Some(&Policy::default()), &[]),
            end
        ));
    }

    /// A guest signed for the room the channel was in when they
    /// joined. When the channel moves to a new key, the guest comes
    /// along, and what they signed still ends their pass in the room
    /// the channel moved to. Before, the signature was for another
    /// room, so no device took the guest out. And an account that
    /// joined again by a link after the pass, as a member, is not put
    /// out by the old pass played again. Before, it was, for a day.
    #[test]
    fn a_pass_holds_through_a_move_and_not_after_joining_again() {
        let sam = heimdall_e2ee::AccountSecret::generate();
        let keys = [sam.identity_key()];
        let (start, hour) = (1_800_000_000, 3600);
        let end = start + u64::from(hour);
        let signed = sam.sign_join_accept(
            "old room",
            "Sam@example.org",
            &ticket(7),
            hour,
            false,
            start,
        );
        let moved = ["room".to_string(), "old room".to_string()];
        assert!(pass_is_over(&signed, &moved, &keys, (None, &[]), end));
        // A room the channel did not move from does not count.
        let elsewhere = ["room".to_string(), "another room".to_string()];
        assert!(!pass_is_over(&signed, &elsewhere, &keys, (None, &[]), end));

        // Sam joined again with a link an hour after the pass ended.
        let again = [("sam@example.org".to_string(), end + 3600)];
        assert!(!pass_is_over(
            &signed,
            &moved,
            &keys,
            (None, &again),
            end + 7200
        ));
        // His joining with the pass itself, or someone else's joining
        // again, does not count.
        let first = [("sam@example.org".to_string(), start)];
        assert!(pass_is_over(&signed, &moved, &keys, (None, &first), end));
        let other = [("ana@example.org".to_string(), end + 3600)];
        assert!(pass_is_over(
            &signed,
            &moved,
            &keys,
            (None, &other),
            end + 7200
        ));
    }

    #[test]
    fn a_guest_pass_is_said_with_its_end() {
        // Far ahead: another day, said with its date.
        let far = 4_118_083_200; // 1 July 2100, in every time zone
        let said = guest_pass_words("General", far);
        assert!(
            said.starts_with("Your guest pass for General ends on ") && said.ends_with('.'),
            "{said}"
        );
        assert!(said.contains("2100"), "{said}");
        // Later today, if the day has that much left: said with the
        // time alone.
        let zone = jiff::tz::TimeZone::system();
        let now = jiff::Timestamp::now();
        let soon = now.as_second() + 60;
        let same_day = jiff::Timestamp::from_second(soon)
            .unwrap()
            .to_zoned_datetime(zone.clone())
            .date()
            == now.to_zoned_datetime(zone).date();
        let said = guest_pass_words("General", soon as u64);
        if same_day {
            assert!(
                said.starts_with("Your guest pass for General ends at "),
                "{said}"
            );
            assert_eq!(
                said.len(),
                "Your guest pass for General ends at 18:00.".len()
            );
        }
        assert!(guest_words(far).starts_with("guest until "));
        assert_eq!(
            listener_words("General"),
            "You are a listener in General: you hear and read there, and cannot talk, write or react."
        );
    }
}
