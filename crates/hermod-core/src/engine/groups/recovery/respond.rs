//! Only devices that have verified both generations can help another
//! returning member. Keep no candidate key or old group secrets here.
use super::*;
use hermod_proto::restart::invitation::{self, Review, Scope};

// A single outstanding review belongs to the authenticated exchange.
// Rebinding drops the ephemeral key and the pending grant together.
pub(in crate::engine::groups) struct Inquiry {
    scope: Scope,
    open: handshake::PendingInvitation,
    grant: Option<(Signed<RestartKeyRequest>, Recipient, Signed<Place>)>,
}
impl Inquiry {
    pub(in crate::engine::groups) fn digest(&self) -> Digest {
        self.open.digest()
    }
    pub(super) fn begin(
        device: &Device,
        w: &mut Exchange,
        scope: Scope,
        grant: Option<(Signed<RestartKeyRequest>, Recipient, Signed<Place>)>,
    ) -> Result<Out> {
        let b = w.bound()?;
        let open = device.request_restart_invitation(&b.proof.binding, scope.clone())?;
        let out = b.ask(open.request());
        w.invitation = Some(Box::new(Self { scope, open, grant }));
        Ok(out)
    }
}
impl Service {
    pub(super) fn inquiry(&self, p: &Place, review: Review) -> Option<Scope> {
        let Basis::Invitation { proof } = p.basis else {
            return None;
        };
        if !self.current() || p.authority != self.verified.state().authority {
            return None;
        }
        Some(Scope {
            channel: self.accepted.channel.clone(),
            previous: self.verified.state().position.group.clone(),
            frozen: self.verified.frozen(),
            attempt: self.accepted.attempt.clone(),
            place: proof,
            review,
        })
    }
}
impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Only an issuer anchored in the saved policy can fill a gap.
    /// A changed roster, later ticket, ambiguous keep or missing history
    /// is insufficient. This proof never establishes an occupied leaf.
    pub(super) fn invitation_ok(
        &self,
        id: &str,
        service: &Service,
        place: &Place,
        scope: &Scope,
        facts: &invitation::Invitation,
    ) -> bool {
        if service.inquiry(place, scope.review.clone()).as_ref() != Some(scope)
            || !self.rooms_back(id).contains(&facts.room)
            || service
                .invitations
                .iter()
                .any(|i| i.who == place.account && !i.matches(place))
        {
            return false;
        }
        let Some(control) = service.headers.control.as_deref() else {
            return false;
        };
        self.check_invitation(
            id,
            (&control.previous, &service.pin),
            service.verified.state(),
            place,
            facts,
            scope,
        )
    }
    pub(super) fn check_invitation(
        &self,
        id: &str,
        (previous, pin): (&ChannelState, &RosterPin),
        state: &hermod_proto::restart::RestartState,
        place: &Place,
        facts: &invitation::Invitation,
        scope: &Scope,
    ) -> bool {
        if !self.rooms_back(id).contains(&facts.room)
            || scope.previous != state.position.group
            || scope.channel != state.authority.channel
        {
            return false;
        }
        let Some(staff) = previous.admins_at(Some(pin), &scope.channel.host, true) else {
            return false;
        };
        let (Some(ticket), Some(accept)) = (&facts.note.ticket, &facts.note.accept) else {
            return false;
        };
        let Some(issuer) = staff.roster.admins.iter().find(|a| {
            hermod_proto::same_address(&a.address, &ticket.by) && ticket.holds(&facts.room, &a.key)
        }) else {
            return false;
        };
        let who = &place.account;
        let address = &who.address;
        let prior = &scope.previous.room;
        if previous
            .rules_for(prior, None)
            .is_some_and(|p| !p.allows(address))
        {
            return false;
        }
        if self.channel_rules(id).is_some_and(|p| !p.allows(address))
            || accept.at > unix_now().saturating_add(hermod_proto::GUEST_ACCEPT_SKEW)
            || self
                .kicks_of(id, address)
                .iter()
                .any(|k| k.at > ticket.made)
            || self
                .ended_guests(id)
                .iter()
                .any(|a| hermod_proto::same_address(a, address))
            || self.kept.joins.get(id).is_some_and(|old| {
                old.iter().any(|a| {
                    hermod_proto::same_address(&a.address, address)
                        && a.at >= accept.at
                        && a != accept
                        && self
                            .rooms_back(id)
                            .iter()
                            .any(|origin| a.holds(origin, &who.identity))
                })
            })
            || self.kept.rejoined.get(id).is_some_and(|old| {
                old.iter()
                    .any(|(a, t)| *a == hermod_proto::account_key(address) && *t > accept.at)
            })
        {
            return false;
        }
        facts.matches(
            scope,
            place,
            &facts.room,
            &issuer.key,
            now(),
            |keep| match keep {
                None => staff.roster.admins.iter().any(|a| {
                    hermod_proto::same_address(&a.address, address) && a.key == who.identity
                }),
                Some(authorization) => authorization.open(prior).is_some_and(|a| {
                    a.group == scope.previous.group
                        && a.epoch <= state.position.epoch
                        && staff
                            .roster
                            .admins
                            .iter()
                            .any(|m| m.key == authorization.by && m.level >= Level::Admin)
                }),
            },
        )
    }
}

