//! Read marks: how far the account has read and heard each conversation,
//! shared by its devices (see the read state proposal).
//!
//! Whether a voice message was heard, or a text message read, is kept on
//! each device in its history (`heard` and `read`). Without more, a turn
//! heard on the laptop is missed on the phone. So the account keeps one
//! record of its own, sealed with a key only its devices have, apart
//! from the vault: for each room, every text message numbered up to
//! `read` is read and every voice message numbered up to `heard` is
//! heard, with single items above those kept one by one. The numbers are
//! those of the account's own server, the same on all its devices.
//!
//! Each change is an [`Edit`], applied here at once and replayed on the
//! newest copy when another device saved first, as the vault's edits
//! are. Edits that only move forward give the same result in any order.
//! Marking unread raises the room's `generation`, and a forward edit made
//! before it is dropped. The marks are saved at most every
//! [`GATHER`], at once for a mark the person asked for, and when the app
//! goes to the background or quits.
//!
//! The marks are copied into the history as they come: what they cover
//! is read or heard here too. A room whose `generation` went up loses that for
//! what they no longer cover.
//!
//! While another of the account's devices is connected, what this one
//! reads or hears also goes to it in a read note, [`NOTE_GATHER`] after:
//! the forward edits ([`Edit::Through`], [`Edit::One`]), sealed with the
//! marks' key and passed on by the server, which keeps nothing. They are
//! applied there at once, and not saved: this device saves them in its
//! marks. Every other edit is a mark the person asked for, saved at once,
//! so the others fetch it at once anyway. A device that was not
//! connected learns all of it from the marks.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use hermod_proto::{ClientMessage, Target};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::{Event, Out, Session, account};
use crate::audio::Tone;

/// How long changes are gathered before they are saved.
pub(super) const GATHER: Duration = Duration::from_secs(10);
/// How long a mark the person asked for can be undone.
pub(super) const UNDO_FOR: Duration = Duration::from_secs(10);
/// How long after a conversation catches up the summary of what waits
/// is said: by then the others have caught up too.
const SUMMARY_WAIT: Duration = Duration::from_secs(2);
/// Most items kept one by one above a room's position, of each kind:
/// past it the lowest go, and show as unread or missed elsewhere.
pub(super) const MOST_SINGLE: usize = 64;
/// How long what was read or heard is gathered before a read note goes
/// to the account's other devices: what is read in a run goes in one, and
/// the server learns less of when.
pub(super) const NOTE_GATHER: Duration = Duration::from_secs(2);

/// Text or voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    Voice,
}

impl Kind {
    /// The history's number for the kind.
    pub(crate) fn number(self) -> i64 {
        match self {
            Kind::Text => 0,
            Kind::Voice => 1,
        }
    }
}

/// How far the account has read and heard one room.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RoomMarks {
    /// Goes up when the room is marked unread, or its numbers start over.
    #[serde(default, rename = "gen")]
    pub generation: u32,
    /// Every text message numbered up to this is read.
    #[serde(default)]
    pub read: u64,
    /// Every voice message numbered up to this is heard.
    #[serde(default)]
    pub heard: u64,
    /// Text messages above `read` read one by one.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub read_also: BTreeSet<u64>,
    /// Voice messages above `heard` heard one by one.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub heard_also: BTreeSet<u64>,
}

impl RoomMarks {
    pub(crate) fn position(&self, kind: Kind) -> u64 {
        match kind {
            Kind::Text => self.read,
            Kind::Voice => self.heard,
        }
    }

    pub(crate) fn also(&self, kind: Kind) -> &BTreeSet<u64> {
        match kind {
            Kind::Text => &self.read_also,
            Kind::Voice => &self.heard_also,
        }
    }

    fn parts(&mut self, kind: Kind) -> (&mut u64, &mut BTreeSet<u64>) {
        match kind {
            Kind::Text => (&mut self.read, &mut self.read_also),
            Kind::Voice => (&mut self.heard, &mut self.heard_also),
        }
    }

    /// Whether item `seq` of `kind` is read or heard. An item with no
    /// number (0) is never covered: it is this device's alone.
    pub(crate) fn covers(&self, kind: Kind, seq: u64) -> bool {
        seq > 0 && (seq <= self.position(kind) || self.also(kind).contains(&seq))
    }

    /// Single items at or below the position go, and past
    /// [`MOST_SINGLE`] the lowest.
    fn tidy(&mut self) {
        for kind in [Kind::Text, Kind::Voice] {
            let (position, also) = self.parts(kind);
            let position = *position;
            also.retain(|seq| *seq > position);
            while also.len() > MOST_SINGLE {
                also.pop_first();
            }
        }
    }
}

