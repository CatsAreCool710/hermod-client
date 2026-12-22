//! Automatic voice quality and packet length: where a connection that
//! does badly brings a talk, and when it comes back.
//!
//! The choice goes by measurements of the network only: packets lost,
//! the round trip and how much it varies, how fast the connection takes
//! data, and sends that took long. Nothing of the sound is looked at, so
//! what is said never changes a packet's size or length
//! (the protocol's `encryption.md`, Limits).
//!
//! The engine measures about once a second while your voice goes out
//! ([`crate::transport::TurnHealth`]) and hands each [`Window`] to
//! [`Adapt::window`]. One poor window is a step down the [`ladder`]:
//! longer packets first, then lower qualities. A step back up takes
//! ten good measurements in a row, and twice as long each time a step up was
//! followed by a poor window soon after, so the choice does not go back
//! and forth on a connection that only just carries the step above.

use crate::audio::{PacketLength, Quality};
use crate::audio_settings::{PacketsChoice, QualityChoice};
use std::time::Duration;

/// What was measured while about a second of a talk went out.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Window {
    /// Packets of voice handed to the network.
    pub sends: u32,
    /// Those that took long to hand over: TCP is backed up.
    pub slow: u32,
    /// Over QUIC, its packets lost and sent meanwhile.
    pub lost: u64,
    pub sent: u64,
    /// Over QUIC, the round trip at the end.
    pub rtt: Option<Duration>,
    /// Over QUIC, how much more data the connection takes than was
    /// sent: the congestion window over the round trip, as bytes a
    /// second, divided by the bytes a second that went out.
    pub room: Option<f64>,
}

/// How the connection did in a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// It did not keep up.
    Poor,
    /// Neither.
    Fair,
    /// It would carry more.
    Good,
}

/// Fewer packets of voice than this say too little to judge by.
pub(crate) const LEAST_SENDS: u32 = 10;
/// More than this share of packets lost, or of sends slow, is poor.
const POOR_SHARE: f64 = 0.05;
/// No more than this share lost is good.
const GOOD_SHARE: f64 = 0.01;
/// A round trip longer than this is poor, and one no longer than
/// [`GOOD_RTT`] good.
const POOR_RTT: Duration = Duration::from_millis(500);
const GOOD_RTT: Duration = Duration::from_millis(250);
/// The round trip varying by more than this from second to second is
/// poor, and by no more than [`GOOD_JITTER_MS`] good.
const POOR_JITTER_MS: f64 = 40.0;
const GOOD_JITTER_MS: f64 = 15.0;
/// A connection that takes less than this many times what is sent is
/// poor, and one that takes [`GOOD_ROOM`] times good: the step above
/// sends up to twice as much.
const POOR_ROOM: f64 = 1.25;
const GOOD_ROOM: f64 = 3.0;

/// Good windows in a row before the first step back up. A window
/// can span short turns or end early when a turn ends.
const RISE_AFTER: u32 = 10;
/// The most a failed step up makes the next one wait, in windows.
const MOST_RISE_AFTER: u32 = 80;
/// A poor window within this many of a step up means the step was too
/// much.
const PROBE: u32 = 5;

/// Which way the choice went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Moved {
    Down,
    Up,
}

/// Where the connection has brought our talks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Adapt {
    /// Steps down the ladder from its top.
    level: usize,
    /// Good windows in a row.
    good: u32,
    /// Good windows in a row that a step up takes.
    rise_after: u32,
    /// Windows since the last step up, while it is on trial.
    since_rise: Option<u32>,
    /// The window after a step is not judged: part of it went out
    /// before the step.
    skip: bool,
    last_rtt: Option<Duration>,
    /// How much the round trip has varied from window to window, in
    /// ms, smoothed.
    jitter_ms: f64,
}

impl Default for Adapt {
    fn default() -> Self {
        Adapt {
            level: 0,
            good: 0,
            rise_after: RISE_AFTER,
            since_rise: None,
            skip: false,
            last_rtt: None,
            jitter_ms: 0.0,
        }
    }
}

impl Adapt {
    /// Steps down the ladder from its top.
    pub(crate) fn level(&self) -> usize {
        self.level
    }

