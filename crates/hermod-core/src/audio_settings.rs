//! This computer's audio choices, shared by every Hermod app on it: the
//! microphone and speakers to use, whether you are deafened, noise
//! suppression, and which sounds are turned off; and how long it is idle
//! before you show as away. Kept in `audio.json` in the app's data folder;
//! without a data folder they last until the app closes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::audio::Tone;

const FILE: &str = "audio.json";

/// How loud sounds play at first, in percent.
pub const DEFAULT_SOUNDS_VOLUME: u16 = 50;
/// The loudest sounds play: as the sound file is.
pub const MAX_SOUNDS_VOLUME: u16 = 100;

/// The loudest the microphone can be turned up, in percent.
pub const MAX_MIC_VOLUME: u16 = 200;
/// The loudest everything Hermod plays can be, in percent: as it comes.
pub const MAX_OUTPUT_VOLUME: u16 = 100;

/// Minutes idle before you show as away, unless changed.
pub const DEFAULT_AWAY_MINUTES: u32 = 10;

/// The choices offered for it: 0 is never.
pub const AWAY_MINUTES: [u32; 6] = [0, 5, 10, 15, 30, 60];

/// How fast stored turns can play, in percent.
pub const REPLAY_SPEEDS: [u16; 5] = [100, 125, 150, 175, 200];

/// How a replay speed reads.
pub fn replay_speed_words(percent: u16) -> String {
    match percent {
        100 => "Normal speed".into(),
        n => format!("{} times as fast", f32::from(n) / 100.0),
    }
}

/// How a choice of [`AWAY_MINUTES`] reads.
pub fn away_words(minutes: u32) -> String {
    match minutes {
        0 => "Never".into(),
        1 => "After 1 minute".into(),
        n => format!("After {n} minutes"),
    }
}

/// For serde: a setting is kept only when it is not the default.
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// For serde: a packet length that is not one of those offered (a file
/// edited by hand) is the default, as [`AudioSettings::checked`] does
/// for the other choices. The rest of the file still counts.
fn packets_or_default<'de, D: serde::Deserializer<'de>>(
    from: D,
) -> Result<PacketsChoice, D::Error> {
    let ms = u32::deserialize(from)?;
    Ok(PacketLength::of_ms(ms).map_or(PacketsChoice::Auto, PacketsChoice::Fixed))
}

/// For serde: a packet length kept to is written as its ms. Automatic
/// is the default and is not written.
fn packets_as_ms<S: serde::Serializer>(choice: &PacketsChoice, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_u32(choice.fixed().map_or(0, PacketLength::ms))
}

/// For serde: a number is kept only when it is not `N`, its default.
fn is_u16<const N: u16>(v: &u16) -> bool {
    *v == N
}

/// For serde: as [`is_u16`].
fn is_u32<const N: u32>(v: &u32) -> bool {
    *v == N
}

/// How much background noise is taken out of your microphone before your
/// voice is sent: with RNNoise, a neural network made for speech.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(strum::IntoStaticStr, strum::EnumString)]
#[strum(serialize_all = "kebab-case", ascii_case_insensitive)]
pub enum NoiseSuppression {
    /// As the microphone hears it.
    #[default]
    Off,
    /// Some noise taken out, with some of the room kept so voices sound
    /// natural.
    Low,
    /// As much noise as RNNoise takes out.
    Medium,
    /// That, and silence between words.
    High,
}

impl NoiseSuppression {
    pub const ALL: [NoiseSuppression; 4] = [
        NoiseSuppression::Off,
        NoiseSuppression::Low,
        NoiseSuppression::Medium,
        NoiseSuppression::High,
    ];

    /// The word the terminal clients take.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// For a list of choices.
    pub fn describe(self) -> &'static str {
        match self {
            NoiseSuppression::Off => "Off",
            NoiseSuppression::Low => "Low: removes some noise, keeps room sound",
            NoiseSuppression::Medium => "Medium: removes as much noise as it can",
            NoiseSuppression::High => "High: also silences gaps between words",
        }
    }

    /// By its word, in any case.
    pub fn named(word: &str) -> Option<Self> {
        word.trim().parse().ok()
    }
}

/// How your voice is sent: the more data, the clearer. See
/// [`crate::audio`] for each one's codec and packets.
pub use hermod_proto::moderation::VoiceQuality as Quality;

/// How much voice one packet of Standard, High or UHQ carries:
/// 10 ms, which is heard soonest, or 20 or 40 ms, which take less
/// data.
pub use hermod_proto::moderation::PacketLength;

