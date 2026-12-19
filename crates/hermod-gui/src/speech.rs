//! Speaks events through the user's screen reader, using the `tts` crate:
//! on Windows that goes through Tolk to NVDA, JAWS and others; on Linux
//! through Speech Dispatcher. On macOS VoiceOver says them, as
//! announcements; without VoiceOver the system voice does, only if the
//! person turned that on.

use std::time::{Duration, Instant};

use tts::Tts;

pub struct Speech {
    tts: Option<Tts>,
    pub enabled: bool,
    /// On macOS, with VoiceOver off: speak with the system voice.
    pub system_voice: bool,
    /// What was said lately, to say again if the focus moves over it.
    recent: Vec<(Instant, String)>,
}

/// How far back [`Speech::focus_moved`] looks.
const RECENT: Duration = Duration::from_secs(3);
/// How long to wait for the screen reader to announce the new focus.
const SETTLE: Duration = Duration::from_millis(600);

impl Speech {
    pub fn new(enabled: bool) -> Self {
        Speech {
            tts: Tts::default().ok(),
            enabled,
            system_voice: false,
            recent: Vec::new(),
        }
    }

    /// Whether a screen reader is running, to pick the default for
    /// speaking events: on Windows as Tolk finds one, on Linux whether
    /// Orca is running, on macOS whether VoiceOver is on.
    pub fn screen_reader_running() -> bool {
        #[cfg(target_os = "macos")]
        return crate::mac::voiceover_running();
        #[cfg(not(target_os = "macos"))]
        {
            if cfg!(target_os = "linux") {
                return orca_running();
            }
            Tts::screen_reader_available()
        }
    }

    /// Queues `text` after anything already being said, so it does not cut
    /// off the screen reader reading the list.
    pub fn say(&mut self, text: &str) {
        if !self.enabled {
            return;
        }
        let text = crate::keys::text(text);
        let text: &str = &text;
        self.recent.push((Instant::now(), text.to_string()));
        speak(&mut self.tts, self.system_voice, text);
    }

    /// The app moved the focus, and the screen reader announcing it cuts
    /// off what was being said: once it has, say the last few messages
    /// again, so none is lost.
    pub fn focus_moved(&mut self) {
        self.recent.retain(|(at, _)| at.elapsed() < RECENT);
        if !self.enabled || self.recent.is_empty() {
            return;
        }
        let texts: Vec<String> = self.recent.drain(..).map(|(_, t)| t).collect();
        let system_voice = self.system_voice;
        std::thread::spawn(move || {
            std::thread::sleep(SETTLE);
            wxdragon::app::call_after(Box::new(move || {
                let mut tts = Tts::default().ok();
                for text in &texts {
                    speak(&mut tts, system_voice, text);
                }
            }));
            wxdragon::app::wake_up_idle();
        });
    }
}

/// Says `text` after anything already being said: through `tts`, or on
/// macOS as a VoiceOver announcement, or with VoiceOver off, the system
/// voice when `system_voice`.
fn speak(tts: &mut Option<Tts>, system_voice: bool, text: &str) {
    #[cfg(target_os = "macos")]
    {
        if crate::mac::voiceover_running() {
            crate::mac::announce(text);
            return;
        }
        if !system_voice {
            return;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = system_voice;
    if let Some(tts) = tts {
        let _ = tts.speak(text, false);
    }
}

/// Whether Orca, the Linux screen reader, is running: a process named
/// `orca` (Orca is a Python program, so its name is also looked for on
/// the command line).
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn orca_running() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    entries.flatten().any(|entry| {
        let dir = entry.path();
        let named = |file: &str| {
            std::fs::read(dir.join(file)).is_ok_and(|bytes| {
                bytes
                    .split(|b| *b == 0 || *b == b'\n')
                    .take(3)
                    .any(|part| part == b"orca" || part.ends_with(b"/orca"))
            })
        };
        named("comm") || named("cmdline")
    })
}
