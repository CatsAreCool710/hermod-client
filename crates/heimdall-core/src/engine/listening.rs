//! How the account listens to its channels, on this device: what the
//! settings in [`super::listen`] decide is carried out here.
//!
//! The settings are the account's, kept in its vault. Which channel is
//! selected is this device's own, so two devices of one account can
//! play different channels live.
//!
//! A device that does not play a channel live says so in the presence it
//! gives that channel, which only the channel's members can read. The
//! other members' apps then leave the account out of those who can
//! hear, while every device it has in the channel says the same.

use heimdall_proto::Target;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::listen::{ListenMode, MOST_HOLD, SwitchAnnounce, Verdict};
use super::{Event, Mic, Out, Session, Source, Speaker, Tone, channel_words};

/// How long a voice may go without a frame before another voice may
/// take its place while scanning. Voice is sent all through talking,
/// silence included, so a gap this long is a lost ending or a link
/// that stalled. Without another voice, the wait is the longer one
/// that every voice has.
const SCAN_SILENCE: std::time::Duration = std::time::Duration::from_secs(3);

/// How long after the selection or the settings change this device
/// tells its channels which of them it plays live: moving through a
/// list tells nothing until it rests.
const TELL_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

/// A change to how the account listens ([`super::Command::Listen`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListenAct {
    /// Listen to all channels, one channel at a time, or scan.
    Mode(ListenMode),
    /// Add a channel to the scan list.
    ScanAdd(String),
    /// Take a channel off the scan list.
    ScanRemove(String),
    /// The channel whose voice cuts in while scanning; `None` for none.
    Priority(Option<String>),
    /// The hold time in seconds, 0 to 30.
    Hold(u8),
    /// With all channels: whether the push-to-talk key talks to the
    /// channel last heard for the hold time.
    TalkBack(bool),
    /// How a change of where the push-to-talk key talks is announced.
    Announce(SwitchAnnounce),
    /// Set the scan list, the priority channel, the hold time and how
    /// a change of channel is announced in one go, as a settings
    /// dialog does. A priority channel that is not in `channels` is
    /// put on the list.
    Scan {
        channels: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<String>,
        hold: u8,
        announce: SwitchAnnounce,
    },
    /// Say how the account listens.
    Show,
}