/// How a packet length reads in a list of choices.
pub fn packet_words(length: PacketLength) -> &'static str {
    match length {
        PacketLength::Ms10 => "10 ms: least delay",
        PacketLength::Ms20 => "20 ms: less data, about 44 kbit/s less",
        PacketLength::Ms40 => {
            "40 ms: least data, about 67 kbit/s less at standard quality. High and UHQ go in 20 ms"
        }
    }
}

/// How long your voice packets are at Standard, High and UHQ:
/// left to the app, or one length kept to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PacketsChoice {
    /// 10 ms packets while your connection does well, and 20 ms ones
    /// and then 40 ms ones while it does not ([`crate::adapt`]).
    #[default]
    Auto,
    Fixed(PacketLength),
}

impl PacketsChoice {
    pub const ALL: [PacketsChoice; 4] = [
        PacketsChoice::Auto,
        PacketsChoice::Fixed(PacketLength::Ms10),
        PacketsChoice::Fixed(PacketLength::Ms20),
        PacketsChoice::Fixed(PacketLength::Ms40),
    ];

    /// The length kept to; none when automatic.
    pub fn fixed(self) -> Option<PacketLength> {
        match self {
            PacketsChoice::Auto => None,
            PacketsChoice::Fixed(length) => Some(length),
        }
    }

    /// As written and typed: `auto`, or the ms.
    pub fn name(self) -> String {
        match self {
            PacketsChoice::Auto => "auto".into(),
            PacketsChoice::Fixed(length) => length.ms().to_string(),
        }
    }

    /// The choice of a name: `auto` or `automatic` in any case, or a
    /// length in ms, with or without `ms` after it.
    pub fn named(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        if name == "auto" || name == "automatic" {
            return Some(PacketsChoice::Auto);
        }
        name.trim_end_matches("ms")
            .trim()
            .parse()
            .ok()
            .and_then(PacketLength::of_ms)
            .map(PacketsChoice::Fixed)
    }

    /// How it reads in a list of choices.
    pub fn describe(self) -> &'static str {
        match self {
            PacketsChoice::Auto => "Automatic: 10 ms, or longer on a poor connection",
            PacketsChoice::Fixed(length) => packet_words(length),
        }
    }
}

/// The quality chosen: automatic, or one kept to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityChoice {
    /// Standard at first; on a connection that could not keep up, a step
    /// lower, down to minimal, and back up once it does well
    /// ([`crate::adapt`]). Higher qualities require an explicit choice.
    #[default]
    Auto,
    Minimal,
    UltraLow,
    VeryLow,
    Low,
    Medium,
    Standard,
    High,
    Uhq,
}

impl QualityChoice {
    pub const ALL: [QualityChoice; 9] = [
        QualityChoice::Auto,
        QualityChoice::Minimal,
        QualityChoice::UltraLow,
        QualityChoice::VeryLow,
        QualityChoice::Low,
        QualityChoice::Medium,
        QualityChoice::Standard,
        QualityChoice::High,
        QualityChoice::Uhq,
    ];

    /// Where automatic quality starts, and the most it goes up to.
    pub const AUTO_START: Quality = Quality::Standard;

    /// The quality kept to; none when automatic.
    pub fn fixed(self) -> Option<Quality> {
        match self {
            QualityChoice::Auto => None,
            QualityChoice::Minimal => Some(Quality::Minimal),
            QualityChoice::UltraLow => Some(Quality::UltraLow),
            QualityChoice::VeryLow => Some(Quality::VeryLow),
            QualityChoice::Low => Some(Quality::Low),
            QualityChoice::Medium => Some(Quality::Medium),
            QualityChoice::Standard => Some(Quality::Standard),
            QualityChoice::High => Some(Quality::High),
            QualityChoice::Uhq => Some(Quality::Uhq),
        }
    }

    pub fn name(self) -> &'static str {
        match self.fixed() {
            None => "auto",
            Some(q) => q.name(),
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        if name.trim().eq_ignore_ascii_case("auto") {
            return Some(QualityChoice::Auto);
        }
        let q = Quality::named(name)?;
        Self::ALL.into_iter().find(|c| c.fixed() == Some(q))
    }

    /// How it reads in a list of choices.
    pub fn describe(self) -> &'static str {
        match self.fixed() {
            None => "Auto: standard, lowered automatically on a poor connection",
            Some(q) => quality_words(q),
        }
    }
}

