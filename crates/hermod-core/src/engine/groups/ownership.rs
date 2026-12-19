//! Ownership is an account decision made on a bound member device.
//! Carry one exact intent through discovery. Never turn a new answer
//! into consent for a different place, holding, offer or channel.
use super::super::{Event as Ui, Ownership, account, joins::Verdict};
use super::*;
use hermod_proto::{
    ClientMessage,
    binding::Operation,
    control::{
        Authority, Change, Consent, CurrentMember, OwnerChange, Reply,
        leave::{Agreement, Cursor, Deletion, LeaveInfo, Observation},
        rules_hash,
        transfer::{Carried, Current as Holding, TransferComplete},
    },
    moderation::{Admin, Level},
    record::Digest,
    wire::{Change as Action, OwnershipView},
};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::engine) enum Kind {
    HandOver,
    Successor,
    Promote,
}

pub(super) enum Intent {
    Offer(Kind, Account),
    Reply(Digest, Reply),
    Clear,
    Close(Deletion),
    Leave,
}

pub(super) struct Decision {
    position: Position,
    pub(super) channel: Channel,
    intent: Intent,
}

pub(super) struct Choice {
    position: Position,
    head: Authority,
    intent: Intent,
}

pub(super) enum Checking {
    Leave { remove: bool },
    Decide(Box<Choice>),
}

pub(super) struct Listing {
    observed: Option<Observation>,
    cursor: Option<Cursor>,
    candidates: Vec<Account>,
    remove: bool,
}

pub(super) struct Routing {
    pub(super) request: Digest,
    case: Id,
    report: hermod_proto::report::NewReport,
}

impl Exchange {
    pub(super) fn authorize(
        &self,
        device: &Device,
        base: &Base<'_>,
        action: &Action,
    ) -> Result<(Digest, Out)> {
        let bound = self.bound()?;
        ensure!(
            base.at == self.at()? && base.channel.host == bound.host(),
            "stale control"
        );
        let mut attempt = base.attempt(Operation::Control);
        if let Action::CaseRoute { case, .. } = action {
            attempt.attempt = *case;
        }
        let mutation = device
            .authorize_change(&bound.proof, attempt, serde_json::to_vec(action)?)
            .context("room authentication expired")?;
        Ok((mutation.digest(), bound.ask(Request::Submit { mutation })))
    }