/// The account's read marks, as sealed for its devices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReadMarks {
    /// Goes up with every save.
    #[serde(default)]
    pub counter: u64,
    /// By room id.
    #[serde(default)]
    pub rooms: BTreeMap<String, RoomMarks>,
}

/// A change to the read marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Edit {
    /// Everything of `kind` up to `seq` is read or heard, as seen at
    /// generation `generation`.
    Through {
        room: String,
        kind: Kind,
        seq: u64,
        generation: u32,
    },
    /// Item `seq` of `kind` is read or heard, as seen at generation `generation`.
    One {
        room: String,
        kind: Kind,
        seq: u64,
        generation: u32,
    },
    /// The room is unread again from item `from`, text and voice.
    Unread { room: String, from: u64 },
    /// The room's marks go back to `to`, as an undo does.
    Restore { room: String, to: RoomMarks },
    /// The room's numbers started over: so do its marks.
    Reset { room: String },
    /// The room is gone from the account.
    Forget { room: String },
}

/// A forward edit as a read note carries it: whether it is
/// [`Edit::Through`] (0) or [`Edit::One`] (1), the room, the kind's number,
/// the item's number and the generation.
type NoteEdit = (u8, String, u8, u64, u32);

impl Edit {
    fn to_note(&self) -> Option<NoteEdit> {
        match self {
            Edit::Through {
                room,
                kind,
                seq,
                generation,
            } => Some((0, room.clone(), kind.number() as u8, *seq, *generation)),
            Edit::One {
                room,
                kind,
                seq,
                generation,
            } => Some((1, room.clone(), kind.number() as u8, *seq, *generation)),
            _ => None,
        }
    }

    fn from_note((what, room, kind, seq, generation): NoteEdit) -> Option<Edit> {
        let kind = match kind {
            0 => Kind::Text,
            1 => Kind::Voice,
            _ => return None,
        };
        match what {
            0 => Some(Edit::Through {
                room,
                kind,
                seq,
                generation,
            }),
            1 => Some(Edit::One {
                room,
                kind,
                seq,
                generation,
            }),
            _ => None,
        }
    }
}

/// `edits`, the forward ones, as the plaintexts of as few read notes as
/// they fit in, each at most `room` bytes. Of the positions in one room
/// and kind only the highest goes.
pub(crate) fn note_plaintexts(edits: &[Edit], room: usize) -> Vec<Vec<u8>> {
    let mut wanted: Vec<NoteEdit> = Vec::new();
    for note in edits.iter().filter_map(Edit::to_note) {
        if note.0 == 0
            && let Some(same) = wanted
                .iter_mut()
                .find(|w| w.0 == 0 && w.1 == note.1 && w.2 == note.2)
        {
            same.3 = same.3.max(note.3);
            same.4 = same.4.max(note.4);
            continue;
        }
        if !wanted.contains(&note) {
            wanted.push(note);
        }
    }
    let mut notes = Vec::new();
    let mut current: Vec<NoteEdit> = Vec::new();
    for note in wanted {
        current.push(note);
        let fits = serde_json::to_vec(&current).is_ok_and(|v| v.len() <= room);
        if !fits {
            let last = current.pop();
            if !current.is_empty() {
                notes.extend(serde_json::to_vec(&current).ok());
            }
            current = last.into_iter().collect();
            if serde_json::to_vec(&current).is_ok_and(|v| v.len() > room) {
                // A room named too long for a note: the marks bring it.
                current.clear();
            }
        }
    }
    if !current.is_empty() {
        notes.extend(serde_json::to_vec(&current).ok());
    }
    notes
}

/// The edits in a read note's plaintext.
pub(crate) fn note_edits(plain: &[u8]) -> Vec<Edit> {
    serde_json::from_slice::<Vec<NoteEdit>>(plain)
        .unwrap_or_default()
        .into_iter()
        .filter_map(Edit::from_note)
        .collect()
}

impl ReadMarks {
    pub(crate) fn covers(&self, room: &str, kind: Kind, seq: u64) -> bool {
        self.rooms.get(room).is_some_and(|r| r.covers(kind, seq))
    }

    pub(crate) fn generation(&self, room: &str) -> u32 {
        self.rooms.get(room).map_or(0, |r| r.generation)
    }