/// The settings in words, one sentence each.
pub fn listening_lines(
    mode: ListenMode,
    scan: &[String],
    priority: Option<&str>,
    hold: u8,
    talk_back: bool,
    announce: SwitchAnnounce,
) -> Vec<String> {
    let mut lines = vec![match mode {
        ListenMode::All => "Listening to all channels: every connected channel is heard.".to_string(),
        ListenMode::One => "Listening to one channel at a time: only the selected channel is heard live. The other channels stay connected, their messages arrive, and their voice is kept as missed voice messages where the channel keeps voice messages.".to_string(),
        ListenMode::Scan => "Scanning: the channels of the scan list are heard, one voice at a time.".to_string(),
    }];
    lines.push(match scan {
        [] => "The scan list is empty.".to_string(),
        list => format!("Scan list: {}.", list.join(", ")),
    });
    lines.push(match priority {
        Some(channel) => format!("Priority channel: {channel}."),
        None => "No priority channel.".to_string(),
    });
    lines.push(match hold {
        1 => "Hold time: 1 second.".to_string(),
        n => format!("Hold time: {n} seconds."),
    });
    lines.push(format!(
        "Talk back to the last channel heard: {}.",
        if talk_back { "on" } else { "off" }
    ));
    lines.push(
        match announce {
            SwitchAnnounce::Speech => "A change of channel is said.",
            SwitchAnnounce::Sound => "A change of channel plays a sound.",
            SwitchAnnounce::Off => "A change of channel is not announced.",
        }
        .to_string(),
    );
    lines
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// The channel selected on this device, by its key.
    fn selected_key(&self) -> Option<String> {
        match &self.selected {
            Some(Target::Channel(name)) => Some(heimdall_proto::channel_key(name)),
            _ => None,
        }
    }

    /// A channel of the lists, by its key.
    fn channel_of_key(&self, key: &str) -> Option<String> {
        self.vault
            .channels
            .iter()
            .find(|name| heimdall_proto::channel_key(name) == key)
            .cloned()
    }

    /// Whether this device plays room `id` live: a contact's always, a
    /// channel's as the listening settings say.
    pub(super) fn plays_live(&self, id: &str) -> bool {
        match self.rooms.get(id).map(|r| &r.conversation) {
            Some(Target::Channel(name)) => self.vault.listening.live(
                &heimdall_proto::channel_key(name),
                self.selected_key().as_deref(),
            ),
            _ => true,
        }
    }

    /// Voices that stopped being played for reasons of their own are not
    /// playing as far as scanning goes.
    fn scanner_sync(&mut self) {
        for stream in self.scanner.streams() {
            if !self.streams.get(&stream).is_some_and(|i| !i.ignored) {
                self.scanner.dropped(stream);
            }
        }
    }

    /// Voices stopped being played for a reason of their own: this
    /// device is deafened, Solo is on, a voice is muted, or their room
    /// is gone. The push-to-talk key follows them no longer, at once,
    /// and the apps are told: they take where the key talks from what
    /// they were told last.
    pub(super) fn voices_cut(&mut self) {
        self.scanner_sync();
        self.listen_at = self.scanner.deadline();
        self.key_changed(true);
    }

    /// Stops playing these voices. The names of those who were
    /// talking, and whether what they say is kept as missed voice
    /// messages: it is where the channel keeps voice messages, since
    /// the message is the server's copy.
    fn stop_voices(&mut self, streams: &[u32]) -> (Vec<String>, bool) {
        let mut names = Vec::new();
        let mut kept = true;
        for stream in streams {
            if let Some(i) = self.streams.get_mut(stream)
                && !i.ignored
            {
                i.ignored = true;
                names.push(i.from.clone());
                if let Source::Room(id) = &i.source {
                    kept &= self
                        .rooms
                        .get(id)
                        .is_some_and(|r| r.retention.keeps_voice());
                }
                self.speaker.voice_ended(*stream);
            }
        }
        (names, kept)
    }

    /// A voice starts in room `id`. Whether it is played: a contact's
    /// always, a channel's as the listening settings say. One that is
    /// not played is kept as a missed voice message.
    pub(super) fn voice_starts(&mut self, id: &str, stream: u32) -> bool {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return true;
        };
        self.scanner_sync();
        // A voice whose end never came, the message lost, would keep
        // every other scanned channel out until it is given up. It is
        // over for scanning once nothing came of it for a while and
        // another voice starts.
        let now = Instant::now();
        let stale: Vec<u32> = self
            .scanner
            .streams()
            .into_iter()
            .filter(|playing| {
                *playing != stream
                    && self
                        .streams
                        .get(playing)
                        .is_some_and(|i| i.heard + SCAN_SILENCE <= now)
            })
            .collect();
        for playing in stale {
            tracing::debug!(stream = playing, "a voice went quiet: scanning goes on");
            self.incoming_end(playing, None);
        }
        let key = heimdall_proto::channel_key(&name);
        let selected = self.selected_key();
        let verdict =
            self.scanner
                .started(&self.vault.listening, selected.as_deref(), &key, stream);
        let played = match verdict {
            Verdict::Play => true,
            Verdict::Keep => false,
            Verdict::CutIn(cut) => {
                let (names, kept) = self.stop_voices(&cut);
                if !names.is_empty() {
                    self.say(format!(
                        "{} cuts in. What {} was saying is {}",
                        channel_words(&name),
                        names.join(", "),
                        if kept {
                            "kept as a missed voice message."
                        } else {
                            "not kept: that channel keeps no voice messages."
                        }
                    ));
                }
                true
            }
        };
        if played {
            self.listen_at = self.scanner.deadline();
            self.key_changed(true);
        }
        played
    }

    /// A voice ended. If it was playing from a channel, the hold time
    /// starts.
    pub(super) fn voice_over(&mut self, stream: u32) {
        if !self.scanner.plays(stream) {
            return;
        }
        let listening = self.vault.listening.clone();
        self.scanner.ended(&listening, stream, Instant::now());
        self.listen_at = self.scanner.deadline();
        self.key_changed(true);
    }

    /// This device stopped talking to a channel: the hold time starts
    /// again there, where the push-to-talk key follows the voices heard.
    pub(super) fn talked_to(&mut self, to: &Target) {
        let Target::Channel(name) = to else {
            return;
        };
        self.scanner_sync();
        let listening = self.vault.listening.clone();
        let selected = self.selected_key();
        self.scanner.talked(
            &listening,
            selected.as_deref(),
            &heimdall_proto::channel_key(name),
            Instant::now(),
        );
        self.listen_at = self.scanner.deadline();
        self.key_changed(true);
    }

    /// The hold time is over: the push-to-talk key talks to the selected
    /// conversation again.
    pub(super) fn listen_due(&mut self) {
        self.listen_at = None;
        self.scanner.expire(Instant::now());
        self.listen_at = self.scanner.deadline();
        self.key_changed(true);
    }

    /// The channel the push-to-talk key talks to in place of the
    /// selected conversation: the one a voice plays from, or the one
    /// held after a voice.
    ///
    /// Not a channel where this account is a Listener: it cannot talk
    /// there, so the key stays on the selected conversation.
    pub(super) fn held_target(&self) -> Option<Target> {
        let key = self.scanner.target(&self.vault.listening, Instant::now())?;
        let to = self.channel_of_key(key).map(Target::Channel)?;
        let listener = self.room_of(&to).is_some_and(|id| self.listens_only(&id));
        (!listener).then_some(to)
    }

    /// Where the push-to-talk key talks may have changed. The apps are
    /// told, and a change that scanning or talking back made is
    /// announced (`announce`) as the account chose: its name said, a
    /// sound, or nothing. A change the person made by selecting is not.
    pub(super) fn key_changed(&mut self, announce: bool) {
        let held = self.held_target();
        let now = held.clone().or_else(|| self.selected.clone());
        if held != self.held_said {
            self.held_said = held.clone();
            self.emit_talk_targets();
        }
        if now == self.key_now {
            return;
        }
        self.key_now = now.clone();
        let Some(now) = now.filter(|_| announce) else {
            return;
        };
        match self.vault.listening.announce {
            SwitchAnnounce::Off => {}
            SwitchAnnounce::Sound => self.speaker.tone(Tone::ChannelChanged),
            SwitchAnnounce::Speech => {
                let name = self.said_name(&now);
                self.say(if held.is_some() {
                    format!("To {name}.")
                } else {
                    format!("Back to {name}.")
                });
            }
        }
    }

    /// The settings or the selection changed: voices from channels that
    /// are no longer live stop, the apps are told the settings, and the
    /// channels are told soon which of them this device plays live.
    pub(super) fn listening_changed(&mut self) {
        self.scanner_sync();
        let listening = self.vault.listening.clone();
        let gone = self
            .scanner
            .no_longer_live(&listening, self.selected_key().as_deref());
        let _ = self.stop_voices(&gone);
        self.listen_at = self.scanner.deadline();
        self.key_changed(false);
        // A channel this device plays live from now on is told at once:
        // until it is, its people take this account for one that does
        // not hear them. One it stopped playing is told a moment later,
        // so that turning the selection past it tells it nothing.
        let hears_again = self.rooms.iter().any(|(id, r)| {
            matches!(r.conversation, Target::Channel(_))
                && r.announced
                && self.told_elsewhere.get(id).copied().unwrap_or(false)
                && self.plays_live(id)
        });
        let wait = if hears_again {
            std::time::Duration::ZERO
        } else {
            TELL_AFTER
        };
        self.tell_at = Some(Instant::now() + wait);
        if self.listening_told.as_ref() != Some(&listening) {
            self.listening_told = Some(listening);
            self.emit_listening();
            // Who counts as hearing follows the mode.
            self.lists_changed();
        }
    }

    /// Tells the apps how the account listens, with channels as the
    /// lists name them.
    pub(super) fn emit_listening(&mut self) {
        let l = self.vault.listening.clone();
        let mut scan: Vec<String> = l
            .scan
            .iter()
            .filter_map(|key| self.channel_of_key(key))
            .collect();
        scan.sort_by_key(|name| name.to_lowercase());
        let priority = l
            .priority
            .as_deref()
            .and_then(|key| self.channel_of_key(key));
        self.emit(Event::Listening {
            mode: l.mode,
            scan,
            priority,
            hold: l.hold.min(MOST_HOLD),
            talk_back: l.talk_back,
            announce: l.announce,
        });
    }

    /// Tells each channel again whether this device plays it live, where
    /// that changed since it was last told.
    pub(super) fn tell_due(&mut self) -> Vec<Out> {
        self.tell_at = None;
        let ids: Vec<String> = self
            .rooms
            .iter()
            .filter(|(_, r)| matches!(r.conversation, Target::Channel(_)) && r.announced)
            .map(|(id, _)| id.clone())
            .collect();
        let mut out = Vec::new();
        for id in ids {
            let elsewhere = !self.plays_live(&id);
            if self.told_elsewhere.get(&id).copied().unwrap_or(false) != elsewhere {
                out.extend(self.announce(&id, None, false));
            }
        }
        out
    }

    /// The members of room `id` who are in it now with no device that
    /// plays it live: every device they have there says it plays another
    /// channel.
    pub(super) fn listening_elsewhere(&self, id: &str) -> Vec<String> {
        let Some(r) = self.rooms.get(id) else {
            return Vec::new();
        };
        let quiet = self.elsewhere.get(id);
        let mut all: std::collections::BTreeMap<&str, bool> = std::collections::BTreeMap::new();
        for (sub, who) in &r.subs {
            let Some(address) = who.as_deref() else {
                continue;
            };
            let is_quiet = quiet.is_some_and(|q| q.contains(sub));
            all.entry(address)
                .and_modify(|every| *every &= is_quiet)
                .or_insert(is_quiet);
        }
        all.into_iter()
            .filter(|(_, every)| *every)
            .map(|(address, _)| address.to_string())
            .collect()
    }

    /// Changes how the account listens, or says how it does.
    pub(super) fn listen(&mut self, act: ListenAct) -> Vec<Out> {
        let l = self.vault.listening.clone();
        match act {
            ListenAct::Show => {
                let mut scan: Vec<String> = l
                    .scan
                    .iter()
                    .filter_map(|key| self.channel_of_key(key))
                    .map(|name| channel_words(&name))
                    .collect();
                scan.sort_by_key(|name| name.to_lowercase());
                let priority = l
                    .priority
                    .as_deref()
                    .and_then(|key| self.channel_of_key(key))
                    .map(|name| channel_words(&name));
                self.say(
                    listening_lines(
                        l.mode,
                        &scan,
                        priority.as_deref(),
                        l.hold.min(MOST_HOLD),
                        l.talk_back,
                        l.announce,
                    )
                    .join("\n"),
                );
                Vec::new()
            }
            ListenAct::Mode(mode) => {
                if l.mode == mode {
                    self.say(match mode {
                        ListenMode::All => "You are listening to all channels already.",
                        ListenMode::One => "You are listening to one channel at a time already.",
                        ListenMode::Scan => "You are scanning already.",
                    });
                    return Vec::new();
                }
                self.say(match mode {
                    ListenMode::All => "Listening to all channels. Every connected channel is heard.".to_string(),
                    ListenMode::One => "Listening to one channel at a time. Only the selected channel is heard live. The other channels stay connected: their messages arrive, and their voice is kept as missed voice messages where the channel keeps voice messages.".to_string(),
                    ListenMode::Scan => match l.scan.len() {
                        0 => "Scanning. The scan list is empty, so only the selected channel is heard. Add channels to the scan list.".to_string(),
                        1 => "Scanning 1 channel, one voice at a time.".to_string(),
                        n => format!("Scanning {n} channels, one voice at a time."),
                    },
                });
                self.edit(move |v| v.listening.mode = mode)
            }
            ListenAct::Scan {
                channels,
                priority,
                hold,
                announce,
            } => {
                if hold > MOST_HOLD {
                    self.say(format!("The hold time is 0 to {MOST_HOLD} seconds."));
                    return Vec::new();
                }
                if let Some(missing) = channels
                    .iter()
                    .chain(priority.iter())
                    .find(|name| !self.has_channel(name))
                {
                    self.say(format!("{missing} is not in your channels."));
                    return Vec::new();
                }
                let priority_key = priority.as_deref().map(heimdall_proto::channel_key);
                let scan: std::collections::BTreeSet<String> = channels
                    .iter()
                    .map(|name| heimdall_proto::channel_key(name))
                    .chain(priority_key.clone())
                    .collect();
                let listed = match scan.len() {
                    0 => "The scan list is empty".to_string(),
                    1 => "The scan list has 1 channel".to_string(),
                    n => format!("The scan list has {n} channels"),
                };
                let first = match &priority {
                    Some(name) => format!("{} is the priority channel", channel_words(name)),
                    None => "there is no priority channel".to_string(),
                };
                let held = match hold {
                    1 => "1 second".to_string(),
                    n => format!("{n} seconds"),
                };
                self.say(format!("{listed}, {first}, and the hold time is {held}."));
                self.edit(move |v| {
                    v.listening.scan = scan.clone();
                    v.listening.priority = priority_key.clone();
                    v.listening.hold = hold;
                    v.listening.announce = announce;
                })
            }
            ListenAct::ScanAdd(channel) => {
                if !self.has_channel(&channel) {
                    self.say(format!("{channel} is not in your channels."));
                    return Vec::new();
                }
                let key = heimdall_proto::channel_key(&channel);
                let shown = channel_words(&channel);
                if l.scan.contains(&key) {
                    self.say(format!("{shown} is on the scan list already."));
                    return Vec::new();
                }
                self.say(match l.scan.len() + 1 {
                    1 => format!("Added {shown} to the scan list. It has 1 channel."),
                    n => format!("Added {shown} to the scan list. It has {n} channels."),
                });
                self.edit(move |v| {
                    v.listening.scan.insert(key.clone());
                })
            }
            ListenAct::ScanRemove(channel) => {
                let key = heimdall_proto::channel_key(&channel);
                let shown = channel_words(&channel);
                if !l.scan.contains(&key) {
                    self.say(format!("{shown} is not on the scan list."));
                    return Vec::new();
                }
                let was_priority = l.priority.as_deref() == Some(key.as_str());
                self.say(if was_priority {
                    format!(
                        "Took {shown} off the scan list. It was the priority channel: there is none now."
                    )
                } else {
                    format!("Took {shown} off the scan list.")
                });
                self.edit(move |v| {
                    v.listening.scan.remove(&key);
                    if v.listening.priority.as_deref() == Some(key.as_str()) {
                        v.listening.priority = None;
                    }
                })
            }
            ListenAct::Priority(None) => {
                if l.priority.is_none() {
                    self.say("There is no priority channel already.");
                    return Vec::new();
                }
                self.say("There is no priority channel now.");
                self.edit(|v| v.listening.priority = None)
            }
            ListenAct::Priority(Some(channel)) => {
                if !self.has_channel(&channel) {
                    self.say(format!("{channel} is not in your channels."));
                    return Vec::new();
                }
                let key = heimdall_proto::channel_key(&channel);
                let shown = channel_words(&channel);
                if l.priority.as_deref() == Some(key.as_str()) {
                    self.say(format!("{shown} is the priority channel already."));
                    return Vec::new();
                }
                self.say(if l.scan.contains(&key) {
                    format!(
                        "{shown} is the priority channel. While you scan, its voice cuts in on another channel's."
                    )
                } else {
                    format!(
                        "{shown} is the priority channel, and is on the scan list now. While you scan, its voice cuts in on another channel's."
                    )
                });
                self.edit(move |v| {
                    v.listening.scan.insert(key.clone());
                    v.listening.priority = Some(key.clone());
                })
            }
            ListenAct::Hold(seconds) => {
                if seconds > MOST_HOLD {
                    self.say(format!("The hold time is 0 to {MOST_HOLD} seconds."));
                    return Vec::new();
                }
                self.say(match seconds {
                    0 => "The hold time is 0 seconds: the push-to-talk key goes back to the selected conversation as soon as a voice ends.".to_string(),
                    1 => "The hold time is 1 second.".to_string(),
                    n => format!("The hold time is {n} seconds."),
                });
                self.edit(move |v| v.listening.hold = seconds)
            }
            ListenAct::TalkBack(on) => {
                if l.talk_back == on {
                    self.say(if on {
                        "Talk back to the last channel heard is on already."
                    } else {
                        "Talk back to the last channel heard is off already."
                    });
                    return Vec::new();
                }
                self.say(if on {
                    let hold = match l.hold.min(MOST_HOLD) {
                        1 => "1 second".to_string(),
                        n => format!("{n} seconds"),
                    };
                    format!(
                        "Talk back to the last channel heard is on. While you listen to all channels, the push-to-talk key talks to the channel a voice came from for {hold} after it ends, then to the selected conversation again."
                    )
                } else {
                    "Talk back to the last channel heard is off. The push-to-talk key talks to the selected conversation.".to_string()
                });
                self.edit(move |v| v.listening.talk_back = on)
            }
            ListenAct::Announce(how) => {
                self.say(match how {
                    SwitchAnnounce::Speech => {
                        "When the push-to-talk key moves to another channel, its name is said."
                    }
                    SwitchAnnounce::Sound => {
                        "When the push-to-talk key moves to another channel, a sound plays."
                    }
                    SwitchAnnounce::Off => {
                        "When the push-to-talk key moves to another channel, nothing is announced."
                    }
                });
                self.edit(move |v| v.listening.announce = how)
            }
        }
    }

    /// Connects every channel, or disconnects every one.
    pub(super) fn set_all_connected(&mut self, connected: bool) -> Vec<Out> {
        let channels = self.vault.channels.clone();
        if channels.is_empty() {
            self.say("You have no channels.");
            return Vec::new();
        }
        let count = |n: usize| match n {
            1 => "1 channel".to_string(),
            n => format!("{n} channels"),
        };
        if connected {
            let keys: Vec<String> = channels
                .iter()
                .filter(|name| self.disconnected(name))
                .map(|name| heimdall_proto::channel_key(name))
                .collect();
            if keys.is_empty() {
                self.say("Every channel is connected already.");
                return Vec::new();
            }
            self.say(format!(
                "Connected {}. What was said while they were disconnected comes from their history.",
                count(keys.len())
            ));
            return self.edit(move |v| {
                for key in &keys {
                    v.disconnected.remove(key);
                    v.connection_owed.insert(key.clone());
                }
            });
        }
        // Each channel is told before it is left. One that cannot be
        // told now stays connected.
        let mut out = Vec::new();
        let mut keys = Vec::new();
        let mut waiting = Vec::new();
        let connected: Vec<String> = channels
            .into_iter()
            .filter(|name| !self.disconnected(name))
            .collect();
        for name in &connected {
            let id = self.channel_room(name).id();
            match self.disconnect_note(&id) {
                Some(note) => {
                    out.push(note);
                    keys.push(heimdall_proto::channel_key(name));
                }
                None => waiting.push(channel_words(name)),
            }
        }
        if keys.is_empty() && waiting.is_empty() {
            self.say("Every channel is disconnected already.");
            return Vec::new();
        }
        let mut text = match keys.len() {
            0 => String::new(),
            n => format!(
                "Disconnected {}. You stay a member of each. Nothing comes from them until you connect them again.",
                count(n)
            ),
        };
        if !waiting.is_empty() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&format!(
                "Not open on this device yet, so still connected: {}. Try again in a moment.",
                waiting.join(", ")
            ));
        }
        self.say(text);
        if !keys.is_empty() {
            out.extend(self.edit(move |v| {
                for key in &keys {
                    v.disconnected.insert(key.clone());
                    v.connection_owed.remove(key);
                }
            }));
        }
        out
    }
}
