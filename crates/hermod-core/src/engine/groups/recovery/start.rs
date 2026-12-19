//! A device without a surviving leaf may propose a fresh group. Keep
//! both bindings and all evidence on this exchange only. A destination
//! binding does not open a private room or authorize ordinary output.
use super::*;
use hermod_e2ee::round::restart::{self, Right};
use hermod_mls::coverage::{Frozen, Verified};
use hermod_proto::{
    binding::Attempt,
    control::Origin,
    restart::{
        Basis, Device as Recipient, RestartPage, RestartState, StartOver, approval, invitation,
    },
    wire::Change,
};

pub(in crate::engine::groups) struct Starting {
    saved: SavedHead,
    at: Position,
    reading: Option<Box<Reading>>,
    upload: Option<Box<Upload>>,
    review: Option<Box<Candidate>>,
    confirmed: bool,
    lists: Vec<String>,
    verified: Option<Verified>,
    waiting: bool,
}

struct Reading {
    state: RestartState,
    signed: Signed<RestartState>,
    place: Signed<Place>,
    issuer: ServerKey,
    tree: Option<Vec<u8>>,
    info: Option<Vec<u8>>,
    pages: Vec<Vec<u8>>,
}

impl Reading {
    fn next(&self) -> Option<&Manifest> {
        if self.tree.is_none() {
            return Some(&self.state.tree);
        }
        if self.info.is_none() {
            return Some(&self.state.sealed_info);
        }
        self.state.evidence.get(self.pages.len())
    }
    fn download(&self, w: &mut Exchange) -> Result<Option<Out>> {
        let Some(m) = self.next() else {
            return Ok(None);
        };
        let read = Download::start(
            m.clone(),
            &self.state.position,
            self.state.snapshot,
            m.object,
            w.bound()?.session(),
        )?;
        let out = w.ask(read.request())?;
        w.download = Some(read);
        Ok(Some(out))
    }

    /// Reconstruct the candidate roster only to compare it against
    /// every leaf of the authenticated OpenMLS public tree. Neither
    /// a count nor the host's claim that all leaves are due suffices.
    fn occupants(&self) -> Result<(Vec<Admission>, Head)> {
        let mut occupied = Vec::new();
        for bytes in &self.pages {
            let page: RestartPage = serde_json::from_slice(bytes)?;
            occupied.extend(page.proposals.into_iter().map(|p| p.target.place));
        }
        occupied.sort_by_key(|p| p.leaf);
        let anchor = occupied
            .iter()
            .find_map(|p| {
                self.state
                    .head
                    .open(&p.device_key)
                    .filter(|h| h.actor == *p)
            })
            .context("missing previous committer")?;
        Ok((occupied, anchor))
    }
}

impl Starting {
    pub(super) fn recover_upload(saved: SavedHead, draft: &Draft, b: &Bound) -> (Box<Self>, Out) {
        let at = Position {
            group: saved.group.clone(),
            epoch: saved.epoch,
            revision: draft.attempt().revision,
            control_revision: draft.attempt().control_revision,
        };
        let mut state = Self::begin(saved, at);
        let upload = Upload::new(draft);
        let ask = upload.ask(b);
        state.upload = Some(Box::new(upload));
        (Box::new(state), ask)
    }