/// How a quality reads in a list of choices: about what it sends,
/// headers and all. Standard, High and UHQ cost less in longer packets
/// ([`PacketLength`]). Below standard each packet carries the one
/// before it too, so a lost packet is heard whole: Medium takes the
/// same data as Standard in 40 ms packets.
pub fn quality_words(quality: Quality) -> &'static str {
    match quality {
        Quality::Minimal => {
            "Minimal: about 6 kbit/s, robotic and a quarter of a second later, the least data"
        }
        Quality::UltraLow => "Ultra low: about 11 kbit/s, robotic, for the worst connections",
        Quality::VeryLow => "Very low: about 31 kbit/s, telephone sound",
        Quality::Low => "Low: about 39 kbit/s, a little less clear",
        Quality::Medium => "Medium: about 58 kbit/s, holds up when packets are lost",
        Quality::Standard => "Standard: about 125 kbit/s, 80 in 20 ms packets, 58 in 40 ms packets",
        Quality::High => "High: about 141 kbit/s, 96 in 20 ms packets",
        Quality::Uhq => {
            "UHQ (ultra high quality): about 161 kbit/s, 116 in 20 ms packets, most data"
        }
    }
}

/// What happens when this device cannot keep up with the microphone's own
/// processing (echo cancellation, automatic gain, noise suppression):
/// what it falls behind by would make your voice ever later in the turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(strum::IntoStaticStr, strum::EnumString)]
#[strum(serialize_all = "kebab-case", ascii_case_insensitive)]
pub enum WhenTooSlow {
    /// Off for the rest of that turn, and said once; on again the next.
    #[default]
    TurnOff,
    /// Left on, and said once: your voice may come late.
    Warn,
    /// Left on, unsaid; only kept in the log.
    Nothing,
}

impl WhenTooSlow {
    pub const ALL: [WhenTooSlow; 3] = [
        WhenTooSlow::TurnOff,
        WhenTooSlow::Warn,
        WhenTooSlow::Nothing,
    ];

    pub fn name(self) -> &'static str {
        self.into()
    }

    pub fn describe(self) -> &'static str {
        match self {
            WhenTooSlow::TurnOff => "Turn them off until I stop talking, and tell me",
            WhenTooSlow::Warn => "Keep them on, and warn that my voice may lag",
            WhenTooSlow::Nothing => "Keep them on silently",
        }
    }

    /// By its word, in any case, with spaces for hyphens.
    pub fn named(word: &str) -> Option<Self> {
        word.trim().replace(' ', "-").parse().ok()
    }
}

/// How sure VOX must be that it hears speech before it talks for you.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(strum::IntoStaticStr, strum::EnumString)]
#[strum(serialize_all = "kebab-case", ascii_case_insensitive)]
pub enum VoxSensitivity {
    /// Only clear, steady speech: for a loud room.
    Lowest,
    VeryLow,
    /// Clear speech: for a noisy room.
    Low,
    #[default]
    Medium,
    High,
    /// Quiet speech too: for a quiet room or a soft voice.
    VeryHigh,
}

impl VoxSensitivity {
    pub const ALL: [VoxSensitivity; 6] = [
        VoxSensitivity::Lowest,
        VoxSensitivity::VeryLow,
        VoxSensitivity::Low,
        VoxSensitivity::Medium,
        VoxSensitivity::High,
        VoxSensitivity::VeryHigh,
    ];

    pub fn name(self) -> &'static str {
        self.into()
    }

    pub fn describe(self) -> &'static str {
        match self {
            VoxSensitivity::Lowest => "Lowest: only clear, steady speech, for a loud room",
            VoxSensitivity::VeryLow => "Very low",
            VoxSensitivity::Low => "Low: clear speech, for a noisy room",
            VoxSensitivity::Medium => "Medium",
            VoxSensitivity::High => "High",
            VoxSensitivity::VeryHigh => "Very high: quiet speech too, for a quiet room",
        }
    }

    /// By its word, in any case, with spaces for hyphens.
    pub fn named(word: &str) -> Option<Self> {
        word.trim().replace(' ', "-").parse().ok()
    }

    /// How likely speech must be, by RNNoise's reckoning, for VOX to
    /// count it.
    pub fn speech(self) -> f32 {
        match self {
            VoxSensitivity::Lowest => 0.98,
            VoxSensitivity::VeryLow => 0.95,
            VoxSensitivity::Low => 0.9,
            VoxSensitivity::Medium => 0.8,
            VoxSensitivity::High => 0.65,
            VoxSensitivity::VeryHigh => 0.5,
        }
    }

    /// How long speech must go on, in ms, before VOX opens: longer at the
    /// low end, so a cough, a laugh or a knock does not. The pre-roll
    /// (300 ms) still sends what came before.
    pub fn start_ms(self) -> u16 {
        match self {
            VoxSensitivity::Lowest => 150,
            VoxSensitivity::VeryLow => 100,
            VoxSensitivity::Low => 60,
            VoxSensitivity::Medium => 40,
            VoxSensitivity::High | VoxSensitivity::VeryHigh => 30,
        }
    }
}

