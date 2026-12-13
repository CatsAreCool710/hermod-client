//! Listening: which channels a device plays live, and where the
//! push-to-talk key talks while it does.
//!
//! The account chooses one of three ways to listen, kept in its vault so
//! that every device follows it:
//!
//! * All channels: every connected channel is heard.
//! * One channel at a time: only the selected channel is heard live.
//!   The others stay connected, their messages arrive, and their voice
//!   is kept as missed voice messages.
//! * Scan: the channels of a scan list are heard, one voice at a time.
//!   A voice that starts while another plays is kept as a missed voice
//!   message, unless it is on the priority channel, which cuts in.
//!
//! Contacts are heard in every mode.
//!
//! After a voice ends, the push-to-talk key talks to the channel it was
//! on for the hold time, then to the selected conversation again: always
//! while scanning, and with all channels when the account turned on
//! talking back to the last channel heard.
//!
//! Everything here is plain state with the time passed in: the engine
//! tells it what started and ended, and asks what to play and where the
//! key talks. Nothing here touches audio.

use std::collections::BTreeSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::time::Instant;

/// The hold time a new account starts with, in seconds.
pub const DEFAULT_HOLD: u8 = 4;
/// The longest hold time, in seconds.
pub const MOST_HOLD: u8 = 30;

/// How an account listens to its channels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListenMode {
    /// Every connected channel is heard.
    #[default]
    All,
    /// Only the selected channel is heard live.
    One,
    /// The channels of the scan list are heard, one voice at a time.
    Scan,
}

impl ListenMode {
    /// As the apps name it.
    pub fn words(self) -> &'static str {
        match self {
            ListenMode::All => "All channels",
            ListenMode::One => "One channel at a time",
            ListenMode::Scan => "Scan",
        }
    }
}

/// How a device says that the push-to-talk key talks somewhere else.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchAnnounce {
    /// The channel's name is said.
    #[default]
    Speech,
    /// A short sound plays.
    Sound,
    /// Nothing.
    Off,
}

/// An account's listening settings, as its vault keeps them. Channels
/// are named by their key ([`heimdall_proto::channel_key`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listening {
    pub mode: ListenMode,
    /// The channels heard while scanning.
    pub scan: BTreeSet<String>,
    /// The channel of the scan list whose voice cuts in on another's.
    pub priority: Option<String>,
    /// How long the push-to-talk key stays on a channel after a voice
    /// ends there, in seconds, 0 to [`MOST_HOLD`].
    pub hold: u8,
    /// With all channels: the push-to-talk key talks to the channel last
    /// heard for the hold time.
    pub talk_back: bool,
    pub announce: SwitchAnnounce,
}

impl Default for Listening {
    fn default() -> Listening {
        Listening {
            mode: ListenMode::All,
            scan: BTreeSet::new(),
            priority: None,
            hold: DEFAULT_HOLD,
            talk_back: false,
            announce: SwitchAnnounce::Speech,
        }
    }
}

impl Listening {
    /// Whether a device with `selected` chosen plays `channel` live.
    pub fn live(&self, channel: &str, selected: Option<&str>) -> bool {
        match self.mode {
            ListenMode::All => true,
            ListenMode::One => selected == Some(channel),
            ListenMode::Scan => self.scan.contains(channel) || selected == Some(channel),
        }
    }

    /// Whether the push-to-talk key follows the voices heard.
    pub fn follows(&self) -> bool {
        match self.mode {
            ListenMode::All => self.talk_back,
            ListenMode::One => false,
            ListenMode::Scan => true,
        }
    }

    fn is_priority(&self, channel: &str) -> bool {
        self.mode == ListenMode::Scan && self.priority.as_deref() == Some(channel)
    }
}

/// What to do with a voice that starts on a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Play it.
    Play,
    /// Do not play it: it is kept as a missed voice message.
    Keep,
    /// Play it, and stop these voices, which are kept as missed voice
    /// messages: the priority channel cuts in.
    CutIn(Vec<u32>),
}

/// The voices a device plays from its channels, and the channel the
/// push-to-talk key is held on.
#[derive(Debug, Default)]
pub struct Scanner {
    /// The voices playing, oldest first: the stream and its channel.
    playing: Vec<(u32, String)>,
    /// The channel of the voice that ended last, and until when the
    /// push-to-talk key stays on it.
    held: Option<(String, Instant)>,
}

