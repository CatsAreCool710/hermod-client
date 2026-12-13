//! Who comes into an invite-only channel's encrypted group with a join
//! ticket, as this device judges it.
//!
//! The server that hosts a channel checks a join ticket by its hash. In
//! a channel where every member may invite, it cannot check who made
//! the ticket: it has no list of the members' keys. A server between a
//! member's device and the channel's could therefore make a ticket in
//! that member's name. The members' devices can check it. The maker's
//! device signs every ticket; the device that joins with one shows it,
//! signed, in the change that brings it into the group; and the
//! channel's server hands on what the joining account signed for the
//! ticket. Each device then looks for the maker's key in the group as
//! it was just before, or on the channel's signed staff list, and
//! takes out a newcomer whose ticket nobody there signed.
//!
//! A change that comes with nothing the newcomer signed is not judged.
//! An account that comes back within a year, or is on the staff, joins
//! with no ticket, and a device cannot tell that from a server that
//! hands nothing on. The channel's server stays the gate for who may
//! join; what it cannot do is have a forged ticket taken for a
//! member's.

use heimdall_e2ee::Joined;
use heimdall_proto::moderation::{Admin, Policy};
use heimdall_proto::{JoinAccept, JoinNote, RoomRequest, same_address};

use super::{Mic, Out, Session, Speaker, Target, channel_words, room};

