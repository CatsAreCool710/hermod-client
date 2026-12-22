//! Microphone capture, speaker playback, Opus coding and the little
//! transmission tones.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc as std_mpsc};
use std::time::{Duration, Instant};

// No lock poisoning: a panic on the audio thread must not stop the engine.
use parking_lot::Mutex;

use anyhow::Context;
#[cfg(not(target_os = "android"))]
use anyhow::anyhow;
#[cfg(not(target_os = "android"))]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(not(target_os = "android"))]
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use hermod_proto::{FRAME_SAMPLES, SAMPLE_RATE};

pub use crate::audio_settings::{PacketLength, Quality};
use opusic_c::{Application, Bitrate, Channels, Decoder, Encoder, InbandFec, SampleRate, Signal};

/// What a turn's voice is encoded with. Named in the turn's sealed and
/// signed talk note, so listeners know and the server does not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    /// Opus, for standard, high and UHQ voice. Each packet has Opus's
    /// own small copy of the one before it (in-band FEC), which
    /// rebuilds one lost packet.
    #[default]
    Opus,
    /// Opus, each packet followed by the whole packet before it, for
    /// medium, low and very low quality: below about 18 kbit/s Opus
    /// leaves its own copy out, and a lost packet would only be
    /// smoothed over. A turn's first packet carries itself twice, so
    /// that every packet of a turn is one size.
    OpusTwice,
    /// Codec2 at 1,600 bit/s, 8 kHz, for [`Quality::UltraLow`]. Each
    /// packet is followed by the frames of the one before it.
    #[serde(rename = "codec2_1600")]
    Codec2,
    /// Codec2 at 1,200 bit/s in packets twice as long, for
    /// [`Quality::Minimal`]: half as many packets as ultra low.
    #[serde(rename = "codec2_1200")]
    Codec2Minimal,
}

impl Codec {
    /// What a turn kept in the history is in. An Opus packet is kept
    /// without the copy of the one before, so that a kept turn is
    /// plain Opus whatever quality it was sent at.
    pub fn kept(self) -> Codec {
        match self {
            Codec::OpusTwice => Codec::Opus,
            codec => codec,
        }
    }

    /// A packet as the history keeps it ([`Codec::kept`]).
    pub fn kept_packet(self, packet: &[u8]) -> &[u8] {
        match self {
            Codec::OpusTwice => &packet[..packet.len() / 2],
            _ => packet,
        }
    }
}

/// What a quality is encoded with.
pub fn codec_of(quality: Quality) -> Codec {
    match quality {
        Quality::Minimal => Codec::Codec2Minimal,
        Quality::UltraLow => Codec::Codec2,
        Quality::VeryLow | Quality::Low | Quality::Medium => Codec::OpusTwice,
        Quality::Standard | Quality::High | Quality::Uhq => Codec::Opus,
    }
}

/// Samples at 48 kHz in each packet. Every packet carries some 111
/// bytes besides the voice (sealing, and the network's headers), so
/// the less voice a packet holds, the longer it is made: 240 ms at
/// minimal, 120 at ultra low, 60 at very low and low, 40 at medium.
/// Standard, High and UHQ go in packets of `length`: 10 ms, which are heard
/// soonest, 20 or, at standard, 40.
fn packet_samples(quality: Quality, length: PacketLength) -> usize {
    (SAMPLE_RATE / 1000 * quality.packet_ms(length)) as usize
}

/// Codec2's rate, and the samples in each of its frames: 40 ms.
const CODEC2_RATE: u32 = 8_000;
const CODEC2_FRAME_SAMPLES: usize = 320;

/// How Codec2 goes in packets. Each packet also carries the one
/// before's frames, so one packet lost is played from the next: Codec2
/// has no loss concealment of its own.
#[derive(Clone, Copy)]
struct Codec2Shape {
    mode: codec2::Codec2Mode,
    /// Bytes in one 40 ms frame.
    frame_bytes: usize,
    /// Frames in a packet.
    frames: usize,
}

impl Codec2Shape {
    /// 1,600 bit/s: frames of 8 bytes, three to a packet of 120 ms.
    const ULTRA_LOW: Self = Codec2Shape {
        mode: codec2::Codec2Mode::MODE_1600,
        frame_bytes: 8,
        frames: 3,
    };
    /// 1,200 bit/s: frames of 6 bytes, six to a packet of 240 ms.
    const MINIMAL: Self = Codec2Shape {
        mode: codec2::Codec2Mode::MODE_1200,
        frame_bytes: 6,
        frames: 6,
    };

    /// A packet's own frames, in bytes.
    const fn bytes(self) -> usize {
        self.frame_bytes * self.frames
    }

    /// A packet's sound, in samples at Codec2's rate.
    const fn samples(self) -> usize {
        CODEC2_FRAME_SAMPLES * self.frames
    }
}

impl Codec {
    /// How this codec's Codec2 goes in packets, if it is Codec2.
    fn codec2(self) -> Option<Codec2Shape> {
        match self {
            Codec::Codec2 => Some(Codec2Shape::ULTRA_LOW),
            Codec::Codec2Minimal => Some(Codec2Shape::MINIMAL),
            Codec::Opus | Codec::OpusTwice => None,
        }
    }
}
/// Scales 16-bit samples to and from ours: Codec2's, OpenAL's output and
/// saved sounds.
pub(crate) const I16_SCALE: f32 = 32_767.0;
/// Scales 16-bit-range samples to and from ours where the full range
/// counts: RNNoise's and OpenAL's capture.
pub(crate) const PCM_SCALE: f32 = 32_768.0;

/// The loss Opus prepares for before any has been measured: each packet
/// carries a rough copy of the one before (in-band FEC), so one lost is
/// rebuilt from the next. The more loss it prepares for, the more of the
/// bitrate goes to the copy and the less to the voice.
pub(crate) const START_LOSS_PERCENT: u8 = 10;
/// The least loss Opus prepares for, whatever was measured. What is
/// measured is the talker's own link to its server; each listener's link
/// from theirs goes unmeasured, and a phone on Wi-Fi or mobile data loses
/// a few in a hundred.
pub(crate) const LEAST_LOSS_PERCENT: u8 = 5;
/// The most: beyond this the copy takes so much that the voice suffers,
/// and Automatic has moved to longer packets or a lower quality anyway.
pub(crate) const MOST_LOSS_PERCENT: u8 = 25;

/// The loss for Opus to prepare for, from the share of packets lost
/// (smoothed, 0 to 1): a little more than that, within
/// [`LEAST_LOSS_PERCENT`] and [`MOST_LOSS_PERCENT`].
pub(crate) fn loss_to_prepare_for(lost_share: f64) -> u8 {
    let percent = (lost_share * 150.0).ceil();
    if percent.is_nan() {
        return START_LOSS_PERCENT;
    }
    (percent as u64).clamp(LEAST_LOSS_PERCENT.into(), MOST_LOSS_PERCENT.into()) as u8
}

/// Longest Opus packet, 120 ms: no believable packet decodes to more.
const MAX_PACKET_SAMPLES: usize = (SAMPLE_RATE / 1000 * 120) as usize;

/// How much of a voice is kept waiting to play, to ride out the
/// network's unevenness: the least and the most. Between them it follows
/// how unevenly sound has been arriving ([`Arrival::margin`]).
const LEAST_MARGIN_MS: usize = 20;
const MOST_MARGIN_MS: usize = 800;
/// Kept waiting on top of what the unevenness asks for.
const SAFETY_MS: usize = 5;
/// When audio resumes after running dry, allow at least this much
/// unevenness. The last packet can play out before the end signal.
const DRY_MS: usize = 20;
/// How far the measured unevenness moves toward a piece that came later
/// than it allows for: one late piece alone does not make every voice
/// wait, a connection that keeps being late does within a few pieces.
const SPREAD_RISE: f32 = 0.25;
/// Seconds of sound over which the measured unevenness falls by half
/// when nothing is late.
const SPREAD_HALVES_S: f32 = 10.0;
/// How fast the earliest arrival a voice is measured against moves
/// later, in ms a second, so that two devices' clocks running a little
/// apart do not look like lateness.
const DRIFT_MS_PER_S: f64 = 1.0;
/// Pauses are shortened this much at a time when more of a voice waits
/// than needs to.
const SLICE_MS: usize = 5;
/// How quiet counts as a pause: this much of how loud the voice gets.
const PAUSE_OF_LOUD: f32 = 0.1;
/// Quieter than this is a pause whatever the voice.
const SILENT: f32 = 1e-4;
/// Slices of a pause that always stay, so that a word's end is whole.
const PAUSE_KEPT: usize = 2;
/// Seconds of sound over which how loud a voice gets is forgotten by
/// half.
const LOUD_HALVES_S: f32 = 2.0;

/// How long a packet plays: an Opus packet says, 10 to 60 ms; Codec2's
/// are always 120, or 240 at minimal quality.
pub fn packet_duration(codec: Codec, packet: &[u8]) -> std::time::Duration {
    let samples = match codec.codec2() {
        None => opusic_c::utils::get_nb_samples(codec.kept_packet(packet), SampleRate::Hz48000)
            .unwrap_or(FRAME_SAMPLES)
            .min(MAX_PACKET_SAMPLES),
        Some(shape) => shape.samples() * (SAMPLE_RATE / CODEC2_RATE) as usize,
    };
    std::time::Duration::from_micros(samples as u64 * 1_000_000 / u64::from(SAMPLE_RATE))
}

/// The capture tag is local to the process, including across reconnects.
/// It follows samples, encoded packets and the flush marker.
pub type MicPacket = (u64, Vec<u8>);

pub(crate) fn capture_tag() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

// ---------------------------------------------------------------------------
// Resampling
// ---------------------------------------------------------------------------

/// A streaming resampler for a fixed pair of rates: rubato's FFT
/// resampler, fed in whole FFT blocks near 10 ms. Let this wrapper
/// keep the only partial block, so finish can count all remaining samples.
pub struct Resampler {
    inner: Option<rubato::Fft<f32>>,
    fed: bool,
    pending: Vec<f32>,
    chunk: Vec<f32>,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let inner = (from != to && from > 0 && to > 0)
            .then(|| {
                rubato::Fft::<f32>::new(
                    from as usize,
                    to as usize,
                    (from as usize / 100).max(64),
                    1,
                    rubato::FixedSync::Both,
                )
            })
            .and_then(|r| {
                r.map_err(|e| tracing::warn!("no resampler from {from} to {to} Hz: {e}"))
                    .ok()
            });
        Resampler {
            inner,
            fed: false,
            pending: Vec::new(),
            chunk: Vec::new(),
        }
    }

    fn clear(&mut self) {
        use rubato::Resampler as _;
        if let Some(r) = self.inner.as_mut() {
            r.reset();
        }
        self.pending.clear();
        self.fed = false;
    }

    /// Finish the partial input block and the FFT overlap. Keep the real
    /// tail, including the filter delay, but no extra block of padding.
    fn finish(&mut self, out: &mut Vec<f32>) {
        use rubato::Resampler as _;
        let Some(r) = self.inner.as_ref().filter(|_| self.fed) else {
            return;
        };
        let held =
            (self.pending.len() as f64 * r.resample_ratio()).round() as usize + r.output_delay();
        let end = out.len() + held;
        while out.len() < end {
            let need = self.inner.as_ref().unwrap().input_frames_next() - self.pending.len();
            let before = out.len();
            self.process(&vec![0.0; need], out);
            if out.len() == before {
                break;
            }
        }
        out.truncate(end);
        self.clear();
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        use rubato::Resampler as _;
        use rubato::audioadapter_buffers::direct::InterleavedSlice;
        let Some(r) = self.inner.as_mut() else {
            out.extend_from_slice(input);
            return;
        };
        self.fed |= !input.is_empty();
        self.pending.extend_from_slice(input);
        loop {
            let need = r.input_frames_next();
            if self.pending.len() < need {
                break;
            }
            let room = r.output_frames_next();
            self.chunk.resize(room, 0.0);
            let done = InterleavedSlice::new(&self.pending[..need], 1, need)
                .map_err(|e| e.to_string())
                .and_then(|input| {
                    let mut output = InterleavedSlice::new_mut(&mut self.chunk, 1, room)
                        .map_err(|e| e.to_string())?;
                    r.process_into_buffer(&input, &mut output, None)
                        .map_err(|e| e.to_string())
                });
            match done {
                Ok((used, made)) => {
                    out.extend_from_slice(&self.chunk[..made]);
                    self.pending.drain(..used.max(1).min(self.pending.len()));
                }
                Err(e) => {
                    tracing::warn!("resampling failed: {e}");
                    self.pending.clear();
                    break;
                }
            }
        }
    }
}

/// A whole clip at another rate, with nothing held back.
pub fn resample_all(from: u32, to: u32, input: &[f32]) -> Vec<f32> {
    use rubato::Resampler as _;
    use rubato::audioadapter_buffers::direct::InterleavedSlice;
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let result = (|| -> anyhow::Result<Vec<f32>> {
        let mut r = rubato::Fft::<f32>::new(
            from as usize,
            to as usize,
            1024,
            1,
            rubato::FixedSync::Input,
        )?;
        let len = r.process_all_needed_output_len(input.len());
        let mut out = vec![0.0; len];
        let source = InterleavedSlice::new(input, 1, input.len())?;
        let mut target = InterleavedSlice::new_mut(&mut out, 1, len)?;
        let (_, made) = r.process_all_into_buffer(&source, &mut target, input.len(), None)?;
        out.truncate(made);
        Ok(out)
    })();
    result.unwrap_or_else(|e| {
        // Heard at the wrong pitch rather than not at all.
        tracing::warn!("could not resample a sound: {e:#}");
        input.to_vec()
    })
}

// ---------------------------------------------------------------------------
// Capture and encoding
// ---------------------------------------------------------------------------

/// A manual turn occupies [grant, release) on the device clock. Each
/// block is dated at its first sample, regardless of callback delay.
#[derive(Default)]
pub struct CaptureWindow {
    grant: Duration,
    release: Option<Duration>,
}

impl CaptureWindow {
    pub fn granted(at: Duration) -> Self {
        Self {
            grant: at,
            release: None,
        }
    }

    pub fn release(&mut self, at: Duration) {
        self.release.get_or_insert(at);
    }

    /// The samples in the window and whether this block reaches the end.
    pub fn samples<'a>(&self, at: Duration, rate: u32, block: &'a [f32]) -> (&'a [f32], bool) {
        let index = |edge: Duration| {
            (edge
                .saturating_sub(at)
                .as_nanos()
                .saturating_mul(rate as u128))
            .div_ceil(1_000_000_000)
        };
        let start = index(self.grant).min(block.len() as u128) as usize;
        let Some(release) = self.release else {
            return (&block[start..], false);
        };
        let stop = index(release);
        let end = stop.min(block.len() as u128) as usize;
        (&block[start.min(end)..end], stop <= block.len() as u128)
    }
}

/// A device can give us packet times on a different clock from Stream::now,
/// or no usable timestamps. Learn the offset while the gate is closed.
/// Never move a delayed packet forward just because a press started.
#[cfg(any(not(target_os = "android"), test))]
#[derive(Default)]
struct InputTimeline {
    // Device time and estimated stream time of a block before the grant.
    anchor: Option<(Duration, Duration)>,
    previous: Option<(Duration, Duration)>,
}

#[cfg(any(not(target_os = "android"), test))]
impl InputTimeline {
    fn first(
        &mut self,
        capture: Duration,
        now: Duration,
        span: Duration,
        live: bool,
    ) -> Option<Duration> {
        let previous = self.previous.replace((capture, now));
        if !capture.is_zero()
            && now
                .checked_sub(capture)
                .is_some_and(|age| age <= MAX_CAPTURE_DRAIN)
        {
            self.anchor = None;
            return Some(capture);
        }

        let estimate = now.checked_sub(span)?;
        if !live {
            self.anchor = Some((capture, estimate));
            return Some(estimate);
        }
        let (last, arrival) = previous?;
        if capture == last || last.saturating_sub(capture) > MAX_CAPTURE_DRAIN {
            // A stopped or wrapping device clock needs a new origin.
            // Only regularly arriving blocks have a usable end time.
            let gap = now.checked_sub(arrival)?;
            if gap < span / 2 || gap > span * 2 {
                return None;
            }
            self.anchor = Some((capture, estimate));
            return Some(estimate);
        }
        let (device, stream) = self.anchor?;
        // Keep the device's own sample spacing, including when several
        // callbacks run together. A late block can still straddle key-up.
        let first = stream.checked_add(capture.checked_sub(device)?)?;
        (capture > last && first <= now).then_some(first.min(estimate))
    }
}

/// Bound a missing callback. There is no extra recording time: a late
/// block still has to fall within the original release boundary.
const MAX_CAPTURE_DRAIN: Duration = Duration::from_millis(250);

