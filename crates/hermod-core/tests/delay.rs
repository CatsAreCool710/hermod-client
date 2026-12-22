//! How long a voice takes from one device's microphone to another's
//! speakers, measured.
//!
//! Two apps run in this program and talk through a server. The talker's
//! microphone is a signal made here: a short burst of sound each second,
//! handed over 10 ms at a time as a sound device does, through the same
//! encoder the apps use. The listener's speakers are the apps' own, with
//! no sound device behind them: this program takes their sound 10 ms at
//! a time, as a device would, and notes when each burst comes out. The
//! time between a burst going in and coming out is the delay.
//!
//! What it leaves out is what only a sound device adds: the microphone's
//! and the speakers' own buffers.
//!
//! Key to first sound includes the wait for a grant. Mouth to ear
//! measures later bursts from their scheduled microphone input.
//!
//! The settings are one set for the process, so the tests here run one
//! at a time.

mod common;

use common::*;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hermod_core::audio::{
    Codec, MicEncoder, PacketLength, PlayoutTiming, Pull, Quality, Speakers, Tone,
};
use hermod_core::audio_settings::{PacketsChoice, QualityChoice};
use hermod_core::engine::{Command, Event, Login, Mic, Secret, Speaker};
use hermod_proto::Target;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// The rate of the made-up sound devices, in Hz.
const RATE: u32 = 48_000;
/// What a device hands over or asks for at a time: 10 ms.
const BLOCK: usize = RATE as usize / 100;
/// A burst starts this often, in samples: each second.
const BURST_EVERY: usize = RATE as usize;
/// How long a burst is, in samples: 80 ms.
const BURST: usize = RATE as usize * 80 / 1000;
/// How loud counts as a burst, of 1.0.
const HEARD: f32 = 0.02;
/// How long the quiet before a burst is at least, in samples: 150 ms.
const QUIET: usize = RATE as usize * 150 / 1000;

static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Sample `n` of a turn: a burst of a voice-like sound, the first twelve
/// harmonics of 150 Hz, at the start of each second, and silence between.
fn signal(n: usize) -> f32 {
    let at = n % BURST_EVERY;
    if at >= BURST {
        return 0.0;
    }
    let t = at as f32 / RATE as f32;
    (1..=12u8)
        .map(|k| {
            let k = f32::from(k);
            (std::f32::consts::TAU * 150.0 * k * t).sin() / k
        })
        .sum::<f32>()
        * 0.1
}

/// Waits until `due`, to well within a millisecond.
fn wait_until(due: Instant) {
    loop {
        let left = due.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        if left > Duration::from_millis(2) {
            std::thread::sleep(left - Duration::from_millis(2));
        } else {
            std::thread::yield_now();
        }
    }
}

fn after(start: Instant, samples: usize) -> Instant {
    start + Duration::from_secs_f64(samples as f64 / f64::from(RATE))
}

/// A microphone that hears [`signal`] while the account talks.
struct SignalMic {
    #[cfg(feature = "voice-timing")]
    timing: Arc<Mutex<Times>>,
    packets: UnboundedSender<hermod_core::audio::MicPacket>,
    /// Counts up at each start and each end of a turn.
    turn: Arc<AtomicU64>,
    /// When each burst went in, and whether it was its turn's first.
    bursts: Arc<Mutex<Vec<(bool, Instant)>>>,
    /// When each turn's first packet left the encoder.
    packed: Arc<Mutex<Vec<Instant>>>,
    /// How long the engine wants the packets, in ms: as each turn
    /// began, and as it changed them since.
    length: Arc<AtomicU32>,
    /// Every quality and length the engine asked for, in order.
    asked: Arc<Mutex<Vec<(Quality, u32)>>>,
}

