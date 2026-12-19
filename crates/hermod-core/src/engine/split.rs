//! Noticing that the members of a conversation no longer see the same
//! group.
//!
//! Every change to a conversation's MLS group goes through the server
//! that hosts it, which gives each member the same changes in the same
//! order. A server that is faulty or hostile could give some members one
//! change and the others another. The two halves would then go on with
//! different keys, each hearing only itself, and nothing on either device
//! would look wrong.
//!
//! So each device tells the room which group it sees: an epoch mark
//! ([`hermod_e2ee::Device::seal_epoch_mark`]), sent with its presence
//! and after each change. A mark is sealed with the room's key, not the
//! epoch's, because the members who must read it are the ones who no
//! longer share an epoch's keys. A member in the same epoch number with
//! another group is a split. It is believed only when it is seen again a
//! few seconds later, so that a group being set up again does not raise a
//! false alarm: in a mark that was signed that much later than the first
//! one, since the server could hold a mark back and give it twice. Then
//! the user is warned once, and nothing more is sent
//! there until this device's group changes or those members see the same
//! group again.
//!
//! A device that is invisible sends no marks, as it sends no presence: a
//! mark is signed, and would say it is connected. It still reads them.
//!
//! A mark for another group is a claim this device cannot check: it is
//! not in that group. So a member can raise the warning with a mark for a
//! group that does not exist, and no check on the mark tells that from a
//! real split. Two things limit it. The warning names who sees another
//! group, so the conversation's staff know whom to remove, which changes
//! the epoch and ends it. And a device that says it sees another group,
//! and afterwards sends a text message that opens with the keys of this
//! device's epoch, has shown that it is in this group ([`sealed_here`]):
//! its marks count for nothing for the rest of the epoch.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use hermod_e2ee::{Device, GroupView, Member};
use hermod_proto::{RoomRequest, Target};
use tokio::time::Instant;

use super::{Mic, Out, Session, Speaker, room, unix_now};

/// How long a split must last before it is believed.
pub(super) const SPLIT_CONFIRM: Duration = Duration::from_secs(4);

/// How long after a split is first seen this device says which group it
/// sees again, so that the others can confirm it.
pub(super) const SPLIT_RECHECK: Duration = Duration::from_secs(6);

/// When this device says again which group it sees, having first seen a
/// split at `now`: [`SPLIT_RECHECK`] after its own mark to everyone,
/// which may still be waiting to go (`mark_due`, see
/// `mark_delay`). The others believe a split only
/// from two of its marks [`SPLIT_CONFIRM`] apart, and for a member that
/// has heard nothing from it yet, that mark is the first.
pub(super) fn recheck_at(now: Instant, mark_due: Option<Instant>) -> Instant {
    mark_due.map_or(now, |due| due.max(now)) + SPLIT_RECHECK
}

/// Devices in a room that see another group than this device does.
#[derive(Debug)]
pub(super) struct Split {
    /// This device's epoch when they said so. Once it moves on, what
    /// they said is about a group this device has left behind.
    epoch: u64,
    /// When the first of them said so.
    first: Instant,
    /// When that device signed its saying so, by its own clock (seconds
    /// since 1970).
    signed: u64,
    /// The devices, by their keys.
    who: HashMap<Vec<u8>, Differs>,
    /// The user was warned. Nothing is sent to the room while so.
    told: bool,
    /// This device said which group it sees again, to have it confirmed.
    rechecked: bool,
    /// Devices whose marks for another group were false: each showed
    /// afterwards that it is in this device's group. What they say of
    /// the group counts for nothing while this epoch lasts.
    refuted: HashSet<Vec<u8>>,
}

/// A device that sees another group.
#[derive(Debug)]
struct Differs {
    /// Its account.
    address: String,
    /// When it last signed a mark saying so, by its own clock (seconds
    /// since 1970).
    at: u64,
}