#[cfg(any(target_os = "android", target_os = "linux"))]
fn capture_now() -> Duration {
    use rustix::time::{ClockId, clock_gettime};
    let now = clock_gettime(ClockId::Monotonic);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

#[cfg(any(target_os = "android", target_os = "linux", test))]
fn frame_time(frames: i64) -> Duration {
    Duration::from_secs_f64(frames.max(0) as f64 / f64::from(SAMPLE_RATE))
}

#[cfg(any(target_os = "android", target_os = "linux", test))]
fn queued_input(now: Duration, waiting: i64) -> Duration {
    now.saturating_sub(frame_time(waiting))
}

#[cfg(any(target_os = "android", test))]
fn phone_input(now: Duration, origin: u64, position: i64, written: i64, frames: i32) -> Duration {
    let waiting = written
        .saturating_sub(position.max(0))
        .max(i64::from(frames));
    let oldest = queued_input(now, waiting);
    // AAudio may publish no timestamp at startup, or one on an unrelated
    // clock. Keep real queued input dated before the press in either case.
    if origin != 0 && position >= 0 {
        let first = Duration::from_nanos(origin) + frame_time(position);
        if first <= now && oldest.saturating_sub(first) <= MAX_CAPTURE_DRAIN {
            return first;
        }
    }
    oldest
}

enum Chunk {
    /// Mono samples at the device rate.
    Samples(u64, Duration, MicBuf),
    /// Talk turn n begins, at this quality, in packets this long: drop
    /// anything left over.
    Reset(u64, Duration, Quality, PacketLength),
    /// Key up. The callback may still owe the encoder the end of the turn.
    Released(u64, Duration, Instant, Arc<TurnGate>),
    /// Talk turn n goes on in packets this long, from its next packet.
    /// Ignored when another turn has begun since.
    Length(u64, PacketLength),
    /// The loss Opus prepares for, in percent: from the next packet of
    /// the turn that is on, and for the turns after.
    Loss(u8),
    /// Talk turn n ended: encode what is left, then send the end marker.
    /// Ignored when another turn has begun since.
    Flush(u64),
    Discard(u64),
}

/// Which talk turn the microphone sends, kept in one atomic so the
/// microphone and the engine agree, even across device changes.
#[derive(Default)]
struct TurnGate {
    /// The turn being sent, or 0 for none.
    active: AtomicU64,
    #[cfg(not(target_os = "android"))]
    clock: std::sync::OnceLock<(Instant, Duration)>,
    #[cfg(any(target_os = "android", test))]
    preparing: std::sync::atomic::AtomicBool,
    #[cfg(any(target_os = "android", test))]
    press_id: AtomicU64,
}

impl TurnGate {
    fn open(&self, turn: u64) {
        self.active.store(turn, Ordering::SeqCst);
    }

    fn current(&self) -> u64 {
        self.active.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    fn is_open(&self) -> bool {
        self.active.load(Ordering::Relaxed) != 0
    }

    #[cfg(any(target_os = "android", test))]
    fn prepare(&self, on: bool) {
        if on && !self.preparing.load(Ordering::Acquire) {
            self.press_id.fetch_add(1, Ordering::AcqRel);
        }
        self.preparing.store(on, Ordering::Release);
    }

    #[cfg(any(target_os = "android", test))]
    fn lost_press(&self) -> Option<u64> {
        self.pressed()
            .then(|| self.press_id.load(Ordering::Acquire))
    }

    #[cfg(any(target_os = "android", test))]
    fn pressed(&self) -> bool {
        self.preparing.load(Ordering::Acquire) || self.current() != 0
    }

    #[cfg(target_os = "android")]
    fn wanted(&self) -> bool {
        self.pressed() || crate::audio_settings::vox_on()
    }

    /// Once a phone input is lost, never fall back to a different
    /// microphone during that press, even if the grant is still on its way.
    #[cfg(any(target_os = "android", test))]
    fn may_open(&self, lost_during_press: &mut Option<u64>) -> bool {
        if *lost_during_press != self.lost_press() {
            *lost_during_press = None;
        }
        lost_during_press.is_none()
    }

    /// Ends `turn` if it is still the one being sent.
    fn close(&self, turn: u64) -> bool {
        turn != 0
            && self
                .active
                .compare_exchange(turn, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
    }
}

#[cfg(target_os = "linux")]
#[path = "audio_openal.rs"]
mod openal;

#[cfg(target_os = "android")]
#[path = "audio_aaudio.rs"]
mod aaudio;
#[cfg(target_os = "android")]
pub use aaudio::{
    AndroidAudio, InputPreset, InputRoute, OutputRoute, VoiceUsage, use_android_audio,
};

/// Tells the app a sound is played, or would be if it were on, so a phone
/// can vibrate for it.
fn told(tone: Tone) {
    #[cfg(target_os = "android")]
    aaudio::tone_played(tone);
    #[cfg(not(target_os = "android"))]
    let _ = tone;
}

/// What keeps sound going: a cpal stream, on Linux an OpenAL thread, or on
/// Android an AAudio one.
enum Running {
    #[cfg_attr(target_os = "android", allow(dead_code))]
    Cpal(#[allow(dead_code)] cpal::Stream),
    /// No device: whoever holds the [`Pull`] takes the sound.
    Pulled,
    #[cfg(target_os = "linux")]
    OpenAl(#[allow(dead_code)] openal::Worker),
    #[cfg(target_os = "android")]
    AAudio(#[allow(dead_code)] aaudio::Worker),
}

/// Whether to use OpenAL Soft: on Linux unless `HERMOD_AUDIO=alsa` (or
/// `cpal`) says to use ALSA through cpal.
#[cfg(target_os = "linux")]
fn use_openal() -> bool {
    !matches!(
        std::env::var("HERMOD_AUDIO").as_deref(),
        Ok("alsa" | "cpal")
    )
}

/// Gets OpenAL Soft ready for a terminal program: it is kept from
/// printing its own warnings over the screen, unless `ALSOFT_LOGLEVEL`
/// asks for them, and `driver` (`pipewire`, `pulse`, `alsa`, `oss`)
/// chooses its sound system. Call it first thing, before any other thread
/// starts.
#[cfg(target_os = "linux")]
pub fn prepare_openal(driver: Option<&str>) {
    // SAFETY: called before other threads exist, as documented above.
    unsafe {
        if std::env::var_os("ALSOFT_LOGLEVEL").is_none() {
            std::env::set_var("ALSOFT_LOGLEVEL", "0");
        }
        if let Some(driver) = driver.filter(|d| !d.trim().is_empty()) {
            std::env::set_var("ALSOFT_DRIVERS", driver.trim());
        }
    }
}

/// Rung when a microphone or speakers in use went away (unplugged, or
/// turned off), so the engine opens what there is now.
static DEVICE_GONE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Waits until a device in use goes away.
pub(crate) async fn device_gone() {
    DEVICE_GONE.notified().await;
}

#[cfg(not(target_os = "android"))]
fn gone(err: &cpal::Error) {
    if matches!(
        err.kind(),
        cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::DeviceChanged
    ) {
        DEVICE_GONE.notify_one();
    }
}

/// Buffers for microphone sound, used again and again: the device's
/// callback, which must not wait, takes one here instead of asking for
/// memory, and the buffer comes back once the encoder is done with it.
static SPARE: std::sync::LazyLock<crossbeam_queue::ArrayQueue<Vec<f32>>> =
    std::sync::LazyLock::new(|| crossbeam_queue::ArrayQueue::new(MIC_QUEUE + 8));

/// A piece of microphone sound, in a buffer that goes back to [`SPARE`]
/// when it is dropped, wherever that is.
struct MicBuf(Vec<f32>);

impl MicBuf {
    /// A spare buffer, filled with `samples`.
    fn filled(samples: impl Iterator<Item = f32>) -> MicBuf {
        let mut buf = SPARE.pop().unwrap_or_default();
        buf.clear();
        buf.extend(samples);
        MicBuf(buf)
    }
}

impl From<Vec<f32>> for MicBuf {
    fn from(samples: Vec<f32>) -> MicBuf {
        MicBuf(samples)
    }
}

impl std::ops::Deref for MicBuf {
    type Target = [f32];
    fn deref(&self) -> &[f32] {
        &self.0
    }
}

impl Drop for MicBuf {
    fn drop(&mut self) {
        let buf = std::mem::take(&mut self.0);
        if buf.capacity() > 0 {
            // A full pool lets it go.
            let _ = SPARE.push(buf);
        }
    }
}

/// How many pieces of microphone sound may wait for the encoder: more
/// than a second's worth, as a device gives pieces of 5 ms or more.
/// Past that, while the encoder is stuck, sound is
/// dropped rather than kept without end.
const MIC_QUEUE: usize = 256;

/// Microphone input. Audio is only encoded while a talk turn is active.
pub struct Capture {
    _running: Running,
    gate: Arc<TurnGate>,
    chunks: std_mpsc::SyncSender<Chunk>,
    pub device_name: String,
    links: CaptureLinks,
}

/// What the microphone has to tell the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicNews {
    /// VOX heard you start speaking (true), or stop (false).
    Speaking(bool),
    /// This device could not keep up with the microphone's own
    /// processing (echo cancellation, automatic gain, noise suppression):
    /// true when it was turned off for the rest of the turn, as
    /// [`crate::audio_settings::WhenTooSlow`] says.
    TooSlow { turned_off: bool },
}

/// Where [`MicNews`] goes.
type VoiceHook = Arc<Mutex<Option<Box<dyn Fn(MicNews) + Send>>>>;

/// Shared between a single open input and its encoder thread.
#[derive(Clone, Default)]
struct CaptureLinks {
    news: VoiceHook,
    reference: Arc<EchoReference>,
}

impl Capture {
    /// The output of this engine alone feeds this microphone's canceller.
    pub fn echo_reference(&self) -> Arc<EchoReference> {
        self.links.reference.clone()
    }

    /// Starts the default microphone. Each encoded packet of voice is sent
    /// on `packets`; an empty packet marks the end of a talk turn.
    #[cfg(target_os = "android")]
    pub fn start(packets: tokio::sync::mpsc::UnboundedSender<MicPacket>) -> anyhow::Result<Self> {
        let gate = Arc::new(TurnGate::default());
        let (chunks_tx, chunks_rx) = std_mpsc::sync_channel(MIC_QUEUE);
        let links = CaptureLinks::default();
        std::thread::Builder::new()
            .name("opus-encoder".into())
            .spawn({
                let links = links.clone();
                move || encoder_thread(SAMPLE_RATE, chunks_rx, packets, links)
            })
            .context("starting encoder thread")?;
        let (worker, device_name) = aaudio::capture(gate.clone(), chunks_tx.clone())?;
        Ok(Capture {
            _running: Running::AAudio(worker),
            gate,
            chunks: chunks_tx,
            device_name,
            links,
        })
    }

    #[cfg(not(target_os = "android"))]
    pub fn start(packets: tokio::sync::mpsc::UnboundedSender<MicPacket>) -> anyhow::Result<Self> {
        #[cfg(target_os = "linux")]
        if use_openal() {
            let gate = Arc::new(TurnGate::default());
            let (chunks_tx, chunks_rx) = std_mpsc::sync_channel(MIC_QUEUE);
            let links = CaptureLinks::default();
            let wanted = crate::audio_settings::get().microphone;
            match openal::capture(gate.clone(), chunks_tx.clone(), wanted) {
                Ok((worker, device_name)) => {
                    std::thread::Builder::new()
                        .name("opus-encoder".into())
                        .spawn({
                            let links = links.clone();
                            move || encoder_thread(SAMPLE_RATE, chunks_rx, packets, links)
                        })
                        .context("starting encoder thread")?;
                    return Ok(Capture {
                        _running: Running::OpenAl(worker),
                        gate,
                        chunks: chunks_tx,
                        device_name,
                        links,
                    });
                }
                Err(e) => tracing::info!("microphone through OpenAL: {e:#}; trying ALSA"),
            }
        }
        let host = cpal::default_host();
        let wanted = crate::audio_settings::get().microphone;
        let chosen = wanted.as_deref().and_then(|name| {
            let found = host.input_devices().ok()?.find(|d| device_label(d) == name);
            if found.is_none() {
                tracing::info!("the chosen microphone is not here; using the default");
            }
            found
        });
        let device = chosen
            .or_else(|| host.default_input_device())
            .ok_or_else(|| anyhow!("no microphone found"))?;
        let device_name = device_label(&device);
        let supported = device
            .default_input_config()
            .context("reading microphone settings")?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let rate = config.sample_rate;
        let channels = config.channels as usize;

        let gate = Arc::new(TurnGate::default());
        let (chunks_tx, chunks_rx) = std_mpsc::sync_channel(MIC_QUEUE);
        let links = CaptureLinks::default();

        std::thread::Builder::new()
            .name("opus-encoder".into())
            .spawn({
                let links = links.clone();
                move || encoder_thread(rate, chunks_rx, packets, links)
            })
            .context("starting encoder thread")?;

        let stream = match format {
            SampleFormat::F32 => build_input::<f32>(&device, config, channels, &gate, &chunks_tx),
            SampleFormat::I16 => build_input::<i16>(&device, config, channels, &gate, &chunks_tx),
            SampleFormat::I32 => build_input::<i32>(&device, config, channels, &gate, &chunks_tx),
            SampleFormat::U16 => build_input::<u16>(&device, config, channels, &gate, &chunks_tx),
            other => return Err(anyhow!("microphone sample format {other} is not supported")),
        }?;
        // The callback cannot borrow its own stream. Sample the same
        // monotonic clock used at grant and release before starting it.
        gate.clock
            .set((
                Instant::now(),
                stream.now().duration_since(cpal::StreamInstant::ZERO),
            ))
            .unwrap();
        stream.play().context("starting microphone")?;

        Ok(Capture {
            _running: Running::Cpal(stream),
            gate,
            chunks: chunks_tx,
            device_name,
            links,
        })
    }

    /// Everything the microphone has to tell: with voice activity on,
    /// when you start speaking and when you stop, and that this device
    /// could not keep up.
    pub fn on_news(&self, news: impl Fn(MicNews) + Send + 'static) {
        *self.links.news.lock() = Some(Box::new(news));
    }

    /// The microphone can warm up while permission to speak is pending.
    /// Its samples are still gated on the grant.
    #[cfg(target_os = "android")]
    pub fn prepare(&self, on: bool) {
        self.gate.prepare(on);
    }

    fn now(&self) -> Duration {
        #[cfg(not(target_os = "android"))]
        if let Running::Cpal(stream) = &self._running {
            return stream.now().duration_since(cpal::StreamInstant::ZERO);
        }
        #[cfg(any(target_os = "android", target_os = "linux"))]
        {
            capture_now()
        }
        #[cfg(not(any(target_os = "android", target_os = "linux")))]
        {
            unreachable!("desktop capture always owns a cpal stream")
        }
    }

    /// Starts a turn, sent at `quality` in packets of `length`.
    pub fn begin_turn(&self, turn: u64, quality: Quality, length: PacketLength) {
        // The encoder hears of the turn before any of its samples.
        let _ = self
            .chunks
            .send(Chunk::Reset(turn, self.now(), quality, length));
        self.gate.open(turn);
    }

    /// The turn goes on in packets of `length`, from its next packet:
    /// the app found the connection worse or better. Nothing of what
    /// was said is lost or sent twice.
    pub fn packet_length(&self, length: PacketLength) {
        let turn = self.gate.current();
        if turn != 0 {
            let _ = self.chunks.send(Chunk::Length(turn, length));
        }
    }

    /// Opus prepares for `percent` loss, from the next packet on: the
    /// share of the bitrate its copy of the packet before takes.
    pub fn expected_loss(&self, percent: u8) {
        let _ = self.chunks.send(Chunk::Loss(percent));
    }

    /// Close capture on key-up. Flush only samples captured during the turn.
    pub fn end_turn(&self, flush: bool) {
        let turn = self.gate.current();
        if turn == 0 {
            return;
        }
        let end = if flush {
            // Leave the input running until it has delivered this instant.
            Chunk::Released(
                turn,
                self.now(),
                Instant::now() + MAX_CAPTURE_DRAIN,
                self.gate.clone(),
            )
        } else if self.gate.close(turn) {
            Chunk::Discard(turn)
        } else {
            return;
        };
        if let Err(std_mpsc::TrySendError::Full(end)) = self.chunks.try_send(end) {
            let chunks = self.chunks.clone();
            std::thread::spawn(move || {
                let _ = chunks.send(end);
            });
        }
    }
}

#[cfg(not(target_os = "android"))]
fn build_input<T>(
    device: &cpal::Device,
    config: StreamConfig,
    channels: usize,
    gate: &Arc<TurnGate>,
    chunks: &std_mpsc::SyncSender<Chunk>,
) -> anyhow::Result<cpal::Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let gate = gate.clone();
    let chunks = chunks.clone();
    let (mut timeline, rate) = (InputTimeline::default(), config.sample_rate);
    let stream = device.build_input_stream(
        config,
        move |data: &[T], info: &cpal::InputCallbackInfo| {
            let turn = gate.current();
            let first = info
                .timestamp()
                .capture
                .duration_since(cpal::StreamInstant::ZERO);
            // Track block timing when idle too, without reading samples.
            let Some(first) = gate.clock.get().and_then(|(start, base)| {
                let now = *base + start.elapsed();
                let span =
                    Duration::from_secs_f64((data.len() / channels) as f64 / f64::from(rate));
                timeline.first(first, now, span, turn != 0)
            }) else {
                return;
            };
            if turn == 0 && !crate::audio_settings::vox_on() {
                return;
            }
            let mono = MicBuf::filled(data.chunks(channels).map(|frame| {
                frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32
            }));
            let _ = chunks.try_send(Chunk::Samples(turn, first, mono));
        },
        |err| {
            tracing::warn!("microphone error: {err}");
            gone(&err);
        },
        None,
    )?;
    Ok(stream)
}

// One lost 40 ms fullband packet would lose two frames. Use one
// wideband frame there so in-band FEC can cover the whole packet.
fn standard_band(length: PacketLength) -> opusic_c::Bandwidth {
    match length {
        PacketLength::Ms40 => opusic_c::Bandwidth::Wide,
        PacketLength::Ms10 | PacketLength::Ms20 => opusic_c::Bandwidth::Full,
    }
}

fn new_opus_encoder(quality: Quality, loss: u8, length: PacketLength) -> Encoder {
    let mut enc =
        Encoder::new(Channels::Mono, SampleRate::Hz48000, Application::Voip).expect("opus encoder");
    // Very low keeps to the telephone's band, to 4 kHz, so its few bits
    // go to the voice; medium to 8 kHz; high to all that was heard, 20.
    let band = match quality {
        Quality::VeryLow => Some(opusic_c::Bandwidth::Narrow),
        Quality::Medium => Some(opusic_c::Bandwidth::Wide),
        Quality::Standard => Some(standard_band(length)),
        Quality::High | Quality::Uhq => Some(opusic_c::Bandwidth::Full),
        _ => None,
    };
    if let Some(band) = band {
        enc.set_bandwidth(band).expect("set bandwidth");
    }
    // Share the protocol rate. Packet sizes must never follow the words.
    enc.set_bitrate(Bitrate::Value(quality.bitrate()))
        .expect("set bitrate");
    enc.set_vbr(false).expect("set cbr");
    enc.set_signal(Signal::Voice).expect("set signal");
    enc.set_inband_fec(InbandFec::Mode1).expect("set fec");
    enc.set_packet_loss(loss).expect("set expected loss");
    enc
}

/// The codec a turn is encoded with.
enum VoiceEncoder {
    Opus {
        encoder: Encoder,
        /// Each packet is followed by the one before it
        /// ([`Codec::OpusTwice`]).
        twice: bool,
        /// The packet before, sent again with the next.
        last: Vec<u8>,
    },
    Codec2(Box<Codec2Encoder>),
}

/// Codec2's encoder, with what it keeps between packets.
struct Codec2Encoder {
    shape: Codec2Shape,
    codec: codec2::Codec2,
    /// From 48 kHz to Codec2's 8.
    down: Resampler,
    /// Samples at 8 kHz not yet a whole packet.
    low: Vec<f32>,
    /// The packet before's frames, sent again with the next.
    last: Vec<u8>,
}

impl VoiceEncoder {
    fn new(quality: Quality, loss: u8, length: PacketLength) -> Self {
        let codec = codec_of(quality);
        match codec.codec2() {
            None => VoiceEncoder::Opus {
                encoder: new_opus_encoder(quality, loss, length),
                twice: codec == Codec::OpusTwice,
                last: Vec::new(),
            },
            Some(shape) => VoiceEncoder::Codec2(Box::new(Codec2Encoder {
                shape,
                codec: codec2::Codec2::new(shape.mode),
                down: Resampler::new(SAMPLE_RATE, CODEC2_RATE),
                low: Vec::with_capacity(shape.samples() * 2),
                last: Vec::new(),
            })),
        }
    }

    /// Encodes a packet's worth of samples at 48 kHz into `out`: one
    /// packet, or for Codec2 as many as its resampler has made whole.
    fn encode(&mut self, samples: &[f32], out: &mut Vec<Vec<u8>>) {
        match self {
            VoiceEncoder::Opus {
                encoder,
                twice,
                last,
            } => {
                let mut packet = Vec::with_capacity(1275);
                if let Err(e) = encoder.encode_float_to_vec(samples, &mut packet) {
                    tracing::warn!("opus encode error: {e:?}");
                    return;
                }
                if *twice {
                    let this = packet.clone();
                    // The first packet has none before it: itself.
                    packet.extend_from_slice(if last.is_empty() { &this } else { last });
                    *last = this;
                }
                out.push(packet);
            }
            VoiceEncoder::Codec2(c) => {
                c.down.process(samples, &mut c.low);
                c.packets(false, out);
            }
        }
    }

    /// The end of a turn: Codec2's last part packet, padded with silence.
    fn finish(&mut self, out: &mut Vec<Vec<u8>>) {
        if let VoiceEncoder::Codec2(c) = self {
            c.down.finish(&mut c.low);
            c.packets(true, out);
        }
    }
}

impl Codec2Encoder {
    /// The whole packets waiting; at the end of a turn (`end`), the rest
    /// too, padded with silence.
    fn packets(&mut self, end: bool, out: &mut Vec<Vec<u8>>) {
        let samples = self.shape.samples();
        if end && !self.low.is_empty() {
            let whole = self.low.len().div_ceil(samples) * samples;
            self.low.resize(whole, 0.0);
        }
        let mut speech = [0i16; CODEC2_FRAME_SAMPLES];
        while self.low.len() >= samples {
            let mut packet = vec![0u8; self.shape.bytes()];
            let (frames, _) = self.low[..samples].as_chunks::<CODEC2_FRAME_SAMPLES>();
            let bits = packet.chunks_exact_mut(self.shape.frame_bytes);
            for (frame, bits) in frames.iter().zip(bits) {
                for (s, f) in speech.iter_mut().zip(frame) {
                    *s = (f.clamp(-1.0, 1.0) * I16_SCALE) as i16;
                }
                self.codec.encode(bits, &speech);
            }
            self.low.drain(..samples);
            let this = packet.clone();
            packet.extend_from_slice(&self.last);
            self.last = this;
            out.push(packet);
        }
    }
}

/// Turns microphone samples into the packets a turn sends: resampled to
/// 48 kHz, cleaned up as the settings say, and encoded at the quality
/// asked for, at a constant bitrate. For the desktop's own capture, and
/// for apps that capture the microphone themselves (Android, through
/// hermod-mobile).
pub struct MicEncoder {
    encoder: VoiceEncoder,
    /// True even when the last sample landed exactly on a packet boundary.
    has_audio: bool,
    /// Samples at 48 kHz a packet holds.
    frame: usize,
    quality: Quality,
    input_rate: u32,
    /// The loss Opus prepares for, in percent ([`START_LOSS_PERCENT`]
    /// until the connection is measured).
    loss: u8,
    /// Kept across encoder and settings changes.
    reference: Arc<EchoReference>,
    /// What the microphone's sound goes through before it is encoded.
    chain: MicChain,
    pending: Vec<f32>,
}

impl MicEncoder {
    /// For samples at `input_rate` Hz, mono, at the quality and in the
    /// packets the settings say.
    pub fn new(input_rate: u32) -> Self {
        Self::for_capture(input_rate, Arc::default())
    }

    fn for_capture(input_rate: u32, reference: Arc<EchoReference>) -> Self {
        let settings = crate::audio_settings::get();
        Self::configured(
            input_rate,
            settings
                .quality
                .fixed()
                .unwrap_or(crate::audio_settings::QualityChoice::AUTO_START),
            settings.packet_ms.fixed().unwrap_or_default(),
            reference,
        )
    }

    /// As [`MicEncoder::new`], at the quality given, in packets of
    /// `length`. High needs a microphone that records at 44.1 or
    /// 48 kHz: from a slower one it would only send more of the same,
    /// so it is sent at standard.
    pub fn with_quality(input_rate: u32, quality: Quality, length: PacketLength) -> Self {
        Self::configured(input_rate, quality, length, Arc::default())
    }

    fn configured(
        input_rate: u32,
        quality: Quality,
        length: PacketLength,
        reference: Arc<EchoReference>,
    ) -> Self {
        let quality = if quality >= Quality::High && input_rate < 44_100 {
            Quality::Standard
        } else {
            quality
        };
        MicEncoder {
            encoder: VoiceEncoder::new(quality, START_LOSS_PERCENT, length),
            has_audio: false,
            frame: packet_samples(quality, length),
            quality,
            loss: START_LOSS_PERCENT,
            input_rate,
            chain: MicChain::with_reference(input_rate, ChainConfig::now(false), &reference),
            reference,
            pending: Vec::with_capacity(MAX_PACKET_SAMPLES),
        }
    }

    /// The quality it encodes at.
    pub fn quality(&self) -> Quality {
        self.quality
    }

    /// Packets from the next one on are `length` long, at Standard,
    /// High and UHQ. What waits for a whole packet goes
    /// into the first of them. Opus says each packet's length in the
    /// packet, so a listener needs no word of it.
    pub fn set_length(&mut self, length: PacketLength) {
        if self.quality == Quality::Standard
            && let VoiceEncoder::Opus { encoder, .. } = &mut self.encoder
        {
            encoder
                .set_bandwidth(standard_band(length))
                .expect("set bandwidth");
        }
        self.frame = packet_samples(self.quality, length);
    }

    /// Opus prepares for `percent` loss from the next packet, and in
    /// the turns after. Below standard quality, where each packet
    /// carries the whole one before, and with Codec2, nothing changes.
    pub fn set_expected_loss(&mut self, percent: u8) {
        self.loss = percent;
        if let VoiceEncoder::Opus {
            encoder,
            twice: false,
            ..
        } = &mut self.encoder
        {
            encoder.set_packet_loss(percent).expect("set expected loss");
        }
    }

    /// The loss Opus prepares for, in percent.
    pub fn expected_loss(&self) -> u8 {
        self.loss
    }

    /// Takes samples; returns the packets now complete, in order.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<u8>> {
        let mut clean = Vec::with_capacity(samples.len() * 3);
        self.chain.push(samples, &mut clean, &mut Vec::new());
        self.encode(&clean)
    }

    /// Encodes sound already through the chain, at 48 kHz.
    fn encode(&mut self, clean: &[f32]) -> Vec<Vec<u8>> {
        self.has_audio |= !clean.is_empty();
        self.pending.extend_from_slice(clean);
        let mut packets = Vec::new();
        while self.pending.len() >= self.frame {
            self.encoder
                .encode(&self.pending[..self.frame], &mut packets);
            self.pending.drain(..self.frame);
        }
        packets
    }

    /// Ends a turn: what is left, padded with silence to whole packets.
    /// Drain the codec before rounding up, so unused space in the last
    /// packet already counts towards its lookahead. No extra capture.
    pub fn flush(&mut self) -> Vec<Vec<u8>> {
        self.chain.drain(&mut self.pending);
        if (std::mem::take(&mut self.has_audio) || !self.pending.is_empty())
            && let VoiceEncoder::Opus { encoder, .. } = &mut self.encoder
        {
            let held = encoder.get_look_ahead().expect("Opus encoder delay");
            self.pending.resize(self.pending.len() + held as usize, 0.0);
        }
        let mut packets = Vec::new();
        while !self.pending.is_empty() {
            if self.pending.len() < self.frame {
                self.pending.resize(self.frame, 0.0);
            }
            self.encoder
                .encode(&self.pending[..self.frame], &mut packets);
            self.pending.drain(..self.frame);
        }
        self.encoder.finish(&mut packets);
        packets
    }

    /// Starts afresh for a new turn at `quality`, in packets of
    /// `length`. The chain carries on, so echo cancellation stays
    /// settled, unless the settings changed or it was lightened for the
    /// turn before.
    pub fn reset(&mut self, quality: Quality, length: PacketLength) {
        let quality = if quality >= Quality::High && self.input_rate < 44_100 {
            Quality::Standard
        } else {
            quality
        };
        self.encoder = VoiceEncoder::new(quality, self.loss, length);
        self.has_audio = false;
        self.frame = packet_samples(quality, length);
        self.quality = quality;
        self.pending.clear();
        let wanted = ChainConfig::now(self.chain.config.vox);
        if self.chain.lightened || self.chain.config != wanted {
            self.chain = MicChain::with_reference(self.input_rate, wanted, &self.reference);
        } else if !wanted.vox {
            self.chain.discard();
        }
    }

    /// Builds the chain again if the settings or VOX changed: between
    /// turns only.
    fn follow_settings(&mut self, vox: bool) {
        let wanted = ChainConfig::now(vox);
        if self.chain.config != wanted {
            self.chain = MicChain::with_reference(self.input_rate, wanted, &self.reference);
        }
    }

    /// Whether any of the microphone's own processing is on.
    fn processing(&self) -> bool {
        self.chain.processing()
    }

    /// Drops the microphone's own processing for the rest of the turn,
    /// on a device that cannot keep up with it.
    fn lighten(&mut self) {
        self.chain.lighten(&mut self.pending);
    }
}

/// Which parts of the chain are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChainConfig {
    echo: bool,
    noise: crate::audio_settings::NoiseSuppression,
    gain: bool,
    /// VOX listens: RNNoise runs for its reckoning of speech even with
    /// noise suppression off.
    vox: bool,
}

impl ChainConfig {
    fn now(vox: bool) -> Self {
        let s = crate::audio_settings::get();
        ChainConfig {
            echo: s.echo_cancellation,
            noise: s.noise_suppression,
            gain: s.auto_gain,
            vox,
        }
    }
}

/// What the microphone goes through, in order: to 48 kHz at the
/// microphone volume, echo taken
/// out, then noise (RNNoise, whose reckoning of speech VOX uses, so it
/// judges the cleaned sound, not the speakers or the room), then gain,
/// which comes last so it does not lift the noise for the rest to fight.
struct MicChain {
    config: ChainConfig,
    resampler: Resampler,
    echo: Option<Processor>,
    denoiser: Option<Denoiser>,
    gain: Option<Processor>,
    /// Its processing was dropped for a turn on a device too slow for it.
    lightened: bool,
}

impl MicChain {
    #[cfg(test)]
    fn new(input_rate: u32, config: ChainConfig) -> Self {
        Self::with_reference(input_rate, config, &Arc::default())
    }

    fn with_reference(
        input_rate: u32,
        config: ChainConfig,
        reference: &Arc<EchoReference>,
    ) -> Self {
        use crate::audio_settings::NoiseSuppression;
        let denoiser = if config.noise != NoiseSuppression::Off {
            Denoiser::new(config.noise)
        } else if config.vox {
            Some(Denoiser::measuring())
        } else {
            None
        };
        MicChain {
            config,
            resampler: Resampler::new(input_rate, SAMPLE_RATE),
            echo: Processor::with(config.echo.then(|| reference.clone()), false),
            denoiser,
            gain: Processor::with(None, config.gain),
            lightened: false,
        }
    }

    /// The microphone's samples through the chain into `out`, and how
    /// likely each 10 ms was speech into `speech` (when RNNoise runs).
    fn push(&mut self, samples: &[f32], out: &mut Vec<f32>, speech: &mut Vec<f32>) {
        let mut fresh = Vec::with_capacity(samples.len() * 3);
        self.resampler.process(samples, &mut fresh);
        self.process(fresh, out, speech, false);
    }

    fn process(
        &mut self,
        mut fresh: Vec<f32>,
        out: &mut Vec<f32>,
        speech: &mut Vec<f32>,
        ending: bool,
    ) {
        let gain = crate::audio_settings::mic_gain();
        if gain != 1.0 {
            for s in &mut fresh {
                *s = (*s * gain).clamp(-1.0, 1.0);
            }
        }
        if let Some(p) = &mut self.echo {
            fresh = p.run(&fresh);
            if ending {
                p.finish(&mut fresh);
            }
        }
        if let Some(d) = &mut self.denoiser {
            d.raw.extend_from_slice(&fresh);
            fresh.clear();
            d.run(&mut fresh);
            if ending {
                d.drain(&mut fresh);
            }
            speech.append(&mut d.heard);
        }
        match &mut self.gain {
            Some(p) => {
                out.extend(p.run(&fresh));
                if ending {
                    p.finish(out);
                }
            }
            None => out.extend_from_slice(&fresh),
        }
    }

    /// Each stage receives the previous stage's last samples before
    /// finishing its own partial frame.
    fn drain(&mut self, out: &mut Vec<f32>) {
        let mut fresh = Vec::new();
        self.resampler.finish(&mut fresh);
        self.process(fresh, out, &mut Vec::new(), true);
    }

    /// Cancel without transmitting or carrying speech into another turn.
    fn discard(&mut self) {
        self.resampler.clear();
        for p in [&mut self.echo, &mut self.gain].into_iter().flatten() {
            p.raw.clear();
        }
        if self.denoiser.is_some() {
            self.denoiser = if self.config.vox
                && self.config.noise == crate::audio_settings::NoiseSuppression::Off
            {
                Some(Denoiser::measuring())
            } else {
                Denoiser::new(self.config.noise)
            };
        }
    }

    fn processing(&self) -> bool {
        use crate::audio_settings::NoiseSuppression;
        self.echo.is_some()
            || self.gain.is_some()
            || self
                .denoiser
                .as_ref()
                .is_some_and(|d| d.level != NoiseSuppression::Off)
    }

    /// Drops echo cancellation, noise suppression and gain until the next
    /// turn; VOX keeps its reckoning of speech. What the denoiser held
    /// back goes into `out`.
    fn lighten(&mut self, out: &mut Vec<f32>) {
        self.drain(out);
        self.echo = None;
        self.gain = None;
        self.denoiser = self.config.vox.then(Denoiser::measuring);
        self.lightened = true;
    }
}

/// Whether encoding keeps up with the microphone: the time it takes
/// against the time the sound lasts, over a couple of seconds at a time.
#[derive(Default)]
struct Pace {
    audio: std::time::Duration,
    work: std::time::Duration,
}

impl Pace {
    /// Judged over this much sound.
    const WINDOW: std::time::Duration = std::time::Duration::from_secs(2);
    /// Busier than this, it cannot keep up for long: what it falls behind
    /// by would wait in the queue, and the turn lag ever more.
    const MOST: f64 = 0.85;

    /// One piece of sound, and how long it took; true once a window was
    /// too busy.
    fn took(&mut self, audio: std::time::Duration, work: std::time::Duration) -> bool {
        self.audio += audio;
        self.work += work;
        if self.audio < Self::WINDOW {
            return false;
        }
        let slow = self.work.as_secs_f64() > self.audio.as_secs_f64() * Self::MOST;
        *self = Pace::default();
        slow
    }
}

/// The render queue for one microphone, shared only with its paired mixer.
/// A preview, a second engine or a closing device cannot write to a new input.
#[derive(Default)]
pub struct EchoReference {
    // A replacement processor can be built before the old one drops.
    listeners: AtomicUsize,
    played: Mutex<FarEnd>,
}

#[derive(Default)]
struct FarEnd {
    rate: u32,
    samples: VecDeque<f32>,
}

/// At most this much of what the speakers played waits, in ms: older is
/// too far from the microphone's sound to cancel.
const FAR_END_MS: usize = 300;

/// Echo cancellation and automatic gain, from WebRTC's audio processing
/// (the sonora crate), on 10 ms of 48 kHz microphone at a time.
struct Processor {
    apm: sonora::AudioProcessing,
    echo: Option<Arc<EchoReference>>,
    /// Microphone not yet a whole 10 ms.
    raw: Vec<f32>,
    /// What the speakers played, not yet a whole 10 ms, and their rate.
    far: Vec<f32>,
    far_rate: u32,
}

impl Processor {
    const FRAME: usize = SAMPLE_RATE as usize / 100;

    #[cfg(test)]
    fn new(settings: &crate::audio_settings::AudioSettings) -> Option<Self> {
        Self::with(
            settings.echo_cancellation.then(Arc::default),
            settings.auto_gain,
        )
    }

    /// Echo cancellation, automatic gain, both or (`None`) neither.
    fn with(echo: Option<Arc<EchoReference>>, gain: bool) -> Option<Self> {
        use sonora::config::{EchoCanceller, GainController2};
        if echo.is_none() && !gain {
            return None;
        }
        let config = sonora::Config {
            echo_canceller: echo.is_some().then(EchoCanceller::default),
            gain_controller2: gain.then(|| GainController2 {
                adaptive_digital: Some(Default::default()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let apm = sonora::AudioProcessing::builder()
            .config(config)
            .capture_config(sonora::StreamConfig::new(SAMPLE_RATE, 1))
            .render_config(sonora::StreamConfig::new(SAMPLE_RATE, 1))
            .build();
        // Only what is played from now on counts.
        if let Some(reference) = &echo {
            reference.played.lock().samples.clear();
            reference.listeners.fetch_add(1, Ordering::Relaxed);
        }
        Some(Processor {
            apm,
            echo,
            raw: Vec::with_capacity(Self::FRAME * 4),
            far: Vec::new(),
            far_rate: 0,
        })
    }

    /// Takes 48 kHz microphone samples; returns those processed, a whole
    /// 10 ms at a time.
    fn run(&mut self, input: &[f32]) -> Vec<f32> {
        self.raw.extend_from_slice(input);
        let mut out = Vec::with_capacity(self.raw.len());
        let mut frame = [0.0f32; Self::FRAME];
        while self.raw.len() >= Self::FRAME {
            self.render();
            let done = self
                .apm
                .process_capture_f32(&[&self.raw[..Self::FRAME]], &mut [&mut frame[..]]);
            match done {
                Ok(()) => out.extend_from_slice(&frame),
                Err(e) => {
                    tracing::debug!("audio processing: {e:?}");
                    out.extend_from_slice(&self.raw[..Self::FRAME]);
                }
            }
            self.raw.drain(..Self::FRAME);
        }
        out
    }

    /// Both processors need whole 10 ms frames. Pad a final short
    /// frame only inside the processor and retain the learned echo path.
    fn finish(&mut self, out: &mut Vec<f32>) {
        let remaining = self.raw.len();
        if remaining > 0 {
            self.raw.resize(Self::FRAME, 0.0);
            out.extend_from_slice(&self.run(&[])[..remaining]);
        }
    }

    /// Gives the echo canceller what the speakers played since last time.
    fn render(&mut self) {
        let Some(reference) = &self.echo else { return };
        {
            let mut far = reference.played.lock();
            if far.rate != self.far_rate {
                self.far_rate = far.rate;
                self.far.clear();
            }
            self.far.extend(far.samples.drain(..));
        }
        let n = self.far_rate as usize / 100;
        if n == 0 {
            self.far.clear();
            return;
        }
        let config = sonora::StreamConfig::new(self.far_rate, 1);
        let mut dest = vec![0.0f32; n];
        while self.far.len() >= n {
            let _ = self.apm.process_render_f32_with_config(
                &[&self.far[..n]],
                &config,
                &config,
                &mut [&mut dest[..]],
            );
            self.far.drain(..n);
        }
    }
}

impl Drop for Processor {
    fn drop(&mut self) {
        if let Some(reference) = &self.echo {
            reference.listeners.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// How much of the moment before VOX heard you goes at the start of its
/// turn, in ms.
const VOX_PREROLL_MS: usize = 300;

/// When VOX opens and closes, from how likely each 10 ms is speech: open
/// after a few likely frames in a row, closed once it has been quiet for
/// the hang time.
struct VoxGate {
    threshold: f32,
    /// Frames of likely speech in a row before VOX opens, so a click or
    /// a cough does not.
    start_frames: u32,
    hang_frames: u32,
    likely: u32,
    quiet: u32,
    speaking: bool,
    /// The settings it was made with: sensitivity and hang.
    config: (crate::audio_settings::VoxSensitivity, u16),
}

impl VoxGate {
    fn from_settings(sensitivity: crate::audio_settings::VoxSensitivity, hang_ms: u16) -> Self {
        VoxGate {
            config: (sensitivity, hang_ms),
            ..Self::new(sensitivity.speech(), sensitivity.start_ms(), hang_ms)
        }
    }

    fn new(threshold: f32, start_ms: u16, hang_ms: u16) -> Self {
        VoxGate {
            config: Default::default(),
            threshold,
            start_frames: (u32::from(start_ms) / 10).max(1),
            hang_frames: (u32::from(hang_ms) / 10).max(1),
            likely: 0,
            quiet: 0,
            speaking: false,
        }
    }

    /// One frame's chance of speech; a change, if there is one.
    fn frame(&mut self, speech: f32) -> Option<bool> {
        let likely = speech >= self.threshold;
        if likely {
            self.likely += 1;
            self.quiet = 0;
        } else {
            self.likely = 0;
            self.quiet += 1;
        }
        if !self.speaking && self.likely >= self.start_frames {
            self.speaking = true;
            return Some(true);
        }
        if self.speaking && self.quiet >= self.hang_frames {
            self.speaking = false;
            return Some(false);
        }
        None
    }
}

/// Takes noise out of the microphone with RNNoise, 10 ms at a time. Its
/// output comes one frame (10 ms) after its input.
struct Denoiser {
    level: crate::audio_settings::NoiseSuppression,
    state: Box<nnnoiseless::DenoiseState<'static>>,
    /// Resampled input not yet a whole frame.
    raw: Vec<f32>,
    /// The frame before, as it came: what Low mixes back in, in step
    /// with the denoised output.
    dry: Vec<f32>,
    /// How much of the voice High lets through now, 0 to 1; it eases
    /// between frames so the gate does not click.
    open: f32,
    /// Frames since High last heard speech.
    quiet_frames: u32,
    /// Whether any sound came in: if none did, there is nothing held back.
    fed: bool,
    /// How likely each frame run was speech, by RNNoise's reckoning, for
    /// VOX: taken by the chain.
    heard: Vec<f32>,
}

impl Denoiser {
    /// Speech this likely, by RNNoise's reckoning, opens High's gate.
    const SPEECH: f32 = 0.5;
    /// High keeps its gate open this many frames (300 ms) after speech,
    /// so the ends of words are not cut.
    const HANG_FRAMES: u32 = 30;
    /// How much of the original sound Low mixes back in.
    const LOW_DRY: f32 = 0.3;

    fn new(level: crate::audio_settings::NoiseSuppression) -> Option<Self> {
        use crate::audio_settings::NoiseSuppression;
        if level == NoiseSuppression::Off {
            return None;
        }
        Some(Denoiser {
            level,
            state: nnnoiseless::DenoiseState::new(),
            raw: Vec::with_capacity(nnnoiseless::DenoiseState::FRAME_SIZE * 4),
            dry: vec![0.0; nnnoiseless::DenoiseState::FRAME_SIZE],
            open: 0.0,
            quiet_frames: Self::HANG_FRAMES,
            fed: false,
            heard: Vec::new(),
        })
    }

    /// Only RNNoise's reckoning of speech, for VOX: the sound passes
    /// through as it came, one frame late like the rest.
    fn measuring() -> Self {
        Denoiser {
            level: crate::audio_settings::NoiseSuppression::Off,
            state: nnnoiseless::DenoiseState::new(),
            raw: Vec::with_capacity(nnnoiseless::DenoiseState::FRAME_SIZE * 4),
            dry: vec![0.0; nnnoiseless::DenoiseState::FRAME_SIZE],
            open: 0.0,
            quiet_frames: Self::HANG_FRAMES,
            fed: false,
            heard: Vec::new(),
        }
    }

    /// Denoises every whole frame in `raw` into `out`.
    fn run(&mut self, out: &mut Vec<f32>) {
        use crate::audio_settings::NoiseSuppression;
        const N: usize = nnnoiseless::DenoiseState::FRAME_SIZE;
        let mut input = [0.0f32; N];
        let mut output = [0.0f32; N];
        while self.raw.len() >= N {
            self.fed = true;
            for (i, s) in input.iter_mut().zip(self.raw.drain(..N)) {
                *i = s * PCM_SCALE;
            }
            let speech = self.state.process_frame(&mut output, &input);
            self.heard.push(speech);
            let start = out.len();
            if self.level == NoiseSuppression::Off {
                out.extend_from_slice(&self.dry);
            } else {
                out.extend(output.iter().map(|s| s / PCM_SCALE));
            }
            match self.level {
                NoiseSuppression::Low => {
                    for (o, d) in out[start..].iter_mut().zip(&self.dry) {
                        *o = *o * (1.0 - Self::LOW_DRY) + d * Self::LOW_DRY;
                    }
                }
                NoiseSuppression::High => {
                    if speech >= Self::SPEECH {
                        self.quiet_frames = 0;
                    } else {
                        self.quiet_frames = self.quiet_frames.saturating_add(1);
                    }
                    let target = if self.quiet_frames <= Self::HANG_FRAMES {
                        1.0
                    } else {
                        0.0
                    };
                    let from = self.open;
                    for (k, o) in out[start..].iter_mut().enumerate() {
                        let t = (k + 1) as f32 / N as f32;
                        *o *= from + (target - from) * t;
                    }
                    self.open = target;
                }
                _ => {}
            }
            // The frame just in, for Low to mix with the next output.
            for (d, i) in self.dry.iter_mut().zip(&input) {
                *d = i / PCM_SCALE;
            }
        }
    }

    /// The end of a turn: the last part frame, padded with silence, and
    /// the frame held back, into `out`.
    fn drain(&mut self, out: &mut Vec<f32>) {
        const N: usize = nnnoiseless::DenoiseState::FRAME_SIZE;
        let rest = self.raw.len();
        if rest == 0 && !self.fed {
            return;
        }
        if rest > 0 {
            self.raw.resize(N, 0.0);
        }
        // One more frame of silence brings out the one held back.
        self.raw.resize(self.raw.len() + N, 0.0);
        self.run(out);
        // Only what came in, and what was held back, goes out: not the
        // padding.
        let padding = if rest > 0 { N - rest } else { 0 };
        out.truncate(out.len() - padding);
        // Nothing is held back now, until more comes.
        self.fed = false;
    }
}

fn encoder_thread(
    device_rate: u32,
    chunks: std_mpsc::Receiver<Chunk>,
    packets: tokio::sync::mpsc::UnboundedSender<MicPacket>,
    links: CaptureLinks,
) {
    let mut encoder = MicEncoder::for_capture(device_rate, links.reference);
    let mut turn = 0;
    // Whether a turn's sound is being encoded.
    let mut sending = false;
    let mut vox: Option<VoxGate> = None;
    let mut vox_checked: Option<std::time::Instant> = None;
    // The moment before VOX heard you, through the chain at 48 kHz, sent
    // at the start of its turn so the first word is whole. Never sent for
    // a turn VOX did not start.
    let preroll_most = SAMPLE_RATE as usize * VOX_PREROLL_MS / 1000;
    let mut preroll: std::collections::VecDeque<f32> = std::collections::VecDeque::new();
    let tell = |news: MicNews| {
        if let Some(heard) = &*links.news.lock() {
            heard(news);
        }
    };
    let mut pace = Pace::default();
    // Lightened this turn already.
    let mut lightened = false;
    let mut clean = Vec::new();
    let mut speech = Vec::new();

    let mut window = CaptureWindow::default();
    let mut drain: Option<(Instant, Arc<TurnGate>)> = None;
    let mut complete = false;
    let mut input_samples = 0_u64;
    let mut kept_samples = 0_u64;
    loop {
        let chunk = if let Some((deadline, _)) = &drain {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if complete || remaining.is_zero() {
                Chunk::Flush(turn)
            } else {
                match chunks.recv_timeout(remaining) {
                    Ok(c) => c,
                    Err(_) => Chunk::Flush(turn),
                }
            }
        } else {
            let Ok(c) = chunks.recv() else {
                break;
            };
            c
        };
        match chunk {
            Chunk::Reset(new, start, quality, length) => {
                if let Some((_, gate)) = drain.take() {
                    gate.close(turn);
                }
                window = CaptureWindow::granted(start);
                complete = false;
                input_samples = 0;
                kept_samples = 0;
                // The turn before was not flushed: its end marker goes
                // out now, so what came of it is not taken as this one's.
                if sending && packets.send((turn, Vec::new())).is_err() {
                    return;
                }
                turn = new;
                sending = true;
                sending_changed(true);
                encoder.reset(quality, length);
                pace = Pace::default();
                lightened = false;
                let heard = vox.as_ref().is_some_and(|v| v.speaking);
                let early: Vec<f32> = preroll.drain(..).collect();
                if heard {
                    for frame in encoder.encode(&early) {
                        if packets.send((turn, frame)).is_err() {
                            return;
                        }
                    }
                }
            }
            Chunk::Released(tag, at, deadline, gate) => {
                if sending && tag == turn && drain.is_none() {
                    window.release(at);
                    drain = Some((deadline, gate));
                }
            }
            Chunk::Samples(tag, first, block) => {
                if tag != if sending { turn } else { 0 } {
                    continue;
                }
                let samples = if sending {
                    let (part, last) = window.samples(first, device_rate, &block);
                    input_samples += block.len() as u64;
                    kept_samples += part.len() as u64;
                    complete = last;
                    if part.is_empty() {
                        continue;
                    }
                    part
                } else {
                    &block[..]
                };
                // VOX's settings are looked at about once a second; the
                // chain's too, between turns.
                if vox_checked.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(1)) {
                    vox_checked = Some(std::time::Instant::now());
                    let settings = crate::audio_settings::get();
                    let wanted = settings
                        .vox
                        .then_some((settings.vox_sensitivity, settings.vox_hang_ms));
                    if vox.as_ref().map(|v| v.config) != wanted {
                        if vox.take().is_some_and(|v| v.speaking) {
                            tell(MicNews::Speaking(false));
                        }
                        vox = wanted.map(|(s, h)| VoxGate::from_settings(s, h));
                    }
                    if !sending {
                        encoder.follow_settings(vox.is_some());
                    }
                }
                // Not talking and not listening: nothing to do.
                if !sending && vox.is_none() {
                    continue;
                }
                let started = std::time::Instant::now();
                clean.clear();
                speech.clear();
                encoder.chain.push(samples, &mut clean, &mut speech);
                if let Some(v) = &mut vox {
                    for &p in &speech {
                        if let Some(heard) = v.frame(p) {
                            tell(MicNews::Speaking(heard));
                        }
                    }
                }
                if !sending {
                    preroll.extend(&clean);
                    let over = preroll.len().saturating_sub(preroll_most);
                    preroll.drain(..over);
                    continue;
                }
                let frames = encoder.encode(&clean);
                let audio = std::time::Duration::from_secs_f64(
                    samples.len() as f64 / f64::from(device_rate),
                );
                if pace.took(audio, started.elapsed()) && !lightened && encoder.processing() {
                    use crate::audio_settings::WhenTooSlow;
                    lightened = true;
                    match crate::audio_settings::get().when_too_slow {
                        WhenTooSlow::TurnOff => {
                            encoder.lighten();
                            tracing::warn!(
                                "the device could not keep up: microphone processing off for this turn"
                            );
                            tell(MicNews::TooSlow { turned_off: true });
                        }
                        WhenTooSlow::Warn => {
                            tracing::warn!(
                                "the device could not keep up with the microphone's processing"
                            );
                            tell(MicNews::TooSlow { turned_off: false });
                        }
                        WhenTooSlow::Nothing => {
                            tracing::warn!(
                                "the device could not keep up with the microphone's processing"
                            );
                        }
                    }
                }
                for frame in frames {
                    if packets.send((turn, frame)).is_err() {
                        return;
                    }
                }
            }
            Chunk::Length(of, length) => {
                if sending && of == turn {
                    encoder.set_length(length);
                }
            }
            Chunk::Loss(percent) => encoder.set_expected_loss(percent),
            Chunk::Discard(id) => {
                if id == turn {
                    encoder.chain.discard();
                    drain = None;
                    sending = false;
                    sending_changed(false);
                }
            }
            Chunk::Flush(ended) if ended != turn || !sending => {}
            Chunk::Flush(_) => {
                tracing::debug!(
                    input_samples,
                    kept_samples,
                    complete,
                    "microphone turn finished"
                );
                if let Some((_, gate)) = drain.take() {
                    gate.close(turn);
                }
                sending = false;
                sending_changed(false);
                for frame in encoder.flush() {
                    if packets.send((turn, frame)).is_err() {
                        return;
                    }
                }
                if packets.send((turn, Vec::new())).is_err() {
                    return;
                }
            }
        }
    }
    if sending {
        sending_changed(false);
    }
}

/// Tells the app your voice started or stopped going out: on Android,
/// for audio focus and the call audio mode, which listening alone (VOX
/// waiting) does not need.
fn sending_changed(sending: bool) {
    #[cfg(target_os = "android")]
    aaudio::input_sending(sending);
    #[cfg(not(target_os = "android"))]
    let _ = sending;
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

/// The codec an incoming turn is decoded with, and its resampler to the
/// speakers' rate.
enum VoiceDecoder {
    Opus {
        decoder: Decoder,
        /// Each packet is followed by the one before it
        /// ([`Codec::OpusTwice`]).
        twice: bool,
    },
    Codec2(Box<codec2::Codec2>, Codec2Shape),
}

/// Decodes one incoming talk turn and converts it to the speaker's rate.
pub struct StreamDecoder {
    decoder: VoiceDecoder,
    resampler: Resampler,
    /// Skip the filter's leading delay once, keeping the real samples
    /// that replace it when the last packet is flushed.
    leading: usize,
    next_seq: u32,
    /// Packets that came before one sent ahead of them, by number: held
    /// a moment for the one missing, as the network can reorder them.
    early: std::collections::BTreeMap<u32, Vec<u8>>,
    /// How long the last packet was, in samples: what a lost one is
    /// taken to have been.
    last: usize,
}

impl StreamDecoder {
    pub fn new(output_rate: u32, codec: Codec) -> Self {
        let (decoder, rate) = match codec.codec2() {
            None => (
                VoiceDecoder::Opus {
                    decoder: Decoder::new(Channels::Mono, SampleRate::Hz48000)
                        .expect("opus decoder"),
                    twice: codec == Codec::OpusTwice,
                },
                SAMPLE_RATE,
            ),
            Some(shape) => (
                VoiceDecoder::Codec2(Box::new(codec2::Codec2::new(shape.mode)), shape),
                CODEC2_RATE,
            ),
        };
        let resampler = Resampler::new(rate, output_rate);
        let leading = resampler
            .inner
            .as_ref()
            .map_or(0, rubato::Resampler::output_delay);
        StreamDecoder {
            decoder,
            resampler,
            leading,
            next_seq: 0,
            early: std::collections::BTreeMap::new(),
            last: FRAME_SAMPLES,
        }
    }

    /// How long packets are held for one missing before they are played
    /// without it, in ms: well inside the wait before a voice plays. One
    /// packet is always held, however long.
    const REORDER_HOLD_MS: usize = 40;

    /// A gap in the numbers this long or longer, in packets (ten seconds
    /// of the shortest, 10 ms), is not filled in: the turn carries on
    /// from the packet after it, as after a connection that was down.
    const LONG_GAP: u32 = 1000;

    /// How long one packet plays, in ms.
    fn packet_ms(&self) -> usize {
        match self.decoder {
            VoiceDecoder::Opus { .. } => self.last * 1000 / SAMPLE_RATE as usize,
            VoiceDecoder::Codec2(_, shape) => shape.samples() * 1000 / CODEC2_RATE as usize,
        }
    }

    /// Takes a packet as it came. One in its place is decoded at once,
    /// with any held after it; one ahead of a missing one is held, up to
    /// [`Self::REORDER_HOLD_MS`], then played with what is missing filled
    /// in.
    pub fn decode(&mut self, seq: u32, packet: &[u8]) -> Vec<f32> {
        if seq < self.next_seq || self.early.contains_key(&seq) {
            return Vec::new(); // too late, or twice; dropped
        }
        let mut out = Vec::new();
        if seq - self.next_seq >= Self::LONG_GAP {
            // What was held is from before the gap: played first.
            // A gap does not end the stream or drain its resampler.
            out = self.release_all();
            out.extend(self.decode_now(seq, packet));
        } else if seq == self.next_seq {
            out = self.decode_now(seq, packet);
        } else {
            self.early.insert(seq, packet.to_vec());
            let held = self.early.len();
            if held <= 1 || held * self.packet_ms() <= Self::REORDER_HOLD_MS {
                return out;
            }
            self.release(&mut out, true);
        }
        self.release(&mut out, false);
        out
    }

    fn release_all(&mut self) -> Vec<f32> {
        let mut out = Vec::new();
        while !self.early.is_empty() {
            self.release(&mut out, true);
        }
        out
    }

    /// The end of the turn, including the speaker rate converter's tail.
    pub fn flush(&mut self) -> Vec<f32> {
        let mut out = self.release_all();
        let mut tail = Vec::new();
        self.resampler.finish(&mut tail);
        self.skip_delay(&mut tail);
        out.extend(tail);
        out
    }

    fn skip_delay(&mut self, samples: &mut Vec<f32>) {
        let skip = self.leading.min(samples.len());
        self.leading -= skip;
        samples.drain(..skip);
    }

    /// Plays the held packets now in their place; with `give_up`, the
    /// first one held even though one before it is missing.
    fn release(&mut self, out: &mut Vec<f32>, mut give_up: bool) {
        while let Some(entry) = self.early.first_entry() {
            if *entry.key() != self.next_seq && !give_up {
                break;
            }
            give_up = false;
            let (seq, packet) = entry.remove_entry();
            out.extend(self.decode_now(seq, &packet));
        }
    }

    /// Decodes a packet, filling in up to a few lost packets before it:
    /// the one just before from the copy this one carries (Opus's in-band
    /// FEC, or the whole packet before where it is sent again), any
    /// others by Opus's loss concealment, or silence for Codec2. A lost packet is taken to be
    /// as long as the last one that came: a talker changes the length
    /// seldom ([`MicEncoder::set_length`]), so that is right but for a
    /// packet lost just as it changed, which plays some tens of ms
    /// short or long.
    fn decode_now(&mut self, seq: u32, packet: &[u8]) -> Vec<f32> {
        if seq < self.next_seq {
            return Vec::new(); // duplicate or out of order; drop it
        }
        // After a long gap nothing is filled in: the numbers are the
        // talker's own, sealed, so the gap is real, and the turn carries on.
        let missing = match seq - self.next_seq {
            gap if gap >= Self::LONG_GAP => 0,
            gap => gap.min(5),
        };
        let pcm = match &mut self.decoder {
            VoiceDecoder::Opus { decoder, twice } => {
                // With the packet before sent again, the two are the
                // halves of what came.
                let (packet, before) = match *twice {
                    true if !packet.len().is_multiple_of(2) => {
                        tracing::debug!(len = packet.len(), "not a packet sent twice");
                        return Vec::new();
                    }
                    true => packet.split_at(packet.len() / 2),
                    false => (packet, &[][..]),
                };
                let this = opusic_c::utils::get_nb_samples(packet, SampleRate::Hz48000)
                    .unwrap_or(self.last)
                    .clamp(1, MAX_PACKET_SAMPLES);
                let mut pcm = Vec::with_capacity(this * 2);
                for n in 0..missing {
                    let rebuilt = n + 1 == missing
                        && match *twice {
                            // The lost packet itself, as it was sent.
                            true => decoder
                                .decode_float_to_vec(before, &mut pcm, MAX_PACKET_SAMPLES, false)
                                .is_ok(),
                            // Opus's own copy, in this packet.
                            false => decoder
                                .decode_float_to_vec(packet, &mut pcm, self.last, true)
                                .is_ok(),
                        };
                    if !rebuilt {
                        let _ = decoder.decode_float_to_vec(&[], &mut pcm, self.last, false);
                    }
                }
                if let Err(e) =
                    decoder.decode_float_to_vec(packet, &mut pcm, MAX_PACKET_SAMPLES, false)
                {
                    tracing::debug!("opus decode error: {e:?}");
                }
                self.last = this;
                pcm
            }
            VoiceDecoder::Codec2(codec, shape) => {
                let shape = *shape;
                if packet.len() != shape.bytes() && packet.len() != shape.bytes() * 2 {
                    tracing::debug!(len = packet.len(), "not a Codec2 packet");
                    return Vec::new();
                }
                let mut pcm = Vec::with_capacity(shape.samples() * (missing as usize + 1));
                let (this, before) = packet.split_at(shape.bytes());
                for n in 0..missing {
                    if n + 1 == missing && !before.is_empty() {
                        codec2_decode(codec, shape, before, &mut pcm);
                    } else {
                        pcm.resize(pcm.len() + shape.samples(), 0.0);
                    }
                }
                codec2_decode(codec, shape, this, &mut pcm);
                pcm
            }
        };
        self.next_seq = seq.saturating_add(1);

        let mut out = Vec::with_capacity(pcm.len() * 6);
        self.resampler.process(&pcm, &mut out);
        self.skip_delay(&mut out);
        out
    }
}

/// Decodes one packet's Codec2 frames into `pcm`.
fn codec2_decode(codec: &mut codec2::Codec2, shape: Codec2Shape, bits: &[u8], pcm: &mut Vec<f32>) {
    let mut speech = [0i16; CODEC2_FRAME_SAMPLES];
    for frame in bits.chunks_exact(shape.frame_bytes) {
        codec.decode(&mut speech, frame);
        pcm.extend(speech.iter().map(|s| f32::from(*s) / I16_SCALE));
    }
}

// ---------------------------------------------------------------------------
// Playback
// ---------------------------------------------------------------------------

/// A sound the app plays for something that happened. Each can come from
/// a sound pack (see [`crate::sounds`]); the built-in ones are in the
/// chosen style (see [`crate::sound_styles`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, strum::IntoStaticStr, strum::EnumString)]
#[strum(serialize_all = "snake_case")]
pub enum Tone {
    /// Someone else started talking.
    IncomingStart,
    /// Someone else stopped talking.
    IncomingEnd,
    /// You got the floor.
    Granted,
    /// You let go.
    OwnEnd,
    /// Someone else has the floor.
    Busy,
    /// Logged in and connected.
    Connected,
    /// The connection was lost, or the server ended the session.
    ConnectionLost,
    /// The connection came back after it was lost.
    Reconnected,
    /// You logged out, or the app disconnected on purpose.
    Disconnected,
    /// One or more contacts came online.
    ContactOnline,
    /// One or more contacts went offline.
    ContactOffline,
    /// The server ended your turn: its time limit, an admin taking over,
    /// or the conversation going away.
    CutOff,
    /// A few seconds of your turn are left.
    TimeWarning,
    /// Someone joined a channel you are in.
    SomeoneJoined,
    /// Someone left a channel you are in, or was put out of it.
    SomeoneLeft,
    /// Someone invited you to a channel.
    Invitation,
    /// Someone asked to join a channel you are an Admin or Owner of.
    JoinRequest,
    /// Someone asked to add you as a contact.
    ContactRequest,
    /// A contact's keys changed.
    KeysChanged,
    /// A text message came.
    Message,
    /// A message answering one of yours came.
    Reply,
    /// Someone reacted to one of your messages.
    Reaction,
    /// Your text message went out.
    MessageSent,
    /// Someone nudged you.
    Nudge,
    /// Turns you missed wait to be played.
    Missed,
    /// An announcement from the server's admins.
    Announcement,
    /// You deafened this device.
    Deafened,
    /// You undeafened it.
    Undeafened,
    /// The conversation you talk to changed, as a radio's channel does.
    ChannelChanged,
}

impl Tone {
    /// A sound of your own turn, which plays even in half duplex: you got
    /// the floor or not, a few seconds left, cut off, and let go.
    pub fn own_turn(self) -> bool {
        matches!(
            self,
            Tone::Granted | Tone::OwnEnd | Tone::Busy | Tone::TimeWarning | Tone::CutOff
        )
    }

    /// Every sound, in the order they are listed to the user.
    pub const ALL: [Tone; 29] = [
        Tone::Granted,
        Tone::OwnEnd,
        Tone::Busy,
        Tone::CutOff,
        Tone::TimeWarning,
        Tone::Deafened,
        Tone::Undeafened,
        Tone::ChannelChanged,
        Tone::IncomingStart,
        Tone::IncomingEnd,
        Tone::Connected,
        Tone::ConnectionLost,
        Tone::Reconnected,
        Tone::Disconnected,
        Tone::ContactOnline,
        Tone::ContactOffline,
        Tone::SomeoneJoined,
        Tone::SomeoneLeft,
        Tone::Invitation,
        Tone::JoinRequest,
        Tone::ContactRequest,
        Tone::KeysChanged,
        Tone::Message,
        Tone::Reply,
        Tone::Reaction,
        Tone::MessageSent,
        Tone::Nudge,
        Tone::Missed,
        Tone::Announcement,
    ];

    /// Its file name in a sound pack, without the extension.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// When it plays, for the user.
    pub fn describe(self) -> &'static str {
        match self {
            Tone::IncomingStart => "Someone starts talking",
            Tone::IncomingEnd => "Someone stops talking",
            Tone::Granted => "You can talk",
            Tone::OwnEnd => "You stop talking",
            Tone::Busy => "You cannot talk: someone else is, or it was refused",
            Tone::Connected => "Logged in",
            Tone::ConnectionLost => "The connection is lost or the session ends",
            Tone::Reconnected => "The connection comes back after it was lost",
            Tone::Disconnected => "You log out",
            Tone::SomeoneJoined => "Someone joins a channel you are in",
            Tone::SomeoneLeft => "Someone leaves a channel you are in, or is put out of it",
            Tone::JoinRequest => "Someone asks to join a channel you run",
            Tone::ContactOnline => "A contact comes online",
            Tone::ContactOffline => "A contact goes offline",
            Tone::CutOff => {
                "You are cut off: talk time limit, an Admin interrupts, or the conversation closes"
            }
            Tone::TimeWarning => "Five seconds of talk time left",
            Tone::Invitation => "Someone invites you to a channel",
            Tone::ContactRequest => "Someone asks to add you as a contact",
            Tone::Reply => "Someone answers one of your messages",
            Tone::Reaction => "Someone reacts to one of your messages",
            Tone::Deafened => "You deafen",
            Tone::Undeafened => "You undeafen",
            Tone::ChannelChanged => "You select another conversation to talk to",
            Tone::KeysChanged => "Someone's keys changed",
            Tone::Message => "A text message arrives",
            Tone::MessageSent => "Your text message is sent",
            Tone::Nudge => "Someone nudges you",
            Tone::Missed => "Missed voice messages are waiting",
            Tone::Announcement => "An announcement from the server's Admins",
        }
    }
}

/// Plays sounds one after another on speakers of their own, to try out a
/// sound pack. Returns at once.
pub fn preview(tones: Vec<Tone>) {
    preview_with(
        tones,
        crate::audio_settings::get().sounds_gain(),
        crate::sounds::samples,
    );
}

pub(crate) fn preview_with(
    tones: Vec<Tone>,
    gain: f32,
    render: impl Fn(Tone, u32) -> Vec<f32> + Send + 'static,
) {
    let spawned = std::thread::Builder::new()
        .name("sound preview".into())
        .spawn(move || {
            let playback = match Playback::start() {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!("no speakers to preview sounds: {e:#}");
                    return;
                }
            };
            for tone in tones {
                // Played even when turned off, to hear what it is.
                let samples = render(tone, playback.rate);
                let len = samples.len() as u64;
                playback.play_at(samples, gain);
                let ms = len * 1000 / u64::from(playback.rate.max(1));
                std::thread::sleep(std::time::Duration::from_millis(ms + 400));
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("could not preview sounds: {e}");
    }
}

/// The most sound waiting to play, in seconds.
const MAX_TONES_SECONDS: usize = 4;

/// One incoming talk turn's audio.
struct VoiceStream {
    samples: VecDeque<f32>,
    /// Holding playback until enough has arrived to ride out jitter.
    buffering: bool,
    /// The turn is over; drop the stream once it has played out.
    ended: bool,
    /// How loud its voice plays: 1.0 as it comes.
    gain: f32,
    /// Samples the speakers took while sound of it waited to begin: how
    /// long it has waited, by the speakers' own clock.
    waited: usize,
    source: VoiceSource,
}

enum VoiceSource {
    Live(Arrival),
    /// Output samples submitted after resampling and any speed change.
    Replay {
        submitted: usize,
    },
}

/// How a voice's sound has been arriving.
#[derive(Default)]
struct Arrival {
    /// How unevenly this turn has been arriving, in samples: how much later
    /// than the earliest a piece is expected to come.
    spread: f32,
    /// When its first piece came.
    first: Option<std::time::Instant>,
    /// Samples that have come.
    media: usize,
    /// The earliest a piece has come, against when the first did and how
    /// much sound came before it, in samples: what later pieces are late
    /// against.
    earliest: f64,
    /// Its longest piece, in samples: a packet's worth.
    piece: usize,
    /// How loud it gets: a peak that falls slowly.
    loud: f32,
    /// Quiet slices in a row up to now.
    pause: usize,
}

impl Arrival {
    /// How much of a voice is kept waiting when its next piece is due,
    /// in samples: what the device takes at once, and how much later
    /// than expected a piece may come, with a little over.
    fn margin(&self, block: usize, ms: usize) -> usize {
        (block + ms * SAFETY_MS + (self.spread * 1.25) as usize)
            .clamp(ms * LEAST_MARGIN_MS, ms * MOST_MARGIN_MS)
    }
}

#[derive(Default)]
struct Playout {
    /// Incoming turns by stream id. Several can play at once (a channel and
    /// a contact talking together); they are mixed.
    voices: HashMap<u32, VoiceStream>,
    /// Samples the device has asked for since its last buffer ended, and
    /// the most it lately asked for in one buffer.
    asked: usize,
    block: usize,
    /// Samples a millisecond, at the speakers' rate.
    per_ms: usize,
    tones: VecDeque<f32>,
    /// While you talk, what every voice is multiplied by, so speakers do
    /// not carry them into your microphone; `None` when you are not.
    ducked: Option<f32>,
    /// Half duplex, while you talk: no sound but your own turn's.
    hushed: bool,
    /// Only a mixer paired with an input supplies an echo reference.
    reference: Option<Arc<EchoReference>>,
    /// Actual device rate. 44.1 kHz cannot be represented in whole samples per ms.
    rate: u32,
    /// What was played this buffer, for echo cancellation.
    played: Vec<f32>,
    /// How much the output volume takes off, 0 (at full volume) to 1:
    /// read once a buffer.
    output_cut: f32,
}

impl Playout {
    fn new(rate: u32) -> Self {
        let per_ms = (rate / 1000).max(1) as usize;
        Playout {
            rate,
            per_ms,
            output_cut: 1.0 - crate::audio_settings::output_gain(),
            ..Default::default()
        }
    }

    /// Sound of a voice arrived at `now`. How late it is against the
    /// voice's earlier pieces is measured, for [`Arrival::margin`]; and
    /// when more of the voice waits than the margin, as after the start
    /// of a talk, whose first sound waited for the floor, its pauses
    /// are shortened until no more does.
    fn push(&mut self, stream: u32, samples: &[f32], now: std::time::Instant) {
        if samples.is_empty() {
            return;
        }
        let per_ms = self.per_ms.max(1);
        let rate = (per_ms * 1000) as f64;
        let Some(v) = self.voices.get_mut(&stream) else {
            return;
        };
        let a = match &mut v.source {
            VoiceSource::Replay { submitted } => {
                // The replay scheduler limits this queue. Keep every sample, including
                // quiet speech in the lookahead, and never measure it as network jitter.
                *submitted += samples.len();
                v.samples.extend(samples.iter().map(|s| s * v.gain));
                return;
            }
            VoiceSource::Live(a) => a,
        };
        let margin = a.margin(self.block, per_ms);
        let first = *a.first.get_or_insert(now);
        let begun = a.media > 0;
        // A turn may play out before its end signal arrives. Only more
        // sound on this same turn confirms a gap. Raise the wait before
        // playback resumes, without penalizing the next talker for a
        // clean finish. Initial buffering already holds the first piece.
        if begun && v.buffering && v.samples.is_empty() && !v.ended {
            a.spread = (a.spread * 1.5)
                .max((per_ms * DRY_MS) as f32)
                .min((per_ms * MOST_MARGIN_MS) as f32);
        }
        a.media += samples.len();
        a.piece = a.piece.max(samples.len());
        // When its last sample came, against when it was said.
        let late = now.duration_since(first).as_secs_f64() * rate - a.media as f64;
        let seconds = samples.len() as f64 / rate;
        a.earliest = if begun {
            late.min(a.earliest + seconds * DRIFT_MS_PER_S * per_ms as f64)
        } else {
            late
        };
        // Later than any wait covers is a break in the talk, not an
        // uneven connection: the talker stopped sending for a while,
        // or sound was lost for that long. It makes no voice wait, and
        // the voice is measured afresh from here. Counted as
        // unevenness, one packet sent 14 seconds after another would
        // make this voice wait the longest there is,
        // for minutes.
        let most = (per_ms * MOST_MARGIN_MS) as f32;
        let mut behind = (late - a.earliest) as f32;
        if behind > most {
            a.earliest = late;
            behind = 0.0;
        }
        a.spread *= 0.5f32.powf(seconds as f32 / SPREAD_HALVES_S);
        if behind > a.spread {
            a.spread += (behind - a.spread) * SPREAD_RISE;
        }
        a.spread = a.spread.min(most);
        // How much more waits than needs to: known only while it plays.
        // Echo is a recording. Keep its quiet syllables and pauses even
        // when packets arrive together. It still needs the network jitter
        // margin and the bounded queue, unlike a locally scheduled replay.
        let mut over = if v.buffering || stream & hermod_proto::ECHO_STREAM != 0 {
            0
        } else {
            v.samples.len().saturating_sub(margin)
        };
        let gain = v.gain;
        let slice = per_ms * SLICE_MS;
        let forget = 0.5f32.powf(slice as f32 / rate as f32 / LOUD_HALVES_S);
        for part in samples.chunks(slice) {
            let loud = (part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32).sqrt();
            a.loud = (a.loud * forget).max(loud);
            a.pause = match loud < (a.loud * PAUSE_OF_LOUD).max(SILENT) {
                true => a.pause + 1,
                false => 0,
            };
            if a.pause > PAUSE_KEPT && over >= part.len() {
                over -= part.len();
                continue;
            }
            v.samples.extend(part.iter().map(|s| s * gain));
        }
        // Cap at a few seconds so a stalled speaker cannot grow without bound.
        let cap = per_ms * 5000;
        let past = v.samples.len().saturating_sub(cap);
        v.samples.drain(..past);
    }

    /// Next output sample: tones plus every playing voice.
    fn next_sample(&mut self) -> f32 {
        let mut voices = 0.0;
        self.asked += 1;
        for v in self.voices.values_mut() {
            // A voice begins once its sound has waited for the margin:
            // its next piece is due one piece after the one that waits,
            // and by then the margin of it is left. Or at once, when a
            // piece and the margin wait already, as at the start of a
            // talk, whose first pieces come together.
            if v.buffering
                && let VoiceSource::Live(a) = &v.source
            {
                let margin = a.margin(self.block, self.per_ms);
                v.waited += usize::from(!v.samples.is_empty());
                if v.waited > margin || v.samples.len() >= a.piece + margin || v.ended {
                    v.buffering = false;
                    v.waited = 0;
                }
            }
            if !v.buffering {
                match v.samples.pop_front() {
                    Some(s) => voices += s,
                    // Wait for the next piece or the end signal.
                    None if !v.ended && matches!(v.source, VoiceSource::Live(_)) => {
                        v.buffering = true
                    }
                    None => {}
                }
            }
        }
        let sample = (self.tones.pop_front().unwrap_or(0.0) + voices * self.ducked.unwrap_or(1.0))
            * (1.0 - self.output_cut);
        if self
            .reference
            .as_ref()
            .is_some_and(|r| r.listeners.load(Ordering::Relaxed) > 0)
        {
            self.played.push(sample);
        }
        sample
    }

    /// Once a buffer: what was played goes to echo cancellation, and the
    /// output volume is read again.
    fn hand_over_played(&mut self) {
        // A changed output volume counts from the next buffer.
        self.output_cut = 1.0 - crate::audio_settings::output_gain();
        if self.played.is_empty() {
            return;
        }
        let Some(reference) = &self.reference else {
            return;
        };
        let mut far = reference.played.lock();
        if far.rate != self.rate {
            far.rate = self.rate;
            far.samples.clear();
        }
        far.samples.extend(self.played.drain(..));
        let most = self.rate as usize * FAR_END_MS / 1000;
        let over = far.samples.len().saturating_sub(most);
        far.samples.drain(..over);
    }

    /// Once a buffer: voices that are over go, and what was played goes
    /// to echo cancellation.
    fn drop_finished(&mut self) {
        self.hand_over_played();
        // What the device takes at once: one large buffer after a stall
        // is forgotten over the buffers that follow.
        let asked = std::mem::take(&mut self.asked);
        self.block = asked.max(self.block - self.block.div_ceil(64));
        self.voices
            .retain(|_, v| !(v.ended && v.samples.is_empty()));
    }

    /// Whether there is anything to play, or about to be.
    #[cfg(target_os = "android")]
    fn busy(&self) -> bool {
        !self.tones.is_empty() || !self.voices.is_empty()
    }

    /// Drops everything waiting, as when the speakers cannot play it.
    #[cfg(target_os = "android")]
    fn clear(&mut self) {
        self.tones.clear();
        self.voices.clear();
    }
}

/// Speaker output: a voice queue per incoming turn, plus tones mixed on top.
pub struct Playback {
    _running: Running,
    shared: Arc<Mutex<Playout>>,
    pub rate: u32,
    pub device_name: String,
}

impl Playback {
    #[cfg(target_os = "android")]
    pub fn start() -> anyhow::Result<Self> {
        let rate = SAMPLE_RATE;
        let shared = Arc::new(Mutex::new(Playout::new(rate)));
        let (worker, device_name) = aaudio::playback(shared.clone())?;
        Ok(Playback {
            _running: Running::AAudio(worker),
            shared,
            rate,
            device_name,
        })
    }

    #[cfg(not(target_os = "android"))]
    pub fn start() -> anyhow::Result<Self> {
        #[cfg(target_os = "linux")]
        if use_openal() {
            let rate = SAMPLE_RATE;
            let shared = Arc::new(Mutex::new(Playout::new(rate)));
            let wanted = crate::audio_settings::get().speakers;
            match openal::playback(shared.clone(), wanted) {
                Ok((worker, device_name)) => {
                    return Ok(Playback {
                        _running: Running::OpenAl(worker),
                        shared,
                        rate,
                        device_name,
                    });
                }
                Err(e) => tracing::info!("speakers through OpenAL: {e:#}; trying ALSA"),
            }
        }
        let host = cpal::default_host();
        let wanted = crate::audio_settings::get().speakers;
        let chosen = wanted.as_deref().and_then(|name| {
            let found = host
                .output_devices()
                .ok()?
                .find(|d| device_label(d) == name);
            if found.is_none() {
                tracing::info!("the chosen speakers are not here; using the default");
            }
            found
        });
        let device = chosen
            .or_else(|| host.default_output_device())
            .ok_or_else(|| anyhow!("no speakers found"))?;
        let device_name = device_label(&device);
        let supported = device
            .default_output_config()
            .context("reading speaker settings")?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let rate = config.sample_rate;
        let channels = config.channels as usize;

        let shared = Arc::new(Mutex::new(Playout::new(rate)));

        let stream = match format {
            SampleFormat::F32 => build_output::<f32>(&device, config, channels, &shared),
            SampleFormat::I16 => build_output::<i16>(&device, config, channels, &shared),
            SampleFormat::I32 => build_output::<i32>(&device, config, channels, &shared),
            SampleFormat::U16 => build_output::<u16>(&device, config, channels, &shared),
            other => return Err(anyhow!("speaker sample format {other} is not supported")),
        }?;
        stream.play().context("starting speakers")?;

        Ok(Playback {
            _running: Running::Cpal(stream),
            shared,
            rate,
            device_name,
        })
    }

    /// Speakers with no sound device, at `rate` Hz: whoever holds the
    /// [`Pull`] takes the sound as a device would, when it asks. For
    /// measuring how long a voice waits before it plays, and for tests,
    /// on a machine with no speakers or where nothing should sound.
    pub fn pulled(rate: u32) -> (Self, Pull) {
        let shared = Arc::new(Mutex::new(Playout::new(rate)));
        let pull = Pull(shared.clone());
        (
            Playback {
                _running: Running::Pulled,
                shared,
                rate,
                device_name: "no device".into(),
            },
            pull,
        )
    }

    /// A new incoming talk turn: start buffering it.
    pub fn voice_started(&self, stream: u32) {
        self.start_voice(stream, VoiceSource::Live(Arrival::default()));
    }

    fn start_voice(&self, stream: u32, source: VoiceSource) {
        let mut p = self.shared.lock();
        p.voices.insert(
            stream,
            VoiceStream {
                samples: VecDeque::new(),
                buffering: matches!(source, VoiceSource::Live(_)),
                ended: false,
                gain: 1.0,
                waited: 0,
                source,
            },
        );
    }

    pub fn push_voice(&self, stream: u32, samples: &[f32]) {
        self.shared
            .lock()
            .push(stream, samples, std::time::Instant::now());
    }

    /// How loud the turn's voice plays from now on; its tones stay as
    /// they are.
    pub fn set_gain(&self, stream: u32, gain: f32) {
        if let Some(v) = self.shared.lock().voices.get_mut(&stream) {
            v.gain = gain.max(0.0);
        }
    }

    /// While you talk, every voice plays at `gain`; `None` when you stop.
    /// A gain of 0 drops what they say meanwhile.
    pub fn duck(&self, gain: Option<f32>) {
        self.shared.lock().ducked = gain.map(|g| g.clamp(0.0, 1.0));
    }

    /// The incoming talk turn ended: play what is left, then the end tone.
    pub fn voice_ended(&self, stream: u32) {
        told(Tone::IncomingEnd);
        let settings = crate::audio_settings::get();
        let tone = if settings.sound_on(Tone::IncomingEnd) {
            let gain = settings.sounds_gain();
            crate::sounds::samples(Tone::IncomingEnd, self.rate)
                .into_iter()
                .map(|s| s * gain)
                .collect()
        } else {
            Vec::new()
        };
        let mut p = self.shared.lock();
        if let Some(v) = p.voices.get_mut(&stream) {
            v.samples.extend(tone);
            v.ended = true;
        }
    }

    /// The incoming turn stops now: what is waiting of it is dropped,
    /// with no end tone.
    pub fn voice_cut(&self, stream: u32) {
        self.shared.lock().voices.remove(&stream);
    }

    /// Half duplex: while you talk (`on`), only your own turn's sounds
    /// play; any other sound waiting is dropped.
    pub fn hush(&self, on: bool) {
        let mut p = self.shared.lock();
        p.hushed = on;
        if on {
            p.tones.clear();
        }
    }

    /// Plays a tone right away, mixed over any voice; nothing if it is
    /// turned off, or if it is not your own turn's while hushed.
    pub fn tone(&self, tone: Tone) {
        told(tone);
        if self.shared.lock().hushed && !tone.own_turn() {
            return;
        }
        if crate::audio_settings::get().sound_on(tone) {
            self.play(crate::sounds::samples(tone, self.rate));
        }
    }

    /// Plays sound samples at the speakers' rate right away, mixed over
    /// any voice, as loud as the sounds volume says.
    fn play(&self, samples: Vec<f32>) {
        self.play_at(samples, crate::audio_settings::get().sounds_gain());
    }

    fn play_at(&self, samples: Vec<f32>, gain: f32) {
        let mut p = self.shared.lock();
        // A flood of turns starting cannot queue tones without end: past
        // a couple of seconds of them, more are skipped.
        if p.tones.len() < self.rate as usize * MAX_TONES_SECONDS {
            p.tones.extend(samples.into_iter().map(|s| s * gain));
        }
    }
}

/// What a stretcher has ready from what it was given.
fn stretched(stretch: &mut wsola::TimeStretch) -> Vec<f32> {
    let mut out = Vec::new();
    let mut buf = vec![0.0f32; stretch.min_output_buff_size() * 8];
    while let Ok(n) = stretch.pull(&mut buf) {
        out.extend_from_slice(&buf[..n]);
        if n < buf.len() {
            break;
        }
    }
    out
}

/// What a sound device does for [`Playback::pulled`]: takes the next
/// samples to play.
#[derive(Clone)]
pub struct Pull(Arc<Mutex<Playout>>);

/// One simulated speaker callback with a single incoming voice. Counts
/// are mono samples at the output rate. No sound or identity is returned.
#[derive(Clone, Copy, Debug)]
pub struct PlayoutTiming {
    /// When the decoder first supplied samples for this voice.
    pub decoded: std::time::Instant,
    /// Samples waiting before the callback, and the target at that time.
    pub queued: usize,
    pub margin: usize,
    /// The callback took some of the voice, including any leading silence.
    pub played: bool,
    /// Playback ran out before the end and had to buffer again.
    pub ran_dry: bool,
}

impl Pull {
    /// Fills `out` with the next samples, mono, as one callback of a
    /// sound device does: silence where nothing plays.
    pub fn fill(&self, out: &mut [f32]) {
        self.fill_measured(out);
    }

    /// Same callback for the delay fixture, observing the queue under
    /// the same lock as the pull. Real audio devices do no timing work.
    pub fn fill_measured(&self, out: &mut [f32]) -> Option<PlayoutTiming> {
        let mut p = self.0.lock();
        let before = p
            .voices
            .values()
            .next()
            .filter(|_| p.voices.len() == 1)
            .and_then(|v| {
                let VoiceSource::Live(a) = &v.source else {
                    return None;
                };
                Some((
                    a.first?,
                    v.samples.len(),
                    v.buffering,
                    a.margin(p.block, p.per_ms),
                ))
            });
        for sample in out.iter_mut() {
            *sample = p.next_sample().clamp(-1.0, 1.0);
        }
        let timing = before.map(|(decoded, queued, buffering, margin)| {
            let v = p
                .voices
                .values()
                .next()
                .expect("voices removed only after the callback");
            let played = v.samples.len() < queued;
            PlayoutTiming {
                decoded,
                queued,
                margin,
                played,
                ran_dry: v.buffering && (!buffering || played),
            }
        });
        p.drop_finished();
        timing
    }
}

/// The speakers as the engine sees them: decodes each incoming stream and
/// plays them mixed.
pub struct Speakers {
    playback: Playback,
    decoders: HashMap<u32, StreamDecoder>,
    /// Streams played faster, pitch kept (WSOLA).
    stretched: HashMap<u32, wsola::TimeStretch>,
}

impl Speakers {
    fn flush(&mut self, stream: u32) {
        if let Some(mut dec) = self.decoders.remove(&stream) {
            let pcm = dec.flush();
            if !pcm.is_empty() {
                self.play(stream, &pcm);
            }
        }
        if let Some(mut stretch) = self.stretched.remove(&stream) {
            stretch.set_draining();
            let out = stretched(&mut stretch);
            self.playback.push_voice(stream, &out);
        }
    }

    /// Plays a stream's decoded sound, stretched if it plays faster.
    fn play(&mut self, stream: u32, pcm: &[f32]) {
        match self.stretched.get_mut(&stream) {
            Some(stretch) => {
                stretch.push(pcm);
                let out = stretched(stretch);
                self.playback.push_voice(stream, &out);
            }
            None => self.playback.push_voice(stream, pcm),
        }
    }

    pub fn start() -> anyhow::Result<Self> {
        Ok(Speakers {
            playback: Playback::start()?,
            decoders: HashMap::new(),
            stretched: HashMap::new(),
        })
    }

    /// Speakers with no sound device ([`Playback::pulled`]).
    pub fn pulled(rate: u32) -> (Self, Pull) {
        let (playback, pull) = Playback::pulled(rate);
        (
            Speakers {
                playback,
                decoders: HashMap::new(),
                stretched: HashMap::new(),
            },
            pull,
        )
    }

    pub fn device_name(&self) -> &str {
        &self.playback.device_name
    }
}

impl crate::engine::Speaker for Speakers {
    fn set_echo_reference(&mut self, reference: Option<Arc<EchoReference>>) {
        let mut p = self.playback.shared.lock();
        p.played.clear();
        p.reference = reference;
    }

    fn voice_started(&mut self, stream: u32, codec: Codec) {
        self.decoders
            .insert(stream, StreamDecoder::new(self.playback.rate, codec));
        self.playback.voice_started(stream);
    }

    fn voice_frame(&mut self, stream: u32, seq: u32, payload: &[u8]) {
        if let Some(dec) = self.decoders.get_mut(&stream) {
            let pcm = dec.decode(seq, payload);
            self.play(stream, &pcm);
        }
    }

    fn voice_cut(&mut self, stream: u32) {
        self.decoders.remove(&stream);
        self.stretched.remove(&stream);
        self.playback.voice_cut(stream);
    }

    fn replay_started(&mut self, stream: u32, codec: Codec) {
        self.decoders
            .insert(stream, StreamDecoder::new(self.playback.rate, codec));
        self.playback
            .start_voice(stream, VoiceSource::Replay { submitted: 0 });
    }

    fn replay_progress(&self, stream: u32) -> crate::engine::ReplayProgress {
        use crate::engine::ReplayProgress;
        let p = self.playback.shared.lock();
        let Some(v) = p.voices.get(&stream) else {
            return ReplayProgress::Unavailable;
        };
        if v.ended {
            return ReplayProgress::Unavailable;
        }
        let VoiceSource::Replay { submitted } = v.source else {
            return ReplayProgress::Unavailable;
        };
        let queued = v.samples.len();
        let duration = |n: usize| Duration::from_secs_f64(n as f64 / f64::from(self.playback.rate));
        ReplayProgress::Buffered {
            played: duration(submitted - queued),
            queued: duration(queued),
        }
    }

    fn replay_flush(&mut self, stream: u32) {
        self.flush(stream);
    }

    fn voice_ended(&mut self, stream: u32) {
        self.flush(stream);
        self.playback.voice_ended(stream);
    }

    fn voice_speed(&mut self, stream: u32, speed: f32) {
        let made = std::num::NonZeroU32::new(self.playback.rate)
            .and_then(|rate| wsola::TimeStretch::new(rate, std::num::NonZeroU16::MIN).ok());
        if let Some(mut stretch) = made {
            stretch.set_tempo(speed);
            self.stretched.insert(stream, stretch);
        }
    }

    fn tone(&mut self, tone: Tone) {
        self.playback.tone(tone);
    }

    fn voice_gain(&mut self, stream: u32, gain: f32) {
        self.playback.set_gain(stream, gain);
    }

    fn duck(&mut self, gain: Option<f32>) {
        self.playback.duck(gain);
    }

    fn hush(&mut self, on: bool) {
        self.playback.hush(on);
    }
}

#[cfg(not(target_os = "android"))]
fn build_output<T>(
    device: &cpal::Device,
    config: StreamConfig,
    channels: usize,
    shared: &Arc<Mutex<Playout>>,
) -> anyhow::Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let shared = shared.clone();
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut p = shared.lock();
            for frame in data.chunks_mut(channels) {
                let s = p.next_sample();
                frame.fill(T::from_sample(s.clamp(-1.0, 1.0)));
            }
            p.drop_finished();
        },
        |err| {
            tracing::warn!("speaker error: {err}");
            gone(&err);
        },
        None,
    )?;
    Ok(stream)
}

/// The microphones there are, by the names [`crate::audio_settings`]
/// keeps.
#[cfg(target_os = "android")]
pub fn input_devices() -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "android"))]
pub fn input_devices() -> Vec<String> {
    #[cfg(target_os = "linux")]
    if use_openal() {
        return openal::devices(true);
    }
    cpal::default_host()
        .input_devices()
        .map(|all| all.map(|d| device_label(&d)).collect())
        .unwrap_or_default()
}

/// The speakers there are, by name.
#[cfg(target_os = "android")]
pub fn output_devices() -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "android"))]
pub fn output_devices() -> Vec<String> {
    #[cfg(target_os = "linux")]
    if use_openal() {
        return openal::devices(false);
    }
    cpal::default_host()
        .output_devices()
        .map(|all| all.map(|d| device_label(&d)).collect())
        .unwrap_or_default()
}

