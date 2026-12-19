//! An account that is local to its server.
//!
//! A local account is one no other server learns of: its server answers
//! other servers as for an account that does not exist, and refuses the
//! account's own requests that would reach another server or a channel
//! other servers can reach. The person sets it, or the server's admins
//! do, and then only they change it back.
//!
//! The server enforces all of it. What is here keeps the apps from
//! asking for what will be refused, and says why in the account's own
//! terms: a local account's devices do not open the conversations with
//! its contacts on other servers, which stay in its list as not
//! reachable, and they refuse to add or join what the account cannot
//! have, naming the server and whom it cannot reach.

use hermod_proto::{ClientMessage, Reach, Target};

use super::{Command, Event, Mic, Out, Session, Speaker, account, channels};

/// What a local account is told when it asks for someone, or a channel,
/// on another server: "Your account is local to example.org, so it
/// cannot reach kim@example.net."
pub fn local_cannot_reach(domain: &str, whom: &str) -> String {
    format!("Your account is local to {domain}, so it cannot reach {whom}.")
}

/// How an account stands, for where an app shows it: "This account is
/// local to example.org.", with who set it when that was the server's
/// admins.
pub fn local_account_words(domain: &str, on: bool, locked: bool) -> String {
    match (on, locked) {
        (true, true) => format!(
            "This account is local to {domain}. The Admins of {domain} set this, and only they can change it."
        ),
        (true, false) => format!("This account is local to {domain}."),
        (false, _) => "This account can reach other servers.".to_string(),
    }
}

/// "General", "General and Lobby", "General, Lobby and Den".
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// One review of the exact memberships shown before a voluntary restriction.
/// A signed roster change or a new group invalidates the confirmation.
#[derive(PartialEq, Eq)]
pub(super) struct ReviewedChannel {
    name: String,
    head: hermod_proto::control::Authority,
    position: hermod_proto::proposed::Position,
    owned: bool,
}

pub(super) struct Review {
    id: hermod_proto::binding::Id,
    channels: Vec<ReviewedChannel>,
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Whether the server said this account is local to it.
    pub(super) fn is_local_account(&self) -> bool {
        self.local_account.is_some_and(|(on, _)| on)
    }

    /// Whether a channel in the lists is closed to this account because
    /// the account is local and other servers can reach the channel.
    pub(super) fn local_blocks_channel(&self, name: &str) -> bool {
        self.is_local_account() && self.reach_of(name) != Reach::Local
    }

    /// Whether a contact cannot be reached because this account is local
    /// and the contact is on another server.
    pub(super) fn local_blocks_contact(&self, name: &str) -> bool {
        self.is_local_account() && self.elsewhere(name).is_some()
    }

    /// Whether a conversation is closed to this account because the
    /// account is local.
    pub(super) fn local_blocks(&self, target: &Target) -> bool {
        match target {
            Target::Channel(name) => self.local_blocks_channel(name),
            Target::Contact(name) => self.local_blocks_contact(name),
        }
    }

    /// The channels in the lists that other servers can reach, as they
    /// are said: what a local account cannot be in.
    fn reached_channels(&self) -> Vec<String> {
        self.vault
            .channels
            .iter()
            .filter(|name| self.reach_of(name) != Reach::Local)
            .cloned()
            .collect()
    }

