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
//! react. The channel's signed rules list its Listeners, each with the
//! time it was listed. What comes from one of those is dropped here,
//! whatever the server lets through: live, and kept if the sender
//! sealed a time in it that is not before the listing. The server also
//! names those who joined with a listen-only ticket. That is its word:
//! it is shown, and nothing is dropped on it.

use std::time::{Duration, Instant};

use heimdall_proto::moderation::Level;
use heimdall_proto::{GuestAccept, GuestInfo, RoomRequest, same_address};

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

/// Most guests, Listeners or ended passes taken from one message of the
/// server's.
const MOST_NAMED: usize = 5000;

/// What the server that hosts a channel said of its guests and of those
/// who joined it with a listen-only ticket, and what this device said
/// of that to its user.
#[derive(Default)]
pub(super) struct Passes {
    guests: Vec<GuestInfo>,
    /// Those who joined with a listen-only ticket, as addresses.
    listeners: Vec<String>,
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

    /// Whether the account at `address` joined room `id` with a
    /// listen-only ticket, as the server that hosts it says.
    fn ticket_listener(&self, id: &str, address: &str) -> bool {
        self.passes
            .get(id)
            .is_some_and(|p| p.listeners.iter().any(|l| same_address(l, address)))
    }

    /// Whether what the account at `address` sent in room `id` is
    /// dropped because it is a Listener there: by the channel's signed
    /// rules alone, never by what the server says. `at` is the time the
    /// sender sealed in something the server kept, and none for what
    /// comes live. What a Listener sent before being listed stays.
    pub(super) fn listener_drops(&self, id: &str, address: &str, at: Option<u64>) -> bool {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| &r.conversation) else {
            return false;
        };
        let Some(since) = self
            .channel_rules(id)
            .and_then(|rules| rules.listener_since(address))
        else {
            return false;
        };
        at.is_none_or(|at| at >= since)
            && !self
                .channel_admins(name)
                .iter()
                .any(|a| same_address(&a.address, address))
    }

    /// Whether the account at `address` is a Listener in room `id`, as
    /// it is shown and as this account is told of itself: the
    /// channel's signed rules list it, or the server says it joined
    /// with a listen-only ticket. Nobody on the channel's staff is one.
    /// What others send is dropped by [`Session::listener_drops`].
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
    /// until when, and who joined with a listen-only ticket.
    pub(super) fn passes_arrived(
        &mut self,
        id: &str,
        guests: Vec<GuestInfo>,
        listeners: Vec<String>,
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
        let listeners: Vec<String> = listeners
            .into_iter()
            .take(MOST_NAMED)
            .map(|l| one_line(&l, 320).to_lowercase())
            .collect();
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
        p.listeners = listeners;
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
        accepted: Vec<GuestAccept>,
    ) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        let staff = self.channel_admins(&name);
        let rules = self.channel_rules(id);
        let me = self.address.clone();
        let now = Instant::now();
        let clock = super::unix_now();
        let mut out_of_group = Vec::new();
        for accept in accepted.into_iter().take(MOST_NAMED) {
            let address = one_line(&accept.address, 320).to_lowercase();
            if same_address(&address, &me)
                || staff.iter().any(|a| same_address(&a.address, &address))
                || !pass_is_over(
                    &accept,
                    id,
                    &self.identity_keys(&address),
                    rules.as_ref(),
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
            p.listeners.retain(|l| !same_address(l, &address));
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
        let wait = u64::from(u32::from_be_bytes(
            heimdall_e2ee::RoomKey::random().to_bytes()[..4]
                .try_into()
                .expect("four bytes"),
        )) % MOVE_WITHIN_MS;
        self.key_moves.insert(
            id.to_string(),
            tokio::time::Instant::now() + Duration::from_millis(wait),
        );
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
            // With the time: what they sent before stays, and what a
            // server hands on as kept from after it is dropped.
            let since = self.sign_time();
            return self.publish(id, RuleChange::Listener(address, Some(since)));
        }
        if !listed && !by_ticket {
            self.say(format!("{name} is not a listener in {channel}."));
            return Vec::new();
        }
        let mut out = Vec::new();
        if by_ticket {
            // They joined with a listen-only ticket, which the server
            // holds them to until one of the staff says otherwise.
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
            out.extend(self.publish(id, RuleChange::Listener(address, None)));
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
    pub(super) fn passes_summary(&self, id: &str) -> Vec<String> {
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
        let mut listeners: Vec<String> = self
            .channel_rules(id)
            .map(|rules| rules.listeners.into_iter().map(|l| l.address).collect())
            .unwrap_or_default();
        if let Some(p) = self.passes.get(id) {
            for l in &p.listeners {
                if !listeners.iter().any(|known| same_address(known, l)) {
                    listeners.push(l.clone());
                }
            }
        }
        let listeners: Vec<String> = listeners
            .iter()
            .filter(|l| self.is_listener(id, l))
            .map(|l| self.display(l))
            .collect();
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
fn pass_is_over(
    accept: &GuestAccept,
    room: &str,
    keys: &[Vec<u8>],
    rules: Option<&heimdall_proto::moderation::Policy>,
    now: u64,
) -> bool {
    accept.ended(now)
        && !rules.is_some_and(|r| r.keeps(&accept.address, accept.at))
        && keys.iter().any(|key| accept.holds(room, key))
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
        let signed = sam.sign_guest_accept("room", "sam@example.org", &[7; 32], hour, start);
        assert!(pass_is_over(&signed, "room", &keys, None, end));
        assert!(pass_is_over(&signed, "room", &keys, None, end + 86_400));
        // A device that pins an older key and knows the listed one too.
        let both = [other.identity_key(), sam.identity_key()];
        assert!(pass_is_over(&signed, "room", &both, None, end));

        // The server names someone who signed for nothing, or hands on
        // a signature by a key that is not the account's.
        assert!(!pass_is_over(&signed, "room", &[], None, end));
        assert!(!pass_is_over(
            &signed,
            "room",
            &[other.identity_key()],
            None,
            end
        ));
        let forged = other.sign_guest_accept("room", "sam@example.org", &[7; 32], hour, start);
        assert!(!pass_is_over(&forged, "room", &keys, None, end));
        // What Sam signed for another channel, or what was changed
        // since: another account, a shorter pass, an earlier start.
        assert!(!pass_is_over(&signed, "other room", &keys, None, end));
        for changed in [
            GuestAccept {
                address: "ana@example.org".into(),
                ..signed.clone()
            },
            GuestAccept {
                seconds: 60,
                ..signed.clone()
            },
            GuestAccept {
                at: start - 86_400,
                ..signed.clone()
            },
        ] {
            assert!(!pass_is_over(&changed, "room", &keys, None, end));
        }
        // Not while the pass lasts, by this device's clock, whatever
        // the server's says. The clocks may be five minutes apart.
        assert!(!pass_is_over(&signed, "room", &keys, None, start + 60));
        assert!(!pass_is_over(&signed, "room", &keys, None, end - 301));
        assert!(pass_is_over(&signed, "room", &keys, None, end - 300));
        // Nor more than a day after: a server that kept the signature
        // cannot use it against a member who joined again since.
        assert!(!pass_is_over(&signed, "room", &keys, None, end + 86_401));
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
            "room",
            &keys,
            Some(&kept(start + 10)),
            end
        ));
        // Someone kept long before, who came back as a guest, goes.
        assert!(pass_is_over(
            &signed,
            "room",
            &keys,
            Some(&kept(start - 86_400)),
            end
        ));
        assert!(pass_is_over(
            &signed,
            "room",
            &keys,
            Some(&Policy::default()),
            end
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