/// What a device said of the group: who, and when it signed that, by
/// its own clock (seconds since 1970).
#[derive(Debug, Clone, Copy)]
pub(super) struct Said<'a> {
    pub device: &'a [u8],
    pub address: &'a str,
    pub at: u64,
}

impl<'a> Said<'a> {
    pub(super) fn by(member: &'a Member, at: u64) -> Self {
        Said {
            device: &member.device_key,
            address: &member.address,
            at,
        }
    }
}

/// What to do about a member's epoch mark.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Seen {
    Nothing,
    /// A split seen for the first time: tell that member which group this
    /// device sees, and look again in a moment.
    Reply,
    /// The split lasted: warn the user.
    Warn,
    /// Everyone who saw another group sees this device's again, after
    /// the user was warned.
    Healed,
}

/// Takes what a device says of the group, as this device in `epoch`
/// reads it at `now`.
pub(super) fn seen(
    split: &mut Option<Split>,
    epoch: u64,
    who: Said<'_>,
    view: GroupView,
    now: Instant,
) -> Seen {
    // What was seen in an epoch this device has left says nothing now.
    if split.as_ref().is_some_and(|s| s.epoch != epoch) {
        *split = None;
    }
    match view {
        GroupView::OtherEpoch => Seen::Nothing,
        GroupView::Same => agrees(split, who.device),
        GroupView::Split => {
            // A device whose mark for another group was false before.
            if split
                .as_ref()
                .is_some_and(|s| s.refuted.contains(who.device))
            {
                return Seen::Nothing;
            }
            let s = split.get_or_insert_with(|| Split {
                epoch,
                first: now,
                signed: who.at,
                who: HashMap::new(),
                told: false,
                rechecked: false,
                refuted: HashSet::new(),
            });
            let first = s.who.is_empty();
            // A mark is good for some minutes, and the server carries
            // it: one this device was given before, or an older one,
            // says nothing new, whenever it arrives.
            if s.who.get(who.device).is_some_and(|d| who.at <= d.at) {
                return Seen::Nothing;
            }
            let differs = s.who.entry(who.device.to_vec()).or_insert(Differs {
                address: who.address.to_string(),
                at: who.at,
            });
            differs.at = differs.at.max(who.at);
            if first {
                s.first = now;
                s.signed = who.at;
                s.told = false;
                s.rechecked = false;
                Seen::Reply
            } else if !s.told
                && now.duration_since(s.first) >= SPLIT_CONFIRM
                && who.at >= s.signed.saturating_add(SPLIT_CONFIRM.as_secs())
            {
                s.told = true;
                Seen::Warn
            } else {
                Seen::Nothing
            }
        }
    }
}

/// The device with key `device` no longer sees another group. The split
/// is over once none does.
fn agrees(split: &mut Option<Split>, device: &[u8]) -> Seen {
    let Some(s) = split.as_mut() else {
        return Seen::Nothing;
    };
    if s.who.remove(device).is_none() || !s.who.is_empty() {
        return Seen::Nothing;
    }
    let told = std::mem::take(&mut s.told);
    s.rechecked = false;
    // Kept only to remember whose marks were false.
    if s.refuted.is_empty() {
        *split = None;
    }
    if told { Seen::Healed } else { Seen::Nothing }
}

/// A device sent a text message that opened with the keys of this
/// device's `epoch`, signed at `who.at` by its own clock. A text message
/// is signed over the group as its sender has it, so the device is in
/// this group. If it said before that it sees another one in this epoch,
/// that was false: a device is in one group at a time, and cannot come
/// back to an epoch it left. Its marks then count for nothing while the
/// epoch lasts.
///
/// "Before" is by the times the device itself signed, not by what
/// arrived first: the server could hold a message back until after a
/// true mark.
pub(super) fn sealed_here(split: &mut Option<Split>, epoch: u64, who: Said<'_>) -> Seen {
    let Some(s) = split.as_mut().filter(|s| s.epoch == epoch) else {
        return Seen::Nothing;
    };
    if !s.who.get(who.device).is_some_and(|d| who.at > d.at) {
        return Seen::Nothing;
    }
    s.refuted.insert(who.device.to_vec());
    agrees(split, who.device)
}