    /// Why a local account cannot do what `command` asks, if it cannot:
    /// said in place of sending anything.
    pub(super) fn local_account_refuses(&self, command: &Command) -> Option<String> {
        if !self.is_local_account() {
            return None;
        }
        let domain = &self.domain;
        let reach = |whom: &str| Some(local_cannot_reach(domain, whom));
        // A person on another server.
        let person = |who: &str| {
            self.elsewhere(who)
                .and_then(|_| reach(&self.full_address(who)))
        };
        // A channel of this account's own server that other servers can
        // reach.
        let reached = |name: &str| {
            Some(format!(
                "Your account is local to {domain}, so it cannot join {}: other servers can reach that channel.",
                hermod_proto::channel_address(name, domain)
            ))
        };
        let no_open_channel = || {
            Some(format!(
                "Your account is local to {domain}, so it cannot create a channel that other servers can reach."
            ))
        };
        // What the sign typed in front of a name said, or else `open`.
        let asked = |name: &str, open: bool| {
            self.asked_reach
                .get(&hermod_proto::channel_key(name))
                .copied()
                .unwrap_or(if open { Reach::Federated } else { Reach::Local })
        };
        match command {
            Command::Scripted(inner) => self.local_account_refuses(inner),
            Command::AddContact(who) | Command::InviteToChannel { who, .. } => person(who),
            Command::AddContactLink(text) => {
                let link = text.parse::<hermod_proto::ContactLink>().ok()?;
                person(&link.address())
            }
            Command::TalkStart(Target::Contact(who))
            | Command::Nudge(Target::Contact(who))
            | Command::SendMessage {
                to: Target::Contact(who),
                ..
            } => person(who),
            Command::Talk | Command::TalkToggle => match &self.selected {
                Some(Target::Contact(who)) => person(who),
                _ => None,
            },
            Command::AddChannel(name) | Command::AskToJoin(name) => {
                if self.elsewhere(name).is_some() {
                    reach(name)
                } else if asked(name, false) == Reach::Federated {
                    reached(name)
                } else {
                    None
                }
            }
            Command::PublicChannels(Some(server)) => self
                .elsewhere(&format!("@{}", server.trim()))
                .and_then(|server| reach(&server)),
            Command::CreateChannel(name) | Command::CreatePrivateChannel(name) => {
                (asked(name, false) == Reach::Federated).then(no_open_channel)?
            }
            Command::NewChannel(new) => {
                (asked(&new.name, new.open) == Reach::Federated).then(no_open_channel)?
            }
            Command::JoinLink(text) | Command::AskJoinLink(text) => {
                if let Ok(link) = text.parse::<hermod_proto::ContactLink>() {
                    return person(&link.address());
                }
                let link = text.parse::<hermod_proto::ChannelLink>().ok()?;
                match self.elsewhere(&format!("@{}", link.domain)) {
                    Some(hub) => reach(&hermod_proto::channel_address(&link.name, &hub)),
                    None if !link.local => reached(&link.name),
                    None => None,
                }
            }
            Command::AcceptInvitation(id) => self
                .invitation_elsewhere(id)
                .and_then(|channel| reach(&channel)),
            // Opened, the channel is one that other servers reach, and
            // a local account is in none of those.
            Command::Moderate {
                what: super::Moderate::OpenToServers,
                ..
            } => Some(format!(
                "Your account is local to {domain}, so it cannot open a channel to other servers."
            )),
            _ => None,
        }
    }

    /// Drops what the sign in front of a channel's name said, for a
    /// command that was refused: no answer comes that would use it.
    pub(super) fn forget_asked_reach(&mut self, command: &Command) {
        let name = match command {
            Command::Scripted(inner) => return self.forget_asked_reach(inner),
            Command::AddChannel(name)
            | Command::CreateChannel(name)
            | Command::CreatePrivateChannel(name) => name,
            Command::NewChannel(new) => &new.name,
            _ => return,
        };
        self.asked_reach.remove(&hermod_proto::channel_key(name));
    }

    fn local_choices(&mut self) -> Option<Vec<ReviewedChannel>> {
        let names = self.reached_channels();
        let mut channels = Vec::with_capacity(names.len());
        for name in names {
            let id = self.channel_id(&name);
            let pin = self.keys.checkpoint(&id).ok()??;
            let base = pin.base();
            let room = self.rooms.get(&id)?;
            if !self.room_clean(&id)
                || !room.opened
                || room.fetching
                || !room.group.current_for_review(base.at)
                || self.pending_rules.get(&id).is_some_and(|p| p.is_busy())
                || self.keys.secret()?.identity_key() != pin.own().account.identity
            {
                return None;
            }
            let head = self.authority(&base)?;
            let owned = self.my_level(&name) == Some(hermod_proto::moderation::Level::Owner);
            channels.push(ReviewedChannel {
                name,
                head,
                position: base.at.clone(),
                owned,
            });
        }
        Some(channels)
    }

