//! Read receipts, in contact conversations, for accounts that turn them
//! on: the contact's devices learn how far this account read and heard.
//!
//! A receipt says when the newest of the contact's messages read, and of
//! their voice messages heard, were sent, by the contact's own clock: the
//! numbers the server gives are each server's own, so a contact on
//! another server could not place them. It is sealed as a history item,
//! so the contact's devices open it now, or later from the one the server
//! keeps. Receipts are reciprocal: with them off, none are sent and none
//! are shown. They are never announced: a message of one's own that the
//! contact read ends its line with "read", a voice message with "heard".

use std::time::Duration;

use hermod_proto::{RoomRequest, Target};
use tokio::time::Instant;

use super::read_marks::Kind;
use super::{Note, Out, Session, Stamped, room};
use crate::history::{HistoryItem, ItemKind};

/// How long reading gathers before a receipt goes.
const RECEIPT_GATHER: Duration = Duration::from_secs(2);

/// Read and heard, by the contact's clock: what a receipt says.
pub(super) type Seen = (i64, i64);

impl<M: super::Mic, S: super::Speaker> Session<'_, M, S> {
    /// Whether `id` is a contact conversation's room.
    fn contact_room(&self, id: &str) -> bool {
        self.rooms
            .get(id)
            .is_some_and(|r| matches!(r.conversation, Target::Contact(_)))
    }

    /// The account turned receipts on or off, here or on another device.
    pub(super) fn set_receipts(&mut self, on: bool) -> Vec<Out> {
        self.say(if on {
            "Read receipts are on: your contacts see when you read their messages, and you see theirs."
        } else {
            "Read receipts are off."
        });
        self.edit(move |v| v.receipts = on)
    }

    /// Receipts were turned on or off: what is shown changes.
    pub(super) fn receipts_changed(&mut self) {
        if self.vault.receipts {
            // The kept ones are asked for at once.
            self.receipts_at.get_or_insert_with(Instant::now);
            return;
        }
        self.receipts_pending.clear();
        self.receipts_at = None;
        let rooms: Vec<String> = self.seen_by.keys().cloned().collect();
        self.seen_by.clear();
        self.seen_asked.clear();
        for id in rooms {
            self.reshow_own(&id, (i64::MAX, i64::MAX), (i64::MIN, i64::MIN));
        }
    }

    /// Everything of `kind` up to `seq` in room `id` is read or heard
    /// here: a receipt goes in a moment, if it says more than the last.
    pub(super) fn receipt_moved(&mut self, id: &str, kind: Kind, seq: u64) {
        if !self.vault.receipts || !self.contact_room(id) {
            return;
        }
        let Ok(Some(at)) = self.history.newest_at_from_others(id, kind, seq) else {
            return;
        };
        let sent = self.receipts_sent.get(id).copied().unwrap_or_default();
        let mut next = *self.receipts_pending.get(id).unwrap_or(&sent);
        match kind {
            Kind::Text => next.0 = next.0.max(at),
            Kind::Voice => next.1 = next.1.max(at),
        }
        if next == sent {
            return;
        }
        self.receipts_pending.insert(id.to_string(), next);
        if self.receipts_at.is_none() {
            self.receipts_at = Some(Instant::now() + RECEIPT_GATHER);
        }
    }

    pub(super) fn receipts_due(&self) -> Option<Instant> {
        self.receipts_at
    }

    /// Sends what was gathered.
    pub(super) fn send_receipts(&mut self) -> Vec<Out> {
        self.receipts_at = None;
        let pending = std::mem::take(&mut self.receipts_pending);
        if !self.vault.receipts {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (id, (read, heard)) in pending {
            let Some(plain) = Self::text_plain(&Note::Seen { read, heard }, super::unix_now())
            else {
                continue;
            };
            let item_id = uuid::Uuid::now_v7().to_string();
            let Ok((epoch, data)) = self.keys.seal_history_item(&id, &item_id, &plain) else {
                continue;
            };
            self.receipts_sent.insert(id.clone(), (read, heard));
            out.push(room(RoomRequest::Seen {
                room: id,
                item: hermod_proto::HistoryItem { epoch, data },
            }));
        }
        // Receipts were just turned on: what is kept for the conversations
        // caught up already.
        let caught_up: Vec<String> = self
            .rooms
            .iter()
            .filter(|(_, r)| r.caught_up)
            .map(|(id, _)| id.clone())
            .collect();
        for id in caught_up {
            out.extend(self.ask_seen(&id));
        }
        out
    }

    /// A contact conversation caught up: the receipt kept for it is asked
    /// for, once a session.
    pub(super) fn ask_seen(&mut self, id: &str) -> Vec<Out> {
        if !self.vault.receipts || !self.contact_room(id) || !self.seen_asked.insert(id.into()) {
            return Vec::new();
        }
        vec![room(RoomRequest::SeenGet { room: id.into() })]
    }

    /// A receipt came: the contact's, as sent or kept. One of this
    /// account's own devices' is left: the read marks carry that.
    pub(super) fn got_seen(&mut self, id: String, item: hermod_proto::HistoryItem) {
        if !self.vault.receipts || !self.contact_room(&id) {
            return;
        }
        let Some(opened) = self.keys.open_history_item(&id, item.epoch, &item.data) else {
            return;
        };
        if opened.sender.address == self.address {
            return;
        }
        let Ok(Stamped {
            note: Note::Seen { read, heard },
            ..
        }) = serde_json::from_slice::<Stamped>(&opened.note)
        else {
            return;
        };
        let before = self
            .seen_by
            .get(&id)
            .copied()
            .unwrap_or((i64::MIN, i64::MIN));
        // Only forward: a kept one older than one that came live says
        // nothing new.
        let after = (before.0.max(read), before.1.max(heard));
        if after == before {
            return;
        }
        self.seen_by.insert(id.clone(), after);
        self.reshow_own(&id, before, after);
    }

    /// Whether the contact read, or heard, `item`, one's own.
    pub(super) fn seen(&self, item: &HistoryItem) -> bool {
        if !item.own || !self.vault.receipts {
            return false;
        }
        let Some((read, heard)) = self.seen_by.get(&item.room) else {
            return false;
        };
        match item.kind {
            ItemKind::Text { .. } => item.at <= *read,
            ItemKind::Voice { .. } => item.at <= *heard,
        }
    }

    /// Shows again one's own items in room `id` whose state the change
    /// from `before` to `after` turned.
    fn reshow_own(&mut self, id: &str, before: Seen, after: Seen) {
        let Some(conversation) = self.conversation_of(id) else {
            return;
        };
        let Ok(items) = self.history.items(id, self.history_shown) else {
            return;
        };
        let (low, high) = (
            (before.0.min(after.0), before.1.min(after.1)),
            (before.0.max(after.0), before.1.max(after.1)),
        );
        for item in items.into_iter().filter(|i| i.own) {
            let turned = match item.kind {
                ItemKind::Text { .. } => item.at > low.0 && item.at <= high.0,
                ItemKind::Voice { .. } => item.at > low.1 && item.at <= high.1,
            };
            if turned {
                let item = self.named(item);
                self.emit(super::Event::Item {
                    conversation: conversation.clone(),
                    item,
                    live: false,
                });
            }
        }
    }
}
