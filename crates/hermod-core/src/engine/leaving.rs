//! Never infer the last account from a filtered candidate list. Count
//! only from a fresh observation matching this device's MLS checkpoint.

use hermod_proto::moderation::Level;
use serde::{Deserialize, Serialize};

/// Offer numbers are local to this login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ownership {
    Successor(String),
    HandOver(String),
    Promote(String),
    Accept(usize),
    Decline(usize),
    Withdraw(usize),
    Clear,
}
use super::{Mic, Out, Session, Speaker, channels};

/// What leaving a channel means, for an app to ask its user about
/// ([`super::Event::Leaving`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaveInfo {
    pub channel: String,
    pub kind: LeaveKind,
    /// The others in the channel, who could be made its Owner: their
    /// names as shown, and their addresses.
    pub members: Vec<LeaveMember>,
    /// The question, in words: what the app says or shows.
    pub question: String,
}

/// One of the others in a channel being left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaveMember {
    pub name: String,
    pub address: String,
}

/// What leaving a channel means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaveKind {
    /// Others stay, and so does the channel: leave or not.
    Leave,
    /// Nobody else is in this invite-only channel: leaving deletes it.
    /// Leave and delete it, or not.
    LastPrivate,
    /// The Owner alone in a public channel may disconnect or delete it.
    LastOwner,
    /// This account is the only Owner among the members, and others are
    /// in it: make one of them its Owner and leave, delete the channel,
    /// or neither. Leaving alone is not offered. Also for an Owner whose
    /// device is not in the channel's encrypted group, and so cannot tell
    /// who else is in it: with no members, so only deleting is offered.
    HandOver,
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// What leaving `channel` means for this account.
    pub(super) fn leave_info(
        &self,
        channel: &str,
        observed: Option<&hermod_proto::control::leave::Observation>,
        candidates: &[hermod_proto::binding::Account],
    ) -> LeaveInfo {
        let private = self.is_private(channel);
        let counted = observed.is_some();
        let mut members: Vec<_> = candidates
            .iter()
            .map(|a| LeaveMember {
                name: self.display(&a.address),
                address: a.address.clone(),
            })
            .collect();
        members.sort_by_key(|m| m.name.to_lowercase());
        let owner = self.my_level(channel) == Some(Level::Owner);
        let other_owner_in = self.channel_admins(channel).iter().any(|a| {
            a.level == Level::Owner
                && members
                    .iter()
                    .any(|m| hermod_proto::same_address(&m.address, &a.address))
        });
        let kind = match (observed.is_some_and(|o| o.accounts == 1), private, owner) {
            _ if !counted && owner => LeaveKind::HandOver,
            _ if !counted => LeaveKind::Leave,
            (true, true, true) => LeaveKind::LastPrivate,
            (true, true, false) => LeaveKind::Leave,
            (true, false, true) => LeaveKind::LastOwner,
            (true, false, false) => LeaveKind::Leave,
            (false, _, true) if !other_owner_in => LeaveKind::HandOver,
            (false, _, _) => LeaveKind::Leave,
        };
        let question = if counted || !owner {
            leave_question(channel, kind, private)
        } else {
            format!(
                "This device is not in {channel}'s encryption now, so it cannot tell who else is in it. To leave, make someone in it the Owner from a device that is, or delete {channel} for everyone."
            )
        };
        LeaveInfo {
            channel: channel.to_string(),
            kind,
            members,
            question,
        }
    }

    /// Queue the signed departure before forgetting any local state.
    pub(super) fn leave_channel(&mut self, name: &str) -> Vec<Out> {
        let id = self.channel_id(name);
        let mut out = self.leave_for_good(&id);
        if out.is_empty() {
            return out;
        }
        self.forget_history(&id);
        self.forget_away(&id);
        self.say(if self.is_private(name) {
            format!("Left {name}. To rejoin, you need a new invite.")
        } else {
            format!("Left {name}.")
        });
        let name = name.to_string();
        out.extend(self.edit(move |v| {
            channels::decline(v, &id);
            channels::forget_channel(v, &name, &id);
        }));
        out
    }
}

/// The question an app puts before leaving `channel`.
pub fn leave_question(channel: &str, kind: LeaveKind, private: bool) -> String {
    match kind {
        LeaveKind::Leave if private => {
            format!("Leave {channel}? To rejoin, you need a new invite.")
        }
        LeaveKind::Leave => format!("Leave {channel}?"),
        LeaveKind::LastPrivate => format!(
            "You are the last member of {channel}. Leaving deletes it for good. Leave and delete {channel}?"
        ),
        LeaveKind::LastOwner => format!(
            "You still own {channel}. Disconnect to stop hearing it and stay a member. To leave for good, hand it over first or delete it."
        ),
        LeaveKind::HandOver => format!(
            "You are the only Owner of {channel}. Before you leave, make someone in it the Owner, or delete {channel} for everyone."
        ),
    }
}
