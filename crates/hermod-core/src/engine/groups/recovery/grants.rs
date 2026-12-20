//! The host relays a request and ciphertext. Only a verified
//! predecessor permits a room request. Only a verified successor
//! permits installing the room key.
use super::*;
use hermod_e2ee::{
    grant::{self, Inspection, Responder, Transition},
    round::restart::{self, Right},
};
use hermod_mls::coverage::{Frozen, Review as Coverage, Verified};
use hermod_proto::restart::invitation::{self, Review as ReviewPurpose};
use hermod_proto::{
    control::Origin,
    keylog::KeyStatus,
    restart::{
        RestartKeyGrant, RestartKeyRequest, RestartPage, RestartState,
        approval::{Review, Reviewer},
        replay::Control,
    },
};

pub(super) struct Delivery {
    headers: Box<RestartHeaders>,
    recipient: Signed<Place>,
    state: RestartState,
    first: Head,
    manifests: std::vec::IntoIter<Manifest>,
    sealed: Vec<Vec<u8>>,
    request: Option<Signed<RestartKeyRequest>>,
    evidence: Option<(Inspection, Service)>,
    isolated: Option<grant::Review>,
    delivery_head: Option<Digest>,
    refreshing: Option<String>,
    refreshed: bool,
}

impl Delivery {
    pub(super) fn new(
        headers: Box<RestartHeaders>,
        recipient: Signed<Place>,
        state: RestartState,
    ) -> Result<Self> {
        let start = headers
            .request
            .open(&headers.starter.key)
            .context("invalid starter request")?;
        let first = headers
            .head
            .open(&headers.starter.key)
            .context("invalid initial head")?;
        let manifests = start
            .create
            .objects
            .into_iter()
            .filter(|m| m.object == Object::RestartEvidence)
            .collect::<Vec<_>>()
            .into_iter();
        Ok(Self {
            headers,
            recipient,
            state,
            first,
            manifests,
            sealed: Vec::new(),
            request: None,
            evidence: None,
            isolated: None,
            delivery_head: None,
            refreshing: None,
            refreshed: false,
        })
    }
    pub(super) fn fetch(&mut self, w: &mut Exchange) -> Result<Out> {
        let mut page = self
            .manifests
            .next()
            .context("missing verification evidence")?;
        page.transfer = Transfer::Fetch {
            snapshot: self.state.snapshot,
        };
        let mut at = self.state.position.clone();
        at.group = self.first.attempt.group.clone();
        let download = Download::start(
            page,
            &at,
            self.state.snapshot,
            Object::RestartEvidence,
            w.bound()?.session(),
        )?;
        let ask = w.ask(download.request())?;
        w.download = Some(download);
        Ok(ask)
    }
    fn control(&self) -> Result<&Control> {
        self.headers
            .control
            .as_deref()
            .context("missing owner approval")
    }
    fn review<'a>(&'a self, r: &'a Recovery) -> Result<Review<'a, Reviewer<'a>>> {
        Ok(Review {
            assignment: Reviewer::Member(r.pin.as_ref().context("missing pinned owner")?),
            channel: &self.control()?.previous,
            state: &self.state,
            frozen: self.headers.state.digest(),
            request: &self.headers.request,
            next: &self.headers.head,
            starter: &self.headers.starter,
        })
    }
    fn transition<'a>(
        &'a self,
        r: &'a Recovery,
        verified: &'a Verified,
        origin: &'a Origin<'a>,
    ) -> Result<Transition<'a>> {
        let control = self.control()?;
        Ok(Transition {
            channel: &control.previous,
            reviewer: self.review(r)?.assignment,
            approval: &control.approval,
            verified,
            origin,
            receipt: &r.receipt,
            start: &self.headers.request,
            next: &self.headers.head,
            starter: &self.first.actor,
        })
    }
    fn origin<'a>(&self, host: &'a str, keys: &'a [ServerKey]) -> Result<Origin<'a>> {
        keys.iter()
            .find_map(|k| {
                let origin = k.origin(host);
                (self.headers.state.open(&k.key).as_ref() == Some(&self.state)
                    && origin.issued(&self.state.issuer, now()))
                .then_some(origin)
            })
            .context("untrusted predecessor")
    }
    fn checkpoint<'a>(
        &'a self,
        r: &'a Recovery,
        review: &'a Review<'a, Reviewer<'a>>,
        origin: &'a Origin<'a>,
    ) -> Result<grant::Checkpoint<'a>> {
        Ok(grant::Checkpoint {
            review,
            anchor: r.prior.base().previous.context("no anchor")?.1,
            state: &self.headers.state,
            issuer: origin,
            approval: &self.control()?.approval,
            receipt: &r.receipt,
            origin,
        })
    }
    fn recipient<'a>(
        &'a self,
        origin: &'a Origin<'a>,
        place: &'a Place,
        list: &'a SignedDeviceList,
    ) -> Result<Right<'a>> {
        Ok(Right {
            place,
            signed: &self.recipient,
            issuer: origin.key.key.as_slice().try_into()?,
            current: list,
        })
    }
}