    pub(super) fn routed(
        &mut self,
        request: Digest,
        route: hermod_proto::control::settlement::CaseRoute,
    ) -> Result<Out> {
        let pending = self.routing.take().context("no pending report")?;
        ensure!(
            pending.request == request && route.case == pending.case,
            "different case"
        );
        let mut report = pending.report;
        report.route = Some(route);
        report.check().map_err(anyhow::Error::msg)?;
        Ok(account(ClientMessage::Report { report }))
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(in crate::engine) fn route_report(
        &mut self,
        report: hermod_proto::report::NewReport,
    ) -> Result<Out> {
        use hermod_proto::report::ReportAbout;
        if let ReportAbout::PrivateChannel { room: id } = &report.about
            && report.forward
            && let Some(host) = &report.hub
        {
            let pin = self
                .keys
                .checkpoint(id)?
                .context("unverified conversation")?;
            let base = pin.base();
            ensure!(
                self.private_room(id)
                    && host == &base.channel.host
                    && report.room.as_ref() == Some(id),
                "different channel"
            );
            let w = &mut self.rooms.get_mut(id).context("no current room")?.group;
            ensure!(w.routing.is_none(), "already routing a report");
            let case = Id::fresh();
            let (request, out) = w.authorize(
                &self.keys,
                &base,
                &Action::CaseRoute {
                    channel: base.channel.clone(),
                    case,
                },
            )?;
            w.routing = Some(Routing {
                request,
                case,
                report,
            });
            return Ok(out);
        }
        Ok(account(ClientMessage::Report { report }))
    }

    /// Resolve a particular account lifetime, not a display name.
    /// Guests and an otherwise valid ticket with no admitted leaf
    /// confer no right to take ownership.
    fn place<'a>(
        &self,
        base: &Base<'a>,
        w: &Exchange,
        who: &Account,
    ) -> Option<(CurrentMember<'a>, Option<Digest>)> {
        let id = &base.at.group.room;
        let room = self.rooms.get(id)?;
        let Target::Channel(channel) = &room.conversation else {
            return None;
        };
        if !who.at_home(&base.channel.host)
            || self.guest_until(id, &who.address).is_some()
            || self
                .channel_rules(id)
                .is_some_and(|r| !r.allows(&who.address))
        {
            return None;
        }
        let staff = self.channel_admins(channel);
        let origins = self.rooms_back(id);
        let policy = self.policy(id);
        base.occupied
            .iter()
            .filter(|p| &p.account == who)
            .find_map(|leaf| {
                let m = credential(leaf);
                if !policy.known(&m) || !policy.trusted(&m) || self.refreshing.contains(&m.address)
                {
                    return None;
                }
                let list = self.list_for(&m.address)?.open(&who.identity)?;
                if list.address != who.address || !list.has(&leaf.device, &leaf.device_key) {
                    return None;
                }
                let proof = w.proofs.get(&leaf.leaf)?;
                match self.ticket_check(id, base, leaf, proof)? {
                    Verdict::Keep | Verdict::Unjudged => {}
                    _ => return None,
                }
                if !self.private_room(id) {
                    return Some((
                        CurrentMember::from_join(
                            base.channel,
                            base.at,
                            base.occupied,
                            leaf,
                            &proof.head,
                        )?,
                        None,
                    ));
                }
                let (joined, digest) = room.key.invited_member(base, leaf, proof, |note| {
                    let ticket = note.ticket.as_ref()?;
                    let accept = note.accept.as_ref()?;
                    let original = origins.iter().find(|r| accept.holds(r, &who.identity))?;
                    let issuer = staff
                        .iter()
                        .find(|a| {
                            hermod_proto::same_address(&a.address, &ticket.by)
                                && ticket.holds(original, &a.key)
                        })
                        .and_then(|a| a.key.as_slice().try_into().ok())
                        .or_else(|| {
                            base.occupied
                                .iter()
                                .find(|p| {
                                    p.admitted < leaf.admitted
                                        && p.account != *who
                                        && hermod_proto::same_address(
                                            &p.account.address,
                                            &ticket.by,
                                        )
                                        && ticket.holds(original, &p.account.identity)
                                        && policy.known(&credential(p))
                                        && policy.trusted(&credential(p))
                                        && self.guest_until(id, &ticket.by).is_none()
                                        && !self
                                            .channel_rules(id)
                                            .is_some_and(|r| r.no_member_invites)
                                })
                                .map(|p| p.account.identity)
                        })?;
                    Some((original.as_str(), issuer))
                })?;
                Some((joined, Some(digest)))
            })
    }

    pub(in crate::engine) fn authority(&self, base: &Base<'_>) -> Option<Authority> {
        let id = &base.at.group.room;
        let room = self.rooms.get(id)?;
        let Target::Channel(name) = &room.conversation else {
            return None;
        };
        let info = room.channel.as_ref().filter(|c| !c.broken && !c.missing)?;
        let state = &info.signed;
        let private = self.private_room(id);
        let known = self
            .vault
            .channel_rosters
            .get(&hermod_proto::channel_key(name))?;
        let checked = state.admins_at(Some(&known.pin), &base.channel.host, private)?;
        if checked.pin != known.pin
            || checked.roster.admins != known.admins
            || state
                .policy
                .as_ref()
                .and_then(|p| p.open(&known.admins, known.pin.index))
                != info.rules
        {
            return None;
        }
        Some(Authority {
            channel: base.channel.clone(),
            revision: base.at.control_revision,
            private,
            roster: Digest(state.rosters.last()?.hash()),
            policy: state.policy.as_ref().map(rules_hash),
            transition: state.inheritance.as_ref().map(|p| p.digest()),
        })
    }

    pub(in crate::engine) fn list_leaving(&mut self, name: &str, remove: bool) -> Vec<Out> {
        let id = self.channel_id(name);
        if self.offer_closed_copy(&id, name) {
            return Vec::new();
        }
        let Some(r) = self.rooms.get_mut(&id) else {
            self.say(format!("{name} is not in your channels."));
            return Vec::new();
        };
        // A disconnected room cannot answer a live count. An ordinary
        // member may still queue a signed departure for the saved leaf.
        // An Owner cannot use a missing count as authority to close it.
        if !r.opened || matches!(self.keys.checkpoint(&id), Ok(None)) {
            let info = self.leave_info(name, None, &[]);
            if remove && info.kind == super::super::LeaveKind::Leave {
                return self.leave_channel(name);
            }
            self.emit(Ui::Leaving(info));
            return Vec::new();
        }
        let w = &mut r.group;
        if let Ok(msg) = w.refresh_control(Checking::Leave { remove }) {
            return vec![msg];
        }
        self.say(format!("Wait for {name} to reconnect before leaving."));
        Vec::new()
    }