    /// Keep owned channels on the list as unreachable. Only the other
    /// channels named in the confirmed review get a signed departure.
    pub(super) fn set_local_account(
        &mut self,
        on: bool,
        review: Option<hermod_proto::binding::Id>,
    ) -> Vec<Out> {
        if review.is_some_and(|id| self.local_review.as_ref().is_none_or(|p| p.id != id)) {
            self.say(
                "That review is no longer current. Review your channels again. Nothing changed.",
            );
            return Vec::new();
        }
        let previous = self.local_review.take();
        let domain = self.domain.clone();
        let (was, locked) = self.local_account.unwrap_or((false, false));
        if locked {
            self.say(format!(
                "The Admins of {domain} made this account local to the server. Only they can change that."
            ));
            return Vec::new();
        }
        if was == on {
            self.say(if on {
                format!("This account is local to {domain} already.")
            } else {
                "This account can reach other servers already.".to_string()
            });
            return Vec::new();
        }
        if !on {
            return vec![account(ClientMessage::SetLocalAccount { on: false })];
        }
        let Some(channels) = self.local_choices() else {
            self.say("Connect your channels and wait for their membership to be checked before making this account local. Nothing changed.");
            return Vec::new();
        };
        if let Some(id) = review {
            if !previous.is_some_and(|p| p.id == id && p.channels == channels) {
                self.say("That review is no longer current. Review your channels again. Nothing changed.");
                return Vec::new();
            }
        } else if !channels.is_empty() {
            let mut question = format!("Make this account local to {domain}?");
            for owned in [true, false] {
                let names: Vec<_> = channels
                    .iter()
                    .filter(|c| c.owned == owned)
                    .map(|c| super::channel_words(&c.name))
                    .collect();
                if !names.is_empty() {
                    let them = if names.len() == 1 { "it" } else { "them" };
                    let names = and_list(&names);
                    if owned {
                        question.push_str(&format!(" You keep ownership and membership of {names}. You cannot reach {them} while the account is local."));
                    } else {
                        question.push_str(&format!(
                            " You leave {names} and must join again to return."
                        ));
                    }
                }
            }
            question
                .push_str(" Contacts on other servers stay in your list and cannot be reached.");
            let id = hermod_proto::binding::Id::fresh();
            self.local_review = Some(Review { id, channels });
            self.emit(Event::Confirm {
                question,
                command: Box::new(Command::SetLocalAccount {
                    on: true,
                    review: Some(id),
                }),
            });
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut left = Vec::new();
        let mut failed = false;
        for c in channels.into_iter().filter(|c| !c.owned) {
            let id = c.position.group.room;
            let departure = self.leave_for_good(&id);
            if departure.is_empty() {
                failed = true;
                break;
            }
            out.extend(departure);
            self.forget_history(&id);
            self.forget_away(&id);
            left.push((c.name, id));
        }
        if !left.is_empty() {
            let said: Vec<_> = left
                .iter()
                .map(|(name, _)| super::channel_words(name))
                .collect();
            self.say(format!("Left {}.", and_list(&said)));
            out.extend(self.edit(move |v| {
                for (name, id) in &left {
                    channels::decline(v, id);
                    channels::forget_channel(v, name, id);
                }
            }));
        }
        if failed {
            self.say("Could not save a departure. Your account has not been made local.");
            return out;
        }
        out.push(account(ClientMessage::SetLocalAccount { on: true }));
        out
    }

    /// The server said whether the account is local to it: at login if
    /// it is, and whenever that changes. The conversations other servers
    /// can reach close, or open again.
    pub(super) fn local_account_told(&mut self, on: bool, locked: bool) -> Vec<Out> {
        let before = self.local_account.replace((on, locked));
        if before != Some((on, locked)) {
            self.local_review = None;
        }
        let domain = self.domain.clone();
        self.emit(Event::LocalAccount {
            on,
            locked,
            domain: domain.clone(),
        });
        let (was, was_locked) = before.unwrap_or((false, false));
        // At login it is shown where the account's settings are, and not
        // said each time. A change while connected is said.
        let changed = before.is_some() || !self.rooms.is_empty();
        if changed && (was, was_locked) != (on, locked) {
            self.say(match (on, locked) {
                (true, true) => format!(
                    "The Admins of {domain} made this account local to the server. It cannot reach other servers, and your contacts on other servers cannot be reached. Only the Admins can change this."
                ),
                (true, false) if was => {
                    format!("You can change whether this account is local to {domain} again.")
                }
                (true, false) => format!(
                    "This account is local to {domain}. Your contacts on other servers stay in your list and cannot be reached."
                ),
                (false, _) => "This account can reach other servers again. Channels you left have to be joined again.".to_string(),
            });
        }
        if was == on {
            return Vec::new();
        }
        // Talking to someone who is out of reach now stops.
        if on
            && self
                .talk_target
                .clone()
                .is_some_and(|to| self.local_blocks(&to))
        {
            self.release();
        }
        let mut out = Vec::new();
        if !on {
            // A login while local cannot refresh remote directory
            // entries. Fetch those lists now, before reopening rooms.
            for address in self
                .vault
                .contacts
                .iter()
                .filter(|c| self.elsewhere(&c.name).is_some())
                .map(|c| self.contact_address(&c.name))
                .collect::<Vec<_>>()
            {
                out.extend(self.lookup(&address, true));
            }
        }
        out.extend(self.follow_connections());
        self.presence_changed();
        self.lists_changed();
        out
    }

    /// The server did not open room `id` because the account is local
    /// and other servers can reach the room. Said once for a channel
    /// this device still thought it could have.
    pub(super) fn local_refused(&mut self, id: &str) -> Vec<Out> {
        let Some(r) = self.rooms.get_mut(id) else {
            return Vec::new();
        };
        if r.closed {
            return Vec::new();
        }
        let conversation = r.conversation.clone();
        // The server knows better than this device how far a channel
        // reaches: one it calls reachable is kept as one.
        let mut out = Vec::new();
        // Only an invite-only channel's room does not say how far the
        // channel reaches.
        if let Target::Channel(name) = &conversation
            && self.is_private(name)
            && self.reach_of(name) == Reach::Local
        {
            let key = hermod_proto::channel_key(name);
            self.say(format!(
                "Your account is local to {}, so it cannot be in {}: other servers can reach that channel.",
                self.domain,
                super::channel_words(name)
            ));
            out.extend(self.edit(move |v| {
                v.open_channels.insert(key.clone());
            }));
        }
        if self.local_account.is_none() {
            // Told by the refusal before the server's own word came.
            self.local_account = Some((true, false));
        }
        out.extend(self.follow_connections());
        self.lists_changed();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_account_is_said_with_its_server_and_who_set_it() {
        assert_eq!(
            local_cannot_reach("example.org", "kim@example.net"),
            "Your account is local to example.org, so it cannot reach kim@example.net."
        );
        assert_eq!(
            local_account_words("example.org", true, false),
            "This account is local to example.org."
        );
        assert_eq!(
            local_account_words("example.org", true, true),
            "This account is local to example.org. The Admins of example.org set this, and only they can change it."
        );
        // Not local: whether the admins had set it does not matter.
        for locked in [false, true] {
            assert_eq!(
                local_account_words("example.org", false, locked),
                "This account can reach other servers."
            );
        }
    }

    #[test]
    fn channels_are_listed_as_they_are_said() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(and_list(&[]), "");
        assert_eq!(and_list(&names(&["General"])), "General");
        assert_eq!(and_list(&names(&["General", "Lobby"])), "General and Lobby");
        assert_eq!(
            and_list(&names(&["General", "Lobby", "Den"])),
            "General, Lobby and Den"
        );
    }
}