// The recovery session stays on the old room, even for replies
// containing evidence from the new generation.
impl Recovery {
    pub(in super::super) fn requested(&self, digest: Digest) -> bool {
        self.delivery
            .as_ref()
            .and_then(|d| d.request.as_ref())
            .is_some_and(|r| r.digest() == digest)
    }
    pub(super) fn listed(&mut self, b: &Bound, address: &str) -> Option<Out> {
        let d = self.delivery.as_mut()?;
        if d.refreshing.as_deref() != Some(address) {
            return None;
        }
        d.refreshing = None;
        self.poll(b)
    }
    pub(in super::super) fn poll(&self, b: &Bound) -> Option<Out> {
        let request = self.delivery.as_ref()?.request.as_ref()?;
        let own = &b.proof.binding;
        let expires = request.open(&own.membership.cert.key)?.expires;
        (now() < expires).then(|| {
            b.ask(Request::RestartKey {
                request: request.clone(),
            })
        })
    }
}

pub(super) struct Reasons<'a> {
    pub(super) checks: Checks<'a>,
    pub(super) observations: HashMap<u32, hermod_e2ee::Observation>,
    pub(super) base: &'a Base<'a>,
}
impl Coverage for Reasons<'_> {
    fn admission_proofs(&mut self, p: &RestartPage) -> bool {
        p.admissions.is_empty() && p.supporting.is_empty()
    }
    fn supported(&mut self, a: &Admission, e: &hermod_proto::proposed::Evidence) -> bool {
        self.checks
            .judge(self.base, a, &e.source, self.observations.get(&a.leaf))
            == Judgment::Supported
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    fn trusted_list(&self, id: &str, by: &Admission) -> Option<SignedDeviceList> {
        let policy = self.policy(id);
        let member = credential(by);
        if !policy.known(&member) || !policy.trusted(&member) {
            return None;
        }
        let list = self.list_for(&by.account.address)?;
        Responder::listed(by, list)?;
        Some(list.clone())
    }

    fn verify_old(
        &mut self,
        key: &RoomKey,
        w: &Exchange,
        r: &Recovery,
        d: &Delivery,
        proof: &restart::Proof,
        origin: &Origin<'_>,
    ) -> Result<Verified> {
        let old = r.prior.base();
        let installed = old.installed.context("missing installed proposer")?;
        let checked = w
            .proposer
            .as_ref()
            .and_then(|p| p.status_of(installed))
            .context("unverified installed proposer")?;
        // The old key can already be retired when we replay a signed
        // *past* decision. Never use it to authorize a fresh start.
        ensure!(
            checked.status != KeyStatus::Revoked && proof.state == d.headers.state,
            "untrusted restart"
        );
        let mut targets = Vec::new();
        if let Prior::Exact(saved) = &r.prior {
            ensure!(
                self.vault.group_heads.get(&key.id()) == Some(&saved.saved)
                    && saved.saved.head == d.state.head.digest(),
                "prior floor changed"
            );
            for bytes in &proof.pages {
                let page: RestartPage = serde_json::from_slice(bytes)?;
                targets.extend(page.proposals.into_iter().map(|p| p.target.place));
            }
            targets.sort_by_key(|a| a.leaf);
        }
        let base = Base {
            at: &d.state.position,
            occupied: if matches!(r.prior, Prior::Exact(_)) {
                &targets
            } else {
                old.occupied
            },
            ..old
        };
        let frozen = Frozen {
            origin,
            anchor: base.previous.context("no saved head")?.1,
            signed: &proof.state,
            tree: &proof.tree,
            sealed_info: &proof.info,
            pages: &proof.pages,
        };
        let id = key.id();
        let pin = self.keys.checkpoint(&id)?;
        let observations = base
            .occupied
            .iter()
            .filter(|p| {
                pin.as_ref()
                    .is_some_and(|pin| pin.base().occupied.contains(p))
            })
            .filter_map(|p| self.keys.observation(&id, p.leaf).map(|o| (p.leaf, o)))
            .collect();
        let mut checks = Checks::new(self, &id, w, &w.rosters);
        checks.proofs = &r.admissions;
        if let Some(c) = &d.headers.control {
            checks.current = Some(c.previous.clone());
            checks.rosters = &c.previous.rosters;
        }
        let mut reasons = Reasons {
            checks,
            observations,
            base: &base,
        };
        let verified = restart::Recovery {
            old_room: key,
            base: &base,
            frozen: &frozen,
        }
        .verify(&self.keys, &mut reasons)?;
        let issuer: &[u8; 32] = origin.key.key.as_slice().try_into()?;
        let place = d
            .headers
            .place
            .open(issuer)
            .context("unsigned starter place")?;
        let list = self
            .trusted_list(&id, &d.first.actor)
            .context("unknown starter")?;
        let right = Right {
            place: &place,
            signed: &d.headers.place,
            issuer,
            current: &list,
        };
        ensure!(
            right.allows(&verified, &d.headers.starter, now()),
            "starter is excluded"
        );
        Ok(verified)
    }

    pub(in super::super) fn restart_page(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        data: Vec<u8>,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let mut r = w.recovery.take().context("unexpected restart evidence")?;
        let mut d = r.delivery.take().context("no restart proof")?;
        d.sealed.push(data);
        let mut out = Vec::new();
        if d.manifests.len() != 0 {
            out.push(d.fetch(w)?);
        } else {
            let b = w.bound()?;
            let origin = d.origin(b.host(), keys)?;
            let place = d.recipient.open(&origin.key.key).context("no recipient")?;
            let list = self.own_list.clone().context("missing current list")?;
            let right = d.recipient(&origin, &place, &list)?;
            let id = key.id();
            // Resolve the starter and every delisting against independently
            // checked directory records. Missing evidence holds the room.
            let mut unknown: std::collections::HashSet<_> = r
                .prior
                .base()
                .occupied
                .iter()
                .chain([&d.first.actor])
                .filter(|a| self.list_for(&a.account.address).is_none())
                .map(|a| a.account.address.clone())
                .collect();
            unknown.remove(&self.address);
            let old = r.prior.base();
            if self
                .keys
                .saved_start(old.channel, &old.at.group)?
                .is_some_and(|saved| saved.attempt == r.accepted.attempt)
            {
                if !unknown.is_empty() {
                    return Ok(unknown
                        .into_iter()
                        .filter_map(|a| self.lookup(&a, false))
                        .collect());
                }
                r.delivery = Some(d);
                w.recovery = Some(r);
                return self.restore_accepted(key, w, keys, None);
            }
            if r.pin.is_none() {
                if !unknown.is_empty() {
                    return Ok(unknown
                        .into_iter()
                        .filter_map(|a| self.lookup(&a, false))
                        .collect());
                }
                let start = d
                    .headers
                    .request
                    .open(&d.headers.starter.key)
                    .context("missing request")?;
                let proof = restart::Proof::open(key, &start, d.sealed.iter().map(Vec::as_slice))?;
                let verified = self.verify_old(key, w, &r, &d, &proof, &origin)?;
                let me = hermod_proto::restart::Device {
                    account: place.account.clone(),
                    id: self.keys.id().into(),
                    key: self.keys.device_key().as_slice().try_into()?,
                };
                ensure!(
                    right.allows(&verified, &me, now()) && d.first.attempt.group.room == id,
                    "not entitled"
                );
                return self.after_restart(key, key, &r, &d);
            }
            let review = d.review(&r)?;
            let checkpoint = d.checkpoint(&r, &review, &origin)?;
            let request = self.keys.request_restart_evidence(&checkpoint, &right)?;
            out.push(b.ask(Request::RestartKey {
                request: request.clone(),
            }));
            d.request = Some(request);
            for a in unknown {
                out.extend(self.lookup(&a, false))
            }
        }
        r.delivery = Some(d);
        w.recovery = Some(r);
        Ok(out)
    }

    pub(in super::super) fn restart_granted(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        grant: Signed<RestartKeyGrant>,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let mut r = w.recovery.take().context("unsolicited grant")?;
        let mut d = r.delivery.take().context("no approved delivery")?;
        let id = key.id();
        let b = w.bound()?;
        let origin = d.origin(b.host(), keys)?;
        let by = grant.grant_locator().context("missing signer")?;
        ensure!(by.group == r.accepted.attempt.group, "wrong grant group");
        let Some(list) = self.trusted_list(&id, &by) else {
            // A replacement phone may have been linked after we read
            // the old exclusion list. Refresh once for this delivery.
            // This untrusted hint grants no right to receive a key.
            let force = !std::mem::replace(&mut d.refreshed, true);
            let next = self.lookup(&by.account.address, force);
            if next.is_some() {
                d.refreshing = Some(by.account.address.clone());
            }
            r.delivery = Some(d);
            w.recovery = Some(r);
            return Ok(next.into_iter().collect());
        };
        d.refreshing = None;
        let sender = Responder::listed(&by, &list).context("unlisted signer")?;
        let request = d.request.take().context("unsolicited grant")?;
        let place = d
            .recipient
            .open(&origin.key.key)
            .context("untrusted recipient")?;
        let list = self.own_list.clone().context("missing current list")?;
        let right = d.recipient(&origin, &place, &list)?;
        if let Some((opened, service)) = &d.evidence {
            let transition = d.transition(&r, &service.verified, &origin)?;
            let candidate =
                self.keys
                    .open_restart_key(&transition, &right, &request, &sender, &grant)?;
            let isolated = candidate.from_inspection(&transition, opened)?;
            d.delivery_head = Some(
                grant
                    .open(&by.device_key)
                    .context("missing delivery head")?
                    .head,
            );
            d.isolated = Some(isolated);
            return self.replay_or_join(key, w, r, d, keys);
        }
        let review = d.review(&r)?;
        let checkpoint = d.checkpoint(&r, &review, &origin)?;
        let opened = self.keys.open_restart_evidence(
            &checkpoint,
            &right,
            &request,
            &sender,
            &grant,
            d.sealed.iter().map(Vec::as_slice),
        )?;
        let verified = self.verify_old(key, w, &r, &d, &opened.proof, &origin)?;
        let service = self.responder(key, &r, &d.headers, &d.first, verified)?;
        let starter = d
            .headers
            .place
            .open(&origin.key.key)
            .context("unverified starter")?;
        let inquiry = ReviewPurpose::Starter {
            receipt: r.receipt.digest(),
        };
        if !service.allows(&place) {
            // Our own signed opening may predate every saved MLS leaf.
            let scope = service
                .inquiry(&place, inquiry.clone())
                .context("missing own place")?;
            let note = self.join_note(&id);
            let room = self
                .rooms_back(&id)
                .into_iter()
                .find(|origin| {
                    note.accept
                        .as_ref()
                        .is_some_and(|a| a.holds(origin, &place.account.identity))
                })
                .context("missing own invitation")?;
            let own = invitation::Invitation {
                room,
                note,
                keep: None,
            };
            ensure!(
                self.invitation_ok(&id, &service, &place, &scope, &own),
                "missing proof of own invitation"
            );
        }
        let out = if service.allows(&starter) {
            let transition = d.transition(&r, &service.verified, &origin)?;
            let request = self.keys.request_restart_key(&transition, &right)?;
            let out = b.ask(Request::RestartKey {
                request: request.clone(),
            });
            d.request = Some(request);
            out
        } else {
            let scope = service
                .inquiry(&starter, inquiry)
                .context("no starter admission")?;
            Inquiry::begin(&self.keys, w, scope, None)?
        };
        d.evidence = Some((opened, service));
        d.sealed.clear();
        r.delivery = Some(d);
        w.recovery = Some(r);
        Ok(vec![out])
    }

    pub(super) fn checked_starter(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        keys: &[ServerKey],
        scope: &invitation::Scope,
        facts: &invitation::Invitation,
    ) -> Result<Vec<Out>> {
        let mut r = w.recovery.take().context("unrelated restart")?;
        let mut d = r.delivery.take().context("no approved delivery")?;
        let b = w.bound()?;
        let origin = d.origin(b.host(), keys)?;
        let place = d
            .recipient
            .open(&origin.key.key)
            .context("untrusted recipient")?;
        let list = self.own_list.clone().context("missing current list")?;
        let right = d.recipient(&origin, &place, &list)?;
        let (_, service) = d.evidence.as_ref().context("unchecked prior group")?;
        let starter = d
            .headers
            .place
            .open(&origin.key.key)
            .context("missing signed place")?;
        ensure!(
            scope.review
                == (ReviewPurpose::Starter {
                    receipt: r.receipt.digest()
                })
                && self.invitation_ok(&key.id(), service, &starter, scope, facts),
            "unproven starter"
        );
        let transition = d.transition(&r, &service.verified, &origin)?;
        let request = self.keys.request_restart_key(&transition, &right)?;
        let out = b.ask(Request::RestartKey {
            request: request.clone(),
        });
        d.request = Some(request);
        r.delivery = Some(d);
        w.recovery = Some(r);
        Ok(vec![out])
    }

    pub(super) fn new_handshake(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        answer: &Event,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let mut r = w.recovery.take().context("unexpected handshake")?;
        let Some((_, super::PendingProof::Handshake(pending))) = r.pending.take() else {
            anyhow::bail!("no pending lookup");
        };
        let mut d = r.delivery.take().context("no active recovery")?;
        let isolated = d.isolated.take().context("no candidate")?;
        let prior = isolated.base();
        let id = key.id();
        let at = prior.at.clone();
        let occupied = prior.occupied.to_vec();
        let control = d.control()?;
        let current = d
            .review(&r)?
            .verify(&control.approval)
            .context("changed policy")?;
        let mut missing = None;
        let isolated = isolated.receive(
            &self.keys,
            &w.bound()?.proof.binding,
            keys,
            pending,
            answer,
            |auth, side, note| {
                if let Some(next) = &side.successor
                    && w.proposer
                        .as_ref()
                        .and_then(|p| p.status_of(next))
                        .is_none()
                {
                    return false;
                }
                let position = Position {
                    revision: auth.attempt.revision,
                    control_revision: auth.attempt.control_revision,
                    ..at
                };
                let base = Base {
                    at: &position,
                    occupied: &occupied,
                    previous: None,
                    channel: &r.accepted.channel,
                    installed: side.installed.as_ref(),
                };
                if let Content::Remove { backing } = &auth.content {
                    let mut checks = Checks::new(self, &id, w, &side.rosters);
                    checks.current = Some(current.clone());
                    checks.proofs = &w.proofs;
                    return backing.complete(&position)
                        && backing.targets.iter().all(|t| {
                            backing
                                .evidence
                                .iter()
                                .find(|e| e.id == t.cause)
                                .is_some_and(|e| {
                                    checks.judge(&base, &t.place, &e.source, None)
                                        == Judgment::Supported
                                })
                        });
                }
                let Some(note) = note else { return true };
                if self.trusted_list(&id, &side.actor).is_none() {
                    missing = Some(side.actor.account.address.clone());
                    return false;
                }
                self.replayed_invite(&id, &base, &side.actor, note, &control.previous)
            },
        );
        if let Some(who) = missing {
            return Ok(self.lookup(&who, false).into_iter().collect());
        }
        d.isolated = Some(isolated?);
        self.replay_or_join(key, w, r, d, keys)
    }

    fn replay_or_join(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        mut r: Box<Recovery>,
        mut d: Box<Delivery>,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let b = w.bound()?;
        let review = d.isolated.take().context("no sealed replay")?;
        if !review.complete() {
            let pending = review.request(&self.keys, &b.proof.binding)?;
            let ask = pending.request();
            let Request::RetiredHandshake {
                request: ref signed,
            } = ask
            else {
                unreachable!()
            };
            r.pending = Some((signed.digest(), super::PendingProof::Handshake(pending)));
            d.isolated = Some(review);
            r.delivery = Some(d);
            let out = b.ask(ask);
            w.recovery = Some(r);
            return Ok(vec![out]);
        }
        let origin = d.origin(b.host(), keys)?;
        let (_, service) = d.evidence.as_ref().context("no verified predecessor")?;
        let transition = d.transition(&r, &service.verified, &origin)?;
        let place = d.recipient.open(&origin.key.key).context("no place")?;
        let right = d.recipient(
            &origin,
            &place,
            self.own_list.as_ref().context("missing list")?,
        )?;
        let delivery = d.delivery_head.context("no signed head")?;
        let id = key.id();
        let next = review.accept(&self.keys, &transition, &right, delivery, |by| {
            self.trusted_list(&id, by)
        })?;
        let (_, service) = d.evidence.take().context("no verified predecessor")?;
        let actions = self.after_restart(key, &next, &r, &d)?;
        self.kept.granting.insert(next.id(), service);
        Ok(actions)
    }

    // On a lost activation reply use the original draft and the exact
    // recorded result. Never send another create or ask the starter to
    // grant itself its own room key. A settled first head is recoverable
    // until the corresponding vault edit has been acknowledged.
    pub(super) fn restore_accepted(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        keys: &[ServerKey],
        status: Option<&Status>,
    ) -> Result<Vec<Out>> {
        let mut r = w.recovery.take().context("no restart proof")?;
        let d = r.delivery.take().context("missing retained evidence")?;
        let old = r.prior.base();
        let saved = self
            .keys
            .saved_start(old.channel, &old.at.group)?
            .context("no saved restart")?;
        ensure!(
            saved.attempt == r.accepted.attempt
                && saved.first == r.accepted.next
                && saved.frozen == d.headers.state.digest()
                && saved.previous == *old.previous.context("missing old head")?.1
                && r.anchor()?
                    .verify(w.bound()?.host(), &saved.attempt, &d.headers, keys, now()),
            "different activation"
        );
        let id = key.id();
        let room = self.keys.restart_room(&saved.attempt)?;
        let origin = d.origin(w.bound()?.host(), keys)?;
        let start = d
            .headers
            .request
            .open(&d.headers.starter.key)
            .context("unsigned restart")?;
        let proof = restart::Proof::open(&room, &start, d.sealed.iter().map(Vec::as_slice))?;
        let verified = self.verify_old(key, w, &r, &d, &proof, &origin)?;
        let right = d
            .headers
            .place
            .open(&origin.key.key)
            .context("missing verified starter place")?;
        let list = self.own_list.as_ref().context("missing current list")?;
        let mine = Right {
            place: &right,
            signed: &d.headers.place,
            issuer: origin.key.key.as_slice().try_into()?,
            current: list,
        };
        let actor = hermod_proto::restart::Device {
            account: w.bound()?.proof.binding.challenge.account.clone(),
            id: self.keys.id().to_owned(),
            key: self.keys.device_key().as_slice().try_into()?,
        };
        ensure!(
            actor == d.headers.starter && mine.allows(&verified, &actor, now()),
            "ineligible creator"
        );
        let private = d.headers.control.is_some();
        if let Some(draft) = self.keys.draft(&saved.attempt.group.room)? {
            let Some(status) = status else {
                let saved = self
                    .vault
                    .group_heads
                    .get(&id)
                    .context("missing previous anchor")?
                    .clone();
                let (state, ask) = Starting::recover_upload(saved, &draft, w.bound()?);
                r.delivery = Some(d);
                w.recovery = Some(r);
                w.starting = Some(state);
                return Ok(vec![ask]);
            };
            ensure!(
                status.answers(&saved.attempt, saved.submission)
                    && matches!(status.outcome, Outcome::Accepted | Outcome::Committed),
                "unsettled activation"
            );
            if private {
                let mut transition = d.transition(&r, &verified, &origin)?;
                if let hermod_proto::restart::Basis::Owner { assignment, .. } = &right.basis {
                    transition.reviewer = Reviewer::Owner(assignment);
                }
                ensure!(
                    self.keys.settle_private_restart(status, &transition)?,
                    "wrong approval"
                );
            } else {
                ensure!(self.keys.settle(status)?, "wrong public result");
            }
        }
        let fresh = if private {
            Some(
                d.review(&r)?
                    .verify(&d.control()?.approval)
                    .context("invalid approval")?,
            )
        } else {
            None
        };
        let actions = self.activate_restart(key, &room, &r.accepted, fresh, true)?;
        if private {
            let service = self.responder(key, &r, &d.headers, &d.first, verified)?;
            self.kept.granting.insert(room.id(), service);
        }
        self.restart_edits.push((saved.attempt, self.edits.len()));
        Ok(actions)
    }

    fn replayed_invite(
        &self,
        id: &str,
        base: &Base<'_>,
        by: &Admission,
        note: &[u8],
        control: &ChannelState,
    ) -> bool {
        use super::super::super::joins::{Makers, Verdict, verdict};
        let Some(staff) = control.admins_at(None, &base.channel.host, true) else {
            return false;
        };
        let decoded = hermod_proto::JoinNote::from_bytes(note);
        let policy = self.policy(id);
        let rules = control.rules_for(id, None);
        if rules
            .as_ref()
            .is_some_and(|r| !r.allows(&by.account.address))
        {
            return false;
        }
        let mut origins = self.rooms_back(id);
        origins.insert(0, by.group.room.clone());
        let origin = decoded.accept.as_ref().and_then(|a| {
            origins
                .iter()
                .find(|room| a.holds(room, &by.account.identity))
        });
        let joined = hermod_e2ee::Joined {
            room: by.group.room.clone(),
            member: credential(by),
            before: base.occupied.iter().map(credential).collect(),
            note: note.to_vec(),
        };
        let kicks = self.kicks_of(id, &by.account.address);
        let newest = self.newest_list(&by.account.address);
        let verdict = verdict(
            origin.map_or(by.group.room.as_str(), String::as_str),
            &joined,
            &Makers {
                staff: &staff.roster.admins,
                rules: rules.as_ref(),
                guest: &|a| self.guest_until(id, a).is_some(),
                listener: &|a| self.is_listener(id, a),
                belongs: &|m| policy.known(m).then(|| policy.trusted(m)),
                kicks: &kicks,
                newest: newest.as_ref(),
                now: unix_now(),
            },
        );
        matches!(verdict, Verdict::Keep | Verdict::Unjudged)
    }

    fn after_restart(
        &mut self,
        key: &RoomKey,
        next: &RoomKey,
        r: &Recovery,
        d: &Delivery,
    ) -> Result<Vec<Out>> {
        let fresh = if let Some(c) = d.headers.control.as_deref() {
            Some(
                d.review(r)?
                    .verify(&c.approval)
                    .context("invalid restart approval")?,
            )
        } else {
            None
        };
        ensure!(
            r.accepted.next == d.headers.head.digest(),
            "wrong first head"
        );
        self.activate_restart(key, next, &r.accepted, fresh, false)
    }

    pub(super) fn activate_restart(
        &mut self,
        key: &RoomKey,
        next: &RoomKey,
        accepted: &Restarted,
        fresh: Option<ChannelState>,
        starter: bool,
    ) -> Result<Vec<Out>> {
        let id = key.id();
        let name = self.room_name(&id);
        let label = hermod_proto::channel_key(&name);
        let new = next.id();
        ensure!(
            self.channel_room(&name).id() == id
                && new == accepted.attempt.group.room
                && !self.keys.is_waiting(&id),
            "changed room"
        );
        let saved = self
            .vault
            .channel_rosters
            .get(&label)
            .context("missing pinned roster")?
            .clone();
        let pin = if let Some(fresh) = fresh {
            let known = fresh
                .admins_at(None, &accepted.channel.host, true)
                .context("invalid carried roster")?;
            Some(super::super::super::moderation::TrustedRoster {
                pin: known.pin,
                admins: known.roster.admins,
            })
        } else {
            None
        };
        let floor = super::Floor {
            channel: accepted.channel.clone(),
            group: accepted.attempt.group.clone(),
            first: accepted.next,
            origins: if new != id {
                self.rooms_back(&id)
            } else {
                Vec::new()
            },
        };
        ensure!(
            self.vault
                .room_floors
                .get(&new)
                .is_none_or(|known| known.channel == floor.channel
                    && (known.group.generation < floor.group.generation
                        || (known.group == floor.group && known.first == floor.first))),
            "conflicting restart history"
        );
        self.cancel_press();
        let mut out = self.pause_speech(&id);
        self.keys.hold_output(&id);
        if new != id {
            ensure!(
                pin.is_some() && self.private_room(&id) && !self.rooms.contains_key(&new),
                "unrelated private room"
            );
            self.history.move_room(&id, &new)?;
            self.left_sent.insert(id.clone());
            self.joins_moved(&id, &new);
            self.arm_outbox();
        }
        self.keys.drop_history_keys(&id);
        let old = hermod_proto::to_b64(&key.to_bytes());
        let fresh = hermod_proto::to_b64(&next.to_bytes());
        let previous = id.clone();
        out.extend(self.edit(move |v| {
            if v.channel_rosters.get(&label) != Some(&saved)
                || (pin.is_some() && v.private_channels.get(&label) != Some(&old))
                || v.room_floors.get(&new).is_some_and(|seen| {
                    seen.channel != floor.channel || seen.group.generation >= floor.group.generation
                })
            {
                return;
            }
            if let Some(pin) = pin.as_ref() {
                v.channel_rosters.insert(label.clone(), pin.clone());
                v.private_channels.insert(label.clone(), fresh.clone());
                v.move_passes.remove(&previous);
                v.join_tickets.remove(&previous);
                v.pending_moves.remove(&previous);
                v.pending_opens.remove(&previous);
                v.move_without.remove(&previous);
            }
            v.group_heads.remove(&previous);
            v.room_floors.remove(&previous);
            v.room_floors.insert(new.clone(), floor.clone());
        }));
        if next.id() == id {
            if !starter {
                self.keys.forget(&id);
            }
            if let Some(room) = self.rooms.get_mut(&id) {
                room.fetching = false
            }
            out.extend(self.fetch(&id));
        }
        self.say(format!(
            "{name} started over. Earlier messages remain only on devices that kept them."
        ));
        Ok(out)
    }
}
