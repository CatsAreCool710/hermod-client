//! Who comes into an invite-only channel's encrypted group, as this
//! device judges it.
//!
//! The key of an invite-only channel does not make anyone a member: a
//! join ticket does. The server that hosts the channel is never shown
//! a ticket: it knows each by its hash, and decides whom it lets open
//! the room. The members' devices do not take its word for it. Every
//! device that comes into the group shows, in the change that brings
//! it in, the ticket its account holds, as the ticket's maker signed
//! it, and what the account signed to join with it. That part of the
//! change is under the device's own signature, so no server can leave
//! it out or put another in. Each member's device then looks for the
//! maker's key in the group as it was just before, or on the channel's
//! signed staff list, and takes out a newcomer who shows no ticket, or
//! one that nobody there signed.
//!
//! A ticket's signed record is not the ticket. The channel's server has
//! every record, and could hand one to anybody. So what the newcomer
//! signed carries a second signature, by a key that follows from the
//! ticket itself and whose public half the maker signed into the
//! record. Only a device that was given the ticket can make it.
//!
//! A member whom this device is taking out of the group invites
//! nobody: not one whose own join it turned down, whom the rules ban,
//! or whose guest pass is over. And whom a device turns down it
//! remembers, in the account's vault, by address and identity key,
//! until the account is out of the group: a server that refuses the
//! change which takes someone out, and then closes the connection,
//! does not make the device forget.
//!
//! Two kinds of newcomer need no ticket: a device of an account that
//! already had a device in the group, and one of the channel's staff,
//! by the key on the signed staff list. Everyone else does. So a
//! member who was kicked, or whose every device is out of the group,
//! comes back only with a ticket that checks out, whatever the
//! channel's server lets in. A server that hosts a channel and works
//! with someone who holds its key gets that account nowhere, and
//! neither does a ticket made up in a member's name.
//!
//! In a room that a channel moved to, the ticket is the one the move
//! carried ([`hermod_proto::MoveNote`]), which the admin who moved
//! the channel signed for the new room.
//!
//! What a device cannot do is count a ticket's uses or tell an old
//! ticket from a new one: the channel's server does that. A ban is in
//! the channel's signed rules, and keeps an account out whatever
//! ticket it shows.

use hermod_e2ee::Joined;
use hermod_proto::due::{UsedBacking, used_backing};
use hermod_proto::moderation::{Admin, Policy};
use hermod_proto::{JoinAccept, JoinNote, same_address};

use super::{Mic, Out, Session, Speaker, Target, channel_words};

/// The most accounts the vault remembers as turned down in one room.
/// Each is still in the room's group, so there are no more of them
/// than the group has members. The limit keeps a server that hosts a
/// channel, and lets in one made-up device after another, from filling
/// the vault.
const MOST_REFUSED_KEPT: usize = 256;

/// What a device makes of someone who came into an invite-only
/// channel's group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// Needs no ticket: the account had a device in the group already,
    /// or is on the channel's staff.
    Unjudged,
    /// The ticket checks out.
    Keep,
    /// A member signed the ticket but their directory answer is pending.
    Waiting,
    /// A signed pass has ended. Wait for the host’s guest removal.
    Expired,
    /// The newcomer showed no ticket.
    NoTicket,
    /// The ticket does not check out, and why, in words for the user.
    Refuse(&'static str),
}

/// An account this device turned down: its address as addresses are
/// compared, and the identity key its device showed, base64url. Both,
/// since anyone who gets into the group can show a device under
/// another member's address, with a key of their own.
pub(super) type Refused = (String, String);

/// `m` as it is remembered when it is turned down.
pub(super) fn refused(m: &hermod_e2ee::Member) -> Refused {
    (
        hermod_proto::account_key(&m.address),
        hermod_proto::to_b64(&m.identity_key),
    )
}

