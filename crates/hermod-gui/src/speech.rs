//! Speaks events through the user's screen reader, using the `tts` crate:
//! on Windows that goes through Tolk to NVDA, JAWS and others; on Linux
//! through Speech Dispatcher. On macOS VoiceOver says them, as
//! announcements; without VoiceOver the system voice does, only if the
//! person turned that on.

use std::time::{Duration, Instant};

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tts::{Tts, UtteranceId};

type Receipt = Box<dyn FnOnce() + Send>;

/// Only a successful end for a line we queued can mark it read.
/// If a backend stops answering, drop old receipts conservatively.
struct Receipts<K>(Mutex<VecDeque<(K, Receipt)>>);

impl<K> Default for Receipts<K> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<K: PartialEq> Receipts<K> {
    fn watch(&self, id: Option<K>, done: impl FnOnce() + Send + 'static) {
        let Some(id) = id else { return };
        let mut pending = self.0.lock().unwrap();
        if pending.len() >= 256 {
            pending.pop_front();
        }
        pending.push_back((id, Box::new(done)));
    }

    fn finish(&self, id: K, completed: bool) {
        let mut pending = self.0.lock().unwrap();
        if let Some(at) = pending.iter().position(|(key, _)| *key == id)
            && let Some((_, done)) = pending.remove(at)
            && completed
        {
            drop(pending);
            done();
        }
    }
}

fn receipts(tts: &Tts) -> Option<Arc<Receipts<UtteranceId>>> {
    let pending = Arc::new(Receipts::default());
    let stopped = pending.clone();
    let ended = pending.clone();
    tts.on_utterance_stop(Some(Box::new(move |id| stopped.finish(id, false))))
        .ok()?;
    tts.on_utterance_end(Some(Box::new(move |id| ended.finish(id, true))))
        .ok()?;
    Some(pending)
}

pub struct Speech {
    tts: Option<Tts>,
    pending: Option<Arc<Receipts<UtteranceId>>>,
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
        let tts = Tts::default().ok();
        Speech {
            pending: tts.as_ref().and_then(receipts),
            tts,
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
        self.queue(text);
    }

    pub fn read_aloud(&mut self, text: &str, done: impl FnOnce() + Send + 'static) {
        let id = self.queue(text);
        if let Some(pending) = &self.pending {
            pending.watch(id, done);
        }
    }

    fn queue(&mut self, text: &str) -> Option<UtteranceId> {
        if !self.enabled {
            return None;
        }
        let text = crate::keys::text(text);
        let text: &str = &text;
        self.recent.push((Instant::now(), text.to_string()));
        speak(&mut self.tts, self.system_voice, text)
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
fn speak(tts: &mut Option<Tts>, system_voice: bool, text: &str) -> Option<UtteranceId> {
    #[cfg(target_os = "macos")]
    {
        if crate::mac::voiceover_running() {
            crate::mac::announce(text);
            return None;
        }
        if !system_voice {
            return None;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = system_voice;
    tts.as_mut()?.speak(text, false).ok().flatten()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_aloud_needs_completion_of_that_line() {
        let mut silent = Speech {
            tts: None,
            pending: Some(Arc::new(Receipts::default())),
            enabled: false,
            system_voice: false,
            recent: Vec::new(),
        };
        silent.read_aloud("hello", || panic!("disabled speech marked an item read"));
        assert!(silent.recent.is_empty());
        assert!(
            silent
                .pending
                .as_ref()
                .unwrap()
                .0
                .lock()
                .unwrap()
                .is_empty()
        );
        let pending = Receipts::<u64>::default();
        let (tx, rx) = std::sync::mpsc::channel();
        for (id, item) in [(None, 1), (Some(2), 2), (Some(3), 3)] {
            let tx = tx.clone();
            pending.watch(id, move || tx.send(item).unwrap());
        }
        // Disabled output, a failed handoff and screen readers that
        // give no ID cannot produce receipts. Neither can interruption.
        pending.finish(2, false);
        pending.finish(2, true);
        pending.finish(1, true);
        assert!(rx.try_recv().is_err());
        pending.finish(3, true);
        pending.finish(3, true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [3]);
    }
}