impl Mic for SignalMic {
    fn begin_turn(&self, tag: u64, quality: Quality, length: PacketLength) {
        let turn = self.turn.fetch_add(1, Ordering::SeqCst) + 1;
        let (packets, current, bursts) =
            (self.packets.clone(), self.turn.clone(), self.bursts.clone());
        let packed = self.packed.clone();
        #[cfg(feature = "voice-timing")]
        let timing = self.timing.clone();
        let mut unpacked = true;
        self.length.store(length.ms(), Ordering::SeqCst);
        self.asked
            .lock()
            .unwrap()
            .push((quality, quality.packet_ms(length)));
        let wanted = self.length.clone();
        std::thread::spawn(move || {
            let mut encoder = MicEncoder::with_quality(RATE, quality, length);
            let mut now = length;
            let start = Instant::now();
            let mut blocks = 0;
            while current.load(Ordering::SeqCst) == turn {
                // The engine changed the packets: from the next one.
                if let Some(next) = PacketLength::of_ms(wanted.load(Ordering::SeqCst))
                    && next != now
                {
                    now = next;
                    encoder.set_length(next);
                }
                // A device hands a block over once its last sample is in.
                let first = blocks * BLOCK;
                blocks += 1;
                wait_until(after(start, blocks * BLOCK));
                if first.is_multiple_of(BURST_EVERY) {
                    bursts
                        .lock()
                        .unwrap()
                        .push((first == 0, after(start, first)));
                }
                let block: Vec<f32> = (first..first + BLOCK).map(signal).collect();
                for packet in encoder.push(&block) {
                    if std::mem::take(&mut unpacked) {
                        packed.lock().unwrap().push(Instant::now());
                    }
                    let _ = packets.send((tag, packet));
                }
            }
            #[cfg(feature = "voice-timing")]
            if hermod_core::transport::handoff::active() {
                // A final partial block of synthetic speech spans the
                // flush. A quiet ending would conceal a lost packet.
                let marker: Vec<_> = (0..BLOCK * 3 + BLOCK / 2).map(signal).collect();
                for packet in encoder.push(&marker) {
                    let _ = packets.send((tag, packet));
                }
            }
            for packet in encoder.flush() {
                let _ = packets.send((tag, packet));
            }
            #[cfg(feature = "voice-timing")]
            timing.lock().unwrap().flushed.push(Instant::now());
            let _ = packets.send((tag, Vec::new()));
        });
    }

    fn packet_length(&self, length: PacketLength) {
        self.length.store(length.ms(), Ordering::SeqCst);
        if let Some((quality, _)) = self.asked.lock().unwrap().last().copied() {
            self.asked
                .lock()
                .unwrap()
                .push((quality, quality.packet_ms(length)));
        }
    }

    fn end_turn(&self, _tag: u64, _flush: bool) {
        self.turn.fetch_add(1, Ordering::SeqCst);
    }
}

/// When things happened at a device's speakers.
#[derive(Default)]
struct Times {
    #[cfg(feature = "voice-timing")]
    change: Arc<tokio::sync::Notify>,
    #[cfg(feature = "voice-timing")]
    flushed: Vec<Instant>,
    #[cfg(feature = "voice-timing")]
    frames: usize,
    /// This device was given the floor.
    granted: Vec<Instant>,
    /// The first sound of someone's turn arrived.
    first_frame: Vec<Instant>,
    waiting_for_first: bool,
    last_frame: Option<Instant>,
    /// Last frame and the end event for each complete turn.
    ends: Vec<(Instant, Instant)>,
}

/// The apps' speakers, with no device, noting when things happen. The
/// apps' own sounds are not played: only voices come out.
struct Heard {
    speakers: Speakers,
    times: Arc<Mutex<Times>>,
}

impl Speaker for Heard {
    fn voice_started(&mut self, stream: u32, codec: Codec) {
        {
            let mut times = self.times.lock().unwrap();
            times.waiting_for_first = true;
            times.last_frame = None;
        }
        self.speakers.voice_started(stream, codec);
    }
    fn voice_frame(&mut self, stream: u32, seq: u32, payload: &[u8]) {
        {
            let mut times = self.times.lock().unwrap();
            let now = Instant::now();
            times.last_frame = Some(now);
            #[cfg(feature = "voice-timing")]
            {
                times.frames += 1;
            }
            if std::mem::take(&mut times.waiting_for_first) {
                times.first_frame.push(now);
            }
        }
        self.speakers.voice_frame(stream, seq, payload);
    }
    fn voice_ended(&mut self, stream: u32) {
        {
            let mut times = self.times.lock().unwrap();
            if let Some(last) = times.last_frame.take() {
                times.ends.push((last, Instant::now()));
                #[cfg(feature = "voice-timing")]
                times.change.notify_one();
            }
        }
        self.speakers.voice_ended(stream);
    }
    fn voice_cut(&mut self, stream: u32) {
        self.speakers.voice_cut(stream);
    }
    fn tone(&mut self, tone: Tone) {
        if matches!(tone, Tone::Granted) {
            self.times.lock().unwrap().granted.push(Instant::now());
            #[cfg(feature = "voice-timing")]
            self.times.lock().unwrap().change.notify_one();
        }
    }
    fn voice_gain(&mut self, stream: u32, gain: f32) {
        self.speakers.voice_gain(stream, gain);
    }
    fn duck(&mut self, gain: Option<f32>) {
        self.speakers.duck(gain);
    }
    fn hush(&mut self, on: bool) {
        self.speakers.hush(on);
    }
}

