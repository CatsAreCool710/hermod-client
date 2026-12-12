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
//! ([`heimdall_e2ee::Device::seal_epoch_mark`]), sent with its presence
//! and after each change. A mark is sealed with the room's key, not the
//! epoch's, because the members who must read it are the ones who no
//! longer share an epoch's keys. A member in the same epoch number with
//! another group is a split. It is believed only when it is seen again a
//! few seconds later, so that a group being set up again does not raise a
//! false alarm. Then the user is warned once, and nothing more is sent
//! there until this device's group changes or those members see the same
//! group again.
//!
//! A device that is invisible sends no marks, as it sends no presence: a
//! mark is signed, and would say it is connected. It still reads them.

use std::collections::HashSet;
use std::time::Duration;

use heimdall_e2ee::{Device, GroupView};
use heimdall_proto::{RoomRequest, Target};
use tokio::time::Instant;

use super::{Mic, Out, Session, Speaker, room, unix_now};

/// How long a split must last before it is believed.
pub(super) const SPLIT_CONFIRM: Duration = Duration::from_secs(4);

/// How long after a split is first seen this device says which group it
/// sees again, so that the others can confirm it.
pub(super) const SPLIT_RECHECK: Duration = Duration::from_secs(6);

/// Members of a room who see another group than this device does.
#[derive(Debug)]
pub(super) struct Split {
    /// This device's epoch when they said so. Once it moves on, what
    /// they said is about a group this device has left behind.
    epoch: u64,
    /// When the first of them said so.
    first: Instant,
    /// Their addresses.
    who: HashSet<String>,
    /// The user was warned. Nothing is sent to the room while so.
    told: bool,
    /// This device said which group it sees again, to have it confirmed.
    rechecked: bool,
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

/// Takes what `who` says of the group, as this device in `epoch` reads
/// it at `now`.
pub(super) fn seen(
    split: &mut Option<Split>,
    epoch: u64,
    who: &str,
    view: GroupView,
    now: Instant,
) -> Seen {
    // What was seen in an epoch this device has left says nothing now.
    if split.as_ref().is_some_and(|s| s.epoch != epoch) {
        *split = None;
    }
    match (view, split.as_mut()) {
        (GroupView::OtherEpoch, _) | (GroupView::Same, None) => Seen::Nothing,
        (GroupView::Same, Some(s)) => {
            s.who.remove(who);
            if !s.who.is_empty() {
                return Seen::Nothing;
            }
            let told = s.told;
            *split = None;
            if told { Seen::Healed } else { Seen::Nothing }
        }
        (GroupView::Split, None) => {
            *split = Some(Split {
                epoch,
                first: now,
                who: HashSet::from([who.to_string()]),
                told: false,
                rechecked: false,
            });
            Seen::Reply
        }
        (GroupView::Split, Some(s)) => {
            s.who.insert(who.to_string());
            if !s.told && now.duration_since(s.first) >= SPLIT_CONFIRM {
                s.told = true;
                Seen::Warn
            } else {
                Seen::Nothing
            }
        }
    }
}

/// What the user is told once, when the members of `to` (said as
/// `name`) no longer see the same group.
pub(super) fn split_warning(to: &Target, name: &str) -> String {
    match to {
        Target::Channel(_) => format!(
            "Warning: people in {name} do not see the same conversation. Its server may be faulty or hostile. Nothing more will be sent there until it is fixed."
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
        if self.invisible()
            || !self.keys.is_ready(id)
            || self.keys.is_waiting(id)
            || !self.room_clean(id)
        {
            return None;
        }
        let epoch = self.keys.epoch(id)?;
        let r = self.rooms.get(id)?;
        if !r.announced || (to.is_none() && !again && r.marked == Some(epoch)) {
            return None;
        }
        let key = r.key.clone();
        let data = self.keys.seal_epoch_mark(&key, unix_now())?;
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
        let Some((member, view)) = self.keys.open_epoch_mark(&key, data, unix_now()) else {
            tracing::debug!("an epoch mark that does not open");
            return Vec::new();
        };
        // Someone who should not be in the group is not believed, as
        // their notes are not.
        if !self.policy(id).trusted(&member) {
            return Vec::new();
        }
        let Some(r) = self.rooms.get_mut(id) else {
            return Vec::new();
        };
        let to = r.conversation.clone();
        let seen = seen(&mut r.split, epoch, &member.address, view, Instant::now());
        let name = self.said_name(&to);
        match seen {
            Seen::Nothing => Vec::new(),
            Seen::Reply => {
                tracing::warn!(epoch, "a member sees another group in the same epoch");
                self.split_check = Some(Instant::now() + SPLIT_RECHECK);
                self.mark_epoch(id, Some(from), true).into_iter().collect()
            }
            Seen::Warn => {
                tracing::warn!(epoch, "the conversation's group has split");
                self.say(split_warning(&to, &name));
                Vec::new()
            }
            Seen::Healed => {
                self.say(split_over(&to, &name));
                Vec::new()
            }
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

    #[tokio::test]
    async fn a_split_is_believed_once_it_lasts_and_ends_with_the_epoch() {
        let start = Instant::now();
        let later = start + SPLIT_CONFIRM;
        let mut split = None;

        // Members in other epochs, or in the same group, say nothing.
        assert_eq!(
            seen(
                &mut split,
                5,
                "kim@example.org",
                GroupView::OtherEpoch,
                start
            ),
            Seen::Nothing
        );
        assert_eq!(
            seen(&mut split, 5, "kim@example.org", GroupView::Same, start),
            Seen::Nothing
        );
        assert!(split.is_none());

        // The first sight of a split is answered, not believed: the group
        // may be on its way to being set up again.
        assert_eq!(
            seen(&mut split, 5, "kim@example.org", GroupView::Split, start),
            Seen::Reply
        );
        assert_eq!(
            seen(
                &mut split,
                5,
                "kim@example.org",
                GroupView::Split,
                start + Duration::from_secs(1)
            ),
            Seen::Nothing
        );
        assert!(!split.as_ref().unwrap().told);
        // Seen again after a while, it is: the user is warned, once.
        assert_eq!(
            seen(&mut split, 5, "sam@example.net", GroupView::Split, later),
            Seen::Warn
        );
        assert_eq!(
            seen(&mut split, 5, "kim@example.org", GroupView::Split, later),
            Seen::Nothing
        );
        assert!(split.as_ref().unwrap().told);

        // It is over when everyone who saw another group sees this one.
        assert_eq!(
            seen(&mut split, 5, "kim@example.org", GroupView::Same, later),
            Seen::Nothing
        );
        assert_eq!(
            seen(&mut split, 5, "sam@example.net", GroupView::Same, later),
            Seen::Healed
        );
        assert!(split.is_none());

        // A split that did not last is dropped without a word.
        assert_eq!(
            seen(&mut split, 5, "kim@example.org", GroupView::Split, start),
            Seen::Reply
        );
        assert_eq!(
            seen(&mut split, 5, "kim@example.org", GroupView::Same, later),
            Seen::Nothing
        );
        assert!(split.is_none());

        // What was seen in an epoch this device has left counts for
        // nothing: the next sight starts over.
        assert_eq!(
            seen(&mut split, 5, "kim@example.org", GroupView::Split, start),
            Seen::Reply
        );
        assert_eq!(
            seen(&mut split, 6, "kim@example.org", GroupView::Split, later),
            Seen::Reply
        );
        assert_eq!(split.as_ref().unwrap().epoch, 6);
        assert_eq!(
            seen(&mut split, 7, "kim@example.org", GroupView::Same, later),
            Seen::Nothing
        );
        assert!(split.is_none());
    }

    #[test]
    fn the_warning_names_the_conversation() {
        let channel = Target::Channel("General@example.org".into());
        let contact = Target::Contact("kim@example.net".into());
        assert_eq!(
            split_warning(&channel, "General on example.org"),
            "Warning: people in General on example.org do not see the same conversation. Its server may be faulty or hostile. Nothing more will be sent there until it is fixed."
        );
        assert_eq!(
            split_warning(&contact, "Kim"),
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
