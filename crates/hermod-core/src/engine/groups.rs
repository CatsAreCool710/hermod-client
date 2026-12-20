//! A separate authenticated exchange for each open group. A server
//! answer is useful only on the connection and room it belongs to.
//! Drafts survive reconnect in the device store. Session proofs,
//! lookups and incomplete transfers do not.

mod anchors;
pub(super) use anchors::SavedHead;
mod contacts;
pub(super) use contacts::Resolving;
mod ownership;
mod recovery;
pub(super) use recovery::{Floor, Service};

/// One held input. The next commit can satisfy a removal, but a new
/// member, changed control head or different group cancels this press.
pub(super) struct Press {
    target: Target,
    scripted: bool,
    position: Position,
    admitted: Vec<Admission>,
    pub(super) started: tokio::time::Instant,
}

/// A press of talk held while the room checks a change to its signed
/// state, such as new rules: the room is secured, but this device holds
/// its output until the check is done ([`Session::wait_for_check`]).
pub(super) struct CheckPress {
    room: String,
    target: Target,
    scripted: bool,
    pub(super) started: tokio::time::Instant,
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(super) fn cancel_press(&mut self) {
        if let Some(press) = self.removal_press.take() {
            self.emit(super::Event::Talking {
                on: false,
                to: Some(press.target),
                scripted: press.scripted,
            });
        }
        if let Some(press) = self.check_press.take() {
            self.emit(super::Event::Talking {
                on: false,
                to: Some(press.target),
                scripted: press.scripted,
            });
        }
    }

    /// Talk was pressed in a secured room that is checking a change to
    /// its signed state. Instead of refusing, the press is held, and the
    /// turn starts once the check is done ([`Session::resume_check_press`]),
    /// or ends on release or after [`super::FLOOR_WAIT`]. `None` when the
    /// room is not in such a check, such as before it was ever secured.
    pub(super) fn wait_for_check(
        &mut self,
        id: &str,
        target: &Target,
        scripted: bool,
    ) -> Option<Vec<Out>> {
        let r = self.rooms.get(id)?;
        if !r.secured
            || !r.opened
            || r.closed
            || r.shut_out
            || !(r.fetching || !r.clean)
            || r.channel.as_ref().is_some_and(|c| c.missing)
            || self.vox_asking
        {
            return None;
        }
        self.check_press = Some(CheckPress {
            room: id.into(),
            target: target.clone(),
            scripted,
            started: tokio::time::Instant::now(),
        });
        if self.wait_announced.insert(id.into()) {
            self.say(format!(
                "Checking a change in {}. Keep holding to talk, or release to cancel.",
                self.room_name(id)
            ));
        }
        Some(Vec::new())
    }

    /// The room finished a check: a press held through it starts its
    /// turn, if it is still wanted.
    pub(super) fn resume_check_press(&mut self, id: &str) -> Vec<Out> {
        let Some(press) = self.check_press.as_ref().filter(|p| p.room == id) else {
            return Vec::new();
        };
        if press.started.elapsed() >= super::FLOOR_WAIT
            || self.talk != super::Talk::Idle
            || !self.rooms.get(id).is_some_and(|r| {
                r.conversation == press.target && !r.closed && !r.shut_out && r.opened
            })
        {
            self.cancel_press();
            return Vec::new();
        }
        if !(self.keys.is_ready(id) && self.room_clean(id)) {
            return Vec::new();
        }
        let press = self.check_press.take().unwrap();
        let out = self.talk_start(press.target, press.scripted);
        // One deadline covers the whole press.
        if self.talk == super::Talk::Requesting {
            self.asked_at = Some(press.started);
        }
        out
    }

    pub(super) fn pause_speech(&mut self, id: &str) -> Vec<Out> {
        let mut out = Vec::new();
        if self.talk_to.as_ref() == Some(&super::Source::Room(id.into())) {
            if let Some(end) = self.interrupt_floor() {
                out.push(end)
            }
            self.own_frames.clear();
            self.cut_off(Some("the room is changing".into()));
        }
        out
    }

    pub(super) fn volunteer(
        &mut self,
        id: &str,
        target: &Target,
        scripted: bool,
    ) -> Option<Vec<Out>> {
        let r = self.rooms.get(id)?;
        let w = &r.group;
        let state = &w.live.as_ref()?.state;
        if !state.held
            || state.proposals.is_empty()
            || self.vox_asking
            || w.expiring()
            || !r.opened
            || r.closed
            || r.shut_out
            || r.fetching
        {
            return None;
        }
        let position = state.position.clone();
        let (admitted, out) = if let Some(draft) = self.keys.draft(id).ok()? {
            // A pending MLS change cannot be loaded as a confirmed
            // checkpoint. Only follow the exact removal we submitted
            // from this connection's last verified membership.
            let (attempt, prior) = w.removing.as_ref()?;
            if attempt != draft.attempt()
                || !position.matches(attempt)
                || state.excluded().any(|t| t.place == *draft.actor())
            {
                return None;
            }
            (prior.clone(), Vec::new())
        } else {
            let pin = self.keys.checkpoint(id).ok()??;
            let base = pin.base();
            if base.at != &position || state.excluded().any(|t| t.place == *pin.own()) {
                return None;
            }
            let out = self.carry_while_held(id, &pin).ok()?;
            (base.occupied.to_vec(), out)
        };
        self.removal_press = Some(Press {
            target: target.clone(),
            scripted,
            position,
            admitted,
            started: tokio::time::Instant::now(),
        });
        if self.wait_announced.insert(id.into()) {
            self.say(format!(
                "Updating membership in {}. Keep holding to talk, or release to cancel.",
                self.room_name(id)
            ));
        }
        Some(out)
    }

    fn carry_while_held(&mut self, id: &str, pin: &Checkpoint) -> Result<Vec<Out>> {
        let mut work = std::mem::take(&mut self.rooms.get_mut(id).context("closed room")?.group);
        let result = self.commit_removals(id, &mut work, pin, None);
        self.rooms.get_mut(id).unwrap().group = work;
        result
    }

    pub(super) fn resume_press(&mut self, id: &str) -> Vec<Out> {
        let Some(press) = self
            .removal_press
            .as_ref()
            .filter(|p| p.position.group.room == id)
        else {
            return Vec::new();
        };
        if let Ok(Some(draft)) = self.keys.draft(id) {
            if !self
                .rooms
                .get(id)
                .and_then(|r| r.group.removing.as_ref())
                .is_some_and(|(a, _)| a == draft.attempt() && press.position.matches(a))
            {
                self.cancel_press();
            }
            return Vec::new();
        }
        let Ok(Some(pin)) = self.keys.checkpoint(id) else {
            self.cancel_press();
            return Vec::new();
        };
        let base = pin.base();
        if press.started.elapsed() >= super::FLOOR_WAIT
            || press.position.group != base.at.group
            || press.position.control_revision != base.at.control_revision
            || !base.occupied.iter().all(|a| press.admitted.contains(a))
            || !self.rooms.get(id).is_some_and(|r| {
                r.conversation == press.target && !r.closed && !r.shut_out && r.opened
            })
            || self.talk != super::Talk::Idle
        {
            self.cancel_press();
            return Vec::new();
        }
        if self.room_clean(id) {
            let press = self.removal_press.take().unwrap();
            let out = self.talk_start(press.target, press.scripted);
            // One deadline covers the entire press. An answer about
            // a removal never buys another floor wait.
            if self.talk == super::Talk::Requesting {
                self.asked_at = Some(press.started);
            }
            return out;
        }
        let w = &self.rooms[id].group;
        if !self.keys.is_waiting(id)
            && !self.rooms[id].fetching
            && w.live
                .as_ref()
                .is_some_and(|l| l.state.held && !l.state.proposals.is_empty())
        {
            if let Ok(out) = self.carry_while_held(id, &pin) {
                return out;
            }
            self.cancel_press();
        }
        Vec::new()
    }
}

use super::{Mic, Out, Session, Speaker, Target, room, unix_now};
use anyhow::{Context, Result, ensure};
use hermod_e2ee::{
    Device, RoomKey,
    membership::Enrollment,
    round::{Base, Checkpoint, Draft, Join, Snapshot},
};
use hermod_proto::{
    RoomRequest, SignedDeviceList,
    binding::{Account, Admission, Challenge, Channel, Group, Id, Proof},
    federation::ServerKey,
    keylog::{Discovery, KnownLog, Proposer, ProposerProof, VerifiedProposer},
    objects::{Assembly, Manifest, Object, Part, Transfer},
    proposed::{Outcome, Position, State, Status},
    record::Signed,
    restart::{AdmissionProof, Head},
    wire::{Adoption, Event, Request},
};
use std::collections::HashMap;

/// Notes the server's clock at login. Group checks compare times the
/// server issued, such as when a challenge or binding expires, so they
/// go by its clock: a device clock a minute or two off must not break
/// encryption setup. The encryption library is told the same
/// measurement for this device. A difference within two seconds counts as
/// none, as the clocks are read in whole seconds: each
/// check of another machine's time allows for the second or two the
/// measurement can be off.
pub(super) fn server_clock_at(server_now: i64) {
    let ahead = server_now.saturating_sub(unix_now() as i64);
    // Both clocks are read in whole seconds: a second or two apart is
    // the measurement, not the clocks.
    let ahead = if ahead.abs() <= 2 { 0 } else { ahead };
    SERVER_AHEAD.store(ahead, std::sync::atomic::Ordering::Relaxed);
}

/// How far the server's clock is ahead of this device's, in seconds, as
/// measured at login. One program runs one engine; the encryption
/// library keeps its own copy per device.
static SERVER_AHEAD: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// The time now by the server's clock.
pub(super) fn now() -> i64 {
    (unix_now() as i64).saturating_add(SERVER_AHEAD.load(std::sync::atomic::Ordering::Relaxed))
}

/// Leeway for the login measurement, which is in whole seconds and
/// includes the network's delay.
const CLOCK_LEEWAY: i64 = 5;

pub(super) fn send(hub: Option<String>, session: Option<Id>, action: Request) -> Out {
    debug_assert_eq!(session.is_some(), action.needs_session());
    room(RoomRequest::Group {
        hub,
        session,
        action: Box::new(action),
    })
}

struct Bound {
    proof: Proof,
    expires: i64,
}

impl Bound {
    fn session(&self) -> Id {
        self.proof.binding.challenge.session
    }
    fn host(&self) -> &str {
        &self.proof.binding.challenge.hub
    }
    fn hub(&self) -> Option<String> {
        let ch = &self.proof.binding.challenge;
        (ch.home != ch.hub).then(|| ch.hub.clone())
    }
    fn ask(&self, action: Request) -> Out {
        send(
            self.hub(),
            action.needs_session().then(|| self.session()),
            action,
        )
    }

    fn submit(&self, device: &Device, draft: &Draft) -> Result<Vec<Out>> {
        let mutation = draft
            .authorize(device, &self.proof)
            .context("different group signer")?;
        let mut out: Vec<_> = draft
            .parts()
            .map(|part| self.ask(Request::Upload { part }))
            .collect();
        out.push(self.ask(Request::Submit { mutation }));
        Ok(out)
    }
}

/// When the current group is unknown the first proof opens only a
/// read session. Bind again with the correct signer before submitting.
enum Signer {
    Existing(Admission),
    Fresh(Group),
    Prior(Adoption),
}

impl Signer {
    fn prove(
        &self,
        device: &mut Device,
        hub: &str,
        challenge: &Challenge,
        list: &SignedDeviceList,
    ) -> Result<(Proof, Option<Enrollment>)> {
        match self {
            Self::Prior(frozen) => Ok((device.adoption_proof(frozen, hub, challenge, list)?, None)),
            Self::Existing(place) => {
                let enrollment = device.retained(place)?;
                Ok((
                    enrollment.proof(device, hub, challenge, list)?,
                    Some(enrollment),
                ))
            }
            Self::Fresh(group) => {
                let enrollment = device.enroll(&challenge.account, group)?;
                Ok((
                    enrollment.proof(device, hub, challenge, list)?,
                    Some(enrollment),
                ))
            }
        }
    }
}

struct Lookup {
    query: Discovery,
    from: Option<KnownLog>,
}

impl Lookup {
    fn start(
        host: &str,
        known: Option<&KnownLog>,
        pin: Option<&Proposer>,
        generation: Option<u64>,
    ) -> Result<Self> {
        let mut query =
            Discovery::begin(host, known, pin, now()).context("invalid saved proposer")?;
        if let Some(generation) = generation {
            query = query
                .inspect(generation)
                .context("invalid proposer generation")?;
        }
        Ok(Self {
            query,
            from: known.cloned(),
        })
    }

