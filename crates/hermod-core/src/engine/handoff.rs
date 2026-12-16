//! History handed to a device that joins a conversation
//! ([`hermod_proto::handoff`]).
//!
//! Once the server takes this device's join, it makes a key for the
//! hand-off and sends it, signed (`history_key`). The server asks one
//! member's device to hand the history over: that device works out what
//! the joiner may have from the rules it holds, never from the server's
//! word, and seals the keys it holds of that history to the joiner's key
//! (`history_bundle`). The joiner keeps only what its own rules and
//! **Keep on the server for** allow, and says what it can read and hear.
//!
//! A member's device hands nothing to a joiner that has not passed every
//! check it runs on a join: a ticket that checks out, the device on its
//! account's signed list of devices, and an identity key this account
//! trusts for it. One that fails is turned down, and taken out of the
//! group on that backing; one not checked yet, or a verified member
//! whose new keys the user has not accepted, waits on this device until
//! it is ([`Session::held_handoffs`]).

use std::collections::HashMap;
use std::time::Duration;

use tokio::time::Instant;

use hermod_proto::due::{Due, DueRefusal};
use hermod_proto::handoff::{Joiner, Window, window};
use hermod_proto::{RoomRequest, same_address};

use super::{Mic, Out, Session, Speaker, Target, room, unix_now};

