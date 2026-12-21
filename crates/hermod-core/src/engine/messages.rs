//! Nudges, text messages, stored history and missed voice on this device
//! (see the messages proposal).
//!
//! Text is an MLS application message: sealed and signed by the sending
//! device's place in the room's group, with the sender encrypted too. The
//! server numbers and keeps it, unable to read it or to tell who sent it
//! from what it keeps. A message opens once, so what is opened is kept
//! here and never opened again. Turns are recorded by the
//! server as they are relayed, still sealed, for members who missed them.
//! What this device heard, sent or caught up on goes into its own history
//! ([`crate::history`]), sealed with a key only this device has.

use std::collections::VecDeque;
use std::time::Duration;

use hermod_e2ee::{Member, Turn};
use hermod_proto::Availability;
use hermod_proto::{
    MAX_HISTORY_BATCH, MAX_STORED_TURN, MAX_TEXT_CHARS, Retention, RoomRequest, StoredMessage,
    Target, TurnInfo, from_b64, is_item_id, to_b64,
};
use tokio::time::Instant;

use super::read_marks::{Edit as MarkEdit, Kind as MarkKind};
use super::{
    Event, Mic, NOTE_FRESH_SECONDS, Note, Out, ReplayProgress, Session, SignedNote, Speaker,
    Stamped, account, one_line, room, unix_now,
};
use crate::audio::Tone;

/// Under this name the history remembers the message of the day last said.
const MOTD_SEEN: &str = "motd";
use crate::history::{
    HistoryItem, ItemKind, Kept, MAX_REACTION_CHARS, MAX_REACTIONS_EACH, NewContent, NewItem,
    Original,
};

/// The stream number stored turns play on: apart from rooms' and Echo's.
pub(super) const REPLAY_STREAM: u32 = u32::MAX - 1;
/// The shortest Opus packets the apps send: 10 ms.
const FRAME: Duration = Duration::from_millis(hermod_proto::FRAME_MS as u64);
/// How far ahead of playback frames go to the speakers.
const LEAD: Duration = Duration::from_millis(300);
/// The pause between missed turns, or after announcing a download
/// before a contact's message starts by itself.
const NEXT_PAUSE: Duration = Duration::from_secs(1);
/// A voice message stopped with no more than this left to play counts
/// as heard.
const HEARD_WITHIN: Duration = Duration::from_secs(1);
/// A second nudge from the same person within this is ignored.
const NUDGE_QUIET: Duration = Duration::from_secs(15);
/// The most frames of one turn recorded here: twice the longest talk
/// there is, ten minutes, in the shortest packets.
pub(super) const MAX_RECORDED: usize = 120_000;
/// The longest past epochs' keys are kept for reading stored history,
/// whatever the server says: text, then voice.
const MOST_TEXT_DAYS: u32 = 90;
const MOST_VOICE_HOURS: u32 = 7 * 24;
/// How long to wait for a turn being downloaded.
const DOWNLOAD_WAIT: Duration = Duration::from_secs(30);
/// How long after a contact's missed voice messages are listed the run
/// that plays them starts: by then the other contacts' are listed too,
/// and the oldest of them all is first.
pub(super) const AUTO_PLAY_WAIT: Duration = Duration::from_secs(2);

/// A stored turn being played.
pub(super) struct Replay {
    pub(super) room: String,
    item: i64,
    at: i64,
    frames: VecDeque<Vec<u8>>,
    /// What its audio is encoded with.
    codec: crate::audio::Codec,
    /// How fast it plays, in percent, from when it starts.
    speed: u16,
    pushed: u32,
    /// Original media duration sent to the decoder, including any unplayed tail.
    sent: Duration,
    /// When the next frame is due to be heard.
    next: Instant,
    /// Not started yet: waiting for the pause before it, or for its audio.
    started: bool,
    /// Said only when the speaker starts, never on download completion.
    announcement: String,
    /// What plays after it.
    then: Then,
    /// While its audio is being downloaded: when it was asked for.
    asked: Option<Instant>,
}

#[derive(Debug, PartialEq, Eq)]
enum ReplayStep {
    Playing,
    Played,
    Unavailable,
}

impl Replay {
    /// Limit lookahead by what is still queued on the device. A late engine
    /// tick or a stalled output must never advance a recording by wall time.
    fn feed(&mut self, speaker: &mut impl Speaker, now: Instant) -> ReplayStep {
        match speaker.replay_progress(REPLAY_STREAM) {
            ReplayProgress::Buffered { queued, .. } => self.next = now + queued,
            ReplayProgress::Unavailable => return ReplayStep::Unavailable,
            ReplayProgress::Direct => {}
        }
        while self.next <= now + LEAD {
            let Some(frame) = self.frames.pop_front() else {
                break;
            };
            speaker.voice_frame(REPLAY_STREAM, self.pushed, &frame);
            self.pushed += 1;
            let duration = crate::audio::packet_duration(self.codec, &frame);
            self.sent += duration;
            self.next += duration * 100 / u32::from(self.speed);
            if self.frames.is_empty() {
                speaker.replay_flush(REPLAY_STREAM);
            }
        }
        if !self.frames.is_empty() {
            return ReplayStep::Playing;
        }
        match speaker.replay_progress(REPLAY_STREAM) {
            ReplayProgress::Buffered { queued, .. } if !queued.is_zero() => {
                // Check again when the device could have taken the tail.
                self.next = now + queued.max(FRAME);
                ReplayStep::Playing
            }
            ReplayProgress::Buffered { played, .. } if !played.is_zero() => ReplayStep::Played,
            ReplayProgress::Direct if self.next > now => ReplayStep::Playing,
            ReplayProgress::Direct => ReplayStep::Played,
            _ => ReplayStep::Unavailable,
        }
    }

    /// The last-second rule uses recording time, including audio still
    /// waiting in the decoder or speakers. A stopped device heard nothing.
    fn heard_on_stop(&self, speaker: &impl Speaker) -> bool {
        let played = match speaker.replay_progress(REPLAY_STREAM) {
            ReplayProgress::Buffered { played, .. } => {
                played.mul_f64(f64::from(self.speed) / 100.0)
            }
            ReplayProgress::Direct => self.sent,
            ReplayProgress::Unavailable => return false,
        };
        if played.is_zero() {
            return false;
        }
        let remaining: Duration = self
            .frames
            .iter()
            .map(|f| crate::audio::packet_duration(self.codec, f))
            .sum();
        (self.sent + remaining).saturating_sub(played) <= HEARD_WITHIN
    }

    // Taking over an ahead download preserves the transfer but
    // relinquishes the previous recording's speaker stream now.
    fn install(slot: &mut Option<Self>, next: Self, speaker: &mut impl Speaker) -> Option<Self> {
        let previous = Self::end(slot, speaker);
        *slot = Some(next);
        previous
    }

    /// Cut queued audio immediately and return only a recording that counts as heard.
    fn end(slot: &mut Option<Self>, speaker: &mut impl Speaker) -> Option<Self> {
        let old = slot.take().filter(|r| r.started)?;
        let heard = old.heard_on_stop(speaker);
        speaker.voice_cut(REPLAY_STREAM);
        heard.then_some(old)
    }
}

/// What plays when a stored turn is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Then {
    /// Nothing.
    Stop,
    /// The next missed turn of the same conversation.
    Room,
    /// The oldest missed turn of any contact: a run that started by
    /// itself when the app connected ([`Session::set_play_missed`]).
    Contacts,
}

/// What a stored or live note said, once checked.
struct Checked {
    note: Note,
    member: Member,
    at: u64,
}

/// A message as opened: its id, its text, and who and when.
enum Opened {
    Text {
        uid: String,
        body: String,
        /// The id of the message it answers, if it says so.
        reply_to: Option<String>,
        checked: Checked,
    },
    Remove {
        uid: String,
        checked: Checked,
    },
    React {
        uid: String,
        emoji: String,
        on: bool,
        checked: Checked,
    },
    /// The sender's account disconnected the channel, or connected it.
    Connection {
        connected: bool,
        checked: Checked,
    },
}

/// A reaction as it may be kept: one line, short, not empty.
fn reaction_text(emoji: &str) -> Option<String> {
    let emoji = one_line(emoji.trim(), MAX_REACTION_CHARS);
    (!emoji.trim().is_empty()).then(|| emoji.trim().to_string())
}

fn days(n: u32) -> Duration {
    Duration::from_secs(u64::from(n.min(36_500)) * 86_400)
}

fn hours(n: u32) -> Duration {
    Duration::from_secs(u64::from(n.min(876_000)) * 3_600)
}

/// How long ago, for the user.
pub(super) fn ago(at: i64) -> String {
    // A hundred years at most, which jiff's spans hold.
    let secs = (unix_now() as i64 - at).clamp(0, 36_500 * 86_400);
    let span = match secs {
        0..=59 => return "just now".into(),
        60..=3599 => jiff::Span::new().minutes(secs / 60),
        3600..=86_399 => jiff::Span::new().hours(secs / 3600),
        _ => jiff::Span::new().days(secs / 86_400),
    };
    format!("{} ago", super::span_words(&span))
}

/// The most notes sent to one room that wait for the server's answer
/// that a device remembers ([`SentNote`]).
const MAX_SENT_NOTES: usize = 64;

/// A note this device sealed and sent to a room, until the server
/// answers it.
#[derive(Debug, Clone)]
pub(super) struct SentNote {
    /// The epoch it was sealed in.
    epoch: u64,
    /// The hash of the sealed message, by which it comes back.
    hash: Vec<u8>,
    note: Note,
}

/// A relay may deliver a new epoch's live text before this device
/// finishes checking the corresponding commit. Keep only ciphertext,
/// at most one history batch across the whole session.
#[derive(Default)]
pub(super) struct IncomingText(VecDeque<Envelope>);

pub(super) struct TextGap {
    seq: u64,
    epoch: u64,
    since: Instant,
}

impl TextGap {
    pub(super) fn retry_due(&self) -> bool {
        self.epoch == 0 || self.expired()
    }
    fn expired(&self) -> bool {
        self.since.elapsed() >= Duration::from_secs(NOTE_FRESH_SECONDS)
    }
}

struct Envelope {
    room: String,
    arrived: Instant,
    seq: u64,
    data: Vec<u8>,
    kept: Option<Vec<u8>>,
}

impl IncomingText {
    pub(super) fn forget(&mut self, room: &str) {
        self.0.retain(|m| m.room != room);
    }

    fn blocks(&self, id: &str, seq: u64) -> bool {
        self.0
            .iter()
            .any(|m| m.room == id && m.seq != 0 && m.seq <= seq)
    }

    fn pop_expired(&mut self) -> Option<Envelope> {
        if self.0.front()?.arrived.elapsed() >= Duration::from_secs(NOTE_FRESH_SECONDS) {
            self.0.pop_front()
        } else {
            None
        }
    }

    fn push(&mut self, message: Envelope) -> Option<Envelope> {
        if message.data.len() > hermod_proto::MAX_MESSAGE
            || message
                .kept
                .as_ref()
                .is_some_and(|k| k.len() > hermod_proto::MAX_HISTORY_ITEM)
            || self.0.len() >= MAX_HISTORY_BATCH as usize
        {
            return Some(message);
        }
        self.0.push_back(message);
        None
    }
}

fn seconds(millis: u32) -> String {
    super::span_words(&jiff::Span::new().seconds(millis.div_ceil(1000)))
}