#[derive(Default)]
struct Playback {
    heard: Vec<Instant>,
    starts: Vec<Start>,
    dry: Vec<Instant>,
}

struct Start {
    decoded: Instant,
    callback: Instant,
    margin: usize,
    queued: usize,
}

impl Playback {
    fn play_at(&mut self, pull: &Pull, due: Instant, quiet: &mut usize) {
        let mut block = [0.0f32; BLOCK];
        wait_until(due);
        // A late device callback can pull sound that did not even exist
        // at its deadline. Date the samples when the block is ready.
        let timing = pull.fill_measured(&mut block);
        let ready = Instant::now();
        if let Some(timing) = timing {
            self.observe(timing, ready);
        }
        for (i, sample) in block.iter().enumerate() {
            if sample.abs() < HEARD {
                *quiet += 1;
                continue;
            }
            if *quiet >= QUIET {
                self.heard.push(after(ready, i));
            }
            *quiet = 0;
        }
    }

    fn observe(&mut self, timing: PlayoutTiming, callback: Instant) {
        if timing.ran_dry {
            self.dry.push(callback);
        }
        if timing.played
            && self
                .starts
                .last()
                .is_none_or(|s| s.decoded != timing.decoded)
        {
            self.starts.push(Start {
                decoded: timing.decoded,
                callback,
                margin: timing.margin,
                queued: timing.queued,
            });
        }
    }
}

/// Takes the speakers' sound 10 ms at a time, as a device does, until
/// told to stop, and gives when each burst came out.
fn listen(pull: Pull, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<Playback> {
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut playback = Playback::default();
        let mut quiet = QUIET;
        let mut blocks = 0;
        while !stop.load(Ordering::SeqCst) {
            // A device asks for a block when it is about to play it.
            let at = after(start, blocks * BLOCK);
            blocks += 1;
            playback.play_at(&pull, at, &mut quiet);
        }
        playback
    })
}

#[test]
fn a_late_speaker_callback_cannot_play_a_burst_before_it_was_sent() {
    let (mut speakers, pull) = Speakers::pulled(RATE);
    let mut encoder = MicEncoder::with_quality(RATE, Quality::Standard, PacketLength::Ms10);
    speakers.voice_started(1, Codec::Opus);
    let said = Instant::now();
    let block: Vec<_> = (0..BLOCK).map(signal).collect();
    let packets = encoder.push(&block);
    assert_eq!(packets.len(), 1);
    speakers.voice_frame(1, 0, &packets[0]);

    // The speaker thread resumes with four callbacks already due. Only
    // the first 10 ms packet is available as the startup margin expires.
    let due = said - Duration::from_millis(40);
    let mut playback = Playback::default();
    let mut quiet = QUIET;
    for n in 0..4 {
        playback.play_at(&pull, after(due, n * BLOCK), &mut quiet);
    }
    assert_eq!(playback.starts.len(), 1);
    assert_eq!(playback.starts[0].queued, BLOCK);
    assert_eq!(playback.heard.len(), 1);
    let mut measured = Measured::default();
    measured.note_bursts(&[said], &[(true, said)], &playback.heard);
    assert!(playback.heard[0] >= playback.starts[0].callback);
    assert_eq!(measured.lost, 0);
    assert_eq!(measured.first_heard.len(), 1);
}

/// An app with the made-up microphone and speakers.
struct App {
    client: Client,
    bursts: Arc<Mutex<Vec<(bool, Instant)>>>,
    packed: Arc<Mutex<Vec<Instant>>>,
    asked: Arc<Mutex<Vec<(Quality, u32)>>>,
    times: Arc<Mutex<Times>>,
    pull: Pull,
}