/// Where a joiner stands, for its hand-off ([`Session::joiner_stands`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    In,
    Out,
    Waiting,
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// The server took this device's join of room `id`: it asks to be
    /// handed the room's history.
    pub(super) fn ask_for_history(&mut self, id: &str) -> Vec<Out> {
        match self.keys.make_handoff_key(id) {
            Ok(key) => vec![room(RoomRequest::HistoryKey {
                room: id.to_string(),
                key,
            })],
            Err(e) => {
                tracing::debug!(room = %id, "no hand-off key: {e:#}");
                Vec::new()
            }
        }
    }

    /// The server asks this device to hand a joiner of room `id` its
    /// history, as due `n`: what the rules this device holds allow, of
    /// the keys it holds.
    pub(super) fn hand_history(&mut self, id: &str, n: u64, due: Due) -> Vec<Out> {
        self.hand_history_asked(id, n, due, Instant::now())
    }

    /// As [`Self::hand_history`], for due `n`, which the server asked of
    /// this device at `asked`.
    fn hand_history_asked(&mut self, id: &str, n: u64, due: Due, asked: Instant) -> Vec<Out> {
        let Due::History { key, keep, .. } = &due else {
            return Vec::new();
        };
        let (key, keep) = (key.clone(), *keep);
        let refuse = |reason| {
            tracing::debug!(room = %id, due = n, ?reason, "refused a hand-off of history");
            vec![room(RoomRequest::DueRefused {
                room: id.to_string(),
                id: n,
                reason,
            })]
        };
        // Not to itself: the server should not ask, and it has nothing
        // from before its own join.
        if same_address(&key.address, self.keys.address()) && key.device == self.keys.id() {
            return refuse(DueRefusal::BadBacking);
        }
        if !self.keys.is_ready(id) {
            return refuse(DueRefusal::NotYet);
        }
        // Not to a joiner that does not pass every check of a join here:
        // not even nothing, to one not checked yet.
        match self.joiner_stands(id, &key.address, &key.device) {
            Stands::Out => {
                self.forget_held_handoff(id, n);
                tracing::debug!(room = %id, due = n, "no hand-off to a joiner that does not check out");
                return refuse(DueRefusal::BadBacking);
            }
            Stands::Waiting => {
                tracing::debug!(room = %id, due = n, "a hand-off waits for its joiner to check out");
                self.held_handoffs
                    .entry(id.to_string())
                    .or_default()
                    .insert(n, (due, asked));
                return Vec::new();
            }
            Stands::In => self.forget_held_handoff(id, n),
        }
        let Some(server) = self.rooms.get(id).map(|r| r.retention) else {
            return Vec::new();
        };
        let rules = self.channel_rules(id);
        // Another device of this account may read what this account
        // could: this device holds nothing it could not. So may a new
        // device of the contact a conversation is with: both of them
        // read all of it.
        let joiner = if same_address(&key.address, self.keys.address())
            || self.is_the_contact_of(id, &key.address)
        {
            Joiner::OwnDevice { since: 0 }
        } else {
            Joiner::Newcomer {
                guest: self.guest_until(id, &key.address).is_some(),
            }
        };
        let now = unix_now();
        let sealed = self.keys.seal_history_bundle(id, &key, |joined| {
            window(rules.as_ref(), server, keep, joiner, joined, now)
        });
        let bundle = match sealed {
            Ok(bundle) => bundle,
            Err(e) => {
                tracing::debug!(room = %id, "no hand-off of history: {e:#}");
                return refuse(DueRefusal::BadBacking);
            }
        };
        let parts = bundle.parts.len() as u32;
        bundle
            .parts
            .into_iter()
            .enumerate()
            .map(|(part, data)| {
                room(RoomRequest::HistoryBundle {
                    room: id.to_string(),
                    due: n,
                    leaf: bundle.leaf,
                    part: part as u32,
                    parts,
                    data,
                })
            })
            .collect()
    }

    /// Part `part` of `parts` of a bundle of history came for room `id`,
    /// in answer to due `due`. It opens with one of the hand-off keys
    /// this device made, or is someone else's. Once every part is in,
    /// the key is forgotten and the person is told what they can read
    /// and hear.
    /// Where the joiner's device `device` of `address` stands in room
    /// `id`, as this device checks a join: in the group, and passing
    /// every check ([`Stands::In`]); failing one, so that it is taken
    /// out ([`Stands::Out`]); or not checked yet, or a verified member
    /// with new keys the user has not accepted ([`Stands::Waiting`]). A
    /// device not in the group as this device has it is left to the
    /// sealing, which turns it down.
    fn joiner_stands(&mut self, id: &str, address: &str, device: &str) -> Stands {
        let Some(joiner) = self
            .keys
            .members(id)
            .into_iter()
            .find(|m| same_address(&m.address, address) && m.device == device)
        else {
            return Stands::In;
        };
        let policy = self.policy(id);
        if !policy.belongs(&joiner) {
            Stands::Out
        // The joiner itself, as the directory says now: the room's own
        // word is not taken again until the next check of everyone in it.
        } else if policy.known(&joiner) && policy.trusted(&joiner) && self.room_clean(id) {
            Stands::In
        } else {
            Stands::Waiting
        }
    }

    fn forget_held_handoff(&mut self, id: &str, n: u64) {
        if let Some(held) = self.held_handoffs.get_mut(id) {
            held.remove(&n);
            if held.is_empty() {
                self.held_handoffs.remove(id);
            }
        }
    }

    /// The hand-offs of room `id` that waited for their joiners, once
    /// the room was checked again: handed, turned down, or kept waiting.
    /// One the server asked of this device longer ago than it waits for
    /// an answer is dropped: it asks again.
    pub(super) fn held_handoffs_now(&mut self, id: &str) -> Vec<Out> {
        let Some(held) = self.held_handoffs.remove(id) else {
            return Vec::new();
        };
        let carry = Duration::from_secs(hermod_proto::due::CARRY_SECONDS);
        held.into_iter()
            .filter(|(_, (_, asked))| asked.elapsed() < carry)
            .flat_map(|(n, (due, asked))| self.hand_history_asked(id, n, due, asked))
            .collect()
    }

    /// Whether `address` is the contact the conversation `id` is with.
    fn is_the_contact_of(&self, id: &str, address: &str) -> bool {
        match self.rooms.get(id).map(|r| &r.conversation) {
            Some(Target::Contact(name)) => same_address(&self.contact_address(name), address),
            _ => false,
        }
    }

    pub(super) fn history_bundle(
        &mut self,
        id: &str,
        due: u64,
        part: u32,
        parts: u32,
        data: &[u8],
    ) -> Vec<Out> {
        let Some((server, conversation)) = self
            .rooms
            .get(id)
            .map(|r| (r.retention, r.conversation.clone()))
        else {
            return Vec::new();
        };
        // No more than this account keeps, nor than the server and the
        // rules do, whatever the member's device handed.
        let now = unix_now();
        let allowed = window(
            self.channel_rules(id).as_ref(),
            server,
            self.keep,
            Joiner::OwnDevice { since: 0 },
            now,
            now,
        );
        for key in self.keys.handoff_keys(id) {
            let Ok(opened) = self.keys.open_history_bundle(id, &key, allowed, data) else {
                continue;
            };
            tracing::debug!(
                room = %id,
                part,
                text = opened.text.len(),
                voice = opened.voice.len(),
                carrier = %opened.carrier.address,
                "history was handed"
            );
            let got = self.handoff_parts.entry((id.to_string(), due)).or_default();
            got.parts.insert(part);
            got.text.extend(opened.text);
            got.voice.extend(opened.voice);
            if got.parts.len() < parts as usize {
                return Vec::new();
            }
            let Parts { text, voice, .. } = self
                .handoff_parts
                .remove(&(id.to_string(), due))
                .unwrap_or_default();
            self.keys.forget_handoff_key(&key);
            // Each key is to open the stored items of its epoch.
            self.handoff_checks.insert(
                id.to_string(),
                Check {
                    due,
                    text: text.into_iter().map(|e| (e, Tried::default())).collect(),
                    voice: voice.into_iter().map(|e| (e, Tried::default())).collect(),
                    reported: false,
                },
            );
            let Some(words) = history_handed_words(opened.window, now) else {
                return Vec::new();
            };
            let name = self.said_name(&conversation);
            self.say(format!("{name}: {words}"));
            // What the server keeps from before the join opens now:
            // fetched again from the start, as what opened already is
            // not taken twice.
            let _ = self.history.reset_cursor(id);
            if let Some(r) = self.rooms.get_mut(id) {
                r.caught_up = false;
            }
            return self.catch_up(id);
        }
        tracing::debug!(room = %id, part, "a history bundle for another device");
        Vec::new()
    }

    /// A stored item of `room`'s `epoch` was tried, text or voice by
    /// `kind`, and `opened` or not: counted if a hand-off gave the epoch's
    /// keys of that kind.
    pub(super) fn handed_key_tried(&mut self, room: &str, kind: Kind, epoch: u64, opened: bool) {
        if let Some(tried) = self
            .handoff_checks
            .get_mut(room)
            .and_then(|c| c.epochs(kind).get_mut(&epoch))
        {
            tried.items += 1;
            tried.opened += u32::from(opened);
        }
    }

    /// The stored history of `id` of one `kind`, text or voice, is all
    /// fetched: a handed key that opened none of the items of its epoch,
    /// where there were some, makes the bundle bad. Its keys are dropped
    /// and the server is told, so it asks another member's device with
    /// this device's new key, once. If that one is bad too, the app says
    /// so. A hand-off is reported once, whichever kind finds it bad.
    pub(super) fn judge_handoff(&mut self, id: &str, kind: Kind) -> Vec<Out> {
        let Some(check) = self.handoff_checks.get_mut(id) else {
            return Vec::new();
        };
        let bad: Vec<u64> = std::mem::take(check.epochs(kind))
            .into_iter()
            .filter(|(_, t)| t.items > 0 && t.opened == 0)
            .map(|(e, _)| e)
            .collect();
        let due = check.due;
        let reported = check.reported;
        check.reported |= !bad.is_empty();
        if check.text.is_empty() && check.voice.is_empty() {
            self.handoff_checks.remove(id);
        }
        if bad.is_empty() {
            return Vec::new();
        }
        tracing::info!(room = %id, ?kind, epochs = ?bad, "handed keys opened nothing");
        match kind {
            Kind::Text => self.keys.forget_handed(id, &bad, &[]),
            Kind::Voice => self.keys.forget_handed(id, &[], &bad),
        }
        if reported {
            return Vec::new();
        }
        if !self.handoff_retried.insert(id.to_string()) {
            if let Some(conversation) = self.conversation_of(id) {
                let name = self.said_name(&conversation);
                self.say(format!("Some history in {name} could not be opened."));
            }
            return Vec::new();
        }
        let mut out = vec![room(RoomRequest::HistoryBundleBad {
            room: id.to_string(),
            due,
        })];
        out.extend(self.ask_for_history(id));
        out
    }
}