    fn check(
        self,
        host: &str,
        keys: &[ServerKey],
        proof: &ProposerProof,
        current: Option<&KnownLog>,
    ) -> Result<VerifiedProposer> {
        let key = keys
            .iter()
            .find(|k| {
                proof
                    .answer
                    .open(&k.key)
                    .is_some_and(|p| p.query == *self.query.request())
            })
            .context("unrecognized key log answer")?;
        let verified = self
            .query
            .verify(proof, &key.origin(host), now())
            .map_err(|problem| anyhow::anyhow!("unverified proposer: {problem:?}"))?;
        // A concurrent directory lookup may have changed the saved head.
        // Require consistency from that newer pin before using this one.
        ensure!(
            current == self.from.as_ref() || current == Some(verified.log()),
            "key log changed during lookup"
        );
        Ok(verified)
    }
}

/// Each answer is checked against the original request and reassembled
/// with the protocol's bounds, digest and expiry checks.
struct Download {
    manifest: Manifest,
    assembly: Assembly,
    index: u8,
}

impl Download {
    fn start(
        manifest: Manifest,
        at: &Position,
        snapshot: Id,
        kind: Object,
        session: Id,
    ) -> Result<Self> {
        ensure!(
            manifest.scope.group == at.group
                && manifest.object == kind
                && manifest.transfer == Transfer::Fetch { snapshot },
            "wrong transfer"
        );
        let assembly = Assembly::new(manifest.clone(), session, now())?;
        Ok(Self {
            manifest,
            assembly,
            index: 0,
        })
    }
    fn request(&self) -> Request {
        Request::Fetch {
            manifest: self.manifest.clone(),
            index: self.index,
        }
    }
    fn put(mut self, session: Id, part: Part) -> Result<Result<Vec<u8>, Self>> {
        ensure!(part.index == self.index, "out of order group transfer");
        self.assembly.put(session, part, now())?;
        self.index += 1;
        if self.index < self.manifest.count {
            Ok(Err(self))
        } else {
            Ok(Ok(self.assembly.finish(now())?))
        }
    }
}

struct Preparation {
    channel: Option<Channel>,
    generation: u64,
    revision: u64,
    control_revision: u64,
    frozen: Option<Adoption>,
}

struct Current {
    // Only after assembly, signature and authority verification. Match
    // the whole manifest, including its snapshot, revision and digest.
    announcement: Option<Manifest>,
    signed: Signed<State>,
    state: State,
    issuer: ServerKey,
}

impl Current {
    fn open(host: &str, keys: &[ServerKey], signed: Signed<State>) -> Option<Self> {
        let (issuer, state) = keys.iter().find_map(|key| {
            let state = signed.open(&key.key)?;
            (key.valid_at(now()) && key.origin(host).issued(&state.issuer, now()))
                .then_some((key.clone(), state))
        })?;
        Some(Self {
            announcement: None,
            signed,
            state,
            issuer,
        })
    }
}

struct View {
    snapshot: Id,
    head: Signed<Head>,
    leaf: u32,
    tree: Manifest,
    sealed: Manifest,
    occupied: Vec<Admission>,
    data: Vec<u8>,
    info: Vec<u8>,
}

impl View {
    fn head(&self, at: &Position, host: &str) -> Result<Head> {
        let signer = self
            .occupied
            .iter()
            .find(|p| p.leaf == self.leaf)
            .context("unknown committer")?;
        let head = self.head.open(&signer.device_key).context("invalid head")?;
        ensure!(
            head.actor == *signer
                && head.channel.host == host
                && head.epoch == at.epoch
                && head.attempt.group == at.group
                && head.attempt.revision <= at.revision
                && head.attempt.control_revision <= at.control_revision
                && self.tree.scope == head.attempt
                && self.sealed.scope == head.attempt,
            "unexpected signed group"
        );
        Ok(head)
    }
}

#[derive(Default)]
pub(super) struct Exchange {
    asking: bool,
    awaiting_list: bool,
    contact_request: Option<(hermod_proto::record::Digest, Request)>,
    pair: Option<hermod_proto::contact::Pair>,
    contact_ok: bool,
    waiting_for_start: bool,
    following: Option<Channel>,
    recovery: Option<Box<recovery::Recovery>>,
    starting: Option<Box<recovery::Starting>>,
    invitation: Option<Box<recovery::Inquiry>>,
    pub(super) closed_notice: bool,
    pub(super) conflicting_head: bool,
    signer: Option<Signer>,
    bound: Option<Bound>,
    enrollment: Option<Enrollment>,
    lookup: Option<Lookup>,
    proposer: Option<VerifiedProposer>,
    preparation: Option<Preparation>,
    live: Option<Current>,
    view: Option<View>,
    download: Option<Download>,
    proofs: HashMap<u32, AdmissionProof>,
    reported: HashMap<u32, std::time::Instant>,
    rules_pending: bool,
    cutover: Vec<hermod_proto::binding::CutoverMember>,
    resolved: Vec<Account>,
    rosters: Vec<hermod_proto::moderation::SignedRoster>,
    nomination: Option<Nominated>,
    // The pre-commit audience, only until this attempt settles or the
    // connection ends. Never reconstruct it from a pending MLS group.
    removing: Option<(hermod_proto::binding::Attempt, Vec<Admission>)>,
    replaying: Option<Replaying>,
    moved: Option<Box<hermod_proto::wire::MoveReplay>>,
    routing: Option<ownership::Routing>,
    listing: Option<ownership::Listing>,
    checking: Option<ownership::Checking>,
    decision: Option<ownership::Decision>,
    owner_receipt: Option<(hermod_proto::record::Digest, &'static str)>,
}

impl Exchange {
    fn bound(&self) -> Result<&Bound> {
        self.bound
            .as_ref()
            .filter(|b| b.expires > now())
            .context("room binding expired")
    }
    fn ask(&self, request: Request) -> Result<Out> {
        Ok(self.bound()?.ask(request))
    }
    fn at(&self) -> Result<&Position> {
        Ok(&self
            .live
            .as_ref()
            .context("missing signed state")?
            .state
            .position)
    }
    fn bind(&mut self, hub: Option<String>, id: &str, signer: Signer) -> Out {
        self.asking = true;
        self.bound = None;
        self.signer = Some(signer);
        self.enrollment = None;
        send(hub, None, Request::Challenge { room: id.into() })
    }
    pub(super) fn start(
        &mut self,
        device: &mut Device,
        key: &RoomKey,
        hub: Option<String>,
    ) -> Result<Out> {
        let id = key.id();
        device.hold_output(&id);
        let signer = if let Some(draft) = device.draft(&id)? {
            Signer::Existing(draft.actor().clone())
        } else if let Some(pin) = device.checkpoint(&id)? {
            Signer::Existing(pin.own().clone())
        } else {
            Signer::Fresh(device.fresh_group(key, 1)?)
        };
        // Renew the binding against the same predecessor. Ordinary
        // State requires an open room, which has already retired.
        let closed_notice = self.closed_notice || self.recovery.is_some();
        *self = Self {
            closed_notice,
            ..Self::default()
        };
        Ok(self.bind(hub, &id, signer))
    }

    fn challenge(
        &mut self,
        device: &mut Device,
        hub: &str,
        home: &str,
        ch: &Challenge,
        list: &SignedDeviceList,
    ) -> Result<Out> {
        ensure!(self.asking, "group challenge not asked for");
        ensure!(
            hub == ch.hub && home == ch.home,
            "group challenge for other servers"
        );
        ensure!(
            ch.account.address == device.address(),
            "group challenge for another account"
        );
        let left = ch.expires - now();
        ensure!(
            left > 0 && left <= hermod_proto::binding::CHALLENGE_SECONDS + CLOCK_LEEWAY,
            "group challenge expiry {left} s away by the server's clock"
        );
        let signer = self.signer.as_ref().context("no pending authentication")?;
        let (proof, enrollment) = signer.prove(device, hub, ch, list)?;
        self.asking = false;
        self.enrollment = enrollment;
        let pending = Bound { proof, expires: 0 };
        let out = pending.ask(Request::Bind {
            proof: Box::new(pending.proof.clone()),
        });
        self.bound = Some(pending);
        Ok(out)
    }

    fn confirmed(&mut self, device: &mut Device, session: Id, expires: i64) -> Result<Vec<Out>> {
        let bound = self.bound.as_mut().context("no pending proof")?;
        let ch = &bound.proof.binding.challenge;
        ensure!(
            bound.expires == 0 && ch.session == session && ch.expires == expires && now() < expires,
            "stale room proof"
        );
        bound.expires = expires;
        if let Some(draft) = device
            .draft(&ch.room)?
            .filter(|d| d.attempt().operation != hermod_proto::binding::Operation::StartOver)
        {
            return Ok(vec![bound.ask(Request::Status {
                attempt: draft.attempt().clone(),
                submission: draft.submission(),
            })]);
        }
        Ok(vec![bound.ask(Request::State {
            room: ch.room.clone(),
        })])
    }

    fn settle(&mut self, device: &mut Device, id: &str, status: &Status) -> Result<Vec<Out>> {
        let Some(draft) = device.draft(id)? else {
            return Ok(Vec::new());
        };
        if !status.answers(draft.attempt(), draft.submission()) {
            return Ok(Vec::new());
        }
        match status.outcome {
            Outcome::Pending => return Ok(Vec::new()),
            Outcome::Unknown => return self.bound()?.submit(device, &draft),
            _ => {}
        }
        ensure!(device.settle(status)?, "need proof of the accepted change");
        self.removing = None;
        self.view = None;
        self.live = None;
        self.proofs.clear();
        self.download = None;
        self.preparation = None;
        Ok(vec![self.ask(Request::State { room: id.into() })?])
    }

    fn discover(&mut self, known: Option<&KnownLog>, pin: Option<&Proposer>) -> Result<Out> {
        let host = self.bound()?.host();
        let generation = self
            .live
            .as_ref()
            .map(|s| s.state.generation)
            .or_else(|| self.starting.as_ref().map(|s| s.installed()));
        let lookup = Lookup::start(host, known, pin, generation)?;
        let out = self.ask(Request::Proposer {
            lookup: lookup.query.request().clone(),
        })?;
        self.lookup = Some(lookup);
        self.proposer = None;
        Ok(out)
    }

    fn prepare(
        &mut self,
        device: &mut Device,
        key: &RoomKey,
        p: Preparation,
    ) -> Result<Option<Out>> {
        let bound = self.bound()?;
        let id = key.id();
        ensure!(
            p.generation > 0 && p.channel.as_ref().is_none_or(|c| c.host == bound.host()),
            "unexpected host"
        );
        if let Some(channel) = &p.channel {
            device.check_creation(channel, p.generation)?;
        }
        let signer = if let Some(frozen) = &p.frozen {
            ensure!(
                frozen.room == id && frozen.generation == p.generation,
                "different frozen group"
            );
            if bound.proof.binding.opening.is_none() {
                return Ok(Some(self.bind(
                    bound.hub(),
                    &id,
                    Signer::Prior(frozen.clone()),
                )));
            }
            ensure!(
                bound
                    .proof
                    .binding
                    .opening
                    .as_ref()
                    .is_some_and(|o| o.matches(frozen))
                    && frozen.opened.is_some(),
                "unverified opening"
            );
            self.cutover = device.adoption_members(frozen)?;
            self.resolved.clear();
            None
        } else {
            if let Some(previous) = device.checkpoint(&id)? {
                ensure!(
                    previous.base().at.group.generation < p.generation,
                    "host forgot an accepted group"
                );
            }
            match &self.signer {
                Some(Signer::Fresh(g)) if g.generation == p.generation => None,
                _ => Some(Signer::Fresh(device.fresh_group(key, p.generation)?)),
            }
        };
        if let Some(signer) = signer {
            return Ok(Some(self.bind(self.bound()?.hub(), &id, signer)));
        }
        self.live = None;
        self.preparation = Some(p);
        self.next_cutover()
    }
    fn next_cutover(&self) -> Result<Option<Out>> {
        self.cutover
            .last()
            .map(|member| {
                self.ask(Request::CutoverMember {
                    member: Box::new(member.clone()),
                })
            })
            .transpose()
    }
    fn resolved(
        &mut self,
        request: hermod_proto::record::Digest,
        account: Account,
    ) -> Result<Option<Out>> {
        let prior = self.cutover.last().context("unsolicited credential")?;
        ensure!(
            prior.reference() == request && prior.matches(&account),
            "wrong prior account"
        );
        self.cutover.pop();
        self.resolved.push(account);
        self.next_cutover()
    }
}

impl Exchange {
    fn propose(&self, device: &mut Device, key: &RoomKey, channel: &Channel) -> Result<Vec<Out>> {
        let p = self.preparation.as_ref().context("no preparation")?;
        let proposer = self
            .proposer
            .as_ref()
            .and_then(VerifiedProposer::active)
            .context("no current proposer")?;
        let draft = match &p.frozen {
            Some(frozen) => {
                let old = device.candidate(frozen, |member| {
                    self.resolved
                        .iter()
                        .find(|a| {
                            a.address == member.address
                                && a.identity.as_slice() == member.identity_key
                        })
                        .cloned()
                })?;
                let at = Position {
                    group: old.actor.group.clone(),
                    epoch: old.epoch,
                    revision: p.revision,
                    control_revision: p.control_revision,
                };
                let base = Base {
                    channel,
                    at: &at,
                    occupied: &old.occupied,
                    installed: None,
                    previous: None,
                };
                device.adopt(key, frozen, &base, &old.actor, proposer)?
            }
            None => {
                let Some(Signer::Fresh(group)) = self.signer.as_ref() else {
                    anyhow::bail!("missing creation signer")
                };
                ensure!(
                    group.generation == p.generation && group.room == key.id(),
                    "different creation"
                );
                let enrollment = self.enrollment.as_ref().context("missing enrollment")?;
                let at = Position {
                    group: group.clone(),
                    epoch: 0,
                    revision: p.revision,
                    control_revision: p.control_revision,
                };
                let own = [enrollment.admission(0, Some(0))?];
                let base = Base {
                    channel,
                    at: &at,
                    occupied: &own,
                    installed: Some(proposer),
                    previous: None,
                };
                device.start_group(key, &base, enrollment)?
            }
        };
        self.bound()?.submit(device, &draft)
    }