/// What a device makes of someone who came into an invite-only
/// channel's group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// Nothing to go by: the account had a device in the group already,
    /// or the change came with nothing the account signed for a ticket.
    Unjudged,
    /// The ticket checks out.
    Keep,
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
/// invite-only channel in `room` by a change of its own, which the
/// channel's server sent with `accept`: what the account signed to join
/// with a ticket, if the server has that.
pub(super) fn verdict(
    room: &str,
    joined: &Joined,
    accept: Option<&JoinAccept>,
    makers: &Makers<'_>,
) -> Verdict {
    if joined.had_place() {
        return Verdict::Unjudged;
    }
    // Only what the newcomer itself signed counts as the server's
    // saying it joined with a ticket: by the key in the credential the
    // group checked, for this room.
    let Some(accept) = accept.filter(|a| {
        same_address(&a.address, &joined.member.address)
            && a.holds(room, &joined.member.identity_key)
    }) else {
        return Verdict::Unjudged;
    };
    let Some(record) = JoinNote::from_bytes(&joined.note).ticket else {
        return Verdict::Refuse("their app showed no invite link");
    };
    if !record.fits(accept) {
        return Verdict::Refuse("the link they showed is not the one they joined with");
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
    /// sent the change with `accept`. An account that came in with a
    /// ticket that does not check out no longer belongs
    /// ([`super::Policy::belongs`]), so the next tidy takes it out, as
    /// every member's device does that saw the same change.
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
                accept.as_ref(),
                &Makers {
                    staff: &staff,
                    rules: rules.as_ref(),
                    guest: &|address| self.guest_until(id, address).is_some(),
                    listener: &|address| self.is_listener(id, address),
                },
            );
            let account = heimdall_proto::account_key(&joined.member.address);
            match verdict {
                Verdict::Unjudged => {}
                Verdict::Keep => {
                    if let Some(refused) = self.refused_joins.get_mut(id) {
                        refused.remove(&account);
                    }
                }
                Verdict::Refuse(why) => {
                    tracing::warn!(why, "a device joined with a ticket that did not check out");
                    if self
                        .refused_joins
                        .entry(id.to_string())
                        .or_default()
                        .insert(account)
                    {
                        let who = self.display(&joined.member.address);
                        self.say(format!(
                            "{who} joined {} with an invite link that did not check out: {why}. This device takes them out of the channel's encrypted group.",
                            channel_words(&name)
                        ));
                    }
                }
            }
        }
        // What the account signed says whether it joined to listen
        // only. It is kept, and checked when it counts.
        if let Some(accept) = accept {
            self.joined_with(id, accept);
        }
    }

    /// The members' devices took this device out of the group of room
    /// `id` again and again, right after it joined with a ticket: the
    /// ticket did not check out for them. The channel stays in the
    /// list with nothing in it, closed, and the channel's server is
    /// told that this account left, so that a new invite link is taken
    /// as one for a new member.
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
        self.ticket_joins.remove(id);
        self.passes.remove(id);
        self.keys.forget(id);
        // Said here: not again when the channel does not open.
        self.ticket_said.insert(id.to_string());
        let shown = channel_words(&name);
        self.say(format!(
            "The members' apps did not take the invite link you joined {shown} with: they could not check who made it. {shown} stays in your channels, closed. Ask a member for a new invite link, and join with it."
        ));
        self.lists_changed();
        vec![room(RoomRequest::LeaveChannel {
            room: id.to_string(),
        })]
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

    /// Kim and Ana are in the group. Sam comes in with a ticket.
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

        fn joined(&self, ticket: Option<TicketRecord>) -> Joined {
            Joined {
                room: ROOM.into(),
                member: member("sam@example.net", &self.sam),
                note: JoinNote { ticket }.to_bytes(),
                before: vec![
                    member("kim@example.org", &self.kim),
                    member("ana@example.org", &self.ana),
                ],
            }
        }

        fn judge(&self, joined: &Joined, accept: Option<&JoinAccept>) -> Verdict {
            let staff = self.staff();
            verdict(
                ROOM,
                joined,
                accept,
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
    /// and the staff's when a key on the staff list did.
    #[test]
    fn a_ticket_its_maker_signed_lets_the_newcomer_stay() {
        let s = Scene::new();
        let accept = s.accept(false);
        let by_kim = s.joined(Some(s.ticket(&s.kim, "kim@example.org", false)));
        assert_eq!(s.judge(&by_kim, Some(&accept)), Verdict::Keep);
        // The owner has no device in the group now: the staff list has
        // the key.
        let by_owner = s.joined(Some(s.ticket(&s.owner, "owner@example.org", false)));
        assert_eq!(s.judge(&by_owner, Some(&accept)), Verdict::Keep);
    }

    /// A ticket a server made up in a member's name has no signature by
    /// that member's key, and its holder is taken out. So is one signed
    /// by someone who is not in the group, one in another member's
    /// name, and one for another room.
    #[test]
    fn a_ticket_nobody_in_the_channel_signed_is_refused() {
        let s = Scene::new();
        let accept = s.accept(false);
        let server = AccountSecret::generate();
        for ticket in [
            // The server's own key, in Kim's name.
            s.ticket(&server, "kim@example.org", false),
            // Someone who is not in the channel, in their own name.
            s.ticket(&server, "eve@example.net", false),
            // Ana's key, in Kim's name.
            s.ticket(&s.ana, "kim@example.org", false),
            // Kim's, for another room.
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
            assert!(refused(s.judge(&s.joined(Some(ticket)), Some(&accept))));
        }
        // No ticket shown at all, when the account signed for one.
        assert!(refused(s.judge(&s.joined(None), Some(&accept))));
        // Sam's own, who was not in the group before.
        let own = s.ticket(&s.sam, "sam@example.net", false);
        assert!(refused(s.judge(&s.joined(Some(own)), Some(&accept))));
    }

    /// The ticket shown is the one the account signed for: the same
    /// hash, and listen-only if that is what was signed.
    #[test]
    fn the_ticket_shown_is_the_one_signed_for() {
        let s = Scene::new();
        let listen = s.ticket(&s.kim, "kim@example.org", true);
        assert!(refused(
            s.judge(&s.joined(Some(listen.clone())), Some(&s.accept(false)))
        ));
        assert_eq!(
            s.judge(&s.joined(Some(listen)), Some(&s.accept(true))),
            Verdict::Keep
        );
        let other = s
            .kim
            .sign_ticket(ROOM, "kim@example.org", &[8; 32], &terms(false), 1);
        assert!(refused(
            s.judge(&s.joined(Some(other)), Some(&s.accept(false)))
        ));
    }

    /// Nothing is judged without the newcomer's own signature for this
    /// room, or for an account that had a device in the group already.
    #[test]
    fn only_a_newcomer_who_signed_for_a_ticket_is_judged() {
        let s = Scene::new();
        let forged = s.ticket(&AccountSecret::generate(), "kim@example.org", false);
        let joined = s.joined(Some(forged));
        assert_eq!(s.judge(&joined, None), Verdict::Unjudged);
        // What another account signed, or Sam for another room, or by
        // another key than the one Sam's device shows.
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
            assert_eq!(s.judge(&joined, Some(&accept)), Verdict::Unjudged);
        }
        // A second device of an account that is in the group.
        let mut second = joined.clone();
        second.before.push(member("sam@example.net", &s.sam));
        assert_eq!(s.judge(&second, Some(&s.accept(false))), Verdict::Unjudged);
        assert!(refused(s.judge(&joined, Some(&s.accept(false)))));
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
        let kims = s.joined(Some(s.ticket(&s.kim, "kim@example.org", false)));
        let owners = s.joined(Some(s.ticket(&s.owner, "owner@example.org", false)));
        let accept = s.accept(false);
        let judge = |joined: &Joined,
                     accept: &JoinAccept,
                     rules: Option<&Policy>,
                     guest: bool,
                     listener: bool| {
            verdict(
                ROOM,
                joined,
                Some(accept),
                &Makers {
                    staff: &staff,
                    rules,
                    guest: &|a| guest && a == "kim@example.org",
                    listener: &|a| listener && a == "kim@example.org",
                },
            )
        };
        assert_eq!(judge(&kims, &accept, None, false, false), Verdict::Keep);
        assert!(refused(judge(
            &kims,
            &accept,
            Some(&staff_only),
            false,
            false
        )));
        assert_eq!(
            judge(&owners, &accept, Some(&staff_only), true, true),
            Verdict::Keep
        );
        assert!(refused(judge(&kims, &accept, None, true, false)));
        assert!(refused(judge(&kims, &accept, None, false, true)));
        let listen = s.joined(Some(s.ticket(&s.kim, "kim@example.org", true)));
        assert_eq!(
            judge(&listen, &s.accept(true), None, false, true),
            Verdict::Keep
        );
    }
}