impl Scanner {
    /// A voice starts on `channel`.
    pub fn started(
        &mut self,
        listening: &Listening,
        selected: Option<&str>,
        channel: &str,
        stream: u32,
    ) -> Verdict {
        if !listening.live(channel, selected) {
            return Verdict::Keep;
        }
        let mut cut = Vec::new();
        if listening.mode == ListenMode::Scan && !self.playing.is_empty() {
            // One voice at a time. Only the priority channel cuts in,
            // and not on itself.
            let on_priority = self.playing.iter().any(|(_, c)| listening.is_priority(c));
            if !listening.is_priority(channel) || on_priority {
                return Verdict::Keep;
            }
            cut = self.playing.drain(..).map(|(stream, _)| stream).collect();
        }
        self.playing.push((stream, channel.to_string()));
        self.held = None;
        if cut.is_empty() {
            Verdict::Play
        } else {
            Verdict::CutIn(cut)
        }
    }

    /// A voice ended. The hold time starts once no voice plays, where
    /// the push-to-talk key follows the voices heard: a setting turned
    /// on later does not bring back a voice from before it.
    pub fn ended(&mut self, listening: &Listening, stream: u32, now: Instant) {
        let Some(at) = self.playing.iter().position(|(s, _)| *s == stream) else {
            return;
        };
        let (_, channel) = self.playing.remove(at);
        if self.playing.is_empty() {
            let until = now + Duration::from_secs(u64::from(listening.hold.min(MOST_HOLD)));
            self.held = listening.follows().then_some((channel, until));
        }
    }

    /// A voice stopped being played for a reason of its own, such as its
    /// voice being muted: it is taken out, and no hold time starts.
    pub fn dropped(&mut self, stream: u32) {
        self.playing.retain(|(s, _)| *s != stream);
    }

    /// The account stopped talking to `channel`: the push-to-talk key
    /// stays there for the hold time, as after a voice heard there, if
    /// it follows the voices heard and nothing plays. Only on a channel
    /// this device plays live: the key follows the voices heard, and
    /// none is heard from a channel that is not.
    pub fn talked(
        &mut self,
        listening: &Listening,
        selected: Option<&str>,
        channel: &str,
        now: Instant,
    ) {
        if listening.follows() && listening.live(channel, selected) && self.playing.is_empty() {
            let until = now + Duration::from_secs(u64::from(listening.hold.min(MOST_HOLD)));
            self.held = Some((channel.to_string(), until));
        }
    }

    /// The person chose a conversation: the push-to-talk key talks to
    /// it, and a hold time that runs is over. A voice that plays keeps
    /// the key until it ends.
    pub fn release(&mut self) {
        self.held = None;
    }

    /// The voices playing, oldest first.
    pub fn streams(&self) -> Vec<u32> {
        self.playing.iter().map(|(stream, _)| *stream).collect()
    }

    /// The channel the push-to-talk key talks to in place of the
    /// selected conversation, if any: the one with the newest voice
    /// playing, or the one held.
    pub fn target(&self, listening: &Listening, now: Instant) -> Option<&str> {
        if !listening.follows() {
            return None;
        }
        if let Some((_, channel)) = self.playing.last() {
            return Some(channel);
        }
        match &self.held {
            Some((channel, until)) if now < *until => Some(channel),
            _ => None,
        }
    }

    /// When the hold time ends, if one runs.
    pub fn deadline(&self) -> Option<Instant> {
        match (&self.held, self.playing.is_empty()) {
            (Some((_, until)), true) => Some(*until),
            _ => None,
        }
    }

    /// Forgets a hold time that is over. Whether one was.
    pub fn expire(&mut self, now: Instant) -> bool {
        match &self.held {
            Some((_, until)) if now >= *until => {
                self.held = None;
                true
            }
            _ => false,
        }
    }

    /// Whether `stream` is one of the voices playing.
    pub fn plays(&self, stream: u32) -> bool {
        self.playing.iter().any(|(s, _)| *s == stream)
    }

    /// The voices playing that a device with `selected` chosen no longer
    /// plays live, after the settings or the selection changed. They are
    /// taken out, and no hold time starts for them.
    pub fn no_longer_live(&mut self, listening: &Listening, selected: Option<&str>) -> Vec<u32> {
        let mut gone = Vec::new();
        self.playing.retain(|(stream, channel)| {
            let live = listening.live(channel, selected);
            if !live {
                gone.push(*stream);
            }
            live
        });
        if self
            .held
            .as_ref()
            .is_some_and(|(channel, _)| !listening.live(channel, selected))
        {
            self.held = None;
        }
        gone
    }