    pub(super) fn listed(
        &mut self,
        id: &str,
        w: &mut Exchange,
        page: LeaveInfo,
    ) -> Result<Vec<Out>> {
        let mut listing = w.listing.take().context("unexpected member list")?;
        let pin = self.keys.checkpoint(id)?.context("no local membership")?;
        let base = pin.base();
        let head = self.authority(&base).context("unverified channel")?;
        let name = self.room_name(id);
        let owner = self.my_level(&name) == Some(Level::Owner);
        ensure!(
            base.at == w.at()?
                && page
                    .observed
                    .matches(base.at, pin.own(), base.occupied, now())
                && page.valid_page(&head, owner, base.occupied, listing.cursor)
                && listing
                    .observed
                    .as_ref()
                    .is_none_or(|o| *o == page.observed)
                && listing
                    .candidates
                    .last()
                    .zip(page.candidates.first())
                    .is_none_or(|(a, b)| a.address < b.address),
            "invalid member list"
        );
        // Only an Owner can act on the count or offer a handover. A
        // former Owner can still sign a voluntary departure for this
        // exact admission, even if the two membership views disagree.
        if owner && page.observed.agreement != Agreement::Current {
            self.say(format!(
                "Membership in {name} is still being checked. Nothing changed."
            ));
            return Ok(Vec::new());
        }
        listing.cursor = page.next();
        listing.candidates.extend(page.candidates);
        if page.more {
            let cursor = Some(listing.cursor.context("no next page")?);
            listing.observed = Some(page.observed);
            w.listing = Some(listing);
            return Ok(vec![w.ask(Request::LeaveInfo {
                position: base.at.clone(),
                cursor,
            })?]);
        }
        listing
            .candidates
            .retain(|a| self.place(&base, w, a).is_some());
        let info = self.leave_info(&name, Some(&page.observed), &listing.candidates);
        if !listing.remove || info.kind == super::super::LeaveKind::HandOver {
            self.emit(Ui::Leaving(info));
            return Ok(Vec::new());
        }
        if owner && head.private {
            ensure!(page.observed.last(&pin.own().account, &head), "not last");
            return Ok(vec![w.decide(
                &base,
                Intent::Close(Deletion::Last {
                    observed: Box::new(page.observed),
                }),
            )?]);
        }
        if owner {
            if info.kind == super::super::LeaveKind::LastOwner {
                // A departure would target the last device and erase the
                // verified head that its replacement needs to restart.
                return Ok(self.set_connected(Target::Channel(name), false));
            }
            return Ok(vec![w.decide(&base, Intent::Leave)?]);
        }
        Ok(self.leave_channel(&name))
    }