/// How long VOX waits after you stop speaking before your turn ends, in
/// ms.
pub const VOX_HANGS: [u16; 5] = [500, 1000, 1500, 2000, 3000];

/// How a VOX wait reads.
pub fn vox_hang_words(ms: u16) -> String {
    crate::engine::span_words(&jiff::Span::new().milliseconds(ms))
}

/// Whether VOX listens for you to speak: read by the microphone as it
/// runs, so it is quick.
pub fn vox_on() -> bool {
    CURRENT.read().vox
}

/// Whether anything plays while you talk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(strum::IntoStaticStr, strum::EnumString)]
#[strum(serialize_all = "kebab-case", ascii_case_insensitive)]
pub enum Duplex {
    /// Others' voices play as [`WhileTalking`] says, and sounds play.
    #[default]
    Full,
    /// Nothing plays while you talk but your own turn's sounds: every
    /// other voice and sound is cut off until you are done.
    Half,
}

impl Duplex {
    pub const ALL: [Duplex; 2] = [Duplex::Full, Duplex::Half];

    /// The word the terminal clients take.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// For a list of choices.
    pub fn describe(self) -> &'static str {
        match self {
            Duplex::Full => "Full duplex: hear others and sounds while you talk",
            Duplex::Half => "Half duplex: hear nothing while you talk",
        }
    }

    /// By its word, in any case.
    pub fn named(word: &str) -> Option<Self> {
        word.trim().parse().ok()
    }
}

/// What other conversations' voices do while you talk, so speakers do not
/// carry them into your microphone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(strum::IntoStaticStr, strum::EnumString)]
#[strum(serialize_all = "kebab-case", ascii_case_insensitive)]
pub enum WhileTalking {
    /// They play as usual.
    Play,
    /// They play quieter.
    #[default]
    Quieter,
    /// They do not play until you let go; what they said meanwhile is
    /// not played afterwards.
    Silent,
}

impl WhileTalking {
    pub const ALL: [WhileTalking; 3] = [
        WhileTalking::Play,
        WhileTalking::Quieter,
        WhileTalking::Silent,
    ];

    /// The word the terminal clients take.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// For a list of choices.
    pub fn describe(self) -> &'static str {
        match self {
            WhileTalking::Play => "Play as usual",
            WhileTalking::Quieter => "Play quieter",
            WhileTalking::Silent => "Silent",
        }
    }

    /// By its word, in any case.
    pub fn named(word: &str) -> Option<Self> {
        word.trim().parse().ok()
    }

    /// What voices are multiplied by while you talk.
    pub fn gain(self) -> f32 {
        match self {
            WhileTalking::Play => 1.0,
            // About 12 dB down: still heard, too quiet to carry.
            WhileTalking::Quieter => 0.25,
            WhileTalking::Silent => 0.0,
        }
    }
}