fn app(server: &str, username: &str, password: &str) -> App {
    let (packets_tx, packets_rx) = unbounded_channel();
    let bursts = Arc::new(Mutex::new(Vec::new()));
    let packed = Arc::new(Mutex::new(Vec::new()));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let times = Arc::new(Mutex::new(Times::default()));
    let (speakers, pull) = Speakers::pulled(RATE);
    let client = Client::start_with_sound(
        Login {
            server: server.into(),
            username: username.into(),
            secret: Secret::Password(password.into()),
            remember_as: None,
            key_store: None,
            keep_trying: false,
        },
        SignalMic {
            #[cfg(feature = "voice-timing")]
            timing: times.clone(),
            packets: packets_tx.clone(),
            turn: Arc::new(AtomicU64::new(0)),
            bursts: bursts.clone(),
            packed: packed.clone(),
            length: Arc::new(AtomicU32::new(0)),
            asked: asked.clone(),
        },
        (packets_tx, packets_rx),
        Heard {
            speakers,
            times: times.clone(),
        },
    );
    App {
        client,
        bursts,
        packed,
        asked,
        times,
        pull,
    }
}

/// What was measured, in ms.
#[derive(Debug, Default)]
struct Measured {
    /// From the talk key to the floor, for each turn.
    floor: Vec<f64>,
    /// From the talk key to the first packet of sound being ready to
    /// send, for each turn.
    packed: Vec<f64>,
    /// From the talk key to the first sound arriving at the listener's
    /// device, for each turn.
    arrives: Vec<f64>,
    /// From the talk key to the listener hearing the first sound, for
    /// each turn, including the wait for the floor.
    first_heard: Vec<f64>,
    /// From a burst going into the microphone to its coming out of the
    /// speakers, for the bursts after a turn's first.
    later: Vec<f64>,
    /// Playback ran dry before more audio or after the final packet.
    underruns: usize,
    drained_before_end: usize,
    /// Bursts that never came out.
    lost: usize,
    /// The quality and the packet length, in ms, the talker's app
    /// chose: for each turn as it began, and each change during one.
    asked: Vec<(Quality, u32)>,
}

fn ms(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64() * 1000.0
}

/// The least, the middle and the most of `values`.
fn spread(values: &[f64]) -> (f64, f64, f64) {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    match sorted.as_slice() {
        [] => (f64::NAN, f64::NAN, f64::NAN),
        all => (all[0], all[all.len() / 2], all[all.len() - 1]),
    }
}

fn within(times: &[Instant], from: Instant, until: Option<Instant>) -> Option<Instant> {
    times
        .iter()
        .copied()
        .find(|&t| t >= from && until.is_none_or(|end| t < end))
}

#[test]
fn a_missing_first_packet_does_not_shift_the_other_turns() {
    let first = Instant::now();
    let second = first + Duration::from_secs(2);
    let frames = [second + Duration::from_millis(15)];
    assert_eq!(within(&frames, first, Some(second)), None);
    assert_eq!(within(&frames, second, None), Some(frames[0]));
}

impl Measured {
    fn note_bursts(&mut self, presses: &[Instant], bursts: &[(bool, Instant)], heard: &[Instant]) {
        for &(first, said) in bursts {
            // Find the sound after it went in and before the next burst.
            let Some(&at) = heard
                .iter()
                .find(|&&at| at > said && at < said + Duration::from_millis(990))
            else {
                self.lost += 1;
                continue;
            };
            if first {
                // The mic starts only after the grant. Match by time so a
                // missing burst cannot shift every later turn by one.
                let &press = presses
                    .iter()
                    .rev()
                    .find(|&&p| p <= said)
                    .expect("a press before microphone input");
                self.first_heard.push(ms(press, at));
            } else {
                self.later.push(ms(said, at));
            }
        }
    }

    fn line(&self, what: &str) -> String {
        let show = |values: &[f64]| {
            let (least, middle, most) = spread(values);
            format!("{middle:.0} ms (from {least:.0} to {most:.0})")
        };
        format!(
            "{what}: mouth to ear {}; key to floor {}; key to first packet ready {}; key to first sound arriving {}; key to first sound heard {}; {} of {} bursts lost, {} mid-turn underruns, {} drained before end",
            show(&self.later),
            show(&self.floor),
            show(&self.packed),
            show(&self.arrives),
            show(&self.first_heard),
            self.lost,
            self.lost + self.later.len() + self.first_heard.len(),
            self.underruns,
            self.drained_before_end,
        )
    }
}

