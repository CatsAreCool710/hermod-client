//! Member-verified checkpoints shared only through the sealed account
//! vault. A fresh phone can confirm the exact head or wait for proof.
//! A host's first snapshot alone cannot authorize a restart.
use super::*;
use hermod_proto::{binding::Operation, record::Digest};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub(in crate::engine) struct SavedHead {
    pub(super) channel: Channel,
    pub(super) group: Group,
    pub(super) epoch: u64,
    // Count from the verified group. This selects which recovery
    // request to send. The frozen tree still proves every target.
    pub(super) occupied: usize,
    pub(super) head: Digest,
    pub(super) signed: Signed<Head>,
    pub(super) signer: [u8; 32],
    pub(super) installed: Proposer,
    pub(super) conflict: Option<Digest>,
    // The account's own first certified public admission. No ticket,
    // private label, list of members, or membership signing key.
    pub(super) public: Option<(Digest, Digest)>,
}

impl SavedHead {
    pub(in crate::engine) fn covered_by_cleanup(
        &self,
        device: &mut Device,
        room: &str,
        token: hermod_proto::binding::Id,
    ) -> Result<bool> {
        device.cleanup_covers(room, token, &self.channel, &self.group)
    }

    pub(super) fn checks(&self, channel: &Channel, at: &Position, head: Digest) -> bool {
        self.conflict.is_none()
            && self.channel == *channel
            && self.group == at.group
            && self.epoch == at.epoch
            && self.head == head
    }

    pub(super) fn observe(&mut self, next: &Self) {
        if self.channel != next.channel || self.group != next.group || self.conflict.is_some() {
            return;
        }
        if self.epoch == next.epoch && self.head != next.head {
            self.conflict = Some(next.head);
            return;
        }
        if self.epoch <= next.epoch {
            let public = self.public.or(next.public);
            self.clone_from(next);
            self.public = public;
        }
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(super) fn save_head(&mut self, id: &str, pin: &Checkpoint) -> (Vec<Out>, bool) {
        let room = &self.rooms[id];
        if !matches!(room.conversation, Target::Channel(_)) {
            return (Vec::new(), true);
        }
        let base = pin.base();
        let (Some((signed, previous)), Some(proposer)) = (base.previous, base.installed) else {
            return (Vec::new(), false);
        };
        let own = pin.own();
        let public = (|| {
            if self.private_room(id) {
                return None;
            }
            let proof = room.group.proofs.get(&own.leaf)?;
            let head = proof.scope(base.channel, own)?;
            let m = &room.group.bound().ok()?.proof.binding.membership;
            if head.attempt.operation != Operation::Join
                || m.cert.address != own.account.address
                || m.identity_key != own.account.identity
                || m.cert.device != own.device
                || m.cert.key != own.device_key
                || !m.valid_for(id, &own.membership_key)
            {
                return None;
            }
            Some((
                proof.head.digest(),
                Digest::of("certified public place", &[&serde_json::to_vec(m).ok()?]),
            ))
        })();
        let next = SavedHead {
            channel: base.channel.clone(),
            group: base.at.group.clone(),
            epoch: base.at.epoch,
            occupied: base.occupied.len(),
            head: signed.digest(),
            signed: signed.clone(),
            signer: previous.actor.device_key,
            installed: proposer.clone(),
            public,
            conflict: None,
        };
        if let Some(saved) = self.vault.group_heads.get(id) {
            if saved.channel != next.channel
                || saved.group != next.group
                || saved.epoch > next.epoch
                || saved.conflict.is_some()
            {
                return (Vec::new(), false);
            }
            if saved.head == next.head && (public.is_none() || saved.public.is_some()) {
                return (Vec::new(), true);
            }
        }
        let room = id.to_owned();
        let label = hermod_proto::channel_key(&self.room_name(id));
        let out = self.note(move |v| {
            if v.channel_rosters.get(&label).is_some_and(|owner| {
                hermod_proto::moderation::first_link(&owner.pin.origin) == next.channel.origin_hash
            }) {
                v.group_heads
                    .entry(room.clone())
                    .and_modify(|p| p.observe(&next))
                    .or_insert_with(|| next.clone());
            }
        });
        (
            out,
            self.vault
                .group_heads
                .get(id)
                .is_some_and(|s| s.checks(base.channel, base.at, signed.digest())),
        )
    }
}