/// Each setting not kept takes its default, as [`AudioSettings::default`]
/// gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// The microphone by name, as [`crate::audio::input_devices`] lists
    /// it; `None` for the system's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub microphone: Option<String>,
    /// The speakers by name; `None` for the system's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speakers: Option<String>,
    /// Nobody's voice plays, and nor do the sounds of turns starting and
    /// ending, until it is turned off again.
    pub deafened: bool,
    /// Your own voice plays here when you talk from another device of
    /// your account; off, that device's turns are only said.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hear_yourself: bool,
    /// How much noise is taken out of the microphone.
    #[serde(skip_serializing_if = "is_default")]
    pub noise_suppression: NoiseSuppression,
    /// How loud the microphone is taken, in percent, 0 to
    /// [`MAX_MIC_VOLUME`]: before echo cancellation, noise suppression
    /// and gain.
    #[serde(skip_serializing_if = "is_u16::<100>")]
    pub mic_volume: u16,
    /// How loud everything Hermod plays is, voices and sounds, in
    /// percent, 0 to [`MAX_OUTPUT_VOLUME`].
    #[serde(skip_serializing_if = "is_u16::<100>")]
    pub output_volume: u16,
    /// Takes what the speakers play out of the microphone (WebRTC's
    /// echo canceller), for talking without headphones while others'
    /// voices play.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub echo_cancellation: bool,
    /// Evens out how loud your voice is sent (WebRTC's automatic gain
    /// control), for a quiet microphone or a voice near and far.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_gain: bool,
    /// What other conversations' voices do while you talk.
    #[serde(skip_serializing_if = "is_default")]
    pub while_talking: WhileTalking,
    /// How fast stored turns play, in percent, one of [`REPLAY_SPEEDS`];
    /// live voice always plays as it comes.
    #[serde(skip_serializing_if = "is_u16::<100>")]
    pub replay_speed: u16,
    /// What happens when this device cannot keep up with the
    /// microphone's own processing.
    #[serde(skip_serializing_if = "is_default")]
    pub when_too_slow: WhenTooSlow,
    /// Hands-free: a turn starts when you speak and ends once you stop.
    /// While on, the microphone listens on this computer all the time;
    /// nothing is sent until you speak.
    #[serde(skip_serializing_if = "is_default")]
    pub vox: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub vox_sensitivity: VoxSensitivity,
    /// How long VOX waits after you stop, in ms, one of [`VOX_HANGS`].
    #[serde(skip_serializing_if = "is_u16::<1000>")]
    pub vox_hang_ms: u16,
    /// Maximum time between two hold-to-talk presses. Zero disables locking by time.
    #[serde(skip_serializing_if = "is_default")]
    pub talk_lock_ms: u16,
    /// Extra microphone time after releasing a granted hold. Off by default.
    #[serde(skip_serializing_if = "is_default")]
    pub talk_release_ms: u16,
    /// Half duplex cuts off every voice and sound while you talk.
    #[serde(skip_serializing_if = "is_default")]
    pub duplex: Duplex,
    /// Sounds that do not play, by [`Tone::name`].
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub sounds_off: BTreeSet<String>,
    /// How loud sounds play, in percent of the sound file, 0 to
    /// [`MAX_SOUNDS_VOLUME`]; voices are not changed by it.
    #[serde(skip_serializing_if = "is_u16::<DEFAULT_SOUNDS_VOLUME>")]
    pub sounds_volume: u16,
    /// This computer's own volume for conversations, in percent, by
    /// account address and then conversation; where none is set, the
    /// account's counts.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub volumes: BTreeMap<String, BTreeMap<String, u16>>,
    /// Minutes nobody uses the computer before you show as away, while
    /// your status is available; 0 for never.
    #[serde(skip_serializing_if = "is_u32::<DEFAULT_AWAY_MINUTES>")]
    pub away_minutes: u32,
    /// How clearly your voice is sent: automatic, or one quality.
    #[serde(skip_serializing_if = "is_default")]
    pub quality: QualityChoice,
    /// How long each packet of your voice is: left to the app, or one
    /// length kept to, written as its number of ms.
    #[serde(
        skip_serializing_if = "is_default",
        serialize_with = "packets_as_ms",
        deserialize_with = "packets_or_default"
    )]
    pub packet_ms: PacketsChoice,
    /// The built-in sounds' style, by [`SoundStyle::name`]; empty, or one
    /// this version does not know, for the default.
    ///
    /// [`SoundStyle::name`]: crate::sound_styles::SoundStyle::name
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sound_style: String,
}

impl Default for AudioSettings {
    fn default() -> Self {
        AudioSettings {
            microphone: None,
            speakers: None,
            deafened: false,
            hear_yourself: false,
            noise_suppression: NoiseSuppression::default(),
            echo_cancellation: false,
            auto_gain: false,
            while_talking: WhileTalking::default(),
            duplex: Duplex::default(),
            replay_speed: 100,
            when_too_slow: WhenTooSlow::default(),
            vox: false,
            vox_sensitivity: VoxSensitivity::default(),
            vox_hang_ms: 1000,
            talk_lock_ms: 0,
            talk_release_ms: 0,
            sounds_off: BTreeSet::new(),
            sounds_volume: DEFAULT_SOUNDS_VOLUME,
            mic_volume: 100,
            output_volume: 100,
            volumes: BTreeMap::new(),
            away_minutes: DEFAULT_AWAY_MINUTES,
            quality: QualityChoice::default(),
            packet_ms: PacketsChoice::default(),
            sound_style: String::new(),
        }
    }
}

impl AudioSettings {
    /// What sound samples are multiplied by.
    pub fn sounds_gain(&self) -> f32 {
        f32::from(self.sounds_volume.min(MAX_SOUNDS_VOLUME)) / 100.0
    }

    /// Whether a sound plays.
    pub fn sound_on(&self, tone: Tone) -> bool {
        !self.sounds_off.contains(tone.name())
    }