/// Kim talks to Sam in a channel `turns` times, about four and a half
/// seconds each, at `quality` in the `packets` chosen, through the
/// server at `server`.
async fn measure(
    server: &str,
    kim: (&str, &str),
    sam: (&str, &str),
    channel: &str,
    (quality, packets): (QualityChoice, PacketsChoice),
    turns: usize,
) -> Measured {
    hermod_core::audio_settings::in_memory_only();
    hermod_core::audio_settings::update(|s| {
        s.quality = quality;
        s.packet_ms = packets;
    })
    .unwrap();
    let mut kim = app(server, kim.0, kim.1);
    let mut sam = app(server, sam.0, sam.1);
    for client in [&mut kim.client, &mut sam.client] {
        client.wait_logged_in().await;
        // A server that keeps its accounts from one run to the next has
        // the keys of an earlier run's device, which is gone: this one
        // starts over with new keys.
        let unlinked = std::env::var_os("HERMOD_DELAY_DIR").is_some()
            && tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if let Some(Event::NeedsLink { .. }) = client.events.recv().await {
                        break;
                    }
                }
            })
            .await
            .is_ok();
        if unlinked {
            client.send(Command::StartOver);
            client.confirm_key_review(false).await;
            client.wait(|e| *e == Event::Linked).await;
            client.wait_logged_in().await;
        }
    }
    let target: Target = share_channel(&mut kim.client, &mut sam.client, channel).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let stop = Arc::new(AtomicBool::new(false));
    let ear = listen(sam.pull.clone(), stop.clone());
    let mut measured = Measured::default();
    let mut pressed = Vec::new();
    for _ in 0..turns {
        pressed.push(Instant::now());
        kim.client.send(Command::TalkStart(target.clone()));
        // Bursts at 0, 1, 2, 3 and 4 seconds.
        tokio::time::sleep(Duration::from_millis(4500)).await;
        kim.client.send(Command::TalkStop);
        // Until the last of it has played, however long it waited.
        tokio::time::sleep(Duration::from_millis(2000)).await;
    }
    stop.store(true, Ordering::SeqCst);
    let playback = ear.join().unwrap();
    let ends = sam.times.lock().unwrap().ends.clone();
    measured.drained_before_end = playback
        .dry
        .iter()
        .filter(|&&at| ends.iter().any(|&(last, end)| last <= at && at < end))
        .count();
    measured.underruns = playback.dry.len() - measured.drained_before_end;

    let floor = kim.times.lock().unwrap().granted.clone();
    let arrives = sam.times.lock().unwrap().first_frame.clone();
    let packed = kim.packed.lock().unwrap().clone();
    let bursts = kim.bursts.lock().unwrap().clone();
    for (n, &press) in pressed.iter().enumerate() {
        // Never pair a missing stage with the next turn's observation.
        let until = pressed.get(n + 1).copied();
        let during = |at: Instant| at >= press && until.is_none_or(|end| at < end);
        let grant = within(&floor, press, until);
        let ready = within(&packed, press, until);
        let frame = within(&arrives, press, until);
        measured.floor.extend(grant.map(|at| ms(press, at)));
        measured.packed.extend(ready.map(|at| ms(press, at)));
        measured.arrives.extend(frame.map(|at| ms(press, at)));
        let mic = bursts
            .iter()
            .find_map(|&(first, at)| (first && during(at)).then_some(at));
        let start = playback.starts.iter().find(|s| during(s.decoded));
        let decoded = start.map(|s| s.decoded);
        let callback = start.map(|s| s.callback);
        let audible =
            mic.and_then(|at| within(&playback.heard, at, Some(at + Duration::from_millis(990))));
        let delta = |from: Option<Instant>, to: Option<Instant>| match (from, to) {
            (Some(a), Some(b)) if b >= a => format!("{:.2}", ms(a, b)),
            _ => "-".into(),
        };
        let tail = ends.iter().find(|&&(last, _)| during(last));
        let dry = playback
            .dry
            .iter()
            .copied()
            .filter(|&at| during(at))
            .map(|at| ms(press, at).round() as u64)
            .collect::<Vec<_>>();
        let samples = |n| n as f64 * 1000.0 / RATE as f64;
        let queue = start.map_or_else(
            || "-".into(),
            |s| format!("{:.1}/{:.1}", samples(s.queued), samples(s.margin)),
        );
        println!(
            "turn {} (ms) press to grant {}, press to mic {}, mic to packet {}, packet to frame {}, frame to decoded {}, decoded to first pull {}, queued/target {}, press to audible {}, press to last frame {}, last frame to end {}, dry at {dry:?}",
            n + 1,
            delta(Some(press), grant),
            delta(Some(press), mic),
            delta(mic, ready),
            delta(ready, frame),
            delta(frame, decoded),
            delta(decoded, callback),
            queue,
            delta(Some(press), audible),
            delta(Some(press), tail.map(|&(last, _)| last)),
            delta(tail.map(|&(last, _)| last), tail.map(|&(_, end)| end))
        );
    }
    measured.asked = kim.asked.lock().unwrap().clone();
    measured.note_bursts(&pressed, &bursts, &playback.heard);
    close(&mut kim.client).await;
    close(&mut sam.client).await;
    measured
}

