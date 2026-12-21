//! Speaks events through the user's screen reader, using the `tts` crate:
//! on Windows that goes through Tolk to NVDA, JAWS and others; on Linux
//! through Speech Dispatcher. On macOS VoiceOver says them, as
//! announcements; without VoiceOver the system voice does, only if the
//! person turned that on.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tts::{Tts, UtteranceId};

type Receipt = Box<dyn FnOnce() + Send>;

/// A key local to one synthesizer. The backend's ID is opaque on
/// Apple platforms. Compare the identity of the utterance returned by
/// speak with the one in its callback, without retaining the object.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ReceiptId(u64);

impl From<UtteranceId> for ReceiptId {
    fn from(id: UtteranceId) -> Self {
        match id {
            #[cfg(target_os = "macos")]
            UtteranceId::AvFoundation(utterance) => Self(utterance.addr() as u64),
            #[cfg(windows)]
            UtteranceId::WinRt(value) => Self(value),
            #[cfg(target_os = "linux")]
            UtteranceId::SpeechDispatcher(value) => Self(value),
        }
    }
}

/// Only a successful end for a line we queued can mark it read.
/// If a backend stops answering, drop old receipts conservatively.
#[derive(Default)]
struct Receipts(Mutex<VecDeque<(ReceiptId, Receipt)>>);

impl Receipts {
    fn watch(&self, id: Option<ReceiptId>, done: impl FnOnce() + Send + 'static) {
        let Some(id) = id else { return };
        let mut pending = self.0.lock().unwrap();
        if pending.len() >= 256 {
            pending.pop_front();
        }
        pending.push_back((id, Box::new(done)));
    }

    fn finish(&self, id: ReceiptId, completed: bool) {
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

fn receipts(tts: &Tts) -> Option<Arc<Receipts>> {
    let pending = Arc::new(Receipts::default());
    let stopped = pending.clone();
    let ended = pending.clone();
    tts.on_utterance_stop(Some(Box::new(move |id| stopped.finish(id.into(), false))))
        .ok()?;
    tts.on_utterance_end(Some(Box::new(move |id| ended.finish(id.into(), true))))
        .ok()?;
    Some(pending)
}

pub struct Speech {
    tts: Option<Tts>,
    pending: Option<Arc<Receipts>>,
    pub enabled: bool,
    /// On macOS, with VoiceOver off: speak with the system voice.
    pub system_voice: bool,
    /// Only a deliberately repeated announcement needs to survive its delivery.
    /// Reading a message aloud never puts its contents here.
    recent: Option<String>,
}

impl Speech {
    pub fn new(enabled: bool) -> Self {
        let tts = Tts::default().ok();
        Speech {
            pending: tts.as_ref().and_then(receipts),
            tts,
            enabled,
            system_voice: false,
            recent: None,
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
        if self.enabled {
            self.recent = Some(crate::keys::text(text).into_owned());
        }
        self.queue(text);
    }

    pub fn clear(&mut self) {
        self.recent = None;
    }

    pub fn repeat(&mut self) {
        let text = self
            .recent
            .as_deref()
            .unwrap_or("No previous announcement.");
        speak(&mut self.tts, self.system_voice, text);
    }

    pub fn read_aloud(&mut self, text: &str, done: impl FnOnce() + Send + 'static) {
        let id = self.queue(text);
        if let Some(pending) = &self.pending {
            pending.watch(id.map(ReceiptId::from), done);
        }
    }

    fn queue(&mut self, text: &str) -> Option<UtteranceId> {
        if !self.enabled {
            return None;
        }
        let text = crate::keys::text(text);
        let text: &str = &text;

        speak(&mut self.tts, self.system_voice, text)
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
    fn feedback_retains_one_announcement_and_no_message() {
        let mut speech = Speech {
            tts: None,
            pending: None,
            enabled: true,
            system_voice: false,
            recent: None,
        };
        for i in 0..1024 {
            speech.say(&format!("Update {i}"));
        }
        speech.read_aloud("Hello", || panic!("no reader"));
        assert_eq!(speech.recent.as_deref(), Some("Update 1023"));
        speech.clear();
        assert!(speech.recent.is_none());
    }

    #[test]
    fn callbacks_match_their_own_line_even_when_they_arrive_out_of_order() {
        // Different callbacks can carry fresh wrappers for the same utterance.
        let backend = |line: &u8| {
            #[cfg(target_os = "macos")]
            let id = UtteranceId::AvFoundation(std::ptr::from_ref(line).cast_mut().cast());
            #[cfg(windows)]
            let id = UtteranceId::WinRt(u64::from(*line));
            #[cfg(target_os = "linux")]
            let id = UtteranceId::SpeechDispatcher(u64::from(*line));
            ReceiptId::from(id)
        };
        let lines = [1, 2, 3];
        let pending = Receipts::default();
        let (tx, rx) = std::sync::mpsc::channel();
        for line in &lines {
            let tx = tx.clone();
            let n = *line;
            pending.watch(Some(backend(line)), move || tx.send(n).unwrap());
        }
        pending.finish(backend(&lines[2]), true);
        pending.finish(backend(&lines[1]), false);
        pending.finish(backend(&lines[1]), true);
        pending.finish(backend(&lines[0]), true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [3, 1]);
    }

    #[test]
    fn read_aloud_needs_completion_of_that_line() {
        let mut silent = Speech {
            tts: None,
            pending: Some(Arc::new(Receipts::default())),
            enabled: false,
            system_voice: false,
            recent: None,
        };
        silent.read_aloud("hello", || panic!("disabled speech marked an item read"));
        assert!(silent.recent.is_none());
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
        let pending = Receipts::default();
        let (tx, rx) = std::sync::mpsc::channel();
        for (id, item) in [(None, 1), (Some(2), 2), (Some(3), 3)] {
            let tx = tx.clone();
            pending.watch(id.map(ReceiptId), move || tx.send(item).unwrap());
        }
        // Disabled output, a failed handoff and screen readers that
        // give no ID cannot produce receipts. Neither can interruption.
        pending.finish(ReceiptId(2), false);
        pending.finish(ReceiptId(2), true);
        pending.finish(ReceiptId(1), true);
        assert!(rx.try_recv().is_err());
        pending.finish(ReceiptId(3), true);
        pending.finish(ReceiptId(3), true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [3]);
    }
}
