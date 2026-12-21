//! Downloading missed voice messages ahead of playing them.
//!
//! A stored voice message's audio is fetched from the server when it is
//! played: the server sees which one each device plays, and when, and
//! playback waits for the download. With [`VoiceAhead`] on, this device
//! fetches the audio of the voice messages it missed as it catches up,
//! one at a time, and keeps it as a played one is kept. Playing then
//! starts at once, and the server learns only that the device caught up.
//!
//! The app says which networks allow it ([`Command::SetVoiceAhead`]) and
//! whether the network is metered ([`Command::SetMetered`]). On a metered
//! network under [`VoiceAhead::Always`], at most the cap a day is fetched
//! ahead, counted on this device; past it, a voice message is fetched
//! when played, as with it off. Conversations whose voice is muted are
//! left out, and nothing is fetched past what the history keeps.

use std::collections::HashSet;
use std::time::Duration;

use hermod_proto::RoomRequest;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::{Out, Session, room};
use crate::history::ItemKind;

/// When missed voice messages are downloaded as the device catches up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceAhead {
    /// When each is played.
    #[default]
    Off,
    /// Ahead on a network that is not metered; when played on one that is.
    OnWifi,
    /// Ahead on any network, up to the daily cap on one that is metered.
    Always,
}

/// The cap on what is fetched ahead on a metered network a day, unless
/// the app gives another.
pub const MOBILE_CAP_MB: u32 = 20;

/// How long after something changes the next download ahead starts: what
/// was asked for goes first.
const AHEAD_PAUSE: Duration = Duration::from_millis(500);

/// How often it looks again while something plays or downloads.
const BUSY_PAUSE: Duration = Duration::from_secs(2);

/// About how many bytes of audio a millisecond of voice takes, kept: to
/// leave the history room for it.
const BYTES_PER_MS: u64 = 5;

/// What this device fetches ahead, and how much it did today.
#[derive(Debug, Default)]
pub(super) struct Ahead {
    pub when: VoiceAhead,
    /// Megabytes a day on a metered network.
    pub cap_mb: u32,
    pub metered: bool,
    /// The day, in days since 1970, and the bytes fetched ahead on a
    /// metered network that day.
    pub used: (u64, u64),
    /// The download on its way is one ahead, not asked for: its room,
    /// number and item.
    pub fetching: Option<(String, u64, i64)>,
    /// When to look for the next one.
    pub at: Option<Instant>,
    /// Items fetched ahead, or that could not be, this session: never
    /// again, so that the history dropping old audio for new does not
    /// bring them back.
    pub done: HashSet<i64>,
}

fn today() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400)
}

impl Ahead {
    /// Whether downloading ahead is allowed now.
    fn allowed(&self) -> bool {
        match self.when {
            VoiceAhead::Off => false,
            VoiceAhead::OnWifi => !self.metered,
            VoiceAhead::Always => !self.metered || self.used_today() < self.cap_bytes(),
        }
    }

    fn cap_bytes(&self) -> u64 {
        u64::from(self.cap_mb) << 20
    }

    fn used_today(&self) -> u64 {
        if self.used.0 == today() {
            self.used.1
        } else {
            0
        }
    }

    /// `bytes` more were fetched ahead.
    fn count(&mut self, bytes: u64) {
        if !self.metered {
            return;
        }
        let day = today();
        if self.used.0 != day {
            self.used = (day, 0);
        }
        self.used.1 += bytes;
    }
}