use hermod_e2ee::{grant::Transition, round::restart::Right};
use hermod_mls::coverage::Verified;
use hermod_proto::{
    restart::{Basis, Device as Recipient, RestartKeyRequest, approval::Reviewer},
    wire::Change,
};

pub(in crate::engine) struct Service {
    headers: Box<RestartHeaders>,
    pin: RosterPin,
    receipt: Signed<Restarted>,
    accepted: Restarted,
    starter: Admission,
    pub(super) verified: Verified,
    invitations: Vec<Invitation>,
    cursor: Option<Digest>,
}

struct Invitation {
    who: Account,
    proof: Digest,
    listener: bool,
    end: Option<i64>,
}

impl Invitation {
    fn matches(&self, p: &Place) -> bool {
        self.who == p.account
            && p.basis == Basis::Invitation { proof: self.proof }
            && p.listener == self.listener
            && p.guest_until == self.end
            && self.end.is_none_or(|end| end > now())
    }
}

impl Service {
    pub(super) fn started(
        headers: Box<RestartHeaders>,
        pin: RosterPin,
        receipt: Signed<Restarted>,
        accepted: Restarted,
        starter: Admission,
        verified: Verified,
    ) -> Self {
        Self {
            headers,
            pin,
            receipt,
            accepted,
            starter,
            verified,
            invitations: Vec::new(),
            cursor: None,
        }
    }
    pub(in crate::engine) fn current(&self) -> bool {
        let age = now().saturating_sub(self.accepted.issuer.at);
        (0..hermod_proto::objects::REPLAY_DAYS as i64 * 86400).contains(&age)
    }

