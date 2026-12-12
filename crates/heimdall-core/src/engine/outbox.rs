//! Messages that wait to be sent.
//!
//! When the server that hosts a conversation does not answer, a message
//! written there is not refused: it is kept in the history on this
//! device, marked as waiting, and goes when the conversation opens
//! again. One that has waited for an hour is given up on, and the user is
//! told.
//!
//! It waits on the device, not on a server. A message is sealed for the
//! group as it is when it goes, and the group may have changed by then,
//! so nothing sealed is kept. And while it waits, its writer can still
//! delete it.

use std::collections::HashSet;
use std::time::Duration;

use heimdall_proto::{RoomRequest, Target};

use super::{Mic, Note, Out, Session, Speaker, Tone, room, unix_now};
use crate::history::{HistoryItem, ItemKind, Kept, NewContent, NewItem, Unsent};

/// How long a message waits before this device gives up on it.
pub(super) const OUTBOX_KEEP: Duration = Duration::from_secs(3600);

/// Whether a message written at `at` has waited too long at `now`, both
/// in seconds since 1970. A clock set back does not make it wait longer
/// than it would have.
pub(super) fn too_old(at: i64, now: i64) -> bool {
    now.saturating_sub(at) >= OUTBOX_KEEP.as_secs() as i64
}

/// What is said when a message is kept to be sent later. `name` is the
/// conversation as it is said, and `why` what [`Session::unreachable_why`]
/// gives.
pub(super) fn waiting_text(name: &str, why: &str) -> String {
    format!("Waiting to send to {name}: {why}.")
}

/// What is said when held messages have gone.
pub(super) fn sent_text(name: &str, count: usize) -> String {
    match count {
        1 => format!("Sent your waiting message to {name}."),
        n => format!("Sent your {n} waiting messages to {name}."),
    }
}

