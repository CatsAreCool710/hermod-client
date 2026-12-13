//! Who comes into an invite-only channel's encrypted group, as this
//! device judges it.
//!
//! The key of an invite-only channel does not make anyone a member: a
//! join ticket does. The server that hosts the channel checks a ticket
//! by its hash, and decides whom it lets open the room. The members'
//! devices do not take its word for it. Every device that comes into
//! the group shows, in the change that brings it in, the ticket its
//! account holds, as the ticket's maker signed it, and for a guest
//! pass or a listen-only ticket what the account signed to join with
//! it. That part of the change is under the device's own signature,
//! so no server can leave it out or put another in. Each member's
//! device then looks for the maker's key in the group as it was just
//! before, or on the channel's signed staff list, and takes out a
//! newcomer who shows no ticket, or one that nobody there signed.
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
//! carried ([`heimdall_proto::MoveNote`]), which the admin who moved
//! the channel signed for the new room.
//!
//! What a device cannot do is count a ticket's uses or tell an old
//! ticket from a new one: the channel's server does that. A ban is in
//! the channel's signed rules, and keeps an account out whatever
//! ticket it shows.

use heimdall_e2ee::Joined;
use heimdall_proto::moderation::{Admin, Policy};
use heimdall_proto::{JoinAccept, JoinNote, RoomRequest, same_address};

use super::{Mic, Out, Session, Speaker, Target, channel_words, room};

/// What a device makes of someone who came into an invite-only
/// channel's group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// Needs no ticket: the account had a device in the group already,
    /// or is on the channel's staff.
    Unjudged,
    /// The ticket checks out.
    Keep,
    /// The newcomer showed no ticket.
    NoTicket,
    /// The ticket does not check out, and why, in words for the user.
    Refuse(&'static str),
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
}