    pub(in crate::engine::groups) fn at_position(&self, at: &Position) -> bool {
        self.at == *at
    }
    pub(in crate::engine::groups) fn installed(&self) -> u64 {
        self.saved.installed.generation
    }
    pub(in crate::engine::groups) fn begin(saved: SavedHead, at: Position) -> Self {
        Self {
            saved,
            at,
            reading: None,
            upload: None,
            review: None,
            waiting: false,
            verified: None,
            confirmed: false,
            lists: Vec::new(),
        }
    }
    fn old(&self) -> Result<&Reading> {
        self.reading.as_deref().context("missing frozen view")
    }
    fn ask(&self, w: &Exchange) -> Result<Out> {
        w.ask(Request::RestartState {
            position: self.at.clone(),
        })
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(in crate::engine::groups) fn start_if_held(
        &mut self,
        id: &str,
        w: &mut Exchange,
    ) -> Result<Option<Out>> {
        if w.waiting_for_start
            && let Some(s) = w.starting.as_ref()
        {
            return Ok(Some(s.ask(w)?));
        }
        let Some(live) = &w.live else { return Ok(None) };
        if !live.state.held || self.keys.checkpoint(id)?.is_some() {
            return Ok(None);
        }
        let Some(saved) = self.vault.group_heads.get(id) else {
            return Ok(None);
        };
        let at = &live.state.position;
        ensure!(
            saved.group == at.group
                && saved.conflict.is_none()
                && saved.channel.host == w.bound()?.host()
                && saved.epoch <= at.epoch,
            "missing previous head"
        );
        if saved.epoch != at.epoch || live.state.excluded().count() != saved.occupied {
            return Ok(None);
        }
        let start = Starting::begin(saved.clone(), at.clone());
        self.cancel_press_in(id);
        let out = start.ask(w)?;
        w.starting = Some(Box::new(start));
        Ok(Some(out))
    }

    pub(in crate::engine::groups) fn frozen_view(
        &mut self,
        w: &mut Exchange,
        signed: Signed<RestartState>,
        place: Signed<Place>,
        keys: &[ServerKey],
    ) -> Result<Out> {
        let s = w.starting.as_ref().context("unsolicited restart")?;
        let (issuer, state) = keys
            .iter()
            .find_map(|k| {
                signed
                    .open(&k.key)
                    .filter(|state| {
                        k.valid_at(now())
                            && k.origin(&s.saved.channel.host).issued(&state.issuer, now())
                    })
                    .map(|state| (k.clone(), state))
            })
            .context("unsigned frozen view")?;
        ensure!(
            s.reading.is_none()
                && w.download.is_none()
                && state.position == s.at
                && state.installed == s.saved.installed.generation
                && s.saved
                    .checks(&state.authority.channel, &s.at, state.head.digest())
                && !state.evidence.is_empty()
                && state.evidence.len() <= hermod_proto::objects::REPLAY_COMMITS
                && place
                    .open(&issuer.key)
                    .is_some_and(|p| p.authority == state.authority
                        && w.bound()
                            .is_ok_and(|b| b.proof.binding.challenge.account == p.account)),
            "different restart or claimant"
        );
        let reading = Box::new(Reading {
            state,
            signed,
            place,
            issuer,
            tree: None,
            info: None,
            pages: Vec::new(),
        });
        let out = reading.download(w)?.context("missing public tree")?;
        w.starting.as_mut().context("no start")?.reading = Some(reading);
        Ok(out)
    }

    pub(in crate::engine::groups) fn frozen_part(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        kind: Object,
        data: Vec<u8>,
    ) -> Result<Vec<Out>> {
        let mut s = w.starting.take().context("missing pending restart")?;
        let read = s.reading.as_mut().context("missing view")?;
        ensure!(
            read.next()
                .is_some_and(|m| m.object == kind && m.matches(&data)),
            "different restart part"
        );
        match kind {
            Object::PublicTree => read.tree = Some(data),
            Object::SealedInfo => read.info = Some(data),
            Object::RestartEvidence => read.pages.push(data),
            _ => anyhow::bail!("wrong restart object"),
        }
        let result = match read.download(w)? {
            Some(out) => vec![out],
            None => {
                // A replacement phone has no cached directory. A host
                // cannot establish that a list in its cause is current.
                let mut needed = std::collections::BTreeSet::new();
                for data in &read.pages {
                    let page: RestartPage = serde_json::from_slice(data)?;
                    for cause in page.causes {
                        if let Cause::Delisted { account, list } = cause.source
                            && account.address != self.address
                            && list
                                .open(&account.identity)
                                .is_some_and(|l| l.address == account.address)
                            && self.list_for(&account.address) != Some(&list)
                        {
                            needed.insert(account.address);
                        }
                    }
                }
                if needed.is_empty() {
                    self.prepare_start(key, w, &mut s)?
                } else {
                    s.lists = needed.into_iter().collect();
                    s.lists
                        .iter()
                        .filter_map(|a| self.lookup(a, true))
                        .collect()
                }
            }
        };
        w.starting = Some(s);
        Ok(result)
    }

    pub(in crate::engine) fn restart_listed(&mut self, address: &str) -> Vec<Out> {
        let mut wake = Vec::new();
        let mut out = Vec::new();
        for (id, r) in &mut self.rooms {
            if !r.closed
                && !r.shut_out
                && !r.group.expiring()
                && let (Some(b), Some(recovery)) = (&r.group.bound, &mut r.group.recovery)
            {
                out.extend(recovery.listed(b, address));
            }
            if let Some(s) = r.group.starting.as_mut()
                && s.lists.iter().any(|a| a == address)
            {
                s.lists.retain(|a| a != address);
                if s.lists.is_empty() && r.opened && !r.closed && !r.shut_out {
                    wake.push(id.clone());
                }
            }
        }
        for id in wake {
            let room = self.rooms.get_mut(&id).unwrap();
            let key = room.key.clone();
            let mut w = std::mem::take(&mut room.group);
            let mut s = w.starting.take().unwrap();
            if (w
                .live
                .as_ref()
                .is_some_and(|l| l.state.position == s.at && l.state.held)
                || (w.waiting_for_start
                    && s.reading.as_ref().is_some_and(|r| r.state.position == s.at)))
                && let Ok(next) = self.prepare_start(&key, &w, &mut s)
            {
                out.extend(next);
                w.starting = Some(s);
            }
            if let Some(room) = self.rooms.get_mut(&id) {
                room.group = w;
            }
        }
        out
    }

    fn prepare_start(&mut self, key: &RoomKey, w: &Exchange, s: &mut Starting) -> Result<Vec<Out>> {
        let id = &key.id();
        let read = s.old()?;
        let (occupied, head) = read.occupants()?;
        let logged = w.proposer.as_ref().context("no proposer lookup")?;
        let installed = logged
            .status_of(&s.saved.installed)
            .context("unknown installed key")?;
        let active = logged.active().context("no current proposer")?;
        let base = Base {
            at: &s.at,
            channel: &s.saved.channel,
            occupied: &occupied,
            installed: Some(installed),
            previous: Some((&read.state.head, &head)),
        };
        ensure!(
            self.authority(&base).as_ref() == Some(&read.state.authority)
                && self.vault.group_heads.get(id) == Some(&s.saved)
                && !self
                    .channel_rules(id)
                    .is_some_and(|p| !p.allows(&self.address)),
            "changed restart authority"
        );
        let origin = read.issuer.origin(&s.saved.channel.host);
        let frozen = read.frozen(&origin, &head)?;
        let recovery = restart::Recovery {
            old_room: key,
            base: &base,
            frozen: &frozen,
        };
        let mine = read.place.open(&origin.key.key).context("unknown place")?;
        let channel = &self.rooms[id]
            .channel
            .as_ref()
            .context("no channel")?
            .signed;
        let pin = &self
            .vault
            .channel_rosters
            .get(&hermod_proto::channel_key(&self.room_name(id)))
            .context("missing roster")?
            .pin;
        let own = w.bound()?;
        ensure!(
            mine.account == own.proof.binding.challenge.account
                && mine.authority == read.state.authority,
            "not our place"
        );
        match &mine.basis {
            Basis::Owner {
                assignment,
                acceptance,
            } => {
                ensure!(
                    self.domain == s.saved.channel.host
                        && mine.account.at_home(&self.domain)
                        && assignment.owner == mine.account
                        && !mine.listener
                        && mine.guest_until.is_none()
                        && *acceptance
                            == mine.authority.transition.unwrap_or(mine.authority.roster)
                        && self
                            .channel_admins(&self.room_name(id))
                            .iter()
                            .any(|a| a.level == Level::Owner
                                && a.address == mine.account.address
                                && a.key == mine.account.identity),
                    "wrong owner"
                );
                if !s.confirmed {
                    return Ok(vec![own.ask(Request::Ownership {
                        candidate: None,
                        offer: None,
                    })]);
                }
            }
            Basis::Admission {
                head,
                acceptance,
                place,
            } => ensure!(
                !mine.authority.private
                    && place.account == mine.account
                    && s.saved.public == Some((*head, *acceptance))
                    && !mine.listener
                    && mine.guest_until.is_none(),
                "unknown public place"
            ),
            Basis::Invitation { .. } => {
                let note = self.join_note(id);
                let accept = note.accept.as_ref().context("missing prior acceptance")?;
                let room = self
                    .rooms_back(id)
                    .into_iter()
                    .find(|r| accept.holds(r, &mine.account.identity))
                    .context("wrong acceptance")?;
                let facts = invitation::Invitation {
                    room,
                    note,
                    keep: None,
                };
                let accept = facts.note.accept.as_ref().context("missing acceptance")?;
                let ticket = facts.note.ticket.as_ref().context("missing ticket")?;
                let staff = channel
                    .admins_at(Some(pin), &s.saved.channel.host, true)
                    .context("unknown issuer")?;
                ensure!(
                    staff
                        .roster
                        .admins
                        .iter()
                        .any(|a| hermod_proto::same_address(&a.address, &ticket.by)
                            && Basis::invitation(
                                &facts.room,
                                &mine.account,
                                &a.key,
                                ticket,
                                accept
                            )
                            .as_ref()
                                == Some(&mine.basis))
                        && (!accept.listener || mine.listener)
                        && accept.at <= unix_now().saturating_add(hermod_proto::GUEST_ACCEPT_SKEW)
                        && (!accept.is_guest()
                            || i64::try_from(accept.until()).ok() == mine.guest_until)
                        && !self
                            .kicks_of(id, &self.address)
                            .iter()
                            .any(|k| k.at > ticket.made),
                    "missing continuing ticket"
                );
            }
        }
        let mut reasons = grants::Reasons {
            checks: Checks::new(self, id, w, &channel.rosters),
            observations: HashMap::new(),
            base: &base,
        };
        let right = Right {
            place: &mine,
            signed: &read.place,
            issuer: origin.key.key.as_slice().try_into()?,
            current: self.own_list.as_ref().context("missing current list")?,
        };
        let verified = recovery.verify(&self.keys, &mut reasons)?;
        let draft = if let Some(saved) = self
            .keys
            .saved_start(base.channel, &s.at.group)?
            .filter(|a| a.frozen == verified.frozen())
        {
            ensure!(
                saved.frozen == verified.frozen() && saved.previous == head,
                "different prepared start"
            );
            self.keys
                .draft(&saved.attempt.group.room)?
                .context("missing prepared start")?
        } else {
            self.keys
                .start_over(
                    &recovery,
                    &right,
                    active,
                    mine.authority.private,
                    &mut reasons,
                )?
                .1
        };
        ensure!(
            right.allows(&verified, &draft.actor().into(), now()),
            "excluded starter"
        );
        let upload = Upload::new(&draft);
        let ask = upload.ask(own);
        s.verified = Some(verified);
        s.upload = Some(Box::new(upload));
        Ok(vec![ask])
    }

    pub(in crate::engine::groups) fn start_owner(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        view: &hermod_proto::wire::OwnershipView,
    ) -> Result<Vec<Out>> {
        let mut s = w.starting.take().context("no start")?;
        let read = s.old()?;
        ensure!(
            s.upload.is_none()
                && !s.confirmed
                && view.head == read.state.authority
                && read.place.open(&read.issuer.key).is_some_and(
                    |p| matches!(p.basis,Basis::Owner{assignment,..} if assignment==view.assignment)
                ),
            "different holding"
        );
        s.confirmed = true;
        let out = self.prepare_start(key, w, &mut s)?;
        w.starting = Some(s);
        Ok(out)
    }
}

impl Reading {
    fn frozen<'a>(&'a self, origin: &'a Origin<'a>, head: &'a Head) -> Result<Frozen<'a>> {
        Ok(Frozen {
            origin,
            anchor: head,
            signed: &self.signed,
            tree: self.tree.as_deref().context("missing tree")?,
            sealed_info: self.info.as_deref().context("missing joining export")?,
            pages: &self.pages,
        })
    }
}

struct Upload {
    attempt: Attempt,
    actor: Admission,
    submission: Digest,
    bound: Option<Bound>,
    stage: Option<Digest>,
    approval: Option<Digest>,
    status: Option<Status>,
    anchor: Option<Anchor>,
}

impl Upload {
    fn new(d: &Draft) -> Self {
        Self {
            attempt: d.attempt().clone(),
            actor: d.actor().clone(),
            submission: d.submission(),
            bound: None,
            stage: None,
            approval: None,
            status: None,
            anchor: None,
        }
    }
    fn ask(&self, prior: &Bound) -> Out {
        prior.ask(Request::Challenge {
            room: self.attempt.group.room.clone(),
        })
    }
    fn draft(&self, device: &mut Device) -> Result<Draft> {
        device
            .draft(&self.attempt.group.room)?
            .filter(|d| {
                d.attempt() == &self.attempt
                    && d.submission() == self.submission
                    && d.actor() == &self.actor
            })
            .context("changed restart draft")
    }
    fn bound(&self) -> Result<&Bound> {
        self.bound
            .as_ref()
            .filter(|b| b.expires > now())
            .context("missing destination")
    }
    fn submit(&self, device: &mut Device) -> Result<Vec<Out>> {
        let draft = self.draft(device)?;
        self.bound()?.submit(device, &draft)
    }
}

struct Candidate {
    request: Signed<StartOver>,
    head: Signed<Head>,
    starter: Recipient,
    place: Signed<Place>,
}

impl Starting {
    pub(in crate::engine::groups) fn answers(&self, event: &Event) -> bool {
        let Some(u) = self.upload.as_deref() else {
            return matches!(event,Event::Ownership{view} if view.head.channel==self.saved.channel && !self.confirmed);
        };
        match event {
            Event::Challenge { challenge } => {
                u.bound.is_none() && challenge.room == u.attempt.group.room
            }
            Event::Bound { session, .. } => {
                u.bound.as_ref().is_some_and(|b| b.session() == *session)
            }
            Event::Received { request } => {
                u.stage == Some(*request) || u.approval == Some(*request)
            }
            Event::Status { status } => status.answers(&u.attempt, u.submission),
            Event::RestartReview {
                request, starter, ..
            } => {
                self.confirmed
                    && self.reading.as_ref().is_some_and(|r| {
                        request
                            .open(&starter.key)
                            .is_some_and(|a| a.frozen == r.signed.digest())
                    })
            }
            Event::RestartProof { headers, .. } => {
                u.anchor.is_some()
                    && self
                        .reading
                        .as_ref()
                        .is_some_and(|r| r.signed == headers.state)
            }
            _ => false,
        }
    }