/// What a device knows of those who may have made a ticket.
pub(super) struct Makers<'a> {
    /// The channel's signed staff list.
    pub(super) staff: &'a [Admin],
    /// The channel's signed rules.
    pub(super) rules: Option<&'a Policy>,
    /// Whether the account at an address is a guest of the channel.
    pub(super) guest: &'a dyn Fn(&str) -> bool,
    /// Whether the account at an address is a Listener in the channel.
    pub(super) listener: &'a dyn Fn(&str) -> bool,
    /// Whether a member of the group as it was belongs in it, as this
    /// device judges it ([`super::Policy::belongs`]): not one whose own
    /// join it turned down, whom the rules ban, or whose guest pass is
    /// over. Such a member is in the group only until the change that
    /// takes it out goes through.
    /// A review that needs the maker's device list returns None while
    /// it waits. Only a definite refusal can count against the newcomer.
    pub(super) belongs: &'a dyn Fn(&hermod_e2ee::Member) -> Option<bool>,
    /// The kicks of the newcomer's account this account remembers.
    pub(super) kicks: &'a [hermod_proto::due::ChannelAction],
    /// The newest list of the newcomer's account's devices this device
    /// has taken.
    pub(super) newest: Option<&'a hermod_proto::DeviceList>,
    /// The time by this device's clock.
    pub(super) now: u64,
}

/// Why a device that came in on backing already used is turned down at
/// once, in words for the user. None for a device missing from the
/// newest list this device has: it may be one the account just added,
/// so the account is looked up again before anyone is taken out for
/// that before releasing output.
fn used_words(used: UsedBacking) -> Option<&'static str> {
    match used {
        UsedBacking::GuestEnded => Some("the guest pass they joined with is over"),
        UsedBacking::Kicked => Some("they were kicked after the link they showed was made"),
        UsedBacking::OffList => None,
    }
}