    fn state(
        &mut self,
        device: &mut Device,
        key: &RoomKey,
        current: Current,
    ) -> Result<Option<Out>> {
        let at = &current.state.position;
        let id = key.id();
        ensure!(
            at.group.room == id && at.group.valid() && at.epoch > 0,
            "invalid room state"
        );
        if let Some(pin) = device.checkpoint(&id)? {
            let prior = pin.base();
            ensure!(
                prior.at.group == at.group
                    && prior.at.epoch <= at.epoch
                    && prior.at.revision <= at.revision
                    && prior.at.control_revision <= at.control_revision,
                "unexpected group rollback or restart"
            );
            if prior.at.epoch == at.epoch {
                ensure!(
                    current.state.matches_roster(prior.occupied),
                    "wrong group roster"
                );
            }
        } else if !matches!(&self.signer, Some(Signer::Fresh(g)) if g == &at.group)
            && !matches!(&self.signer, Some(Signer::Existing(a)) if a.group == at.group)
        {
            let signer = Signer::Fresh(at.group.clone());
            return Ok(Some(self.bind(self.bound()?.hub(), &id, signer)));
        }
        self.preparation = None;
        self.view = None;
        self.download = None;
        // Replay judges removals against the *prior* authenticated
        // admissions. Forget a proof only once its leaf changes.
        if let Some(pin) = device.checkpoint(&id)? {
            self.retain_proofs(&pin);
        } else {
            self.proofs.clear();
        }
        self.reported.clear();
        self.live = Some(current);
        Ok(None)
    }

    fn snapshot(
        &mut self,
        at: Position,
        snapshot: Id,
        tree: Manifest,
        sealed: Manifest,
        head: Signed<Head>,
        leaf: u32,
    ) -> Result<Out> {
        ensure!(
            &at == self.at()?
                && tree.valid()
                && sealed.valid()
                && tree.object == Object::PublicTree
                && sealed.object == Object::SealedInfo
                && tree.scope.group == at.group
                && sealed.scope == tree.scope
                && tree.transfer == (Transfer::Fetch { snapshot })
                && sealed.transfer == tree.transfer,
            "different group snapshot"
        );
        self.view = Some(View {
            snapshot,
            head,
            leaf,
            tree,
            sealed,
            occupied: Vec::new(),
            data: Vec::new(),
            info: Vec::new(),
        });
        self.ask(Request::Admissions {
            position: at,
            snapshot,
            after: None,
        })
    }

    fn read(&mut self, manifest: Manifest, object: Object) -> Result<Out> {
        let (position, snapshot) = self.replay_window()?;
        let download = Download::start(
            manifest,
            position,
            snapshot,
            object,
            self.bound()?.session(),
        )?;
        let out = self.ask(download.request())?;
        self.download = Some(download);
        Ok(out)
    }

    fn admissions(&mut self, page: hermod_proto::wire::Admissions) -> Result<bool> {
        let position = self.at()?.clone();
        let view = self.view.as_mut().context("missing group snapshot")?;
        let after = view.occupied.last().map(|p| p.leaf);
        ensure!(
            page.answers(&position, view.snapshot, after),
            "different admission page"
        );
        view.occupied.extend(page.places);
        // Every leaf contains at least its membership public key.
        ensure!(
            view.occupied.len() <= view.tree.length as usize / 32,
            "impossible leaf count"
        );
        if page.more {
            return Ok(false);
        }
        ensure!(
            self.live
                .as_ref()
                .unwrap()
                .state
                .matches_roster(&view.occupied),
            "inconsistent group"
        );
        Ok(true)
    }

    fn join(
        &self,
        device: &mut Device,
        key: &RoomKey,
        note: &hermod_proto::JoinNote,
    ) -> Result<Vec<Out>> {
        let bound = self.bound()?;
        let view = self.view.as_ref().context("missing group snapshot")?;
        let current = self.live.as_ref().context("missing state")?;
        let at = &current.state.position;
        let head = view.head(at, bound.host())?;
        let installed = self
            .proposer
            .as_ref()
            .and_then(VerifiedProposer::active)
            .context("no current proposer")?;
        let base = Base {
            channel: &head.channel,
            at,
            occupied: &view.occupied,
            installed: Some(installed),
            previous: Some((&view.head, &head)),
        };
        let origin = current.issuer.origin(bound.host());
        let enrollment = self.enrollment.as_ref().context("missing membership key")?;
        ensure!(
            hermod_proto::RoomKind::Private.matches(&key.auth_key(), &key.id())
                || (note.ticket.is_none() && note.accept.is_none()),
            "private invitation outside its room"
        );
        let join = Join {
            snapshot: Snapshot {
                tree: &view.data,
                info: &view.info,
            },
            note: &note.to_bytes(),
            origin: &origin,
            state: &current.signed,
        };
        let draft = device.join_group(key, &base, enrollment, join)?;
        bound.submit(device, &draft)
    }

    fn retain_proofs(&mut self, pin: &Checkpoint) {
        let base = pin.base();
        self.proofs.retain(|leaf, proof| {
            base.occupied
                .iter()
                .any(|p| p.leaf == *leaf && proof.scope(base.channel, p).is_some())
        });
    }

    fn next_admission(&self, pin: &Checkpoint) -> Result<Option<Out>> {
        let position = self.at()?;
        let view = self.view.as_ref().context("missing current snapshot")?;
        let head = view.head(position, self.bound()?.host())?;
        let base = pin.base();
        ensure!(
            base.previous == Some((&view.head, &head)) && base.occupied == view.occupied,
            "different local group"
        );
        base.occupied
            .iter()
            .find(|p| p.admitted.is_some_and(|a| a > 0) && !self.proofs.contains_key(&p.leaf))
            .map(|p| {
                self.ask(Request::AdmissionProof {
                    position: position.clone(),
                    snapshot: view.snapshot,
                    leaf: p.leaf,
                })
            })
            .transpose()
    }

    fn proof(
        &mut self,
        device: &mut Device,
        key: &RoomKey,
        pin: &Checkpoint,
        bytes: &[u8],
    ) -> Result<()> {
        let proof: AdmissionProof = serde_json::from_slice(bytes)?;
        let base = pin.base();
        let leaf = base
            .occupied
            .iter()
            .find(|p| p.admitted.is_some_and(|a| a > 0) && !self.proofs.contains_key(&p.leaf))
            .context("unexpected admission")?;
        let note = hermod_proto::JoinNote::from_bytes(&key.admission_note(&base, leaf, &proof)?);
        ensure!(
            hermod_proto::RoomKind::Private.matches(&key.auth_key(), &key.id())
                || (note.ticket.is_none() && note.accept.is_none()),
            "private invitation in a public group"
        );
        device.keep_admission(key, leaf, &proof)?;
        self.proofs.insert(leaf.leaf, proof);
        Ok(())
    }
}

impl Exchange {
    pub(super) fn held(&self) -> bool {
        self.live.as_ref().is_some_and(|l| l.state.held)
    }

    pub(super) fn refresh_rules(&mut self, id: &str) -> Option<Out> {
        self.live.as_ref()?;
        let request = self.ask(Request::State { room: id.into() }).ok()?;
        self.rules_pending = true;
        Some(request)
    }

    pub(super) fn competing_start(&self) -> Option<Out> {
        self.starting.as_ref()?.follow(self.bound().ok()?)
    }

    pub(super) fn current_for_review(&self, at: &Position) -> bool {
        self.bound().is_ok()
            && !self.rules_pending
            && !self.conflicting_head
            && self.at().is_ok_and(|position| position == at)
    }

    pub(super) fn fetch_move(&self, id: &str) -> Option<Out> {
        if self.moved.is_some() || self.expiring() {
            return None;
        }
        self.ask(Request::State { room: id.into() }).ok()
    }

    /// Before admission the host does not push state to us. A concurrent
    /// join can invalidate a snapshot between any two pages. Re-read the
    /// signed position on the existing binding. Only a different verified
    /// state can replace the snapshot we are already fetching.
    pub(super) fn refresh_join(&self, id: &str) -> Option<Out> {
        if !matches!(self.signer, Some(Signer::Fresh(_)))
            || self.live.is_none()
            || self.lookup.is_some()
            || self.proposer.is_none()
            || self.recovery.is_some()
            || self.starting.is_some()
        {
            return None;
        }
        self.ask(Request::State { room: id.into() }).ok()
    }

    pub(super) fn waiting_state(&self, id: &str, device: &mut Device) -> Option<Out> {
        if self.expiring() {
            return None;
        }
        if let Some(s) = &self.starting {
            return s.poll(self.bound().ok()?, device);
        }
        if let Some(r) = self.recovery.as_ref() {
            return r.poll(self.bound().ok()?);
        }
        // A removed device is no longer in the publication audience.
        // Ask on the existing authenticated session. The host still
        // checks current access and the usual return bound applies.
        if !self.waiting_for_start && !self.held() {
            return None;
        }
        if let Some(draft) = device.draft(id).ok()? {
            return self
                .ask(Request::Status {
                    attempt: draft.attempt().clone(),
                    submission: draft.submission(),
                })
                .ok();
        }
        self.ask(Request::State { room: id.into() }).ok()
    }

    pub(super) fn expiring(&self) -> bool {
        self.bound
            .as_ref()
            .is_some_and(|b| b.expires > 0 && b.expires <= now() + 10)
    }

