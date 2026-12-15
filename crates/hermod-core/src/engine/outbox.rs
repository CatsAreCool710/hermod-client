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
//!
//! A message also waits, for a few seconds, in a channel that just
//! changed its key. The channel's group starts anew in another room, and
//! each device joins it by itself. A device reads nothing that was
//! sealed before it joined, so what is written in those seconds waits
//! until the people who were in the channel have arrived, or until
//! [`MOVE_SETTLE`] is over. Someone who was not connected when the
//! channel moved is not waited for: nothing can be sealed for a device
//! before it joins.

use std::collections::HashSet;
use std::time::Duration;

use hermod_proto::{RoomRequest, Target};

use super::{Mic, Note, Out, Session, Speaker, Tone, room, unix_now};
use crate::history::{HistoryItem, ItemKind, Kept, NewContent, NewItem, Unsent};

/// How long a message waits before this device gives up on it.
pub(super) const OUTBOX_KEEP: Duration = Duration::from_secs(3600);

/// How long messages wait in a channel that just changed its key, for
/// the people who were there to arrive.
pub(super) const MOVE_SETTLE: Duration = Duration::from_secs(10);

/// Why messages wait in a channel that just changed its key.
pub(super) const SETTLING_WHY: &str =
    "the channel changed its key, and its people are joining again";

/// Why messages wait while a change this device made to who is in the
/// conversation is on its way to the server.
pub(super) const CHANGING_WHY: &str = "a change to who is in it is still going through";

/// Why messages wait while this device checks who is in the
/// conversation and takes out whoever should not be there.
pub(super) const CHECKING_WHY: &str =
    "checking who is in it and removing anyone who should not be there";

/// A room a channel just moved to, while the people who were in the
/// channel arrive.
#[derive(Debug)]
pub(super) struct Settling {
    /// When messages go, whoever has arrived.
    pub until: tokio::time::Instant,
    /// The accounts that were connected to the channel when it moved.
    pub who: HashSet<String>,
}

/// Whether everyone in `who` is among `members`, the accounts in the
/// new room's group.
pub(super) fn arrived(who: &HashSet<String>, members: &HashSet<String>) -> bool {
    who.is_subset(members)
}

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

/// What is said when messages that waited for an invite-only channel
/// are not sent, because the channel was made public meanwhile.
pub(super) fn not_sent_public_text(name: &str, count: usize) -> String {
    let what = match count {
        1 => "Your message".to_string(),
        n => format!("{n} messages"),
    };
    format!(
        "Not sent: {name} was invite-only when you wrote, and is public now. {what} to {name} stayed here."
    )
}