#[test]
fn first_sound_includes_the_floor_wait_even_after_a_lost_burst() {
    let start = Instant::now();
    let at = |n| start + Duration::from_millis(n);
    let mut measured = Measured::default();
    // The first turn was lost. On the next, a 70 ms grant wait is
    // followed by 50 ms of audio delay. Later bursts need no grant.
    measured.note_bursts(
        &[start, at(2000)],
        &[(true, at(70)), (true, at(2070)), (false, at(3070))],
        &[at(2120), at(3120)],
    );
    assert_eq!(measured.lost, 1);
    assert_eq!(measured.first_heard, [120.0]);
    assert_eq!(measured.later, [50.0]);
}

/// The lengths a quality's packets come in: those no shorter than its
/// own shortest, or that one.
fn lengths(quality: QualityChoice) -> Vec<PacketsChoice> {
    let Some(quality) = quality.fixed() else {
        return vec![PacketsChoice::Auto];
    };
    let mut lengths: Vec<PacketLength> = PacketLength::ALL.to_vec();
    lengths.dedup_by_key(|l| quality.packet_ms(*l));
    lengths.into_iter().map(PacketsChoice::Fixed).collect()
}

/// How a choice of packets reads in a line of numbers.
fn packets_words(quality: QualityChoice, packets: PacketsChoice) -> String {
    match (quality.fixed(), packets.fixed()) {
        (Some(q), Some(l)) => format!("{} ms packets", q.packet_ms(l)),
        (_, Some(l)) => format!("{} ms packets", l.ms()),
        (_, None) => "automatic packets".into(),
    }
}

/// On a server on this machine, as the apps start, with the quality
/// and the packets left to the app, a voice comes out of the
/// listener's speakers soon after it went into the talker's
/// microphone, and none of it is lost. On a connection this good the
/// app keeps to standard quality in the shortest packets, 10 ms, for
/// all of every talk.
#[tokio::test(flavor = "multi_thread")]
async fn left_to_the_app_a_voice_is_heard_soonest_on_a_good_connection() {
    let _alone = ONE_AT_A_TIME.lock().await;
    assert_eq!(QualityChoice::default(), QualityChoice::Auto);
    assert_eq!(PacketsChoice::default(), PacketsChoice::Auto);
    let server = start_server().await;
    server.run(&["user", "make-admin", "Kim"], "");
    let measured = measure(
        &server,
        ("Kim", PASSWORD),
        ("Sam", PASSWORD),
        "Delay",
        (QualityChoice::Auto, PacketsChoice::Auto),
        4,
    )
    .await;
    println!(
        "{}",
        measured.line("automatic quality and packets, this machine")
    );
    assert_eq!(measured.lost, 0, "{measured:?}");
    assert_eq!(measured.first_heard.len(), 4, "{measured:?}");
    assert_eq!(measured.later.len(), 16, "{measured:?}");
    let (_, middle, most) = spread(&measured.later);
    assert!(middle < 160.0 && most < 500.0, "{measured:?}");
    // Four talks, each begun at standard in 10 ms packets, and none
    // changed on the way.
    assert_eq!(measured.asked, [(Quality::Standard, 10); 4], "{measured:?}");
}

