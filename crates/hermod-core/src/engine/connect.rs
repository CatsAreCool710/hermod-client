//! Connecting and disconnecting channels.
//!
//! An account that disconnects a channel stays one of its members: its
//! devices keep their place in the channel's encrypted group, and its
//! role and the channel stay in its lists. Its devices stop opening the
//! channel's room, so nothing from the channel comes live and no push
//! wakes a device for it. What was said meanwhile comes from the
//! channel's stored history when the account connects again, as after
//! being offline.
//!
//! The setting is the account's, kept in its vault, so every device of
//! the account follows it.
//!
//! The other members are told with a note sealed like a message, which
//! only the channel's members can read and which the sender's device
//! signs: who can hear a channel is worked out on each device, and a
//! server's word alone never takes someone off that count. A device
//! says it is disconnecting before it leaves the room, and refuses to
//! disconnect a channel it cannot tell. A reconnect is told as soon as
//! one of the account's devices has the channel open again.

use std::collections::BTreeMap;

use hermod_proto::{RoomRequest, Target};

use super::{Mic, Note, Out, Session, Speaker, room, target_words};

/// What the history store keeps a channel's disconnected members under.
fn kept_name(room: &str) -> String {
    format!("disconnected:{room}")
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Whether the account disconnected this channel.
    pub(super) fn disconnected(&self, channel: &str) -> bool {
        self.vault
            .disconnected
            .contains(&hermod_proto::channel_key(channel))
    }

    /// Whether this device follows room `id`: every contact's, and every
    /// channel the account did not disconnect. An account that is local
    /// to its server follows no room that other servers can reach.
    pub(super) fn follows(&self, id: &str) -> bool {
        match self.rooms.get(id).map(|r| &r.conversation) {
            Some(Target::Channel(name)) => {
                !self.disconnected(name) && !self.local_blocks_channel(name)
            }
            Some(Target::Contact(name)) => !self.local_blocks_contact(name),
            None => true,
        }
    }

    /// The channel a command is for, if the account disconnected it and
    /// the command needs its room open.
    pub(super) fn wants_closed_channel(&self, command: &super::Command) -> Option<String> {
        use super::Command;
        let channel = match command {
            Command::Nudge(Target::Channel(c))
            | Command::PlayMissed(Target::Channel(c))
            | Command::PlayItem {
                conversation: Target::Channel(c),
                ..
            }
            | Command::WhoCanHear(Target::Channel(c))
            | Command::SetRetention(Target::Channel(c), _)
            | Command::SendMessage {
                to: Target::Channel(c),
                ..
            }
            | Command::React {
                conversation: Target::Channel(c),
                ..
            }
            | Command::DeleteItem {
                conversation: Target::Channel(c),
                everywhere: true,
                ..
            }
            | Command::Who(c)
            | Command::ChannelLink(c)
            | Command::ChannelLinks(c)
            | Command::RevokeChannelLinks(c)
            | Command::JoinRequests(c)
            | Command::ChannelStaff(c)
            | Command::InviteToChannel { channel: c, .. }
            | Command::CreateChannelLink { channel: c, .. }
            | Command::RevokeChannelLink { channel: c, .. }
            | Command::AnswerJoinRequest { channel: c, .. }
            | Command::Moderate { channel: c, .. } => c,
            Command::Scripted(inner) => return self.wants_closed_channel(inner),
            _ => return None,
        };
        self.disconnected(channel).then(|| channel.clone())
    }

    /// What is said when something needs a channel that is disconnected.
    pub(super) fn closed_words(channel: &str) -> String {
        format!(
            "{} is disconnected. Connect it first.",
            super::channel_words(channel)
        )
    }

    /// Connects or disconnects a channel for the whole account.
    pub(super) fn set_connected(&mut self, to: Target, connected: bool) -> Vec<Out> {
        let Target::Channel(channel) = &to else {
            self.say(
                "Only channels are connected and disconnected. To stop hearing a contact, mute their voice.",
            );
            return Vec::new();
        };
        let Some(id) = self.room_of(&to) else {
            self.say(format!("{channel} is not in your channels."));
            return Vec::new();
        };
        let shown = target_words(&to);
        let key = hermod_proto::channel_key(channel);
        if connected == !self.disconnected(channel) {
            self.say(if connected {
                format!("{shown} is connected already.")
            } else {
                format!("{shown} is disconnected already.")
            });
            return Vec::new();
        }
        if connected {
            self.say(format!(
                "Connected {shown}. What was said while it was disconnected comes from its history."
            ));
            // The others are told once the channel is open here.
            return self.edit(move |v| {
                v.disconnected.remove(&key);
                v.connection_owed.insert(key.clone());
            });
        }
        // The others are told first, so that nobody counts this account
        // among those who can hear once it is gone. A channel that
        // cannot be told now stays connected.
        let Some(note) = self.disconnect_note(&id) else {
            self.say(format!(
                "{shown} is not open on this device yet, so its members cannot be told. Try again in a moment."
            ));
            return Vec::new();
        };
        self.say(format!(
            "Disconnected {shown}. You stay a member. Nothing from it comes until you connect it again, and you do not count among those who can hear."
        ));
        let mut out = vec![note];
        out.extend(self.edit(move |v| {
            v.disconnected.insert(key.clone());
            v.connection_owed.remove(&key);
        }));
        out
    }

    /// The note that says this account disconnects room `id`, if the
    /// room is open here and everyone in it checks out: only then can
    /// its members be told.
    pub(super) fn disconnect_note(&mut self, id: &str) -> Option<Out> {
        let ready =
            self.rooms.get(id).is_some_and(|r| r.opened && r.secured) && self.room_clean(id);
        ready.then(|| self.connection_note(id, false)).flatten()
    }

    /// The note that tells a channel's members whether this account is
    /// connected, sealed like a message.
    fn connection_note(&mut self, id: &str, connected: bool) -> Option<Out> {
        let (data, item) = self.seal_note(id, &Note::Connection { connected })?;
        Some(room(RoomRequest::Message {
            room: id.to_string(),
            data,
            item,
            owner: None,
        }))
    }

    /// Tells a channel that this account is connected again, where that
    /// is owed: once the channel is open here and everyone in it checks
    /// out.
    pub(super) fn pay_connection(&mut self, id: &str) -> Vec<Out> {
        let Some(Target::Channel(channel)) = self.rooms.get(id).map(|r| r.conversation.clone())
        else {
            return Vec::new();
        };
        let key = hermod_proto::channel_key(&channel);
        if !self.vault.connection_owed.contains(&key) || self.disconnected(&channel) {
            return Vec::new();
        }
        if !self.rooms.get(id).is_some_and(|r| r.opened && r.secured) {
            return Vec::new();
        }
        let Some(note) = self.connection_note(id, true) else {
            return Vec::new();
        };
        let mut out = vec![note];
        out.extend(self.edit(move |v| {
            v.connection_owed.remove(&key);
        }));
        out
    }

    /// The members of room `id` who said they disconnected it, with
    /// when: kept on this device, since a note comes once.
    pub(super) fn away(&mut self, id: &str) -> &BTreeMap<String, u64> {
        if !self.away.contains_key(id) {
            let kept = self
                .history
                .seen(&kept_name(id))
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default();
            self.away.insert(id.to_string(), kept);
        }
        &self.away[id]
    }

    /// The members who disconnected the channel and have no device in
    /// it now. One with a device in it hears, whatever it said before:
    /// the word that it connected again may never have come, or may
    /// carry an earlier time than the one it follows, and someone who
    /// hears is never left out of who can hear.
    pub(super) fn away_now(&mut self, id: &str) -> std::collections::BTreeSet<String> {
        let here = self.here(id);
        self.away(id)
            .keys()
            .filter(|address| !here.contains(*address))
            .cloned()
            .collect()
    }

    /// A member said whether their account is connected to the channel:
    /// the newest word of each account counts.
    pub(super) fn connection_said(&mut self, id: &str, address: &str, connected: bool, at: u64) {
        if !matches!(
            self.rooms.get(id).map(|r| &r.conversation),
            Some(Target::Channel(_))
        ) {
            return;
        }
        let mut away = self.away(id).clone();
        let changed = match (connected, away.get(address).copied()) {
            (true, Some(since)) if at >= since => away.remove(address).is_some(),
            (false, None) => away.insert(address.to_string(), at).is_none(),
            (false, Some(since)) if at > since => {
                away.insert(address.to_string(), at);
                false
            }
            _ => false,
        };
        let json = (!away.is_empty())
            .then(|| serde_json::to_string(&away).ok())
            .flatten();
        if let Err(e) = self.history.set_seen(&kept_name(id), json.as_deref()) {
            tracing::warn!("keeping who disconnected a channel: {e:#}");
        }
        self.away.insert(id.to_string(), away);
        if changed {
            self.lists_changed();
        }
    }

    /// A channel is gone from the lists: so is what was kept of who
    /// disconnected it.
    pub(super) fn forget_away(&mut self, id: &str) {
        self.away.remove(id);
        let _ = self.history.set_seen(&kept_name(id), None);
    }

    /// Who would hear a turn started now: the listeners, without the
    /// members who disconnected the channel and those whose devices in
    /// it all play another channel.
    pub(super) fn hearing_now(&mut self, id: &str) -> Vec<hermod_e2ee::audience::Listener> {
        let away = self.away_now(id);
        let elsewhere = self.listening_elsewhere(id);
        self.hearing(id)
            .into_iter()
            .filter(|l| !away.contains(&l.address) && !elsewhere.contains(&l.address))
            .collect()
    }

    /// Stops following the rooms of channels the account disconnected,
    /// and follows again those it connected. A room that is not followed
    /// stays in the lists, with its keys and its history.
    pub(super) fn follow_connections(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        let ids: Vec<String> = self.rooms.keys().cloned().collect();
        for id in ids {
            let follow = self.follows(&id);
            let Some(r) = self.rooms.get_mut(&id) else {
                continue;
            };
            if follow != r.closed {
                continue;
            }
            if follow {
                if !matches!(
                    self.keys.retirement_state(&id),
                    Ok(hermod_e2ee::retirement::Action::Keep)
                ) {
                    continue;
                }
                r.closed = false;
                out.extend(self.open_room(&id));
                continue;
            }
            // As when a room is new: everything the server said of it
            // is asked again when it is connected.
            r.closed = true;
            r.opened = false;
            r.unreachable = None;
            r.subs.clear();
            r.avail.clear();
            r.fetching = false;
            r.failures = 0;
            r.announced = false;
            r.secured = false;
            r.warned = false;
            r.clean = false;
            // The authenticated session ends with the open connection.
            // Otherwise channel_state can release a stale epoch before
            // the new binding and consume unread history without its keys.
            *r.group = Default::default();
            self.keys.hold_output(&id);
            self.unanswered.remove(&id);
            r.caught_up = false;
            r.pending_voice = None;
            r.voice_due = None;
            r.welcome.clear();
            r.resealed = None;
            r.marked = None;
            r.split = None;
            self.room_gone(&id);
            if let Some(watch) = self.watch_id(&id) {
                self.watched.remove(&id);
                out.push(room(RoomRequest::Unwatch {
                    room: id.clone(),
                    watch,
                }));
            }
            out.push(room(RoomRequest::Leave { room: id }));
        }
        out
    }
}