    /// This computer's own volume for a conversation of an account.
    pub fn volume(&self, account: &str, conversation: &str) -> Option<u16> {
        self.volumes
            .get(&account.to_lowercase())?
            .get(conversation)
            .copied()
    }

    /// Sets or, with `None`, clears this computer's own volume for a
    /// conversation of an account.
    pub fn set_volume(&mut self, account: &str, conversation: &str, percent: Option<u16>) {
        let account = account.to_lowercase();
        let of_account = self.volumes.entry(account.clone()).or_default();
        match percent {
            Some(p) => {
                of_account.insert(conversation.to_string(), p);
            }
            None => {
                of_account.remove(conversation);
            }
        }
        if of_account.is_empty() {
            self.volumes.remove(&account);
        }
    }
}

static CURRENT: LazyLock<RwLock<AudioSettings>> = LazyLock::new(|| RwLock::new(load()));
/// Nothing is read from or written to the data folder.
static IN_MEMORY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Keeps the choices in memory only, starting from the defaults, for
/// tests and tools that must not touch the user's own. Call it before
/// anything else here.
pub fn in_memory_only() {
    IN_MEMORY.store(true, Ordering::Relaxed);
}

fn load() -> AudioSettings {
    if IN_MEMORY.load(Ordering::Relaxed) {
        return AudioSettings::default();
    }
    let Some(path) = crate::links::data_dir().map(|d| d.join(FILE)) else {
        return AudioSettings::default();
    };
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<AudioSettings>(&bytes)
            .map(AudioSettings::checked)
            .unwrap_or_else(|e| {
                tracing::warn!("{FILE} would not read, so audio is as it comes: {e}");
                AudioSettings::default()
            }),
        Err(_) => AudioSettings::default(),
    }
}

/// The two volumes, for the audio threads, which must not wait on the
/// settings' lock: percent, or `u32::MAX` until first read.
static MIC_VOLUME: AtomicU32 = AtomicU32::new(u32::MAX);
static OUTPUT_VOLUME: AtomicU32 = AtomicU32::new(u32::MAX);

fn volume(cell: &AtomicU32, read: impl FnOnce(&AudioSettings) -> u16, most: u16) -> f32 {
    let mut v = cell.load(Ordering::Relaxed);
    if v == u32::MAX {
        v = u32::from(read(&get()).min(most));
        cell.store(v, Ordering::Relaxed);
    }
    v as f32 / 100.0
}

/// What the microphone is multiplied by.
pub(crate) fn mic_gain() -> f32 {
    volume(&MIC_VOLUME, |s| s.mic_volume, MAX_MIC_VOLUME)
}

/// What everything played is multiplied by.
pub(crate) fn output_gain() -> f32 {
    volume(&OUTPUT_VOLUME, |s| s.output_volume, MAX_OUTPUT_VOLUME)
}

/// Read both deadlines together without copying devices and volumes.
pub fn talk_intervals() -> (std::time::Duration, std::time::Duration) {
    use crate::talk_latch::key_interval;
    let s = CURRENT.read();
    (
        key_interval(s.talk_lock_ms),
        key_interval(s.talk_release_ms),
    )
}

/// The choices as they stand.
pub fn get() -> AudioSettings {
    CURRENT.read().clone()
}

/// Commit a settings draft only after its file was saved. A failed save
/// must leave both the running mixer and the visible checkboxes unchanged.
pub(crate) fn save_sounds(change: impl FnOnce(&mut AudioSettings)) -> anyhow::Result<()> {
    let mut now = CURRENT.write();
    let mut next = now.clone();
    change(&mut next);
    next = next.checked();
    if *now == next {
        return Ok(());
    }
    if !IN_MEMORY.load(Ordering::Relaxed)
        && let Some(dir) = crate::links::data_dir()
    {
        crate::links::write_private(&dir.join(FILE), &serde_json::to_string_pretty(&next)?)?;
    }
    *now = next;
    Ok(())
}

/// Changes the choices and keeps them for next time.
pub fn update(change: impl FnOnce(&mut AudioSettings)) -> anyhow::Result<()> {
    let saved = {
        let mut now = CURRENT.write();
        change(&mut now);
        *now = std::mem::take(&mut *now).checked();
        MIC_VOLUME.store(
            u32::from(now.mic_volume.min(MAX_MIC_VOLUME)),
            Ordering::Relaxed,
        );
        OUTPUT_VOLUME.store(
            u32::from(now.output_volume.min(MAX_OUTPUT_VOLUME)),
            Ordering::Relaxed,
        );
        now.clone()
    };
    if IN_MEMORY.load(Ordering::Relaxed) {
        return Ok(());
    }
    if let Some(dir) = crate::links::data_dir() {
        crate::links::write_private(&dir.join(FILE), &serde_json::to_string_pretty(&saved)?)?;
    }
    Ok(())
}