/// Judges `joined`, a device that came into the group of the
/// invite-only channel in `room` by a change of its own, by what the
/// change itself carries. Nothing a server hands on is asked: a server
/// could leave it out.
pub(super) fn verdict(room: &str, joined: &Joined, makers: &Makers<'_>) -> Verdict {
    if joined.had_place() {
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
    // What the newcomer signed to join counts only by the key in the
    // credential the group checked, for this room and this ticket. A
    // ticket that makes a guest or a Listener of its holder is taken
    // only with it: the members hold the newcomer to it.
    match &note.accept {
        Some(accept) => {
            if !same_address(&accept.address, &joined.member.address)
                || !accept.holds(room, &joined.member.identity_key)
                || !record.fits(accept)
            {
                return Verdict::Refuse("the link they showed is not the one they signed for");
            }
        }
        None if record.limits() => {
            return Verdict::Refuse("their app did not show what they signed to join");
        }
        None => {}
    }
    // The staff sign with the keys on the signed staff list. A member's
    // key is the one its devices showed in the group, just before.
    let by_staff = makers.staff.iter().any(|a| record.holds(room, &a.key));
    let by_member = joined
        .before
        .iter()
        .any(|m| same_address(&m.address, &record.by) && record.holds(room, &m.identity_key));
    if by_staff {
        return Verdict::Keep;
    }
    if !by_member {
        return Verdict::Refuse("nobody in the channel signed the link");
    }
    if makers.rules.is_some_and(|rules| rules.no_member_invites) {
        return Verdict::Refuse("only the channel's staff can invite people to it");
    }
    if (makers.guest)(&record.by) {
        return Verdict::Refuse("a guest made the link, and guests cannot invite");
    }
    if (makers.listener)(&record.by) && !record.listener {
        return Verdict::Refuse("a listener made the link, and it is not listen-only");
    }
    Verdict::Keep
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Looks at the devices that came into groups by the changes this
    /// device applied since the last call, in room `id`, whose server
    /// sent the change with `accept`. An account that came into an
    /// invite-only channel with no ticket, or with one that does not
    /// check out, no longer belongs ([`super::Policy::belongs`]), so
    /// the next tidy takes it out, as every member's device does that
    /// saw the same change.
    pub(super) fn joins_judged(&mut self, id: &str, accept: Option<JoinAccept>) {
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
            let verdict = verdict(
                id,
                &joined,
                &Makers {
                    staff: &staff,
                    rules: rules.as_ref(),
                    guest: &|address| self.guest_until(id, address).is_some(),
                    listener: &|address| self.is_listener(id, address),
                },
            );
            // What the newcomer signed, from the change itself: kept
            // as what a server hands on is, and checked when it counts.
            if let Some(shown) = JoinNote::from_bytes(&joined.note).accept
                && same_address(&shown.address, &joined.member.address)
            {
                self.joined_with(id, shown);
            }
            let account = heimdall_proto::account_key(&joined.member.address);
            let why = match verdict {
                Verdict::Unjudged => continue,
                Verdict::Keep => {
                    if let Some(refused) = self.refused_joins.get_mut(id) {
                        refused.remove(&account);
                    }
                    continue;
                }
                Verdict::NoTicket => None,
                Verdict::Refuse(why) => Some(why),
            };
            tracing::warn!(
                ?why,
                "a device joined an invite-only channel with no ticket that checks out"
            );
            if self
                .refused_joins
                .entry(id.to_string())
                .or_default()
                .insert(account)
            {
                let who = self.display(&joined.member.address);
                let shown = channel_words(&name);
                self.say(match why {
                    None => format!(
                        "{who} came into {shown} with no invite link to show, and is not on its staff. This device takes them out of the channel's encrypted group."
                    ),
                    Some(why) => format!(
                        "{who} joined {shown} with an invite link that did not check out: {why}. This device takes them out of the channel's encrypted group."
                    ),
                });
            }
        }
        // What the account signed says whether it joined to listen
        // only. It is kept, and checked when it counts.
        if let Some(accept) = accept {
            self.joined_with(id, accept);
        }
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
        let mut out = self.edit(move |v| {
            v.move_passes.remove(&gone);
        });
        out.push(room(RoomRequest::LeaveChannel {
            room: id.to_string(),
        }));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heimdall_e2ee::{AccountSecret, Member};
    use heimdall_proto::moderation::Level;
    use heimdall_proto::{TicketRecord, TicketTerms};

    const ROOM: &str = "room";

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
            by.sign_ticket(ROOM, address, &[7; 32], &terms(listener), 1_800_000_000)
        }

        fn accept(&self, listener: bool) -> JoinAccept {
            self.sam.sign_join_accept(
                ROOM,
                "sam@example.net",
                &[7; 32],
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
                },
            )
        }
    }

    fn refused(verdict: Verdict) -> bool {
        matches!(verdict, Verdict::Refuse(_))
    }

    /// A member's ticket is taken when the member's own key signed it,
    /// and the staff's when a key on the staff list did, with or
    /// without what the newcomer signed for it.
    #[test]
    fn a_ticket_its_maker_signed_lets_the_newcomer_stay() {
        let s = Scene::new();
        let kims = s.ticket(&s.kim, "kim@example.org", false);
        assert_eq!(
            s.judge(&s.joined(Some(kims.clone()), Some(s.accept(false)))),
            Verdict::Keep
        );
        assert_eq!(s.judge(&s.joined(Some(kims), None)), Verdict::Keep);
        // The owner has no device in the group now: the staff list has
        // the key.
        let owners = s.ticket(&s.owner, "owner@example.org", false);
        assert_eq!(
            s.judge(&s.joined(Some(owners), Some(s.accept(false)))),
            Verdict::Keep
        );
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
        // The same address with another key is another account: the
        // one that started over with new keys has no device there.
        let mut other_keys = s.joined(None, None);
        other_keys
            .before
            .push(member("sam@example.net", &AccountSecret::generate()));
        assert_eq!(s.judge(&other_keys), Verdict::NoTicket);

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
                &[7; 32],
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
    /// hash, and listen-only if the ticket is. A listen-only ticket is
    /// taken only with it.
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
        let other = s
            .kim
            .sign_ticket(ROOM, "kim@example.org", &[8; 32], &terms(false), 1);
        assert!(refused(
            s.judge(&s.joined(Some(other), Some(s.accept(false))))
        ));
    }

    /// What is shown as the newcomer's signature counts only if it is:
    /// for this account, this room, and by the key its device shows.
    #[test]
    fn what_another_signed_is_not_the_newcomers() {
        let s = Scene::new();
        let kims = s.ticket(&s.kim, "kim@example.org", false);
        let ana = s
            .ana
            .sign_join_accept(ROOM, "ana@example.org", &[7; 32], 0, false, 1);
        let elsewhere =
            s.sam
                .sign_join_accept("another room", "sam@example.net", &[7; 32], 0, false, 1);
        let other_key = s
            .kim
            .sign_join_accept(ROOM, "sam@example.net", &[7; 32], 0, false, 1);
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