impl<M: super::Mic, S: super::Speaker> Session<'_, M, S> {
    /// The app said when to download ahead.
    pub(super) fn set_voice_ahead(&mut self, when: VoiceAhead, cap_mb: u32) {
        self.ahead.when = when;
        self.ahead.cap_mb = cap_mb;
        self.ahead_soon();
    }

    /// The app said whether the network is metered.
    pub(super) fn set_metered(&mut self, metered: bool) {
        self.ahead.metered = metered;
        self.ahead_soon();
    }

    /// Looks for something to download ahead in a moment.
    pub(super) fn ahead_soon(&mut self) {
        if self.ahead.when != VoiceAhead::Off {
            self.ahead.at = Some(Instant::now() + AHEAD_PAUSE);
        }
    }

    pub(super) fn ahead_due(&self) -> Option<Instant> {
        self.ahead.at
    }

    /// Starts the next download ahead, if one may go now.
    pub(super) fn ahead_tick(&mut self) -> Vec<Out> {
        self.ahead.at = None;
        if !self.ahead.allowed() {
            return Vec::new();
        }
        if self.downloading.is_some() || self.replay.is_some() {
            // Asked for goes first: looked at again once it is done.
            self.ahead.at = Some(Instant::now() + BUSY_PAUSE);
            return Vec::new();
        }
        let Some((id, item, seq)) = self.next_ahead() else {
            return Vec::new();
        };
        self.ahead.done.insert(item);
        self.ahead.fetching = Some((id.clone(), seq, item));
        self.downloading = Some((id.clone(), seq));
        self.downloaded.clear();
        vec![room(RoomRequest::FetchTurn { room: id, seq })]
    }

    /// The oldest missed voice message whose audio is not here, in a
    /// conversation whose voice is not muted, while the history has room
    /// for it: its room, item and number.
    fn next_ahead(&mut self) -> Option<(String, i64, u64)> {
        let mut rooms: Vec<String> = self
            .rooms
            .iter()
            .filter(|(_, r)| r.caught_up)
            .map(|(id, _)| id.clone())
            .collect();
        rooms.sort();
        let free = self.history.free_bytes().unwrap_or(0);
        let mut best: Option<(i64, String, i64, u64)> = None;
        for id in rooms {
            let muted = self
                .conversation_of(&id)
                .is_none_or(|c| self.prefs(&c).voice_muted);
            if muted {
                continue;
            }
            let mut after = None;
            while let Ok(Some(item)) = self.history.next_missed(&id, after) {
                after = Some((item.at, item.id));
                let ItemKind::Voice { millis, .. } = item.kind else {
                    continue;
                };
                if item.seq == 0 || self.ahead.done.contains(&item.id) {
                    continue;
                }
                if matches!(self.history.frames(item.id), Ok(Some(_))) {
                    continue;
                }
                if u64::from(millis) * BYTES_PER_MS > free {
                    break;
                }
                if best.as_ref().is_none_or(|(at, ..)| item.at < *at) {
                    best = Some((item.at, id.clone(), item.id, item.seq));
                }
                break;
            }
        }
        best.map(|(_, id, item, seq)| (id, item, seq))
    }

    /// Whether the download on its way, of `seq` in room `id`, is one
    /// ahead.
    pub(super) fn fetching_ahead(&self, id: &str, seq: u64) -> bool {
        self.ahead
            .fetching
            .as_ref()
            .is_some_and(|(r, s, _)| r == id && *s == seq)
    }

    /// A download ahead came whole, `bytes` of it: the next may go.
    pub(super) fn ahead_finished(&mut self, bytes: u64) {
        if self.ahead.fetching.take().is_some() {
            self.ahead.count(bytes);
            self.ahead_soon();
        }
    }

    /// A download ahead could not be had: left to be fetched when played,
    /// and the next may go.
    pub(super) fn ahead_failed(&mut self) -> Vec<Out> {
        self.downloading = None;
        self.downloaded.clear();
        self.ahead_finished(0);
        Vec::new()
    }

    /// The download ahead on its way became the one asked for: it plays
    /// once here, and is no longer counted as ahead.
    pub(super) fn ahead_asked(&mut self) {
        self.ahead.fetching = None;
    }

    /// A download ahead was set aside for one asked for: tried again
    /// after.
    pub(super) fn ahead_interrupted(&mut self) {
        if let Some((_, _, item)) = self.ahead.fetching.take() {
            self.ahead.done.remove(&item);
            self.ahead_soon();
        }
    }
}