impl AudioSettings {
    /// The choices with any out of bounds (a file edited by hand, or
    /// written by another version) back to where they start: a step
    /// that is not one of the steps offered, or a volume past the most.
    pub fn checked(mut self) -> AudioSettings {
        let start = AudioSettings::default();
        if !REPLAY_SPEEDS.contains(&self.replay_speed) {
            self.replay_speed = start.replay_speed;
        }
        if self.talk_release_ms > crate::talk_latch::MAX_KEY_MS {
            self.talk_release_ms = 0;
        }
        if self.talk_lock_ms > crate::talk_latch::MAX_KEY_MS {
            self.talk_lock_ms = 0;
        }
        if !VOX_HANGS.contains(&self.vox_hang_ms) {
            self.vox_hang_ms = start.vox_hang_ms;
        }
        self.mic_volume = self.mic_volume.min(MAX_MIC_VOLUME);
        self.output_volume = self.output_volume.min(MAX_OUTPUT_VOLUME);
        self.sounds_volume = self.sounds_volume.min(MAX_SOUNDS_VOLUME);
        self
    }
}

#[cfg(test)]
mod tests {
    /// Every variant of `$t`, named here: a new one does not build until
    /// it is listed. `ALL` must be the same list in the same order, and
    /// each must read back from its word, in any case, and through serde.
    macro_rules! reads_back {
        ($t:ident: $($v:ident),+ $(,)?) => {{
            let every = [$($t::$v),+];
            for x in every {
                match x {
                    $($t::$v)|+ => {}
                }
                assert_eq!($t::named(x.name()), Some(x), "{}", x.name());
                assert_eq!($t::named(&x.name().to_uppercase()), Some(x));
                let json = serde_json::to_string(&x).unwrap();
                assert_eq!(serde_json::from_str::<$t>(&json).unwrap(), x);
            }
            assert_eq!($t::ALL, every);
        }};
    }

    #[test]
    fn every_choice_is_listed_and_reads_back_from_its_word() {
        reads_back!(NoiseSuppression: Off, Low, Medium, High);
        reads_back!(QualityChoice: Auto, Minimal, UltraLow, VeryLow, Low, Medium, Standard, High, Uhq);
        reads_back!(WhenTooSlow: TurnOff, Warn, Nothing);
        reads_back!(VoxSensitivity: Lowest, VeryLow, Low, Medium, High, VeryHigh);
        reads_back!(Duplex: Full, Half);
        reads_back!(WhileTalking: Play, Quieter, Silent);
    }

    #[test]
    fn choices_out_of_bounds_go_back_to_where_they_start() {
        let read: AudioSettings = serde_json::from_str(
            r#"{"replay_speed":0,"vox_hang_ms":3,"mic_volume":900,"output_volume":101}"#,
        )
        .unwrap();
        let read = read.checked();
        let start = AudioSettings::default();
        assert_eq!(read.replay_speed, start.replay_speed);
        assert_eq!(read.vox_hang_ms, start.vox_hang_ms);
        assert_eq!(read.mic_volume, MAX_MIC_VOLUME);
        assert_eq!(read.output_volume, MAX_OUTPUT_VOLUME);
        // Choices that are fine stay.
        let fine = AudioSettings {
            replay_speed: 150,
            vox_hang_ms: 2000,
            ..AudioSettings::default()
        };
        assert_eq!(fine.clone().checked(), fine);
    }

