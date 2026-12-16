//! Leaving a channel: what leaving means for it, and leaving it so that
//! it is never left without an Owner among its members.
//!
//! An app asks first ([`super::Command::Leaving`]) and is told what
//! leaving means ([`super::Event::Leaving`]), to put the right question
//! to its user:
//!
//! - The last member of an invite-only channel deletes it by leaving:
//!   nobody's device is left to let anyone in again, and its server
//!   deletes it.
//! - The only Owner among the members, with others in it, hands the
//!   channel to one of them ([`super::Command::HandOver`]) or deletes it
//!   for everyone. [`super::Command::Remove`] does neither: it says the
//!   same as `Leaving` and leaves nothing.
//! - Nobody signs themself off a channel's staff: the rules that come
//!   with a new staff list are signed by someone on it. So an Owner who
//!   hands a channel over, or leaves it to another Owner, stays on its
//!   staff list until an Owner in it takes them off.

use hermod_proto::moderation::Level;
use serde::{Deserialize, Serialize};

use super::moderation::{Moderate, RuleChange};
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
    /// Nobody else is in this public channel, which stays for others to
    /// find, and this account is an Owner: leave it, delete it, or
    /// neither.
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
    pub(super) fn leave_info(&mut self, channel: &str) -> LeaveInfo {
        let id = self.channel_id(channel);
        let private = self.is_private(channel);
        // Who else is in it comes from this device's view of the group,
        // which is empty, or behind, while the device is not in it (a
        // group too large to join, a join turned down or still on its
        // way): such a device does not count them, nor take itself for
        // the last.
        let counted = self.keys.is_ready(&id);
        let mut members: Vec<LeaveMember> = if counted {
            hermod_e2ee::audience::accounts(&self.keys.members(&id), &self.address)
                .into_iter()
                .map(|address| LeaveMember {
                    name: self.display(&address),
                    address,
                })
                .collect()
        } else {
            Vec::new()
        };
        members.sort_by_key(|m| m.name.to_lowercase());
        let owner = self.my_level(channel) == Some(Level::Owner);
        let other_owner_in = self.channel_admins(channel).iter().any(|a| {
            a.level == Level::Owner
                && members
                    .iter()
                    .any(|m| hermod_proto::same_address(&m.address, &a.address))
        });
        let kind = match (members.is_empty(), private, owner) {
            _ if !counted && owner => LeaveKind::HandOver,
            _ if !counted => LeaveKind::Leave,
            (true, true, _) => LeaveKind::LastPrivate,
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

    /// The user chose to leave `channel`: leave it, unless this account
    /// must hand it over first, which is said instead. The last member
    /// of an invite-only channel deletes it.
    pub(super) fn remove_channel(&mut self, channel: &str) -> Vec<Out> {
        let id = self.channel_id(channel);
        if !self.rooms.contains_key(&id) {
            self.say(format!("{channel} is not in your channels."));
            return Vec::new();
        }
        let info = self.leave_info(channel);
        match info.kind {
            LeaveKind::HandOver => {
                self.emit(super::Event::Leaving(info));
                Vec::new()
            }
            // Deleted for everyone as its Owner, so its server need not
            // be trusted to: the channel goes from the list once it is.
            LeaveKind::LastPrivate if self.my_level(channel) == Some(Level::Owner) => {
                self.moderate(channel, Moderate::Close)
            }
            kind => self.leave_channel(channel, kind == LeaveKind::LastPrivate),
        }
    }

    /// Makes the member `to` an Owner of `channel`, then leaves it. This
    /// account stays on its staff list, as nobody signs themself off it,
    /// until the new Owner takes it off.
    pub(super) fn hand_over(&mut self, channel: &str, to: &str) -> Vec<Out> {
        let id = self.channel_id(channel);
        if !self.rooms.contains_key(&id) {
            self.say(format!("{channel} is not in your channels."));
            return Vec::new();
        }
        if self.my_level(channel) != Some(Level::Owner) {
            self.say(format!("Only an Owner of {channel} can hand it over."));
            return Vec::new();
        }
        let info = self.leave_info(channel);
        let wanted = self.contact_address(to);
        let Some(member) = info
            .members
            .iter()
            .find(|m| {
                hermod_proto::same_address(&m.address, &wanted)
                    || m.name.eq_ignore_ascii_case(to.trim())
            })
            .cloned()
        else {
            self.say(format!(
                "{to} is not in {channel}. Only someone in it can be made its Owner."
            ));
            return Vec::new();
        };
        let key = match self
            .channel_admins(channel)
            .iter()
            .find(|a| hermod_proto::same_address(&a.address, &member.address))
        {
            Some(a) => a.key.clone(),
            None => match self.sealing_identity(&member.address, &member.name) {
                Ok((identity, _)) => identity.identity_key,
                Err(out) => return out,
            },
        };
        self.say(format!(
            "Making {} the Owner of {channel}, then leaving it. You stay on its staff list until its Owner takes you off.",
            member.name
        ));
        self.leave_after_rules
            .insert(id.clone(), channel.to_string());
        let pending = self.pending_rules.entry(id.clone()).or_default();
        pending
            .changes
            .push(RuleChange::SetStaff(hermod_proto::moderation::Admin {
                address: member.address,
                key,
                level: Level::Owner,
            }));
        self.send_rules(&id)
    }

    /// The staff changes made before leaving the channel in room `id`
    /// were taken: leave it now.
    pub(super) fn leave_when_ruled(&mut self, id: &str) -> Vec<Out> {
        match self.leave_after_rules.remove(id) {
            Some(channel) => self.leave_channel(&channel, false),
            None => Vec::new(),
        }
    }

    /// The staff changes made before leaving the channel in room `id`
    /// did not go through: the account stays in it.
    pub(super) fn leave_called_off(&mut self, id: &str) {
        if let Some(channel) = self.leave_after_rules.remove(id) {
            self.say(format!(
                "Could not change the staff of {channel}, so you are still in it. Try leaving again."
            ));
        }
    }

    /// Leaves `channel` for good, and forgets it here. `last` says it
    /// was the last member of an invite-only channel, which its server
    /// then deletes.
    pub(super) fn leave_channel(&mut self, name: &str, last: bool) -> Vec<Out> {
        let id = self.channel_id(name);
        self.forget_history(&id);
        self.forget_away(&id);
        let private = self.is_private(name);
        self.say(if last {
            format!("Left {name}. Nobody else was in it, so it is deleted.")
        } else if private {
            format!("Left {name}. To rejoin, you need a new invite.")
        } else {
            format!("Left {name}.")
        });
        // For good: the channel's server forgets the membership, so the
        // place is free for someone else. Sent before the room is
        // closed, while the request still finds its way to a channel's
        // server elsewhere.
        let mut out = self.leave_for_good(&id);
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
            "Nobody else is in {channel}. Leave it for others to find, or delete it for good?"
        ),
        LeaveKind::HandOver => format!(
            "You are the only Owner of {channel}. Before you leave, make someone in it the Owner, or delete {channel} for everyone."
        ),
    }
}