/// The same holds at standard quality in each length of packets a
/// person may choose.
#[tokio::test(flavor = "multi_thread")]
async fn a_voice_is_heard_soon_after_it_is_said() {
    let _alone = ONE_AT_A_TIME.lock().await;
    assert_eq!(PacketLength::default(), PacketLength::Ms10);
    for length in PacketLength::ALL {
        let server = start_server().await;
        server.run(&["user", "make-admin", "Kim"], "");
        let measured = measure(
            &server,
            ("Kim", PASSWORD),
            ("Sam", PASSWORD),
            "Delay",
            (QualityChoice::Standard, PacketsChoice::Fixed(length)),
            3,
        )
        .await;
        println!(
            "{}",
            measured.line(&format!(
                "standard, {} ms packets, this machine",
                length.ms()
            ))
        );
        assert_eq!(measured.lost, 0, "{measured:?}");
        assert_eq!(measured.first_heard.len(), 3, "{measured:?}");
        assert_eq!(measured.later.len(), 12, "{measured:?}");
        assert_eq!(
            measured.asked,
            [(Quality::Standard, length.ms()); 3],
            "{measured:?}"
        );
        let (_, middle, most) = spread(&measured.later);
        assert!(middle < 160.0 && most < 500.0, "{measured:?}");
    }
}

/// Press to reply with a real flush packet, through both transport
/// paths. This is a report, never a timing gate on a shared CI host.
#[cfg(feature = "voice-timing")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "isolated release handoff measurement"]
async fn release_to_reply() {
    use hermod_core::transport::handoff;
    let _alone = ONE_AT_A_TIME.lock().await;
    hermod_core::audio_settings::in_memory_only();
    for (route, quic, mixed) in [
        ("quic", true, false),
        ("mixed", true, true),
        ("websocket", false, false),
    ] {
        for length in PacketLength::ALL {
            hermod_core::audio_settings::update(|s| {
                s.quality = QualityChoice::Standard;
                s.while_talking = hermod_core::audio_settings::WhileTalking::Play;
                s.packet_ms = PacketsChoice::Fixed(length);
                s.sounds_off.insert(Tone::IncomingEnd.name().into());
            })
            .unwrap();
            let server = start_server_with("example.org", false, quic).await;
            server.run(&["user", "make-admin", "Kim"], "");
            let mut kim = app(&server, "Kim", PASSWORD);
            let mut sam = app(&server, "Sam", PASSWORD);
            kim.client.wait_logged_in().await;
            sam.client.wait_logged_in().await;
            let target = share_channel(&mut kim.client, &mut sam.client, "Delay").await;
            let stop = Arc::new(AtomicBool::new(false));
            let ears = [
                listen(kim.pull.clone(), stop.clone()),
                listen(sam.pull.clone(), stop.clone()),
            ];
            let mut turns = Vec::new();
            let mut missed = 0;
            let mut answer = None;
            for n in 0..6 {
                let (speaker, listener) = if n % 2 == 0 {
                    (&mut kim, &sam)
                } else {
                    (&mut sam, &kim)
                };
                let index = n / 2;
                let incoming = listener.times.lock().unwrap().frames;
                handoff::start(mixed);
                let pressed = Instant::now();
                speaker.client.send(Command::TalkStart(target.clone()));
                if !speaker.wait_time(|t| t.granted.len() > index).await {
                    missed += 1;
                    println!("{route} press {n} refused or timed out");
                    handoff::take();
                    break;
                }
                let grant = speaker.times.lock().unwrap().granted[index];
                // This is the duration of the generated speech.
                tokio::time::sleep(Duration::from_millis(650)).await;
                let up = Instant::now();
                speaker.client.send(Command::TalkStop);
                if !listener.wait_time(|t| t.ends.len() > index).await {
                    missed += 1;
                    println!("{route} press {n} missed end");
                    handoff::take();
                    break;
                }
                let sent = handoff::take();
                let flush = speaker.times.lock().unwrap().flushed[index];
                let heard = listener.times.lock().unwrap();
                let end = heard.ends[index].1;
                let received = heard.frames - incoming;
                let ms =
                    |a: Instant, b: Instant| b.saturating_duration_since(a).as_secs_f64() * 1000.0;
                let gap = sent.last.zip(sent.end).map(|(a, b)| ms(a, b));
                println!(
                    "release {route} {}ms turn {n} flush={:.2} handoff_to_end={gap:.2?} key_up_to_end={:.2} received={received}/{} datagrams={}",
                    length.ms(),
                    ms(up, flush),
                    ms(up, end),
                    sent.packets,
                    sent.datagrams
                );
                turns.push((pressed, up, answer.map(|at| (at, ms(at, grant)))));
                answer = Some(up);
            }
            // Let the output clock pass the last possible marker.
            tokio::time::sleep(Duration::from_secs(1)).await;
            stop.store(true, Ordering::SeqCst);
            let [first, second] = ears.map(|ear| ear.join().unwrap());
            for (n, (press, up, reply)) in turns.iter().copied().enumerate() {
                let played = if n % 2 == 0 { &second } else { &first };
                let initial = within(&played.heard, press, Some(up));
                let final_sound = within(&played.heard, up, Some(up + Duration::from_millis(500)));
                missed += usize::from(initial.is_none()) + usize::from(final_sound.is_none());
                let response = reply.map(|(at, grant)| (grant, initial.map(|i| ms(at, i))));
                println!(
                    "markers {route} {}ms turn {n} first={} final={} reply_grant_and_sound={response:.2?}",
                    length.ms(),
                    initial.is_some(),
                    final_sound.is_some()
                );
            }
            println!(
                "handoff {route} {}ms turns={} missing={missed}",
                length.ms(),
                turns.len()
            );
            close(&mut kim.client).await;
            close(&mut sam.client).await;
        }
    }
}