    #[test]
    fn voice_packets_are_left_to_the_app_unless_a_length_is_chosen() {
        let start = AudioSettings::default();
        assert_eq!(start.packet_ms, PacketsChoice::Auto);
        // The default is not written, and a length is, as its ms.
        assert!(!serde_json::to_string(&start).unwrap().contains("packet_ms"));
        for length in PacketLength::ALL {
            let kept = AudioSettings {
                packet_ms: PacketsChoice::Fixed(length),
                ..AudioSettings::default()
            };
            let text = serde_json::to_string(&kept).unwrap();
            assert!(
                text.contains(&format!(r#""packet_ms":{}"#, length.ms())),
                "{text}"
            );
            assert_eq!(serde_json::from_str::<AudioSettings>(&text).unwrap(), kept);
            assert!(packet_words(length).starts_with(&format!("{} ms", length.ms())));
        }
        // A length nobody offers is the default, and the rest still
        // counts.
        let read: AudioSettings =
            serde_json::from_str(r#"{"packet_ms":15,"deafened":true}"#).unwrap();
        assert_eq!(read.packet_ms, PacketsChoice::Auto);
        assert!(read.deafened);
        // Every choice reads back from its name, and so do the ways
        // people write them.
        for choice in PacketsChoice::ALL {
            assert_eq!(PacketsChoice::named(&choice.name()), Some(choice));
        }
        assert_eq!(PacketsChoice::named("Automatic"), Some(PacketsChoice::Auto));
        assert_eq!(
            PacketsChoice::named("20 ms"),
            Some(PacketsChoice::Fixed(PacketLength::Ms20))
        );
        assert_eq!(PacketsChoice::named("15"), None);
        assert!(PacketsChoice::Auto.describe().starts_with("Automatic"));
    }

    #[test]
    fn quality_is_one_choice_auto_first() {
        assert_eq!(QualityChoice::default(), QualityChoice::Auto);
        assert_eq!(QualityChoice::named("Auto"), Some(QualityChoice::Auto));
        assert_eq!(
            QualityChoice::named("very low"),
            Some(QualityChoice::VeryLow)
        );
        assert_eq!(QualityChoice::High.fixed(), Some(Quality::High));
        assert_eq!(QualityChoice::Uhq.fixed(), Some(Quality::Uhq));
        assert_eq!(QualityChoice::default(), QualityChoice::Auto);
        let json = |q| {
            serde_json::to_string(&AudioSettings {
                quality: q,
                ..Default::default()
            })
            .unwrap()
        };
        assert!(!json(QualityChoice::Auto).contains("quality"));
        assert!(json(QualityChoice::VeryLow).contains(r#""quality":"very_low""#));
    }

    use super::*;

    #[test]
    fn lock_time_is_off_by_default_and_preserves_the_selected_interval() {
        for (saved, ms) in [
            ("{}", 0),
            (r#"{"talk_lock_ms":200}"#, 200),
            (r#"{"talk_lock_ms":1000}"#, 1000),
            (r#"{"talk_lock_ms":1001}"#, 0),
        ] {
            let settings = serde_json::from_str::<AudioSettings>(saved)
                .unwrap()
                .checked();
            assert_eq!(settings.talk_lock_ms, ms);
            let encoded = serde_json::to_string(&settings).unwrap();
            assert_eq!(encoded.contains("talk_lock_ms"), ms != 0);
        }
    }

    #[test]
    fn release_time_is_separate_off_by_default_and_bounded() {
        for (saved, ms) in [
            ("{}", 0),
            (r#"{"talk_lock_ms":200}"#, 0),
            (r#"{"talk_release_ms":150}"#, 150),
            (r#"{"talk_release_ms":1000}"#, 1000),
            (r#"{"talk_release_ms":1001}"#, 0),
        ] {
            let s = serde_json::from_str::<AudioSettings>(saved)
                .unwrap()
                .checked();
            assert_eq!(s.talk_release_ms, ms);
            assert_eq!(
                serde_json::to_string(&s)
                    .unwrap()
                    .contains("talk_release_ms"),
                ms != 0
            );
        }
    }

    #[test]
    fn reads_what_it_writes_and_leaves_out_defaults() {
        let mut s = AudioSettings::default();
        assert_eq!(serde_json::to_string(&s).unwrap(), r#"{"deafened":false}"#);
        s.speakers = Some("Headset".into());
        s.sounds_off.insert(Tone::Message.name().into());
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<AudioSettings>(&text).unwrap(), s);
        assert!(!s.sound_on(Tone::Message));
        assert!(s.sound_on(Tone::Nudge));
        // Something unknown in the file does not lose the rest.
        let old: AudioSettings = serde_json::from_str(r#"{"deafened":true,"later":1}"#).unwrap();
        assert!(old.deafened);
        assert_eq!(old.sounds_volume, DEFAULT_SOUNDS_VOLUME);
        assert_eq!(old.sounds_gain(), 0.5);
        // A computer's own volumes, per account; clearing the last one
        // leaves nothing behind.
        s.set_volume("Kim@Example.org", "contact:sam@example.org", Some(80));
        assert_eq!(
            s.volume("kim@example.org", "contact:sam@example.org"),
            Some(80)
        );
        assert_eq!(s.volume("sam@example.org", "contact:sam@example.org"), None);
        s.set_volume("kim@example.org", "contact:sam@example.org", None);
        assert!(s.volumes.is_empty());
    }
}
