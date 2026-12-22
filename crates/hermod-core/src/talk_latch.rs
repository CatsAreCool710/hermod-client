//! The talk key's presses and releases, turned into starting, stopping
//! and locking a turn. Holding talks, with optional double-tap locking,
//! or each press starts or stops. Shared by desktop, Android
//! and the terminal UI, and kept apart from them so it can be tested.

use hermod_proto::Target;
use std::time::{Duration, Instant};

/// What pressing the talk key does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Talk while held. If enabled, a double tap keeps the turn on.
    #[default]
    Hold,
    /// Press to start, press again to stop.
    Toggle,
}

impl Mode {
    pub fn from_saved(saved: &str) -> Mode {
        if saved == "toggle" {
            Mode::Toggle
        } else {
            Mode::Hold
        }
    }

    pub fn saved(self) -> &'static str {
        match self {
            Mode::Hold => "hold",
            Mode::Toggle => "toggle",
        }
    }
}

/// A longer interval would keep the microphone open too long after release.
pub const MAX_KEY_MS: u16 = 1000;

pub fn key_interval(ms: u16) -> Duration {
    if ms <= MAX_KEY_MS {
        Duration::from_millis(ms.into())
    } else {
        Duration::ZERO
    }
}

/// What the app does about a talk key press or release.
#[derive(Debug, PartialEq, Eq)]
pub enum Do {
    Start,
    Stop,
    /// A double tap: the turn stays on after the key is let go.
    Lock,
    /// Cancel the release timer and keep holding the same grant.
    Resume,
    /// Keep the live turn until the later of the two deadlines.
    Wait,
    Nothing,
}

/// The talk key's presses and releases, turned into starting, stopping
/// and locking. Kept apart from the window so it can be tested.
#[derive(Debug, Default)]
pub struct Latch {
    down_at: Option<Instant>,
    /// Commands and their final Talking events have the same order. An
    /// earlier release may still be on its way back when the next key goes down.
    canceled_turns: usize,
    key: Option<(bool, Option<Target>)>,
    // First deadline locks on a second press. The second ends capture.
    waiting_until: Option<(Instant, Instant)>,
    locked: bool,
}

impl Latch {
    /// Forgets any tap or lock: the turn ended some other way.
    pub fn reset(&mut self) {
        *self = Latch::default();
    }

    /// A double tap keeps the turn on.
    pub fn locked(&self) -> bool {
        self.locked
    }

    /// Never pair taps across local and global keys or across conversations.
    pub fn key_down(
        &mut self,
        mode: Mode,
        talking: bool,
        now: Instant,
        global: bool,
        target: Option<Target>,
    ) -> Do {
        let key = (global, target);
        if self.key.as_ref() != Some(&key) {
            self.waiting_until = None;
        }
        let action = self.down(mode, talking, now);
        self.key = Some(key);
        action
    }

    /// Drain the final event of a canceled press without clearing a later
    /// press. A grant already in the app's queue belongs to the old one too.
    pub fn accepts_turn(&mut self, on: bool) -> bool {
        if self.canceled_turns > 0 {
            if !on {
                self.canceled_turns -= 1;
            }
            return false;
        }
        if !on {
            self.reset();
        }
        true
    }

    pub fn down(&mut self, mode: Mode, talking: bool, now: Instant) -> Do {
        if mode == Mode::Toggle {
            self.reset();
            return if talking { Do::Stop } else { Do::Start };
        }
        if let Some((lock, end)) = self.waiting_until.take()
            && talking
        {
            if now < lock {
                return self.lock_turn(true);
            }
            if now < end {
                self.down_at = Some(now);
                return Do::Resume;
            }
        }
        self.down_at = None;
        self.locked = false;
        if talking {
            return Do::Stop;
        }
        self.down_at = Some(now);
        Do::Start
    }

    /// An explicit gesture may keep a live turn, even when timed locking is off.
    pub fn lock_turn(&mut self, live: bool) -> Do {
        if !live || self.locked {
            return Do::Nothing;
        }
        self.down_at = None;
        self.waiting_until = None;
        self.locked = true;
        Do::Lock
    }