    fn request_snapshot(&self) -> Result<Out> {
        self.ask(Request::Snapshot {
            position: self.at()?.clone(),
        })
    }
    fn list(&self) -> Result<Out> {
        let view = self.view.as_ref().context("missing snapshot")?;
        self.ask(Request::Admissions {
            position: self.at()?.clone(),
            snapshot: view.snapshot,
            after: view.occupied.last().map(|p| p.leaf),
        })
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    fn event_room(&self, host: &str, event: &Event) -> Option<String> {
        let find = |test: &dyn Fn(&Exchange) -> bool| {
            self.rooms
                .iter()
                .find(|(_, r)| r.hub.as_deref().unwrap_or(&self.domain) == host && test(&r.group))
                .map(|(id, _)| id.clone())
        };
        if let Some(id) = find(&|w| w.starting.as_ref().is_some_and(|s| s.answers(event))) {
            return Some(id);
        }
        Some(match event {
            Event::RestartState { state, .. } => {
                self.keys_of(host)?
                    .iter()
                    .find_map(|k| state.open(&k.key))?
                    .position
                    .group
                    .room
            }
            Event::ContactConfirmed { confirmed } => {
                return find(&|w| w.confirms(confirmed.agreement.invitation.digest()));
            }
            Event::Challenge { challenge } => challenge.room.clone(),
            Event::Bound { session, .. } => {
                return find(&|w| w.bound.as_ref().is_some_and(|b| b.session() == *session));
            }
            Event::Preparation { room, .. } => room.clone(),
            Event::CutoverAccount { request, .. } => {
                return find(&|w| w.cutover.last().is_some_and(|c| c.reference() == *request));
            }
            Event::State { state } => {
                self.keys_of(host)?
                    .iter()
                    .find_map(|k| state.open(&k.key))?
                    .position
                    .group
                    .room
            }
            Event::Proposer { proof } => {
                let q = self
                    .keys_of(host)?
                    .iter()
                    .find_map(|k| proof.answer.open(&k.key))?
                    .query;
                return find(&|w| w.lookup.as_ref().is_some_and(|l| *l.query.request() == q));
            }
            Event::Restarted { receipt } => {
                let channel = self
                    .keys_of(host)?
                    .iter()
                    .find_map(|k| receipt.open(&k.key))?
                    .channel;
                return find(&|w| {
                    w.following.as_ref() == Some(&channel)
                        || w.starting.as_ref().is_some_and(|s| s.channel() == &channel)
                });
            }
            Event::RestartInvitation { delivery, .. } => {
                let q = self
                    .keys_of(host)?
                    .iter()
                    .find_map(|k| delivery.open(&k.key))?
                    .request;
                return find(&|w| w.invitation.as_ref().is_some_and(|i| i.digest() == q));
            }
            Event::RetiredHandshake { delivery, .. } => {
                let request = self
                    .keys_of(host)?
                    .iter()
                    .find_map(|k| delivery.open(&k.key))?
                    .request;
                return find(&|w| {
                    w.recovery
                        .as_ref()
                        .is_some_and(|r| r.answers(request, false))
                });
            }
            Event::Succession { delivery, .. } => {
                let request = self
                    .keys_of(host)?
                    .iter()
                    .find_map(|k| delivery.open(&k.key))?
                    .request;
                return find(&|w| {
                    w.recovery
                        .as_ref()
                        .is_some_and(|r| r.answers(request, true))
                });
            }
            Event::RestartProof { headers, .. } => {
                return find(&|w| w.recovery.as_ref().is_some_and(|r| r.covers(headers)));
            }
            Event::Nominated { nomination } => nomination.position.group.room.clone(),
            Event::Snapshot { position, .. }
            | Event::RefreshInfo { position, .. }
            | Event::WaitingForOwner { position, .. } => position.group.room.clone(),
            Event::Admissions { page } => page.position.group.room.clone(),
            Event::Status { status } => status.attempt.group.room.clone(),
            Event::Evidence { manifest } => manifest.scope.group.room.clone(),
            Event::Part { part } if part.manifest.object == Object::RestartEvidence => {
                return find(&|w| {
                    w.download
                        .as_ref()
                        .is_some_and(|d| d.manifest == part.manifest && d.index == part.index)
                });
            }
            Event::RestartKeyRequested {
                request, recipient, ..
            } => request.open(&recipient.key)?.group.room,
            Event::RestartKeyGranted { grant } => {
                let by = grant.grant_locator()?;
                let request = grant.open(&by.device_key)?.request;
                return find(&|w| w.recovery.as_ref().is_some_and(|r| r.requested(request)));
            }
            Event::Part { part } => part.manifest.scope.group.room.clone(),
            Event::Commit { record, .. } => record.commit.attempt.group.room.clone(),
            Event::MoveReplay { window } => window.position.group.room.clone(),
            Event::ReplayEnd { snapshot, .. } => {
                return find(&|w| w.replay_window().is_ok_and(|(_, s)| s == *snapshot));
            }
            Event::Ownership { view } => {
                return find(&|w| {
                    w.decision
                        .as_ref()
                        .is_some_and(|d| d.channel == view.head.channel)
                });
            }
            Event::CaseRoute { request, .. } => {
                return find(&|w| w.routing.as_ref().is_some_and(|r| r.request == *request));
            }
            Event::LeaveInfo { page } => page.observed.position.group.room.clone(),
            _ => return None,
        })
    }
    pub(super) fn listed_bindings(&mut self) -> Vec<Out> {
        if !self
            .device_list
            .as_ref()
            .is_some_and(|l| l.has(self.keys.id(), &self.keys.device_key()))
        {
            return Vec::new();
        }
        let Some(list) = self.own_list.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut changed = Vec::new();
        for (id, r) in &mut self.rooms {
            if r.closed || r.shut_out {
                continue;
            }
            if r.group.asking && std::mem::take(&mut r.group.awaiting_list) {
                out.push(send(
                    r.hub.clone(),
                    None,
                    Request::Challenge { room: id.clone() },
                ));
            } else if r
                .group
                .bound
                .as_ref()
                .is_some_and(|b| !b.proof.binding.current(list))
            {
                // A newly linked sibling supersedes the session even
                // when this device and its occupied leaf did not change.
                r.fetching = false;
                r.clean = false;
                self.keys.hold_output(id);
                changed.push(id.clone());
            }
        }
        for id in changed {
            out.extend(self.pause_speech(&id));
            if matches!(self.rooms[&id].conversation, Target::Contact(_)) {
                out.extend(self.contact_start(&id));
            } else {
                out.extend(self.fetch(&id));
            }
        }
        out
    }

    pub(super) fn group_event(&mut self, hub: Option<String>, event: Event) -> Vec<Out> {
        let host = hub.as_ref().unwrap_or(&self.domain);
        if let Event::ContactIdentity { account } = &event {
            return self.contact_identity(&host.clone(), account);
        }
        if let Event::Received { request } = event
            && self.event_room(host, &event).is_none()
        {
            if let Some((_, msg)) = self.rooms.values_mut().find_map(|r| {
                let w = &mut r.group;
                if w.bound.as_ref()?.host() != host || w.owner_receipt.as_ref()?.0 != request {
                    return None;
                }
                w.owner_receipt.take()
            }) {
                self.say(msg);
                return Vec::new();
            }
            if let Err(e) = self.keys.departure_delivered(host, request) {
                tracing::warn!(error = %format!("{e:#}"), "could not save a departure's answer");
                self.say("Could not save the answer to a departure. This device will try again.");
            }
            return Vec::new();
        }
        let Some(id) = self.event_room(host, &event) else {
            return Vec::new();
        };
        let Some(room) = self.rooms.get_mut(&id).filter(|r| {
            r.hub == hub
                && (r.opened
                    || r.group.closed_notice
                    || (r.fetching && matches!(r.conversation, Target::Contact(_))))
                && !r.closed
        }) else {
            return Vec::new();
        };
        let host = host.clone();
        let key = room.key.clone();
        let mut work = std::mem::take(&mut room.group);
        let answer = self.group_answer(&host, &key, &mut work, event);
        // A confirmed leave removes the local room synchronously. Send
        // the already signed departure and vault save even in that case.
        let Some(room) = self.rooms.get_mut(&id) else {
            return answer.map(|(out, _)| out).unwrap_or_default();
        };
        // A verified public restart may have rebound the same room.
        if !room.group.asking {
            room.group = work;
        }
        match answer {
            Err(error) => {
                // Logged in full: it says why, where the message cannot.
                tracing::warn!(error = %format!("{error:#}"), "an encryption update was not verified");
                room.clean = false;
                self.keys.hold_output(&id);
                self.group_failed(&id, "waiting for a verified update");
                Vec::new()
            }
            Ok((mut out, ready)) => {
                if room.group.conflicting_head {
                    out.extend(self.mark_epoch(&id, None, false));
                    return out;
                }
                if ready {
                    room.fetching = false;
                    self.unanswered.remove(&id);
                    self.show_offers(&id);
                    out.extend(self.watch_room(&id));
                    out.extend(self.joins_judged(&id, None));
                    out.extend(self.tidy(&id));
                    out.extend(self.checked_control(&id));
                }
                out
            }
        }
    }

    fn group_answer(
        &mut self,
        host: &str,
        key: &RoomKey,
        work: &mut Exchange,
        event: Event,
    ) -> Result<(Vec<Out>, bool)> {
        let id = key.id();
        let mut out = Vec::new();
        let keys = self.keys_of(host).unwrap_or_default().to_vec();

        if work.starting.as_ref().is_some_and(|s| {
            s.answers(&event)
                || matches!(
                    event,
                    Event::WaitingForOwner { .. } | Event::Restarted { .. }
                )
        }) {
            return Ok((self.start_answer(key, work, event, &keys)?, false));
        }
        // A rules refresh can reopen the room while broadcasts from
        // the previous binding are still in flight. Never install a live
        // head until we can fetch its proofs. Otherwise the same head
        // after confirmation looks like a duplicate and stalls replay.
        // Confirmation asks for the current state or settles our draft.
        if (work.asking || work.bound.as_ref().is_some_and(|b| b.expires == 0))
            && matches!(
                &event,
                Event::State { .. } | Event::Evidence { .. } | Event::Nominated { .. }
            )
        {
            return Ok((out, false));
        }
        match event {
            Event::RestartState { state, place } => {
                out.push(self.frozen_view(work, state, place, &keys)?)
            }
            Event::Challenge { challenge } => {
                if !work.asking {
                    return Ok((out, false));
                }
                let Some(list) = self.own_list.as_ref().filter(|s| {
                    s.open(&challenge.account.identity).is_some_and(|l| {
                        l.address == self.address && l.has(self.keys.id(), &self.keys.device_key())
                    })
                }) else {
                    // Linking and list publication can finish after
                    // the first challenge. Never sign with a stale list.
                    work.awaiting_list = true;
                    return Ok((out, false));
                };
                work.awaiting_list = false;
                out.push(work.challenge(&mut self.keys, host, &self.domain, &challenge, list)?);
            }
            Event::Ownership { view } => out.push(self.owner_view(&id, work, &view)?),
            Event::LeaveInfo { page } => out.extend(self.listed(&id, work, *page)?),
            Event::CaseRoute { request, route } => out.push(work.routed(request, route)?),
            Event::Bound { session, expires } => {
                let normal = work.confirmed(&mut self.keys, session, expires)?;
                if matches!(self.rooms[&id].conversation, Target::Contact(_)) {
                    out.extend(self.contact_bound(&id, work, normal)?);
                } else if work.closed_notice && self.keys.draft(&id)?.is_none() {
                    out.push(self.restart_lookup(&id, work)?);
                } else {
                    out.extend(normal)
                }
            }
            Event::ContactConfirmed { confirmed } => {
                out.extend(self.confirmed_contact(&id, work, &confirmed, &keys)?);
                let ready =
                    self.rooms[&id].opened && !self.rooms[&id].fetching && work.live.is_some();
                return Ok((out, ready));
            }
            Event::Restarted { receipt } => out.extend(self.restarted(key, work, receipt, &keys)?),
            Event::RestartInvitation { .. } => {
                out.extend(self.invitation_answer(key, work, &event, &keys)?)
            }
            Event::RetiredHandshake { .. } => {
                out.extend(self.retired_part(key, work, &event, &keys)?)
            }
            Event::Succession { .. } => {
                out.extend(self.recovered_succession(key, work, &event, &keys)?)
            }
            Event::RestartKeyRequested {
                request,
                recipient,
                place,
            } => out.extend(self.answer_grant(key, work, &request, &recipient, &place, &keys)),
            Event::RestartKeyGranted { grant } => {
                out.extend(self.restart_granted(key, work, grant, &keys)?)
            }
            Event::RestartProof { headers, recipient } => {
                out.extend(self.restart_headers(work, headers, recipient, &keys)?)
            }
            Event::Preparation {
                room: _,
                generation,
                revision,
                control_revision,
                channel,
                frozen,
            } => {
                if channel.is_none()
                    && matches!(self.rooms[&id].conversation, Target::Channel(_))
                    && self.keys.checkpoint(&id)?.is_some()
                {
                    out.push(self.restart_lookup(&id, work)?);
                    return Ok((out, false));
                }
                ensure!(
                    matches!(self.rooms[&id].conversation, Target::Channel(_)) == channel.is_some(),
                    "wrong room kind"
                );
                if let (Target::Channel(name), Some(expected), None) = (
                    &self.rooms[&id].conversation,
                    channel.as_ref(),
                    frozen.as_ref(),
                ) && !self.private_room(&id)
                    && self.my_level(name) != Some(hermod_proto::moderation::Level::Owner)
                    && !self
                        .keys
                        .checkpoint(&id)?
                        .is_some_and(|p| p.base().channel == expected)
                {
                    // The first leaf has no ordinary self-join. Visitors
                    // wait for a creator with an existing place.
                    if !work.waiting_for_start {
                        work.waiting_for_start = true;
                        self.changes_check =
                            Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
                        if self.wait_announced.insert(id.clone()) {
                            self.say(format!("{name} is waiting for an Owner or a current member to start encryption."));
                        }
                    }
                    return Ok((out, false));
                }
                work.waiting_for_start = false;
                ensure!(
                    !self.vault.room_floors.contains_key(&id),
                    "missing accepted restart"
                );
                let p = Preparation {
                    channel,
                    generation,
                    revision,
                    control_revision,
                    frozen,
                };
                match work.prepare(&mut self.keys, key, p)? {
                    Some(next) => out.push(next),
                    None => out.push(work.discover(
                        self.vault.key_logs.get(host),
                        self.vault.proposers.get(host),
                    )?),
                }
            }
            Event::CutoverAccount { request, account } => match work.resolved(request, account)? {
                Some(next) => out.push(next),
                None => out.push(work.discover(
                    self.vault.key_logs.get(host),
                    self.vault.proposers.get(host),
                )?),
            },
            Event::MoveReplay { window } => {
                let notice = self.rooms[&id]
                    .moved
                    .as_ref()
                    .filter(|m| m.checked)
                    .context("unverified move")?;
                let pin = self
                    .keys
                    .checkpoint(&id)?
                    .context("no member before the move")?;
                let base = pin.base();
                ensure!(
                    window.next(base.channel, base.at, notice.epoch).is_some()
                        && work.bound()?.host() == window.channel.host
                        && work.bound()?.proof.binding.membership_key == pin.own().membership_key,
                    "wrong move window"
                );
                self.keys.hold_output(&id);
                out.extend(self.pause_speech(&id));
                if let Some(r) = self.rooms.get_mut(&id) {
                    r.clean = false;
                    r.fetching = true;
                }
                work.live = None;
                work.view = None;
                work.moved = Some(window);
                out.push(work.discover(
                    self.vault.key_logs.get(host),
                    self.vault.proposers.get(host),
                )?);
            }
            Event::State { state } => {
                ensure!(work.moved.is_none(), "retired group");
                let current =
                    Current::open(host, &keys, state).context("unverified announcement")?;
                work.waiting_for_start = false;
                if self.keys.draft(&id)?.is_some_and(|d| {
                    d.attempt().operation != hermod_proto::binding::Operation::StartOver
                }) {
                    return Ok((out, false));
                }
                let known = self
                    .keys
                    .checkpoint(&id)?
                    .map(|p| p.base().at.group.clone())
                    .or_else(|| self.vault.group_heads.get(&id).map(|s| s.group.clone()));
                if known.as_ref().is_some_and(|g| {
                    g != &current.state.position.group
                        && g.generation.checked_add(1)
                            == Some(current.state.position.group.generation)
                }) {
                    out.extend(self.pause_speech(&id));
                    out.push(self.restart_lookup(&id, work)?);
                    return Ok((out, false));
                }
                let rules = std::mem::take(&mut work.rules_pending);
                if work
                    .live
                    .as_ref()
                    .is_some_and(|live| live.signed == current.signed)
                {
                    let ready = (rules || work.checking.is_some()) && !self.rooms[&id].fetching;
                    return Ok((out, ready));
                }
                work.conflicting_head = false;
                self.keys.hold_output(&id);
                out.extend(self.pause_speech(&id));
                if let Some(r) = self.rooms.get_mut(&id) {
                    r.clean = false;
                    r.fetching = true;
                }
                if let Some(local) = self.keys.epoch(&id)
                    && local > current.state.position.epoch
                    && self
                        .keys
                        .group_epoch(&id)
                        .is_some_and(|(g, _)| g == current.state.position.group.group)
                {
                    self.group_went_back(&id, local, Some(current.state.position.epoch));
                }
                if work.starting.take().is_some() {
                    work.download = None;
                    work.invitation = None;
                }
                match work.state(&mut self.keys, key, current)? {
                    Some(next) => out.push(next),
                    None => {
                        self.restore_admissions(key, work)?;
                        out.push(work.discover(
                            self.vault.key_logs.get(host),
                            self.vault.proposers.get(host),
                        )?);
                    }
                }
            }
            Event::Proposer { proof } => {
                let lookup = work.lookup.take().context("no lookup")?;
                let current = self.vault.key_logs.get(host);
                if current != lookup.from.as_ref() {
                    // A second room or directory lookup advanced the
                    // pin. Request consistency from this exact head.
                    let next = Lookup::start(
                        host,
                        current,
                        self.vault.proposers.get(host),
                        lookup.query.request().inspect,
                    )?;
                    out.push(work.ask(Request::Proposer {
                        lookup: next.query.request().clone(),
                    })?);
                    work.lookup = Some(next);
                    return Ok((out, false));
                }
                let verified = lookup.check(host, &keys, &proof, current)?;
                let record = verified.record().clone();
                out.extend(self.head_accepted(host, verified.log().clone()));
                if self.vault.proposers.get(host) != Some(&record) {
                    out.extend(self.edit(move |v| {
                        v.proposers.insert(record.domain.clone(), record.clone());
                    }));
                }
                work.proposer = Some(verified);
                if let Some(window) = &work.moved {
                    let pin = self.keys.checkpoint(&id)?.context("no prior membership")?;
                    let note = self.rooms[&id]
                        .moved
                        .as_ref()
                        .filter(|m| m.checked)
                        .context("no signed move")?;
                    let base = pin.base();
                    out.push(
                        work.ask(
                            window
                                .next(base.channel, base.at, note.epoch)
                                .context("obsolete move")?,
                        )?,
                    );
                } else if work.recovery.is_some() {
                    out.extend(self.continue_restart(work)?);
                } else if let Some(p) = &work.preparation {
                    let channel = match &p.channel {
                        Some(channel) => channel.clone(),
                        None => {
                            let pair = work.pair.as_ref().context("no signed contact")?;
                            ensure!(
                                pair.room == id
                                    && pair.inviter
                                        == work.bound()?.proof.binding.challenge.account
                                    && pair.generation == p.generation,
                                "wrong contact founder"
                            );
                            pair.channel.clone()
                        }
                    };
                    out.extend(work.propose(&mut self.keys, key, &channel)?);
                } else if let Some(ask) = self.start_if_held(&id, work)? {
                    out.push(ask);
                } else if work.live.as_ref().is_some_and(|l| l.state.held)
                    && self.keys.checkpoint(&id)?.is_none()
                {
                    // A fresh device has no place to remove. Wait for
                    // a clean epoch before asking for the joining key.
                    if self.wait_announced.insert(id.clone()) {
                        self.say(format!(
                            "{} is paused while membership is updated.",
                            self.room_name(&id)
                        ));
                    }
                    let soon = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
                    self.changes_check = Some(self.changes_check.map_or(soon, |at| at.min(soon)));
                } else {
                    out.push(work.request_snapshot()?);
                }
            }
            Event::Status { status } => {
                if let Some(draft) = self
                    .keys
                    .draft(&id)?
                    .filter(|d| status.answers(d.attempt(), d.submission()))
                {
                    // The committer merges its own pending change and never
                    // receives that commit through the ordinary replay path.
                    let batch = work
                        .live
                        .as_ref()
                        .filter(|live| {
                            draft.attempt().operation == hermod_proto::binding::Operation::Remove
                                && live.state.position.matches(draft.attempt())
                        })
                        .and_then(|live| live.state.ready_batch());
                    out.extend(work.settle(&mut self.keys, &id, &status)?);
                    if matches!(status.outcome, Outcome::Accepted | Outcome::Committed) {
                        if let Some(batch) = batch {
                            for t in &batch.targets {
                                if let Some(e) = batch.evidence.iter().find(|e| e.id == t.cause) {
                                    out.extend(self.explain_removal(&id, &t.place, &e.source));
                                }
                            }
                        }
                        if draft.attempt().operation == hermod_proto::binding::Operation::Join {
                            self.handoff_wanted
                                .insert(id.clone(), draft.actor().clone());
                        }
                        self.renewed.insert(id.clone(), unix_now());
                        self.renewed_unsaved.insert(id.clone());
                        self.sent_since.remove(&id);
                        self.renew_after.remove(&id);
                    }
                }
            }
            Event::Snapshot {
                position,
                snapshot,
                tree,
                sealed_info,
                head,
                signer_leaf,
            } => {
                out.push(work.snapshot(
                    position,
                    snapshot,
                    *tree,
                    *sealed_info,
                    head,
                    signer_leaf,
                )?);
            }
            Event::Admissions { page } => {
                if !work.admissions(*page)? {
                    out.push(work.list()?)
                } else {
                    return self.admissions_ready(&id, work);
                }
            }
            Event::Evidence { manifest } => {
                if manifest.object == Object::RemovalState {
                    let Transfer::Fetch { snapshot } = manifest.transfer else {
                        anyhow::bail!("unexpected removal state")
                    };
                    ensure!(
                        manifest.valid() && manifest.scope.group.room == id,
                        "wrong removal announcement"
                    );
                    // A state poll or rules refresh can repeat this page
                    // while we wait for nomination. Do not mark an already
                    // assembled announcement as fetching again. Recheck
                    // the signed state as for an ordinary repeated reply.
                    if let Some(live) = &work.live
                        && live.announcement.as_ref() == Some(&manifest)
                    {
                        let state = live.signed.clone();
                        return self.group_answer(host, key, work, Event::State { state });
                    }
                    if let Some(d) = &work.download
                        && d.manifest == manifest
                    {
                        out.push(work.ask(d.request())?);
                        return Ok((out, false));
                    }
                    self.keys.hold_output(&id);
                    if let Some(r) = self.rooms.get_mut(&id) {
                        r.clean = false;
                        r.fetching = true;
                    }
                    let a = &manifest.scope;
                    let at = Position {
                        group: a.group.clone(),
                        epoch: a.base,
                        revision: a.revision,
                        control_revision: a.control_revision,
                    };
                    if self.keys.is_waiting(&id) {
                        return Ok((out, false));
                    }
                    if self.keys.checkpoint(&id)?.is_none() {
                        // Only an occupied leaf can download a removal
                        // announcement. A new phone can wait or ask for
                        // the independently signed frozen state. A
                        // manifest alone cannot prove any removal.
                        work.waiting_for_start = true;
                        if self.wait_announced.insert(id.clone()) {
                            self.say(format!(
                                "{} is paused while membership is updated.",
                                self.room_name(&id)
                            ));
                        }
                        if let Some(saved) = self.vault.group_heads.get(&id)
                            && saved.group == at.group
                            && saved.epoch == at.epoch
                            && saved.conflict.is_none()
                            && saved.channel.host == host
                            && !work.starting.as_ref().is_some_and(|s| s.at_position(&at))
                        {
                            work.starting =
                                Some(Box::new(recovery::Starting::begin(saved.clone(), at)));
                            work.live = None;
                            out.push(work.discover(
                                self.vault.key_logs.get(host),
                                self.vault.proposers.get(host),
                            )?);
                        }
                        return Ok((out, false));
                    }
                    let d = Download::start(
                        manifest,
                        &at,
                        snapshot,
                        Object::RemovalState,
                        work.bound()?.session(),
                    )?;
                    out.push(work.ask(d.request())?);
                    work.download = Some(d);
                } else {
                    out.push(work.read(manifest, Object::AdmissionProof)?);
                }
            }
            Event::Part { part } => {
                if !work
                    .download
                    .as_ref()
                    .is_some_and(|d| d.manifest == part.manifest && d.index == part.index)
                {
                    return Ok((out, false));
                }
                let manifest = part.manifest.clone();
                let session = work.bound()?.session();
                let download = work.download.take().context("missing request")?;
                match download.put(session, part)? {
                    Err(next) => {
                        out.push(work.ask(next.request())?);
                        work.download = Some(next);
                    }
                    Ok(data)
                        if work.starting.is_some() && manifest.object != Object::RemovalState =>
                    {
                        return Ok((self.frozen_part(key, work, manifest.object, data)?, false));
                    }
                    Ok(data) => return self.group_part(host, key, work, manifest, data),
                }
            }
            Event::Commit { record, head } => {
                // The host announces a live commit just before its new
                // signed state. Only a replay selected by our authenticated
                // snapshot may advance the device. Stop output immediately.
                if self.keys.draft(&id)?.is_some() {
                    return Ok((out, false));
                }
                if let Some(pin) = self.keys.checkpoint(&id)? {
                    let prior = pin.base();
                    if record.commit.attempt.group != prior.at.group
                        || record.sequence <= prior.at.epoch
                    {
                        return Ok((out, false));
                    }
                    if work
                        .replay_window()
                        .is_ok_and(|(at, _)| record.sequence <= at.epoch)
                    {
                        out.push(work.replay(&mut self.keys, *record, head)?);
                    } else {
                        self.keys.hold_output(&id);
                        out.extend(self.pause_speech(&id));
                        if let Some(r) = self.rooms.get_mut(&id) {
                            r.clean = false;
                            r.fetching = true;
                        }
                    }
                }
            }
            Event::Nominated { nomination } => out.extend(self.nominated(&id, work, nomination)?),
            Event::ReplayEnd { .. } if work.moved.is_some() => {
                out.extend(self.move_unreadable(&id));
            }
            Event::ReplayEnd { gap: true, .. } => {
                self.say(format!(
                    "Some changes in {} are no longer available. Checking the current group.",
                    self.room_name(&id)
                ));
                let manifest = work
                    .view
                    .as_ref()
                    .context("missing replay snapshot")?
                    .tree
                    .clone();
                out.push(work.read(manifest, Object::PublicTree)?);
            }
            Event::WaitingForOwner { owner, .. } => {
                let name = self.room_name(&id);
                let who = self.display(&owner.address);
                self.say(format!(
                    "{name} is waiting for {who} to come back online to start it again."
                ));
            }
            _ => {}
        }
        Ok((out, false))
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    // Use the admission from the prior verified leaf, even when the
    // host no longer lists it at the current epoch. The sealed note
    // carries the acceptance, never the private invite secret.
    fn restore_admissions(&mut self, key: &RoomKey, w: &mut Exchange) -> Result<()> {
        let id = key.id();
        let Some(pin) = self.keys.checkpoint(&id)? else {
            return Ok(());
        };
        w.retain_proofs(&pin);
        let base = pin.base();
        if !base
            .occupied
            .iter()
            .any(|a| a.admitted.is_some_and(|n| n > 0) && !w.proofs.contains_key(&a.leaf))
        {
            return Ok(());
        }
        for (leaf, proof) in self.keys.saved_admissions(key)? {
            let place = base
                .occupied
                .iter()
                .find(|a| a.leaf == leaf)
                .context("missing admission")?;
            if self.private_room(&id) {
                let decoded =
                    hermod_proto::JoinNote::from_bytes(&key.admission_note(&base, place, &proof)?);
                if let Some(accept) = decoded.accept
                    && accept.address == place.account.address
                    && self
                        .rooms_back(&id)
                        .iter()
                        .any(|r| accept.holds(r, &place.account.identity))
                {
                    self.joined_with(&id, accept);
                }
            }
            w.proofs.insert(leaf, proof);
        }
        Ok(())
    }

    fn admissions_ready(&mut self, id: &str, w: &mut Exchange) -> Result<(Vec<Out>, bool)> {
        let v = w.view.as_ref().context("missing group view")?;
        let at = w.at()?;
        let bound = w.bound()?;
        let head = v.head(at, bound.host())?;
        self.keys
            .check_creation(&head.channel, at.group.generation)?;
        if let Some(floor) = self.vault.room_floors.get(id) {
            ensure!(
                floor.channel == head.channel
                    && floor.group == at.group
                    && (at.epoch != 1 || floor.first == v.head.digest()),
                "conflicting restart head"
            );
        }
        let room = &self.rooms[id];
        match &room.conversation {
            Target::Channel(name) => {
                let trusted = self
                    .vault
                    .channel_rosters
                    .get(&hermod_proto::channel_key(name))
                    .context("no signed channel roster")?;
                ensure!(
                    head.channel.origin_hash
                        == hermod_proto::moderation::first_link(&trusted.pin.origin)
                        && room
                            .channel
                            .as_ref()
                            .is_some_and(|c| !c.broken && !c.missing),
                    "unverified channel"
                );
            }
            Target::Contact(_) => {
                let pair = w.pair.as_ref().context("missing pair")?;
                ensure!(
                    pair.room == id
                        && pair.channel == head.channel
                        && pair.generation == at.group.generation
                        && v.occupied.iter().all(|p| pair.other(&p.account).is_some()),
                    "different conversation"
                );
                if !w.contact_ok {
                    return Ok((w.contact_poll().into_iter().collect(), false));
                }
            }
        }
        if let Some(pin) = self.keys.checkpoint(id)? {
            let prior = pin.base();
            ensure!(prior.channel == &head.channel, "different channel creation");
            if prior.at.epoch < at.epoch && v.occupied.iter().any(|a| a == pin.own()) {
                return Ok((
                    vec![w.ask(Request::Replay {
                        position: at.clone(),
                        snapshot: v.snapshot,
                        after: prior.at.epoch,
                    })?],
                    false,
                ));
            }
            if prior.at.epoch == at.epoch {
                let (accepted, _) = prior.previous.context("missing confirmed head")?;
                if accepted != &v.head {
                    // Same epoch, different signed commit. Keep the last
                    // verified state. A refreshed snapshot has the same
                    // signed head and does not enter this branch.
                    self.keys.hold_output(id);
                    self.group_failed(
                        id,
                        "the room's devices disagree about its keys. Sending is paused",
                    );
                    let same_devices = prior.occupied.len() == v.occupied.len()
                        && prior.occupied.iter().zip(&v.occupied).all(|(a, b)| {
                            a.leaf == b.leaf
                                && a.account == b.account
                                && a.device == b.device
                                && a.device_key == b.device_key
                                && a.admitted == b.admitted
                        });
                    // Only a previously released epoch, with no change
                    // of audience and no pending removals, can exchange
                    // the existing room-sealed comparison marks.
                    if same_devices
                        && !w.held()
                        && self
                            .vault
                            .group_heads
                            .get(id)
                            .is_some_and(|h| h.checks(prior.channel, prior.at, accepted.digest()))
                    {
                        w.conflicting_head = true;
                        let people = prior.occupied.iter().map(credential).collect::<Vec<_>>();
                        return Ok((self.lookup_members(&people), false));
                    }
                    return Ok((Vec::new(), false));
                }
                let proof = w.proposer.as_ref().context("missing proposer")?;
                let installed = proof
                    .status_of(prior.installed.context("missing previous key")?)
                    .context("unverified installed key")?;
                let base = Base {
                    at,
                    installed: Some(installed),
                    ..prior
                };
                let live = w.live.as_ref().unwrap();
                let effective = self.authority(&base);
                let policy = room.channel.as_ref().and_then(|c| c.rules.as_ref());
                self.keys.synchronize(
                    &base,
                    &live.issuer.origin(bound.host()),
                    &live.signed,
                    |target, cancel| {
                        use hermod_proto::proposed::Superseding;
                        match &cancel.superseding {
                            Superseding::Revoked { .. } => cancel.revoked_by(installed, proof),
                            Superseding::Rules { rules, authority } => {
                                effective.as_ref() == Some(authority)
                                    && authority.policy
                                        == Some(hermod_proto::control::rules_hash(rules))
                                    && policy.is_some_and(|p| {
                                        p.room == id
                                            && p.private == authority.private
                                            && p.allows(&target.place.account.address)
                                    })
                            }
                            Superseding::Devices { list } => {
                                list.open(&target.place.account.identity).is_some_and(|d| {
                                    d.address == target.place.account.address
                                        && d.has(&target.place.device, &target.place.device_key)
                                })
                            }
                            _ => false,
                        }
                    },
                )?;
                return self.check_admissions(id, w);
            }
            if self.turned_down(id) {
                return Ok((self.join_turned_down(id), false));
            }
        }
        if w.live.as_ref().unwrap().state.held {
            if self.wait_announced.insert(id.into()) {
                self.say(format!(
                    "{} is paused while membership is updated.",
                    self.room_name(id)
                ));
            }
            return Ok((Vec::new(), false));
        }
        // Access can return before a removal was committed. The initial
        // read used a fresh credential, but replacing an occupied leaf
        // requires another challenge with its exact retained signer.
        let binding = &bound.proof.binding;
        let cert = &binding.membership.cert;
        let mut matches = v.occupied.iter().filter(|a| {
            a.account.address == binding.challenge.account.address
                && (a.device == cert.device || a.device_key.as_slice() == cert.key)
        });
        let place = matches.next();
        ensure!(matches.next().is_none(), "ambiguous device admission");
        let signer = match place {
            Some(a) if a.membership_key != binding.membership_key => {
                self.keys.retained(a)?;
                Some(Signer::Existing(a.clone()))
            }
            None if matches!(&w.signer, Some(Signer::Existing(_))) => {
                Some(Signer::Fresh(at.group.clone()))
            }
            _ => None,
        };
        if let Some(signer) = signer {
            let hub = bound.hub();
            w.live = None;
            w.view = None;
            return Ok((vec![w.bind(hub, id, signer)], false));
        }
        let tree = v.tree.clone();
        Ok((vec![w.read(tree, Object::PublicTree)?], false))
    }

    fn check_admissions(&mut self, id: &str, w: &mut Exchange) -> Result<(Vec<Out>, bool)> {
        let pin = self.keys.checkpoint(id)?.context("unsettled group")?;
        w.retain_proofs(&pin);
        if let Some(next) = w.next_admission(&pin)? {
            return Ok((vec![next], false));
        }
        if w.live
            .as_ref()
            .is_some_and(|l| l.state.excluded().any(|t| t.place == *pin.own()))
        {
            let soon = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
            self.changes_check = Some(self.changes_check.map_or(soon, |at| at.min(soon)));
        }
        let mut out = self.lookup_members(
            &pin.base()
                .occupied
                .iter()
                .map(credential)
                .collect::<Vec<_>>(),
        );
        if let Some(n) = w.nomination.take()
            && w.live.as_ref().is_some_and(|live| {
                n.position == live.state.position && n.batch == live.state.batch
            })
        {
            out.extend(self.commit_removals(id, w, &pin, Some(&n))?);
        }
        Ok((out, true))
    }

    fn group_part(
        &mut self,
        host: &str,
        key: &RoomKey,
        w: &mut Exchange,
        manifest: Manifest,
        data: Vec<u8>,
    ) -> Result<(Vec<Out>, bool)> {
        let id = key.id();
        let kind = manifest.object;
        match kind {
            Object::RestartEvidence => {
                let keys = self.keys_of(host).context("unknown host")?.to_vec();
                Ok((self.restart_page(key, w, data, &keys)?, false))
            }
            Object::RemovalState => {
                let announcement: hermod_proto::proposed::Announcement =
                    serde_json::from_slice(&data)?;
                let signed = announcement.state;
                let keys = self.keys_of(host).context("no host key")?;
                let s = keys
                    .iter()
                    .find_map(|k| signed.open(&k.key))
                    .context("invalid removal state")?;
                ensure!(
                    s.position.group.room == id
                        && s.position.matches(&manifest.scope)
                        && manifest.scope.operation == hermod_proto::binding::Operation::Remove
                        && manifest.scope.attempt == s.batch
                        && hermod_proto::proposed::matches_authorities(
                            &s.available,
                            &announcement.rosters
                        ),
                    "wrong removal evidence"
                );
                // A different transfer of the same signed state still
                // requires the snapshot checks under its own handle.
                if w.live.as_ref().is_some_and(|l| l.signed == signed) {
                    w.live = None;
                }
                w.rosters = announcement.rosters;
                let result = self.group_answer(
                    host,
                    key,
                    w,
                    Event::State {
                        state: signed.clone(),
                    },
                )?;
                if let Some(live) = &mut w.live
                    && live.signed == signed
                {
                    live.announcement = Some(manifest);
                }
                Ok(result)
            }
            Object::PublicTree => {
                let view = w.view.as_mut().context("no group")?;
                view.data = data;
                let sealed = view.sealed.clone();
                Ok((vec![w.read(sealed, Object::SealedInfo)?], false))
            }
            Object::SealedInfo => {
                w.view.as_mut().context("no group")?.info = data;
                let note = self.join_note(&id);
                Ok((w.join(&mut self.keys, key, &note)?, false))
            }
            Object::AdmissionProof => {
                let pin = self.keys.checkpoint(&id)?.context("not a member")?;
                w.proof(&mut self.keys, key, &pin, &data)?;
                self.check_admissions(&id, w)
            }
            Object::ReplayEvidence | Object::Commit | Object::SealedJoin => {
                self.replay_part(key, w, kind, data)
            }
            _ => anyhow::bail!("unexpected group object"),
        }
    }

    pub(super) fn renew_group(&mut self, id: &str, key: &RoomKey) -> Vec<Out> {
        let Some(r) = self
            .rooms
            .get(id)
            .filter(|r| r.clean && !r.closed && r.opened)
        else {
            return Vec::new();
        };
        let Ok(bound) = r.group.bound() else {
            return Vec::new();
        };
        let Ok(Some(pin)) = self.keys.checkpoint(id) else {
            return Vec::new();
        };
        if !self.keys.is_ready(id) || pin.base().at.group.room != key.id() {
            return Vec::new();
        }
        match self
            .keys
            .renew_group(key, &pin.base(), pin.own())
            .and_then(|d| bound.submit(&self.keys, &d))
        {
            Ok(out) => {
                if let Some(r) = self.rooms.get_mut(id) {
                    r.clean = false;
                    r.fetching = true;
                }
                self.unanswered.insert(id.into(), std::time::Instant::now());
                out
            }
            Err(_) => Vec::new(),
        }
    }

    pub(super) fn cancel_press_in(&mut self, id: &str) {
        if self
            .removal_press
            .as_ref()
            .is_some_and(|p| p.position.group.room == id)
        {
            self.cancel_press();
        }
    }

    pub(super) fn audit_removals(&mut self) -> Vec<Out> {
        let rooms: Vec<_> = self.rooms.keys().cloned().collect();
        let previous = std::mem::take(&mut self.removals_told);
        for id in rooms {
            let Ok(unresolved) = self.keys.unresolved(&id) else {
                continue;
            };
            let name = self.room_name(&id);
            if unresolved.gap
                && self.removals_told.insert((id.clone(), None))
                && !previous.contains(&(id.clone(), None))
            {
                self.say(format!(
                    "Some older removals in {name} could not be checked."
                ));
            }
            for audit in unresolved.audits {
                let actor = &audit.actor.account.address;
                let notice = (id.clone(), Some(audit.head.digest()));
                if self.removals_told.insert(notice.clone()) && !previous.contains(&notice) {
                    let by = self.display(actor);
                    let hub = &audit.proposer.domain;
                    let problem = if audit.discrepancies
                        || audit
                            .targets
                            .iter()
                            .any(|t| t.judgment == Judgment::Contradicted)
                    {
                        format!("A removal in {name} is missing valid backing.")
                    } else {
                        format!("This device lacks the evidence to check a removal in {name}.")
                    };
                    self.say(format!(
                        "{problem} {hub} proposed it and a device of {by} committed it."
                    ));
                }
            }
        }
        Vec::new()
    }
}

fn credential(a: &Admission) -> hermod_e2ee::Member {
    hermod_e2ee::Member {
        address: a.account.address.clone(),
        identity_key: a.account.identity.to_vec(),
        device: a.device.clone(),
        device_key: a.device_key.to_vec(),
        leaf: a.leaf,
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    fn list_for(&self, address: &str) -> Option<&SignedDeviceList> {
        if address == self.address {
            self.own_list.as_ref()
        } else {
            self.directory.get(address)?.list.as_ref()
        }
    }

    /// Verify the actual device and the signed invitation independently.
    /// An address on its own cannot vouch for another device.
    fn ticket_check(
        &self,
        id: &str,
        base: &Base<'_>,
        place: &Admission,
        proof: &AdmissionProof,
    ) -> Option<super::joins::Verdict> {
        use super::joins::{Makers, Verdict, verdict};
        let room = self.rooms.get(id)?;
        let note = room.key.admission_note(base, place, proof).ok()?;
        let decoded = hermod_proto::JoinNote::from_bytes(&note);
        if !self.private_room(id) {
            return (decoded.ticket.is_none() && decoded.accept.is_none()).then_some(Verdict::Keep);
        }
        let Target::Channel(name) = &room.conversation else {
            return None;
        };
        let epoch = place.admitted?;
        let before = base
            .occupied
            .iter()
            .filter(|p| p.admitted.is_none_or(|n| n < epoch) && p.account != place.account)
            .map(credential)
            .collect();
        let joined = hermod_e2ee::Joined {
            room: id.into(),
            member: credential(place),
            before,
            note,
        };
        let policy = self.policy(id);
        let staff = self.channel_admins(name);
        let rules = self.channel_rules(id);
        let kicks = self.kicks_of(id, &place.account.address);
        let newest = self.newest_list(&place.account.address);
        let origin = decoded.accept.as_ref().and_then(|accept| {
            self.rooms_back(id)
                .into_iter()
                .find(|old| accept.holds(old, &place.account.identity))
        });
        Some(verdict(
            origin.as_deref().unwrap_or(id),
            &joined,
            &Makers {
                staff: &staff,
                rules: rules.as_ref(),
                guest: &|address| self.guest_until(id, address).is_some(),
                listener: &|address| self.is_listener(id, address),
                belongs: &|m| policy.known(m).then(|| policy.trusted(m)),
                kicks: &kicks,
                newest: newest.as_ref(),
                now: unix_now(),
            },
        ))
    }

    pub(super) fn review_group(&mut self, id: &str) -> (Vec<Out>, bool) {
        use super::joins::Verdict;
        use hermod_e2ee::admission::{Gate, Review};
        let mut out = Vec::new();
        let Ok(Some(pin)) = self.keys.checkpoint(id) else {
            return (out, false);
        };
        let Some(r) = self
            .rooms
            .get(id)
            .filter(|r| r.opened && !r.closed && !r.fetching && !r.shut_out)
        else {
            return (out, false);
        };
        let work = &r.group;
        if work.rules_pending {
            return (out, false);
        }
        if matches!(r.conversation, Target::Contact(_)) && !work.contact_ok {
            return (out, false);
        }
        let Some(live) = &work.live else {
            return (out, false);
        };
        let Some(proposer) = &work.proposer else {
            return (out, false);
        };
        let Some(installed) = pin.base().installed.and_then(|k| proposer.status_of(k)) else {
            return (out, false);
        };
        let base = Base {
            installed: Some(installed),
            ..pin.base()
        };
        if base.at != &live.state.position
            || work.bound().is_err()
            || r.channel.as_ref().is_some_and(|c| c.missing || c.broken)
        {
            return (out, false);
        }
        let policy = self.policy(id);
        let mut verified = HashMap::new();
        let mut refused = Vec::new();
        for place in base.occupied {
            let member = credential(place);
            if !policy.known(&member) || self.refreshing.contains(&member.address) {
                continue;
            }
            let Some(signed) = self.list_for(&member.address) else {
                continue;
            };
            let Some(list) = signed.open(&member.identity_key) else {
                continue;
            };
            if list.address != member.address || !list.has(&member.device, &member.device_key) {
                continue;
            }
            if place.admitted.is_some_and(|a| a > 0) {
                let Some(proof) = work.proofs.get(&place.leaf) else {
                    continue;
                };
                match self.ticket_check(id, &base, place, proof) {
                    Some(Verdict::Keep | Verdict::Unjudged) => {}
                    Some(Verdict::Waiting | Verdict::Expired) => continue,
                    Some(Verdict::NoTicket | Verdict::Refuse(_)) => {
                        refused.push((place, proof));
                        continue;
                    }
                    None => continue,
                }
            }
            if policy.trusted(&member) {
                verified.insert(place.leaf, signed.clone());
            }
        }
        let access = verified.contains_key(&pin.own().leaf);
        let gate = self.keys.review(&base, access, |p| {
            if refused.iter().any(|(a, _)| *a == p) {
                return Review::Refused;
            }
            verified
                .get(&p.leaf)
                .map_or(Review::Waiting, Review::Authorized)
        });
        // One request per refused leaf in this revision. A refresh
        // of the UI or directory must never spend the commit budget.
        let mut reported = Vec::new();
        for (place, proof) in refused {
            if live
                .state
                .excluded()
                .any(|t| t.place == *place || t.place == *pin.own())
                || work
                    .reported
                    .get(&place.leaf)
                    .is_some_and(|t| t.elapsed() < super::CHANGE_ANSWER_WAIT)
            {
                continue;
            }
            if let Some(report) = self.keys.refuse_join(
                &r.key,
                &base,
                pin.own(),
                place,
                proof,
                hermod_proto::proposed::FailedRule::Ticket,
            ) && let Ok(msg) = work.ask(Request::RemoveWanted { report })
            {
                reported.push(place.leaf);
                out.push(msg)
            }
        }
        let held = live.state.held;
        for leaf in reported {
            self.rooms
                .get_mut(id)
                .unwrap()
                .group
                .reported
                .insert(leaf, std::time::Instant::now());
        }
        let ready = matches!(gate, Ok(Gate::Released));
        if ready {
            let (save, ok) = self.save_head(id, &pin);
            out.extend(save);
            if !ok {
                self.keys.hold_output(id);
                self.cancel_press_in(id);
                if self.wait_announced.insert(id.into()) {
                    self.say(format!(
                        "{} is waiting for its saved group to be verified.",
                        self.room_name(id)
                    ));
                }
                return (out, false);
            }
        }
        if !ready && self.wait_announced.insert(id.into()) {
            let name = self.room_name(id);
            let waiting = match gate {
                Ok(Gate::Refused) => {
                    format!("{name} is paused until an unverified device is removed.")
                }
                _ if held => format!("{name} is paused while membership is updated."),
                _ => format!(
                    "Checking a new device in {name}. Messages will wait. Press talk again when the room is ready."
                ),
            };
            if !held {
                self.cancel_press_in(id);
            }
            self.say(waiting);
        }
        if ready {
            self.ended_settled(id);
            out.extend(self.refused_settled(id));
        }
        (out, ready)
    }
}

struct Replaying {
    record: hermod_proto::proposed::RoomCommit,
    signed: Signed<Head>,
    evidence: Option<hermod_proto::proposed::ReplayEvidence>,
    wire: Vec<u8>,
}

impl Exchange {
    // A redirect permits reading the final handshake sequence only.
    // Never use its position as a live state or an admission authority.
    fn replay_window(&self) -> Result<(&Position, Id)> {
        if let Some(m) = &self.moved {
            return Ok((&m.position, m.snapshot));
        }
        Ok((
            self.at()?,
            self.view.as_ref().context("missing snapshot")?.snapshot,
        ))
    }

    fn replay(
        &mut self,
        device: &mut Device,
        record: hermod_proto::proposed::RoomCommit,
        signed: Signed<Head>,
    ) -> Result<Out> {
        let pin = device
            .checkpoint(&record.commit.attempt.group.room)?
            .context("missing prior admission")?;
        let a = &record.commit.attempt;
        let prior = pin.base();
        let (at, _) = self.replay_window()?;
        ensure!(
            a.group == prior.at.group
                && a.base == prior.at.epoch
                && a.revision >= prior.at.revision
                && a.control_revision >= prior.at.control_revision
                && a.revision < at.revision
                && a.control_revision <= at.control_revision
                && record.sequence <= at.epoch,
            "different replay position"
        );
        let item = record
            .fetch(Object::ReplayEvidence)
            .context("missing replay evidence")?;
        self.replaying = Some(Replaying {
            record,
            signed,
            evidence: None,
            wire: Vec::new(),
        });
        self.read(item, Object::ReplayEvidence)
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    fn replay_part(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        kind: Object,
        data: Vec<u8>,
    ) -> Result<(Vec<Out>, bool)> {
        use hermod_e2ee::replay::{Delivery, Judgment};
        use hermod_proto::binding::Operation;
        let rec = w.replaying.as_mut().context("unexpected replay")?;
        let mut copy = None;
        match kind {
            Object::ReplayEvidence => {
                let side: hermod_proto::proposed::ReplayEvidence = serde_json::from_slice(&data)?;
                rec.evidence = Some(side);
                let commit = rec.record.fetch(Object::Commit).context("missing commit")?;
                return Ok((vec![w.read(commit, Object::Commit)?], false));
            }
            Object::Commit => {
                rec.wire = data;
                if rec.record.commit.attempt.operation == Operation::Join {
                    let sealed = rec
                        .record
                        .fetch(Object::SealedJoin)
                        .context("missing join copy")?;
                    return Ok((vec![w.read(sealed, Object::SealedJoin)?], false));
                }
            }
            Object::SealedJoin => copy = Some(data),
            _ => anyhow::bail!("unexpected replay part"),
        }
        let rec = w.replaying.take().unwrap();
        let side = rec.evidence.context("missing signed facts")?;
        let a = &rec.record.commit.attempt;
        let id = key.id();
        let pin = self
            .keys
            .checkpoint(&id)?
            .context("lost public checkpoint")?;
        let prior = pin.base();
        let at = Position {
            group: a.group.clone(),
            epoch: a.base,
            revision: a.revision,
            control_revision: a.control_revision,
        };
        let installed = prior.installed.context("missing installed key")?;
        let prior_record = side
            .installed
            .as_ref()
            .context("missing proposer history")?;
        ensure!(
            prior_record.domain == installed.domain
                && prior_record.generation == installed.generation
                && prior_record.key == installed.key,
            "wrong proposer history"
        );
        if let Some(next) = side.successor.as_ref() {
            let proof = w.proposer.as_ref().context("unverified replacement key")?;
            ensure!(
                proof.status_of(next).is_some(),
                "unverified replacement key"
            );
        }
        let base = Base { at: &at, ..prior };
        let delivery = Delivery {
            attempt: a,
            actor: &side.actor,
            head: &rec.signed,
            wire: &rec.wire,
            sealed_join: copy.as_deref(),
            proposals: &side.proposals,
            replacement: side.successor.as_ref(),
        };
        let observations: HashMap<_, _> = base
            .occupied
            .iter()
            .filter_map(|p| self.keys.observation(&id, p.leaf).map(|o| (p.leaf, o)))
            .collect();
        let checks = Checks::new(self, &id, w, side.rosters.as_slice());
        let mut accepted = Vec::new();
        let result = self
            .keys
            .receive_change(key, &base, &delivery, |who, source| {
                let verdict = checks.judge(&base, who, &source.source, observations.get(&who.leaf));
                if verdict == Judgment::Supported {
                    accepted.push((who.clone(), source.source.clone()))
                }
                verdict
            })?;
        let mut out = Vec::new();
        for (who, cause) in accepted {
            out.extend(self.explain_removal(&id, &who, &cause))
        }
        match result {
            hermod_e2ee::Applied::Merged => {
                if matches!(a.operation, Operation::Join | Operation::Remove) {
                    self.restore_admissions(key, w)?;
                }
                if a.operation == Operation::Join
                    && let Some(r) = self.rooms.get_mut(&id)
                {
                    // A joiner's greeting may have preceded our copy of
                    // this epoch. Greet again after local admission.
                    r.announced = false;
                }
                out.extend(self.joins_judged(&id, None));
                let (end, snapshot) = w.replay_window()?;
                if rec.record.sequence == end.epoch {
                    if w.moved.is_some() {
                        out.extend(self.check_moved(&id));
                        return Ok((out, false));
                    }
                    let (next, done) = self.admissions_ready(&id, w)?;
                    out.extend(next);
                    return Ok((out, done));
                }
                out.push(w.ask(Request::Replay {
                    position: end.clone(),
                    snapshot,
                    after: rec.record.sequence,
                })?);
            }
            hermod_e2ee::Applied::Removed => {
                out.extend(self.audit_removals());
                if w.moved.is_some() {
                    out.extend(self.move_unreadable(&id));
                } else if !self.turned_down(&id) && self.rooms[&id].removals <= super::MAX_REMOVALS
                {
                    out.push(w.start(&mut self.keys, key, self.rooms[&id].hub.clone())?);
                } else {
                    out.extend(self.join_turned_down(&id))
                }
            }
            _ => anyhow::bail!("incomplete commit sequence"),
        }
        Ok((out, false))
    }
    fn explain_removal(
        &mut self,
        id: &str,
        p: &Admission,
        cause: &hermod_proto::proposed::Cause,
    ) -> Vec<Out> {
        use super::dues::OutWhy;
        use hermod_proto::proposed::Cause;
        let mut out = Vec::new();
        let why = match cause {
            Cause::GuestEnded { .. } => {
                let accepts = self
                    .kept
                    .joins
                    .get(id)
                    .into_iter()
                    .flatten()
                    .filter(|a| a.address == p.account.address)
                    .cloned()
                    .collect();
                self.guests_ended(id, vec![p.account.address.clone()], accepts);
                OutWhy::GuestEnded
            }
            Cause::Closed { .. } => {
                let Some(domain) = super::domain_of(&p.account.address) else {
                    return out;
                };
                OutWhy::Closed { domain }
            }
            Cause::Kick { action, .. } => {
                let Some(by) = self
                    .channel_admins(&self.room_name(id))
                    .into_iter()
                    .find(|a| a.key == action.by)
                else {
                    return out;
                };
                out.extend(self.remember_kick(id, action));
                OutWhy::Kicked { by: by.address }
            }
            _ => return out,
        };
        self.note_out_why(id, &p.account.address, why);
        out
    }
}

use hermod_e2ee::replay::Judgment;
use hermod_proto::proposed::{Cause, Nominated, Reason};

// Snapshot checks before borrowing the OpenMLS store. These are facts
// from the local device, independent of the proposed targets.
struct Checks<'a> {
    room: RoomKey,
    lists: HashMap<String, SignedDeviceList>,
    keys: HashMap<String, Vec<ServerKey>>,
    rosters: &'a [hermod_proto::moderation::SignedRoster],
    current: Option<hermod_proto::moderation::ChannelState>,
    rooms: Vec<String>,
    proofs: &'a HashMap<u32, AdmissionProof>,
    terms: Vec<hermod_proto::JoinAccept>,
    refused: std::collections::HashSet<super::joins::Refused>,
}

impl<'a> Checks<'a> {
    fn new<M: Mic, S: Speaker>(
        s: &Session<'_, M, S>,
        id: &str,
        w: &'a Exchange,
        rosters: &'a [hermod_proto::moderation::SignedRoster],
    ) -> Self {
        let mut lists: HashMap<_, _> = s
            .directory
            .iter()
            .filter(|(address, _)| !s.refreshing.contains(*address))
            .filter_map(|(address, d)| d.list.clone().map(|l| (address.clone(), l)))
            .collect();
        if let Some(list) = &s.own_list {
            lists.insert(s.address.clone(), list.clone());
        }
        let mut keys = s.log_views.server_keys.clone();
        keys.insert(s.domain.clone(), s.server_keys.clone());
        let r = &s.rooms[id];
        Self {
            room: r.key.clone(),
            lists,
            keys,
            rosters,
            current: r
                .channel
                .as_ref()
                .filter(|c| !c.broken && !c.missing)
                .map(|c| c.signed.clone()),
            rooms: s.rooms_back(id),
            proofs: &w.proofs,
            terms: s.kept.joins.get(id).cloned().unwrap_or_default(),
            refused: s.refused_in(id),
        }
    }

    fn judge(
        &self,
        base: &Base<'_>,
        p: &Admission,
        cause: &Cause,
        observed: Option<&hermod_e2ee::Observation>,
    ) -> Judgment {
        use Judgment::{Contradicted, Missing, Supported};
        let room = &base.at.group.room;
        let Some(home) = super::domain_of(&p.account.address) else {
            return Contradicted;
        };
        let supported = match cause {
            Cause::Left { .. } => cause.covers_departure(p),
            Cause::Delisted { .. } => {
                let Some(current) = self.lists.get(&p.account.address) else {
                    return Missing;
                };
                cause.covers_delisting(p, current)
            }
            Cause::Retired { .. } | Cause::Closed { .. } => {
                let Some(keys) = self.keys.get(&home) else {
                    return Missing;
                };
                keys.iter().any(|k| {
                    cause.covers_closure(p, &k.origin(&home), now())
                        || cause.covers_retirement(p, &k.origin(&home), now())
                })
            }
            Cause::Ban { authority, .. }
            | Cause::Kick { authority, .. }
            | Cause::GuestEnded { authority, .. } => {
                let Some(state) = self.current.as_ref() else {
                    return Missing;
                };
                let Some(roster) = self.rosters.iter().find(|r| r.hash() == authority.roster.0)
                else {
                    return Missing;
                };
                if &authority.channel != base.channel
                    || authority.revision > base.at.control_revision
                {
                    return Contradicted;
                }
                if !state.rosters.contains(roster) {
                    return Missing;
                }
                match cause {
                    Cause::GuestEnded { .. } => {
                        let Some(proof) = self.proofs.get(&p.leaf) else {
                            return Missing;
                        };
                        let Ok(raw) = self.room.admission_note(base, p, proof) else {
                            return Contradicted;
                        };
                        let note = hermod_proto::JoinNote::from_bytes(&raw);
                        let Some(ticket) = note.ticket.as_ref() else {
                            return Missing;
                        };
                        let Some(accept) = self
                            .terms
                            .iter()
                            .filter(|a| a.address == p.account.address)
                            .max_by_key(|a| a.at)
                        else {
                            return Missing;
                        };
                        let Some(origin) = self
                            .rooms
                            .iter()
                            .find(|r| accept.holds(r, &p.account.identity))
                        else {
                            return Missing;
                        };
                        let history = hermod_proto::guest::History {
                            place: p,
                            head: proof.head.digest(),
                            room_at_issue: origin,
                            authority,
                            roster,
                            current: state,
                            member_issuer: base.occupied.iter().find(|a| {
                                a.account.address == ticket.by && a.admitted < p.admitted
                            }),
                            effective: Some(accept),
                        };
                        self.room.guest_ended(cause, &history, unix_now())
                    }
                    _ => {
                        cause.authorized_action(authority, roster, room, &p.account.address)
                            && match cause {
                                Cause::Kick { .. } => cause.covers_kick(
                                    p,
                                    base.at,
                                    observed.and_then(|o| o.admitted.map(|at| (p, at))),
                                ),
                                Cause::Ban { .. } => state
                                    .rules_for(room, None)
                                    .is_some_and(|policy| !policy.allows(&p.account.address)),
                                _ => false,
                            }
                    }
                }
            }
            Cause::Idle { observation } => {
                let Some(keys) = self.keys.get(&base.channel.host) else {
                    return Missing;
                };
                for key in keys {
                    let Some(idle) = observation.open(&key.key) else {
                        continue;
                    };
                    let origin = key.origin(&base.channel.host);
                    let at = now();
                    if cause.covers_idle(p, &origin, idle.policy, observed.map(|o| o.since), at) {
                        return Supported;
                    }
                    // A late joiner may know only the latter part of the
                    // interval. A valid host record alone cannot prove it.
                    if observed.is_none_or(|o| !o.saw_change)
                        && cause.covers_idle(p, &origin, idle.policy, Some(idle.since), at)
                    {
                        return Missing;
                    }
                }
                false
            }
            Cause::Refused { .. } => {
                let Some(proof) = self.proofs.get(&p.leaf) else {
                    return Missing;
                };
                if !self
                    .refused
                    .contains(&super::joins::refused(&credential(p)))
                {
                    return Missing;
                }
                base.occupied
                    .iter()
                    .any(|w| cause.refusal_for(base.channel, p, w, proof).is_some())
            }
        };
        if supported { Supported } else { Contradicted }
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    fn nominated(&mut self, id: &str, w: &mut Exchange, nomination: Nominated) -> Result<Vec<Out>> {
        let pin = self.keys.checkpoint(id)?.context("missing prior member")?;
        let bound = w.bound()?;
        ensure!(
            nomination.for_device(&bound.proof.binding, pin.own(), now()),
            "wrong nominee"
        );
        if !w.live.as_ref().is_some_and(|v| {
            v.state.position == nomination.position && v.state.batch == nomination.batch
        }) {
            w.nomination = Some(nomination);
            return Ok(vec![w.ask(Request::State { room: id.into() })?]);
        }
        if self.rooms[id].fetching {
            w.nomination = Some(nomination);
            return Ok(Vec::new());
        }
        self.commit_removals(id, w, &pin, Some(&nomination))
    }

    fn commit_removals(
        &mut self,
        id: &str,
        w: &mut Exchange,
        pin: &Checkpoint,
        nomination: Option<&Nominated>,
    ) -> Result<Vec<Out>> {
        let b = w.bound()?;
        let bound = &b.proof.binding;
        let live = w.live.as_ref().context("missing state")?;
        let state = &live.state;
        let p = w.proposer.as_ref().context("missing log status")?;
        let base = pin.base();
        let installed = base
            .installed
            .and_then(|k| p.status_of(k))
            .context("unknown key")?;
        let base = Base {
            installed: Some(installed),
            ..base
        };
        let own = pin.own();
        ensure!(
            base.at == &state.position
                && pin.own().membership_key == bound.membership_key
                && nomination.is_none_or(|n| n.batch == state.batch
                    && n.position == state.position
                    && n.for_device(bound, own, now())),
            "obsolete nomination"
        );
        let r = &self.rooms[id];
        let eligible = r.opened
            && !r.closed
            && !r.shut_out
            && r.channel.as_ref().is_none_or(|c| !c.broken && !c.missing)
            && self.policy(id).trusted(&credential(own))
            && !state.excluded().any(|t| t.place == *own);
        let observations: HashMap<_, _> = state
            .proposals
            .iter()
            .filter_map(|q| {
                let leaf = q.target.place.leaf;
                self.keys.observation(id, leaf).map(|o| (leaf, o))
            })
            .collect();
        let checks = Checks::new(self, id, w, &w.rosters);
        let mut supported = std::collections::HashSet::new();
        for t in state.proposals.iter().map(|p| &p.target) {
            for e in state.available.iter().filter(|e| e.id == t.cause) {
                if checks.judge(&base, &t.place, &e.source, observations.get(&t.place.leaf))
                    == Judgment::Supported
                {
                    supported.insert((t.place.leaf, e.id));
                }
            }
        }
        let key = &self.rooms[id].key;
        match self.keys.carry_batch(key, &base, own, eligible, |a, e| {
            supported.contains(&(a.leaf, e.id))
        }) {
            Ok(draft) => {
                let out = b.submit(&self.keys, &draft)?;
                w.removing = Some((draft.attempt().clone(), base.occupied.to_vec()));
                Ok(out)
            }
            Err(e) => {
                if let Some(n) = nomination
                    && let Some(refusal) =
                        self.keys
                            .refuse_nomination(&b.proof, own, n, Reason::MissingProof)
                {
                    return Ok(vec![b.ask(Request::DueRefused { refusal })]);
                }
                Err(e)
            }
        }
    }
}