/// Judges `joined`, a device that came into the group of the
/// invite-only channel in `room` by a change of its own, by what the
/// change itself carries. Nothing a server hands on is asked: a server
/// could leave it out.
pub(super) fn verdict(room: &str, joined: &Joined, makers: &Makers<'_>) -> Verdict {
    // Backing already used counts against anyone: a guest whose pass is
    // over, an account kicked after its link was made.
    let m = &joined.member;
    let terms = JoinNote::from_bytes(&joined.note);
    let used = |at| {
        used_backing(
            (&m.address, &m.device, &m.device_key),
            &terms,
            at,
            makers.kicks,
            makers.newest,
        )
    };
    // A valid pass ending does not make the original join an invalid
    // admission. A promotion must cover the very same signed acceptance.
    let expired = matches!(used(makers.now), Some(UsedBacking::GuestEnded));
    if let Some(why) = used(if expired { 0 } else { makers.now }).and_then(used_words) {
        return Verdict::Refuse(why);
    }
    // An account that changed its keys comes back into its own
    // channels. That its key changed is not passed over: the pins say
    // so in each channel, warn before the next talk, and hold the audio
    // of a member who was verified ([`super::pins`]).
    if !expired && joined.had_place() {
        return Verdict::Unjudged;
    }
    // The staff are members by the signed staff list, with the key it
    // names: they made the channel, or its owners put them there.
    if makers.staff.iter().any(|a| {
        same_address(&a.address, &joined.member.address) && a.key == joined.member.identity_key
    }) {
        return Verdict::Unjudged;
    }
    let note = JoinNote::from_bytes(&joined.note);
    let Some(record) = note.ticket else {
        return Verdict::NoTicket;
    };
    // The staff sign with the keys on the signed staff list. A member's
    // key is the one its devices showed in the group, just before.
    // One of the staff who signed it in their own name: a record that
    // names another as its maker is not the staff's.
    let by_staff = makers
        .staff
        .iter()
        .any(|a| same_address(&a.address, &record.by) && record.holds(room, &a.key));
    let mut signed = joined
        .before
        .iter()
        .filter(|m| same_address(&m.address, &record.by) && record.holds(room, &m.identity_key))
        .peekable();
    if !by_staff && signed.peek().is_none() {
        return Verdict::Refuse("nobody in the channel signed the link");
    }
    // What the newcomer signed to join counts only by the key in the
    // credential the group checked, for this room and this ticket. No
    // ticket is taken without it: the members hold a guest and a
    // Listener to it.
    let Some(accept) = &note.accept else {
        return Verdict::Refuse("their app did not show what they signed to join");
    };
    if !same_address(&accept.address, &joined.member.address)
        || !accept.holds(room, &joined.member.identity_key)
        || !record.fits(accept)
    {
        return Verdict::Refuse("the link they showed is not the one they signed for");
    }
    // The ticket's record is no secret: the server that hosts the
    // channel has every one, and hands them out. The ticket is. Its
    // own key signed what the newcomer signed, so the newcomer holds
    // the ticket, and did not get the record from a server.
    if !accept.proved(room, &record.key) {
        return Verdict::Refuse("they did not show that they hold the link");
    }
    if expired && !makers.rules.is_some_and(|r| r.keeps(&m.address, accept.at)) {
        return Verdict::Expired;
    }
    if by_staff {
        return Verdict::Keep;
    }
    // A maker this device is taking out of the group invites nobody:
    // someone who came in with no ticket would otherwise bring in the
    // next, before the change that takes them out goes through.
    let mut waiting = false;
    if !signed.any(|m| match (makers.belongs)(m) {
        Some(belongs) => belongs,
        None => {
            waiting = true;
            false
        }
    }) {
        if waiting {
            return Verdict::Waiting;
        }
        return Verdict::Refuse("whoever made the link does not belong in the channel");
    }
    if makers.rules.is_some_and(|rules| rules.no_member_invites) {
        return Verdict::Refuse("only the channel's staff can invite people to it");
    }
    if (makers.guest)(&record.by) {
        return Verdict::Refuse("a guest made the link, and guests cannot invite");
    }
    if (makers.listener)(&record.by) && !record.listener {
        return Verdict::Refuse("a Listener made the link, and it is not listen-only");
    }
    Verdict::Keep
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Looks at the devices that came into groups by the changes this
    /// device applied since the last call, in room `id`, whose server
    /// sent the change with `accept`. An account that came into an
    /// invite-only channel with no ticket, or with one that does not
    /// check out, no longer belongs ([`super::Policy::belongs`]), so
    /// the device holds output and requests a backed removal from the host.
    pub(super) fn joins_judged(&mut self, id: &str, accept: Option<JoinAccept>) -> Vec<Out> {
        let mut out = Vec::new();
        for joined in self.keys.take_joins() {
            if joined.room != id {
                continue;
            }
            let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone())
            else {
                continue;
            };
            if !self.is_private(&name) || same_address(&joined.member.address, &self.address) {
                continue;
            }
            let staff = self.channel_admins(&name);
            let rules = self.channel_rules(id);
            let policy = self.policy(id);
            let kicks = self.kicks_of(id, &joined.member.address);
            let newest = self.newest_list(&joined.member.address);
            let note = JoinNote::from_bytes(&joined.note);
            let origin = note.accept.as_ref().and_then(|a| {
                self.rooms_back(id)
                    .into_iter()
                    .find(|room| a.holds(room, &joined.member.identity_key))
            });
            let verdict = verdict(
                origin.as_deref().unwrap_or(id),
                &joined,
                &Makers {
                    staff: &staff,
                    rules: rules.as_ref(),
                    guest: &|address| self.guest_until(id, address).is_some(),
                    listener: &|address| self.is_listener(id, address),
                    // Record the join against the rules at this change.
                    // The separate admission review waits for the maker's
                    // device list before releasing anything.
                    belongs: &|m| Some(policy.belongs(m)),
                    kicks: &kicks,
                    newest: newest.as_ref(),
                    now: super::unix_now(),
                },
            );
            // What the newcomer signed, from the change itself: kept
            // as what a server hands on is, and checked when it counts.
            if let Some(shown) = JoinNote::from_bytes(&joined.note).accept
                && same_address(&shown.address, &joined.member.address)
            {
                self.joined_with(id, shown);
            }
            let who = refused(&joined.member);
            let why = match verdict {
                // One of the staff, by the key on the signed staff
                // list, is a member whatever was made of an earlier
                // join of theirs.
                Verdict::Unjudged => {
                    if staff.iter().any(|a| {
                        same_address(&a.address, &joined.member.address)
                            && a.key == joined.member.identity_key
                    }) {
                        out.extend(self.join_taken(id, &who));
                    }
                    continue;
                }
                Verdict::Keep => {
                    // Let in by a link: a guest pass the account signed
                    // before is not the last word on it. The ticket a
                    // move carried is no new link: every member who
                    // followed the move signs for it, guests too.
                    let note = JoinNote::from_bytes(&joined.note);
                    if let (Some(record), Some(accept)) = (note.ticket, note.accept)
                        && !self
                            .vault
                            .move_passes
                            .get(id)
                            .is_some_and(|pass| pass.record.hash == record.hash)
                    {
                        self.rejoined(id, &accept.address, accept.at);
                    }
                    out.extend(self.join_taken(id, &who));
                    continue;
                }
                Verdict::Waiting | Verdict::Expired => continue,
                Verdict::NoTicket => None,
                Verdict::Refuse(why) => Some(why),
            };
            tracing::warn!(
                ?why,
                "a device joined an invite-only channel with no ticket that checks out"
            );
            let (new, kept) = self.join_refused(id, who);
            out.extend(kept);
            if new {
                let who = self.display(&joined.member.address);
                let shown = channel_words(&name);
                self.say(match why {
                    None => format!(
                        "{who} came into {shown} with no invite link to show, and is not on its staff. Waiting for the server to request their removal."
                    ),
                    Some(why) => format!(
                        "{who} joined {shown} with an invite link that did not check out: {why}. Waiting for the server to request their removal."
                    ),
                });
            }
        }
        // What the account signed says whether it joined to listen
        // only. It is kept, and checked when it counts.
        if let Some(accept) = accept {
            self.joined_with(id, accept);
        }
        out
    }

    /// The accounts this account's devices turned down in room `id`
    /// and have not seen go: those this device turned down while
    /// connected, and those the vault remembers.
    pub(super) fn refused_in(&self, id: &str) -> std::collections::HashSet<Refused> {
        let mut all = self.refused_joins.get(id).cloned().unwrap_or_default();
        if let Some(kept) = self.vault.refused_joins.get(id) {
            all.extend(kept.iter().cloned());
        }
        all
    }

    /// Remembers that `who` does not belong in the group of room `id`,
    /// here and in the vault. Says whether that is news to this
    /// device, and gives what saving it sends.
    fn join_refused(&mut self, id: &str, who: Refused) -> (bool, Vec<Out>) {
        let new = self
            .refused_joins
            .entry(id.to_string())
            .or_default()
            .insert(who.clone());
        let kept = self.vault.refused_joins.get(id);
        // The vault holds only so many for a room. Beyond that this
        // device still remembers them for as long as it is connected.
        if kept.is_some_and(|k| k.contains(&who) || k.len() >= MOST_REFUSED_KEPT) {
            return (new, Vec::new());
        }
        let room = id.to_string();
        let out = self.edit(move |v| {
            v.refused_joins
                .entry(room.clone())
                .or_default()
                .insert(who.clone());
        });
        (new, out)
    }

    /// `who` came into the group of room `id` with a ticket that checks
    /// out, or is on the channel's staff: no longer turned down.
    fn join_taken(&mut self, id: &str, who: &Refused) -> Vec<Out> {
        if let Some(refused) = self.refused_joins.get_mut(id) {
            refused.remove(who);
        }
        if !self
            .vault
            .refused_joins
            .get(id)
            .is_some_and(|kept| kept.contains(who))
        {
            return Vec::new();
        }
        let (room, who) = (id.to_string(), who.clone());
        self.edit(move |v| {
            if let Some(kept) = v.refused_joins.get_mut(&room) {
                kept.remove(&who);
                if kept.is_empty() {
                    v.refused_joins.remove(&room);
                }
            }
        })
    }

    /// Everyone in the group of room `id` belongs there: whoever was
    /// turned down is out of it, and is forgotten. An account that
    /// comes in again is judged again.
    pub(super) fn refused_settled(&mut self, id: &str) -> Vec<Out> {
        self.refused_joins.remove(id);
        if !self.vault.refused_joins.contains_key(id) {
            return Vec::new();
        }
        let room = id.to_string();
        self.edit(move |v| {
            v.refused_joins.remove(&room);
        })
    }

    /// The members' devices took this device out of the group of room
    /// `id` again and again: what it showed them did not check out, or
    /// it had nothing to show, as after a kick or when the account has
    /// no device left in the group. The channel stays in the list with
    /// nothing in it, closed, and the channel's server is told that
    /// this account left, so that a new invite link is taken as one
    /// for a new member.
    pub(super) fn join_turned_down(&mut self, id: &str) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        self.pending_rules.remove(id);
        self.room_gone(id);
        if let Some(r) = self.rooms.get_mut(id) {
            r.opened = false;
            r.removals = 0;
        }
        self.join_notes.remove(id);
        self.join_accepts.remove(id);
        let with_ticket = self.ticket_joins.remove(id).is_some();
        self.passes.remove(id);
        self.forget_joins(id);
        self.keys.forget(id);
        // Said here: not again when the channel does not open.
        self.ticket_said.insert(id.to_string());
        let shown = channel_words(&name);
        self.say(if with_ticket {
            format!(
                "The members' apps did not take the invite link you joined {shown} with: they could not check who made it. {shown} stays in your channels, closed. Ask a member for a new invite link, and join with it."
            )
        } else {
            format!(
                "The members' apps did not let this device back into {shown}: your account has no device left in the channel, and no invite link that they take. {shown} stays in your channels, closed. Ask a member for a new invite link, and join with it."
            )
        });
        self.lists_changed();
        let gone = id.to_string();
        self.refused_joins.remove(id);
        let mut out = self.edit(move |v| {
            v.move_passes.remove(&gone);
            v.refused_joins.remove(&gone);
        });
        out.extend(self.send_leave(id));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hermod_e2ee::{AccountSecret, Member};
    use hermod_proto::moderation::Level;
    use hermod_proto::{JoinTicket, TicketRecord, TicketTerms};

    const ROOM: &str = "room";

    /// A join ticket for the tests: the same for the same number.
    fn held(n: u8) -> JoinTicket {
        JoinTicket::from_text(&hermod_proto::to_b64(&[n; 16])).unwrap()
    }

    /// The hash and the key a ticket's record names.
    fn named(ticket: &JoinTicket) -> (Vec<u8>, Vec<u8>) {
        (ticket.hash().to_vec(), ticket.key())
    }

    fn member(address: &str, secret: &AccountSecret) -> Member {
        Member {
            address: address.into(),
            device: "device".into(),
            identity_key: secret.identity_key(),
            device_key: vec![1; 32],
            leaf: 0,
        }
    }

    fn terms(listener: bool) -> TicketTerms {
        TicketTerms {
            uses: Some(1),
            listener,
            ..TicketTerms::default()
        }
    }

    /// Kim and Ana are in the group. Sam comes in.
    struct Scene {
        kim: AccountSecret,
        ana: AccountSecret,
        sam: AccountSecret,
        owner: AccountSecret,
    }

    impl Scene {
        fn new() -> Scene {
            Scene {
                kim: AccountSecret::generate(),
                ana: AccountSecret::generate(),
                sam: AccountSecret::generate(),
                owner: AccountSecret::generate(),
            }
        }

        fn staff(&self) -> Vec<Admin> {
            vec![Admin {
                address: "owner@example.org".into(),
                key: self.owner.identity_key(),
                level: Level::Owner,
            }]
        }

        fn ticket(&self, by: &AccountSecret, address: &str, listener: bool) -> TicketRecord {
            let (hash, key) = named(&held(7));
            by.sign_ticket(
                ROOM,
                address,
                (&hash, &key),
                &terms(listener),
                1_800_000_000,
            )
        }

        fn accept(&self, listener: bool) -> JoinAccept {
            self.sam.sign_join_accept(
                ROOM,
                "sam@example.net",
                &held(7),
                0,
                listener,
                1_800_000_100,
            )
        }

        /// Sam's device comes in and shows `ticket` and `accept`.
        fn joined(&self, ticket: Option<TicketRecord>, accept: Option<JoinAccept>) -> Joined {
            Joined {
                room: ROOM.into(),
                member: member("sam@example.net", &self.sam),
                note: JoinNote { ticket, accept }.to_bytes(),
                before: vec![
                    member("kim@example.org", &self.kim),
                    member("ana@example.org", &self.ana),
                ],
            }
        }

        fn judge(&self, joined: &Joined) -> Verdict {
            let staff = self.staff();
            verdict(
                ROOM,
                joined,
                &Makers {
                    staff: &staff,
                    rules: None,
                    guest: &|_| false,
                    listener: &|_| false,
                    belongs: &|_| Some(true),
                    kicks: &[],
                    newest: None,
                    now: 0,
                },
            )
        }
    }

    fn refused(verdict: Verdict) -> bool {
        matches!(verdict, Verdict::Refuse(_))
    }

    /// A member's ticket is taken when the member's own key signed it,
    /// and the staff's when a key on the staff list did, with what the
    /// newcomer signed for it. Without that, no ticket is taken.
    #[test]
    fn a_ticket_its_maker_signed_lets_the_newcomer_stay() {
        let s = Scene::new();
        let kims = s.ticket(&s.kim, "kim@example.org", false);
        assert_eq!(
            s.judge(&s.joined(Some(kims.clone()), Some(s.accept(false)))),
            Verdict::Keep
        );
        assert!(refused(s.judge(&s.joined(Some(kims), None))));
        // The owner has no device in the group now: the staff list has
        // the key.
        let owners = s.ticket(&s.owner, "owner@example.org", false);
        assert_eq!(
            s.judge(&s.joined(Some(owners), Some(s.accept(false)))),
            Verdict::Keep
        );
        // A record the owner's key signed in a member's name is neither
        // the owner's nor the member's.
        let as_kim = s.ticket(&s.owner, "kim@example.org", false);
        assert!(refused(
            s.judge(&s.joined(Some(as_kim), Some(s.accept(false))))
        ));
    }

    /// Whoever comes into the group with nothing to show is taken out:
    /// the channel's key alone, with a server that lets its holder in,
    /// makes nobody a member. What the account signed, with no ticket
    /// beside it, is nothing to show either.
    #[test]
    fn nobody_stays_without_a_ticket() {
        let s = Scene::new();
        assert_eq!(s.judge(&s.joined(None, None)), Verdict::NoTicket);
        assert_eq!(
            s.judge(&s.joined(None, Some(s.accept(false)))),
            Verdict::NoTicket
        );
        // A note that is not one says nothing.
        let mut garbled = s.joined(None, None);
        garbled.note = b"{".to_vec();
        assert_eq!(s.judge(&garbled), Verdict::NoTicket);
    }

    /// A device of an account that is in the group, and one of the
    /// channel's staff by the key on the staff list, need no ticket.
    /// Someone who only has a staff member's address does.
    #[test]
    fn a_second_device_and_the_staff_need_no_ticket() {
        let s = Scene::new();
        let mut second = s.joined(None, None);
        second.before.push(member("sam@example.net", &s.sam));
        assert_eq!(s.judge(&second), Verdict::Unjudged);
        // An account that changed its keys comes back as itself: the
        // change of key is said and held to by the pins, not here.
        let mut other_keys = s.joined(None, None);
        other_keys
            .before
            .push(member("Sam@Example.Net", &AccountSecret::generate()));
        assert_eq!(s.judge(&other_keys), Verdict::Unjudged);

        let mut owner = s.joined(None, None);
        owner.member = member("Owner@Example.Org", &s.owner);
        assert_eq!(s.judge(&owner), Verdict::Unjudged);
        let mut imposter = s.joined(None, None);
        imposter.member = member("owner@example.org", &s.sam);
        assert_eq!(s.judge(&imposter), Verdict::NoTicket);
    }

    /// A ticket a server made up in a member's name has no signature by
    /// that member's key, and its holder is taken out. So is one signed
    /// by someone who is not in the group, one in another member's
    /// name, and one for another room.
    #[test]
    fn a_ticket_nobody_in_the_channel_signed_is_refused() {
        let s = Scene::new();
        let server = AccountSecret::generate();
        let (hash, key) = named(&held(7));
        for ticket in [
            // The server's own key, in Kim's name.
            s.ticket(&server, "kim@example.org", false),
            // Someone who is not in the channel, in their own name.
            s.ticket(&server, "eve@example.net", false),
            // Ana's key, in Kim's name.
            s.ticket(&s.ana, "kim@example.org", false),
            // Kim's, for another room: the one a channel left, say.
            s.kim.sign_ticket(
                "another room",
                "kim@example.org",
                (&hash, &key),
                &terms(false),
                1_800_000_000,
            ),
            // Kim's, with a term changed since she signed.
            TicketRecord {
                uses: Some(50),
                ..s.ticket(&s.kim, "kim@example.org", false)
            },
        ] {
            assert!(refused(s.judge(&s.joined(Some(ticket.clone()), None))));
            assert!(refused(
                s.judge(&s.joined(Some(ticket), Some(s.accept(false))))
            ));
        }
        // Sam's own, who was not in the group before.
        let own = s.ticket(&s.sam, "sam@example.net", false);
        assert!(refused(
            s.judge(&s.joined(Some(own), Some(s.accept(false))))
        ));
    }

    /// What the newcomer signed is for the ticket shown: the same
    /// hash, and listen-only if the ticket is.
    #[test]
    fn the_ticket_shown_is_the_one_signed_for() {
        let s = Scene::new();
        let listen = s.ticket(&s.kim, "kim@example.org", true);
        assert!(refused(
            s.judge(&s.joined(Some(listen.clone()), Some(s.accept(false))))
        ));
        assert!(refused(s.judge(&s.joined(Some(listen.clone()), None))));
        assert_eq!(
            s.judge(&s.joined(Some(listen), Some(s.accept(true)))),
            Verdict::Keep
        );
        let (hash, key) = named(&held(8));
        let other = s
            .kim
            .sign_ticket(ROOM, "kim@example.org", (&hash, &key), &terms(false), 1);
        assert!(refused(
            s.judge(&s.joined(Some(other), Some(s.accept(false))))
        ));
    }

    /// A ticket's record is no secret: the server that hosts the
    /// channel takes every one in, and hands them out. Whoever shows a
    /// real record, with their own signature for it, and does not hold
    /// the ticket is taken out: only the ticket makes the second
    /// signature. So a hosting server that works with someone who
    /// holds the channel's key gets them nowhere with a member's
    /// ticket.
    #[test]
    fn a_record_without_the_ticket_lets_nobody_stay() {
        let s = Scene::new();
        let kims = s.ticket(&s.kim, "kim@example.org", false);
        let owners = s.ticket(&s.owner, "owner@example.org", false);
        let real = s.accept(false);
        // Signed by Sam, for Kim's ticket by its hash, and proved with
        // a ticket of Sam's own making.
        let guessed = s
            .sam
            .sign_join_accept(ROOM, "sam@example.net", &held(9), 0, false, 1);
        let other_ticket = JoinAccept {
            ticket: real.ticket.clone(),
            signature: real.signature.clone(),
            at: real.at,
            ..guessed
        };
        // Sam's own signature in the place of the ticket's.
        let own_twice = JoinAccept {
            proof: real.signature.clone(),
            ..real.clone()
        };
        // The record's maker's signature there.
        let makers = JoinAccept {
            proof: kims.signature.clone(),
            ..real.clone()
        };
        let none = JoinAccept {
            proof: Vec::new(),
            ..real.clone()
        };
        for forged in [other_ticket, own_twice, makers, none] {
            for record in [&kims, &owners] {
                assert_eq!(
                    s.judge(&s.joined(Some(record.clone()), Some(forged.clone()))),
                    Verdict::Refuse("they did not show that they hold the link"),
                    "{forged:?}"
                );
            }
        }
        // What another account signed and proved for the same ticket,
        // as the server saw it go by, is not the newcomer's.
        let anas = s
            .ana
            .sign_join_accept(ROOM, "ana@example.org", &held(7), 0, false, 1);
        assert!(refused(
            s.judge(&s.joined(Some(kims.clone()), Some(anas.clone())))
        ));
        // Nor is it with the newcomer's name and signature put on it:
        // the ticket signed for Ana, not for Sam.
        let relabeled = JoinAccept {
            proof: anas.proof,
            ..s.sam
                .sign_join_accept(ROOM, "sam@example.net", &held(9), 0, false, 1)
        };
        let relabeled = JoinAccept {
            ticket: real.ticket.clone(),
            ..relabeled
        };
        assert!(refused(s.judge(&s.joined(Some(kims), Some(relabeled)))));
    }

    /// A member whom this device is taking out of the group invites
    /// nobody. Someone who came in with no ticket, and whom the
    /// channel's server keeps in the group for a while, would
    /// otherwise make a ticket and bring in the next, who would stay.
    #[test]
    fn a_maker_who_does_not_belong_invites_nobody() {
        let s = Scene::new();
        let staff = s.staff();
        let eve = AccountSecret::generate();
        let (hash, key) = named(&held(7));
        let eves = eve.sign_ticket(
            ROOM,
            "eve@example.net",
            (&hash, &key),
            &terms(false),
            1_800_000_000,
        );
        // Eve is in the group, as the change found it.
        let mut joined = s.joined(Some(eves), Some(s.accept(false)));
        joined.before.push(member("eve@example.net", &eve));
        let judge = |belongs: &dyn Fn(&hermod_e2ee::Member) -> Option<bool>| {
            verdict(
                ROOM,
                &joined,
                &Makers {
                    staff: &staff,
                    rules: None,
                    guest: &|_| false,
                    listener: &|_| false,
                    belongs,
                    kicks: &[],
                    newest: None,
                    now: 0,
                },
            )
        };
        // A member like any other: her ticket counts.
        assert_eq!(judge(&|_| Some(true)), Verdict::Keep);
        assert_eq!(judge(&|_| None), Verdict::Waiting);
        // Turned down herself, or banned, or a guest whose pass is
        // over: it does not.
        assert_eq!(
            judge(&|m| Some(m.address != "eve@example.net")),
            Verdict::Refuse("whoever made the link does not belong in the channel")
        );
        // A device under Eve's address with another key says nothing
        // about Eve: the one that signed is hers.
        let eve_key = eve.identity_key();
        assert_eq!(judge(&|m| Some(m.identity_key == eve_key)), Verdict::Keep);
    }

    /// What is shown as the newcomer's signature counts only if it is:
    /// for this account, this room, and by the key its device shows.
    #[test]
    fn what_another_signed_is_not_the_newcomers() {
        let s = Scene::new();
        let kims = s.ticket(&s.kim, "kim@example.org", false);
        let ana = s
            .ana
            .sign_join_accept(ROOM, "ana@example.org", &held(7), 0, false, 1);
        let elsewhere =
            s.sam
                .sign_join_accept("another room", "sam@example.net", &held(7), 0, false, 1);
        let other_key = s
            .kim
            .sign_join_accept(ROOM, "sam@example.net", &held(7), 0, false, 1);
        for accept in [ana, elsewhere, other_key] {
            assert!(refused(
                s.judge(&s.joined(Some(kims.clone()), Some(accept)))
            ));
        }
    }

    /// A member's ticket counts only where members may invite: not
    /// where the rules keep that to the staff, not from a guest, and
    /// from a Listener only if it is listen-only. The staff's always
    /// counts.
    #[test]
    fn the_maker_may_make_such_a_ticket() {
        let s = Scene::new();
        let staff = s.staff();
        let staff_only = Policy {
            no_member_invites: true,
            ..Policy::default()
        };
        let kims = s.joined(
            Some(s.ticket(&s.kim, "kim@example.org", false)),
            Some(s.accept(false)),
        );
        let owners = s.joined(
            Some(s.ticket(&s.owner, "owner@example.org", false)),
            Some(s.accept(false)),
        );
        let judge = |joined: &Joined, rules: Option<&Policy>, guest: bool, listener: bool| {
            verdict(
                ROOM,
                joined,
                &Makers {
                    staff: &staff,
                    rules,
                    guest: &|a| guest && a == "kim@example.org",
                    listener: &|a| listener && a == "kim@example.org",
                    belongs: &|_| Some(true),
                    kicks: &[],
                    newest: None,
                    now: 0,
                },
            )
        };
        assert_eq!(judge(&kims, None, false, false), Verdict::Keep);
        assert!(refused(judge(&kims, Some(&staff_only), false, false)));
        assert_eq!(judge(&owners, Some(&staff_only), true, true), Verdict::Keep);
        assert!(refused(judge(&kims, None, true, false)));
        assert!(refused(judge(&kims, None, false, true)));
        let listen = s.joined(
            Some(s.ticket(&s.kim, "kim@example.org", true)),
            Some(s.accept(true)),
        );
        assert_eq!(judge(&listen, None, false, true), Verdict::Keep);
    }
}