    pub(crate) fn apply(&mut self, edit: &Edit) {
        match edit {
            Edit::Through {
                room,
                kind,
                seq,
                generation,
            } => {
                let marks = self.rooms.entry(room.clone()).or_default();
                if marks.generation > *generation {
                    return;
                }
                let (position, _) = marks.parts(*kind);
                *position = (*position).max(*seq);
                marks.tidy();
            }
            Edit::One {
                room,
                kind,
                seq,
                generation,
            } => {
                let marks = self.rooms.entry(room.clone()).or_default();
                if marks.generation > *generation || *seq == 0 {
                    return;
                }
                let (_, also) = marks.parts(*kind);
                also.insert(*seq);
                marks.tidy();
            }
            Edit::Unread { room, from } => {
                let marks = self.rooms.entry(room.clone()).or_default();
                marks.generation += 1;
                let below = from.saturating_sub(1);
                for kind in [Kind::Text, Kind::Voice] {
                    let (position, also) = marks.parts(kind);
                    *position = (*position).min(below);
                    also.retain(|seq| seq < from);
                }
                marks.tidy();
            }
            Edit::Restore { room, to } => {
                let marks = self.rooms.entry(room.clone()).or_default();
                let generation = marks.generation.max(to.generation) + 1;
                *marks = to.clone();
                marks.generation = generation;
                marks.tidy();
            }
            Edit::Reset { room } => {
                let marks = self.rooms.entry(room.clone()).or_default();
                *marks = RoomMarks {
                    generation: marks.generation + 1,
                    ..RoomMarks::default()
                };
            }
            Edit::Forget { room } => {
                self.rooms.remove(room);
            }
        }
    }
}

/// What was marked by a mark the person asked for, to undo it.
pub(super) struct Undo {
    pub until: Instant,
    /// Each room's marks before.
    pub rooms: Vec<(String, RoomMarks)>,
}

