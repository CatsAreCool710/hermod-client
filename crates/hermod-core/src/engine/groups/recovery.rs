//! Reconstruct the predecessor in disposable OpenMLS storage. Until
//! ownership, coverage and the new group check out, neither the
//! encrypted roster pin nor the live device's MLS state may advance.
use super::*;
mod grants;
mod respond;
mod start;
use hermod_e2ee::{handshake, succession};
use hermod_proto::{
    control::succession::replay::{Claim, Evidence, Grant},
    moderation::{ChannelState, Level, RosterPin},
    proposed::Content,
    record::Digest,
    restart::{Place, RestartHeaders, Restarted, replay::Anchor},
};
pub(super) use respond::Inquiry;
pub(in crate::engine) use respond::Service;
pub(super) use start::Starting;

/// A verified creation and generation, shared only through the
/// account's sealed vault. Origin ids scope old invitation signatures.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub(in super::super) struct Floor {
    pub channel: Channel,
    pub group: Group,
    pub first: Digest,
    pub origins: Vec<String>,
}

// A linked replacement can have the exact last signed head but no
// membership signer of its own. It cannot interpolate missing epochs
// or establish succession from the host's statement. The original
// device instead checks each missing handshake from its own saved tree.
enum Prior {
    Local(Box<handshake::Replay>),
    Exact(Box<Exact>),
}

struct Exact {
    saved: SavedHead,
    head: Head,
    position: Position,
}

impl Prior {
    fn exact(saved: &SavedHead, accepted: &Restarted) -> Result<Self> {
        let head = saved
            .signed
            .open(&saved.signer)
            .context("invalid anchor signature")?;
        let position = Position {
            group: saved.group.clone(),
            epoch: saved.epoch,
            revision: head.attempt.revision,
            control_revision: head.attempt.control_revision,
        };
        ensure!(
            saved.checks(&accepted.channel, &position, accepted.previous)
                && saved.signed.digest() == saved.head
                && head.actor.device_key == saved.signer
                && head.actor.group == position.group
                && head.channel == saved.channel
                && head.epoch == position.epoch
                && head.attempt.group == position.group
                && accepted.attempt.group.generation
                    == saved
                        .group
                        .generation
                        .checked_add(1)
                        .context("generation exhausted")?,
            "missing continuation from the saved head"
        );
        Ok(Self::Exact(Box::new(Exact {
            saved: saved.clone(),
            head,
            position,
        })))
    }
    fn complete(&self) -> bool {
        match self {
            Self::Local(r) => r.complete(),
            Self::Exact(_) => true,
        }
    }
    fn base(&self) -> Base<'_> {
        match self {
            Self::Local(r) => r.base(),
            Self::Exact(e) => Base {
                channel: &e.saved.channel,
                at: &e.position,
                occupied: &[],
                installed: Some(&e.saved.installed),
                previous: Some((&e.saved.signed, &e.head)),
            },
        }
    }
}

/// One outstanding proof lookup. A retired handshake completes
/// before succession can start. A verified restart proof supersedes
/// the succession lookup before any new-group handshake can begin.
enum PendingProof {
    Handshake(handshake::Pending),
    Succession(succession::Pending),
}

pub(super) struct Recovery {
    receipt: Signed<Restarted>,
    accepted: Restarted,
    prior: Prior,
    pin: Option<RosterPin>,
    // Keep only ordinary sealed admission evidence in the old tree.
    admissions: HashMap<u32, AdmissionProof>,
    pending: Option<(Digest, PendingProof)>,
    continued: Option<ChannelState>,
    delivery: Option<Box<grants::Delivery>>,
}

impl Recovery {
    pub(super) fn answers(&self, request: Digest, changes: bool) -> bool {
        self.pending.as_ref().is_some_and(|(q, kind)| {
            *q == request && matches!(kind, PendingProof::Succession(_)) == changes
        })
    }

    pub(super) fn covers(&self, headers: &RestartHeaders) -> bool {
        self.accepted.next == headers.head.digest()
            && self.accepted.accepted == headers.request.digest()
    }