    /// How the connection did in `w`; none where too little was sent
    /// to tell.
    fn verdict(&mut self, w: &Window) -> Option<Verdict> {
        if let Some(rtt) = w.rtt {
            if let Some(last) = self.last_rtt {
                let change = rtt.abs_diff(last).as_secs_f64() * 1000.0;
                self.jitter_ms += (change - self.jitter_ms) / 4.0;
            }
            self.last_rtt = Some(rtt);
        }
        if w.sends < LEAST_SENDS {
            return None;
        }
        let slow = f64::from(w.slow) / f64::from(w.sends);
        let lost = w.lost as f64 / w.sent.max(1) as f64;
        let poor = slow > POOR_SHARE
            || lost > POOR_SHARE
            || w.rtt.is_some_and(|rtt| rtt > POOR_RTT)
            || self.jitter_ms > POOR_JITTER_MS
            || w.room.is_some_and(|room| room < POOR_ROOM);
        let good = w.slow == 0
            && lost <= GOOD_SHARE
            && w.rtt.is_none_or(|rtt| rtt <= GOOD_RTT)
            && self.jitter_ms <= GOOD_JITTER_MS
            && w.room.is_none_or(|room| room >= GOOD_ROOM);
        Some(match (poor, good) {
            (true, _) => Verdict::Poor,
            (false, true) => Verdict::Good,
            (false, false) => Verdict::Fair,
        })
    }

    /// Takes a window's measurements, on a ladder of `rungs` steps.
    /// Says which way the choice went, if it did.
    pub(crate) fn window(&mut self, w: &Window, rungs: usize) -> Option<Moved> {
        let verdict = self.verdict(w)?;
        self.level = self.level.min(rungs.saturating_sub(1));
        if std::mem::take(&mut self.skip) {
            return None;
        }
        match verdict {
            Verdict::Poor => {
                self.good = 0;
                if self.since_rise.take().is_some() {
                    self.rise_after = (self.rise_after * 2).min(MOST_RISE_AFTER);
                }
                if self.level + 1 < rungs {
                    self.level += 1;
                    self.skip = true;
                    return Some(Moved::Down);
                }
            }
            Verdict::Fair => {
                self.good = 0;
                self.on_trial();
            }
            Verdict::Good => {
                self.good += 1;
                self.on_trial();
                if self.level > 0 && self.good >= self.rise_after {
                    self.level -= 1;
                    self.good = 0;
                    self.since_rise = Some(0);
                    self.skip = true;
                    return Some(Moved::Up);
                }
            }
        }
        None
    }

    /// A window without trouble since a step up: after [`PROBE`] of
    /// them the step has held, and the next one takes no longer than
    /// the first did.
    fn on_trial(&mut self) {
        if let Some(n) = &mut self.since_rise {
            *n += 1;
            if *n >= PROBE {
                self.since_rise = None;
                self.rise_after = RISE_AFTER;
            }
        }
    }
}