/// The accounts of the devices that see another group, in order.
pub(super) fn who_differs(split: &Split) -> Vec<String> {
    let mut all: Vec<String> = split.who.values().map(|d| d.address.clone()).collect();
    all.sort();
    all.dedup();
    all
}

/// "Kim", "Kim and Sam", or "Kim, Sam and 2 more".
pub(super) fn names_words(names: &[String]) -> String {
    match names {
        [] => "someone".to_string(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
    }
}

/// What the user is told once, when the members of `to` (said as
/// `name`) no longer see the same group. `who` says which of them see
/// another one than this device, as [`names_words`] gives it.
pub(super) fn split_warning(to: &Target, name: &str, who: &str) -> String {
    match to {
        Target::Channel(_) => format!(
            "Warning: you and {who} do not see the same conversation in {name}. Its server may be faulty or hostile. Nothing more will be sent there until it is fixed."
        ),
        Target::Contact(_) => format!(
            "Warning: you and {name} do not see the same conversation. The server may be faulty or hostile. Nothing more will be sent to them until it is fixed."
        ),
    }
}

/// Why nothing is sent to a conversation whose group has split.
pub(super) fn split_why(to: &Target) -> &'static str {
    match to {
        Target::Channel(_) => {
            "people there do not see the same conversation, and its server may be faulty or hostile"
        }
        Target::Contact(_) => {
            "the two of you do not see the same conversation, and the server may be faulty or hostile"
        }
    }
}