    pub(super) fn allows(&self, place: &Place) -> bool {
        let Some(control) = self.headers.control.as_deref() else {
            return false;
        };
        if place.authority != self.verified.state().authority {
            return false;
        }
        match &place.basis {
            Basis::Owner {
                assignment,
                acceptance,
            } => {
                // Only the host and the Owner know the random holding.
                // Verify the key against the signed roster pinned here.
                assignment.owner == place.account
                    && place.account.at_home(&self.accepted.channel.host)
                    && place.guest_until.is_none()
                    && !place.listener
                    && *acceptance == place.authority.transition.unwrap_or(place.authority.roster)
                    && control
                        .previous
                        .admins_at(Some(&self.pin), &self.accepted.channel.host, true)
                        .is_some_and(|a| {
                            a.roster.admins.iter().any(|m| {
                                m.level == Level::Owner
                                    && m.address == place.account.address
                                    && m.key == place.account.identity
                            })
                        })
            }
            Basis::Invitation { .. } => self.invitations.iter().any(|i| i.matches(place)),
            Basis::Admission { .. } => false,
        }
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(super) fn responder(
        &self,
        key: &RoomKey,
        r: &Recovery,
        headers: &RestartHeaders,
        first: &Head,
        verified: Verified,
    ) -> Result<Service> {
        let pin = r.pin.clone().context("missing verified roster")?;
        let base = r.prior.base();
        let control = headers.control.as_deref().context("missing prior policy")?;
        let admins = control
            .previous
            .admins_at(Some(&pin), &base.channel.host, true)
            .context("different owner")?;
        let origins = self.rooms_back(&key.id());
        let rules = control.previous.rules_for(&key.id(), None);
        let policy = self.policy(&key.id());
        let invitations = base
            .occupied
            .iter()
            .filter_map(|leaf| {
                let proof = r.admissions.get(&leaf.leaf)?;
                let note = hermod_proto::JoinNote::from_bytes(
                    &key.admission_note(&base, leaf, proof).ok()?,
                );
                let ticket = note.ticket.as_ref()?;
                let accept = note.accept.as_ref()?;
                let original = origins
                    .iter()
                    .find(|id| accept.holds(id, &leaf.account.identity))?;
                let issuer = admins
                    .roster
                    .admins
                    .iter()
                    .find(|a| {
                        hermod_proto::same_address(&a.address, &ticket.by)
                            && ticket.holds(original, &a.key)
                    })
                    .and_then(|a| a.key.as_slice().try_into().ok())
                    .or_else(|| {
                        base.occupied
                            .iter()
                            .find(|by| {
                                by.admitted < leaf.admitted
                                    && by.account != leaf.account
                                    && hermod_proto::same_address(&by.account.address, &ticket.by)
                                    && ticket.holds(original, &by.account.identity)
                                    && policy.known(&credential(by))
                                    && policy.trusted(&credential(by))
                                    && self.guest_until(&key.id(), &by.account.address).is_none()
                                    && !rules.as_ref().is_some_and(|r| r.no_member_invites)
                            })
                            .map(|by| by.account.identity)
                    })?;
                let (_, digest) =
                    key.invited_member(&base, leaf, proof, |_| Some((original, issuer)))?;
                let end = if accept.seconds == 0 {
                    None
                } else {
                    Some(i64::try_from(accept.at.checked_add(u64::from(accept.seconds))?).ok()?)
                };
                Some(Invitation {
                    who: leaf.account.clone(),
                    proof: digest,
                    listener: accept.listener,
                    end,
                })
            })
            .collect();
        Ok(Service {
            pin,
            headers: Box::new(headers.clone()),
            receipt: r.receipt.clone(),
            accepted: r.accepted.clone(),
            starter: first.actor.clone(),
            verified,
            invitations,
            cursor: None,
        })
    }

    pub(in crate::engine) fn poll_grant(&mut self, id: &str) -> Option<Out> {
        let service = self.kept.granting.get_mut(id)?;
        let room = self.rooms.get(id)?;
        let w = &room.group;
        if !service.current()
            || w.at()
                .ok()
                .is_some_and(|at| at.group != service.accepted.attempt.group)
        {
            self.kept.granting.remove(id);
            return None;
        }
        if room.fetching
            || !room.opened
            || !room.clean
            || room.closed
            || room.shut_out
            || w.expiring()
            || w.live.as_ref()?.state.held
            || !self.keys.is_ready(id)
        {
            return None;
        }
        w.ask(Request::NextRestartKey {
            position: w.at().ok()?.clone(),
            after: service.cursor.take(),
        })
        .ok()
    }

    // Ignore requests that cannot be authenticated. A forged request
    // must never close a healthy room or force an unsolicited lookup.
    pub(in crate::engine::groups) fn invitation_answer(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        event: &Event,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let Inquiry { open, scope, grant } =
            *w.invitation.take().context("unsolicited admission proof")?;
        let answer = open.receive(&self.keys, &w.bound()?.proof.binding, &scope, keys, event);
        if let Some((request, who, signed)) = grant {
            // Bad or missing evidence never disrupts an active room.
            let Ok(answer) = answer else {
                return Ok(Vec::new());
            };
            return Ok(self
                .grant_for(
                    key,
                    w,
                    (&request, &who, &signed),
                    keys,
                    Some((&scope, &answer)),
                )
                .into_iter()
                .collect());
        }
        if matches!(scope.review, Review::Approval { .. }) {
            return self.restart_admission(&key.id(), w, &scope, &answer?);
        }
        self.checked_starter(key, w, keys, &scope, &answer?)
    }

    pub(in crate::engine::groups) fn answer_grant(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        request: &Signed<RestartKeyRequest>,
        who: &Recipient,
        signed: &Signed<Place>,
        keys: &[ServerKey],
    ) -> Option<Out> {
        self.grant_for(key, w, (request, who, signed), keys, None)
    }

    fn grant_for(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        (request, who, signed): (&Signed<RestartKeyRequest>, &Recipient, &Signed<Place>),
        keys: &[ServerKey],
        review: Option<(&Scope, &invitation::Invitation)>,
    ) -> Option<Out> {
        let id = key.id();
        let room = self.rooms.get(&id)?;
        if room.fetching
            || !room.opened
            || !room.clean
            || room.closed
            || room.shut_out
            || w.live.as_ref()?.state.held
            || !self.keys.is_ready(&id)
        {
            return None;
        }
        let b = w.bound().ok()?;
        let at = w.at().ok()?;
        let service = self.kept.granting.get_mut(&id)?;
        if !service.current() || service.accepted.attempt.group != at.group {
            return None;
        }
        request.recipient(
            who,
            &service.accepted.channel,
            &at.group,
            service.receipt.digest(),
            now(),
        )?;
        service.cursor = Some(request.digest());
        let service = self.kept.granting.get(&id)?;
        let origin = keys
            .iter()
            .find(|k| service.receipt.open(&k.key).as_ref() == Some(&service.accepted))?
            .origin(b.host());
        let place = signed.open(&origin.key.key)?;
        if place.account != who.account {
            return None;
        }
        let member = hermod_e2ee::Member {
            address: who.account.address.clone(),
            identity_key: who.account.identity.to_vec(),
            device: who.id.clone(),
            device_key: who.key.to_vec(),
            leaf: 0,
        };
        let policy = self.policy(&id);
        if !policy.known(&member) {
            return self.lookup(&member.address, false);
        }
        if !policy.trusted(&member)
            || self
                .kicks_of(&id, &member.address)
                .iter()
                .any(|k| k.at >= service.accepted.issuer.at as u64)
        {
            return None;
        }
        let list = self.list_for(&member.address)?.clone();
        let pin = self.keys.checkpoint(&id).ok()??;
        let base = pin.base();
        if base.at != at
            || base.channel != &service.accepted.channel
            || self.authority(&base).is_none()
            || pin.own().membership_key != b.proof.binding.membership_key
        {
            return None;
        }
        if !service.allows(&place) {
            let action = Review::Recipient {
                receipt: service.receipt.digest(),
                request: request.digest(),
            };
            let expected = service.inquiry(&place, action)?;
            if let Some((scope, facts)) = review {
                if *scope != expected || !self.invitation_ok(&id, service, &place, scope, facts) {
                    return None;
                }
            } else {
                if w.invitation.is_some() {
                    return None;
                }
                return Inquiry::begin(
                    &self.keys,
                    w,
                    expected,
                    Some((request.clone(), who.clone(), signed.clone())),
                )
                .ok();
            }
        }
        let control = service.headers.control.as_ref()?;
        let transition = Transition {
            channel: &control.previous,
            reviewer: Reviewer::Member(&service.pin),
            approval: &control.approval,
            verified: &service.verified,
            origin: &origin,
            receipt: &service.receipt,
            start: &service.headers.request,
            next: &service.headers.head,
            starter: &service.starter,
        };
        let right = Right {
            place: &place,
            signed,
            issuer: origin.key.key.as_slice().try_into().ok()?,
            current: &list,
        };
        let grant = self
            .keys
            .grant_restart_key(&transition, &base, key, request, who, &right)
            .ok()?;
        Some(
            w.authorize(&self.keys, &base, &Change::Grant { grant })
                .ok()?
                .1,
        )
    }
}