#[cfg(not(target_os = "android"))]
fn device_label(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "unknown device".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tone_is_listed_once_with_a_name_of_its_own() {
        let every = [
            Tone::Granted,
            Tone::OwnEnd,
            Tone::Busy,
            Tone::CutOff,
            Tone::TimeWarning,
            Tone::Deafened,
            Tone::Undeafened,
            Tone::ChannelChanged,
            Tone::IncomingStart,
            Tone::IncomingEnd,
            Tone::Connected,
            Tone::ConnectionLost,
            Tone::Reconnected,
            Tone::Disconnected,
            Tone::ContactOnline,
            Tone::ContactOffline,
            Tone::SomeoneJoined,
            Tone::SomeoneLeft,
            Tone::Invitation,
            Tone::JoinRequest,
            Tone::ContactRequest,
            Tone::KeysChanged,
            Tone::Message,
            Tone::Reply,
            Tone::Reaction,
            Tone::MessageSent,
            Tone::Nudge,
            Tone::Missed,
            Tone::Announcement,
        ];
        for tone in every {
            // Every one is here, or this does not build.
            match tone {
                Tone::IncomingStart
                | Tone::IncomingEnd
                | Tone::Granted
                | Tone::OwnEnd
                | Tone::Busy
                | Tone::Connected
                | Tone::ConnectionLost
                | Tone::Reconnected
                | Tone::Disconnected
                | Tone::ContactOnline
                | Tone::ContactOffline
                | Tone::SomeoneJoined
                | Tone::SomeoneLeft
                | Tone::JoinRequest
                | Tone::CutOff
                | Tone::TimeWarning
                | Tone::Invitation
                | Tone::ContactRequest
                | Tone::KeysChanged
                | Tone::Message
                | Tone::Reply
                | Tone::Reaction
                | Tone::MessageSent
                | Tone::Nudge
                | Tone::Missed
                | Tone::Announcement
                | Tone::Deafened
                | Tone::Undeafened
                | Tone::ChannelChanged => {}
            }
        }
        assert_eq!(Tone::ALL, every);
        let names: std::collections::HashSet<&str> = every.iter().map(|t| t.name()).collect();
        assert_eq!(names.len(), every.len(), "two tones share a name");
    }

    #[test]
    fn echo_keeps_quiet_endings_even_when_playback_is_ahead_and_still_has_a_limit() {
        let (mut p, start) = playout();
        let stream = hermod_proto::ECHO_STREAM | 1;
        let voice = p.voices.remove(&1).unwrap();
        p.voices.insert(stream, voice);
        for _ in 0..10 {
            p.push(stream, &[0.5; 20], start);
        }
        p.next_sample();
        assert_eq!(p.voices[&stream].samples.len(), 199);
        p.push(stream, &[0.02; 80], start + ms(5));
        let queue = &p.voices[&stream].samples;
        assert_eq!(queue.len(), 279);
        assert!(queue.iter().skip(199).all(|s| *s == 0.02));
        p.push(stream, &[0.5; 5000], start + ms(10));
        assert_eq!(p.voices[&stream].samples.len(), 5000);
    }

    #[test]
    fn opus_report_preserves_the_last_samples_at_every_opus_quality() {
        for quality in [
            Quality::VeryLow,
            Quality::Low,
            Quality::Medium,
            Quality::Standard,
            Quality::High,
            Quality::Uhq,
        ] {
            let codec = codec_of(quality);
            let mut enc = MicEncoder::with_quality(SAMPLE_RATE, quality, PacketLength::Ms10);
            let delay = match &mut enc.encoder {
                VoiceEncoder::Opus { encoder, .. } => encoder.get_look_ahead().unwrap(),
                VoiceEncoder::Codec2(_) => unreachable!(),
            };
            let count = enc.frame * 4;
            let input: Vec<_> = (0..count).map(voiced).collect();
            let mut packets = enc.encode(&input);
            packets.extend(enc.flush());
            let kept: Vec<_> = packets
                .iter()
                .map(|p| codec.kept_packet(p).to_vec())
                .collect();
            let bytes = crate::ogg_opus::file(&kept).unwrap();
            let mut reader = ogg::reading::PacketReader::new(std::io::Cursor::new(bytes));
            let head = reader.read_packet_expected().unwrap();
            let skip = u16::from_le_bytes([head.data[10], head.data[11]]);
            assert_eq!(u32::from(skip), delay);
            reader.read_packet_expected().unwrap(); // tags
            let mut end = 0;
            for expected in kept {
                let packet = reader.read_packet_expected().unwrap();
                assert_eq!(packet.data, expected);
                end = packet.absgp_page();
            }
            let duration = end - u64::from(skip);
            assert!(
                duration >= count as u64,
                "{quality:?} kept {duration} of {count}"
            );
            assert!(duration < (count + enc.frame) as u64);
        }
    }

    #[test]
    fn opus_turn_end_keeps_the_last_five_ms_with_minimal_padding() {
        for quality in [
            Quality::Standard,
            Quality::High,
            Quality::Uhq,
            Quality::Medium,
        ] {
            for length in PacketLength::ALL {
                let mut encoder = MicEncoder::with_quality(SAMPLE_RATE, quality, length);
                let frame = encoder.frame;
                let lookahead = match &mut encoder.encoder {
                    VoiceEncoder::Opus { encoder, .. } => {
                        encoder.get_look_ahead().unwrap() as usize
                    }
                    VoiceEncoder::Codec2(_) => unreachable!(),
                };
                assert!(lookahead > 0 && lookahead < frame);
                for left in [0, 1, lookahead - 1, lookahead, lookahead + 1] {
                    encoder.reset(quality, length);
                    assert!(encoder.flush().is_empty());
                    let count = frame * 8 - left;
                    let mut samples = vec![0.0; count];
                    for (i, s) in samples[count - 240..].iter_mut().enumerate() {
                        *s = (std::f32::consts::TAU * i as f32 / 48.0).sin() * 0.65;
                    }
                    let mut packets = encoder.encode(&samples);
                    packets.extend(encoder.flush());
                    assert!(encoder.flush().is_empty());
                    assert_eq!(
                        packets.len(),
                        (count + lookahead).div_ceil(frame),
                        "{quality:?}, {length:?}, {left} samples free"
                    );
                    let mut dec = StreamDecoder::new(SAMPLE_RATE, codec_of(quality));
                    let mut heard = Vec::new();
                    for (i, packet) in packets.iter().enumerate() {
                        assert_eq!(packet.len(), quality.packet_bytes(length) as usize);
                        heard.extend(dec.decode(i as u32, packet));
                    }
                    heard.extend(dec.flush());
                    let end = count + lookahead;
                    let energy = heard[end - 240..end].iter().map(|s| s * s).sum::<f32>();
                    assert!(energy > 1.0, "{quality:?}, {length:?}, {left}: {energy}");
                }
            }
        }
    }

    #[test]
    fn speaker_resampling_keeps_the_end_across_a_gap_and_an_early_packet() {
        // The same packets through the decoder and an independent, continuous
        // conversion. A gap must not reset the filter. The real end must drain it.
        let mut enc = new_opus_encoder(Quality::Standard, START_LOSS_PERCENT, PacketLength::Ms10);
        let packets: Vec<_> = (0..5)
            .map(|n| {
                let mut p = Vec::with_capacity(1275);
                let pcm: Vec<_> = (n * 960..(n + 1) * 960).map(voiced).collect();
                enc.encode_float_to_vec(&pcm, &mut p).unwrap();
                p
            })
            .collect();
        for rate in [44_100, 32_000, 11_025] {
            let mut direct = StreamDecoder::new(SAMPLE_RATE, Codec::Opus);
            let mut speaker = StreamDecoder::new(rate, Codec::Opus);
            let mut pcm = Vec::new();
            let mut actual = Vec::new();
            for (seq, packet) in [0, 2, 1, 2000, 2002].into_iter().zip(&packets) {
                pcm.extend(direct.decode(seq, packet));
                actual.extend(speaker.decode(seq, packet));
            }
            pcm.extend(direct.flush());
            actual.extend(speaker.flush());
            assert!(speaker.flush().is_empty());
            let mut reference = Resampler::new(SAMPLE_RATE, rate);
            let delay = rubato::Resampler::output_delay(reference.inner.as_ref().unwrap());
            let mut expected = Vec::new();
            reference.process(&pcm, &mut expected);
            reference.finish(&mut expected);
            assert_eq!(actual.len(), expected.len() - delay, "{rate} Hz");
            let error = actual
                .iter()
                .zip(&expected[delay..])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(error < 1e-5, "{rate} Hz, largest difference {error}");
        }
    }

    #[test]
    fn mic_encoder_makes_whole_constant_bitrate_frames() {
        for length in PacketLength::ALL {
            // 250 ms at 16 kHz: whole packets, and the last one padded.
            let mut encoder = MicEncoder::with_quality(16_000, Quality::Standard, length);
            let tone: Vec<f32> = (0..4000).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
            let mut frames = encoder.push(&tone);
            let rest = encoder.flush();
            assert!(!frames.is_empty(), "at least one whole frame");
            frames.extend(rest);
            // Constant bitrate: every frame the same size, so packet sizes
            // say nothing about the words.
            assert!(frames.windows(2).all(|w| w[0].len() == w[1].len()));
            let mut decoder = StreamDecoder::new(SAMPLE_RATE, Codec::Opus);
            let samples = SAMPLE_RATE as usize / 1000 * length.ms() as usize;
            for (seq, frame) in frames.iter().enumerate() {
                assert_eq!(decoder.decode(seq as u32, frame).len(), samples);
            }
            encoder.reset(Quality::Standard, length);
            assert!(encoder.flush().is_empty(), "a reset turn has nothing left");
        }
    }

    #[test]
    fn noise_suppression_takes_noise_out_and_keeps_every_sample() {
        use crate::audio_settings::NoiseSuppression;
        const N: usize = nnnoiseless::DenoiseState::FRAME_SIZE;
        // Steady noise: pink, like a fan or rushing air, a second of it,
        // from a fixed pseudo-random seed.
        let mut seed = 1u32;
        let (mut b0, mut b1, mut b2) = (0.0f32, 0.0f32, 0.0f32);
        let hiss: Vec<f32> = (0..SAMPLE_RATE as usize)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let white = (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                b0 = 0.99765 * b0 + white * 0.099_046;
                b1 = 0.963 * b1 + white * 0.296_516_4;
                b2 = 0.57 * b2 + white * 1.052_691_3;
                (b0 + b1 + b2 + white * 0.1848) * 0.01
            })
            .collect();
        let loudness = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32;
        let mut quietest = f32::MAX;
        for level in [
            NoiseSuppression::Low,
            NoiseSuppression::Medium,
            NoiseSuppression::High,
        ] {
            let mut d = Denoiser::new(level).unwrap();
            let mut out = Vec::new();
            // In odd-sized pieces, as a microphone gives them.
            for piece in hiss.chunks(333) {
                d.raw.extend_from_slice(piece);
                d.run(&mut out);
            }
            d.drain(&mut out);
            // Every sample out, plus the one frame it comes late by.
            assert_eq!(out.len(), hiss.len() + N, "{level:?}");
            let after = loudness(&out[SAMPLE_RATE as usize / 2..]);
            let before = loudness(&hiss[SAMPLE_RATE as usize / 2..]);
            eprintln!("LEVEL {level:?}: {after} of {before}");
            assert!(
                after <= quietest * 1.01,
                "{level:?} is no stronger than the one before"
            );
            quietest = after;
        }
        assert!(Denoiser::new(NoiseSuppression::Off).is_none());
        // Nothing in, nothing out.
        let mut d = Denoiser::new(NoiseSuppression::Medium).unwrap();
        let mut out = Vec::new();
        d.drain(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn windows_microphone_blocks_with_a_different_clock_still_reach_the_encoder() {
        let ms = Duration::from_millis;
        // A Windows input delivered regular 10 ms blocks about 19 days
        // behind the grant clock. Both clocks advanced at the same rate.
        // Exercise that offset as well as aligned, future and missing times.
        for (base, offset) in [
            (3_600_000, Some(0)),
            (3_600_000, Some(3_600_000)),
            (3_600_000, Some(7_200_000)),
            (3_600_000, None),
            (1_750_206_957, Some(90_000_000)),
        ] {
            let mut times = InputTimeline::default();
            let mut window = CaptureWindow::granted(ms(base + 15));
            let mut mic = MicEncoder::new(48_000);
            let mut packets = Vec::new();
            let mut heard = Vec::new();
            let mut finished = false;
            for block in 0..=12 {
                let now = ms(base + (block + 1) * 10);
                let capture = offset.map_or(Duration::ZERO, |start| ms(start + block * 10));
                let first = times.first(capture, now, ms(10), block != 0);
                if block == 0 {
                    continue; // the gate is still closed
                }
                if block == 11 {
                    window.release(ms(base + 115));
                }
                let data: Vec<_> = (0..480)
                    .map(|i| (block * 480 + i) as f32 / 8192.0)
                    .collect();
                let Some(first) = first else { continue };
                let (part, end) = window.samples(first, 48_000, &data);
                heard.extend_from_slice(part);
                packets.extend(mic.push(part));
                if end {
                    packets.extend(mic.flush());
                    finished = true;
                    break;
                }
            }
            assert_eq!(heard.len(), 4800, "clock {offset:?}");
            assert_eq!((heard[0], heard[4799]), (720.0 / 8192.0, 5519.0 / 8192.0));
            assert!(finished);
            assert!(packets.iter().any(|p| !p.is_empty()));
        }
    }

    #[test]
    fn a_device_clock_wrapping_mid_turn_cannot_silence_the_rest_of_the_turn() {
        let ms = Duration::from_millis;
        let mut times = InputTimeline::default();
        let span = ms(10);
        let start = ms(1_844_674_400);
        let mut window = CaptureWindow::granted(start + ms(10));
        window.release(start + ms(55));
        let mut kept = 0;
        let mut finished = false;
        for (n, stamp) in [184_467_405, 184_467_415, 184_467_425, 184_467_435, 4, 14]
            .into_iter()
            .enumerate()
        {
            let now = start + span * (n as u32 + 1);
            if let Some(first) = times.first(ms(stamp), now, span, n > 0) {
                let (part, end) = window.samples(first, 48000, &[0.2; 480]);
                kept += part.len();
                finished = end;
            }
        }
        assert_eq!(kept, 2160);
        assert!(finished);
    }

    #[test]
    fn phone_and_openal_use_the_oldest_queued_sample_when_timing_is_missing_or_implausible() {
        let ms = Duration::from_millis;
        let now = ms(1_750_000_000);
        let queued = queued_input(now, 1440);
        assert_eq!(queued, now - ms(30));
        let ns = |d: Duration| d.as_nanos() as u64;
        // The first sample of the callback is ten milliseconds after the stream origin.
        let first = |origin| phone_input(now, origin, 480, 1920, 480);
        assert_eq!(first(ns(now - ms(55))), now - ms(45));
        for origin in [0, ns(ms(90_000_000)), ns(now + ms(10))] {
            assert_eq!(first(origin), queued);
        }
        assert_eq!(phone_input(now, 0, 0, 0, 480), now - ms(10));
        // Waiting samples captured before permission must not be moved into the press.
        let grant = CaptureWindow::granted(now - ms(15));
        assert!(grant.samples(queued, 48000, &[0.4; 480]).0.is_empty());
    }

    #[test]
    fn a_stall_cannot_relabel_queued_microphone_input_as_a_new_press() {
        let ms = Duration::from_millis;
        let mut times = InputTimeline::default();
        let span = ms(10);
        // An ordinary clock and a single delayed callback.
        assert_eq!(times.first(ms(990), ms(1000), span, false), Some(ms(990)));
        assert_eq!(times.first(ms(1000), ms(1080), span, true), Some(ms(1000)));
        assert_eq!(times.first(ms(1010), ms(1310), span, true), None);
        // The clock has a fixed offset. Delivery is late and bunched up.
        assert_eq!(times.first(ms(10), ms(2010), span, false), Some(ms(2000)));
        assert_eq!(times.first(ms(20), ms(2090), span, true), Some(ms(2010)));
        assert_eq!(times.first(ms(30), ms(2090), span, true), Some(ms(2020)));
        // Without timestamps, a stall or rapid backlog cannot date a block.
        times.first(ms(0), ms(3000), span, false);
        assert_eq!(times.first(ms(0), ms(3100), span, true), None);
        assert_eq!(times.first(ms(0), ms(3101), span, true), None);
        assert_eq!(times.first(ms(0), ms(3111), span, true), Some(ms(3101)));
    }

    #[test]
    fn a_delayed_block_is_split_at_both_edges_by_sample_time() {
        let ms = Duration::from_millis;
        let mut window = CaptureWindow::granted(ms(12));
        let samples: Vec<_> = (0..10).map(|i| i as f32).collect();
        assert_eq!(
            window.samples(ms(0), 1000, &samples),
            (&samples[0..0], false)
        );
        assert_eq!(
            window.samples(ms(10), 1000, &samples),
            (&samples[2..], false)
        );
        window.release(Duration::from_micros(23_500));
        assert_eq!(
            window.samples(ms(20), 1000, &samples),
            (&samples[..4], true)
        );
        assert_eq!(
            window.samples(ms(30), 1000, &samples),
            (&samples[..0], true)
        );
        let mut next = CaptureWindow::granted(ms(25));
        next.release(ms(28));
        assert_eq!(next.samples(ms(20), 1000, &samples), (&samples[5..8], true));
    }

    #[test]
    fn a_released_microphone_drains_one_tail_and_a_canceled_one_sends_nothing() {
        let (sender, rx) = std_mpsc::channel();
        let (packets, mut out) = tokio::sync::mpsc::unbounded_channel();
        let gate = Arc::new(TurnGate::default());
        let ms = Duration::from_millis;
        let start = |id, t| {
            sender
                .send(Chunk::Reset(
                    id,
                    ms(t),
                    Quality::Standard,
                    PacketLength::Ms10,
                ))
                .unwrap()
        };
        let deliver = |id, t| {
            sender
                .send(Chunk::Samples(id, ms(t), vec![0.25; 480].into()))
                .unwrap()
        };
        let up = |id, t| {
            sender
                .send(Chunk::Released(
                    id,
                    ms(t),
                    Instant::now() + MAX_CAPTURE_DRAIN,
                    gate.clone(),
                ))
                .unwrap()
        };
        start(1, 12);
        deliver(1, 10); // eight milliseconds, still short of a packet
        sender.send(Chunk::Discard(1)).unwrap();
        deliver(1, 20);
        start(2, 25);
        deliver(2, 20);
        up(2, 42);
        deliver(2, 30);
        deliver(2, 40); // just two milliseconds belong
        deliver(2, 50);
        sender.send(Chunk::Flush(2)).unwrap(); // no second flush
        start(3, 45);
        deliver(2, 40); // the previous callback cannot follow the new grant
        up(3, 52);
        deliver(3, 40);
        deliver(3, 50);
        start(4, 80);
        deliver(4, 80);
        sender
            .send(Chunk::Released(4, ms(110), Instant::now(), gate))
            .unwrap();
        drop(sender);
        encoder_thread(SAMPLE_RATE, rx, packets, CaptureLinks::default());
        let mut sent = Vec::new();
        while let Ok((tag, p)) = out.try_recv() {
            sent.push((tag, p.is_empty()));
        }
        // At 10 ms per packet the 17, 7 and 10 ms turns each need
        // one more packet to carry the final 6.5 ms of Opus delay.
        assert_eq!(
            sent,
            [
                (2, false),
                (2, false),
                (2, false),
                (2, true),
                (3, false),
                (3, false),
                (3, true),
                (4, false),
                (4, false),
                (4, true)
            ]
        );
    }

    #[test]
    fn an_input_lost_while_waiting_or_live_never_switches_mid_turn() {
        for waiting in [false, true] {
            let gate = TurnGate::default();
            gate.prepare(true);
            if !waiting {
                gate.open(1);
                gate.prepare(false);
            }
            let mut lost = gate.lost_press();
            assert!(!gate.may_open(&mut lost));
            if waiting {
                gate.open(1);
                gate.prepare(false);
            }
            assert!(!gate.may_open(&mut lost));
            gate.close(1);
            // The input thread never observed the idle interval.
            gate.prepare(true);
            assert!(gate.may_open(&mut lost));
            gate.open(2);
            assert!(gate.may_open(&mut lost));
        }
    }

    #[test]
    fn a_late_end_never_stops_the_next_turn() {
        let gate = TurnGate::default();
        let first = capture_tag();
        gate.open(first);
        // An older release cannot close a new grant.
        let ending = gate.current();
        let second = capture_tag();
        gate.open(second);
        assert!(!gate.close(ending), "the first turn's end came late");
        assert!(gate.is_open());
        assert!(gate.close(second));
        assert!(!gate.is_open());
    }

    #[test]
    fn turns_from_many_threads_end_up_with_the_last() {
        let gate = Arc::new(TurnGate::default());
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let gate = gate.clone();
                std::thread::spawn(move || {
                    for _ in 0..10_000 {
                        let turn = capture_tag();
                        gate.open(turn);
                        gate.close(turn.saturating_sub(1));
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let last = capture_tag();
        gate.open(last);
        // Stale ends from every thread lose to the newest turn.
        for stale in 1..last {
            assert!(!gate.close(stale));
        }
        assert_eq!(gate.current(), last);
    }

    #[test]
    fn the_encoder_ignores_an_old_turns_end() {
        let (chunks, rx) = std_mpsc::channel();
        let (packets, mut out) = tokio::sync::mpsc::unbounded_channel();
        let encoder = std::thread::spawn(move || {
            encoder_thread(SAMPLE_RATE, rx, packets, CaptureLinks::default())
        });
        let short = PacketLength::Ms10;
        chunks
            .send(Chunk::Reset(1, Duration::ZERO, Quality::Standard, short))
            .unwrap();
        chunks
            .send(Chunk::Reset(2, Duration::ZERO, Quality::Standard, short))
            .unwrap();
        chunks
            .send(Chunk::Samples(
                2,
                Duration::ZERO,
                vec![0.1; FRAME_SAMPLES].into(),
            ))
            .unwrap();
        // Turn 1's end, arriving after turn 2 began: no end marker.
        chunks.send(Chunk::Flush(1)).unwrap();
        chunks.send(Chunk::Flush(2)).unwrap();
        drop(chunks);
        encoder.join().unwrap();
        let mut got = Vec::new();
        while let Ok((tag, p)) = out.try_recv() {
            assert_eq!(tag, if got.is_empty() { 1 } else { 2 });
            got.push(p.is_empty());
        }
        // Turn 1, not flushed, is marked over as turn 2 starts, so
        // nothing of it passes for turn 2's; then turn 2's frame and end.
        // (How many frames depends on what the chain holds back.)
        let ends: Vec<usize> = (0..got.len()).filter(|&i| got[i]).collect();
        assert_eq!(ends, [0, got.len() - 1], "{got:?}");
        assert!(got.len() >= 3, "{got:?}");
    }

    #[test]
    fn same_rate_passes_through() {
        let mut r = Resampler::new(48_000, 48_000);
        let mut out = Vec::new();
        r.process(&[0.1, 0.2, 0.3], &mut out);
        assert_eq!(out, [0.1, 0.2, 0.3]);
    }

    #[test]
    fn streaming_resampling_drains_fractional_blocks_at_both_ends() {
        for (from, to) in [
            (48_000, 11_025),
            (11_025, 48_000),
            (48_000, 22_050),
            (22_050, 48_000),
            (44_100, 48_000),
            (48_000, 44_100),
            (8_000, 44_100),
        ] {
            let mut r = Resampler::new(from, to);
            let delay = rubato::Resampler::output_delay(r.inner.as_ref().unwrap());
            let block = (from / 100) as usize;
            for count in [block, block * 3 + 1, block * 5 - 1, block * 8] {
                let mut output = Vec::new();
                for chunk in vec![0.25; count].chunks(107) {
                    r.process(chunk, &mut output);
                }
                r.finish(&mut output);
                let expected = (count as f64 * f64::from(to) / f64::from(from)).round() as usize;
                assert_eq!(output.len(), expected + delay, "{count} at {from} to {to}");
                // Check the entire waveform against playing on into silence.
                // Upsampling interpolates the edge into that silence, so the
                // last output samples need not have the input amplitude.
                let mut continuous = Resampler::new(from, to);
                let mut padded = vec![0.25; count];
                padded.resize(count + 4 * block, 0.0);
                let mut reference = Vec::new();
                continuous.process(&padded, &mut reference);
                assert_eq!(
                    output,
                    reference[..expected + delay],
                    "{count} at {from} to {to}"
                );
                assert!(output[delay + expected - (to / 1000) as usize] > 0.15);
                let mut again = Vec::new();
                r.finish(&mut again);
                assert!(again.is_empty());
            }
        }
    }

    #[test]
    fn resampled_length_tracks_ratio() {
        for (from, to) in [
            (44_100, 48_000),
            (48_000, 44_100),
            (16_000, 48_000),
            (48_000, 24_000),
        ] {
            let mut r = Resampler::new(from, to);
            let mut out = Vec::new();
            let block = vec![0.5f32; 441];
            let blocks = 200;
            for _ in 0..blocks {
                r.process(&block, &mut out);
            }
            let expected = (441 * blocks) as f64 * to as f64 / from as f64;
            // Up to a chunk is held back, and the filter delays a little.
            let slack = f64::from(to) / 25.0;
            assert!(
                (out.len() as f64 - expected).abs() <= slack,
                "{from}->{to}: got {} want about {expected}",
                out.len()
            );
            // A constant signal stays constant once the filter has settled.
            let settled = &out[out.len() / 2..];
            assert!(
                settled.iter().all(|&s| (s - 0.5).abs() < 1e-3),
                "{from}->{to}"
            );
        }
    }

    #[test]
    fn a_whole_clip_keeps_its_length() {
        for (from, to) in [(44_100, 48_000), (48_000, 22_050)] {
            let clip = vec![0.25f32; from as usize / 2];
            let out = resample_all(from, to, &clip);
            let expected = to as usize / 2;
            assert!(
                out.len().abs_diff(expected) <= 2,
                "{} vs {expected}",
                out.len()
            );
        }
    }

    /// The copy of the packet before is sized from the loss measured,
    /// a little above it, never below what listeners' own links may
    /// lose nor so high that the voice suffers.
    #[test]
    fn the_copy_is_sized_from_the_loss_measured() {
        assert_eq!(loss_to_prepare_for(0.0), LEAST_LOSS_PERCENT);
        assert_eq!(loss_to_prepare_for(0.02), LEAST_LOSS_PERCENT);
        assert_eq!(loss_to_prepare_for(0.06), 9);
        assert_eq!(loss_to_prepare_for(0.10), 15);
        assert_eq!(loss_to_prepare_for(0.5), MOST_LOSS_PERCENT);
        assert_eq!(loss_to_prepare_for(1.0), MOST_LOSS_PERCENT);
        assert_eq!(loss_to_prepare_for(f64::NAN), START_LOSS_PERCENT);
    }

    fn opus_loss(enc: &mut MicEncoder) -> Option<u8> {
        match &mut enc.encoder {
            VoiceEncoder::Opus { encoder, .. } => Some(encoder.get_packet_loss().unwrap()),
            VoiceEncoder::Codec2(_) => None,
        }
    }

    /// A turn that is on takes the new loss from its next packet, and
    /// the turns after start with it, at another quality too.
    #[test]
    fn the_loss_told_holds_in_this_turn_and_the_next() {
        let mut enc = MicEncoder::with_quality(SAMPLE_RATE, Quality::High, PacketLength::Ms10);
        assert_eq!(opus_loss(&mut enc), Some(START_LOSS_PERCENT));
        enc.set_expected_loss(6);
        assert_eq!(opus_loss(&mut enc), Some(6));
        assert_eq!(enc.expected_loss(), 6);
        enc.reset(Quality::Standard, PacketLength::Ms20);
        assert_eq!(opus_loss(&mut enc), Some(6));
        // Below standard each packet carries the whole one before, and
        // Codec2 has no copy: the loss is kept for a later turn.
        enc.reset(Quality::Medium, PacketLength::Ms10);
        enc.set_expected_loss(20);
        enc.reset(Quality::Minimal, PacketLength::Ms10);
        assert_eq!(opus_loss(&mut enc), None);
        enc.reset(Quality::High, PacketLength::Ms10);
        assert_eq!(opus_loss(&mut enc), Some(20));
    }

    #[test]
    fn opus_roundtrip_keeps_a_tone() {
        let mut enc = new_opus_encoder(Quality::Standard, START_LOSS_PERCENT, PacketLength::Ms10);
        let mut dec = StreamDecoder::new(48_000, Codec::Opus);
        let tone: Vec<f32> = (0..FRAME_SAMPLES * 10)
            .map(|i| (i as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.5)
            .collect();
        let mut decoded = Vec::new();
        for (seq, frame) in tone.chunks(FRAME_SAMPLES).enumerate() {
            let mut packet = Vec::with_capacity(1275);
            enc.encode_float_to_vec(frame, &mut packet).unwrap();
            // Constant bitrate: 36 kbit/s over 10 ms is 45 bytes.
            assert_eq!(packet.len(), 45);
            decoded.extend(dec.decode(seq as u32, &packet));
        }
        assert_eq!(decoded.len(), tone.len());
        let energy: f32 = decoded[FRAME_SAMPLES * 5..]
            .iter()
            .map(|s| s * s)
            .sum::<f32>();
        assert!(energy > 100.0, "decoded audio is too quiet: {energy}");
    }

    #[test]
    fn lost_frames_are_concealed() {
        let mut enc = new_opus_encoder(Quality::Standard, START_LOSS_PERCENT, PacketLength::Ms10);
        let mut dec = StreamDecoder::new(48_000, Codec::Opus);
        let silence = vec![0.0f32; FRAME_SAMPLES];
        let mut packet = Vec::with_capacity(1275);
        enc.encode_float_to_vec(&silence, &mut packet).unwrap();
        assert_eq!(dec.decode(0, &packet).len(), FRAME_SAMPLES);
        // Frames 1 and 2 never arrived.
        assert_eq!(dec.decode_now(3, &packet).len(), FRAME_SAMPLES * 3);
        // A late duplicate is ignored.
        assert!(dec.decode(2, &packet).is_empty());
    }

    #[test]
    fn packets_out_of_order_are_put_back_in_order_and_lost_ones_filled() {
        // In packets of any length a missing one is waited for as
        // long, 40 ms: one packet of 40 ms, two of 20, or four of 10.
        for length in PacketLength::ALL {
            let samples = SAMPLE_RATE as usize / 1000 * length.ms() as usize;
            let hold = StreamDecoder::REORDER_HOLD_MS / length.ms() as usize;
            let mut enc =
                new_opus_encoder(Quality::Standard, START_LOSS_PERCENT, PacketLength::Ms10);
            let tone: Vec<f32> = (0..samples * 14)
                .map(|i| (i as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.5)
                .collect();
            let packets: Vec<Vec<u8>> = tone
                .chunks(samples)
                .map(|f| {
                    let mut p = Vec::with_capacity(1275);
                    enc.encode_float_to_vec(f, &mut p).unwrap();
                    p
                })
                .collect();
            let mut dec = StreamDecoder::new(48_000, Codec::Opus);
            let mut heard = 0;
            let mut take = |dec: &mut StreamDecoder, seq: usize| {
                heard += dec.decode(seq as u32, &packets[seq]).len();
                heard
            };
            assert_eq!(take(&mut dec, 0), samples);
            // 2 before 1: held, then both, in order, none lost.
            assert_eq!(take(&mut dec, 2), samples);
            assert_eq!(take(&mut dec, 1), samples * 3);
            // 4 never comes: those after it are held for it, 40 ms of
            // them, then the next gives up on it.
            take(&mut dec, 3);
            for seq in 5..5 + hold {
                assert_eq!(take(&mut dec, seq), samples * 4, "{length:?} {seq}");
            }
            let all = samples * (6 + hold);
            assert_eq!(take(&mut dec, 5 + hold), all, "{length:?}");
            // 4 late, after all: too late, dropped.
            assert_eq!(take(&mut dec, 4), all);
            // The turn ends with packets held for the one before them,
            // two where two are within the wait: played as it ends.
            let held = hold.min(2);
            for seq in 7 + hold..7 + hold + held {
                take(&mut dec, seq);
            }
            assert_eq!(heard, all);
            assert_eq!(dec.flush().len(), samples * (held + 1));
        }
    }

    #[test]
    fn a_turn_carries_on_after_a_long_gap() {
        let mut enc = new_opus_encoder(Quality::Standard, START_LOSS_PERCENT, PacketLength::Ms10);
        let mut dec = StreamDecoder::new(48_000, Codec::Opus);
        let mut packet = Vec::with_capacity(1275);
        enc.encode_float_to_vec(&vec![0.0f32; FRAME_SAMPLES], &mut packet)
            .unwrap();
        assert_eq!(dec.decode(0, &packet).len(), FRAME_SAMPLES);
        // Twelve seconds with nothing: the rest still plays, unfilled.
        assert_eq!(dec.decode(1200, &packet).len(), FRAME_SAMPLES);
        assert_eq!(dec.decode(1201, &packet).len(), FRAME_SAMPLES);
        assert!(dec.decode(600, &packet).is_empty());
    }

    #[test]
    fn replay_keeps_quiet_speech_at_both_speaker_rates() {
        use crate::engine::Speaker;
        for rate in [48_000, 44_100] {
            let (mut speakers, pull) = Speakers::pulled(rate);
            speakers.replay_started(1, Codec::Opus);
            let per_tick = rate as usize / 100;
            let mut actual = vec![0.0; rate as usize];
            let mut expected = vec![0.6; rate as usize];
            expected[40 * per_tick..60 * per_tick].fill(0.045);
            // Feed 20 ms pieces with the same 300 ms lead as the engine.
            let mut pushed = 0;
            let start = Instant::now();
            for (tick, out) in actual.chunks_mut(per_tick).enumerate() {
                while pushed < expected.len() && pushed <= (tick + 30) * per_tick {
                    let end = pushed + 2 * per_tick;
                    speakers.playback.shared.lock().push(
                        1,
                        &expected[pushed..end],
                        start + ms(tick as u64 * 10),
                    );
                    pushed = end;
                }
                // Keep the user's volume setting out of this sample comparison.
                speakers.playback.shared.lock().output_cut = 0.0;
                pull.fill(out);
            }
            assert_eq!(
                actual.iter().zip(&expected).filter(|(a, b)| a != b).count(),
                0,
                "speaker rate {rate}"
            );
        }
    }

    #[test]
    fn streams_buffer_then_mix() {
        // A sample a millisecond: a piece is 3, and the margin 20.
        let mut p = Playout::new(1000);
        let voice = |samples: &[f32]| VoiceStream {
            samples: samples.iter().copied().collect(),
            buffering: true,
            ended: false,
            gain: 1.0,
            waited: 0,
            source: VoiceSource::Live(Arrival {
                piece: 3,
                ..Default::default()
            }),
        };
        p.voices.insert(1, voice(&[0.1; 22]));
        // A sample short of a piece and the margin: still buffering,
        // silent.
        assert_eq!(p.next_sample(), 0.0);
        p.voices.get_mut(&1).unwrap().samples.push_back(0.1);
        assert_eq!(p.next_sample(), 0.1);

        // A second stream that has ended plays at once, without waiting.
        p.voices.insert(
            2,
            VoiceStream {
                ended: true,
                ..voice(&[0.2])
            },
        );
        assert!((p.next_sample() - 0.3).abs() < 1e-6);
        p.drop_finished();
        assert!(!p.voices.contains_key(&2));
        assert!(p.voices.contains_key(&1), "stream 1 has not ended yet");
    }

    #[test]
    fn low_quality_sends_a_third_as_many_packets_each_the_same_size() {
        let tone: Vec<f32> = (0..SAMPLE_RATE as usize)
            .map(|i| (i as f32 * 0.05).sin() * 0.3)
            .collect();
        let (short, long) = (PacketLength::Ms10, PacketLength::Ms20);
        let normal = MicEncoder::with_quality(SAMPLE_RATE, Quality::Standard, long).push(&tone);
        let soonest = MicEncoder::with_quality(SAMPLE_RATE, Quality::Standard, short).push(&tone);
        // Low has one length, whatever is chosen for standard and high.
        let low = MicEncoder::with_quality(SAMPLE_RATE, Quality::Low, short).push(&tone);
        assert_eq!(normal.len(), 50);
        assert_eq!(soonest.len(), 100);
        assert_eq!(low.len(), 16, "60 ms packets: 16 whole ones in a second");
        let size = low[0].len();
        assert!(low.iter().all(|p| p.len() == size), "constant bitrate");
        // 12 kbit/s in 60 ms is 90 bytes, and each packet carries the
        // one before it too; 36 kbit/s in 20 ms is 90, and in 10 ms 45.
        assert_eq!(size, 180);
        assert_eq!(normal[0].len(), 90);
        assert!(soonest.iter().all(|p| p.len() == 45), "constant bitrate");
        assert_eq!(
            packet_duration(Codec::Opus, &soonest[0]),
            std::time::Duration::from_millis(10)
        );
        assert_eq!(
            packet_duration(Codec::OpusTwice, &low[0]),
            std::time::Duration::from_millis(60)
        );
        assert_eq!(
            packet_duration(Codec::Opus, &normal[0]),
            std::time::Duration::from_millis(20)
        );

        // They play at their length, and a lost one is filled in.
        let mut dec = StreamDecoder::new(SAMPLE_RATE, Codec::OpusTwice);
        let low_samples = SAMPLE_RATE as usize / 1000 * 60;
        assert_eq!(dec.decode(0, &low[0]).len(), low_samples);
        assert_eq!(dec.decode_now(2, &low[2]).len(), low_samples * 2);
    }

    #[test]
    fn each_quality_costs_what_its_choice_says() {
        // Measure the actual upstream header with the usual 44 bytes
        // of sealing (41 to 45). Add IPv4, UDP, QUIC's short header,
        // tag and the datagram frame.
        const NETWORK: usize = 20 + 8 + 11 + 16 + 3;
        let envelope = hermod_proto::AudioUp {
            stream: 1,
            seq: 0,
            payload: vec![0; 44],
        };
        let besides = envelope.encode().len() + NETWORK;
        let tone: Vec<f32> = (0..SAMPLE_RATE as usize * 3)
            .map(|i| (i as f32 / 48_000.0 * 300.0 * std::f32::consts::TAU).sin() * 0.4)
            .collect();
        let mut by_length = Vec::new();
        for length in PacketLength::ALL {
            let mut costs = Vec::new();
            for quality in Quality::ALL {
                let mut packets =
                    MicEncoder::with_quality(SAMPLE_RATE, quality, length).push(&tone);
                let voice = packets.pop().unwrap().len();
                assert!(
                    packets[1..].iter().all(|p| p.len() == voice),
                    "{quality:?}: constant"
                );
                let codec = codec_of(quality);
                let each = packet_duration(codec, &packets[1]).as_secs_f64();
                let kbits = ((voice + besides) * 8) as f64 / each / 1000.0;
                // The words give the cost in the shortest packets, and
                // for Standard, High and UHQ in the longer ones too.
                let said = match quality.packet_ms(length) {
                    ms if ms == quality.shortest_ms() => format!("about {} kbit/s", kbits.round()),
                    ms => format!("{} in {ms} ms packets", kbits.round()),
                };
                assert!(
                    crate::audio_settings::quality_words(quality).contains(&said),
                    "{quality:?}: {said}"
                );
                costs.push(kbits);
                // What goes to the server is what the protocol says this
                // quality sends, so a server whose highest quality this
                // is lets it all through: it allows a quarter as much
                // again.
                assert_eq!(voice as u32, quality.packet_bytes(length), "{quality:?}");
                assert_eq!((each * 1000.0).round() as u32, quality.packet_ms(length));
                let sound = voice as f64 / each;
                assert!(
                    sound <= f64::from(quality.sound_a_second()),
                    "{quality:?}: {sound}"
                );
            }
            // The Medium copy costs exactly as much as Standard at 40 ms.
            let (medium, standard) = (costs[4], costs[5]);
            assert_eq!(
                medium == standard,
                length == PacketLength::Ms40,
                "{costs:?}"
            );
            assert!(costs.is_sorted(), "{costs:?}");
            by_length.push(costs);
        }
        // What longer packets save is what their choice says: 20 ms
        // ones at Standard, High and UHQ, 40 ms ones at standard.
        let (standard, high, uhq) = (5, 6, 7);
        let words = crate::audio_settings::packet_words(PacketLength::Ms20);
        for quality in [standard, high, uhq] {
            let saved = (by_length[0][quality] - by_length[1][quality]).round();
            let said = format!("about {saved} kbit/s less");
            assert!(words.contains(&said), "{said}, not {words}");
        }
        let saved = (by_length[0][standard] - by_length[2][standard]).round();
        let said = format!("about {saved} kbit/s less at standard quality");
        let words = crate::audio_settings::packet_words(PacketLength::Ms40);
        assert!(words.contains(&said), "{said}, not {words}");
    }

    /// A voiced sound that does not stop: a low note and what rings
    /// above it, swelling. (A speech coder wavers on one pure tone,
    /// and noise suppression takes it for noise.)
    fn voiced(i: usize) -> f32 {
        use std::f32::consts::TAU;
        let t = i as f32 / SAMPLE_RATE as f32;
        let note: f32 = (1..=8)
            .map(|k| (t * 150.0 * k as f32 * TAU).sin() / k as f32)
            .sum();
        note * 0.2 * (0.7 + 0.3 * (t * 3.0 * TAU).sin())
    }

    /// A sound like a voice: two tones that swell, start and stop.
    fn voice_like(samples: usize) -> Vec<f32> {
        use std::f32::consts::TAU;
        (0..samples)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                if (t * 3.0).fract() < 0.6 {
                    ((t * 150.0 * TAU).sin() * 0.3 + (t * 1200.0 * TAU).sin() * 0.2)
                        * (t * 7.0).sin().abs()
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn what_is_said_does_not_change_a_packets_size() {
        // Three seconds each of silence, of noise, of a voice-like sound
        // that starts and stops, and of a sound too loud for the
        // microphone.
        let n = SAMPLE_RATE as usize * 3;
        let mut seed = 0x2545_f491_u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1_u32 << 24) as f32 * 2.0 - 1.0
        };
        let inputs: [(&str, Vec<f32>); 4] = [
            ("silence", vec![0.0; n]),
            ("noise", (0..n).map(|_| noise() * 0.5).collect()),
            ("a voice", voice_like(n)),
            (
                "too loud",
                (0..n)
                    .map(|i| if (i / 100) % 2 == 0 { 1.0 } else { -1.0 })
                    .collect(),
            ),
        ];
        for quality in Quality::ALL {
            for length in PacketLength::ALL {
                let sizes = |input: &[f32]| -> Vec<usize> {
                    let mut enc = MicEncoder::with_quality(SAMPLE_RATE, quality, length);
                    // As a microphone hands it over: in pieces of 7 ms.
                    let mut packets = Vec::new();
                    for piece in input.chunks(336) {
                        packets.extend(enc.push(piece));
                    }
                    packets.extend(enc.flush());
                    packets.iter().map(Vec::len).collect()
                };
                let silent = sizes(&inputs[0].1);
                assert!(
                    silent.len() >= 3000 / quality.packet_ms(length) as usize,
                    "{quality:?} {length:?}: silence is sent whole"
                );
                for (name, input) in &inputs[1..] {
                    assert_eq!(sizes(input), silent, "{quality:?} {length:?}: {name}");
                }
                // Opus: one size, the quality's and the length's.
                // (Codec2's first packet has no packet before it to
                // carry: half the size, whatever is said.)
                if codec_of(quality).codec2().is_none() {
                    let bytes = quality.packet_bytes(length) as usize;
                    assert!(
                        silent.iter().all(|s| *s == bytes),
                        "{quality:?} {length:?}: {silent:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_talk_changes_its_packet_length_from_one_packet_to_the_next() {
        use PacketLength::{Ms10, Ms20, Ms40};
        let loudness = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32;
        // (At high quality the 40 ms steps are 20 ms ones.)
        let steps = [Ms10, Ms20, Ms40, Ms10, Ms40, Ms20];
        for quality in [Quality::Standard, Quality::High, Quality::Uhq] {
            let mut enc = MicEncoder::with_quality(SAMPLE_RATE, quality, Ms10);
            let mut packets: Vec<Vec<u8>> = Vec::new();
            // The packet each step's first one is.
            let mut starts = Vec::new();
            let mut fed = 0;
            // Half a second at each length, handed over in pieces of
            // 7 ms, so every change comes with part of a packet waiting.
            for length in steps {
                enc.set_length(length);
                starts.push(packets.len());
                for _ in 0..72 {
                    let piece: Vec<f32> = (fed..fed + 336).map(voiced).collect();
                    fed += piece.len();
                    packets.extend(enc.push(&piece));
                }
            }
            packets.extend(enc.flush());

            // Every packet is as long as was chosen when it was made,
            // and the size that length gives. Nothing was left out and
            // nothing sent twice: together they are what was said.
            let samples = |p: &[u8]| {
                (packet_duration(Codec::Opus, p).as_micros() * u128::from(SAMPLE_RATE) / 1_000_000)
                    as usize
            };
            for (i, p) in packets.iter().enumerate() {
                let length = steps[starts.iter().rposition(|at| *at <= i).unwrap()];
                assert_eq!(
                    packet_duration(Codec::Opus, p).as_millis(),
                    u128::from(quality.packet_ms(length)),
                    "{quality:?}: packet {i}"
                );
                assert_eq!(p.len() as u32, quality.packet_bytes(length), "packet {i}");
            }
            let total: usize = packets.iter().map(|p| samples(p)).sum();
            // (The end is padded to whole packets, and by what the
            // chain holds back.)
            assert!(
                (fed..fed + 480 * 6).contains(&total),
                "{fed} fed, {total} sent"
            );

            // A listener hears all of it, with no gap where the length
            // changed, and was told nothing: each packet says its own
            // length.
            let mut dec = StreamDecoder::new(SAMPLE_RATE, Codec::Opus);
            let mut heard = Vec::new();
            for (seq, p) in packets.iter().enumerate() {
                heard.extend(dec.decode(seq as u32, p));
            }
            assert_eq!(heard.len(), total, "{quality:?}");
            // (The first half second is left out: the microphone's
            // own processing is still settling on the sound.)
            let whole = loudness(&heard[24_000..fed]);
            let said: Vec<f32> = (0..fed).map(voiced).collect();
            let said_whole = loudness(&said[24_000..]);
            for (n, block) in heard[24_000..fed].as_chunks::<4800>().0.iter().enumerate() {
                // As loud, against the rest, as what was said then.
                let then = loudness(&said[24_000 + n * 4800..][..4800]) / said_whole;
                let now = loudness(block) / whole;
                assert!(
                    now > then * 0.5 && now < then * 2.0,
                    "{quality:?}: {now} against {then}, {} ms in",
                    500 + n * 100
                );
            }

            // The first packet of each new length is lost. What stands
            // in for it is as long as the packet before it, and the
            // talk carries on: all told it is about as loud.
            let mut dec = StreamDecoder::new(SAMPLE_RATE, Codec::Opus);
            let mut heard = Vec::new();
            let mut expected = 0;
            for (seq, p) in packets.iter().enumerate() {
                if starts[1..].contains(&seq) {
                    expected += samples(&packets[seq - 1]);
                    continue;
                }
                expected += samples(p);
                heard.extend(dec.decode(seq as u32, p));
            }
            heard.extend(dec.flush());
            assert_eq!(heard.len(), expected, "{quality:?}");
            let lossy = loudness(&heard[24_000..expected.min(fed) - 4800]);
            assert!(
                lossy > whole * 0.8 && lossy < whole * 1.2,
                "{quality:?}: {lossy} after losses, {whole} without"
            );
        }
    }

    #[test]
    fn the_encoder_changes_a_talks_packets_and_not_another_talks() {
        let (chunks, rx) = std_mpsc::sync_channel(64);
        let (packets, mut out) = tokio::sync::mpsc::unbounded_channel();
        let encoder = std::thread::spawn(move || {
            encoder_thread(SAMPLE_RATE, rx, packets, CaptureLinks::default());
        });
        let half_second = || {
            Chunk::Samples(
                1,
                Duration::ZERO,
                vec![0.1; SAMPLE_RATE as usize / 2].into(),
            )
        };
        chunks
            .send(Chunk::Reset(
                1,
                Duration::ZERO,
                Quality::Standard,
                PacketLength::Ms10,
            ))
            .unwrap();
        chunks.send(half_second()).unwrap();
        // The talk before's change, come late: not this talk's.
        chunks.send(Chunk::Length(0, PacketLength::Ms20)).unwrap();
        chunks.send(half_second()).unwrap();
        chunks.send(Chunk::Length(1, PacketLength::Ms20)).unwrap();
        chunks.send(half_second()).unwrap();
        chunks.send(Chunk::Flush(1)).unwrap();
        // After the talk: nothing to change.
        chunks.send(Chunk::Length(1, PacketLength::Ms10)).unwrap();
        drop(chunks);
        encoder.join().unwrap();
        let mut lengths = Vec::new();
        while let Ok((tag, p)) = out.try_recv() {
            assert_eq!(tag, 1);
            if !p.is_empty() {
                lengths.push(packet_duration(Codec::Opus, &p).as_millis());
            }
        }
        // A second in 10 ms packets, then half a second in 20 ms ones.
        // (The last may be padding the chain held back.)
        assert!(lengths.len() >= 125, "{lengths:?}");
        assert!(lengths[..100].iter().all(|ms| *ms == 10), "{lengths:?}");
        assert!(lengths[100..].iter().all(|ms| *ms == 20), "{lengths:?}");
    }

    #[test]
    fn the_lowest_qualities_are_codec2_and_a_lost_packet_plays_from_the_next() {
        let tone: Vec<f32> = (0..SAMPLE_RATE as usize * 2).map(voiced).collect();
        for (quality, codec, shape, ms, count) in [
            (
                Quality::UltraLow,
                Codec::Codec2,
                Codec2Shape::ULTRA_LOW,
                120,
                16..=18,
            ),
            (
                Quality::Minimal,
                Codec::Codec2Minimal,
                Codec2Shape::MINIMAL,
                240,
                8..=10,
            ),
        ] {
            assert_eq!(codec_of(quality), codec);
            assert_eq!(quality.packet_ms(PacketLength::Ms10), ms);
            assert_eq!(
                quality.packet_bytes(PacketLength::Ms10) as usize,
                shape.bytes() * 2
            );
            let mut encoder = MicEncoder::with_quality(SAMPLE_RATE, quality, PacketLength::Ms10);
            let mut packets = encoder.push(&tone);
            packets.extend(encoder.flush());
            // The first has no packet before it, the rest carry the
            // one before too.
            assert!(count.contains(&packets.len()), "{} packets", packets.len());
            assert_eq!(packets[0].len(), shape.bytes());
            assert!(packets[1..].iter().all(|p| p.len() == shape.bytes() * 2));
            assert_eq!(packets[2][shape.bytes()..], packets[1][..shape.bytes()]);
            assert_eq!(
                packet_duration(codec, &packets[3]),
                std::time::Duration::from_millis(u64::from(ms))
            );

            // Decoded at Codec2's own rate, so no resampling, and packet
            // 5 lost is played from packet 6's copy.
            let samples = shape.samples();
            let loudness = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32;
            let mut whole = StreamDecoder::new(CODEC2_RATE, codec);
            let mut lossy = StreamDecoder::new(CODEC2_RATE, codec);
            let mut heard = Vec::new();
            for (seq, p) in packets.iter().enumerate().take(7) {
                heard.push(whole.decode(seq as u32, p));
                if seq != 5 {
                    let got = lossy.decode_now(seq as u32, p);
                    let want = if seq == 6 { samples * 2 } else { samples };
                    assert_eq!(got.len(), want);
                    if seq == 6 {
                        // About as loud as with nothing lost.
                        let (lost, whole) = (loudness(&got[..samples]), loudness(&heard[5]));
                        assert!(
                            lost > whole * 0.5 && lost < whole * 2.0,
                            "{quality:?}: {lost} for {whole}"
                        );
                    }
                }
            }
            assert!(loudness(&heard[4]) > 0.0003, "the sound comes through");
            // Something not a Codec2 packet is dropped.
            assert!(lossy.decode(7, &[1, 2, 3]).is_empty());
        }
    }

    #[test]
    fn below_standard_a_lost_packet_is_played_whole_from_the_next() {
        let voice = voice_like(3 * SAMPLE_RATE as usize);
        for quality in [Quality::VeryLow, Quality::Low, Quality::Medium] {
            assert_eq!(codec_of(quality), Codec::OpusTwice);
            let mut encoder = MicEncoder::with_quality(SAMPLE_RATE, quality, PacketLength::Ms10);
            let mut packets = encoder.push(&voice);
            packets.extend(encoder.flush());
            let bytes = quality.packet_bytes(PacketLength::Ms10) as usize;
            // Every packet is one size, the first too: it carries
            // itself twice. Each of the rest ends in the one before.
            assert!(packets.iter().all(|p| p.len() == bytes), "{quality:?}");
            assert_eq!(packets[0][..bytes / 2], packets[0][bytes / 2..]);
            for pair in packets.windows(2) {
                assert_eq!(pair[1][bytes / 2..], pair[0][..bytes / 2], "{quality:?}");
            }
            assert_eq!(
                packet_duration(Codec::OpusTwice, &packets[1]).as_millis(),
                u128::from(quality.packet_ms(PacketLength::Ms10))
            );
            // What the history keeps is the packet alone: plain Opus.
            assert_eq!(Codec::OpusTwice.kept(), Codec::Opus);
            assert_eq!(
                Codec::OpusTwice.kept_packet(&packets[3]),
                &packets[3][..bytes / 2]
            );

            // With every tenth packet lost, what is heard is sample
            // for sample what is heard with none lost: the decoder is
            // given the lost packet itself, from the next one's copy.
            let mut whole = StreamDecoder::new(SAMPLE_RATE, Codec::OpusTwice);
            let mut lossy = StreamDecoder::new(SAMPLE_RATE, Codec::OpusTwice);
            let (mut all, mut with_loss) = (Vec::new(), Vec::new());
            for (seq, p) in packets.iter().enumerate() {
                all.extend(whole.decode_now(seq as u32, p));
                if seq % 10 != 5 || seq + 1 == packets.len() {
                    with_loss.extend(lossy.decode_now(seq as u32, p));
                }
            }
            assert!(packets.len() > 40, "{quality:?}");
            assert_eq!(all.len(), with_loss.len(), "{quality:?}");
            assert!(
                all == with_loss,
                "{quality:?}: a lost packet is not heard whole"
            );
            // Two in a row lost: the second is rebuilt, the first is
            // smoothed over, and the length is kept.
            let mut two = StreamDecoder::new(SAMPLE_RATE, Codec::OpusTwice);
            let mut heard = 0;
            for (seq, p) in packets.iter().enumerate().take(12) {
                if seq != 5 && seq != 6 {
                    heard += two.decode_now(seq as u32, p).len();
                }
            }
            let each = packet_samples(quality, PacketLength::Ms10);
            assert_eq!(heard, each * 12, "{quality:?}");
            // An odd number of bytes is no such packet.
            assert!(two.decode_now(12, &packets[12][1..]).is_empty());
        }
    }

    #[test]
    fn each_canceller_receives_only_its_paired_mix_at_the_device_rate() {
        use crate::engine::Speaker;

        let (left, left_pull) = Speakers::pulled(48_000);
        let (right, right_pull) = Speakers::pulled(44_100);
        let mut left = Some(left);
        let mut right = Some(right);
        let a = Arc::<EchoReference>::default();
        let b = Arc::<EchoReference>::default();
        let mut first = Processor::with(Some(a.clone()), false).unwrap();
        left.set_echo_reference(Some(a.clone()));
        left_pull.fill(&mut [0.0; 480]);

        // Neither a different canceller nor the gain stage can clear a's queue.
        let mut second = Processor::with(Some(b.clone()), false).unwrap();
        let _gain = Processor::with(None, true).unwrap();
        right.set_echo_reference(Some(b.clone()));
        right_pull.fill(&mut [0.0; 441]);
        assert_eq!(a.played.lock().samples.len(), 480);
        assert_eq!(b.played.lock().samples.len(), 441);
        second.render();
        assert_eq!(second.far_rate, 44_100);
        assert!(second.far.is_empty(), "one whole 10 ms frame");
        assert_eq!(a.played.lock().samples.len(), 480);
        first.render();
        assert_eq!(first.far_rate, 48_000);
        assert!(a.played.lock().samples.is_empty());

        // Device replacement and disconnection do not leave the old route active.
        right.set_echo_reference(None);
        left.set_echo_reference(Some(b.clone()));
        left_pull.fill(&mut [0.0; 480]);
        right_pull.fill(&mut [0.0; 441]);
        assert!(a.played.lock().samples.is_empty());
        assert_eq!(b.played.lock().samples.len(), 480);
        second.render();
        assert_eq!(second.far_rate, 48_000);
        drop(second);
        left_pull.fill(&mut [0.0; 480]);
        assert!(b.played.lock().samples.is_empty());
    }

    #[test]
    fn an_unrelated_replay_cannot_suppress_the_quiet_microphone() {
        use crate::engine::Speaker;
        use opusic_c::{Application, Channels, Encoder, SampleRate};

        // Reproduce the 120 ms recording from the replay tests while a
        // separate microphone is measuring gain. No thread timing involved.
        let (mut other, pull) = Speakers::pulled(SAMPLE_RATE);
        other.replay_started(1, Codec::Opus);
        let mut enc = Encoder::new(Channels::Mono, SampleRate::Hz48000, Application::Voip).unwrap();
        let mut packet = Vec::with_capacity(1275);
        enc.encode_float_to_vec(&[0.1; 480], &mut packet).unwrap();
        for seq in 0..12 {
            other.voice_frame(1, seq, &packet);
        }
        other.replay_flush(1);
        let mut p = Processor::new(&crate::audio_settings::AudioSettings {
            echo_cancellation: true,
            auto_gain: true,
            ..Default::default()
        })
        .unwrap();
        let quiet: Vec<f32> = (0..SAMPLE_RATE as usize * 2)
            .map(|i| (i as f32 / 48_000.0 * 220.0 * std::f32::consts::TAU).sin() * 0.02)
            .collect();
        let mut out = Vec::new();
        for (index, piece) in quiet.chunks(777).enumerate() {
            if index == 60 {
                pull.fill(&mut [0.0; 12 * 480 - 1]);
                pull.fill(&mut [0.0]);
            }
            out.extend(p.run(piece));
        }
        let tail = quiet.len() / 2;
        let power = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32;
        assert_eq!(out.len(), quiet.len());
        assert!(
            power(&out[tail..]) > power(&quiet[tail..]),
            "automatic gain lifts it"
        );
        assert_eq!(
            p.far_rate, 0,
            "received another output as the echo reference"
        );
    }

    #[test]
    fn echo_cancellation_and_gain_keep_every_sample_and_lift_a_quiet_voice() {
        let settings = crate::audio_settings::AudioSettings {
            echo_cancellation: true,
            auto_gain: true,
            ..Default::default()
        };
        let mut p = Processor::new(&settings).expect("on");
        let reference = p.echo.as_ref().unwrap().clone();
        assert_eq!(reference.listeners.load(Ordering::Relaxed), 1);
        // A quiet voice-like tone, two seconds, in uneven pieces.
        let quiet: Vec<f32> = (0..SAMPLE_RATE as usize * 2)
            .map(|i| (i as f32 / 48_000.0 * 220.0 * std::f32::consts::TAU).sin() * 0.02)
            .collect();
        let mut out = Vec::new();
        for piece in quiet.chunks(777) {
            out.extend(p.run(piece));
        }
        assert_eq!(out.len(), quiet.len() / Processor::FRAME * Processor::FRAME);
        let loudness = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32;
        let tail = out.len() / 2;
        assert!(
            loudness(&out[tail..]) > loudness(&quiet[tail..]),
            "automatic gain lifts it"
        );
        drop(p);
        assert_eq!(reference.listeners.load(Ordering::Relaxed), 0);
        // Both off: nothing is done.
        assert!(Processor::new(&Default::default()).is_none());
    }

    #[test]
    fn a_device_too_busy_to_keep_up_is_noticed() {
        let ms = std::time::Duration::from_millis;
        let mut pace = Pace::default();
        // Busy, but keeping up.
        for _ in 0..99 {
            assert!(!pace.took(ms(20), ms(10)));
        }
        assert!(!pace.took(ms(20), ms(10)));
        // Falling behind.
        for _ in 0..99 {
            assert!(!pace.took(ms(20), ms(19)));
        }
        assert!(pace.took(ms(20), ms(19)));
        // Lightening keeps what was heard.
        let settings = crate::audio_settings::AudioSettings {
            noise_suppression: crate::audio_settings::NoiseSuppression::High,
            ..Default::default()
        };
        let mut enc = MicEncoder::with_quality(SAMPLE_RATE, Quality::Standard, PacketLength::Ms10);
        enc.chain.denoiser = Denoiser::new(settings.noise_suppression);
        enc.push(&vec![0.1; 700]);
        assert!(enc.processing());
        enc.lighten();
        assert!(!enc.processing());
        assert!(enc.pending.len() >= 700 - nnnoiseless::DenoiseState::FRAME_SIZE);
    }

    #[test]
    fn vox_opens_on_speech_not_a_click_and_closes_after_the_hang() {
        let mut g = VoxGate::new(0.75, 30, 500);
        // A click: two likely frames.
        assert_eq!(g.frame(0.9), None);
        assert_eq!(g.frame(0.9), None);
        assert_eq!(g.frame(0.1), None);
        // Speech.
        assert_eq!(g.frame(0.9), None);
        assert_eq!(g.frame(0.8), None);
        assert_eq!(g.frame(0.95), Some(true));
        // A pause shorter than the hang keeps it open.
        for _ in 0..40 {
            assert_eq!(g.frame(0.2), None);
        }
        assert_eq!(g.frame(0.9), None);
        for _ in 0..49 {
            assert_eq!(g.frame(0.0), None);
        }
        assert_eq!(g.frame(0.0), Some(false));
        assert_eq!(g.frame(0.0), None);
    }

    #[test]
    fn lower_vox_sensitivity_needs_surer_and_longer_speech() {
        use crate::audio_settings::VoxSensitivity;
        let frames_to_open = |s: VoxSensitivity, speech: f32| {
            let mut g = VoxGate::new(s.speech(), s.start_ms(), 1000);
            (1..=30).find(|_| g.frame(speech) == Some(true))
        };
        // A laugh or a knock: fairly likely speech for 80 ms.
        assert_eq!(frames_to_open(VoxSensitivity::Lowest, 0.96), None);
        assert_eq!(frames_to_open(VoxSensitivity::Medium, 0.96), Some(4));
        assert_eq!(frames_to_open(VoxSensitivity::VeryHigh, 0.6), Some(3));
        assert_eq!(frames_to_open(VoxSensitivity::Lowest, 0.99), Some(15));
        let mut sure = VoxSensitivity::ALL.map(|s| (s.speech(), s.start_ms()));
        sure.reverse();
        assert!(sure.is_sorted(), "each step lower is at least as sure");
        assert_eq!(
            VoxSensitivity::named("very low"),
            Some(VoxSensitivity::VeryLow)
        );
    }

    #[test]
    fn a_turn_played_faster_is_shorter() {
        let rate = std::num::NonZeroU32::new(SAMPLE_RATE).unwrap();
        let mut stretch = wsola::TimeStretch::new(rate, std::num::NonZeroU16::MIN).unwrap();
        stretch.set_tempo(1.5);
        let voice: Vec<f32> = (0..SAMPLE_RATE as usize)
            .map(|i| (i as f32 / 48_000.0 * 180.0 * std::f32::consts::TAU).sin() * 0.3)
            .collect();
        let mut out = Vec::new();
        // As it comes: a packet at a time.
        for packet in voice.chunks(FRAME_SAMPLES) {
            stretch.push(packet);
            out.extend(stretched(&mut stretch));
        }
        stretch.set_draining();
        out.extend(stretched(&mut stretch));
        let want = SAMPLE_RATE as usize * 2 / 3;
        assert!(
            out.len().abs_diff(want) < SAMPLE_RATE as usize / 20,
            "{}",
            out.len()
        );
    }

    #[test]
    fn high_quality_needs_a_microphone_that_records_it() {
        let (short, long) = (PacketLength::Ms10, PacketLength::Ms20);
        assert_eq!(
            MicEncoder::with_quality(16_000, Quality::High, short).quality(),
            Quality::Standard
        );
        let tone = vec![0.1f32; SAMPLE_RATE as usize / 10];
        for (length, bytes) in [(long, 130), (short, 65)] {
            let mut high = MicEncoder::with_quality(SAMPLE_RATE, Quality::High, length);
            assert_eq!(high.quality(), Quality::High);
            assert_eq!(high.push(&tone)[0].len(), bytes);
        }
        for (rate, actual) in [
            (16_000, Quality::Standard),
            (44_100, Quality::Uhq),
            (SAMPLE_RATE, Quality::Uhq),
        ] {
            let mut mic = MicEncoder::with_quality(rate, Quality::Uhq, short);
            assert_eq!(mic.quality(), actual);
            mic.reset(Quality::Uhq, long);
            assert_eq!(mic.quality(), actual);
            assert_eq!(mic.push(&tone)[0].len(), actual.packet_bytes(long) as usize);
        }
    }

    /// What the encoder made of a packet: Opus's configuration number,
    /// which says the mode, the band and the length (RFC 6716, 3.1).
    fn opus_config(packet: &[u8]) -> u8 {
        packet[0] >> 3
    }

    #[test]
    fn standard_reaches_fullband_and_keeps_one_frame_at_forty_ms() {
        use PacketLength::{Ms10, Ms20, Ms40};
        use opusic_c::Bandwidth;
        let mut enc = MicEncoder::with_quality(SAMPLE_RATE, Quality::Standard, Ms10);
        let mut dec = Decoder::new(Channels::Mono, SampleRate::Hz48000).unwrap();
        let input: Vec<_> = (0..1920).map(voiced).collect();
        // With this voiced onset, libopus 1.6.1 selects superwideband
        // for the first packet while starting in-band recovery. Check
        // that packet separately as well as the return from 40 ms.
        for (length, band, bytes, count) in [
            (Ms10, Bandwidth::Superwide, 45, 1),
            (Ms10, Bandwidth::Full, 45, 8),
            (Ms20, Bandwidth::Full, 90, 8),
            (Ms40, Bandwidth::Wide, 180, 8),
            (Ms10, Bandwidth::Full, 45, 8),
        ] {
            enc.set_length(length);
            let frame = enc.frame;
            for _ in 0..count {
                let packets = enc.encode(&input[..frame]);
                assert_eq!(packets.len(), 1);
                let packet = &packets[0];
                assert_eq!(packet.len(), bytes);
                assert_eq!(opusic_c::utils::get_nb_frames(packet).unwrap(), 1);
                let mut out = Vec::with_capacity(frame);
                dec.decode_float_to_vec(packet, &mut out, frame, false)
                    .unwrap();
                assert_eq!(out.len(), frame);
                assert_eq!(dec.get_bandwidth().unwrap(), band);
            }
        }
    }

    #[test]
    fn short_packets_keep_the_copy_of_the_one_before() {
        // The copy that rebuilds a lost packet is SILK's, so the encoder
        // must stay in a mode with SILK in it: configurations 0 to 15,
        // not CELT alone (16 to 31), at either length. And it never
        // leaves gaps for silence (DTX): every packet is whole, so their
        // sizes say nothing.
        let tone: Vec<f32> = (0..SAMPLE_RATE as usize)
            .map(|i| (i as f32 * 0.05).sin() * 0.3)
            .collect();
        let mut quiet = tone.clone();
        quiet.extend(std::iter::repeat_n(0.0, SAMPLE_RATE as usize * 2));
        for quality in [Quality::Standard, Quality::High, Quality::Uhq] {
            for length in PacketLength::ALL {
                let packets = MicEncoder::with_quality(SAMPLE_RATE, quality, length).push(&quiet);
                let ms = quality.packet_ms(length) as usize;
                assert_eq!(packets.len(), 3000 / ms, "{quality:?} {length:?}");
                let bytes = quality.packet_bytes(length) as usize;
                for p in &packets {
                    assert_eq!(p.len(), bytes, "{quality:?} {length:?}: no DTX");
                    assert!(
                        opus_config(p) < 16,
                        "{quality:?} {length:?}: configuration {}",
                        opus_config(p)
                    );
                    assert_eq!(
                        packet_duration(Codec::Opus, p),
                        std::time::Duration::from_millis(ms as u64)
                    );
                }
            }
        }
    }

    #[test]
    fn a_lost_packet_is_rebuilt_from_the_next() {
        let sound: Vec<f32> = (0..SAMPLE_RATE as usize * 3).map(voiced).collect();
        let loudness = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32;
        for quality in [Quality::Standard, Quality::High, Quality::Uhq] {
            for length in PacketLength::ALL {
                let packets = MicEncoder::with_quality(SAMPLE_RATE, quality, length).push(&sound);
                let samples = packet_samples(quality, length);
                // One packet lost, at each of thirty places: what stands
                // in for it, from the next packet's copy, against the
                // same packet when it came. How close depends on the
                // place and on the build of Opus, so the middle of the
                // thirty is what counts.
                let mut rebuilt: Vec<f32> = (20..50)
                    .map(|lost| {
                        let mut dec = StreamDecoder::new(SAMPLE_RATE, Codec::Opus);
                        let mut all = StreamDecoder::new(SAMPLE_RATE, Codec::Opus);
                        for (seq, p) in packets.iter().enumerate().take(lost) {
                            dec.decode(seq as u32, p);
                            all.decode(seq as u32, p);
                        }
                        let came = all.decode(lost as u32, &packets[lost]);
                        let both = dec.decode_now(lost as u32 + 1, &packets[lost + 1]);
                        assert_eq!(both.len(), samples * 2);
                        loudness(&both[..samples]) / loudness(&came)
                    })
                    .collect();
                rebuilt.sort_by(f32::total_cmp);
                assert!(
                    rebuilt[rebuilt.len() / 2] > 0.5,
                    "{quality:?} {length:?}: rebuilt {rebuilt:?} of the packet that came"
                );
            }
        }
    }

    /// A playout at 1,000 samples a second, a sample a millisecond, with
    /// voice 1 started, and the time its first piece comes.
    fn live_margin(p: &Playout, stream: u32) -> usize {
        let VoiceSource::Live(a) = &p.voices[&stream].source else {
            panic!("expected a live turn");
        };
        a.margin(p.block, p.per_ms)
    }

    fn playout() -> (Playout, std::time::Instant) {
        let mut p = Playout::new(1000);
        p.voices.insert(
            1,
            VoiceStream {
                samples: VecDeque::new(),
                buffering: true,
                ended: false,
                gain: 1.0,
                waited: 0,
                source: VoiceSource::Live(Arrival::default()),
            },
        );
        (p, std::time::Instant::now())
    }

    fn ms(n: u64) -> std::time::Duration {
        std::time::Duration::from_millis(n)
    }

    #[test]
    fn a_measured_pull_separates_initial_buffering_from_an_underrun() {
        let (mut p, start) = playout();
        p.push(1, &[0.5; 10], start);
        let pull = Pull(Arc::new(Mutex::new(p)));
        let mut block = [0.0; 10];
        for _ in 0..LEAST_MARGIN_MS / block.len() {
            let t = pull.fill_measured(&mut block).unwrap();
            assert_eq!(t.decoded, start);
            assert_eq!((t.queued, t.margin), (10, LEAST_MARGIN_MS));
            assert!(!t.played && !t.ran_dry);
            assert_eq!(block, [0.0; 10]);
        }
        let t = pull.fill_measured(&mut block).unwrap();
        assert!(t.played && !t.ran_dry);
        assert_eq!(block, [0.5; 10]);
        let dry = pull.fill_measured(&mut block).unwrap();
        assert!(dry.ran_dry && !dry.played);
        assert!(!pull.fill_measured(&mut block).unwrap().ran_dry);
    }

    #[test]
    fn a_voice_plays_once_a_little_more_than_one_piece_of_it_waits() {
        let (mut p, start) = playout();
        assert_eq!(live_margin(&p, 1), LEAST_MARGIN_MS);
        p.push(1, &[0.5; 20], start);
        // One piece alone: the next would come just as it ran out.
        assert_eq!(p.next_sample(), 0.0);
        assert!(p.voices[&1].buffering);
        p.push(1, &[0.5; 20], start + ms(20));
        assert!(p.next_sample() > 0.0);
    }

    #[test]
    fn a_long_piece_plays_once_it_has_waited_for_the_margin() {
        // A packet of 120 ms: the next is due 120 ms after it. Waiting
        // for that one too would be 100 ms more than the margin.
        let (mut p, start) = playout();
        p.push(1, &[0.5; 120], start);
        for _ in 0..LEAST_MARGIN_MS {
            assert_eq!(p.next_sample(), 0.0);
        }
        assert!(p.next_sample() > 0.0);
        // The next piece comes when it is due, with the margin left.
        for _ in 1..120 - LEAST_MARGIN_MS {
            assert!(p.next_sample() > 0.0);
        }
        assert_eq!(p.voices[&1].samples.len(), LEAST_MARGIN_MS);
        p.push(1, &[0.5; 120], start + ms(120));
        for _ in 0..120 {
            assert!(p.next_sample() > 0.0);
        }
        assert!(!p.voices[&1].buffering);
        // The speakers taking nothing is not the voice waiting.
        let (mut p, start) = playout();
        for _ in 0..100 {
            assert_eq!(p.next_sample(), 0.0);
        }
        p.push(1, &[0.5; 120], start);
        assert_eq!(p.next_sample(), 0.0);
    }

    #[test]
    fn a_final_packet_played_before_the_end_does_not_delay_another_voice() {
        for end in ["signal", "cut", "still waiting"] {
            let (device, pull) = Playback::pulled(1000);
            device.voice_started(1);
            let start = std::time::Instant::now();
            device.shared.lock().push(1, &[0.5; 10], start);
            let mut block = [0.0; 10];
            for _ in 0..LEAST_MARGIN_MS / block.len() {
                assert!(!pull.fill_measured(&mut block).unwrap().played);
            }
            assert!(pull.fill_measured(&mut block).unwrap().played);
            assert!(pull.fill_measured(&mut block).unwrap().ran_dry);
            match end {
                "signal" => device.voice_ended(1),
                "cut" => device.voice_cut(1),
                _ => {}
            }

            device.voice_started(2);
            let mut p = device.shared.lock();
            for _ in 0..3 {
                p.push(2, &[0.5; 10], start + ms(40));
            }
            assert_eq!(live_margin(&p, 2), LEAST_MARGIN_MS, "{end}");
            p.next_sample();
            assert_eq!(p.voices[&2].samples.len(), 29, "{end}");
        }
    }

    // One sample per ms and 10 ms hardware pulls. A persistent 300 ms
    // arrival shift makes the first turn need a large jitter allowance.
    fn delayed_turn() -> (Playback, Pull, Instant) {
        let (device, pull) = Playback::pulled(1000);
        let start = Instant::now();
        device.voice_started(1);
        {
            let mut p = device.shared.lock();
            for n in 0..50 {
                let late = if n < 3 { 0 } else { 300 };
                p.push(1, &[0.2; 20], start + ms(n * 20 + late));
            }
        }
        let first = pull.fill_measured(&mut [0.0; 10]).unwrap();
        assert!(first.margin > 300);
        (device, pull, start + ms(1300))
    }

    fn steady_turn_starts_on_time(device: &Playback, stream: u32, start: Instant) {
        device.voice_started(stream);
        let mut p = device.shared.lock();
        p.push(stream, &[0.4; 20], start);
        for _ in 0..LEAST_MARGIN_MS {
            p.next_sample();
        }
        assert_eq!(p.voices[&stream].samples.len(), 20);
        p.push(stream, &[0.4; 20], start + ms(20));
        p.next_sample();
        assert_eq!(
            p.voices[&stream].samples.len(),
            39,
            "steady speaker waited for another turn"
        );
    }

    #[test]
    fn replay_lookahead_and_pauses_do_not_train_a_live_turn() {
        let (device, _, now) = delayed_turn();
        device.start_voice(2, VoiceSource::Replay { submitted: 0 });
        let mut p = device.shared.lock();
        let before = live_margin(&p, 1);
        p.push(2, &[0.25; 300], now);
        p.push(2, &[0.01; 300], now + ms(600));
        assert_eq!(live_margin(&p, 1), before);
        assert_eq!(p.voices[&2].samples.len(), 600);
    }

    #[test]
    fn concurrent_live_voices_keep_independent_margins() {
        let (device, pull, now) = delayed_turn();
        steady_turn_starts_on_time(&device, 2, now);
        device.voice_cut(2);
        let remaining = pull.fill_measured(&mut [0.0; 10]).unwrap();
        assert!(
            remaining.margin > 300,
            "the late speaker still needs protection"
        );
    }

    #[test]
    fn a_new_turn_starts_fresh_even_if_the_stream_number_is_reused() {
        let (device, _, now) = delayed_turn();
        device.voice_cut(1);
        steady_turn_starts_on_time(&device, 1, now);
    }

    #[test]
    fn a_steady_turn_after_idle_does_not_inherit_jitter() {
        let (device, pull, now) = delayed_turn();
        device.voice_cut(1);
        for _ in 0..10_000 {
            pull.fill(&mut [0.0; 10]);
        }
        steady_turn_starts_on_time(&device, 2, now + ms(100_000));
    }

    #[test]
    fn a_voice_that_runs_dry_waits_again_and_for_more() {
        let (mut p, start) = playout();
        p.push(1, &[0.5; 20], start);
        p.push(1, &[0.5; 20], start);
        for _ in 0..40 {
            assert!(p.next_sample() > 0.0);
        }
        // Nothing more came in time.
        assert_eq!(p.next_sample(), 0.0);
        assert!(p.voices[&1].buffering, "waits again");
        // More audio on this same turn confirms the gap. The first
        // returning piece already gets the longer wait.
        p.push(1, &[0.5; 20], start + ms(40));
        let after = live_margin(&p, 1);
        assert!(after > LEAST_MARGIN_MS, "{after}");
        for _ in 0..=LEAST_MARGIN_MS {
            assert_eq!(p.next_sample(), 0.0);
        }
        assert!(p.voices[&1].buffering);
        // Sound that comes evenly brings the wait back down, over time.
        for n in 2..=3000 {
            p.push(1, &[0.5; 20], start + ms(20 + 20 * n));
            for _ in 0..20 {
                p.next_sample();
            }
        }
        assert_eq!(live_margin(&p, 1), LEAST_MARGIN_MS);
    }

    #[test]
    fn a_connection_that_keeps_being_late_makes_voices_wait_for_more() {
        let (mut p, start) = playout();
        // Every piece on time but one, 300 ms late: little changes.
        for n in 0..50u64 {
            let late = if n == 25 { 300 } else { 0 };
            p.push(1, &[0.5; 20], start + ms(20 * n + late));
        }
        let once = live_margin(&p, 1);
        assert!(once < 150, "{once}");
        // Every fifth piece 100 ms late: the wait covers it.
        for n in 50..150u64 {
            let late = if n % 5 == 0 { 100 } else { 0 };
            p.push(1, &[0.5; 20], start + ms(20 * n + late));
        }
        let often = live_margin(&p, 1);
        assert!((100..=160).contains(&often), "{often}");
        // What a device takes at once waits too.
        for _ in 0..40 {
            p.next_sample();
        }
        p.drop_finished();
        assert!(live_margin(&p, 1) >= often + 40);
    }

    #[test]
    fn a_break_in_a_talk_makes_no_voice_wait() {
        let (mut p, start) = playout();
        // One piece, nothing for 14 seconds, then the talk goes on
        // evenly: a break, which no wait would have covered.
        p.push(1, &[0.5; 20], start);
        for n in 0..50u64 {
            p.push(1, &[0.5; 20], start + ms(14_000 + 20 * n));
        }
        assert_eq!(live_margin(&p, 1), LEAST_MARGIN_MS);
        // A piece 300 ms late after the break still counts, as before.
        p.push(1, &[0.5; 20], start + ms(14_000 + 20 * 50 + 300));
        let late = live_margin(&p, 1);
        assert!((LEAST_MARGIN_MS + 50..150).contains(&late), "{late}");
        // Breaks again and again do not add up.
        for n in 1..20u64 {
            p.push(1, &[0.5; 20], start + ms(20_000 + 2_000 * n));
        }
        assert!(live_margin(&p, 1) <= late, "{}", live_margin(&p, 1));
    }

    #[test]
    fn the_start_of_a_talk_that_waited_for_the_floor_is_not_late() {
        let (mut p, start) = playout();
        // 200 ms of it at once, as it was held; the rest as it is said.
        for _ in 0..10 {
            p.push(1, &[0.5; 20], start);
        }
        for n in 1..100 {
            p.push(1, &[0.5; 20], start + ms(20 * n));
        }
        assert_eq!(live_margin(&p, 1), LEAST_MARGIN_MS);
    }

    #[test]
    fn pauses_are_shortened_when_more_of_a_voice_waits_than_needs_to() {
        let (mut p, start) = playout();
        // 200 ms at once, then playing.
        for _ in 0..10 {
            p.push(1, &[0.5; 20], start);
        }
        p.next_sample();
        let waiting = |p: &Playout| p.voices[&1].samples.len();
        assert_eq!(waiting(&p), 199);
        // More of the voice itself: all of it is kept.
        p.push(1, &[0.5; 20], start + ms(1));
        assert_eq!(waiting(&p), 219);
        // A pause: its first slices stay, the rest go, until only the
        // margin and what was kept wait.
        p.push(1, &[0.0; 20], start + ms(21));
        assert_eq!(waiting(&p), 219 + PAUSE_KEPT * SLICE_MS);
        for n in 2..60 {
            p.push(1, &[0.0; 20], start + ms(1 + 20 * n));
            for _ in 0..20 {
                p.next_sample();
            }
        }
        let left = waiting(&p);
        assert!(left <= LEAST_MARGIN_MS + SLICE_MS, "{left}");
        assert!(!p.voices[&1].buffering, "it never ran dry");
        // With no more waiting than needs to, a pause stays as it is.
        p.push(1, &[0.0; 20], start + ms(1 + 20 * 60));
        assert_eq!(waiting(&p), left + 20);
    }

    #[test]
    fn while_you_talk_voices_are_lowered_but_sounds_are_not() {
        let mut p = Playout::default();
        p.voices.insert(
            1,
            VoiceStream {
                samples: [0.4, 0.4, 0.4].into_iter().collect(),
                buffering: false,
                ended: false,
                gain: 1.0,
                waited: 0,
                source: VoiceSource::Live(Arrival::default()),
            },
        );
        p.tones.extend([0.2, 0.2, 0.2]);
        assert!((p.next_sample() - 0.6).abs() < 1e-6);
        p.ducked = Some(0.25);
        assert!((p.next_sample() - (0.2 + 0.1)).abs() < 1e-6);
        // Silent: the voice is gone, and so is what it said meanwhile.
        p.ducked = Some(0.0);
        assert!((p.next_sample() - 0.2).abs() < 1e-6);
        assert!(p.voices[&1].samples.is_empty());
    }

    #[test]
    fn vox_judges_the_chains_sound_and_listening_alone_changes_nothing() {
        use crate::audio_settings::NoiseSuppression;
        const N: usize = nnnoiseless::DenoiseState::FRAME_SIZE;
        let config = ChainConfig {
            echo: false,
            noise: NoiseSuppression::Off,
            gain: false,
            vox: true,
        };
        let mut chain = MicChain::new(SAMPLE_RATE, config);
        assert!(!chain.processing(), "listening is not processing");
        let tone: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let (mut out, mut speech) = (Vec::new(), Vec::new());
        for piece in tone.chunks(333) {
            chain.push(piece, &mut out, &mut speech);
        }
        // A reckoning each 10 ms, and the sound as it came, a frame late.
        assert_eq!(speech.len(), tone.len() / N);
        assert_eq!(&out[N..], &tone[..out.len() - N]);
        chain.drain(&mut out);
        assert_eq!(out.len(), tone.len() + N);
        // Lightened, VOX still hears.
        chain.lighten(&mut out);
        speech.clear();
        chain.push(&tone, &mut out, &mut speech);
        assert_eq!(speech.len(), tone.len() / N);
        // Without VOX or noise suppression, RNNoise does not run.
        let mut plain = MicChain::new(
            SAMPLE_RATE,
            ChainConfig {
                vox: false,
                ..config
            },
        );
        speech.clear();
        plain.push(&tone, &mut out, &mut speech);
        assert!(speech.is_empty());
    }

    #[test]
    fn a_partial_microphone_block_reaches_its_own_turn_only() {
        use crate::audio_settings::NoiseSuppression;
        // 24 ms, with a marker in just the last four. The two whole
        // device blocks are silent. A later turn must start from silence.
        for rate in [16_000, 44_100, 48_000] {
            let frames = (rate * 24 / 1000) as usize;
            let mut samples = vec![0.0; frames];
            for (n, s) in samples[rate as usize / 50..].iter_mut().enumerate() {
                *s = 0.5 * (std::f32::consts::TAU * 1000.0 * n as f32 / rate as f32).sin();
            }
            let mut chain = MicChain::new(
                rate,
                ChainConfig {
                    echo: false,
                    noise: NoiseSuppression::Off,
                    gain: false,
                    vox: false,
                },
            );
            let mut out = Vec::new();
            for block in samples.chunks(37) {
                chain.push(block, &mut out, &mut Vec::new());
            }
            chain.drain(&mut out);
            let energy = |v: &[f32]| v.iter().map(|s| s * s).sum::<f32>();
            assert!(energy(&out) > 10.0, "missing final marker at {rate} Hz");
            out.clear();
            chain.drain(&mut out);
            assert!(out.is_empty());
            chain.push(&vec![0.0; frames], &mut out, &mut Vec::new());
            chain.drain(&mut out);
            assert!(energy(&out) < 1e-6, "marker carried over at {rate} Hz");
        }
    }

    #[test]
    fn a_partial_frame_clears_the_echo_and_gain_queues_even_on_cancel() {
        use crate::audio_settings::NoiseSuppression;
        for (echo, gain) in [(true, false), (false, true), (true, true)] {
            let mut enc =
                MicEncoder::with_quality(SAMPLE_RATE, Quality::Standard, PacketLength::Ms10);
            enc.chain = MicChain::new(
                SAMPLE_RATE,
                ChainConfig {
                    echo,
                    noise: NoiseSuppression::Off,
                    gain,
                    vox: false,
                },
            );
            for cancel in [false, true] {
                assert!(enc.push(&[0.1; 317]).is_empty());
                if cancel {
                    enc.reset(Quality::Standard, PacketLength::Ms10);
                } else {
                    // 317 input samples plus 312 samples of delay span two packets.
                    assert_eq!(enc.flush().len(), 2, "echo={echo}, gain={gain}");
                }
                assert!(enc.chain.echo.as_ref().is_none_or(|p| p.raw.is_empty()));
                assert!(enc.chain.gain.as_ref().is_none_or(|p| p.raw.is_empty()));
                assert!(enc.flush().is_empty());
            }
        }
    }

    #[test]
    fn a_denoised_turn_sends_every_sample() {
        use crate::audio_settings::NoiseSuppression;
        // 50 ms of speech plus 10 ms for RNNoise and 6.5 ms for Opus.
        for (length, whole) in [(PacketLength::Ms20, 4), (PacketLength::Ms10, 7)] {
            let mut encoder = MicEncoder::with_quality(SAMPLE_RATE, Quality::Standard, length);
            encoder.chain.denoiser = Denoiser::new(NoiseSuppression::Medium);
            let tone: Vec<f32> = (0..2_400).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
            let mut frames = encoder.push(&tone);
            frames.extend(encoder.flush());
            assert_eq!(frames.len(), whole);
            encoder.reset(Quality::Standard, length);
            assert!(encoder.flush().is_empty(), "a reset turn has nothing left");
        }
    }
}