/// What is said when this device gives up on held messages: `hub` is
/// the server that did not answer.
pub(super) fn not_sent_text(name: &str, hub: Option<&str>, count: usize) -> String {
    let what = match count {
        1 => "Your message".to_string(),
        n => format!("{n} messages"),
    };
    match hub {
        Some(hub) => format!("Not sent: {hub} did not answer. {what} to {name} stayed here."),
        None => format!("Not sent. {what} to {name} stayed here."),
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Keeps a message for room `id`, whose server does not answer
    /// (`why`), to be sent when it does.
    pub(super) fn hold_message(
        &mut self,
        to: &Target,
        id: &str,
        text: &str,
        reply_uid: Option<&str>,
        why: &str,
    ) {
        let uid = uuid::Uuid::now_v7().to_string();
        let address = self.address.clone();
        let kept = self.history.add(NewItem {
            room: id,
            seq: 0,
            at: unix_now() as i64,
            from: &address,
            own: true,
            uid: &uid,
            reply_to: reply_uid,
            content: NewContent::Text(text),
        });
        let held = match kept {
            Ok(Kept::New(item)) => self.history.set_unsent(item.id, Some(Unsent::Waiting)),
            Ok(_) => Ok(None),
            Err(e) => Err(e),
        };
        let name = self.said_name(to);
        match held {
            Ok(Some(item)) => {
                self.item_changed(id, item, false);
                self.outbox.insert(id.to_string());
                self.arm_outbox();
                self.say(waiting_text(&name, why));
            }
            other => {
                if let Err(e) = other {
                    tracing::warn!("keeping a message to send later: {e:#}");
                }
                self.speaker.tone(Tone::Busy);
                self.say(format!("Can't send to {name}: {why}."));
            }
        }
    }

    /// Sends what waits for room `id`, now that things can be sent
    /// there, oldest first.
    pub(super) fn flush_outbox(&mut self, id: &str) -> Vec<Out> {
        if !self.outbox.contains(id) {
            return Vec::new();
        }
        let Some(to) = self.conversation_of(id) else {
            return Vec::new();
        };
        if self.ready_room(&to).is_err() {
            return Vec::new();
        }
        let waiting: Vec<HistoryItem> = self
            .history
            .waiting()
            .unwrap_or_default()
            .into_iter()
            .filter(|item| item.room == id)
            .collect();
        let now = unix_now() as i64;
        let mut out = Vec::new();
        let mut late = Vec::new();
        for item in waiting {
            let ItemKind::Text { text } = &item.kind else {
                continue;
            };
            if too_old(item.at, now) {
                late.push(item);
                continue;
            }
            let note = Note::Text {
                id: item.uid.clone(),
                body: text.clone(),
                reply_to: item.reply.as_ref().map(|r| r.uid.clone()),
            };
            let Some(data) =
                Self::text_plain(&note).and_then(|plain| self.keys.seal_text(id, &plain).ok())
            else {
                // Still waiting: the next time the room is ready.
                return out;
            };
            {
                use sha2::Digest;
                if let Err(e) = self
                    .history
                    .keep_sent(id, &sha2::Sha256::digest(&data), &item.uid)
                {
                    tracing::warn!("remembering a sent message: {e:#}");
                }
            }
            if let Ok(Some(item)) = self.history.set_unsent(item.id, None) {
                self.item_changed(id, item, false);
            }
            self.count_sent(id);
            let owner = Some(self.owner(id, &item.uid));
            out.push(room(RoomRequest::Message {
                room: id.to_string(),
                data,
                owner,
            }));
        }
        self.give_up(late);
        if !out.is_empty() {
            self.speaker.tone(Tone::MessageSent);
            let name = self.said_name(&to);
            self.say(sent_text(&name, out.len()));
        }
        self.arm_outbox();
        out
    }

    /// Gives up on the messages that have waited too long.
    pub(super) fn outbox_due(&mut self) {
        let now = unix_now() as i64;
        let late: Vec<HistoryItem> = self
            .history
            .waiting()
            .unwrap_or_default()
            .into_iter()
            .filter(|item| too_old(item.at, now))
            .collect();
        self.give_up(late);
        self.arm_outbox();
    }

    /// Marks messages as not sent and says so, once for each
    /// conversation.
    fn give_up(&mut self, late: Vec<HistoryItem>) {
        let mut rooms: Vec<(String, usize)> = Vec::new();
        for item in late {
            match self.history.set_unsent(item.id, Some(Unsent::NotSent)) {
                Ok(Some(changed)) => self.item_changed(&item.room, changed, false),
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!("giving up on a message: {e:#}");
                    continue;
                }
            }
            match rooms.iter_mut().find(|(room, _)| *room == item.room) {
                Some((_, count)) => *count += 1,
                None => rooms.push((item.room, 1)),
            }
        }
        for (id, count) in rooms {
            let (name, hub) = match self.rooms.get(&id) {
                Some(r) => (Some(r.conversation.clone()), r.hub.clone()),
                None => (None, None),
            };
            let name = match name {
                Some(to) => self.said_name(&to),
                None => "a conversation that is no longer in your lists".to_string(),
            };
            self.speaker.tone(Tone::Busy);
            self.say(not_sent_text(&name, hub.as_deref(), count));
        }
    }

    /// Looks at what waits: which rooms have messages waiting, and when
    /// the oldest is given up on. Also at the start of a session, for
    /// what an earlier one left.
    pub(super) fn arm_outbox(&mut self) {
        let waiting = self.history.waiting().unwrap_or_default();
        self.outbox = waiting
            .iter()
            .map(|item| item.room.clone())
            .collect::<HashSet<String>>();
        let now = unix_now() as i64;
        self.outbox_at = waiting.iter().map(|item| item.at).min().map(|oldest| {
            let left = (oldest + OUTBOX_KEEP.as_secs() as i64 - now).max(0) as u64;
            tokio::time::Instant::now() + Duration::from_secs(left)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_waits_an_hour() {
        assert!(!too_old(1_000, 1_000));
        assert!(!too_old(1_000, 1_000 + 3_599));
        assert!(too_old(1_000, 1_000 + 3_600));
        // Written "later" than now, by a clock that was set back since.
        assert!(!too_old(5_000, 1_000));
    }

    #[test]
    fn what_is_said_of_waiting_messages() {
        assert_eq!(
            waiting_text("Lobby on example.org", "example.org is not answering"),
            "Waiting to send to Lobby on example.org: example.org is not answering."
        );
        assert_eq!(
            sent_text("Lobby on example.org", 1),
            "Sent your waiting message to Lobby on example.org."
        );
        assert_eq!(sent_text("Kim", 3), "Sent your 3 waiting messages to Kim.");
        assert_eq!(
            not_sent_text("Lobby on example.org", Some("example.org"), 1),
            "Not sent: example.org did not answer. Your message to Lobby on example.org stayed here."
        );
        assert_eq!(
            not_sent_text("Kim", Some("example.net"), 2),
            "Not sent: example.net did not answer. 2 messages to Kim stayed here."
        );
    }
}