/// What the user is told when a split is over.
pub(super) fn split_over(to: &Target, name: &str) -> String {
    match to {
        Target::Channel(_) => format!("People in {name} see the same conversation again."),
        Target::Contact(_) => format!("You and {name} see the same conversation again."),
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Tells room `id`, or one connection in it, which group this device
    /// sees. To the whole room it goes once for each epoch, unless
    /// `again`. Not while invisible, and not before the room was told
    /// this device is here.
    pub(super) fn mark_epoch(&mut self, id: &str, to: Option<u32>, again: bool) -> Option<Out> {
        if self.invisible() || self.keys.is_waiting(id) {
            return None;
        }
        let epoch = self.keys.epoch(id)?;
        let r = self.rooms.get(id)?;
        if !r.opened
            || r.closed
            || r.shut_out
            || (to.is_none() && !again && r.marked == Some(epoch))
        {
            return None;
        }
        let key = r.key.clone();
        let heads = if r.group.conflicting_head {
            // This control message compares only the already released
            // epoch. Never attach directory information or open MLS
            // output when investigating a disagreement.
            if r.group.held() {
                return None;
            }
            let policy = self.policy(id);
            if self
                .keys
                .members(id)
                .iter()
                .any(|m| !policy.known(m) || !policy.trusted(m))
            {
                return None;
            }
            Vec::new()
        } else {
            if !r.announced || !self.keys.is_ready(id) || !self.room_clean(id) {
                return None;
            }
            self.mark_heads(id)
        };
        let data = self.keys.seal_epoch_mark(&key, unix_now(), &heads)?;
        if to.is_none()
            && let Some(r) = self.rooms.get_mut(id)
        {
            r.marked = Some(epoch);
        }
        Some(room(RoomRequest::Post {
            room: id.to_string(),
            to,
            data,
        }))
    }

    /// A member of room `id`, on connection `from`, said which group
    /// they see.
    pub(super) fn epoch_marked(&mut self, id: &str, from: u32, data: &[u8]) -> Vec<Out> {
        let Some(key) = self.rooms.get(id).map(|r| r.key.clone()) else {
            return Vec::new();
        };
        let Some(epoch) = self.keys.epoch(id) else {
            return Vec::new();
        };
        let Some(opened) = self.keys.open_epoch_mark(&key, data, unix_now()) else {
            tracing::debug!("an epoch mark that does not open");
            return Vec::new();
        };
        let hermod_e2ee::OpenedMark {
            member,
            view,
            at,
            heads,
        } = opened;
        // Someone who should not be in the group is not believed, as
        // their notes are not.
        if !self.policy(id).trusted(&member) {
            return Vec::new();
        }
        let mut out = self.heads_seen(id, &member.address, heads);
        let Some(r) = self.rooms.get_mut(id) else {
            return Vec::new();
        };
        let to = r.conversation.clone();
        let seen = seen(
            &mut r.split,
            epoch,
            Said::by(&member, at),
            view,
            Instant::now(),
        );
        let differ = r.split.as_ref().map(who_differs).unwrap_or_default();
        let name = self.said_name(&to);
        match seen {
            Seen::Nothing => {}
            Seen::Reply => {
                tracing::warn!(epoch, "a member sees another group in the same epoch");
                let at = recheck_at(Instant::now(), self.marks_due.get(id).copied());
                self.split_check = Some(self.split_check.map_or(at, |c| c.max(at)));
                out.extend(self.mark_epoch(id, Some(from), true));
            }
            Seen::Warn => {
                tracing::warn!(epoch, "the conversation's group has split");
                let who = self.differ_words(&differ);
                self.say(split_warning(&to, &name, &who));
            }
            Seen::Healed => self.say(split_over(&to, &name)),
        }
        out
    }

    /// The people at `addresses`, as the warning names them: by the
    /// names the user knows them by, this account's other devices last.
    fn differ_words(&self, addresses: &[String]) -> String {
        let mut names: Vec<String> = addresses
            .iter()
            .filter(|a| **a != self.address)
            .map(|a| self.display(a))
            .collect();
        if names.len() < addresses.len() {
            names.push("another of your devices".to_string());
        }
        names_words(&names)
    }

    /// `member` sent a text message, signed at `at` by its clock, that
    /// opened with the keys of this device's epoch in room `id`: see
    /// [`sealed_here`].
    pub(super) fn sealed_in_epoch(&mut self, id: &str, member: &Member, at: u64) {
        if !self.rooms.get(id).is_some_and(|r| r.split.is_some()) {
            return;
        }
        let Some(epoch) = self.keys.epoch(id) else {
            return;
        };
        let Some(r) = self.rooms.get_mut(id) else {
            return;
        };
        let to = r.conversation.clone();
        let before = r.split.as_ref().map_or(0, |s| s.refuted.len());
        let seen = sealed_here(&mut r.split, epoch, Said::by(member, at));
        if r.split.as_ref().map_or(0, |s| s.refuted.len()) > before {
            tracing::warn!(
                epoch,
                "a member that said it sees another group is in this one: what it says of the group is ignored"
            );
        }
        if seen == Seen::Healed {
            let name = self.said_name(&to);
            self.say(split_over(&to, &name));
        }
    }

    /// Says again which group this device sees in the rooms where a split
    /// was seen and not yet confirmed, so that the others can confirm it
    /// and answer.
    pub(super) fn split_due(&mut self) -> Vec<Out> {
        self.split_check = None;
        let mut due = Vec::new();
        for (id, r) in &mut self.rooms {
            if let Some(s) = &mut r.split
                && !s.rechecked
                && !s.who.is_empty()
            {
                s.rechecked = true;
                due.push(id.clone());
            }
        }
        due.iter()
            .filter_map(|id| self.mark_epoch(id, None, true))
            .collect()
    }

    /// Why nothing may be sent to room `id` now, if its group has split:
    /// see [`split_why`]. A split seen in an epoch this device has left is
    /// forgotten.
    pub(super) fn split_why(&mut self, id: &str) -> Option<&'static str> {
        if self.log_views.split.contains_key(id) {
            return Some(super::log_views::SPLIT_VIEW_WHY);
        }
        let epoch = self.keys.epoch(id);
        let r = self.rooms.get_mut(id)?;
        if r.split.as_ref().is_some_and(|s| Some(s.epoch) != epoch) {
            r.split = None;
        }
        r.split
            .as_ref()
            .filter(|s| s.told)
            .map(|_| split_why(&r.conversation))
    }

    /// Whether `data`, posted to a room, is an epoch mark.
    pub(super) fn is_epoch_mark(data: &[u8]) -> bool {
        Device::is_epoch_mark(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device of Kim's and one of Sam's, and marks they signed at 100.
    const KIM: Said<'static> = Said {
        device: b"kim's device",
        address: "kim@example.org",
        at: 100,
    };
    const SAM: Said<'static> = Said {
        device: b"sam's device",
        address: "sam@example.net",
        at: 100,
    };

    /// The same device and account, in a mark signed at `at`.
    fn at(said: Said<'static>, at: u64) -> Said<'static> {
        Said { at, ..said }
    }

    #[tokio::test]
    async fn a_split_is_believed_once_it_lasts_and_ends_with_the_epoch() {
        let start = Instant::now();
        let later = start + SPLIT_CONFIRM;
        let mut split = None;

        // Members in other epochs, or in the same group, say nothing.
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::OtherEpoch, start),
            Seen::Nothing
        );
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Same, start),
            Seen::Nothing
        );
        assert!(split.is_none());

        // The first sight of a split is answered, not believed: the group
        // may be on its way to being set up again.
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Split, start),
            Seen::Reply
        );
        assert_eq!(
            seen(
                &mut split,
                5,
                KIM,
                GroupView::Split,
                start + Duration::from_secs(1)
            ),
            Seen::Nothing
        );
        assert!(!split.as_ref().unwrap().told);
        // Seen again after a while, it is: the user is warned, once.
        assert_eq!(
            seen(&mut split, 5, at(SAM, 104), GroupView::Split, later),
            Seen::Warn
        );
        assert_eq!(
            seen(&mut split, 5, at(KIM, 104), GroupView::Split, later),
            Seen::Nothing
        );
        assert!(split.as_ref().unwrap().told);

        // It is over when everyone who saw another group sees this one.
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Same, later),
            Seen::Nothing
        );
        assert_eq!(
            seen(&mut split, 5, SAM, GroupView::Same, later),
            Seen::Healed
        );
        assert!(split.is_none());

        // A split that did not last is dropped without a word.
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Split, start),
            Seen::Reply
        );
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Same, later),
            Seen::Nothing
        );
        assert!(split.is_none());

        // What was seen in an epoch this device has left counts for
        // nothing: the next sight starts over.
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Split, start),
            Seen::Reply
        );
        assert_eq!(
            seen(&mut split, 6, KIM, GroupView::Split, later),
            Seen::Reply
        );
        assert_eq!(split.as_ref().unwrap().epoch, 6);
        assert_eq!(
            seen(&mut split, 7, KIM, GroupView::Same, later),
            Seen::Nothing
        );
        assert!(split.is_none());
    }

    #[tokio::test]
    async fn a_device_that_is_in_this_group_after_all_is_not_believed() {
        let start = Instant::now();
        let later = start + SPLIT_CONFIRM;
        let mut split = None;

        // Kim's device says it sees another group, and the user is
        // warned.
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Split, start),
            Seen::Reply
        );
        assert_eq!(
            seen(&mut split, 5, at(KIM, 104), GroupView::Split, later),
            Seen::Warn
        );
        assert_eq!(who_differs(split.as_ref().unwrap()), ["kim@example.org"]);

        // A message it signed before its latest mark, or in the same
        // second, shows nothing: the server may have held it back, and
        // a device can have left this group since.
        assert_eq!(sealed_here(&mut split, 5, at(KIM, 101)), Seen::Nothing);
        assert_eq!(sealed_here(&mut split, 5, at(KIM, 104)), Seen::Nothing);
        // Nor does one from someone else, or one read in another epoch.
        assert_eq!(sealed_here(&mut split, 5, at(SAM, 200)), Seen::Nothing);
        assert_eq!(sealed_here(&mut split, 6, at(KIM, 200)), Seen::Nothing);
        assert!(split.as_ref().unwrap().told);

        // One it signed afterwards does: it is in this group, so its
        // mark was false, and the split is over.
        assert_eq!(sealed_here(&mut split, 5, at(KIM, 105)), Seen::Healed);
        assert!(!split.as_ref().unwrap().told);
        // What it says of the group counts for nothing from then on.
        assert_eq!(
            seen(&mut split, 5, at(KIM, 300), GroupView::Split, later),
            Seen::Nothing
        );
        assert_eq!(
            seen(
                &mut split,
                5,
                at(KIM, 300),
                GroupView::Split,
                later + SPLIT_CONFIRM
            ),
            Seen::Nothing
        );
        assert!(who_differs(split.as_ref().unwrap()).is_empty());

        // Others are still believed, from the first sighting on.
        assert_eq!(
            seen(&mut split, 5, SAM, GroupView::Split, later),
            Seen::Reply
        );
        assert_eq!(
            seen(
                &mut split,
                5,
                at(SAM, 110),
                GroupView::Split,
                later + SPLIT_CONFIRM
            ),
            Seen::Warn
        );
        // The latest mark counts: a message signed between two marks
        // shows nothing.
        assert_eq!(
            seen(
                &mut split,
                5,
                at(SAM, 150),
                GroupView::Split,
                later + SPLIT_CONFIRM
            ),
            Seen::Nothing
        );
        assert_eq!(sealed_here(&mut split, 5, at(SAM, 120)), Seen::Nothing);
        assert!(split.as_ref().unwrap().told);

        // In the next epoch everyone is believed again.
        assert_eq!(
            seen(&mut split, 6, at(KIM, 400), GroupView::Split, later),
            Seen::Reply
        );
    }

    /// A mark is good for five minutes, and the server carries it. One
    /// it holds back and gives again, or marks that several devices
    /// signed in the one moment a group was set up again, must not pass
    /// for a split that lasted.
    #[tokio::test]
    async fn marks_given_again_or_signed_in_one_moment_do_not_confirm_a_split() {
        let start = Instant::now();
        let later = start + SPLIT_CONFIRM;
        let much_later = later + Duration::from_secs(60);
        let mut split = None;
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Split, start),
            Seen::Reply
        );
        // The same mark again, and an older one of the same device.
        for when in [later, much_later] {
            assert_eq!(
                seen(&mut split, 5, KIM, GroupView::Split, when),
                Seen::Nothing
            );
            assert_eq!(
                seen(&mut split, 5, at(KIM, 60), GroupView::Split, when),
                Seen::Nothing
            );
        }
        // Another device's mark from the same moment, held back, and
        // given again.
        for when in [later, much_later] {
            assert_eq!(
                seen(&mut split, 5, at(SAM, 101), GroupView::Split, when),
                Seen::Nothing
            );
        }
        let s = split.as_ref().unwrap();
        assert!(!s.told);
        // Both are remembered as seeing another group all the same.
        assert_eq!(who_differs(s), ["kim@example.org", "sam@example.net"]);
        // A mark signed after the split has lasted is believed, even
        // one that arrives at once: the wait is counted by the clocks
        // of those who signed, and by this device's own.
        assert_eq!(
            seen(&mut split, 5, at(KIM, 103), GroupView::Split, much_later),
            Seen::Nothing
        );
        assert_eq!(
            seen(&mut split, 5, at(KIM, 104), GroupView::Split, much_later),
            Seen::Warn
        );

        // And not before this device has waited itself, however late
        // the mark says it was signed.
        let mut split = None;
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Split, start),
            Seen::Reply
        );
        assert_eq!(
            seen(
                &mut split,
                5,
                at(KIM, 200),
                GroupView::Split,
                start + Duration::from_secs(1)
            ),
            Seen::Nothing
        );
        assert_eq!(
            seen(&mut split, 5, at(KIM, 201), GroupView::Split, later),
            Seen::Warn
        );
    }

    #[tokio::test]
    async fn two_devices_of_one_account_are_told_apart() {
        let start = Instant::now();
        let later = start + SPLIT_CONFIRM;
        let other = Said {
            device: b"kim's other device",
            ..KIM
        };
        let mut split = None;
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Split, start),
            Seen::Reply
        );
        // Her other device seeing this group does not end it.
        assert_eq!(
            seen(&mut split, 5, other, GroupView::Same, later),
            Seen::Nothing
        );
        assert_eq!(
            seen(&mut split, 5, at(other, 104), GroupView::Split, later),
            Seen::Warn
        );
        // She is named once.
        assert_eq!(who_differs(split.as_ref().unwrap()), ["kim@example.org"]);
        assert_eq!(
            seen(&mut split, 5, KIM, GroupView::Same, later),
            Seen::Nothing
        );
        assert_eq!(
            seen(&mut split, 5, other, GroupView::Same, later),
            Seen::Healed
        );
        assert!(split.is_none());
    }

    /// Kim's device sees a split while its own mark to everyone still
    /// waits, by up to 3 seconds. Sam's
    /// device, which hears from Kim first by that mark, believes the
    /// split from Kim's next one all the same.
    #[tokio::test]
    async fn a_member_whose_first_mark_was_late_is_still_believed() {
        let seen_at = Instant::now();
        for delay in [0, 1000, 2000, 2500, 3000] {
            let due = seen_at + Duration::from_millis(delay);
            let again = recheck_at(seen_at, Some(due));
            let mut split = None;
            let signed = |at: Instant| at.duration_since(seen_at).as_secs() + 100;
            assert_eq!(
                seen(&mut split, 5, at(KIM, signed(due)), GroupView::Split, due),
                Seen::Reply
            );
            assert_eq!(
                seen(
                    &mut split,
                    5,
                    at(KIM, signed(again)),
                    GroupView::Split,
                    again
                ),
                Seen::Warn,
                "first mark {delay} ms late"
            );
        }
        assert_eq!(recheck_at(seen_at, None), seen_at + SPLIT_RECHECK);
    }

    #[test]
    fn the_warning_names_the_conversation() {
        let channel = Target::Channel("#General@example.org".into());
        let contact = Target::Contact("kim@example.net".into());
        let names =
            |all: &[&str]| names_words(&all.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(names(&["Sam"]), "Sam");
        assert_eq!(names(&["Sam", "Bo"]), "Sam and Bo");
        assert_eq!(names(&["Sam", "Bo", "Ana", "Root"]), "Sam, Bo and 2 more");
        assert_eq!(
            split_warning(&channel, "General on example.org", "Sam and Bo"),
            "Warning: you and Sam and Bo do not see the same conversation in General on example.org. Its server may be faulty or hostile. Nothing more will be sent there until it is fixed."
        );
        assert_eq!(
            split_warning(&contact, "Kim", "Kim"),
            "Warning: you and Kim do not see the same conversation. The server may be faulty or hostile. Nothing more will be sent to them until it is fixed."
        );
        assert_eq!(
            split_over(&channel, "General on example.org"),
            "People in General on example.org see the same conversation again."
        );
        assert_eq!(
            split_over(&contact, "Kim"),
            "You and Kim see the same conversation again."
        );
        assert!(split_why(&channel).starts_with("people there"));
        assert!(split_why(&contact).starts_with("the two of you"));
    }
}