    /// The connection is gone: nothing plays, and nothing is held.
    pub fn clear(&mut self) {
        self.playing.clear();
        self.held = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(list: &[&str], priority: Option<&str>) -> Listening {
        Listening {
            mode: ListenMode::Scan,
            scan: list.iter().map(|c| c.to_string()).collect(),
            priority: priority.map(str::to_string),
            ..Listening::default()
        }
    }

    #[test]
    fn the_settings_start_with_all_channels_and_no_talking_back() {
        let listening = Listening::default();
        assert_eq!(listening.mode, ListenMode::All);
        assert_eq!(listening.hold, 4);
        assert!(!listening.talk_back);
        assert!(!listening.follows());
        assert_eq!(listening.announce, SwitchAnnounce::Speech);
        // What an older vault holds reads as the defaults.
        let old: Listening = serde_json::from_str("{}").unwrap();
        assert_eq!(old, listening);
    }

    #[test]
    fn each_mode_says_which_channels_are_live() {
        let all = Listening::default();
        assert!(all.live("a", None));
        assert!(all.live("b", Some("a")));
        let one = Listening {
            mode: ListenMode::One,
            ..Listening::default()
        };
        assert!(one.live("a", Some("a")));
        assert!(!one.live("b", Some("a")));
        assert!(!one.live("a", None));
        let scanning = scan(&["a", "b"], None);
        assert!(scanning.live("a", None));
        assert!(scanning.live("b", Some("c")));
        // The selected channel is heard whether it is in the list or not.
        assert!(scanning.live("c", Some("c")));
        assert!(!scanning.live("d", Some("c")));
    }

    #[test]
    fn with_all_channels_voices_overlap_and_the_key_stays_where_it_is() {
        let listening = Listening::default();
        let mut scanner = Scanner::default();
        let now = Instant::now();
        assert_eq!(
            scanner.started(&listening, Some("a"), "b", 1),
            Verdict::Play
        );
        assert_eq!(
            scanner.started(&listening, Some("a"), "c", 2),
            Verdict::Play
        );
        assert_eq!(scanner.target(&listening, now), None);
        scanner.ended(&listening, 1, now);
        scanner.ended(&listening, 2, now);
        assert_eq!(scanner.target(&listening, now), None);
        // Talking back turned on afterwards does not bring them back.
        let back = Listening {
            talk_back: true,
            ..Listening::default()
        };
        assert_eq!(scanner.target(&back, now), None);
        assert_eq!(scanner.deadline(), None);
    }

    #[test]
    fn talking_back_follows_the_last_channel_heard_for_the_hold_time() {
        let listening = Listening {
            talk_back: true,
            ..Listening::default()
        };
        let mut scanner = Scanner::default();
        let now = Instant::now();
        assert_eq!(scanner.target(&listening, now), None);
        assert_eq!(
            scanner.started(&listening, Some("a"), "b", 1),
            Verdict::Play
        );
        // While the voice plays, and for the hold time after it.
        assert_eq!(scanner.target(&listening, now), Some("b"));
        assert_eq!(scanner.deadline(), None);
        scanner.ended(&listening, 1, now);
        let until = now + Duration::from_secs(4);
        assert_eq!(scanner.deadline(), Some(until));
        assert_eq!(
            scanner.target(&listening, now + Duration::from_millis(3900)),
            Some("b")
        );
        assert_eq!(scanner.target(&listening, until), None);
        assert!(!scanner.expire(now + Duration::from_secs(1)));
        assert!(scanner.expire(until));
        assert_eq!(scanner.deadline(), None);
        // A newer voice moves it, and voices overlap as they always do.
        assert_eq!(
            scanner.started(&listening, Some("a"), "b", 2),
            Verdict::Play
        );
        assert_eq!(
            scanner.started(&listening, Some("a"), "c", 3),
            Verdict::Play
        );
        assert_eq!(scanner.target(&listening, now), Some("c"));
        scanner.ended(&listening, 3, now);
        assert_eq!(scanner.target(&listening, now), Some("b"));
        assert_eq!(scanner.deadline(), None);
    }

    #[test]
    fn a_hold_time_of_nothing_goes_straight_back() {
        let listening = Listening {
            talk_back: true,
            hold: 0,
            ..Listening::default()
        };
        let mut scanner = Scanner::default();
        let now = Instant::now();
        scanner.started(&listening, None, "b", 1);
        scanner.ended(&listening, 1, now);
        assert_eq!(scanner.target(&listening, now), None);
        assert!(scanner.expire(now));
    }

    #[test]
    fn a_hold_time_is_never_longer_than_the_most() {
        let listening = Listening {
            talk_back: true,
            hold: 200,
            ..Listening::default()
        };
        let mut scanner = Scanner::default();
        let now = Instant::now();
        scanner.started(&listening, None, "b", 1);
        scanner.ended(&listening, 1, now);
        assert_eq!(scanner.deadline(), Some(now + Duration::from_secs(30)));
    }

    #[test]
    fn one_channel_at_a_time_plays_the_selected_channel_only() {
        let listening = Listening {
            mode: ListenMode::One,
            talk_back: true,
            ..Listening::default()
        };
        let mut scanner = Scanner::default();
        let now = Instant::now();
        assert_eq!(
            scanner.started(&listening, Some("a"), "b", 1),
            Verdict::Keep
        );
        assert_eq!(
            scanner.started(&listening, Some("a"), "a", 2),
            Verdict::Play
        );
        // The key talks to the selected channel, whatever was heard.
        assert_eq!(scanner.target(&listening, now), None);
        // Selecting the other channel makes it the live one at once.
        assert_eq!(scanner.no_longer_live(&listening, Some("b")), vec![2]);
        assert_eq!(
            scanner.started(&listening, Some("b"), "b", 3),
            Verdict::Play
        );
        assert_eq!(
            scanner.started(&listening, Some("b"), "a", 4),
            Verdict::Keep
        );
    }

    #[test]
    fn scanning_plays_one_voice_at_a_time() {
        let listening = scan(&["a", "b"], None);
        let mut scanner = Scanner::default();
        let now = Instant::now();
        assert_eq!(scanner.started(&listening, None, "a", 1), Verdict::Play);
        // A voice that starts meanwhile is kept, on another channel or
        // the same one.
        assert_eq!(scanner.started(&listening, None, "b", 2), Verdict::Keep);
        assert_eq!(scanner.started(&listening, None, "a", 3), Verdict::Keep);
        assert!(scanner.plays(1));
        assert!(!scanner.plays(2));
        // A channel that is not in the list is never played.
        assert_eq!(scanner.started(&listening, None, "c", 4), Verdict::Keep);
        // The end of a voice that was kept changes nothing.
        scanner.ended(&listening, 2, now);
        assert_eq!(scanner.target(&listening, now), Some("a"));
        assert_eq!(scanner.deadline(), None);
        // Once it is over, the next voice plays.
        scanner.ended(&listening, 1, now);
        assert_eq!(scanner.started(&listening, None, "b", 5), Verdict::Play);
    }

    #[test]
    fn scanning_holds_the_key_on_the_channel_last_heard() {
        let listening = Listening {
            hold: 10,
            ..scan(&["a", "b"], None)
        };
        let mut scanner = Scanner::default();
        let now = Instant::now();
        assert_eq!(scanner.target(&listening, now), None);
        scanner.started(&listening, Some("a"), "b", 1);
        assert_eq!(scanner.target(&listening, now), Some("b"));
        scanner.ended(&listening, 1, now);
        // During the hold time the key talks there.
        let during = now + Duration::from_secs(9);
        assert_eq!(scanner.target(&listening, during), Some("b"));
        // After it, to the selected channel again.
        let after = now + Duration::from_secs(10);
        assert_eq!(scanner.target(&listening, after), None);
        assert!(scanner.expire(after));
        // A voice on another channel during the hold time plays, and
        // takes the key with it.
        scanner.started(&listening, Some("a"), "b", 2);
        scanner.ended(&listening, 2, now);
        assert_eq!(
            scanner.started(&listening, Some("a"), "a", 3),
            Verdict::Play
        );
        assert_eq!(scanner.target(&listening, during), Some("a"));
    }

    #[test]
    fn the_priority_channel_cuts_in() {
        let listening = scan(&["a", "b", "p"], Some("p"));
        let mut scanner = Scanner::default();
        let now = Instant::now();
        assert_eq!(scanner.started(&listening, None, "a", 1), Verdict::Play);
        assert_eq!(
            scanner.started(&listening, None, "p", 2),
            Verdict::CutIn(vec![1])
        );
        assert!(!scanner.plays(1));
        assert_eq!(scanner.target(&listening, now), Some("p"));
        // Nothing cuts in on the priority channel, itself included.
        assert_eq!(scanner.started(&listening, None, "b", 3), Verdict::Keep);
        assert_eq!(scanner.started(&listening, None, "p", 4), Verdict::Keep);
        // The voice that was cut ends later: nothing changes.
        scanner.ended(&listening, 1, now);
        assert_eq!(scanner.target(&listening, now), Some("p"));
        scanner.ended(&listening, 2, now);
        assert_eq!(scanner.deadline(), Some(now + Duration::from_secs(4)));
        // With nothing playing, the priority channel plays as any other.
        assert_eq!(scanner.started(&listening, None, "p", 5), Verdict::Play);
    }

    #[test]
    fn talking_to_a_channel_holds_the_key_there_again() {
        let listening = scan(&["a", "b"], None);
        let mut scanner = Scanner::default();
        let now = Instant::now();
        scanner.started(&listening, Some("a"), "b", 1);
        scanner.ended(&listening, 1, now);
        // The answer is given late in the hold time: it starts again.
        let later = now + Duration::from_secs(3);
        scanner.talked(&listening, Some("a"), "b", later);
        assert_eq!(
            scanner.target(&listening, now + Duration::from_secs(6)),
            Some("b")
        );
        assert_eq!(scanner.deadline(), Some(later + Duration::from_secs(4)));
        // Where the key does not follow the voices heard, it does not.
        let plain = Listening::default();
        let mut scanner = Scanner::default();
        scanner.talked(&plain, Some("a"), "b", now);
        assert_eq!(scanner.deadline(), None);
    }

    /// Talking to a channel that this device does not play live, as a
    /// command can, holds the key nowhere: no voice is heard from it.
    #[test]
    fn talking_to_a_channel_that_is_not_live_holds_nothing() {
        let listening = scan(&["a", "b"], None);
        let mut scanner = Scanner::default();
        let now = Instant::now();
        scanner.talked(&listening, Some("a"), "c", now);
        assert_eq!(scanner.target(&listening, now), None);
        assert_eq!(scanner.deadline(), None);
        // The selected channel is live, in the list or not.
        scanner.talked(&listening, Some("c"), "c", now);
        assert_eq!(scanner.target(&listening, now), Some("c"));
    }

    /// Choosing a conversation ends a hold time. A voice that plays
    /// keeps the key until it ends.
    #[test]
    fn choosing_a_conversation_ends_the_hold_time() {
        let listening = scan(&["a", "b"], None);
        let mut scanner = Scanner::default();
        let now = Instant::now();
        scanner.started(&listening, Some("a"), "b", 1);
        scanner.ended(&listening, 1, now);
        assert_eq!(scanner.target(&listening, now), Some("b"));
        scanner.release();
        assert_eq!(scanner.target(&listening, now), None);
        assert_eq!(scanner.deadline(), None);
        scanner.started(&listening, Some("a"), "b", 2);
        scanner.release();
        assert_eq!(scanner.target(&listening, now), Some("b"));
    }

    #[test]
    fn a_voice_that_is_dropped_starts_no_hold_time() {
        let listening = scan(&["a", "b"], None);
        let mut scanner = Scanner::default();
        let now = Instant::now();
        scanner.started(&listening, None, "a", 1);
        assert_eq!(scanner.streams(), vec![1]);
        scanner.dropped(1);
        assert_eq!(scanner.target(&listening, now), None);
        assert_eq!(scanner.deadline(), None);
        assert_eq!(scanner.started(&listening, None, "b", 2), Verdict::Play);
    }

    #[test]
    fn a_priority_channel_counts_only_while_scanning() {
        let listening = Listening {
            priority: Some("p".into()),
            ..Listening::default()
        };
        let mut scanner = Scanner::default();
        assert_eq!(scanner.started(&listening, None, "a", 1), Verdict::Play);
        assert_eq!(scanner.started(&listening, None, "p", 2), Verdict::Play);
    }

    #[test]
    fn a_change_of_settings_stops_what_is_no_longer_live() {
        let mut listening = scan(&["a", "b"], None);
        let mut scanner = Scanner::default();
        let now = Instant::now();
        scanner.started(&listening, None, "a", 1);
        listening.scan.remove("a");
        assert_eq!(scanner.no_longer_live(&listening, None), vec![1]);
        assert_eq!(scanner.target(&listening, now), None);
        // A hold on a channel that is no longer live ends too.
        scanner.started(&listening, None, "b", 2);
        scanner.ended(&listening, 2, now);
        listening.scan.remove("b");
        assert!(scanner.no_longer_live(&listening, None).is_empty());
        assert_eq!(scanner.target(&listening, now), None);
        assert_eq!(scanner.deadline(), None);
    }

    #[test]
    fn losing_the_connection_clears_everything() {
        let listening = scan(&["a"], None);
        let mut scanner = Scanner::default();
        let now = Instant::now();
        scanner.started(&listening, None, "a", 1);
        scanner.clear();
        assert_eq!(scanner.target(&listening, now), None);
        assert_eq!(scanner.started(&listening, None, "a", 2), Verdict::Play);
    }
}