/// The parts of one history bundle that opened, and the epochs whose
/// text and voice keys they handed.
#[derive(Default)]
pub(super) struct Parts {
    parts: std::collections::HashSet<u32>,
    text: Vec<u64>,
    voice: Vec<u64>,
}

/// Which keys of an epoch: those of text, or of voice.
#[derive(Debug, Clone, Copy)]
pub(super) enum Kind {
    Text,
    Voice,
}

/// A hand-off of a room's history, while the stored items its keys
/// should open are fetched.
pub(super) struct Check {
    /// The due it answered.
    due: u64,
    /// The epochs it gave text keys of, with what their stored text did;
    /// emptied once that is judged.
    text: HashMap<u64, Tried>,
    /// The same for voice keys and the notes of stored voice.
    voice: HashMap<u64, Tried>,
    /// It was found bad already.
    reported: bool,
}

impl Check {
    fn epochs(&mut self, kind: Kind) -> &mut HashMap<u64, Tried> {
        match kind {
            Kind::Text => &mut self.text,
            Kind::Voice => &mut self.voice,
        }
    }
}

/// The stored items of one handed epoch that were tried, and how many
/// opened.
#[derive(Default)]
pub(super) struct Tried {
    items: u32,
    opened: u32,
}

/// What people who join a channel get, as its rules say: "can read and
/// hear the last day of history".
pub fn newcomer_words(n: hermod_proto::moderation::NewcomerHistory) -> &'static str {
    use hermod_proto::moderation::NewcomerHistory as N;
    match n {
        N::None => "get no history from before they joined",
        N::Hour => "can read and hear the last hour of history",
        N::Day => "can read and hear the last day of history",
        N::Week => "can read and hear the last week of history",
        N::All => "can read and hear all the history it keeps",
    }
}