    pub(in crate::engine) fn ownership(&mut self, name: &str, what: Ownership) -> Vec<Out> {
        let id = self.channel_id(name);
        let request = (|| -> Result<Out> {
            let pin = self
                .keys
                .checkpoint(&id)?
                .context("waiting for confirmed membership")?;
            let base = pin.base();
            let r = self.rooms.get(&id).context("channel not open")?;
            ensure!(
                base.channel.host == self.domain && self.authority(&base).is_some(),
                "unverified channel"
            );
            let intent = match what {
                Ownership::Accept(n) | Ownership::Decline(n) | Ownership::Withdraw(n) => {
                    let (offer, here) = self
                        .owner_inbox
                        .get(n.checked_sub(1).context("no offer")?)
                        .context("unknown offer")?;
                    ensure!(here.as_deref() == Some(&id), "different channel");
                    Intent::Reply(
                        offer.digest(),
                        match what {
                            Ownership::Accept(_) => Reply::Accept,
                            Ownership::Withdraw(_) => Reply::Withdraw,
                            _ => Reply::Decline,
                        },
                    )
                }
                Ownership::Clear => Intent::Clear,
                Ownership::HandOver(ref to)
                | Ownership::Successor(ref to)
                | Ownership::Promote(ref to) => {
                    // The staff notice can precede its matching control
                    // revision. Capture the choice now. checked_control
                    // rechecks the epoch, policy and roster after sync,
                    // then the signed view rechecks the admitted leaf.
                    ensure!(
                        self.my_level(name) == Some(Level::Owner)
                            && r.opened
                            && !r.closed
                            && !r.shut_out,
                        "need a verified Owner"
                    );
                    let kind = match what {
                        Ownership::HandOver(_) => Kind::HandOver,
                        Ownership::Successor(_) => Kind::Successor,
                        _ => Kind::Promote,
                    };
                    ensure!(
                        kind != Kind::Promote || !self.is_private(name),
                        "only one private Owner"
                    );
                    let target = self.contact_address(to);
                    let mut candidates = base.occupied.iter().map(|p| &p.account).filter(|a| {
                        *a != &pin.own().account && hermod_proto::same_address(&a.address, &target)
                    });
                    let who = candidates.next().context("no current member")?;
                    ensure!(
                        candidates.all(|c| c == who) && self.place(&base, &r.group, who).is_some(),
                        "no verified device"
                    );
                    Intent::Offer(kind, who.clone())
                }
            };
            let head = self.authority(&base).context("unknown authority")?;
            self.rooms
                .get_mut(&id)
                .unwrap()
                .group
                .refresh_control(Checking::Decide(Box::new(Choice {
                    position: base.at.clone(),
                    head,
                    intent,
                })))
        })();
        match request {
            Ok(msg) => vec![msg],
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "an ownership choice was not verified");
                self.say(format!("Could not verify that choice for {name}. Wait for membership checks to finish. The new Owner needs a current device in the channel and an account on its server. Nothing changed."));
                Vec::new()
            }
        }
    }

    pub(in crate::engine) fn close_everyone(&mut self, id: &str) -> Vec<Out> {
        if let Ok(Some(pin)) = self.keys.checkpoint(id)
            && let Some(room) = self.rooms.get_mut(id)
            && let Ok(msg) = room
                .group
                .decide(&pin.base(), Intent::Close(Deletion::Everyone))
        {
            return vec![msg];
        }
        self.say("Wait for the channel and its ownership to be checked before deleting it.");
        Vec::new()
    }

    pub(in crate::engine) fn owner_offered(&mut self, offer: Signed<OwnerChange>) {
        if self.owner_inbox.len() < 128 && !self.owner_inbox.iter().any(|(o, _)| *o == offer) {
            self.owner_inbox.push((offer, None));
        }
        let ids: Vec<_> = self.rooms.keys().cloned().collect();
        for id in ids {
            self.show_offers(&id)
        }
    }

    pub(in crate::engine) fn show_offers(&mut self, id: &str) {
        if self.owner_inbox.iter().all(|(_, shown)| shown.is_some()) {
            return;
        }
        let Ok(Some(pin)) = self.keys.checkpoint(id) else {
            return;
        };
        let base = pin.base();
        let Some(head) = self.authority(&base) else {
            return;
        };
        if head.channel.host != self.domain {
            return;
        }
        let name = self.room_name(id);
        let admins = self.channel_admins(&name);
        let mut messages = Vec::new();
        for (index, (signed, shown)) in self.owner_inbox.iter_mut().enumerate() {
            if shown.is_some() {
                continue;
            }
            let Some((offer, kind)) =
                admins
                    .iter()
                    .filter(|a| a.level == Level::Owner)
                    .find_map(|a| {
                        let offer = signed.open(&a.key)?;
                        if offer.authority.channel != head.channel
                            || offer.authority.private != head.private
                            || offer.authority.revision > head.revision
                            || offer.actor.address != a.address
                            || signed
                                .decision(&offer.actor, &offer.authority, &offer.assignment)
                                .is_none()
                        {
                            return None;
                        }
                        let (candidate, kind) = match &offer.change {
                            Change::HandoverOffer { candidate, .. } => (candidate, "take over now"),
                            Change::PromoteOwner { candidate, .. } => {
                                (candidate, "become another Owner now")
                            }
                            Change::SuccessorOffer { candidate } => (
                                candidate,
                                "be successor if the Owner’s account closes in good standing",
                            ),
                            _ => return None,
                        };
                        (candidate == &pin.own().account).then_some((offer, kind))
                    })
            else {
                continue;
            };
            *shown = Some(id.into());
            let number = index + 1;
            let text = format!(
                "{} asks you to {kind} in {name}. Offer {number}.",
                offer.actor.address
            );
            messages.push((number, text));
        }
        for (number, text) in messages {
            self.emit(Ui::OwnershipOffered {
                channel: name.clone(),
                number,
                text,
            });
        }
    }

    // An offer and a room notice can arrive in either order. A change to
    // the control revision is expected. A new roster, policy or epoch
    // requires a new choice, even if the name is still the same.
    pub(super) fn checked_control(&mut self, id: &str) -> Option<Out> {
        let checking = self.rooms.get_mut(id)?.group.checking.take()?;
        let request = (|| -> Result<Out> {
            let pin = self
                .keys
                .checkpoint(id)?
                .context("no longer in this room")?;
            let base = pin.base();
            match checking {
                Checking::Leave { remove } => {
                    let w = &mut self.rooms.get_mut(id).unwrap().group;
                    ensure!(base.at == w.at()?, "stale position");
                    let request = w.ask(Request::LeaveInfo {
                        position: base.at.clone(),
                        cursor: None,
                    })?;
                    w.listing = Some(Listing {
                        observed: None,
                        cursor: None,
                        candidates: Vec::new(),
                        remove,
                    });
                    Ok(request)
                }
                Checking::Decide(choice) => {
                    let Choice {
                        position,
                        mut head,
                        intent,
                    } = *choice;
                    let live = self.authority(&base).context("unverified channel")?;
                    ensure!(
                        position.group == base.at.group
                            && position.epoch == base.at.epoch
                            && head.revision <= live.revision,
                        "group changed"
                    );
                    head.revision = live.revision;
                    ensure!(head == live, "authority changed");
                    self.rooms.get_mut(id).unwrap().group.decide(&base, intent)
                }
            }
        })();
        match request {
            Ok(out) => Some(out),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "a membership or rules decision was not verified");
                self.say(format!(
                    "The membership or rules of {} changed. Check them before choosing again.",
                    self.room_name(id)
                ));
                None
            }
        }
    }

    pub(super) fn owner_view(
        &mut self,
        id: &str,
        w: &mut Exchange,
        v: &OwnershipView,
    ) -> Result<Out> {
        let pending = w.decision.take().context("unsolicited ownership view")?;
        let pin = self.keys.checkpoint(id)?.context("lost own place")?;
        let base = pin.base();
        let actor = &pin.own().account;
        ensure!(
            pending.channel == *base.channel
                && pending.position == *base.at
                && w.at()? == base.at
                && self.authority(&base).as_ref() == Some(&v.head)
                && base.channel.host == self.domain
                && &w.bound()?.proof.binding.challenge.account == actor,
            "authority changed"
        );
        let room = &self.rooms[id];
        let info = room.channel.as_ref().context("no signed policy")?;
        let state = &info.signed;
        let name = self.room_name(id);
        let admins = self.channel_admins(&name);
        let owner = &v.assignment.owner;
        ensure!(
            admins.iter().any(|a| a.level == Level::Owner
                && a.address == owner.address
                && a.key == owner.identity),
            "not an Owner"
        );
        let holding = Holding {
            authority: &v.head,
            room: id,
            roster: state.rosters.last().context("no roster")?,
            policy: state.policy.as_ref(),
            effective: &admins,
            assignment: &v.assignment,
        };
        let secret = self.keys.secret().context("link this device first")?;
        let decision = |change| OwnerChange {
            authority: v.head.clone(),
            assignment: v.assignment.clone(),
            actor: actor.clone(),
            operation: Id::fresh(),
            change,
        };
        let sign = |body: &OwnerChange| -> Result<Signed<OwnerChange>> {
            let request = secret.sign_owner_change(body).context("cannot sign")?;
            ensure!(
                request.decision(actor, &v.head, &v.assignment).is_some(),
                "invalid ownership change"
            );
            Ok(request)
        };
        let ordinary = |change| -> Result<Action> {
            Ok(Action::Owner {
                request: sign(&decision(change))?,
            })
        };
        let member = |who: &Account| {
            self.place(&base, w, who)
                .filter(|(_, d)| *d == v.place)
                .context("no matching occupied admission")
        };
        let (action, message) = match pending.intent {
            Intent::Close(scope) => {
                if let Deletion::Last { observed } = &scope {
                    ensure!(
                        observed.matches(base.at, pin.own(), base.occupied, now()),
                        "last member changed"
                    );
                }
                let request = sign(&decision(Change::DeleteChannel {
                    confirmed: true,
                    scope,
                }))?;
                return Ok(room_message(id, request));
            }
            Intent::Clear => {
                let grant = v
                    .successor
                    .as_ref()
                    .map(|c| &c.offer)
                    .or(v.pending.as_ref())
                    .context("no current successor")?;
                let sent = grant.open(&actor.identity).context("other offer")?;
                ensure!(
                    sent.assignment == v.assignment
                        && sent.authority.channel == v.head.channel
                        && matches!(sent.change, Change::SuccessorOffer { .. }),
                    "different nomination"
                );
                (
                    ordinary(Change::SuccessorClear {
                        offer: grant.digest(),
                    })?,
                    "Successor choice cleared.",
                )
            }
            Intent::Leave => {
                let mut remaining = Vec::new();
                for a in admins
                    .iter()
                    .filter(|a| a.level == Level::Owner && a.key != actor.identity)
                {
                    let who = base
                        .occupied
                        .iter()
                        .find(|p| a.key == p.account.identity && p.account.address == a.address)
                        .context("missing remaining Owner")?;
                    remaining.push(who.account.clone());
                }
                remaining.sort_by(|a, b| a.address.cmp(&b.address));
                (
                    ordinary(Change::LeaveWithOwners { remaining })?,
                    "Ownership passed to the remaining Owners.",
                )
            }
            Intent::Offer(kind, candidate) => {
                ensure!(
                    owner == actor && v.candidate.as_ref() == Some(&candidate),
                    "different recipient"
                );
                let (joined, place) = member(&candidate)?;
                let change = match kind {
                    Kind::Successor => Change::SuccessorOffer { candidate },
                    Kind::HandOver | Kind::Promote => {
                        let mut next = admins.clone();
                        if kind == Kind::HandOver {
                            next.retain(|a| a.key != actor.identity)
                        }
                        if let Some(a) = next
                            .iter_mut()
                            .find(|a| a.key == candidate.identity || a.address == candidate.address)
                        {
                            ensure!(
                                a.key == candidate.identity && a.address == candidate.address,
                                "changed key"
                            );
                            a.level = Level::Owner;
                        } else {
                            next.push(Admin {
                                address: candidate.address.clone(),
                                key: candidate.identity.to_vec(),
                                level: Level::Owner,
                            });
                        }
                        let next_roster = secret.sign_roster(
                            &info.next.as_ref().context("no next roster")?.roster(next),
                        );
                        if kind == Kind::HandOver {
                            Change::HandoverOffer {
                                candidate,
                                next_roster,
                            }
                        } else {
                            Change::PromoteOwner {
                                candidate,
                                next_roster,
                            }
                        }
                    }
                };
                let action = if kind == Kind::Successor && v.head.private {
                    secret
                        .sign_conditional_change(
                            &decision(change),
                            joined,
                            place.context("missing invitation")?,
                            None,
                        )
                        .context("cannot sign conditional transfer")?
                } else {
                    ordinary(change)?
                };
                (action, "Waiting for acceptance. Ownership has not changed.")
            }
            Intent::Reply(offer, answer) => {
                let original = if answer == Reply::Withdraw {
                    v.successor.as_ref().map(|c| &c.offer)
                } else {
                    v.pending.as_ref()
                }
                .filter(|o| o.digest() == offer)
                .context("offer expired")?;
                let sent = original.open(&owner.identity).context("unsigned offer")?;
                ensure!(
                    sent.authority.channel == v.head.channel
                        && sent.authority.private == v.head.private
                        && sent.authority.revision <= v.head.revision
                        && original
                            .decision(owner, &sent.authority, &v.assignment)
                            .is_some(),
                    "another holding"
                );
                let (kind, candidate, next) = match sent.change {
                    Change::SuccessorOffer { candidate } => (Kind::Successor, candidate, None),
                    Change::HandoverOffer {
                        candidate,
                        next_roster,
                    } => (Kind::HandOver, candidate, Some(next_roster)),
                    Change::PromoteOwner {
                        candidate,
                        next_roster,
                    } => (Kind::Promote, candidate, Some(next_roster)),
                    _ => anyhow::bail!("not an offer"),
                };
                ensure!(&candidate == actor, "wrong recipient");
                let reply = |carried_rules| {
                    decision(match kind {
                        Kind::HandOver => Change::HandoverReply {
                            offer,
                            answer,
                            carried_rules,
                        },
                        Kind::Promote => Change::AcceptPromotion {
                            offer,
                            answer,
                            carried_rules,
                        },
                        Kind::Successor => Change::SuccessorReply { offer, answer },
                    })
                };
                if answer != Reply::Accept {
                    (
                        Action::Owner {
                            request: sign(&reply(None))?,
                        },
                        if answer == Reply::Withdraw {
                            "Acceptance withdrawn."
                        } else {
                            "Offer declined."
                        },
                    )
                } else {
                    let (joined, place) = member(actor)?;
                    if let Some(roster) = next {
                        let rules = info
                            .rules
                            .clone()
                            .map(|mut rules| {
                                rules.roster =
                                    info.roster.checked_add(1).context("invalid roster")?;
                                Ok::<_, anyhow::Error>(secret.sign_policy(&rules))
                            })
                            .transpose()?;
                        let consent = Consent {
                            offer: original.clone(),
                            reply: sign(&reply(rules.as_ref().map(rules_hash)))?,
                        };
                        let transfer = Box::new(TransferComplete {
                            consent,
                            next: Carried { roster, rules },
                        });
                        ensure!(
                            transfer.valid(&holding, &sent.authority, actor, Some(joined)),
                            "transfer changed staff or rules"
                        );
                        (
                            Action::TransferComplete { transfer },
                            "Acceptance sent. Checking the new staff list.",
                        )
                    } else {
                        let body = reply(None);
                        let consent = Consent {
                            offer: original.clone(),
                            reply: sign(&body)?,
                        };
                        ensure!(
                            consent
                                .check(&v.assignment, actor, &sent.authority, &v.head, Some(joined))
                                .is_some(),
                            "invalid consent"
                        );
                        let action = if v.head.private {
                            let grant = v
                                .conditional
                                .as_ref()
                                .context("missing conditional offer")?;
                            secret
                                .sign_conditional_change(
                                    &body,
                                    joined,
                                    place.context("missing invitation")?,
                                    Some((original, grant)),
                                )
                                .context("invalid conditional transfer")?
                        } else {
                            Action::Owner {
                                request: consent.reply,
                            }
                        };
                        (
                            action,
                            "You accepted the successor role. Ownership has not changed.",
                        )
                    }
                }
            }
        };
        let (request, out) = w.authorize(&self.keys, &base, &action)?;
        w.owner_receipt = Some((request, message));
        Ok(out)
    }
}

fn room_message(id: &str, request: Signed<OwnerChange>) -> Out {
    room(RoomRequest::CloseChannel {
        room: id.into(),
        request,
    })
}

impl Exchange {
    fn refresh_control(&mut self, checking: Checking) -> Result<Out> {
        ensure!(
            self.checking.is_none()
                && self.decision.is_none()
                && self.listing.is_none()
                && self.owner_receipt.is_none(),
            "another decision in progress"
        );
        let out = self.ask(Request::State {
            room: self.at()?.group.room.clone(),
        })?;
        self.checking = Some(checking);
        Ok(out)
    }
    fn decide(&mut self, base: &Base<'_>, intent: Intent) -> Result<Out> {
        ensure!(
            base.at == self.at()? && self.decision.is_none() && self.owner_receipt.is_none(),
            "waiting for another decision"
        );
        let (candidate, offer) = match &intent {
            Intent::Offer(_, who) => (Some(who.address.clone()), None),
            Intent::Reply(digest, _) => (None, Some(*digest)),
            _ => (None, None),
        };
        let out = self.ask(Request::Ownership { candidate, offer })?;
        self.decision = Some(Decision {
            channel: base.channel.clone(),
            position: base.at.clone(),
            intent,
        });
        Ok(out)
    }
}