/// The messages among `waiting` that wait for room `id`.
pub(super) fn waiting_in(waiting: Vec<HistoryItem>, id: &str) -> Vec<HistoryItem> {
    waiting.into_iter().filter(|item| item.room == id).collect()
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// A channel moved to room `new_room`, and the messages that waited
    /// to be sent to it came along in the history. They go to the
    /// channel as it is now, once its people have arrived
    /// ([`Session::settle`]): a new key shuts someone out, and they are
    /// sealed for those who are left.
    ///
    /// Not if the channel was invite-only and is `opened` to everyone
    /// now. Their writer wrote them for the people of an invite-only
    /// channel, and they would be sealed for anyone on the server who
    /// joins. They are marked as not sent, and the user is told.
    pub(super) fn moved_outbox(&mut self, new_room: &str, name: &str, opened: bool) {
        if opened {
            let waiting = waiting_in(self.history.waiting().unwrap_or_default(), new_room);
            let mut count = 0;
            for item in waiting {
                match self.history.set_unsent(item.id, Some(Unsent::NotSent)) {
                    Ok(Some(changed)) => {
                        self.item_changed(new_room, changed, false);
                        count += 1;
                    }
                    Ok(None) => {}
                    Err(e) => tracing::warn!("giving up on a message: {e:#}"),
                }
            }
            if count > 0 {
                self.speaker.tone(Tone::Busy);
                self.say(not_sent_public_text(name, count));
            }
        }
        // The rooms that have something waiting changed.
        self.arm_outbox();
    }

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
                self.say(format!("Cannot send to {name}: {why}."));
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
        if self.settling_why(id).is_some() || self.ready_room(&to).is_err() {
            return Vec::new();
        }
        let waiting = waiting_in(self.history.waiting().unwrap_or_default(), id);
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

    /// A channel moved to room `new_room`: messages there wait until the
    /// accounts in `who`, who were connected to it, have arrived.
    pub(super) fn settle(&mut self, new_room: &str, who: HashSet<String>) {
        if who.is_empty() {
            return;
        }
        self.settling.insert(
            new_room.to_string(),
            Settling {
                until: tokio::time::Instant::now() + MOVE_SETTLE,
                who,
            },
        );
        self.arm_settle();
    }

    /// Why a message for room `id` waits, if the channel just moved
    /// there and not everyone who was connected to it has arrived: see
    /// [`SETTLING_WHY`]. Over once they have, or when the time is up.
    pub(super) fn settling_why(&mut self, id: &str) -> Option<&'static str> {
        let s = self.settling.get(id)?;
        let waiting = tokio::time::Instant::now() < s.until && {
            let members: HashSet<String> = self
                .keys
                .members(id)
                .into_iter()
                .map(|m| m.address)
                .collect();
            !arrived(&self.settling[id].who, &members)
        };
        if waiting {
            return Some(SETTLING_WHY);
        }
        self.settling.remove(id);
        self.arm_settle();
        None
    }

    /// Why a message for room `id` waits, if this device is in its
    /// group and the group is busy for a moment: a change this device
    /// made, such as taking out someone just banned, is on its way
    /// ([`CHANGING_WHY`]), or it is checking who is there
    /// ([`CHECKING_WHY`]). What waits goes once the room is in step
    /// again. A room not set up yet is no such moment.
    pub(super) fn busy_why(&mut self, id: &str) -> Option<&'static str> {
        if !self.keys.is_ready(id) || !self.rooms.get(id).is_some_and(|r| r.opened) {
            return None;
        }
        if self.keys.is_waiting(id) {
            return Some(CHANGING_WHY);
        }
        (!self.room_clean(id)).then_some(CHECKING_WHY)
    }

    /// The time is up in a room a channel moved to: what waited goes.
    pub(super) fn settle_due(&mut self) -> Vec<Out> {
        let now = tokio::time::Instant::now();
        let over: Vec<String> = self
            .settling
            .iter()
            .filter(|(_, s)| s.until <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &over {
            self.settling.remove(id);
        }
        self.arm_settle();
        over.iter().flat_map(|id| self.flush_outbox(id)).collect()
    }

    fn arm_settle(&mut self) {
        self.settle_at = self.settling.values().map(|s| s.until).min();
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
    fn a_moved_channel_waits_for_those_who_were_there() {
        let set = |all: &[&str]| {
            all.iter()
                .map(|a| a.to_string())
                .collect::<HashSet<String>>()
        };
        let who = set(&["kim@example.net", "sam@example.org"]);
        assert!(!arrived(&who, &set(&[])));
        assert!(!arrived(&who, &set(&["kim@example.net", "bo@example.org"])));
        assert!(arrived(
            &who,
            &set(&["kim@example.net", "bo@example.org", "sam@example.org"])
        ));
        // Nobody to wait for.
        assert!(arrived(&set(&[]), &set(&[])));
        assert_eq!(
            waiting_text("Lobby", SETTLING_WHY),
            "Waiting to send to Lobby: the channel changed its key, and its people are joining again."
        );
    }

    /// A message that waits when its channel changes its key comes
    /// along to the new room, still waiting: that is where it is looked
    /// for, to send it or to give up on it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_waiting_message_moves_with_its_channel() {
        let mut h = crate::history::History::open(None, [7; 32], None)
            .await
            .unwrap();
        let mut hold = |room: &'static str, uid: &'static str, text: &'static str| {
            let kept = h
                .add(NewItem {
                    room,
                    seq: 0,
                    at: 100,
                    from: "kim@example.net",
                    own: true,
                    uid,
                    reply_to: None,
                    content: NewContent::Text(text),
                })
                .unwrap();
            let Kept::New(item) = kept else {
                panic!("not kept")
            };
            h.set_unsent(item.id, Some(Unsent::Waiting)).unwrap();
        };
        hold("old", "a", "for the few");
        hold("other", "b", "elsewhere");
        h.move_room("old", "new").unwrap();
        let waiting = h.waiting().unwrap();
        assert!(waiting_in(waiting.clone(), "old").is_empty());
        let moved = waiting_in(waiting.clone(), "new");
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].uid, "a");
        assert_eq!(moved[0].unsent, Some(Unsent::Waiting));
        assert!(matches!(&moved[0].kind, ItemKind::Text { text } if text == "for the few"));
        // Given up on, it waits no longer and is sent nowhere.
        h.set_unsent(moved[0].id, Some(Unsent::NotSent)).unwrap();
        let waiting = h.waiting().unwrap();
        assert!(waiting_in(waiting.clone(), "new").is_empty());
        assert_eq!(waiting_in(waiting, "other").len(), 1);
    }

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
        assert_eq!(
            not_sent_public_text("#Lobby@example.org", 1),
            "Not sent: #Lobby@example.org was invite-only when you wrote, and is public now. Your message to #Lobby@example.org stayed here."
        );
        assert_eq!(
            not_sent_public_text("Lab", 2),
            "Not sent: Lab was invite-only when you wrote, and is public now. 2 messages to Lab stayed here."
        );
    }
}