    fn anchor(&self) -> Result<Anchor> {
        ensure!(self.prior.complete(), "missing predecessor handshakes");
        let (_, head) = self
            .prior
            .base()
            .previous
            .context("missing restart anchor")?;
        Ok(Anchor {
            previous: head.clone(),
            receipt: self.receipt.clone(),
            pin: self.pin.clone(),
        })
    }

    fn step(&mut self, device: &Device, bound: &Bound) -> Result<Vec<Out>> {
        let binding = &bound.proof.binding;
        if let Prior::Local(replay) = &self.prior
            && !replay.complete()
        {
            let pending = replay.request(device, binding)?;
            let request = pending.request();
            let Request::RetiredHandshake {
                request: ref signed,
            } = request
            else {
                unreachable!()
            };
            self.pending = Some((signed.digest(), PendingProof::Handshake(pending)));
            return Ok(vec![bound.ask(request)]);
        }
        let mut out = Vec::new();
        let old = self.prior.base();
        let anchor = self.anchor()?;
        // A follower cannot return a proof across a succession until
        // we have verified the missing continuation from the old pin.
        if let Some(pin) = self.pin.as_ref()
            && self.continued.is_none()
            && matches!(self.prior, Prior::Local(_))
        {
            let pending = device.request_succession(
                binding,
                old.channel.clone(),
                old.at.group.clone(),
                pin.clone(),
                Some(self.receipt.digest()),
            )?;
            let request = pending.request();
            let Request::Succession {
                request: ref signed,
            } = request
            else {
                unreachable!()
            };
            self.pending = Some((signed.digest(), PendingProof::Succession(pending)));
            out.push(bound.ask(request));
        }
        out.push(bound.ask(Request::RestartProof {
            attempt: self.accepted.attempt.clone(),
            anchor: Box::new(anchor),
        }));
        Ok(out)
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(super) fn restart_lookup(&mut self, id: &str, work: &mut Exchange) -> Result<Out> {
        let (channel, previous) = if let Some(pin) = self.keys.checkpoint(id)? {
            (pin.base().channel.clone(), pin.base().at.group.clone())
        } else {
            let saved = self
                .vault
                .group_heads
                .get(id)
                .filter(|h| h.conflict.is_none())
                .context("missing verified previous head")?;
            (saved.channel.clone(), saved.group.clone())
        };
        let name = self.room_name(id);
        let known = self
            .vault
            .channel_rosters
            .get(&hermod_proto::channel_key(&name))
            .context("missing saved roster")?;
        ensure!(
            channel.host == work.bound()?.host()
                && previous.room == id
                && channel.origin_hash == hermod_proto::moderation::first_link(&known.pin.origin),
            "unrelated room"
        );
        self.cancel_press();
        self.keys.hold_output(id);
        if let Some(room) = self.rooms.get_mut(id) {
            room.clean = false;
            room.fetching = true;
        }
        work.following = Some(channel.clone());
        if self.wait_announced.insert(id.into()) {
            self.say(format!(
                "{name} is paused while this device checks the previous group."
            ));
        }
        work.ask(Request::RestartFollow { channel, previous })
    }

    pub(super) fn restarted(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        receipt: Signed<Restarted>,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let id = key.id();
        let host = w.bound()?.host();
        let accepted = keys
            .iter()
            .find_map(|k| {
                receipt
                    .open(&k.key)
                    .filter(|r| k.origin(host).issued(&r.issuer, now()))
            })
            .context("invalid restart receipt")?;
        ensure!(
            w.following.as_ref() == Some(&accepted.channel),
            "different previous channel"
        );
        let prior = if self.keys.checkpoint(&id)?.is_some() {
            Prior::Local(Box::new(self.keys.replay_retired(key, &receipt, keys)?))
        } else {
            Prior::exact(
                self.vault
                    .group_heads
                    .get(&id)
                    .context("missing old head")?,
                &accepted,
            )?
        };
        let name = hermod_proto::channel_key(&self.room_name(&id));
        let pin = if self.private_room(&id) {
            Some(
                self.vault
                    .channel_rosters
                    .get(&name)
                    .context("untrusted predecessor")?
                    .pin
                    .clone(),
            )
        } else {
            None
        };
        let r = Recovery {
            receipt,
            accepted,
            prior,
            pin,
            admissions: w.proofs.clone(),
            pending: None,
            continued: None,
            delivery: None,
        };
        let generation = r
            .prior
            .base()
            .installed
            .context("no previous proposer")?
            .generation;
        let lookup = Lookup::start(
            host,
            self.vault.key_logs.get(host),
            self.vault.proposers.get(host),
            Some(generation),
        )?;
        let ask = w.ask(Request::Proposer {
            lookup: lookup.query.request().clone(),
        })?;
        w.lookup = Some(lookup);
        w.recovery = Some(Box::new(r));
        Ok(vec![ask])
    }

    pub(super) fn continue_restart(&mut self, w: &mut Exchange) -> Result<Vec<Out>> {
        let mut r = w.recovery.take().context("missing restart")?;
        let out = r.step(&self.keys, w.bound()?)?;
        w.recovery = Some(r);
        Ok(out)
    }

    pub(super) fn retired_part(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        answer: &Event,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        if w.recovery.as_ref().is_some_and(|r| r.delivery.is_some()) {
            return self.new_handshake(key, w, answer, keys);
        }
        let mut r = w.recovery.take().context("unexpected retired handshake")?;
        let Some((_, PendingProof::Handshake(pending))) = r.pending.take() else {
            anyhow::bail!("unsolicited page");
        };
        let b = w.bound()?;
        let id = key.id();
        let old = r.prior.base();
        let channel = old.channel.clone();
        let occupied = old.occupied.to_vec();
        let prior = old.at.clone();
        let saved = self
            .keys
            .checkpoint(&id)?
            .context("missing saved checkpoint")?;
        let observations: HashMap<_, _> = occupied
            .iter()
            .filter(|p| saved.base().occupied.contains(p))
            .filter_map(|p| self.keys.observation(&id, p.leaf).map(|o| (p.leaf, o)))
            .collect();
        let connection = handshake::Connection {
            room: key,
            device: &self.keys,
            binding: &b.proof.binding,
            keys,
        };
        let mut added = None;
        let Prior::Local(replay) = r.prior else {
            anyhow::bail!("no prior membership")
        };
        r.prior = Prior::Local(Box::new(replay.receive(
            connection,
            pending,
            answer,
            |auth, side, join| {
                if let Some(next) = &side.successor
                    && w.proposer
                        .as_ref()
                        .and_then(|p| p.status_of(next))
                        .is_none()
                {
                    return false;
                }
                if let Content::Remove { backing } = &auth.content {
                    let position = Position {
                        revision: auth.attempt.revision,
                        control_revision: auth.attempt.control_revision,
                        ..prior
                    };
                    let base = Base {
                        channel: &channel,
                        at: &position,
                        occupied: &occupied,
                        previous: None,
                        installed: side.installed.as_ref(),
                    };
                    let mut checks = Checks::new(self, &id, w, &side.rosters);
                    checks.proofs = &r.admissions;
                    if !backing.complete(&position)
                        || !backing.targets.iter().all(|t| {
                            backing
                                .evidence
                                .iter()
                                .find(|e| e.id == t.cause)
                                .is_some_and(|e| {
                                    checks.judge(
                                        &base,
                                        &t.place,
                                        &e.source,
                                        observations.get(&t.place.leaf),
                                    ) == Judgment::Supported
                                })
                        })
                    {
                        return false;
                    }
                }
                if let Some(proof) = join {
                    if proof.scope(&channel, &side.actor).is_none() {
                        return false;
                    }
                    added = Some((side.actor.leaf, proof.clone()));
                }
                true
            },
        )?));
        if let Some((leaf, proof)) = added {
            r.admissions.insert(leaf, proof);
        }
        let current = r.prior.base();
        r.admissions.retain(|leaf, proof| {
            current
                .occupied
                .iter()
                .any(|a| a.leaf == *leaf && proof.scope(current.channel, a).is_some())
        });
        let out = r.step(&self.keys, b)?;
        w.recovery = Some(r);
        Ok(out)
    }

    // Only a join proved on the chain from the reviewer's own checkpoint
    // can supply the place. A grant never supplies an identity or a leaf.
    fn recovered_place(
        &self,
        key: &RoomKey,
        r: &Recovery,
        previous: &Checkpoint,
        claim: &Claim<'_>,
    ) -> Option<Evidence> {
        let base = r.prior.base();
        let id = &base.at.group.room;
        let t = claim.transfer;
        let owner = &t.from.owner;
        let known = self
            .vault
            .channel_rosters
            .get(&hermod_proto::channel_key(&self.room_name(id)))?;
        if !r.prior.complete()
            || r.pin.as_ref() != Some(&known.pin)
            || !known.admins.iter().any(|a| {
                a.level == Level::Owner && a.address == owner.address && a.key == owner.identity
            })
            || !previous
                .base()
                .occupied
                .iter()
                .chain(base.occupied)
                .any(|p| p.account == *owner)
            || &t.authority.channel != base.channel
            || !t.to.at_home(&base.channel.host)
            || self.guest_until(id, &t.to.address).is_some()
        {
            return None;
        }
        let origins = self.rooms_back(id);
        base.occupied
            .iter()
            .filter(|a| a.account == t.to)
            .find_map(|a| {
                let proof = r.admissions.get(&a.leaf)?;
                let admitted = proof.scope(base.channel, a)?;
                let (member, place) = key.invited_member(&base, a, proof, |note| {
                    let ticket = note.ticket.as_ref()?;
                    let accept = note.accept.as_ref()?;
                    let origin = origins
                        .iter()
                        .find(|room| accept.holds(room, &a.account.identity))?;
                    let signer = known.admins.iter().find(|m| {
                        hermod_proto::same_address(&m.address, &ticket.by)
                            && ticket.holds(origin, &m.key)
                    })?;
                    Some((origin.as_str(), signer.key.as_slice().try_into().ok()?))
                })?;
                if place != t.place {
                    return None;
                }
                Some(Evidence::new(
                    member,
                    owner.clone(),
                    place,
                    admitted.attempt.control_revision,
                    None,
                    Grant::Unobserved,
                ))
            })
    }

    pub(super) fn recovered_succession(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        event: &Event,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let mut r = w.recovery.take().context("unexpected succession")?;
        let Some((_, PendingProof::Succession(pending))) = r.pending.take() else {
            anyhow::bail!("unexpected succession response");
        };
        let b = w.bound()?;
        let previous = self
            .keys
            .checkpoint(&key.id())?
            .context("missing saved checkpoint")?;
        let control = pending
            .verify(&self.keys, &b.proof.binding, event, keys, |claim| {
                self.recovered_place(key, &r, &previous, claim)
            })
            .context("incomplete succession evidence")?;
        r.pin = Some(
            control
                .admins_at(None, b.host(), true)
                .context("unverified succession roster")?
                .pin,
        );
        r.continued = Some(control);
        let out = r.step(&self.keys, b)?;
        w.recovery = Some(r);
        Ok(out)
    }

    pub(super) fn restart_headers(
        &mut self,
        w: &mut Exchange,
        headers: Box<RestartHeaders>,
        recipient: Signed<Place>,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let mut r = w.recovery.take().context("unexpected restart proof")?;
        let b = w.bound()?;
        let host = b.host();
        let anchor = r.anchor()?;
        ensure!(
            r.covers(&headers) && anchor.verify(host, &r.accepted.attempt, &headers, keys, now()),
            "invalid restart proof"
        );
        let (origin, state) = keys
            .iter()
            .find_map(|k| {
                let origin = k.origin(host);
                headers
                    .state
                    .open(&k.key)
                    .filter(|s| s.binds(&anchor.previous, &origin, now()))
                    .map(|s| (origin, s))
            })
            .context("untrusted coverage state")?;
        let place = recipient
            .open(&origin.key.key)
            .context("wrong recipient proof")?;
        ensure!(
            place.account == b.proof.binding.challenge.account
                && place.authority == state.authority
                && place.guest_until.is_none_or(|end| now() < end),
            "not entitled to recover"
        );
        ensure!(
            r.continued
                .as_ref()
                .is_none_or(|known| headers.control.as_ref().is_some_and(|control| known
                    .admins_at(None, host, true)
                    .is_some_and(|staff| control
                        .previous
                        .admins_at(Some(&staff.pin), host, true)
                        .is_some()))),
            "contradictory continuation"
        );
        ensure!(
            !matches!(r.pending, Some((_, PendingProof::Handshake(_)))),
            "unfinished replay"
        );
        r.pending = None;
        let mut pages = grants::Delivery::new(headers, recipient, state)?;
        let request = pages.fetch(w)?;
        r.delivery = Some(Box::new(pages));
        w.recovery = Some(r);
        Ok(vec![request])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hermod_proto::{
        binding::{Attempt, Operation},
        control::Issuance,
        keylog::KeyStatus,
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn a_linked_replacement_needs_the_exact_prior_member_signature() {
        let device = Device::open_with_key(None, None).await.unwrap();
        let old = device.fresh_group(&RoomKey::random(), 6).unwrap();
        let domain = String::from("example.org");
        let channel = Channel {
            host: domain.clone(),
            creation: Id::fresh(),
            origin_hash: [1; 32],
        };
        let signing = ed25519_dalek::SigningKey::from_bytes(&[2; 32]);
        let signer = signing.verifying_key().to_bytes();
        let actor = Admission {
            group: old.clone(),
            leaf: 0,
            admitted: 0,
            account: Account {
                address: "ana@example.org".into(),
                incarnation: Id::fresh(),
                identity: [3; 32],
            },
            device: "phone".into(),
            device_key: signer,
            membership_key: [4; 32],
        };
        let attempt = Attempt {
            group: old.clone(),
            base: 0,
            revision: 3,
            control_revision: 2,
            operation: Operation::Create,
            attempt: Id::fresh(),
        };
        let head = Head {
            channel: channel.clone(),
            previous: None,
            attempt: attempt.clone(),
            epoch: 1,
            context: Digest([5; 32]),
            tree: Digest([6; 32]),
            commit: Digest([7; 32]),
            actor,
        };
        let signed = Signed::sign(&head, &signing).unwrap();
        let saved = SavedHead {
            channel: channel.clone(),
            group: old,
            epoch: 1,
            occupied: 1,
            head: signed.digest(),
            signed,
            signer,
            installed: Proposer {
                domain: domain.clone(),
                generation: 1,
                key: [8; 32],
                status: KeyStatus::Active,
                at: 1,
            },
            conflict: None,
            public: None,
        };
        let result = Restarted {
            issuer: Issuance {
                domain,
                generation: 1,
                key: "key".into(),
                at: 2,
            },
            channel,
            previous: saved.head,
            accepted: Digest([9; 32]),
            next: Digest([10; 32]),
            approval: Some(Digest([11; 32])),
            attempt: Attempt {
                group: device.fresh_group(&RoomKey::random(), 7).unwrap(),
                operation: Operation::StartOver,
                ..attempt
            },
        };
        let copy: SavedHead = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(Prior::exact(&copy, &result).is_ok());
        let mut changed = result.clone();
        changed.channel.creation = Id::fresh();
        assert!(Prior::exact(&copy, &changed).is_err());
        changed = result.clone();
        changed.attempt.group.generation += 1;
        assert!(Prior::exact(&copy, &changed).is_err());
        changed = result.clone();
        changed.previous.0[0] ^= 1;
        assert!(Prior::exact(&copy, &changed).is_err());
        let mut broken = copy.clone();
        broken.signer[1] ^= 1;
        assert!(Prior::exact(&broken, &result).is_err());
        let mut other = copy.clone();
        other.signed = Signed::sign(
            &Head {
                tree: Digest([12; 32]),
                ..head
            },
            &signing,
        )
        .unwrap();
        other.head = other.signed.digest();
        let mut pinned = copy;
        pinned.observe(&other);
        assert!(Prior::exact(&pinned, &result).is_err());
        assert_eq!(pinned.head, saved.head);
        assert_eq!(pinned.conflict, Some(other.head));
    }
}