    pub(in crate::engine::groups) fn channel(&self) -> &Channel {
        &self.saved.channel
    }

    pub(in crate::engine::groups) fn poll(&self, b: &Bound, device: &mut Device) -> Option<Out> {
        if self.reading.is_none() && self.upload.is_none() {
            return Some(b.ask(Request::State {
                room: self.at.group.room.clone(),
            }));
        }
        let u = self.upload.as_deref()?;
        if !self.waiting || self.review.is_some() {
            return None;
        }
        if self.confirmed && u.approval.is_none() {
            return Some(b.ask(Request::RestartReview {
                position: self.at.clone(),
            }));
        }
        let draft = u.draft(device).ok()?;
        let dest = u.bound().ok()?;
        Some(dest.ask(Request::Submit {
            mutation: draft.authorize(device, &dest.proof)?,
        }))
    }

    // Two eligible devices may race. The other candidate can win
    // without the host ever accepting our destination. Follow only
    // the exact old group over the old authenticated connection.
    pub(in crate::engine::groups) fn follow(&self, b: &Bound) -> Option<Out> {
        (self.waiting && !self.confirmed).then(|| {
            b.ask(Request::RestartFollow {
                channel: self.saved.channel.clone(),
                previous: self.at.group.clone(),
            })
        })
    }