    /// Only a granted turn may continue after key up. Lock time starts on
    /// press, release time starts on release. They overlap, never add.
    pub fn up(
        &mut self,
        mode: Mode,
        live: bool,
        now: Instant,
        interval: Duration,
        release: Duration,
    ) -> Do {
        if mode == Mode::Toggle || self.locked {
            return Do::Nothing;
        }
        let Some(start) = self.down_at.take() else {
            return Do::Nothing;
        };
        if !live {
            self.canceled_turns += 1;
            return Do::Stop;
        }
        let lock = start + interval;
        let end = lock.max(now + release);
        if end <= now {
            return Do::Stop;
        }
        self.waiting_until = Some((lock, end));
        Do::Wait
    }

    pub fn waiting(&self) -> bool {
        self.waiting_until.is_some()
    }

    pub fn wait_left(&self, now: Instant) -> Duration {
        self.waiting_until.map_or(Duration::ZERO, |(_, end)| {
            end.saturating_duration_since(now)
        })
    }

    /// The release timer expired with no second press.
    pub fn wait_over(&mut self) -> Do {
        if self.waiting_until.take().is_some() {
            Do::Stop
        } else {
            Do::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn release_after_a_hold_continues_the_same_grant_without_locking() {
        let mut key = Latch::default();
        let t = Instant::now();
        assert_eq!(key.down(Mode::Hold, false, t), Do::Start);
        assert_eq!(
            key.up(Mode::Hold, true, t + ms(500), ms(200), ms(150)),
            Do::Wait
        );
        assert_eq!(key.wait_left(t + ms(501)), ms(149));
        assert_eq!(key.down(Mode::Hold, true, t + ms(580)), Do::Resume);
        assert!(!key.locked() && !key.waiting());
        assert_eq!(key.wait_over(), Do::Nothing);
        assert_eq!(
            key.up(Mode::Hold, true, t + ms(860), ms(200), ms(150)),
            Do::Wait
        );
        assert_eq!(key.wait_left(t + ms(1010)), Duration::ZERO);
        assert_eq!(key.wait_over(), Do::Stop);
        assert_eq!(key.wait_over(), Do::Nothing);
    }

    #[test]
    fn release_delay_and_lock_overlap_and_never_extend_an_ungranted_turn() {
        let t = Instant::now();
        for (delay, wait) in [(50, 160), (300, 300)] {
            let mut key = Latch::default();
            assert_eq!(key.down(Mode::Hold, false, t), Do::Start);
            assert_eq!(
                key.up(Mode::Hold, true, t + ms(40), ms(200), ms(delay)),
                Do::Wait
            );
            assert_eq!(key.wait_left(t + ms(40)), ms(wait));
            assert_eq!(key.down(Mode::Hold, true, t + ms(199)), Do::Lock);
            assert_eq!(key.wait_over(), Do::Nothing);
        }
        let mut key = Latch::default();
        key.down(Mode::Hold, false, t);
        assert_eq!(
            key.up(Mode::Hold, false, t + ms(40), ms(200), ms(150)),
            Do::Stop
        );
        assert!(!key.waiting());
        assert!(!key.accepts_turn(true));
        assert!(!key.accepts_turn(false));
        key.down(Mode::Hold, false, t);
        assert_eq!(
            key.up(Mode::Hold, true, t, Duration::ZERO, ms(200)),
            Do::Wait
        );
        key.reset();
        assert_eq!(key.wait_over(), Do::Nothing);
    }

    #[test]
    fn desktop_lock_times_the_two_presses_and_keeps_one_grant() {
        let t = Instant::now();
        for (interval, up, second) in [(200, 80, 199), (450, 220, 380)] {
            let mut key = Latch::default();
            assert_eq!(key.down(Mode::Hold, false, t), Do::Start);
            assert!(key.accepts_turn(true));
            assert_eq!(
                key.up(Mode::Hold, true, t + ms(up), ms(interval), Duration::ZERO),
                Do::Wait
            );
            assert_eq!(key.wait_left(t + ms(up)), ms(interval - up));
            assert_eq!(key.down(Mode::Hold, true, t + ms(second)), Do::Lock);
            assert_eq!(
                key.up(
                    Mode::Hold,
                    true,
                    t + ms(second + 10),
                    ms(interval),
                    Duration::ZERO
                ),
                Do::Nothing
            );
            assert_eq!(key.wait_over(), Do::Nothing);
            assert!(key.locked());
            assert_eq!(key.down(Mode::Hold, true, t + ms(second + 50)), Do::Stop);
        }
    }

    #[test]
    fn desktop_release_without_a_grant_never_locks_a_later_request() {
        let t = Instant::now();
        let mut key = Latch::default();
        assert_eq!(key.down(Mode::Hold, false, t), Do::Start);
        assert_eq!(
            key.up(Mode::Hold, false, t + ms(40), ms(200), Duration::ZERO),
            Do::Stop
        );
        assert_eq!(key.down(Mode::Hold, false, t + ms(120)), Do::Start);
        assert!(!key.locked());
        assert!(!key.accepts_turn(true)); // first press, already canceled
        assert!(!key.accepts_turn(false));
        assert!(key.accepts_turn(true));
        assert!(!key.locked());
        assert_eq!(
            key.up(Mode::Hold, true, t + ms(350), ms(200), Duration::ZERO),
            Do::Stop
        );
    }

    #[test]
    fn desktop_zero_disables_lock_and_a_late_timer_does_not_extend_it() {
        let t = Instant::now();
        let mut key = Latch::default();
        key.down(Mode::Hold, false, t);
        assert_eq!(
            key.up(Mode::Hold, true, t, Duration::ZERO, Duration::ZERO),
            Do::Stop
        );
        assert_eq!(key.wait_over(), Do::Nothing);
        key.down(Mode::Hold, false, t);
        assert_eq!(
            key.up(Mode::Hold, true, t + ms(180), ms(200), Duration::ZERO),
            Do::Wait
        );
        assert_eq!(key.wait_left(t + ms(200)), Duration::ZERO);
        assert_eq!(key.down(Mode::Hold, true, t + ms(200)), Do::Stop);
        assert!(!key.locked());
    }

    #[test]
    fn a_quick_release_before_the_floor_cancels_without_waiting_for_a_second_tap() {
        let t = Instant::now();
        let mut l = Latch::default();
        assert_eq!(l.down(Mode::Hold, false, t), Do::Start);
        assert_eq!(
            l.up(Mode::Hold, false, t + ms(20), ms(200), Duration::ZERO),
            Do::Stop
        );
        assert_eq!(l.wait_over(), Do::Nothing);
        assert!(!l.locked());
    }

    #[test]
    fn two_ungranted_taps_cancel_both_requests() {
        let mut key = Latch::default();
        let t = Instant::now();
        assert_eq!(key.down(Mode::Hold, false, t), Do::Start);
        assert_eq!(
            key.up(Mode::Hold, false, t + ms(40), ms(200), Duration::ZERO),
            Do::Stop
        );
        assert!(!key.locked());
        assert_eq!(key.down(Mode::Hold, false, t + ms(130)), Do::Start);
        assert!(!key.locked());
        assert_eq!(
            key.up(Mode::Hold, false, t + ms(165), ms(200), Duration::ZERO),
            Do::Stop
        );
        for _ in 0..2 {
            assert!(!key.accepts_turn(true));
            assert!(!key.accepts_turn(false));
        }
        assert_eq!(key.wait_over(), Do::Nothing);
        assert_eq!(key.down(Mode::Hold, true, t + ms(500)), Do::Stop);
        assert!(!key.locked());
    }

    #[test]
    fn a_late_first_grant_or_stop_does_not_answer_the_second_tap() {
        for first_finished in [true, false] {
            let mut key = Latch::default();
            let t = Instant::now();
            assert_eq!(key.down(Mode::Hold, false, t), Do::Start);
            assert_eq!(
                key.up(Mode::Hold, false, t + ms(35), ms(200), Duration::ZERO),
                Do::Stop
            );
            if first_finished {
                assert!(!key.accepts_turn(false));
            }
            assert_eq!(key.down(Mode::Hold, false, t + ms(60)), Do::Start);
            if !first_finished {
                assert!(!key.accepts_turn(true));
                assert!(!key.accepts_turn(false));
            }
            assert!(!key.locked());
            assert!(key.accepts_turn(true));
            assert_eq!(
                key.up(Mode::Hold, true, t + ms(100), ms(200), Duration::ZERO),
                Do::Wait
            );
            assert_eq!(key.down(Mode::Hold, true, t + ms(150)), Do::Lock);
            assert!(key.locked());
            assert!(key.accepts_turn(false));
            assert!(!key.locked());
        }
    }

    #[test]
    fn no_lock_for_a_late_tap_a_different_key_a_different_target_or_a_refusal() {
        for (gap, global, channel) in [(200, false, "Den"), (40, true, "Den"), (40, false, "Lobby")]
        {
            let t = Instant::now();
            let mut key = Latch::default();
            let room = |name: &str| Some(Target::Channel(name.into()));
            key.key_down(Mode::Hold, false, t, false, room("Den"));
            assert_eq!(
                key.up(Mode::Hold, true, t + ms(20), ms(200), Duration::ZERO),
                Do::Wait
            );
            assert_eq!(
                key.key_down(Mode::Hold, true, t + ms(20 + gap), global, room(channel)),
                Do::Stop
            );
            assert!(!key.locked());
        }
        let t = Instant::now();
        let mut key = Latch::default();
        key.down(Mode::Hold, false, t);
        assert!(key.accepts_turn(false));
        assert_eq!(
            key.up(Mode::Hold, false, t + ms(10), ms(200), Duration::ZERO),
            Do::Nothing
        );
        assert_eq!(key.down(Mode::Hold, false, t + ms(20)), Do::Start);
        assert!(!key.locked());
    }

    #[test]
    fn holding_talks_until_let_go() {
        let t = Instant::now();
        let mut l = Latch::default();
        assert_eq!(l.down(Mode::Hold, false, t), Do::Start);
        assert_eq!(
            l.up(Mode::Hold, true, t + ms(900), ms(200), Duration::ZERO),
            Do::Stop
        );
    }

    #[test]
    fn a_double_tap_locks_and_the_next_press_stops() {
        let t = Instant::now();
        let mut l = Latch::default();
        assert_eq!(l.down(Mode::Hold, false, t), Do::Start);
        assert_eq!(
            l.up(Mode::Hold, true, t + ms(80), ms(200), Duration::ZERO),
            Do::Wait
        );
        assert_eq!(l.down(Mode::Hold, true, t + ms(150)), Do::Lock);
        assert_eq!(
            l.up(Mode::Hold, true, t + ms(220), ms(200), Duration::ZERO),
            Do::Nothing
        );
        assert_eq!(l.wait_over(), Do::Nothing);
        assert!(l.locked());
        assert_eq!(l.down(Mode::Hold, true, t + ms(5000)), Do::Stop);
        assert_eq!(
            l.up(Mode::Hold, true, t + ms(5100), ms(200), Duration::ZERO),
            Do::Nothing
        );
        assert!(!l.locked());
    }

    #[test]
    fn a_single_quick_tap_stops_after_the_wait() {
        let t = Instant::now();
        let mut l = Latch::default();
        l.down(Mode::Hold, false, t);
        assert_eq!(
            l.up(Mode::Hold, true, t + ms(80), ms(200), Duration::ZERO),
            Do::Wait
        );
        assert_eq!(l.wait_over(), Do::Stop);
        assert_eq!(l.down(Mode::Hold, false, t + ms(600)), Do::Start);
    }

    #[test]
    fn a_lock_whose_turn_ended_elsewhere_starts_again_on_one_press() {
        let t = Instant::now();
        let mut l = Latch::default();
        l.down(Mode::Hold, false, t);
        l.up(Mode::Hold, true, t + ms(50), ms(200), Duration::ZERO);
        l.down(Mode::Hold, true, t + ms(100));
        assert_eq!(l.down(Mode::Hold, false, t + ms(9000)), Do::Start);
    }

    #[test]
    fn toggle_starts_and_stops_on_presses_alone() {
        let t = Instant::now();
        let mut l = Latch::default();
        assert_eq!(l.down(Mode::Toggle, false, t), Do::Start);
        assert_eq!(
            l.up(Mode::Toggle, true, t + ms(50), ms(200), Duration::ZERO),
            Do::Nothing
        );
        assert_eq!(l.down(Mode::Toggle, true, t + ms(3000)), Do::Stop);
        assert_eq!(
            l.up(Mode::Toggle, true, t + ms(3050), ms(200), Duration::ZERO),
            Do::Nothing
        );
        assert_eq!(Mode::from_saved(Mode::Toggle.saved()), Mode::Toggle);
        assert_eq!(Mode::from_saved("anything else"), Mode::Hold);
    }
}