#[cfg(feature = "voice-timing")]
impl App {
    async fn wait_time(&self, ready: impl Fn(&Times) -> bool) -> bool {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let changed = {
                    let t = self.times.lock().unwrap();
                    if ready(&t) {
                        return;
                    }
                    t.change.clone()
                };
                changed.notified().await;
            }
        })
        .await
        .is_ok()
    }
}

/// Every quality, on a server on this machine: the numbers, for whoever
/// asks for them (`cargo test --test delay -- --ignored --nocapture`).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes five minutes and only prints numbers"]
async fn the_delay_at_every_quality() {
    let _alone = ONE_AT_A_TIME.lock().await;
    for quality in QualityChoice::ALL {
        for packets in lengths(quality) {
            let server = start_server().await;
            server.run(&["user", "make-admin", "Kim"], "");
            let measured = measure(
                &server,
                ("Kim", PASSWORD),
                ("Sam", PASSWORD),
                "Delay",
                (quality, packets),
                4,
            )
            .await;
            println!(
                "{}",
                measured.line(&format!(
                    "{quality:?}, {}, this machine",
                    packets_words(quality, packets)
                ))
            );
        }
    }
}

/// The same through a server somewhere else, for whoever has one to
/// measure against. `HERMOD_DELAY_DIR` names a folder with two files:
/// `server.txt`, the server as it is typed at login, and
/// `kim-sam-passwords.txt`, with a line `kim PASSWORD` and a line
/// `sam PASSWORD` for two accounts there. Nothing from either file is
/// printed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server of your own and two accounts on it"]
async fn the_delay_through_a_server_elsewhere() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let dir = std::path::PathBuf::from(
        std::env::var("HERMOD_DELAY_DIR").expect("HERMOD_DELAY_DIR is not set"),
    );
    let server = std::fs::read_to_string(dir.join("server.txt")).expect("no server.txt");
    let server = server.trim();
    let passwords =
        std::fs::read_to_string(dir.join("kim-sam-passwords.txt")).expect("no passwords file");
    let password = |name: &str| {
        passwords
            .lines()
            .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(' '))
            .map(|password| password.trim().to_string())
            .unwrap_or_else(|| panic!("no line for {name} in the passwords file"))
    };
    let (kim, sam) = (password("kim"), password("sam"));
    let wanted = std::env::var("HERMOD_DELAY_QUALITY").ok();
    for quality in QualityChoice::ALL {
        let name = format!("{quality:?}");
        let chosen = match &wanted {
            Some(wanted) => wanted
                .split(',')
                .any(|w| w.trim().eq_ignore_ascii_case(&name)),
            None => quality == QualityChoice::Standard,
        };
        if !chosen {
            continue;
        }
        for packets in lengths(quality) {
            // A channel of this run's own.
            let channel = format!("Delay{}", rand::random::<u32>() % 1_000_000);
            let measured = measure(
                server,
                ("kim", &kim),
                ("sam", &sam),
                &channel,
                (quality, packets),
                4,
            )
            .await;
            println!(
                "{}",
                measured.line(&format!(
                    "{name}, {}, test server",
                    packets_words(quality, packets)
                ))
            );
            println!("    chosen by the app: {:?}", measured.asked);
        }
    }
}