/// The words for the summary of what waits after catching up, or `None`
/// with nothing to say. Each list is by conversation.
pub(crate) fn summary_words(voice: &[(String, u32)], text: &[(String, u32)]) -> Option<String> {
    fn part(list: &[(String, u32)], one: &str, many: &str) -> Option<String> {
        let mut said = Vec::new();
        for (i, (name, n)) in list.iter().enumerate() {
            said.push(if i == 0 {
                format!("{n} {} in {name}", if *n == 1 { one } else { many })
            } else {
                format!("{n} in {name}")
            });
        }
        (!said.is_empty()).then(|| said.join(", "))
    }
    let parts: Vec<String> = [
        part(voice, "missed voice message", "missed voice messages"),
        part(text, "new message", "new messages"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| format!("Caught up: {}.", parts.join(". ")))
}

impl<M: super::Mic, S: super::Speaker> Session<'_, M, S> {
    // --- keeping and saving ------------------------------------------------

    /// Changes the marks here and saves them in a while; what was read
    /// or heard also goes to the account's other devices connected now.
    pub(super) fn mark(&mut self, edit: Edit) {
        self.read_marks.apply(&edit);
        if let Edit::Through { room, kind, .. } = &edit {
            // The position as it now stands: an edit behind it moves nothing.
            let seq = self
                .read_marks
                .rooms
                .get(room)
                .map_or(0, |m| m.position(*kind));
            self.receipt_moved(room, *kind, seq);
        }
        if self.others_connected && matches!(edit, Edit::Through { .. } | Edit::One { .. }) {
            self.read_notes.push(edit.clone());
            if self.read_notes_at.is_none() {
                self.read_notes_at = Some(Instant::now() + NOTE_GATHER);
            }
        }
        self.read_marks_edits.push(edit);
        if self.read_marks_at.is_none() {
            self.read_marks_at = Some(Instant::now() + GATHER);
        }
    }

    /// Sends what was gathered for the account's other devices.
    pub(super) fn send_read_notes(&mut self) -> Vec<Out> {
        self.read_notes_at = None;
        let edits = std::mem::take(&mut self.read_notes);
        let Some(secret) = self.keys.secret() else {
            return Vec::new();
        };
        if !self.others_connected {
            return Vec::new();
        }
        note_plaintexts(&edits, hermod_e2ee::AccountSecret::MARKS_NOTE_ROOM)
            .iter()
            .filter_map(|plain| secret.seal_marks_note(plain))
            .map(|data| account(ClientMessage::MarksNote { data }))
            .collect()
    }

    /// Whether another of the account's devices is connected: read notes
    /// go only while one is.
    pub(super) fn set_others_connected(&mut self, others: bool) {
        self.others_connected = others;
        if !others {
            self.read_notes.clear();
            self.read_notes_at = None;
        }
    }

    /// What another of the account's devices read or heard a moment ago:
    /// followed here at once. Not saved: that device saves it.
    pub(super) fn got_read_note(&mut self, data: &[u8]) {
        let Some(secret) = self.keys.secret() else {
            return;
        };
        let plain = match secret.open_marks_note(data) {
            Ok(plain) => plain,
            Err(e) => {
                tracing::debug!("a read note that does not open: {e:#}");
                return;
            }
        };
        let edits = note_edits(&plain);
        if edits.is_empty() || !self.read_marks_loaded {
            return;
        }
        for edit in edits {
            let (Edit::Through { room, .. } | Edit::One { room, .. }) = &edit else {
                continue;
            };
            let room = room.clone();
            let before = self.read_marks.rooms.get(&room).cloned();
            self.read_marks.apply(&edit);
            self.marks_to_history(&room, Some(&before.unwrap_or_default()));
        }
        self.missed_changed();
        self.unread_changed();
    }

    /// Whether marks wait to be saved.
    pub(super) fn marks_pending(&self) -> bool {
        self.read_marks_loaded && !self.read_marks_edits.is_empty()
    }

    /// Saves the marks gathered, unless a save is on its way.
    pub(super) fn save_marks(&mut self) -> Vec<Out> {
        if self.read_marks_saving.is_some()
            || self.read_marks_edits.is_empty()
            || !self.read_marks_loaded
        {
            return Vec::new();
        }
        let Some(secret) = self.keys.secret() else {
            return Vec::new();
        };
        self.read_marks.counter += 1;
        let Ok(plain) = serde_json::to_vec(&self.read_marks) else {
            self.read_marks.counter -= 1;
            self.read_marks_at = None;
            self.say(
                "Could not prepare your read positions to save. Your changes have not synced.",
            );
            return Vec::new();
        };
        let data = secret.seal_marks(&plain);
        let Some(due) = super::save_deadline(data.len(), hermod_proto::MAX_MARKS, Instant::now())
        else {
            self.read_marks.counter -= 1;
            self.read_marks_at = None;
            self.say("The list of messages you have read is too large to save. Read positions have not synced.");
            return vec![];
        };
        self.read_marks_saving = Some(super::PendingSave {
            count: self.read_marks_edits.len(),
            due,
        });
        self.read_marks_at = None;
        vec![account(ClientMessage::MarksPut {
            version: self.read_marks_version,
            data,
        })]
    }

    /// When something of the read state is next due: a save, or the
    /// summary after catching up.
    pub(super) fn read_state_due(&self) -> Option<Instant> {
        [self.read_marks_at, self.summary_at, self.read_notes_at]
            .into_iter()
            .flatten()
            .min()
    }

    pub(super) fn read_state_tick(&mut self) -> Vec<Out> {
        let now = Instant::now();
        if self.summary_at.is_some_and(|at| at <= now) {
            self.summary_at = None;
            self.say_summary();
            // A run of contacts' missed voice messages due about now
            // waits its while after this ([`Session::auto_play_due`]), or
            // goes, if it may not start now: put off, it would start once
            // the device hears again.
            let wait = now + super::messages::AUTO_PLAY_WAIT;
            if self.auto_play_at.is_some_and(|at| at < wait) {
                self.auto_play_at = self.auto_play_may().then_some(wait);
            }
        }
        let mut out = Vec::new();
        if self.read_notes_at.is_some_and(|at| at <= now) {
            out.extend(self.send_read_notes());
        }
        if self.read_marks_at.is_some_and(|at| at <= now) {
            self.read_marks_at = None;
            out.extend(self.save_marks());
        }
        out
    }

    /// The marks the server has, at login, after another device saved,
    /// or when ours lost to another's: our edits not saved yet go on top.
    pub(super) fn got_marks(&mut self, version: u64, data: Option<Vec<u8>>) -> Vec<Out> {
        self.read_marks_version = version;
        self.read_marks_saving = None;
        let opened = data.and_then(|sealed| {
            let secret = self.keys.secret()?;
            match secret.open_marks(&sealed) {
                Ok(plain) => match serde_json::from_slice::<ReadMarks>(&plain) {
                    Ok(marks) => Some(marks),
                    Err(e) => {
                        tracing::warn!("read marks that open and cannot be read: {e}");
                        None
                    }
                },
                Err(e) => {
                    // As after the account's keys changed: ours replace them.
                    tracing::warn!("read marks that do not open: {e:#}");
                    None
                }
            }
        });
        let mut marks = opened.unwrap_or_default();
        for edit in &self.read_marks_edits {
            marks.apply(edit);
        }
        let before = std::mem::replace(&mut self.read_marks, marks);
        let first = !std::mem::replace(&mut self.read_marks_loaded, true);
        let rooms: BTreeSet<String> = before
            .rooms
            .keys()
            .chain(self.read_marks.rooms.keys())
            .cloned()
            .collect();
        for room in rooms {
            self.marks_to_history(&room, before.rooms.get(&room));
        }
        let mut out = Vec::new();
        if first {
            // Rooms that opened before the marks came catch up now.
            let waiting: Vec<String> = self
                .rooms
                .iter()
                .filter(|(_, r)| r.opened && r.secured && !r.caught_up)
                .map(|(id, _)| id.clone())
                .collect();
            for id in waiting {
                out.extend(self.catch_up(&id));
            }
        }
        self.missed_changed();
        self.unread_changed();
        if !self.read_marks_edits.is_empty() && self.read_marks_at.is_none() {
            // Lost to another device's save: ours go again now.
            out.extend(self.save_marks());
        }
        out
    }

    /// Our save was kept.
    pub(super) fn marks_saved(&mut self, version: u64) -> Vec<Out> {
        self.read_marks_version = version;
        if let Some(super::PendingSave { count: n, .. }) = self.read_marks_saving.take() {
            self.read_marks_edits
                .drain(..n.min(self.read_marks_edits.len()));
        }
        if !self.read_marks_edits.is_empty() && self.read_marks_at.is_none() {
            self.read_marks_at = Some(Instant::now() + GATHER);
        }
        Vec::new()
    }

    /// Another device saved: fetched, unless ours is on its way, whose
    /// answer brings it.
    pub(super) fn marks_changed(&mut self, version: u64) -> Vec<Out> {
        if version > self.read_marks_version
            && self.read_marks_saving.is_none()
            && self.keys.secret().is_some()
        {
            return vec![account(ClientMessage::MarksGet)];
        }
        Vec::new()
    }

    /// The history follows a room's marks: what they cover is read or
    /// heard here. When the room's `generation` went up since `before`, what
    /// they no longer cover is unread or missed again.
    fn marks_to_history(&mut self, room: &str, before: Option<&RoomMarks>) {
        let now = self.read_marks.rooms.get(room).cloned().unwrap_or_default();
        if before.is_some_and(|b| *b == now) {
            return;
        }
        let mut changed = Vec::new();
        for kind in [Kind::Text, Kind::Voice] {
            let also: Vec<u64> = now.also(kind).iter().copied().collect();
            if before.is_some_and(|b| b.generation < now.generation) {
                changed.extend(
                    self.history
                        .unflag_above(room, kind, now.position(kind), &also)
                        .unwrap_or_default(),
                );
            }
            changed.extend(
                self.history
                    .flag_covered(room, kind, now.position(kind), &also)
                    .unwrap_or_default(),
            );
        }
        for id in changed {
            if let Ok(Some(item)) = self.history.item(id) {
                self.item_changed(room, item, false);
            }
        }
    }

    // --- this device read or heard -----------------------------------------

    /// Items of `kind` in `room` were read or heard here, some numbered
    /// `seqs`: the marks follow.
    pub(super) fn marks_follow(&mut self, room: &str, kind: Kind, seqs: &[u64]) {
        let generation = self.read_marks.generation(room);
        let through = self.history.through(room, kind).unwrap_or(0);
        let position = self
            .read_marks
            .rooms
            .get(room)
            .map_or(0, |r| r.position(kind));
        if through > position {
            self.mark(Edit::Through {
                room: room.to_string(),
                kind,
                seq: through,
                generation,
            });
        }
        for seq in seqs {
            if *seq > through.max(position) && !self.read_marks.covers(room, kind, *seq) {
                self.mark(Edit::One {
                    room: room.to_string(),
                    kind,
                    seq: *seq,
                    generation,
                });
            }
        }
    }

    /// A voice item was heard here.
    pub(super) fn heard_here(&mut self, room: &str, item: i64) {
        let seq = self.history.item(item).ok().flatten().map_or(0, |i| i.seq);
        self.marks_follow(room, Kind::Voice, &[seq]);
    }

    /// A text item was read here, shown or read aloud: kept so, and the
    /// marks follow.
    pub(super) fn read_here(&mut self, room: &str, ids: &[i64]) {
        let mut seqs = Vec::new();
        for id in ids {
            if self.history.set_read(*id, true).unwrap_or(false)
                && let Ok(Some(item)) = self.history.item(*id)
            {
                seqs.push(item.seq);
            }
        }
        if !seqs.is_empty() {
            self.marks_follow(room, Kind::Text, &seqs);
            self.unread_changed();
        }
    }

    /// Says how many text messages wait to be read, per conversation.
    pub(super) fn unread_changed(&mut self) {
        let counts = self.history.unread_counts().unwrap_or_default();
        let counts = counts
            .into_iter()
            .filter_map(|(id, n)| Some((self.conversation_of(&id)?, n)))
            .collect();
        self.emit(Event::Unread(counts));
        // Unread first moves what now waits, or no longer does.
        if self.unread_first_here() {
            self.lists_changed();
        }
    }

    /// The conversation the person has in front of them, if any: what
    /// is in it is read, and what comes to it while it is.
    pub(super) fn viewing(&mut self, conversation: Option<Target>) -> Vec<Out> {
        self.viewed = conversation.clone();
        if let Some(conversation) = conversation
            && let Some(room) = self.room_of(&conversation)
        {
            let ids = self.history.unread(&room).unwrap_or_default();
            self.read_here(&room, &ids);
        }
        Vec::new()
    }

    /// Whether `room` is the conversation in front of the person.
    pub(super) fn in_view(&self, room: &str) -> bool {
        self.viewed.is_some() && self.viewed == self.conversation_of(room)
    }

    // --- marks the person asks for -----------------------------------------

    /// Marks every conversation, or one, read and heard.
    pub(super) fn mark_read(&mut self, of: Option<Target>) -> Vec<Out> {
        let rooms: Vec<(String, Target)> = match &of {
            Some(target) => match self.room_of(target) {
                Some(room) => vec![(room, target.clone())],
                None => {
                    self.say(format!(
                        "No conversation named {}.",
                        super::target_name(target)
                    ));
                    return Vec::new();
                }
            },
            None => self
                .rooms
                .iter()
                .map(|(id, r)| (id.clone(), r.conversation.clone()))
                .collect(),
        };
        let mut undo = Vec::new();
        let (mut voice, mut text, mut touched) = (0usize, 0usize, 0usize);
        for (room, _) in &rooms {
            let before = self.read_marks.rooms.get(room).cloned().unwrap_or_default();
            let newest = self
                .rooms
                .get(room)
                .map_or(0, |r| r.last)
                .max(self.history.newest_seq(room).unwrap_or(0));
            let heard = self.history.flag_all(room, Kind::Voice).unwrap_or_default();
            let read = self.history.flag_all(room, Kind::Text).unwrap_or_default();
            if !heard.is_empty() || !read.is_empty() {
                touched += 1;
            }
            voice += heard.len();
            text += read.len();
            for id in heard.iter().chain(&read) {
                if let Ok(Some(item)) = self.history.item(*id) {
                    self.item_changed(room, item, false);
                }
            }
            let generation = self.read_marks.generation(room);
            for kind in [Kind::Text, Kind::Voice] {
                if newest > before.position(kind) {
                    self.mark(Edit::Through {
                        room: room.clone(),
                        kind,
                        seq: newest,
                        generation,
                    });
                }
            }
            undo.push((room.clone(), before));
        }
        if self
            .replay
            .as_ref()
            .is_some_and(|r| rooms.iter().any(|(id, _)| *id == r.room))
        {
            self.stop_replay();
        }
        self.missed_changed();
        self.unread_changed();
        if voice + text == 0 {
            self.say("Nothing to mark.");
        } else {
            let mut parts = Vec::new();
            if voice > 0 {
                parts.push(format!(
                    "{voice} voice message{}",
                    if voice == 1 { "" } else { "s" }
                ));
            }
            if text > 0 {
                parts.push(format!(
                    "{text} message{}",
                    if text == 1 { "" } else { "s" }
                ));
            }
            let place = match &of {
                Some(target) => format!(" in {}", super::target_name(target)),
                None => format!(
                    " in {touched} conversation{}",
                    if touched == 1 { "" } else { "s" }
                ),
            };
            self.say(format!(
                "Marked as read and heard: {}{place}. You can undo this for 10 seconds.",
                parts.join(" and ")
            ));
            self.read_marks_undo = Some(Undo {
                until: Instant::now() + UNDO_FOR,
                rooms: undo,
            });
        }
        self.save_marks()
    }

    /// Marks a conversation unread from item `id`, or from its newest
    /// item from someone else.
    pub(super) fn mark_unread(&mut self, of: Target, id: Option<i64>) -> Vec<Out> {
        let name = super::target_name(&of).to_string();
        let Some(room) = self.room_of(&of) else {
            self.say(format!("No conversation named {name}."));
            return Vec::new();
        };
        let from = match id {
            Some(id) => self
                .history
                .item(id)
                .ok()
                .flatten()
                .filter(|i| i.room == room)
                .map(|i| i.seq),
            None => self.history.newest_from_others(&room).unwrap_or(None),
        }
        .filter(|seq| *seq > 0);
        let Some(from) = from else {
            self.say(format!("Nothing in {name} to mark as unread."));
            return Vec::new();
        };
        let before = self.read_marks.rooms.get(&room).cloned();
        self.mark(Edit::Unread {
            room: room.clone(),
            from,
        });
        self.marks_to_history(&room, before.as_ref().or(Some(&RoomMarks::default())));
        let n = self.history.unread_in(&room).unwrap_or(0);
        self.missed_changed();
        self.unread_changed();
        self.say(match n {
            0 => format!("{name} marked as unread."),
            1 => format!("{name} marked as unread: 1 message."),
            n => format!("{name} marked as unread: {n} messages."),
        });
        self.read_marks_undo = None;
        self.save_marks()
    }

    /// Undoes the last mark, within [`UNDO_FOR`].
    pub(super) fn undo_mark(&mut self) -> Vec<Out> {
        let Some(undo) = self
            .read_marks_undo
            .take()
            .filter(|u| Instant::now() <= u.until)
        else {
            self.say("Nothing to undo.");
            return Vec::new();
        };
        for (room, to) in undo.rooms {
            let before = self.read_marks.rooms.get(&room).cloned();
            self.mark(Edit::Restore {
                room: room.clone(),
                to,
            });
            self.marks_to_history(&room, before.as_ref().or(Some(&RoomMarks::default())));
        }
        self.missed_changed();
        self.unread_changed();
        self.say("Undone: what was unread and missed is again.");
        self.save_marks()
    }

    // --- catching up -------------------------------------------------------

    /// What a conversation caught up with: `voice` missed voice messages
    /// and `text` new messages, said with the others' in a while.
    pub(super) fn caught_up_with(&mut self, room: &str, voice: u32, text: u32) {
        if voice + text == 0 || !self.wants_alerts(room) {
            return;
        }
        let Some(conversation) = self.conversation_of(room) else {
            return;
        };
        match self
            .waiting_summary
            .iter_mut()
            .find(|(t, _)| *t == conversation)
        {
            Some((_, entry)) => {
                entry.0 += voice;
                entry.1 += text;
            }
            None => self.waiting_summary.push((conversation, (voice, text))),
        }
        self.summary_at = Some(Instant::now() + SUMMARY_WAIT);
    }

    fn say_summary(&mut self) {
        let waiting = std::mem::take(&mut self.waiting_summary);
        let name = |t: &Target| super::target_name(t).to_string();
        let voice: Vec<(String, u32)> = waiting
            .iter()
            .filter(|(_, (v, _))| *v > 0)
            .map(|(t, (v, _))| (name(t), *v))
            .collect();
        let text: Vec<(String, u32)> = waiting
            .iter()
            .filter(|(_, (_, n))| *n > 0)
            .map(|(t, (_, n))| (name(t), *n))
            .collect();
        if !voice.is_empty() {
            self.speaker.tone(Tone::Missed);
        }
        if let Some(words) = summary_words(&voice, &text) {
            self.say(words);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through(room: &str, kind: Kind, seq: u64, generation: u32) -> Edit {
        Edit::Through {
            room: room.into(),
            kind,
            seq,
            generation,
        }
    }

    fn one(room: &str, kind: Kind, seq: u64, generation: u32) -> Edit {
        Edit::One {
            room: room.into(),
            kind,
            seq,
            generation,
        }
    }

    fn after(edits: &[Edit]) -> ReadMarks {
        let mut marks = ReadMarks::default();
        for e in edits {
            marks.apply(e);
        }
        marks
    }

    #[test]
    fn forward_edits_give_the_same_marks_in_any_order_and_twice() {
        let edits = [
            through("r", Kind::Voice, 5, 0),
            one("r", Kind::Voice, 9, 0),
            through("r", Kind::Text, 7, 0),
            one("r", Kind::Text, 3, 0),
            through("r", Kind::Voice, 8, 0),
            one("s", Kind::Text, 2, 0),
        ];
        let forward = after(&edits);
        let mut reversed = edits.to_vec();
        reversed.reverse();
        assert_eq!(after(&reversed), forward);
        let twice: Vec<Edit> = edits.iter().chain(&edits).cloned().collect();
        assert_eq!(after(&twice), forward);
        let r = &forward.rooms["r"];
        assert_eq!((r.read, r.heard), (7, 8));
        assert!(r.read_also.is_empty(), "3 is below the position");
        assert_eq!(r.heard_also, BTreeSet::from([9]));
        assert!(forward.covers("r", Kind::Voice, 9));
        assert!(!forward.covers("r", Kind::Voice, 10));
        assert!(!forward.covers("r", Kind::Voice, 0));
        assert!(forward.covers("s", Kind::Text, 2));
        assert!(!forward.covers("s", Kind::Voice, 2));
    }

    #[test]
    fn unread_wins_over_a_forward_edit_made_before_it() {
        let mut marks = after(&[
            through("r", Kind::Text, 10, 0),
            one("r", Kind::Voice, 12, 0),
        ]);
        marks.apply(&Edit::Unread {
            room: "r".into(),
            from: 6,
        });
        let r = &marks.rooms["r"];
        assert_eq!((r.generation, r.read, r.heard), (1, 5, 0));
        assert!(r.heard_also.is_empty());
        // Made by a device that had not seen it: dropped.
        marks.apply(&through("r", Kind::Text, 10, 0));
        marks.apply(&one("r", Kind::Text, 8, 0));
        assert_eq!(marks.rooms["r"].read, 5);
        assert!(!marks.covers("r", Kind::Text, 8));
        // Made after it: taken.
        marks.apply(&through("r", Kind::Text, 7, 1));
        assert_eq!(marks.rooms["r"].read, 7);
    }

    #[test]
    fn single_items_past_the_most_drop_the_lowest() {
        let edits: Vec<Edit> = (0..MOST_SINGLE as u64 + 5)
            .map(|i| one("r", Kind::Voice, 100 + i, 0))
            .collect();
        let marks = after(&edits);
        let also = &marks.rooms["r"].heard_also;
        assert_eq!(also.len(), MOST_SINGLE);
        assert_eq!(*also.first().unwrap(), 105);
    }

    #[test]
    fn restore_undoes_and_wins_reset_starts_over_forget_drops() {
        let mut marks = after(&[through("r", Kind::Text, 3, 0)]);
        let before = marks.rooms["r"].clone();
        marks.apply(&through("r", Kind::Text, 20, 0));
        marks.apply(&Edit::Restore {
            room: "r".into(),
            to: before,
        });
        assert_eq!((marks.rooms["r"].read, marks.rooms["r"].generation), (3, 1));
        // The mark all being undone, saved late by another device, loses.
        marks.apply(&through("r", Kind::Text, 20, 0));
        assert_eq!(marks.rooms["r"].read, 3);
        marks.apply(&Edit::Reset { room: "r".into() });
        assert_eq!(
            marks.rooms["r"],
            RoomMarks {
                generation: 2,
                ..RoomMarks::default()
            }
        );
        marks.apply(&Edit::Forget { room: "r".into() });
        assert!(marks.rooms.is_empty());
    }

    #[test]
    fn read_notes_carry_forward_edits_in_as_few_as_fit() {
        let room = "r".repeat(40);
        let edits = [
            through(&room, Kind::Voice, 5, 0),
            through(&room, Kind::Voice, 9, 1),
            one(&room, Kind::Text, 12, 1),
            one(&room, Kind::Text, 12, 1),
            Edit::Unread {
                room: room.clone(),
                from: 3,
            },
        ];
        let notes = note_plaintexts(&edits, 200);
        assert_eq!(notes.len(), 1);
        // Only the highest position, each single item once, and no
        // unread: that is saved at once.
        assert_eq!(
            note_edits(&notes[0]),
            [
                through(&room, Kind::Voice, 9, 1),
                one(&room, Kind::Text, 12, 1)
            ]
        );
        // Too many for one note go in more, each within the room.
        let many: Vec<Edit> = (0..12).map(|i| one(&room, Kind::Voice, i + 1, 0)).collect();
        let notes = note_plaintexts(&many, 200);
        assert!(notes.len() > 1);
        assert!(notes.iter().all(|n| n.len() <= 200));
        let back: Vec<Edit> = notes.iter().flat_map(|n| note_edits(n)).collect();
        assert_eq!(back, many);
        // One that cannot fit at all is left to the marks.
        assert!(note_plaintexts(&[one(&"x".repeat(300), Kind::Text, 1, 0)], 200).is_empty());
        // Nonsense opens as nothing.
        assert!(note_edits(b"[[7,\"r\",0,1,0]]").is_empty());
        assert!(note_edits(b"not json").is_empty());
    }

    #[test]
    fn marks_read_as_json_with_what_is_missing() {
        let marks: ReadMarks = serde_json::from_str(r#"{"rooms":{"r":{"heard":4}}}"#).unwrap();
        assert_eq!(marks.rooms["r"].heard, 4);
        assert_eq!(marks.counter, 0);
        let again: ReadMarks =
            serde_json::from_slice(&serde_json::to_vec(&marks).unwrap()).unwrap();
        assert_eq!(again, marks);
    }

    #[test]
    fn the_summary_names_each_conversation_once() {
        assert_eq!(summary_words(&[], &[]), None);
        assert_eq!(
            summary_words(&[("Kim".into(), 1)], &[]).unwrap(),
            "Caught up: 1 missed voice message in Kim."
        );
        assert_eq!(
            summary_words(
                &[("Kim".into(), 3), ("Lobby".into(), 2)],
                &[("Den".into(), 1)]
            )
            .unwrap(),
            "Caught up: 3 missed voice messages in Kim, 2 in Lobby. 1 new message in Den."
        );
        assert_eq!(
            summary_words(&[], &[("Den".into(), 4)]).unwrap(),
            "Caught up: 4 new messages in Den."
        );
    }
}