    fn binding(
        &mut self,
        w: &Exchange,
        device: &mut Device,
        home: &str,
        ch: &Challenge,
        list: &SignedDeviceList,
    ) -> Result<Out> {
        let u = self.upload.as_mut().context("unexpected challenge")?;
        let b = w.bound()?;
        ensure!(
            ch.hub == b.host()
                && ch.home == home
                && ch.account == u.actor.account
                && ch.room == u.attempt.group.room
                && ch.account == b.proof.binding.challenge.account
                && ch.expires > now()
                && ch.expires <= now() + hermod_proto::binding::CHALLENGE_SECONDS + CLOCK_LEEWAY,
            "different restart challenge"
        );
        let (proof, _) = Signer::Existing(u.actor.clone()).prove(device, &ch.hub, ch, list)?;
        let out = b.ask(Request::Bind {
            proof: Box::new(proof.clone()),
        });
        u.bound = Some(Bound { proof, expires: 0 });
        Ok(out)
    }

    fn bound(
        &mut self,
        w: &Exchange,
        device: &mut Device,
        session: Id,
        expires: i64,
    ) -> Result<Vec<Out>> {
        let u = self.upload.as_mut().context("unexpected binding")?;
        let draft = u.draft(device)?;
        let dest = u.bound.as_mut().context("no pending binding")?;
        let ch = &dest.proof.binding.challenge;
        ensure!(
            dest.expires == 0 && ch.session == session && ch.expires == expires && now() < expires,
            "stale destination"
        );
        dest.expires = expires;
        if w.recovery.is_some() {
            return Ok(vec![dest.ask(Request::Status {
                attempt: u.attempt.clone(),
                submission: u.submission,
            })]);
        }
        if u.attempt.group.room == self.at.group.room {
            return dest.submit(device, &draft);
        }
        let ask = device.stage_restart(&w.bound()?.proof, &dest.proof, &draft)?;
        let Request::StageRestart { ref signed, .. } = ask else {
            anyhow::bail!("missing stage")
        };
        u.stage = Some(signed.digest());
        Ok(vec![dest.ask(ask)])
    }