/// Who a note of the app's own in a history list is from.
pub const NOTICE_NAME: &str = "Hermod";

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    // --- signed notes, without the freshness check ------------------------

    /// A text message or deletion as sealed: the note, stamped with the
    /// time. MLS signs it with this device's key and pads it.
    pub(super) fn text_plain(note: &Note, at: u64) -> Option<Vec<u8>> {
        serde_json::to_vec(&Stamped {
            at,
            note: note.clone(),
        })
        .ok()
    }

    /// Seals `note` for room `id` twice: as the MLS message the people
    /// online open, and as the history item the server keeps, which
    /// members open with the keys of its epoch for as long as the
    /// history is kept. `None` while the room is not ready.
    pub(super) fn seal_note(
        &mut self,
        id: &str,
        note: &Note,
    ) -> Option<(Vec<u8>, hermod_proto::HistoryItem)> {
        self.seal_note_at(id, note, unix_now())
    }

    fn seal_note_at(
        &mut self,
        id: &str,
        note: &Note,
        at: u64,
    ) -> Option<(Vec<u8>, hermod_proto::HistoryItem)> {
        let plain = Self::text_plain(note, at)?;
        let data = self.keys.seal_text(id, &plain).ok()?;
        // An item is named by the message it is or is about; a note about
        // no message by a name of its own.
        let item_id = match note {
            Note::Text { id, .. } | Note::Remove { id } | Note::React { id, .. } => id.clone(),
            _ => uuid::Uuid::now_v7().to_string(),
        };
        let (epoch, sealed) = self.keys.seal_history_item(id, &item_id, &plain).ok()?;
        self.note_sent(id, epoch, &data, note);
        Some((
            data,
            hermod_proto::HistoryItem {
                epoch,
                data: sealed,
            },
        ))
    }

    /// Remembers a note sealed to be sent to room `id`, until the server
    /// answers it: with the message itself, numbered or not, or with a
    /// refusal. It answers each in the order they came.
    fn note_sent(&mut self, id: &str, epoch: u64, data: &[u8], note: &Note) {
        use sha2::Digest;
        let sent = self.sent_notes.entry(id.to_string()).or_default();
        if sent.len() >= MAX_SENT_NOTES {
            sent.pop_front();
        }
        sent.push_back(SentNote {
            epoch,
            hash: sha2::Sha256::digest(data).to_vec(),
            note: note.clone(),
        });
    }

    /// The server passed on a message of this device's: answered.
    fn note_answered(&mut self, id: &str, data: &[u8]) {
        use sha2::Digest;
        let Some(sent) = self.sent_notes.get_mut(id) else {
            return;
        };
        let hash = sha2::Sha256::digest(data);
        if let Some(at) = sent.iter().position(|n| n.hash[..] == hash[..]) {
            // Those before it went unanswered: no answer comes for them.
            sent.drain(..=at);
        }
    }

    /// The server turned away the oldest message this device sent to
    /// room `id` that it had not answered. One sealed in an epoch the
    /// group has left is sealed again in the group's new epoch, now if
    /// this device is there already, or once it is ([`Session::reseal`]);
    /// that is not said. Whether it was.
    pub(super) fn message_refused(&mut self, id: &str, message: &str) -> bool {
        let refused = self.sent_notes.get_mut(id).and_then(VecDeque::pop_front);
        let Some(refused) = refused else {
            return false;
        };
        if message != hermod_proto::MESSAGE_EPOCH_LEFT {
            return false;
        }
        tracing::debug!("a message sealed in an epoch the group left: sealed again");
        self.to_reseal
            .entry(id.to_string())
            .or_default()
            .push(refused);
        true
    }

    /// Seals again, in the epoch this device is in now, the messages the
    /// server turned away for an epoch the group has left, and sends
    /// them. Those sealed in this epoch still wait for a later one.
    pub(super) fn reseal(&mut self, id: &str) -> Vec<Out> {
        let Some(waiting) = self.to_reseal.remove(id) else {
            return Vec::new();
        };
        let Some(now) = self.keys.epoch(id) else {
            self.to_reseal.insert(id.to_string(), waiting);
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut later = Vec::new();
        for sent in waiting {
            if sent.epoch >= now {
                later.push(sent);
                continue;
            }
            let Some((data, item)) = self.seal_note(id, &sent.note) else {
                later.push(sent);
                continue;
            };
            let owner = match &sent.note {
                Note::Text { id: uid, .. } => {
                    use sha2::Digest;
                    if let Err(e) = self
                        .history
                        .keep_sent(id, &sha2::Sha256::digest(&data), uid)
                    {
                        tracing::warn!("remembering a sent message: {e:#}");
                    }
                    Some(self.owner(id, uid))
                }
                _ => None,
            };
            out.push(room(RoomRequest::Message {
                room: id.to_string(),
                data,
                item,
                owner,
            }));
        }
        if !later.is_empty() {
            self.to_reseal.insert(id.to_string(), later);
        }
        out
    }

    /// Checks a note's signature against the member who sealed it. Unlike
    /// live notes, stored ones may be old.
    fn check_signed(&self, id: &str, plain: &[u8], member: Member) -> Option<Checked> {
        let signed: SignedNote = serde_json::from_slice(plain).ok()?;
        let signature = from_b64(&signed.signature)?;
        if !member.verify(id, signed.body.as_bytes(), &signature) {
            tracing::warn!("a stored note whose signature does not match its sender");
            return None;
        }
        let stamped: Stamped = serde_json::from_str(&signed.body).ok()?;
        Some(Checked {
            note: stamped.note,
            member,
            at: stamped.at,
        })
    }

    fn live_note(&mut self, id: &str, opened: hermod_e2ee::Opened) -> Option<Opened> {
        // MLS checked the sender's signature: this is who sealed it.
        let member = opened.sender?;
        let stamped: Stamped = serde_json::from_slice(&opened.payload).ok()?;
        // Sealed with the keys of this device's epoch: its sender is in
        // this group, whatever it said of the group before.
        if opened.ended.is_none() {
            self.sealed_in_epoch(id, &member, stamped.at);
        }
        Self::opened_note(self, stamped, member, opened.ended, None)
    }

    /// Opens a message the server kept, a history item: with the text
    /// history key of its epoch, as this device holds it, and nothing
    /// else. Its sender's device signed it, with the id of the message
    /// it is or is about, which its note must name.
    fn open_stored(&mut self, id: &str, item: &hermod_proto::HistoryItem) -> Option<Opened> {
        let opened = self.keys.open_history_item(id, item.epoch, &item.data);
        self.handed_key_tried(id, super::handoff::Kind::Text, item.epoch, opened.is_some());
        let Some(opened) = opened else {
            tracing::debug!("a stored message this device holds no key for");
            return None;
        };
        let stamped: Stamped = serde_json::from_slice(&opened.note).ok()?;
        Self::opened_note(self, stamped, opened.sender, opened.ended, Some(&opened.id))
    }

    /// What a note opened from `member` says, if it could be what it
    /// claims. One signed after its epoch ended was made by someone who
    /// kept that epoch's keys, and one signed before the server could
    /// have kept it is an old one sent again: both are refused. A stored
    /// one is about the message its history item names (`named`).
    fn opened_note(
        &mut self,
        stamped: Stamped,
        member: Member,
        ended: Option<i64>,
        named: Option<&str>,
    ) -> Option<Opened> {
        let checked = Checked {
            note: stamped.note,
            member,
            at: stamped.at,
        };
        let about = match &checked.note {
            Note::Text { id, .. } | Note::Remove { id } | Note::React { id, .. } => Some(id),
            _ => None,
        };
        if let (Some(named), Some(about)) = (named, about)
            && named != about
        {
            tracing::warn!("a stored message about another than its item names");
            return None;
        }
        if !self.in_window(checked.at, ended, false) {
            tracing::debug!("a message signed outside its epoch or the server's window");
            return None;
        }
        match &checked.note {
            Note::Text {
                id: uid,
                body,
                reply_to,
            } if is_item_id(uid) => Some(Opened::Text {
                uid: uid.clone(),
                body: one_line(body, MAX_TEXT_CHARS),
                // An id that is not one, or its own: the message is kept
                // as one that answers nothing.
                reply_to: reply_to.clone().filter(|to| is_item_id(to) && to != uid),
                checked,
            }),
            Note::Remove { id: uid } if is_item_id(uid) => Some(Opened::Remove {
                uid: uid.clone(),
                checked,
            }),
            Note::React { id: uid, emoji, on } if is_item_id(uid) => {
                let emoji = reaction_text(emoji)?;
                Some(Opened::React {
                    uid: uid.clone(),
                    emoji,
                    on: *on,
                    checked,
                })
            }
            Note::Connection { connected } => Some(Opened::Connection {
                connected: *connected,
                checked,
            }),
            _ => None,
        }
    }

    /// Whether a note signed at `at`, opened with keys of an epoch that
    /// ended at `ended`, could be what it claims: signed before its epoch
    /// was over, and recently enough that the server may still keep it.
    fn in_window(&self, at: u64, ended: Option<i64>, voice: bool) -> bool {
        let slack = NOTE_FRESH_SECONDS as i64;
        let at = at as i64;
        if ended.is_some_and(|ended| at > ended + slack) {
            return false;
        }
        let r = self.server_retention;
        let window = if voice {
            hours(r.voice_hours.min(MOST_VOICE_HOURS))
        } else {
            days(r.text_days.min(MOST_TEXT_DAYS))
        };
        at + window.as_secs() as i64 + slack >= unix_now() as i64
    }

    /// Opens a stored turn's talk note: who talked, the turn's id and when.
    fn open_turn_note(
        &mut self,
        id: &str,
        epoch: u64,
        note: &[u8],
    ) -> Option<(Member, (Turn, crate::audio::Codec), u64)> {
        let opened = self.keys.open_stored_note(id, epoch, note);
        // Opening the note tells whether the epoch's voice keys open its
        // talk: nothing of the audio is fetched or played for it.
        self.handed_key_tried(id, super::handoff::Kind::Voice, epoch, opened.is_some());
        let opened = opened?;
        let checked = self.check_signed(id, &opened.payload, opened.sender?)?;
        if !self.in_window(checked.at, opened.ended, true) {
            tracing::debug!(
                "a stored voice message signed outside its epoch or the server's window"
            );
            return None;
        }
        let Note::Talk { turn, codec } = checked.note else {
            return None;
        };
        let turn: Turn = from_b64(&turn)?.try_into().ok()?;
        Some((checked.member, (turn, codec), checked.at))
    }

    /// When an item was sent, for the list: the sender's clock, but never
    /// in the future, where it would stay the newest and outlive the rest.
    fn sent_at(at: u64) -> i64 {
        i64::try_from(at.min(unix_now())).unwrap_or(0)
    }

    /// Whether a sound and reading out are wanted for a conversation now:
    /// not when busy, nor for another conversation while solo is on.
    pub(super) fn wants_alerts(&self, id: &str) -> bool {
        let solo_elsewhere = self
            .solo
            .as_ref()
            .is_some_and(|s| self.conversation_of(id).as_ref() != Some(s));
        !solo_elsewhere && self.vault.status.availability != Availability::Busy && !self.muted(id)
    }

    /// The token that deletes an item this device sent from the server's
    /// store. Only this device can make it, so the server need not know
    /// who sent what.
    pub(super) fn deletion_token(&self, id: &str, uid: &str) -> Vec<u8> {
        use hmac::Mac;
        let mut mac =
            <hmac::Hmac<sha2::Sha256> as hmac::KeyInit>::new_from_slice(&*self.removal_key)
                .expect("HMAC takes any key");
        mac.update(id.as_bytes());
        mac.update(&[0]);
        mac.update(uid.as_bytes());
        mac.finalize().into_bytes().to_vec()
    }

    /// What the server keeps instead: the token's hash.
    pub(super) fn owner(&self, id: &str, uid: &str) -> Vec<u8> {
        use sha2::Digest;
        sha2::Sha256::digest(self.deletion_token(id, uid)).to_vec()
    }

    /// An item with its sender's name as the user knows them, and, for a
    /// reply, the name of who it answers.
    pub(super) fn named(&self, mut item: HistoryItem) -> HistoryItem {
        item.name = if item.own {
            "You".into()
        } else if item.from.is_empty() {
            // The app's own note, such as one about missing messages.
            NOTICE_NAME.into()
        } else {
            self.display(&item.from)
        };
        for r in &mut item.reactions {
            r.own = r.from == self.address;
            r.name = if r.own {
                "You".into()
            } else {
                self.display(&r.from)
            };
        }
        if let Some(reply) = &mut item.reply
            && let Original::Known {
                from, name, own, ..
            } = &mut reply.original
        {
            *name = if *own {
                "You".into()
            } else {
                self.display(from)
            };
        }
        item.seen = self.seen(&item);
        item
    }

    pub(super) fn conversation_of(&self, id: &str) -> Option<Target> {
        self.rooms.get(id).map(|r| r.conversation.clone())
    }

    /// Keeps an item and tells the UI. Returns it if it was new.
    fn keep(&mut self, id: &str, item: NewItem<'_>, live: bool) -> Option<HistoryItem> {
        let (kept, new) = match self.history.add(item) {
            Ok(Kept::New(item)) => (item, true),
            Ok(Kept::Numbered(item)) => (item, false),
            Ok(Kept::Copy) => return None,
            Err(e) => {
                tracing::warn!("could not keep a history item: {e:#}");
                return None;
            }
        };
        self.item_changed(id, kept.clone(), live && new);
        new.then_some(kept)
    }

    /// Keeps a note of the app's own in a conversation's history, where
    /// it reads like a message from nobody: once for each `uid`.
    pub(super) fn keep_notice(&mut self, id: &str, uid: &str, at: i64, text: &str) {
        self.keep(
            id,
            NewItem {
                room: id,
                seq: 0,
                at,
                from: "",
                own: false,
                uid,
                reply_to: None,
                content: NewContent::Text(text),
            },
            false,
        );
    }

    /// Tells the UI about an item, new or changed.
    pub(super) fn item_changed(&mut self, id: &str, item: HistoryItem, live: bool) {
        if let Some(conversation) = self.conversation_of(id) {
            let mut item = self.named(item);
            // As it is said when it comes: someone on another server
            // with their server the first time.
            if live && !item.own && !item.from.is_empty() {
                let said = self.said(id, &item.from);
                item.spoken = (said != item.name).then_some(said);
            }
            self.emit(Event::Item {
                conversation,
                item,
                live,
            });
        }
    }

    /// Says how many turns wait to be played, per conversation.
    pub(super) fn missed_changed(&mut self) {
        let counts = self.history.missed_counts().unwrap_or_default();
        let counts = counts
            .into_iter()
            .filter_map(|(id, n)| Some((self.conversation_of(&id)?, n)))
            .collect();
        self.emit(Event::Missed(counts));
        // Unread first moves what now waits, or no longer does.
        if self.unread_first_here() {
            self.lists_changed();
        }
    }

    // --- the server's settings --------------------------------------------

    /// How long the server keeps history, as it said at login: the keys
    /// to open it are kept as long, and no longer.
    pub(super) fn server_history(&mut self, history: Retention) {
        self.server_retention = history;
        self.keys.keep_history_keys(
            days(history.text_days.min(MOST_TEXT_DAYS)),
            hours(history.voice_hours.min(MOST_VOICE_HOURS)),
        );
    }

    /// A conversation is gone from this device: so are its history and
    /// the keys kept to read what the server stored of it.
    pub(super) fn forget_history(&mut self, id: &str) {
        if self.replay.as_ref().is_some_and(|r| r.room == id) {
            self.replay_gone();
        }
        if let Err(e) = self.history.drop_room(id) {
            tracing::warn!("deleting a conversation's history: {e:#}");
        }
        self.keys.drop_history_keys(id);
        if self.read_marks.rooms.contains_key(id) {
            self.mark(MarkEdit::Forget {
                room: id.to_string(),
            });
        }
    }

    pub(super) fn announcement(&mut self, at: i64, text: String) {
        let text = one_line(&text, hermod_proto::MAX_ANNOUNCEMENT_CHARS);
        self.speaker.tone(Tone::Announcement);
        self.say(format!("Announcement from the server: {text}"));
        self.emit(Event::Announcement { text, at });
    }

    /// A warning from the server's admins to this account. It has the
    /// announcement's sound and is said whatever else is going on: it
    /// is rare, and meant for this person.
    pub(super) fn warning(&mut self, at: i64, text: String) {
        let text = one_line(&text, hermod_proto::MAX_WARNING_CHARS);
        if text.is_empty() {
            return;
        }
        self.speaker.tone(Tone::Announcement);
        let own = self.domain.clone();
        self.say(format!("Warning from {own}'s Admins: {text}"));
        self.emit(Event::AdminWarning { text, at });
    }

    /// The server's message of the day, at login or as it changes. At
    /// login it is said only if it is not the one this device said last:
    /// it is for reading once, not at every login. [`Command::Motd`] says
    /// it again.
    pub(super) fn motd(&mut self, motd: Option<String>, login: bool) {
        use sha2::Digest;
        let motd = motd
            .map(|m| one_line(&m, hermod_proto::MAX_ANNOUNCEMENT_CHARS))
            .filter(|m| !m.is_empty());
        let hash = motd
            .as_ref()
            .map(|m| hermod_proto::to_b64(&sha2::Sha256::digest(m.as_bytes())));
        let known = login && hash.is_some() && self.history.seen(MOTD_SEEN) == hash;
        if let Some(m) = &motd
            && !known
        {
            self.say(if login {
                format!("Message of the day: {m}")
            } else {
                format!("New message of the day: {m}")
            });
        }
        let _ = self.history.set_seen(MOTD_SEEN, hash.as_deref());
        self.motd_now = motd.clone();
        self.emit(Event::Motd(motd));
    }

    /// Says the message of the day again.
    pub(super) fn say_motd(&mut self) {
        match self.motd_now.clone() {
            Some(m) => self.say(format!("Message of the day: {m}")),
            None => self.say("The server has no message of the day."),
        }
    }

    // --- catching up ------------------------------------------------------

    /// A room is open on the server and its keys are here: fetch what was
    /// said in it since this device last caught up.
    pub(super) fn catch_up(&mut self, id: &str) -> Vec<Out> {
        // What was read and heard on the account's other devices is
        // known first, so it is not counted as new here.
        if !self.read_marks_loaded {
            return Vec::new();
        }
        let Some(r) = self.rooms.get_mut(id) else {
            return Vec::new();
        };
        if !r.opened || !r.secured || std::mem::replace(&mut r.caught_up, true) {
            return Vec::new();
        }
        let (retention, last) = (r.retention, r.last);
        let latest_voice = last.max(r.pending_voice.take().unwrap_or_default());
        // A run of contacts' missed voice messages that the end of the
        // last connection cut short starts again, with what is still
        // missed, once a contact's conversation is open again. Nothing
        // is new to this connection, so nothing else would start it.
        if matches!(r.conversation, Target::Contact(_))
            && std::mem::take(&mut self.kept.auto_play_owed)
        {
            self.auto_play_at = Some(Instant::now() + AUTO_PLAY_WAIT);
            self.auto_skipped.clear();
        }
        let (mut text, mut voice) = self.history.cursor(id);
        let reset = last < text.max(voice);
        if reset {
            // The server's numbers started over: the room was made again.
            let _ = self.history.reset_cursor(id);
            (text, voice) = (0, 0);
        }
        let ask_voice = retention.keeps_voice() && latest_voice > voice;
        r.voice_due = ask_voice.then(|| Instant::now() + super::ANSWER_WAIT);
        r.pending_voice = ask_voice.then_some(0);
        if reset && self.read_marks.rooms.contains_key(id) {
            self.mark(MarkEdit::Reset {
                room: id.to_string(),
            });
        }
        let mut out = Vec::new();
        if reset {
            self.rooms.get_mut(id).unwrap().text_gap = None;
        }
        if retention.keeps_text() && last > text {
            if let Some(gap) = self.rooms[id].text_gap.as_ref()
                && !gap.expired()
                && self.keys.epoch(id).is_none_or(|e| e < gap.epoch)
            {
                self.rooms.get_mut(id).unwrap().caught_up = false;
            } else {
                out.push(room(RoomRequest::History {
                    room: id.to_string(),
                    after: text,
                    limit: MAX_HISTORY_BATCH,
                }));
            }
        }
        if ask_voice {
            out.push(room(RoomRequest::Missed {
                room: id.to_string(),
                after: voice,
            }));
        }
        out
    }

    /// A page of stored messages.
    pub(super) fn history_page(
        &mut self,
        id: String,
        messages: Vec<StoredMessage>,
        more: bool,
    ) -> Vec<Out> {
        let (before, _) = self.history.cursor(&id);
        let mut new = 0;
        let mut last = None;
        // History keys can open earlier groups even when their epoch
        // number is higher. Try them first. Stop at a gap and request
        // that same range once verification has caught up.
        let gap = self.rooms.get_mut(&id).and_then(|r| r.text_gap.take());
        let mut waiting = false;
        let mut missing = gap
            .as_ref()
            .is_some_and(|g| !messages.iter().any(|m| m.seq == g.seq));
        for m in messages {
            let opened = self.open_stored(&id, &m.item);
            if opened.is_none()
                && let Some(r) = self.rooms.get_mut(&id)
                && r.opened
                && r.retention.keeps_text()
                && self.keys.epoch(&id).is_none_or(|e| m.item.epoch > e)
            {
                let since = gap
                    .as_ref()
                    .filter(|g| g.seq == m.seq)
                    .map_or_else(Instant::now, |g| g.since);
                let pending = TextGap {
                    seq: m.seq,
                    epoch: m.item.epoch,
                    since,
                };
                if !pending.expired() {
                    r.text_gap = Some(pending);
                    r.caught_up = false;
                    r.last = r.last.max(m.seq);
                    waiting = true;
                    break;
                }
                missing = true;
            }
            last = Some(m.seq);
            let Some(opened) = opened else {
                missing |= gap.as_ref().is_some_and(|g| g.seq == m.seq);
                continue;
            };
            let kept = hermod_proto::keys::item_hash(&m.item.data);
            // The account's own, written on another device, is not news,
            // nor what was read on another.
            if self
                .stored_message(&id, m.seq, opened, Some(&kept), false)
                .is_some_and(|item| !item.own && !item.from.is_empty())
                && !self.read_marks.covers(&id, MarkKind::Text, m.seq)
            {
                new += 1;
            }
        }
        // Only forward: a server sending the same page again gets no more
        // requests for it.
        let last = last.filter(|l| *l > before);
        if let Some(last) = last
            && !self.incoming_text.blocks(&id, last)
        {
            let _ = self.history.advance(&id, last, 0);
        }
        self.caught_up_with(&id, 0, new);
        if missing {
            self.say("A stored message is unavailable.");
        }
        if waiting {
            return Vec::new();
        }
        match (more, last) {
            (true, Some(after)) => vec![room(RoomRequest::History {
                room: id,
                after,
                limit: MAX_HISTORY_BATCH,
            })],
            // All of it is here: the keys a hand-off gave are judged.
            _ => self.judge_handoff(&id, super::handoff::Kind::Text),
        }
    }

    /// A message opened (`opened`), live (`live`) or from the server's
    /// store, numbered `seq` there. `kept_hash` is the hash of the
    /// history item the server keeps for it, if it keeps one. Returns it
    /// if it was new here.
    fn stored_message(
        &mut self,
        id: &str,
        seq: u64,
        opened: Opened,
        kept_hash: Option<&[u8]>,
        live: bool,
    ) -> Option<HistoryItem> {
        let (uid, body, reply_to, checked) = match opened {
            Opened::Text {
                uid,
                body,
                reply_to,
                checked,
            } => (uid, body, reply_to, checked),
            Opened::Remove { uid, checked } => {
                self.removal(id, &uid, &checked.member);
                return None;
            }
            Opened::React {
                uid,
                emoji,
                on,
                checked,
            } => {
                if self.server_blocked(&checked.member.address) {
                    return None;
                }
                // A Listener does not react: nothing new is taken from
                // one, live or kept by the server.
                if self.listener_drops(id, &checked.member.address) {
                    return None;
                }
                let live = live && checked.at.abs_diff(unix_now()) <= NOTE_FRESH_SECONDS;
                self.reaction(id, &uid, &emoji, on, &checked.member, live);
                return None;
            }
            // Only someone who belongs says how their account stands.
            Opened::Connection { connected, checked } => {
                if self.policy(id).trusted(&checked.member) {
                    let address = checked.member.address.clone();
                    self.connection_said(id, &address, connected, checked.at);
                }
                return None;
            }
        };
        // Someone in the group who should not be is not heard, live or
        // stored.
        if !self.policy(id).trusted(&checked.member) {
            return None;
        }
        // Nor is someone on a server this account blocks: what they
        // write is not shown or kept, wherever the room is hosted.
        if self.server_blocked(&checked.member.address) {
            return None;
        }
        // Nor is a Listener, whom the server let write all the same,
        // or whose message the server kept and hands on now. A device
        // cannot tell when a kept message was written, since the
        // sender's device says the time, so it takes none: what it has
        // from before they were a Listener stays.
        if self.listener_drops(id, &checked.member.address) {
            tracing::warn!("not shown: a listener's message came through");
            return None;
        }
        // Sent again long after: kept, but not as news.
        let live = live && checked.at.abs_diff(unix_now()) <= NOTE_FRESH_SECONDS;
        let own = checked.member.address == self.address;
        let at = Self::sent_at(checked.at);
        let new = self.keep(
            id,
            NewItem {
                room: id,
                seq,
                at,
                from: &checked.member.address,
                own,
                uid: &uid,
                reply_to: reply_to.as_deref(),
                content: NewContent::Text(&body),
            },
            live,
        );
        // What the servers keep of it, for a channel's staff to name it
        // by where another server hosts the channel.
        if let Some(hash) = kept_hash {
            let _ = self.history.set_sealed(id, &uid, hash);
        }
        // Read already: the account's own, what the account read on
        // another device, and what comes to the conversation in view.
        // Anything else waits to be read.
        if let Some(item) = &new
            && !own
        {
            if live && self.in_view(id) {
                self.marks_follow(id, MarkKind::Text, &[seq]);
            } else if !self.read_marks.covers(id, MarkKind::Text, seq) {
                let _ = self.history.set_read(item.id, false);
                self.unread_changed();
            }
        }
        new
    }

    // Do not move the history cursor past an envelope we could not
    // keep. The room's existing retention rules still govern catch-up.
    fn recover_envelope(&mut self, m: Envelope) {
        if m.seq > 0
            && let Some(r) = self.rooms.get_mut(&m.room)
            && r.retention.keeps_text()
        {
            r.caught_up = false;
            r.last = r.last.max(m.seq);
            // Track a missing row even when the next history page is
            // empty. Prefer the earliest unresolved sequence.
            if r.text_gap.as_ref().is_none_or(|gap| m.seq < gap.seq) {
                r.text_gap = Some(TextGap {
                    seq: m.seq,
                    epoch: 0,
                    since: m.arrived,
                });
            }
            return;
        }
        self.say("A message is unavailable.");
    }

    pub(super) fn expire_incoming_text(&mut self) {
        while let Some(m) = self.incoming_text.pop_expired() {
            self.recover_envelope(m);
        }
    }

    pub(super) fn text_caught_up(&mut self, id: &str) {
        // Rotate through once. Preserve arrival time and keep any
        // unresolved earlier rows visible to the cursor check.
        for _ in 0..self.incoming_text.0.len() {
            let m = self.incoming_text.0.pop_front().unwrap();
            if m.room != id {
                self.incoming_text.0.push_back(m);
            } else if self.rooms.get(id).is_some_and(|r| r.opened) {
                self.deliver_text(m, true);
            }
        }
    }

    /// A message relayed live, ours included (with its number). `kept`
    /// is the hash of the history item the server stored for it.
    pub(super) fn message(&mut self, id: String, seq: u64, data: Vec<u8>, kept: Option<Vec<u8>>) {
        if !self.rooms.get(&id).is_some_and(|r| r.opened) {
            return;
        }
        self.deliver_text(
            Envelope {
                room: id,
                arrived: Instant::now(),
                seq,
                data,
                kept,
            },
            false,
        );
    }

    fn defer_text(&mut self, m: Envelope) {
        if let Some(m) = self.incoming_text.push(m) {
            self.recover_envelope(m);
        }
    }

    fn deliver_text(&mut self, m: Envelope, delayed: bool) {
        use hermod_e2ee::OpenError;
        let opened = self
            .room_clean(&m.room)
            .then(|| self.keys.open_text(&m.room, &m.data));
        let item = match opened {
            None => return self.defer_text(m),
            Some(Err(OpenError::Own)) => {
                self.note_answered(&m.room, &m.data);
                self.number_own(&m.room, m.seq, &m.data);
                None
            }
            Some(Err(OpenError::Replayed)) => None,
            Some(Err(_)) if self.keys.text_ahead(&m.room, &m.data) => return self.defer_text(m),
            Some(Err(_)) if delayed => {
                self.recover_envelope(m);
                return;
            }
            Some(Err(_)) => {
                tracing::debug!("a live message could not be verified");
                None
            }
            Some(Ok(opened)) => self.live_note(&m.room, opened).and_then(|note| {
                self.stored_message(&m.room, m.seq, note, m.kept.as_deref(), true)
            }),
        };
        let Envelope { room: id, seq, .. } = m;
        if seq > 0
            && self
                .rooms
                .get(&id)
                .is_some_and(|r| r.caught_up && r.text_gap.is_none())
            && !self.incoming_text.blocks(&id, seq)
        {
            let _ = self.history.advance(&id, seq, 0);
        }
        if let Some(item) =
            item.filter(|i| !i.own && i.at.abs_diff(unix_now() as i64) <= NOTE_FRESH_SECONDS)
            && self.wants_alerts(&id)
        {
            let to_you = matches!(
                &item.reply,
                Some(crate::history::Reply {
                    original: crate::history::Original::Known { own: true, .. },
                    ..
                })
            );
            self.speaker
                .tone(if to_you { Tone::Reply } else { Tone::Message });
            if let (ItemKind::Text { text }, Some(conversation)) =
                (&item.kind, self.conversation_of(&id))
            {
                let from = self.display(&item.from);
                let title = match &conversation {
                    Target::Channel(c) => format!("{from} in {}", super::channel_words(c)),
                    Target::Contact(_) => from,
                };
                let body = text.clone();
                self.notify(&title, &body);
            }
        }
    }

    /// The server numbered a message this device sent: its item here
    /// gets the number, which deleting it for everyone needs.
    fn number_own(&mut self, id: &str, seq: u64, data: &[u8]) {
        use sha2::Digest;
        if seq == 0 {
            return;
        }
        let hash = sha2::Sha256::digest(data);
        let Ok(Some(uid)) = self.history.take_sent(id, &hash) else {
            return;
        };
        if let Ok(Some(item)) = self.history.number(id, &uid, seq) {
            self.item_changed(id, item, false);
        }
    }

    /// A reaction from a member of the room's group, to an item kept
    /// here. Said when it is new and to one of ours.
    fn reaction(&mut self, id: &str, uid: &str, emoji: &str, on: bool, by: &Member, live: bool) {
        if !self.policy(id).trusted(by) {
            return;
        }
        let Ok(Some(item)) = self.history.react(id, uid, &by.address, emoji, on) else {
            return;
        };
        if live
            && on
            && item.own
            && by.address != self.address
            && let Some(conversation) = self.conversation_of(id)
        {
            let who = self.display(&by.address);
            let place = match &conversation {
                Target::Channel(name) => format!(" in {}", super::channel_words(name)),
                Target::Contact(_) => String::new(),
            };
            self.say(format!(
                "{who} reacted {emoji} to your message{place}: {}",
                item.excerpt()
            ));
            if self.wants_alerts(id) {
                self.speaker.tone(Tone::Reaction);
                self.notify(
                    &format!("{who} reacted {emoji}"),
                    &format!("To your message{place}: {}", item.excerpt()),
                );
            }
        }
        self.item_changed(id, item, false);
    }

    /// Reacts to an item, or takes the reaction back: kept here, and
    /// sent to the others sealed like a message.
    pub(super) fn react(&mut self, of: Target, item: i64, emoji: &str, on: bool) -> Vec<Out> {
        let Some(id) = self.room_of(&of) else {
            return Vec::new();
        };
        let Ok(Some(found)) = self.history.item(item) else {
            return Vec::new();
        };
        if found.room != id {
            return Vec::new();
        }
        let Some(emoji) = reaction_text(emoji) else {
            self.say("Type an emoji or a short word to react with.");
            return Vec::new();
        };
        if let Some(why) = self.listener_why(&of) {
            self.say(why);
            return Vec::new();
        }
        let note = Note::React {
            id: found.uid.clone(),
            emoji: emoji.clone(),
            on,
        };
        let Some((data, item)) = self.seal_note(&id, &note) else {
            self.say("Encryption for this conversation is not ready. Try again in a moment.");
            return Vec::new();
        };
        let me = self.address.clone();
        if let Ok(Some(changed)) = self.history.react(&id, &found.uid, &me, &emoji, on) {
            self.item_changed(&id, changed, false);
        } else if on {
            self.say(format!(
                "You can keep at most {MAX_REACTIONS_EACH} reactions on one message."
            ));
            return Vec::new();
        }
        vec![room(RoomRequest::Message {
            room: id,
            data,
            item,
            owner: None,
        })]
    }

    /// A note deleting a message or turn for everyone, from the member
    /// MLS says sealed it: done here if they sent the item, or their
    /// account is one of the channel's admins.
    fn removal(&mut self, id: &str, uid: &str, by: &Member) {
        let kept = self.history.by_uid(id, uid).ok().flatten();
        let by_sender = kept.as_ref().is_some_and(|i| i.from == by.address);
        let by_admin =
            self.admin_keys(id).contains(&by.identity_key) && self.policy(id).trusted(by);
        if !by_sender && !by_admin {
            tracing::debug!("a deletion by someone who may not");
            return;
        }
        let _ = self.history.forget(id, uid);
        let Some(item) = kept else {
            return;
        };
        let _ = self.history.remove(item.id);
        if self.replay.as_ref().is_some_and(|r| r.item == item.id) {
            self.replay_gone();
        }
        if let Some(conversation) = self.conversation_of(id) {
            self.emit(Event::ItemRemoved {
                conversation,
                id: item.id,
            });
        }
        self.answers_changed(id, uid);
        if item.is_missed() {
            self.missed_changed();
        }
    }

    /// The item `uid` of a room is gone: the messages that answer it now
    /// say so, where they are shown.
    fn answers_changed(&mut self, id: &str, uid: &str) {
        for answer in self.history.replies_to(id, uid).unwrap_or_default() {
            self.item_changed(id, answer, false);
        }
    }

    /// Stored turns this device has not heard: they wait to be played.
    pub(super) fn missed_turns(
        &mut self,
        id: String,
        turns: Vec<TurnInfo>,
        more: bool,
    ) -> Vec<Out> {
        let (_, before) = self.history.cursor(&id);
        let mut new = 0;
        let mut last = None;
        for t in turns {
            last = Some(t.seq);
            if self.stored_turn(&id, &t).is_some_and(|i| i.is_missed()) {
                new += 1;
            }
        }
        let last = last.filter(|l| *l > before);
        if let Some(last) = last {
            let _ = self.history.advance(&id, 0, last);
        }
        let contact = matches!(self.conversation_of(&id), Some(Target::Contact(_)));
        if new > 0 {
            // Said with what the other conversations caught up with.
            self.caught_up_with(&id, new, 0);
            self.missed_changed();
            // With the account's setting on, a contact's play by
            // themselves, once every conversation has had the time to
            // list its own. The setting is read then: the account's
            // settings may not be here yet.
            // Not for a contact whose voice is muted or whose alerts
            // are not wanted now: the run plays nothing of theirs, and
            // their message is no reason to play the others'.
            let wanted = self
                .conversation_of(&id)
                .is_some_and(|c| !self.prefs(&c).voice_muted)
                && self.wants_alerts(&id);
            if contact && wanted {
                self.auto_play_at = Some(Instant::now() + AUTO_PLAY_WAIT);
                // A new run tries again what an earlier one could not
                // play.
                self.auto_skipped.clear();
            }
        }
        if more && let Some(after) = last {
            if let Some(r) = self.rooms.get_mut(&id) {
                r.voice_due = Some(Instant::now() + super::ANSWER_WAIT);
            }
            return vec![room(RoomRequest::Missed { room: id, after })];
        }
        // A live notice can overtake the final page. Ask once from its
        // end if the page did not cover the announced turn. Consume the
        // hint so an expired turn cannot cause a polling loop.
        let after = last.unwrap_or(before);
        if let Some(r) = self.rooms.get_mut(&id)
            && r.pending_voice.take().is_some_and(|seq| seq > after)
        {
            r.voice_due = Some(Instant::now() + super::ANSWER_WAIT);
            r.pending_voice = Some(0);
            return vec![room(RoomRequest::Missed { room: id, after })];
        }
        if let Some(r) = self.rooms.get_mut(&id) {
            r.voice_due = None;
        }
        // All of it is here: the voice keys a hand-off gave are
        // judged, and what was missed may be downloaded ahead.
        self.ahead_soon();
        let mut out = self.ask_seen(&id);
        out.extend(self.judge_handoff(&id, super::handoff::Kind::Voice));
        out
    }

    /// A turn the server stored: numbered here if this device heard it,
    /// otherwise kept as missed. Returns the item if it is new here.
    fn stored_turn(&mut self, id: &str, t: &TurnInfo) -> Option<HistoryItem> {
        let (member, (turn, codec), at) = self.open_turn_note(id, t.epoch, &t.note)?;
        if !self.policy(id).trusted(&member) {
            return None;
        }
        // A voice message from a server this account blocks is not
        // kept, so it is never missed or played.
        if self.server_blocked(&member.address) {
            return None;
        }
        // Nor is one from a Listener, whenever its sender says it was
        // recorded.
        if self.listener_drops(id, &member.address) {
            tracing::warn!("not kept: a listener's voice message came through");
            return None;
        }
        let uid = to_b64(&turn);
        // What the servers keep of it, for a channel's staff to name it
        // by where another server hosts the channel.
        let sealed = hermod_proto::keys::item_hash(&t.note);
        if self.history.has(id, &uid) {
            if let Ok(Some(item)) = self.history.number(id, &uid, t.seq) {
                // Heard here before its number came: the account's other
                // devices learn it now.
                if let ItemKind::Voice { heard: true, .. } = item.kind
                    && !item.own
                {
                    self.marks_follow(id, MarkKind::Voice, &[t.seq]);
                }
                self.item_changed(id, item, false);
            }
            let _ = self.history.set_sealed(id, &uid, &sealed);
            return None;
        }
        let own = member.address == self.address;
        // Heard on another of the account's devices: not missed here.
        let heard = own || self.read_marks.covers(id, MarkKind::Voice, t.seq);
        let kept = self.keep(
            id,
            NewItem {
                room: id,
                seq: t.seq,
                at: Self::sent_at(at),
                from: &member.address,
                own,
                uid: &uid,
                reply_to: None,
                content: NewContent::Voice {
                    millis: t.millis,
                    frames: None,
                    heard,
                    codec,
                },
            },
            false,
        );
        let _ = self.history.set_sealed(id, &uid, &sealed);
        kept
    }

    /// The server stored a turn just relayed.
    pub(super) fn turn_stored(&mut self, id: String, t: TurnInfo) {
        let Some(r) = self.rooms.get_mut(&id).filter(|r| !r.closed) else {
            return;
        };
        // Let history open and count the turn once, with verified keys
        // and read marks. Inserting it now would make the page skip it
        // as a duplicate and could advance past earlier missed turns.
        if !r.caught_up || r.pending_voice.is_some() {
            r.pending_voice = Some(r.pending_voice.unwrap_or_default().max(t.seq));
            return;
        }
        if !r.opened {
            return;
        }
        let missed = self.stored_turn(&id, &t).is_some_and(|i| i.is_missed());
        let _ = self.history.advance(&id, 0, t.seq);
        if missed {
            self.missed_changed();
        }
    }

    /// A turn heard live, or our own, is over: kept with its audio.
    pub(super) fn keep_turn(
        &mut self,
        id: &str,
        from: &str,
        (turn, codec): (&Turn, crate::audio::Codec),
        at: u64,
        millis: u32,
        mut frames: Vec<(u64, Vec<u8>)>,
    ) {
        if frames.is_empty() {
            return;
        }
        frames.sort_by_key(|(n, _)| *n);
        let frames: Vec<Vec<u8>> = frames.into_iter().map(|(_, f)| f).collect();
        let uid = to_b64(turn);
        // The server may say it stored the turn before it is over here
        // (playout runs behind the relay): kept then as missed, with no
        // audio. It was heard, and this is its audio.
        if let Ok(Some(kept)) = self.history.by_uid(id, &uid) {
            if let ItemKind::Voice {
                heard, downloaded, ..
            } = kept.kind
                && (!heard || !downloaded)
            {
                if !downloaded {
                    let _ = self.history.set_frames(kept.id, &frames);
                }
                if !heard {
                    let _ = self.history.set_heard(kept.id, true);
                    self.heard_here(id, kept.id);
                }
                if let Ok(Some(item)) = self.history.item(kept.id) {
                    self.item_changed(id, item, false);
                }
                if !heard {
                    self.missed_changed();
                }
            }
            return;
        }
        self.keep(
            id,
            NewItem {
                room: id,
                seq: 0,
                at: Self::sent_at(at),
                from,
                own: from == self.address,
                uid: &uid,
                reply_to: None,
                content: NewContent::Voice {
                    millis,
                    frames: Some(&frames),
                    heard: true,
                    codec,
                },
            },
            false,
        );
    }

    /// The server deleted a stored item. A turn not downloaded can no
    /// longer be played, so it goes; anything this device has a copy of
    /// stays, unless its sender or an admin says otherwise in a signed note
    /// (see [`Session::removal`]).
    pub(super) fn removed(&mut self, id: String, seq: u64) {
        let Ok(Some(item)) = self.history.by_seq(&id, seq) else {
            return;
        };
        if !matches!(
            item.kind,
            ItemKind::Voice {
                downloaded: false,
                ..
            }
        ) {
            return;
        }
        let _ = self.history.remove(item.id);
        if self.replay.as_ref().is_some_and(|r| r.item == item.id) {
            self.replay_gone();
        }
        if let Some(conversation) = self.conversation_of(&id) {
            self.emit(Event::ItemRemoved {
                conversation,
                id: item.id,
            });
        }
        if item.is_missed() {
            self.missed_changed();
        }
    }

    pub(super) fn retention_changed(&mut self, id: String, retention: Retention) {
        let Some(r) = self.rooms.get_mut(&id) else {
            return;
        };
        if r.retention == retention {
            return;
        }
        r.retention = retention;
        let conversation = r.conversation.clone();
        self.emit(Event::Retention {
            conversation,
            retention,
            changed: true,
        });
    }

    // --- sending ----------------------------------------------------------

    /// The room of a conversation that messages may be written to,
    /// whether or not it can take them now, or why not.
    fn known_room(&mut self, to: &Target) -> Result<String, String> {
        let name = super::target_name(to).to_string();
        let Some(id) = self.room_of(to) else {
            return Err(format!("{name} is not in your lists."));
        };
        if let Target::Contact(_) = to
            && let Some(c) = self.contact(&name).cloned()
        {
            if !self.mutual(&c) {
                return Err(format!("{name} has not accepted your contact request yet."));
            }
            if c.new_key.is_some() {
                return Err(format!(
                    "{name}'s keys changed since you verified them. Verify or accept the new keys first."
                ));
            }
        }
        Ok(id)
    }

    /// The room of a conversation that can take messages now, or why not.
    pub(super) fn ready_room(&mut self, to: &Target) -> Result<String, String> {
        let name = super::target_name(to).to_string();
        let id = self.known_room(to)?;
        if let Some(why) = self.unreachable_why(&id) {
            return Err(format!("Cannot send to {}: {why}.", self.said_name(to)));
        }
        if let Some(why) = self.split_why(&id) {
            return Err(format!("Cannot send to {}: {why}.", self.said_name(to)));
        }
        if !self.keys.is_ready(&id)
            || self.keys.is_waiting(&id)
            || !self.rooms.get(&id).is_some_and(|r| r.opened)
        {
            return Err(format!(
                "Encryption for {name} is still being set up. Try again in a moment."
            ));
        }
        if !self.room_clean(&id) {
            return Err(format!(
                "Checking who is in {name} and removing anyone who should not be there. Try again in a moment."
            ));
        }
        Ok(id)
    }

    pub(super) fn send_message(
        &mut self,
        to: Target,
        text: String,
        reply_to: Option<i64>,
    ) -> Vec<Out> {
        let text = one_line(&text, usize::MAX);
        if text.is_empty() {
            return Vec::new();
        }
        if text.chars().count() > MAX_TEXT_CHARS {
            self.say(format!(
                "That message is too long: at most {MAX_TEXT_CHARS} characters."
            ));
            return Vec::new();
        }
        if let Some(why) = self.listener_why(&to) {
            self.say(why);
            return Vec::new();
        }
        // The server that hosts the conversation does not answer: the
        // message waits on this device until it does. So does one for a
        // channel that just changed its key, until its people arrive,
        // and one written while a change of this device's to who is in
        // the conversation goes through, such as right after a ban.
        let held = match self.known_room(&to) {
            Ok(id) => self
                .unreachable_why(&id)
                .or_else(|| self.settling_why(&id).map(str::to_string))
                .or_else(|| self.busy_why(&id).map(str::to_string))
                .map(|why| (id, why)),
            Err(_) => None,
        };
        let id = match &held {
            Some((id, _)) => id.clone(),
            None => match self.ready_room(&to) {
                Ok(id) => id,
                Err(why) => {
                    self.speaker.tone(Tone::Busy);
                    self.say(why);
                    return Vec::new();
                }
            },
        };
        // What it answers: an item of this conversation still kept here.
        // One that is gone (deleted meanwhile, say) is not pointed at; the
        // message goes all the same, as the user wrote it to be sent.
        let answered = reply_to.and_then(|item| {
            self.history
                .item(item)
                .ok()
                .flatten()
                .filter(|found| found.room == id)
        });
        if reply_to.is_some() && answered.is_none() {
            self.say("The message you are answering is no longer on this computer, so yours is sent as a message of its own.");
        }
        let reply_uid = answered.map(|found| found.uid);
        if let Some((_, why)) = held {
            self.hold_message(&to, &id, &text, reply_uid.as_deref(), &why);
            return Vec::new();
        }
        let uid = uuid::Uuid::now_v7().to_string();
        let note = Note::Text {
            id: uid.clone(),
            body: text.clone(),
            reply_to: reply_uid.clone(),
        };
        // A receipt names the time in the signed message. Sealing and
        // saving can cross a second boundary, so read the clock only once.
        let at = unix_now();
        let Some((data, item)) = self.seal_note_at(&id, &note, at) else {
            self.say(format!(
                "Encryption for {} is not ready.",
                super::target_name(&to)
            ));
            return Vec::new();
        };
        // This device cannot open its own message when it comes back with
        // its number: it is known again by the hash of its sealed bytes.
        {
            use sha2::Digest;
            if let Err(e) = self
                .history
                .keep_sent(&id, &sha2::Sha256::digest(&data), &uid)
            {
                tracing::warn!("remembering a sent message: {e:#}");
            }
        }
        let address = self.address.clone();
        self.keep(
            &id,
            NewItem {
                room: &id,
                seq: 0,
                at: at as i64,
                from: &address,
                own: true,
                uid: &uid,
                reply_to: reply_uid.as_deref(),
                content: NewContent::Text(&text),
            },
            true,
        );
        self.speaker.tone(Tone::MessageSent);
        self.count_sent(&id);
        let owner = Some(self.owner(&id, &uid));
        vec![room(RoomRequest::Message {
            room: id,
            data,
            item,
            owner,
        })]
    }

    pub(super) fn nudge(&mut self, to: Target) -> Vec<Out> {
        if let Some(why) = self.listener_why(&to) {
            self.say(why);
            return Vec::new();
        }
        let name = super::target_name(&to).to_string();
        let id = match self.ready_room(&to) {
            Ok(id) => id,
            Err(why) => {
                self.say(why);
                return Vec::new();
            }
        };
        let admin = match &to {
            Target::Channel(_) => match self.admin_signature(&id, "nudge") {
                Some(sig) => Some(sig),
                None => {
                    self.say(format!("Only {name}'s staff can nudge the whole channel."));
                    return Vec::new();
                }
            },
            Target::Contact(_) => None,
        };
        let Some(data) = self.seal(&id, &Note::Nudge) else {
            return Vec::new();
        };
        self.say(format!("Nudged {name}."));
        vec![room(RoomRequest::Nudge {
            room: id,
            data,
            admin,
        })]
    }

    pub(super) fn nudged(&mut self, id: String, data: Vec<u8>) {
        let Some(conversation) = self
            .rooms
            .get(&id)
            .filter(|r| r.opened)
            .map(|r| r.conversation.clone())
        else {
            return;
        };
        let Some((Note::Nudge, member)) = self.open_note(&id, &data) else {
            return;
        };
        if member.address == self.address
            || self.server_blocked(&member.address)
            || self.listener_drops(&id, &member.address)
        {
            return;
        }
        let now = std::time::Instant::now();
        self.nudges
            .retain(|_, at| now.duration_since(*at) < NUDGE_QUIET);
        // One ignored does not make the quiet time longer.
        if self.nudges.contains_key(&member.address) {
            return;
        }
        self.nudges.insert(member.address.clone(), now);
        // Solo on another conversation, or this one muted: kept quiet.
        if self.solo.as_ref().is_some_and(|s| *s != conversation) || self.muted(&id) {
            return;
        }
        let from = self.display(&member.address);
        // As it is said: with their server the first time.
        let said = self.said(&id, &member.address);
        if self.vault.status.availability != hermod_proto::Availability::Busy {
            self.speaker.tone(Tone::Nudge);
        }
        let body = match &conversation {
            Target::Channel(c) => format!("{said} nudged {}.", super::channel_words(c)),
            Target::Contact(_) => format!("{said} nudged you."),
        };
        self.say(body.clone());
        self.notify("Nudge", &body);
        self.emit(Event::Nudged { conversation, from });
    }

    pub(super) fn set_retention(&mut self, to: Target, retention: Retention) -> Vec<Out> {
        match &to {
            Target::Channel(c) => {
                let c = c.clone();
                self.moderate(&c, super::Moderate::History(retention))
            }
            Target::Contact(name) => {
                let Some(id) = self.room_of(&to) else {
                    self.say(format!("{name} is not in your lists."));
                    return Vec::new();
                };
                vec![room(RoomRequest::SetRetention {
                    room: id,
                    retention,
                })]
            }
        }
    }

    /// **Keep on the server for**: how long the server keeps this account's
    /// history. A choice past what the server keeps at most is not sent.
    pub(super) fn set_keep(&mut self, keep: Retention) -> Vec<Out> {
        let most = self.server_retention;
        if !super::keeps_within(&keep, &most) {
            self.say(format!(
                "Your server keeps {} at most. Choose a shorter time.",
                super::describe_retention(&most)
            ));
            return Vec::new();
        }
        vec![account(hermod_proto::ClientMessage::SetKeep { keep })]
    }

    // --- this device's history ---------------------------------------------

    pub(super) fn show_history(&mut self, of: Target) {
        let Some(id) = self.room_of(&of) else {
            return;
        };
        match self.history.items(&id, self.history_shown) {
            Ok(items) => {
                let items = items.into_iter().map(|i| self.named(i)).collect();
                self.emit(Event::History {
                    conversation: of,
                    items,
                })
            }
            Err(e) => self.say(format!("Could not read the history: {e:#}")),
        }
    }

    /// Deletes an item from this device and, with `everywhere`, from the
    /// server: one's own, or anyone's for a channel's admins.
    pub(super) fn delete_item(&mut self, of: Target, item: i64, everywhere: bool) -> Vec<Out> {
        let Some(id) = self.room_of(&of) else {
            return Vec::new();
        };
        let Ok(Some(found)) = self.history.item(item) else {
            return Vec::new();
        };
        if found.room != id {
            return Vec::new();
        }
        let mut out = Vec::new();
        if everywhere {
            // Others' devices are told in a note sealed as a message is,
            // which says who sent it: they take it from the item's sender,
            // or from one of the channel's admins.
            let admin = matches!(&of, Target::Channel(c) if self.is_admin_of(c));
            if !found.own && !admin {
                self.say("Only its sender, or the channel's staff, can delete it for everyone.");
                return out;
            }
            let note = Note::Remove {
                id: found.uid.clone(),
            };
            match self.seal_note(&id, &note) {
                Some((data, item)) => out.push(room(RoomRequest::Message {
                    room: id.clone(),
                    data,
                    item,
                    owner: None,
                })),
                None => {
                    self.say(
                        "Encryption for this conversation is not ready. Try again in a moment.",
                    );
                    return out;
                }
            }
            // And the server deletes its copy.
            if found.seq > 0 {
                let token = found.own.then(|| self.deletion_token(&id, &found.uid));
                let sealed = self.history.sealed(item).ok().flatten();
                let admin = (!found.own)
                    .then(|| self.remove_signature(&id, found.seq, sealed.as_deref()))
                    .flatten();
                let elsewhere = self.rooms.get(&id).is_some_and(|r| r.hub.is_some());
                if found.own || !elsewhere || sealed.is_some() {
                    out.push(room(RoomRequest::Remove {
                        room: id.clone(),
                        seq: found.seq,
                        admin,
                        token,
                    }));
                } else {
                    // Kept with no note of what the servers keep of
                    // it, which is written apart and can fail: this
                    // device cannot name the item to the server that
                    // hosts the channel.
                    self.say(
                        "Deleted on the devices of everyone in the channel. The servers keep their copy until its time runs out: this device cannot name the item to them.",
                    );
                }
            }
        }
        let _ = self.history.remove(item);
        if self.replay.as_ref().is_some_and(|r| r.item == item) {
            self.stop_replay();
        }
        self.emit(Event::ItemRemoved {
            conversation: of,
            id: item,
        });
        self.answers_changed(&id, &found.uid);
        if found.is_missed() {
            self.missed_changed();
        }
        out
    }

    pub(super) fn clear_history(&mut self, of: Option<Target>) {
        let room = match &of {
            Some(t) => match self.room_of(t) {
                Some(id) => Some(id),
                None => return,
            },
            None => None,
        };
        if room.is_none() || self.replay.as_ref().map(|r| &r.room) == room.as_ref() {
            self.stop_replay();
        }
        match self.history.clear(room.as_deref()) {
            Ok(()) => {
                self.say(match &of {
                    Some(t) => format!("Cleared the history of {}.", super::target_words(t)),
                    None => "Cleared the history of every conversation.".into(),
                });
                // Lists showing it are emptied.
                let cleared: Vec<Target> = match &of {
                    Some(t) => vec![t.clone()],
                    None => self
                        .rooms
                        .values()
                        .map(|r| r.conversation.clone())
                        .collect(),
                };
                for conversation in cleared {
                    self.emit(Event::History {
                        conversation,
                        items: Vec::new(),
                    });
                }
                self.missed_changed();
            }
            Err(e) => self.say(format!("Could not clear the history: {e:#}")),
        }
    }

    pub(super) fn mark_heard(&mut self, of: Target, item: i64, heard: bool) {
        let Some(id) = self.room_of(&of) else {
            return;
        };
        if let Ok(Some(found)) = self.history.item(item)
            && found.room == id
            && let ItemKind::Voice { .. } = found.kind
        {
            let _ = self.history.set_heard(item, heard);
            if heard {
                self.heard_here(&id, item);
            }
            if let Ok(Some(found)) = self.history.item(item) {
                self.emit(Event::Item {
                    conversation: of,
                    item: self.named(found),
                    live: false,
                });
            }
            self.missed_changed();
        }
    }

    // --- playing stored turns ---------------------------------------------

    /// Plays the next missed turn of a conversation, then the ones after.
    pub(super) fn play_missed(&mut self, of: Target) -> Vec<Out> {
        let Some(id) = self.room_of(&of) else {
            return Vec::new();
        };
        match self.history.next_missed(&id, None) {
            Ok(Some(item)) => self.play(id, item, Then::Room, false),
            _ => {
                self.say(format!(
                    "No missed voice messages in {}.",
                    super::target_name(&of)
                ));
                Vec::new()
            }
        }
    }

    pub(super) fn play_item(&mut self, of: Target, item: i64) -> Vec<Out> {
        let Some(id) = self.room_of(&of) else {
            return Vec::new();
        };
        match self.history.item(item) {
            Ok(Some(found)) if found.room == id => self.play(id, found, Then::Stop, false),
            _ => Vec::new(),
        }
    }

    pub(super) fn play_again(&mut self) -> Vec<Out> {
        let Some((id, item)) = self.last_played.clone() else {
            self.say("Nothing played yet.");
            return Vec::new();
        };
        match self.history.item(item) {
            Ok(Some(found)) => self.play(id, found, Then::Stop, false),
            _ => Vec::new(),
        }
    }

    /// Plays a stored turn, downloading it first if need be.
    fn play(&mut self, id: String, item: HistoryItem, then: Then, paused: bool) -> Vec<Out> {
        let ItemKind::Voice { millis, .. } = item.kind else {
            return Vec::new();
        };
        let ahead = item.seq > 0 && self.fetching_ahead(&id, item.seq);
        let frames = if ahead {
            // Take over the existing download without interrupting it.
            self.ahead_asked();
            None
        } else {
            self.stop_replay();
            self.history.frames(item.id).ok().flatten()
        };
        if frames.is_none() && item.seq == 0 {
            if then == Then::Contacts {
                self.auto_skipped.push(item.id);
                return self.auto_play_next(paused);
            }
            self.say("That voice message is no longer available.");
            return Vec::new();
        }

        let who = if item.own {
            "You".to_string()
        } else {
            self.display(&item.from)
        };
        let mut out = Vec::new();
        let asked = if frames.is_none() {
            self.say("Downloading the voice message.");
            if !ahead {
                self.downloading = Some((id.clone(), item.seq));
                self.downloaded.clear();
                out.push(room(RoomRequest::FetchTurn {
                    room: id.clone(),
                    seq: item.seq,
                }));
            }
            Some(Instant::now())
        } else {
            None
        };
        // Give the download announcement room to be heard and the user
        // time to interrupt automatic playback. The download itself counts
        // towards that pause, even if it comes in several parts.
        let wait = if paused || (asked.is_some() && then == Then::Contacts) {
            NEXT_PAUSE
        } else {
            Duration::ZERO
        };
        let previous = Replay::install(
            &mut self.replay,
            Replay {
                room: id,
                item: item.id,
                at: item.at,
                frames: frames.unwrap_or_default().into(),
                codec: self.history.codec(item.id),
                speed: 100,
                pushed: 0,
                sent: Duration::ZERO,
                next: asked.unwrap_or_else(Instant::now) + wait + LEAD,
                started: false,
                announcement: format!("{who}, {}, {}.", ago(item.at), seconds(millis)),
                then,
                asked,
            },
            self.speaker,
        );
        if let Some(old) = previous {
            self.replay_heard(&old);
        }
        out
    }

    /// A part of a stored talk being downloaded: `from`, the index of its
    /// first frame, its `frames`, and whether `more` follow. Once whole it
    /// is kept, and played if it was asked for.
    pub(super) fn turn_fetched(
        &mut self,
        id: String,
        seq: u64,
        epoch: u64,
        note: Vec<u8>,
        (from, frames, more): (u32, Vec<Vec<u8>>, bool),
    ) -> Vec<Out> {
        if self.downloading.as_ref() != Some(&(id.clone(), seq)) {
            return Vec::new();
        }
        // Downloaded ahead, not asked for: nothing is said of it.
        let ahead = self.fetching_ahead(&id, seq);
        // Each part follows the one before it, and the whole is no more
        // than a server keeps of one talk.
        let bytes: usize = self.downloaded.iter().chain(&frames).map(Vec::len).sum();
        if from as usize != self.downloaded.len() || bytes > MAX_STORED_TURN {
            if ahead {
                return self.ahead_failed();
            }
            self.say("The voice message could not be downloaded.");
            return self.replay_failed();
        }
        self.downloaded.extend(frames);
        if more {
            // Each part that comes starts the wait for the next anew.
            if let Some(r) = self.replay.as_mut().filter(|r| r.asked.is_some()) {
                r.asked = Some(Instant::now());
            }
            return Vec::new();
        }
        self.downloading = None;
        let frames = std::mem::take(&mut self.downloaded);
        let Ok(Some(item)) = self.history.by_seq(&id, seq) else {
            if ahead {
                return self.ahead_failed();
            }
            return self.replay_failed();
        };
        // It must be the turn asked for: the same id and talker as the one
        // listed, not another the server swapped in.
        let Some((member, (turn, _), _)) = self
            .open_turn_note(&id, epoch, &note)
            .filter(|(m, (t, _), _)| to_b64(t) == item.uid && m.address == item.from)
        else {
            if ahead {
                return self.ahead_failed();
            }
            self.say("That voice message could not be opened.");
            return self.replay_failed();
        };
        let mut opened: Vec<(u64, Vec<u8>)> = frames
            .iter()
            .filter_map(|f| self.keys.open_stored_audio(&id, epoch, &turn, f))
            // Only the talker the note named.
            .filter(|o| {
                o.sender
                    .as_ref()
                    .is_some_and(|s| s.address == member.address && s.device == member.device)
            })
            .map(|o| (o.counter, o.payload))
            .collect();
        // In order, each frame once.
        opened.sort_by_key(|(n, _)| *n);
        opened.dedup_by_key(|(n, _)| *n);
        let frames: Vec<Vec<u8>> = opened.into_iter().map(|(_, f)| f).collect();
        if frames.is_empty() {
            if ahead {
                return self.ahead_failed();
            }
            self.say("That voice message could not be opened.");
            return self.replay_failed();
        }
        if let Err(e) = self.history.set_frames(item.id, &frames) {
            tracing::warn!("could not keep a downloaded voice message: {e:#}");
        }
        if ahead {
            self.ahead_finished(bytes as u64);
        }
        // Only fill the replay still waiting for this turn. Its start
        // stays on the replay clock, cancellable until the first frame.
        if let Some(r) = self.replay.as_mut()
            && r.item == item.id
            && r.room == id
            && r.asked.is_some()
        {
            r.frames = frames.into();
            r.asked = None;
        }
        Vec::new()
    }

    pub(super) fn stop_replay(&mut self) {
        if let Some(r) = Replay::end(&mut self.replay, self.speaker) {
            self.replay_heard(&r);
        }
        self.ahead_interrupted();
        self.downloading = None;
        self.downloaded.clear();
    }

    fn replay_heard(&mut self, r: &Replay) {
        let _ = self.history.set_heard(r.item, true);
        self.heard_here(&r.room, r.item);
        if let Ok(Some(item)) = self.history.item(r.item) {
            self.item_changed(&r.room, item, false);
        }
        self.missed_changed();
    }

    /// The voice message that plays, or is being downloaded to play,
    /// is gone from this device: it was deleted, or its conversation
    /// was. A run of contacts' missed voice messages goes on with the
    /// next one as soon as the engine is next due, if it still may.
    fn replay_gone(&mut self) {
        let run = self
            .replay
            .as_ref()
            .is_some_and(|r| r.then == Then::Contacts);
        self.stop_replay();
        if run {
            self.auto_play_at = Some(Instant::now());
        }
    }

    /// The stored turn asked for cannot be played. A run of contacts'
    /// missed voice messages leaves it out and goes on to the next.
    fn replay_failed(&mut self) -> Vec<Out> {
        let run = self
            .replay
            .as_ref()
            .filter(|r| r.then == Then::Contacts)
            .map(|r| r.item);
        self.stop_replay();
        match run {
            Some(item) => {
                self.auto_skipped.push(item);
                self.auto_play_next(true)
            }
            None => Vec::new(),
        }
    }

    /// Missed voice messages from contacts play by themselves when the
    /// app connects again, or wait to be played: the account's setting,
    /// on every device.
    pub(super) fn set_play_missed(&mut self, on: bool) -> Vec<Out> {
        self.say(if on {
            "Missed voice messages from contacts now play when you come back."
        } else {
            "Missed voice messages from contacts now wait for you to play them."
        });
        if !on {
            self.end_auto_play();
        }
        self.edit(move |v| v.play_missed = on)
    }

    /// Ends a run of contacts' missed voice messages, and one about to
    /// start. What was not played to its end stays missed.
    pub(super) fn end_auto_play(&mut self) {
        self.auto_play_at = None;
        if self
            .replay
            .as_ref()
            .is_some_and(|r| r.then == Then::Contacts)
        {
            self.stop_replay();
        }
    }

    /// Whether a run of contacts' missed voice messages is about to
    /// start or is going.
    pub(super) fn auto_play_running(&self) -> bool {
        self.auto_play_at.is_some()
            || self
                .replay
                .as_ref()
                .is_some_and(|r| r.then == Then::Contacts)
    }

    /// Starts the run of contacts' missed voice messages when it is due.
    fn auto_play_due(&mut self) -> Vec<Out> {
        if self.auto_play_at.is_none_or(|at| at > Instant::now()) {
            return Vec::new();
        }
        if !self.auto_play_may() {
            self.auto_play_at = None;
            return Vec::new();
        }
        // What waits after catching up is said first, and the run starts
        // a while after it, not over it: there is time to stop it. The
        // two come due together, in no set order: the summary, said
        // first, puts the run off too.
        if let Some(said) = self.summary_at {
            self.auto_play_at = Some(said + AUTO_PLAY_WAIT);
            return Vec::new();
        }
        self.auto_play_at = None;
        self.auto_play_next(false)
    }

    /// Whether a run of contacts' missed voice messages that is due may
    /// start: not over our own talking, and not for someone who hears no
    /// one. One that may not is dropped when it comes due, not put off:
    /// hearing again later starts none.
    pub(super) fn auto_play_may(&self) -> bool {
        self.vault.play_missed && !self.deafened && self.talk == super::Talk::Idle
    }

    /// Plays the oldest missed voice message of any contact, if there is
    /// one, and the ones after it.
    fn auto_play_next(&mut self, paused: bool) -> Vec<Out> {
        match self.next_missed_contact() {
            Some((id, item)) => self.play(id, item, Then::Contacts, paused),
            None => Vec::new(),
        }
    }

    /// The oldest voice message not heard yet from a contact, among the
    /// contacts whose voice and alerts are wanted now, leaving out what
    /// this run could not play. Never a channel's.
    fn next_missed_contact(&mut self) -> Option<(String, HistoryItem)> {
        let rooms: Vec<String> = self
            .rooms
            .iter()
            .filter(|(id, r)| {
                // Not from a contact, or a server, blocked since the
                // message was kept.
                matches!(&r.conversation, Target::Contact(name) if !self.is_blocked(name))
                    && !self.prefs(&r.conversation).voice_muted
                    && self.wants_alerts(id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        rooms
            .into_iter()
            .filter_map(|id| {
                let item = self.history.oldest_missed(&id, &self.auto_skipped).ok()??;
                Some((id, item))
            })
            .min_by_key(|(_, item)| (item.at, item.id))
    }

    /// A queued Talk or Stop must get a chance before automatic playback
    /// starts, even when the download and timer are both ready.
    pub(super) fn auto_play_starting(&self) -> bool {
        self.replay
            .as_ref()
            .is_some_and(|r| r.then == Then::Contacts && !r.started && r.asked.is_none())
    }

    /// When the replay next needs the engine.
    pub(super) fn replay_due(&self) -> Option<Instant> {
        let Some(r) = self.replay.as_ref() else {
            // Nothing plays: a run of contacts' missed voice messages
            // may be about to.
            return self.auto_play_at;
        };
        if let Some(asked) = r.asked {
            // Waiting for its download, but not for ever.
            return Some(asked + DOWNLOAD_WAIT);
        }
        if r.frames.is_empty() {
            // All sent to the speakers: done when the last is heard.
            return Some(r.next);
        }
        Some(r.next.checked_sub(LEAD).unwrap_or(r.next))
    }

    /// Feeds the speakers the next frames of a stored turn.
    pub(super) fn replay_tick(&mut self) -> Vec<Out> {
        // Live talk comes first: the turn waits until it is over.
        let live = self.streams.values().any(|i| !i.ignored);
        let Some(r) = self.replay.as_mut() else {
            return self.auto_play_due();
        };
        let now = Instant::now();
        if let Some(asked) = r.asked {
            if now >= asked + DOWNLOAD_WAIT {
                self.say("The voice message could not be downloaded.");
                // A run of contacts' missed voice messages leaves it
                // out and goes on.
                return self.replay_failed();
            }
            return Vec::new();
        }
        if live {
            r.next = now + LEAD + FRAME;
            return Vec::new();
        }
        if !r.started {
            r.started = true;
            r.next = now;
            r.speed = crate::audio_settings::get().replay_speed;
            self.speaker.replay_started(REPLAY_STREAM, r.codec);
            if r.speed != 100 {
                self.speaker
                    .voice_speed(REPLAY_STREAM, f32::from(r.speed) / 100.0);
            }
            self.last_played = Some((r.room.clone(), r.item));
            let announcement = std::mem::take(&mut r.announcement);
            self.say(announcement);
        }
        let Some(r) = self.replay.as_mut() else {
            return Vec::new();
        };
        match r.feed(self.speaker, now) {
            ReplayStep::Playing => return Vec::new(),
            ReplayStep::Unavailable => {
                self.say("The voice message could not be played.");
                return self.replay_failed();
            }
            ReplayStep::Played => {}
        }
        // All of it played.
        let Some(done) = self.replay.take() else {
            return Vec::new();
        };
        self.speaker.voice_ended(REPLAY_STREAM);
        self.replay_heard(&done);
        match done.then {
            Then::Stop => {}
            Then::Room => match self
                .history
                .next_missed(&done.room, Some((done.at, done.item)))
            {
                Ok(Some(next)) => return self.play(done.room, next, Then::Room, true),
                _ => self.say("No more missed voice messages."),
            },
            Then::Contacts => {
                // Played once in this run, even if marking it heard
                // failed.
                self.auto_skipped.push(done.item);
                // The setting is read again before each one.
                if !self.vault.play_missed {
                    return Vec::new();
                }
                match self.next_missed_contact() {
                    Some((id, next)) => return self.play(id, next, Then::Contacts, true),
                    None => self.say("No more missed voice messages."),
                }
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_ciphertext_is_bounded_and_cleared_by_room_and_age() {
        let mut waiting = IncomingText::default();
        let make = |name: &str| Envelope {
            room: name.to_owned(),
            arrived: Instant::now(),
            seq: 7,
            data: vec![0; 8],
            kept: None,
        };
        let mut old = make("first");
        old.arrived -= Duration::from_secs(NOTE_FRESH_SECONDS);
        assert!(waiting.push(old).is_none());
        for _ in 1..MAX_HISTORY_BATCH {
            assert!(waiting.push(make("second")).is_none());
        }
        assert_eq!(waiting.push(make("third")).unwrap().seq, 7);
        assert!(!waiting.blocks("second", 6));
        assert!(waiting.blocks("second", 7));
        assert!(waiting.blocks("second", 8));
        assert!(!waiting.blocks("other", 8));
        assert_eq!(waiting.pop_expired().unwrap().room, "first");
        assert!(waiting.pop_expired().is_none());
        assert!(waiting.push(make("third")).is_none());
        waiting.forget("second");
        assert_eq!(waiting.0.len(), 1);
        assert_eq!(waiting.0[0].room, "third");
        waiting.forget("third");
        assert!(waiting.0.is_empty());
    }

    fn recording(count: usize, start: Instant) -> Replay {
        use opusic_c::{Application, Channels, Encoder, SampleRate};
        let mut enc = Encoder::new(Channels::Mono, SampleRate::Hz48000, Application::Voip).unwrap();
        let mut packet = Vec::with_capacity(1275);
        enc.encode_float_to_vec(&[0.1; 480], &mut packet).unwrap();
        Replay {
            room: "Lobby".into(),
            item: 1,
            at: 1,
            frames: vec![packet; count].into(),
            codec: crate::audio::Codec::Opus,
            speed: 100,
            pushed: 0,
            sent: Duration::ZERO,
            next: start,
            started: true,
            announcement: String::new(),
            then: Then::Stop,
            asked: None,
        }
    }

    #[test]
    fn replay_waits_for_the_last_pull_even_when_its_due_time_passed() {
        let start = Instant::now();
        let mut r = recording(12, start);
        let (output, pull) = crate::audio::Speakers::pulled(48_000);
        let mut output = Some(output);
        output.replay_started(REPLAY_STREAM, r.codec);
        assert_eq!(r.feed(&mut output, start), ReplayStep::Playing);
        let late = start + Duration::from_secs(8);
        assert_eq!(r.feed(&mut output, late), ReplayStep::Playing);
        assert!(!r.heard_on_stop(&output));
        pull.fill(&mut [0.0; 12 * 480 - 1]);
        assert_eq!(r.feed(&mut output, late), ReplayStep::Playing);
        pull.fill(&mut [0.0]);
        assert_eq!(r.feed(&mut output, late), ReplayStep::Played);
    }

    #[test]
    fn replay_stops_feeding_a_stalled_device_and_counts_only_played_audio() {
        let start = Instant::now();
        let mut r = recording(120, start);
        let (mut output, pull) = crate::audio::Speakers::pulled(48_000);
        output.replay_started(REPLAY_STREAM, r.codec);
        assert_eq!(r.feed(&mut output, start), ReplayStep::Playing);
        assert!(!r.heard_on_stop(&output));
        let sent = r.pushed;
        assert_eq!(
            r.feed(&mut output, start + Duration::from_secs(9)),
            ReplayStep::Playing
        );
        assert_eq!(r.pushed, sent);
        pull.fill(&mut [0.0; 480 * 20 - 1]);
        assert!(!r.heard_on_stop(&output));
        pull.fill(&mut [0.0]);
        assert!(r.heard_on_stop(&output));
    }

    #[test]
    fn replay_interrupt_discards_the_queue_and_a_closed_output_cannot_confirm_playback() {
        let start = Instant::now();
        let mut r = recording(12, start);
        let (mut speaker, pull) = crate::audio::Speakers::pulled(48_000);
        speaker.replay_started(REPLAY_STREAM, r.codec);
        assert_eq!(r.feed(&mut speaker, start), ReplayStep::Playing);
        assert!(Replay::end(&mut Some(r), &mut speaker).is_none());
        let mut out = [1.0; 480];
        pull.fill(&mut out);
        assert_eq!(out, [0.0; 480]);
        let mut next = recording(12, start);
        assert_eq!(next.feed(&mut speaker, start), ReplayStep::Unavailable);
        assert_eq!(
            next.feed(&mut None::<crate::audio::Speakers>, start),
            ReplayStep::Unavailable
        );
    }

    #[test]
    fn replay_drains_the_speed_change_at_the_output_rate() {
        let start = Instant::now();
        let mut r = recording(120, start);
        r.speed = 150;
        let (mut speaker, pull) = crate::audio::Speakers::pulled(44_100);
        speaker.replay_started(REPLAY_STREAM, r.codec);
        speaker.voice_speed(REPLAY_STREAM, 1.5);
        for tick in 0..120 {
            let step = r.feed(&mut speaker, start + Duration::from_millis(10 * tick));
            if step == ReplayStep::Played {
                assert!(
                    (75..=85).contains(&tick),
                    "1.2 seconds at 1.5x took {tick} blocks"
                );
                assert_eq!(r.pushed, 120);
                return;
            }
            assert_eq!(step, ReplayStep::Playing);
            pull.fill(&mut [0.0; 441]);
        }
        panic!("faster playback did not drain");
    }

    #[test]
    fn stop_during_a_replacement_download_ends_the_first_stream_once() {
        use crate::audio::Codec;
        #[derive(Default)]
        struct Output(Vec<(u32, bool)>);
        impl Speaker for Output {
            fn voice_started(&mut self, stream: u32, _: Codec) {
                self.0.push((stream, true));
            }
            fn voice_ended(&mut self, stream: u32) {
                self.0.push((stream, false));
            }
            fn voice_frame(&mut self, _: u32, _: u32, _: &[u8]) {}
            fn tone(&mut self, _: Tone) {}
        }
        let replay = |item, started: bool| Replay {
            room: "Lobby".into(),
            item,
            at: 1,
            frames: VecDeque::new(),
            codec: Codec::Opus,
            speed: 100,
            pushed: 0,
            sent: Duration::ZERO,
            next: Instant::now(),
            started,
            announcement: String::new(),
            then: Then::Stop,
            asked: (!started).then(Instant::now),
        };
        let mut output = Output::default();
        let mut slot = Some(replay(1, true));
        output.voice_started(REPLAY_STREAM, Codec::Opus);
        Replay::install(&mut slot, replay(2, false), &mut output);
        assert!(slot.as_ref().unwrap().asked.is_some());
        assert!(Replay::end(&mut slot, &mut output).is_none());
        assert_eq!(output.0, [(REPLAY_STREAM, true), (REPLAY_STREAM, false)]);
    }

    #[test]
    fn times_and_lengths_read_well() {
        assert_eq!(seconds(800), "1 second");
        assert_eq!(seconds(8_100), "9 seconds");
        let now = unix_now() as i64;
        assert_eq!(ago(now), "just now");
        assert_eq!(ago(now - 120), "2 minutes ago");
        assert_eq!(ago(now - 7200), "2 hours ago");
        assert_eq!(ago(now - 60), "1 minute ago");
        assert_eq!(ago(now - 3600), "1 hour ago");
        assert_eq!(ago(now - 86_400), "1 day ago");
        assert_eq!(days(u32::MAX), Duration::from_secs(36_500 * 86_400));
    }

    #[test]
    fn notes_keep_their_shape() {
        let nudge = serde_json::to_string(&Note::Nudge).unwrap();
        assert_eq!(nudge, r#"{"kind":"nudge"}"#);
    }
}