/// The steps a connection that does badly brings a talk down, from the
/// top, for what the settings leave to the app. Each step takes less
/// data than the one above it.
///
/// With both automatic: standard quality in 10 ms packets, then in
/// 20 ms ones, then in 40 ms ones, then the lower qualities, each in
/// the packets it has (low and very low in 60 ms, ultra low in 120,
/// minimal in 240). With only the packets automatic: the quality
/// chosen, in each length it has, shortest first. With only the
/// quality automatic: standard in the packets chosen, then the lower
/// qualities. With neither: the one choice.
///
/// Medium is not a step. Each of its packets carries the one before
/// it too, so it takes the same data as standard in 40 ms packets, and
/// is less clear: it is for a person to choose, for a connection that
/// loses packets and is not short of room.
pub(crate) fn ladder(
    quality: QualityChoice,
    packets: PacketsChoice,
) -> Vec<(Quality, PacketLength)> {
    const BELOW: [Quality; 4] = [
        Quality::Low,
        Quality::VeryLow,
        Quality::UltraLow,
        Quality::Minimal,
    ];
    // The lengths a quality has, shortest first.
    let lengths = |q: Quality| {
        let mut steps: Vec<(Quality, PacketLength)> = Vec::new();
        for length in PacketLength::ALL {
            if steps
                .last()
                .is_none_or(|(_, l)| q.packet_ms(*l) != q.packet_ms(length))
            {
                steps.push((q, length));
            }
        }
        steps
    };
    match (quality.fixed(), packets.fixed()) {
        (None, None) => {
            let mut steps = lengths(Quality::Standard);
            steps.extend(BELOW.map(|q| (q, PacketLength::Ms40)));
            steps
        }
        (None, Some(length)) => std::iter::once(Quality::Standard)
            .chain(BELOW)
            .map(|q| (q, length))
            .collect(),
        (Some(q), None) => lengths(q),
        (Some(q), Some(length)) => vec![(q, length)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A second of talk in 10 ms packets over QUIC on a connection
    /// that does well.
    fn fine() -> Window {
        Window {
            sends: 100,
            slow: 0,
            lost: 0,
            sent: 120,
            rtt: Some(ms(40)),
            room: Some(10.0),
        }
    }

    fn losing() -> Window {
        Window { lost: 12, ..fine() }
    }

    #[test]
    fn a_window_is_judged_by_the_network_alone() {
        let verdict = |w: Window| Adapt::default().verdict(&w);
        assert_eq!(verdict(fine()), Some(Verdict::Good));
        // Too short a talk says nothing.
        assert_eq!(
            verdict(Window {
                sends: 5,
                ..losing()
            }),
            None
        );
        // Over the WebSocket there is only how long sends took.
        let ws = Window {
            sends: 100,
            ..Window::default()
        };
        assert_eq!(verdict(ws), Some(Verdict::Good));
        assert_eq!(verdict(Window { slow: 3, ..ws }), Some(Verdict::Fair));
        assert_eq!(verdict(Window { slow: 10, ..ws }), Some(Verdict::Poor));
        // Over QUIC: packets lost, the round trip, and how fast the
        // connection takes data.
        assert_eq!(verdict(losing()), Some(Verdict::Poor));
        assert_eq!(verdict(Window { lost: 3, ..fine() }), Some(Verdict::Fair));
        assert_eq!(
            verdict(Window {
                rtt: Some(ms(700)),
                ..fine()
            }),
            Some(Verdict::Poor)
        );
        assert_eq!(
            verdict(Window {
                rtt: Some(ms(300)),
                ..fine()
            }),
            Some(Verdict::Fair)
        );
        assert_eq!(
            verdict(Window {
                room: Some(1.1),
                ..fine()
            }),
            Some(Verdict::Poor)
        );
        assert_eq!(
            verdict(Window {
                room: Some(2.0),
                ..fine()
            }),
            Some(Verdict::Fair)
        );
    }

    #[test]
    fn a_round_trip_that_jumps_about_is_poor() {
        let mut adapt = Adapt::default();
        let at = |n| Window {
            rtt: Some(ms(n)),
            ..fine()
        };
        assert_eq!(adapt.verdict(&at(40)), Some(Verdict::Good));
        // Steady, even where it is long: good.
        assert_eq!(adapt.verdict(&at(45)), Some(Verdict::Good));
        // From 45 to 245 ms and back, second after second.
        assert_eq!(adapt.verdict(&at(245)), Some(Verdict::Poor));
        assert_eq!(adapt.verdict(&at(45)), Some(Verdict::Poor));
        // It settles, and so does the verdict.
        let settled: Vec<_> = (0..12).filter_map(|_| adapt.verdict(&at(45))).collect();
        assert_eq!(settled.last(), Some(&Verdict::Good));
        assert!(settled.contains(&Verdict::Fair));
    }

    #[test]
    fn loss_brings_longer_packets_and_ten_good_seconds_bring_short_ones_back() {
        let mut adapt = Adapt::default();
        let rungs = 4;
        // A connection that does well stays at the top.
        for _ in 0..30 {
            assert_eq!(adapt.window(&fine(), rungs), None);
        }
        assert_eq!(adapt.level(), 0);
        // It starts to lose packets: a step down at once, and none for
        // the window after, which is partly from before the step.
        assert_eq!(adapt.window(&losing(), rungs), Some(Moved::Down));
        assert_eq!(adapt.window(&losing(), rungs), None);
        assert_eq!(adapt.level(), 1);
        // It goes on losing: down again, to the bottom and no further.
        let mut moves = 0;
        for _ in 0..20 {
            moves += usize::from(adapt.window(&losing(), rungs) == Some(Moved::Down));
        }
        assert_eq!((moves, adapt.level()), (2, 3));
        // It recovers: a step up for every ten good seconds, and a
        // window after each that is not judged.
        let mut ups = Vec::new();
        for second in 1..=40 {
            if adapt.window(&fine(), rungs) == Some(Moved::Up) {
                ups.push(second);
            }
        }
        assert_eq!(ups, [10, 21, 32]);
        assert_eq!(adapt.level(), 0);
    }

    #[test]
    fn a_step_up_that_fails_makes_the_next_one_wait_longer() {
        let mut adapt = Adapt::default();
        let rungs = 2;
        adapt.window(&losing(), rungs);
        // How many good seconds until the step up.
        let rise = |adapt: &mut Adapt| {
            (1..)
                .find(|_| adapt.window(&fine(), rungs) == Some(Moved::Up))
                .unwrap()
        };
        // The step above is too much every time: the connection loses
        // packets two seconds after each step up. The waits double, up
        // to 80 seconds.
        let mut waits = Vec::new();
        for _ in 0..6 {
            waits.push(rise(&mut adapt));
            adapt.window(&fine(), rungs);
            assert_eq!(adapt.window(&losing(), rungs), Some(Moved::Down));
        }
        assert_eq!(waits, [11, 21, 41, 81, 81, 81]);
        // A step that holds for five seconds puts the wait back.
        rise(&mut adapt);
        for _ in 0..6 {
            adapt.window(&fine(), rungs);
        }
        assert_eq!(adapt.window(&losing(), rungs), Some(Moved::Down));
        assert_eq!(rise(&mut adapt), 11);
    }

    #[test]
    fn neither_good_nor_poor_changes_nothing() {
        let mut adapt = Adapt::default();
        adapt.window(&losing(), 4);
        adapt.window(&fine(), 4);
        let fair = Window { lost: 3, ..fine() };
        for _ in 0..100 {
            assert_eq!(adapt.window(&fair, 4), None);
        }
        assert_eq!(adapt.level(), 1);
        // And the good seconds must be in a row.
        for _ in 0..5 {
            for _ in 0..9 {
                assert_eq!(adapt.window(&fine(), 4), None);
            }
            assert_eq!(adapt.window(&fair, 4), None);
        }
        assert_eq!(adapt.level(), 1);
    }

    #[test]
    fn a_shorter_ladder_brings_the_level_within_it() {
        let mut adapt = Adapt::default();
        for _ in 0..12 {
            adapt.window(&losing(), 6);
        }
        assert_eq!(adapt.level(), 5);
        // The settings changed to a choice with one step only.
        assert_eq!(adapt.window(&losing(), 1), None);
        assert_eq!(adapt.level(), 0);
    }

    #[test]
    fn the_ladder_is_what_the_settings_leave_to_the_app() {
        use PacketLength::{Ms10, Ms20, Ms40};
        let auto = PacketsChoice::Auto;
        let both = ladder(QualityChoice::Auto, auto);
        assert_eq!(
            both,
            [
                (Quality::Standard, Ms10),
                (Quality::Standard, Ms20),
                (Quality::Standard, Ms40),
                (Quality::Low, Ms40),
                (Quality::VeryLow, Ms40),
                (Quality::UltraLow, Ms40),
                (Quality::Minimal, Ms40),
            ]
        );
        // Every step takes less data than the one above.
        let costs = |steps: &[(Quality, PacketLength)]| -> Vec<u32> {
            steps.iter().map(|(q, l)| q.bytes_a_second(*l)).collect()
        };
        for steps in [
            both,
            ladder(QualityChoice::High, auto),
            ladder(QualityChoice::Uhq, auto),
            ladder(QualityChoice::Standard, auto),
            ladder(QualityChoice::Auto, PacketsChoice::Fixed(Ms10)),
            ladder(QualityChoice::Auto, PacketsChoice::Fixed(Ms20)),
            ladder(QualityChoice::Auto, PacketsChoice::Fixed(Ms40)),
        ] {
            assert!(costs(&steps).is_sorted_by(|a, b| a > b), "{steps:?}");
        }
        // Medium would not be a step down from standard in 40 ms
        // packets: it sends each packet twice.
        assert_eq!(
            Quality::Medium.bytes_a_second(Ms40),
            Quality::Standard.bytes_a_second(Ms40)
        );
        assert_eq!(
            ladder(QualityChoice::Uhq, auto),
            [(Quality::Uhq, Ms10), (Quality::Uhq, Ms20)]
        );
        // A quality kept to: only its packets step, through the
        // lengths it has.
        assert_eq!(
            ladder(QualityChoice::High, auto),
            [(Quality::High, Ms10), (Quality::High, Ms20)]
        );
        assert_eq!(
            ladder(QualityChoice::Standard, auto),
            [
                (Quality::Standard, Ms10),
                (Quality::Standard, Ms20),
                (Quality::Standard, Ms40)
            ]
        );
        for one in [
            QualityChoice::Medium,
            QualityChoice::Low,
            QualityChoice::VeryLow,
            QualityChoice::UltraLow,
            QualityChoice::Minimal,
        ] {
            assert_eq!(ladder(one, auto).len(), 1, "{one:?}");
        }
        // A length kept to: only the quality steps.
        let kept = ladder(QualityChoice::Auto, PacketsChoice::Fixed(Ms10));
        assert_eq!(kept.len(), 5);
        assert!(kept.iter().all(|(_, l)| *l == Ms10));
        // Both kept to: nothing to step.
        assert_eq!(
            ladder(QualityChoice::Standard, PacketsChoice::Fixed(Ms10)),
            [(Quality::Standard, Ms10)]
        );
    }
}