    fn received(&mut self, device: &mut Device, request: Digest) -> Result<Vec<Out>> {
        let u = self.upload.as_mut().context("unexpected reply")?;
        if u.stage == Some(request) {
            u.stage = None;
            return u.submit(device);
        }
        ensure!(u.approval == Some(request), "different approval");
        u.approval = None;
        self.waiting = false;
        // The Owner may have approved a different starter's request.
        // Only that device can submit the exact approved mutation.
        let draft = u.draft(device)?;
        if self.review.take().is_some_and(|c| c.head == *draft.head()) {
            return u.submit(device);
        }
        Ok(Vec::new())
    }

    fn status(&mut self, w: &Exchange, device: &mut Device, status: Status) -> Result<Vec<Out>> {
        let u = self.upload.as_mut().context("unexpected status")?;
        ensure!(
            status.answers(&u.attempt, u.submission),
            "different restart attempt"
        );
        match status.outcome {
            Outcome::Accepted | Outcome::Committed => {
                self.waiting = false;
                u.status = Some(status);
                Ok(vec![w.ask(Request::RestartFollow {
                    channel: self.saved.channel.clone(),
                    previous: self.at.group.clone(),
                })?])
            }
            Outcome::Pending => Ok(Vec::new()),
            Outcome::Unknown => u.submit(device),
            Outcome::Rejected { .. } => {
                ensure!(device.settle(&status)?, "unconfirmed rejection");
                anyhow::bail!("restart rejected")
            }
        }
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(in crate::engine::groups) fn start_answer(
        &mut self,
        key: &RoomKey,
        w: &mut Exchange,
        event: Event,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        if let Event::Ownership { view } = event {
            return self.start_owner(key, w, &view);
        }
        let mut s = w.starting.take().context("unrelated restart")?;
        let result = match event {
            Event::Challenge { challenge } => vec![s.binding(
                w,
                &mut self.keys,
                &self.domain,
                &challenge,
                self.own_list.as_ref().context("missing current list")?,
            )?],
            Event::Bound { session, expires } => s.bound(w, &mut self.keys, session, expires)?,
            Event::Received { request } => s.received(&mut self.keys, request)?,
            Event::Status { status } if w.recovery.is_some() => {
                return self.restore_accepted(key, w, keys, Some(&status));
            }
            Event::Status { status } => s.status(w, &mut self.keys, *status)?,
            Event::WaitingForOwner { position, owner } => {
                ensure!(
                    s.at == position
                        && s.upload.is_some()
                        && self
                            .channel_admins(&self.room_name(&key.id()))
                            .iter()
                            .any(|a| a.level == Level::Owner
                                && a.address == owner.address
                                && a.key == owner.identity),
                    "unexpected owner"
                );
                self.cancel_press_in(&key.id());
                let first = !s.waiting;
                s.waiting = true;
                if s.confirmed {
                    vec![w.ask(Request::RestartReview { position })?]
                } else {
                    if first {
                        let name = self.room_name(&key.id());
                        let who = self.display(&owner.address);
                        self.say(format!(
                            "{name} is waiting for {who} to come back online to start it again."
                        ));
                    }
                    Vec::new()
                }
            }
            Event::RestartReview {
                request,
                head,
                starter,
                place,
            } => {
                let candidate = Box::new(Candidate {
                    request,
                    head,
                    starter,
                    place,
                });
                s.review = Some(candidate);
                self.review_start(&key.id(), w, &mut s, None)?
            }
            Event::Restarted { receipt } => {
                let accepted = keys
                    .iter()
                    .find_map(|k| {
                        receipt
                            .open(&k.key)
                            .filter(|a| k.origin(&s.saved.channel.host).issued(&a.issuer, now()))
                    })
                    .context("untrusted restart receipt")?;
                if !s
                    .upload
                    .as_ref()
                    .is_some_and(|u| u.status.is_some() && u.attempt == accepted.attempt)
                {
                    w.following = Some(s.saved.channel.clone());
                    return self.restarted(key, w, receipt, keys);
                }
                vec![self.start_receipt(&key.id(), w, &mut s, receipt, keys)?]
            }
            Event::RestartProof { headers, .. } => {
                return self.install_start(key, w, &mut s, headers, keys);
            }
            _ => anyhow::bail!("unexpected restart event"),
        };
        w.starting = Some(s);
        Ok(result)
    }

    pub(super) fn restart_admission(
        &mut self,
        id: &str,
        w: &mut Exchange,
        scope: &invitation::Scope,
        facts: &invitation::Invitation,
    ) -> Result<Vec<Out>> {
        let mut s = w.starting.take().context("missing pending review")?;
        let out = self.review_start(id, w, &mut s, Some((scope, facts)))?;
        w.starting = Some(s);
        Ok(out)
    }

    fn review_start(
        &mut self,
        id: &str,
        w: &mut Exchange,
        s: &mut Starting,
        facts: Option<(&invitation::Scope, &invitation::Invitation)>,
    ) -> Result<Vec<Out>> {
        let read = s.old()?;
        let c = s.review.as_ref().context("missing starter")?;
        let verified = s.verified.as_ref().context("missing coverage")?;
        let origin = read.issuer.origin(&s.saved.channel.host);
        let own = read
            .place
            .open(&origin.key.key)
            .context("missing assignment")?;
        let Basis::Owner { ref assignment, .. } = own.basis else {
            anyhow::bail!("not the owner")
        };
        let candidate = c
            .request
            .checks(
                &read.signed,
                &read.state,
                &origin,
                &c.starter,
                &c.place,
                true,
            )
            .context("different restart")?;
        let first = c.head.open(&c.starter.key).context("unknown signer")?;
        ensure!(
            s.confirmed
                && s.waiting
                && assignment.owner == w.bound()?.proof.binding.challenge.account
                && self.vault.group_heads.get(id) == Some(&s.saved)
                && first.attempt == candidate.create.attempt
                && Recipient::from(&first.actor) == c.starter
                && !self
                    .channel_rules(id)
                    .is_some_and(|p| !p.allows(&c.starter.account.address)),
            "untrusted restart request"
        );
        let place = c
            .place
            .open(&origin.key.key)
            .context("unsigned starter place")?;
        let list = self.list_for(&c.starter.account.address);
        let policy = self.policy(id);
        let member = credential(&first.actor);
        if list.is_none() || !policy.known(&member) {
            let requests = self.lookup_members(&[member]);
            s.review = None;
            return Ok(requests);
        }
        ensure!(
            policy.trusted(&member) && !self.refreshing.contains(&member.address),
            "untrusted starter"
        );
        let right = Right {
            place: &place,
            signed: &c.place,
            issuer: origin.key.key.as_slice().try_into()?,
            current: list.context("no current list")?,
        };
        ensure!(
            place.authority == read.state.authority && right.allows(verified, &c.starter, now()),
            "starter is excluded"
        );
        let channel = &self.rooms[id]
            .channel
            .as_ref()
            .context("missing channel")?
            .signed;
        let pin = &self
            .vault
            .channel_rosters
            .get(&hermod_proto::channel_key(&self.room_name(id)))
            .context("missing roster")?
            .pin;
        match place.basis {
            Basis::Owner { .. } => ensure!(place == own, "different owner"),
            Basis::Invitation { proof } => {
                let scope = invitation::Scope {
                    channel: s.saved.channel.clone(),
                    previous: s.at.group.clone(),
                    frozen: verified.frozen(),
                    attempt: first.attempt.clone(),
                    place: proof,
                    review: invitation::Review::Approval {
                        start: c.request.digest(),
                    },
                };
                let Some((ask, facts)) = facts else {
                    return Ok(vec![Inquiry::begin(&self.keys, w, scope, None)?]);
                };
                ensure!(
                    ask == &scope
                        && self.check_invitation(
                            id,
                            (channel, pin),
                            &read.state,
                            &place,
                            facts,
                            &scope
                        ),
                    "unproven continuing place"
                );
            }
            Basis::Admission { .. } => anyhow::bail!("public admission in a private channel"),
        }
        let review = approval::Review {
            channel,
            assignment,
            state: &read.state,
            frozen: verified.frozen(),
            request: &c.request,
            next: &c.head,
            starter: &c.starter,
        };
        let approval = self
            .keys
            .secret()
            .and_then(|secret| secret.approve_restart(&review))
            .context("different policy")?;
        s.upload.as_mut().context("no pending start")?.approval = Some(approval.decision.digest());
        Ok(vec![w.ask(Request::ApproveRestart { approval })?])
    }

    fn start_receipt(
        &self,
        id: &str,
        w: &Exchange,
        s: &mut Starting,
        receipt: Signed<Restarted>,
        keys: &[ServerKey],
    ) -> Result<Out> {
        let host = w.bound()?.host();
        let result = keys
            .iter()
            .find_map(|k| {
                receipt
                    .open(&k.key)
                    .filter(|r| k.origin(host).issued(&r.issuer, now()))
            })
            .context("unsigned restart result")?;
        let read = s.old()?;
        let (_, head) = read.occupants()?;
        let pin = if read.state.authority.private {
            Some(
                self.vault
                    .channel_rosters
                    .get(&hermod_proto::channel_key(&self.room_name(id)))
                    .context("missing roster")?
                    .pin
                    .clone(),
            )
        } else {
            None
        };
        let u = s.upload.as_mut().context("missing upload")?;
        ensure!(
            s.saved.channel == result.channel
                && s.saved.head == result.previous
                && u.attempt == result.attempt
                && u.status.is_some(),
            "unsettled or different attempt"
        );
        let anchor = Anchor {
            previous: head,
            receipt,
            pin,
        };
        ensure!(anchor.matches(host, &u.attempt), "unrelated result");
        let out = w.ask(Request::RestartProof {
            attempt: u.attempt.clone(),
            anchor: Box::new(anchor.clone()),
        })?;
        u.anchor = Some(anchor);
        Ok(out)
    }

    fn install_start(
        &mut self,
        key: &RoomKey,
        w: &Exchange,
        s: &mut Starting,
        headers: Box<RestartHeaders>,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let host = w.bound()?.host();
        let read = s.old()?;
        let u = s.upload.as_deref().context("unrelated result")?;
        let anchor = u.anchor.as_ref().context("missing restart receipt")?;
        let status = u.status.as_ref().context("not committed")?;
        let draft = u.draft(&mut self.keys)?;
        let Change::StartOver { request, head, .. } = draft.change()? else {
            anyhow::bail!("wrong draft")
        };
        ensure!(
            anchor.verify(host, &u.attempt, &headers, keys, now())
                && headers.head == head
                && headers.request == request
                && headers.state == read.signed
                && headers.place == read.place
                && headers.starter == Recipient::from(&u.actor)
                && self.vault.group_heads.get(&key.id()) == Some(&s.saved),
            "different activation"
        );
        let (accepted, origin) = keys
            .iter()
            .find_map(|k| {
                anchor
                    .receipt
                    .open(&k.key)
                    .filter(|r| k.origin(host).issued(&r.issuer, now()))
                    .map(|r| (r, k.origin(host)))
            })
            .context("no signed receipt")?;
        let next = self.keys.restart_room(&u.attempt)?;
        let verified = s.verified.as_ref().context("unverified exclusions")?;
        let fresh = if let Some(control) = headers.control.as_deref() {
            let pin = anchor.pin.as_ref().context("missing private pin")?;
            let mine = read
                .place
                .open(&read.issuer.key)
                .context("missing starter admission")?;
            let reviewer = match &mine.basis {
                Basis::Owner { assignment, .. } => {
                    ensure!(s.confirmed, "unverified assignment");
                    approval::Reviewer::Owner(assignment)
                }
                _ => approval::Reviewer::Member(pin),
            };
            let review = approval::Review {
                channel: &control.previous,
                assignment: reviewer,
                state: &read.state,
                frozen: verified.frozen(),
                request: &request,
                next: &head,
                starter: &headers.starter,
            };
            let fresh = review.verify(&control.approval).context("changed policy")?;
            let transition = hermod_e2ee::grant::Transition {
                channel: &control.previous,
                reviewer,
                approval: &control.approval,
                verified,
                receipt: &anchor.receipt,
                origin: &origin,
                start: &request,
                next: &head,
                starter: &u.actor,
            };
            ensure!(
                self.keys.settle_private_restart(status, &transition)?,
                "missing approval"
            );
            Some(fresh)
        } else {
            ensure!(
                !read.state.authority.private && next == *key && self.keys.settle(status)?,
                "unconfirmed public restart"
            );
            None
        };
        let out = self.activate_restart(key, &next, &accepted, fresh, true)?;
        if let Some(pin) = anchor.pin.clone() {
            let service = Service::started(
                headers,
                pin,
                anchor.receipt.clone(),
                accepted,
                u.actor.clone(),
                s.verified.take().context("missing coverage")?,
            );
            self.kept.granting.insert(next.id(), service);
        }
        self.restart_edits
            .push((u.attempt.clone(), self.edits.len()));
        Ok(out)
    }

    pub(in crate::engine) fn restarts_saved(&mut self, saved: usize) {
        let mut retry = false;
        self.restart_edits.retain_mut(|(attempt, index)| {
            *index = index.saturating_sub(saved);
            if *index > 0
                || !self
                    .vault
                    .room_floors
                    .get(&attempt.group.room)
                    .is_some_and(|p| p.group == attempt.group)
            {
                return true;
            }
            if self.keys.restart_saved(attempt).is_ok() {
                return false;
            }
            retry = true;
            true
        });
        if retry {
            self.say("This device will finish saving the restart when it reconnects.");
        }
    }
}