/// What a joiner is told it was handed, `now`: "you can read and hear
/// the last day of history". Nothing if it was handed nothing.
pub fn history_handed_words(handed: Window, now: u64) -> Option<String> {
    let span = |from: Option<u64>| from.map(|f| span_words(now.saturating_sub(f), f == 0));
    match (span(handed.text_from), span(handed.voice_from)) {
        (None, None) => None,
        (Some(t), None) => Some(format!("you can read {t}.")),
        (None, Some(v)) => Some(format!("you can hear {v}.")),
        (Some(t), Some(v)) if t == v => Some(format!("you can read and hear {t}.")),
        (Some(t), Some(v)) => Some(format!("you can read {t}, and hear {v}.")),
    }
}

/// "the last day of history", for history from `seconds` ago, or
/// "all the history there is" from the start.
fn span_words(seconds: u64, all: bool) -> String {
    if all {
        return "all the history there is".into();
    }
    let hours = (seconds + 1800) / 3600;
    let days = (hours + 12) / 24;
    let last = match (hours, days) {
        (0..=1, _) => "hour".to_string(),
        (2..=23, _) => format!("{hours} hours"),
        (_, 1) => "day".to_string(),
        (_, 7) => "week".to_string(),
        (_, d) => format!("{d} days"),
    };
    format!("the last {last} of history")
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    #[test]
    fn what_a_joiner_was_handed_is_said_plainly() {
        let day = Some(NOW - 86_400);
        let said = |text_from, voice_from| {
            history_handed_words(
                Window {
                    text_from,
                    voice_from,
                },
                NOW,
            )
        };
        assert_eq!(said(None, None), None);
        assert_eq!(
            said(day, day).as_deref(),
            Some("you can read and hear the last day of history.")
        );
        assert_eq!(
            said(day, Some(NOW - 2 * 3600)).as_deref(),
            Some("you can read the last day of history, and hear the last 2 hours of history.")
        );
        assert_eq!(
            said(Some(NOW - 7 * 86_400), None).as_deref(),
            Some("you can read the last week of history.")
        );
        assert_eq!(
            said(None, Some(NOW - 3000)).as_deref(),
            Some("you can hear the last hour of history.")
        );
        assert_eq!(
            said(Some(0), Some(NOW - 3 * 86_400)).as_deref(),
            Some("you can read all the history there is, and hear the last 3 days of history.")
        );
    }
}
