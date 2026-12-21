//! Invite-only channels and channels' sealed welcome messages.
//!
//! An invite-only channel's room key is random, kept in the vault with the
//! channel's name, and handed on in invitations; the server keeps it as a
//! channel without knowing its name. A welcome message is sealed with the
//! channel's keys and pinned by its hash in the signed rules; members seal
//! it again as the group changes, so whoever joins can read it.

use hermod_e2ee::{Invite, RoomKey};
use std::collections::HashSet;

use hermod_proto::{
    ChannelLink, IdentityInfo, MoveNote, RoomRequest, Target, WelcomeNote, from_b64, to_b64,
};
use sha2::Digest;

use super::moderation::{Moderate, RuleChange};
use super::{
    InvitationInfo, Mic, NewChannel, Out, Session, Speaker, invitation_text, one_line, room,
};
use crate::audio::Tone;
use hermod_proto::Reach;
use hermod_proto::moderation::{Policy, SignedPolicy};

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    // --- invite-only channels ----------------------------------------------

    /// The room key of a channel in the lists: its own if it is
    /// invite-only, else the one made from its name.
    pub(super) fn channel_room(&self, name: &str) -> RoomKey {
        self.vault
            .private_channels
            .get(&hermod_proto::channel_key(name))
            .and_then(|k| from_b64(k))
            .and_then(|k| <[u8; 32]>::try_from(k).ok())
            .map(RoomKey::from_bytes)
            .unwrap_or_else(|| self.public_room(name))
    }

    /// The room key a channel's name gives, on the server that hosts it:
    /// the one it has while it is public. One on another server is kept
    /// as "#Name@domain".
    pub(super) fn public_room(&self, name: &str) -> RoomKey {
        let (local, domain) = super::channel_parts(name);
        RoomKey::for_channel(local, domain.unwrap_or(&self.domain), self.reach_of(name))
    }

    /// Whether a channel in the lists lives on this account's own
    /// server only, or other servers can reach it. One on another server
    /// is always one they can reach. One on this account's own server
    /// is once it was made so, or opened.
    pub(super) fn reach_of(&self, name: &str) -> Reach {
        if super::channel_parts(name).1.is_some()
            || self
                .vault
                .open_channels
                .contains(&hermod_proto::channel_key(name))
        {
            Reach::Federated
        } else {
            Reach::Local
        }
    }

    /// Whether `key` is the one the name gives a public channel called
    /// `name` on `hub`, or on this account's own server, and if so how
    /// far that channel reaches. Another server's channel is always one
    /// that other servers can reach.
    pub(super) fn named_reach(
        &self,
        name: &str,
        hub: Option<&str>,
        key: &[u8; 32],
    ) -> Option<Reach> {
        let reaches: &[Reach] = match hub {
            Some(_) => &[Reach::Federated],
            None => &[Reach::Local, Reach::Federated],
        };
        let domain = hub.unwrap_or(&self.domain);
        reaches
            .iter()
            .copied()
            .find(|reach| RoomKey::for_channel(name, domain, *reach).to_bytes() == *key)
    }

    /// Who made a channel in the lists, if this account's apps saw its
    /// first staff list: an address.
    pub(super) fn maker_of(&self, name: &str) -> Option<String> {
        self.vault
            .channel_makers
            .get(&hermod_proto::channel_key(name))
            .cloned()
    }

    /// Resolve public invitations with the same label as directory lookups.
    fn invitation_key(&self, name: &str, hub: Option<&str>, bytes: [u8; 32]) -> RoomKey {
        match self.named_reach(name, hub, &bytes) {
            Some(reach) => RoomKey::for_channel(name, hub.unwrap_or(&self.domain), reach),
            None => RoomKey::from_bytes(bytes),
        }
    }

    /// The public channel of this account's own server whose name `name`
    /// is, or looks like, by the public list this app last got: its
    /// name as the list has it. Nothing is asked of the server.
    pub(super) fn public_named_like(&self, name: &str) -> Option<String> {
        let key = hermod_proto::channel_key(name);
        let skeleton = hermod_proto::channel_skeleton(name);
        self.public_list
            .as_ref()?
            .iter()
            .filter(|c| !c.invite_only)
            .find(|c| {
                hermod_proto::channel_key(&c.name) == key
                    || hermod_proto::channel_skeleton(&c.name) == skeleton
            })
            .map(|c| c.name.clone())
    }

    /// Gives a channel in the lists a name of this account's own, or
    /// takes it away. It is kept in the account's settings, which only
    /// its own devices can read.
    pub(super) fn set_nickname(&mut self, channel: &str, nickname: Option<String>) -> Vec<Out> {
        if !self.has_channel(channel) {
            self.say(format!("{channel} is not in your channels."));
            return Vec::new();
        }
        let key = hermod_proto::channel_key(channel);
        let shown = super::channel_words(channel);
        let nickname = nickname
            .map(|n| one_line(&n, hermod_proto::MAX_NAME_CHARS))
            .filter(|n| !n.is_empty());
        self.say(match &nickname {
            Some(nickname) => format!(
                "{nickname} is your nickname for {shown} now. It is kept on your own devices only."
            ),
            None => format!("{shown} has no nickname now."),
        });
        let out = self.edit(move |v| {
            match &nickname {
                Some(nickname) => v.nicknames.insert(key.clone(), nickname.clone()),
                None => v.nicknames.remove(&key),
            };
        });
        self.lists_changed();
        out
    }

    /// What is said when something that is for people on other servers
    /// is asked of a channel that lives on this account's own server
    /// only.
    pub(super) fn local_only(&self, channel: &str) -> String {
        format!(
            "{channel} is on this server only: people on other servers cannot join it. Open it to other servers first."
        )
    }

    /// Whether a channel in the lists is invite-only.
    pub(super) fn is_private(&self, name: &str) -> bool {
        self.vault
            .private_channels
            .contains_key(&hermod_proto::channel_key(name))
    }

    /// Whether room `id` is an invite-only channel's.
    pub(super) fn private_room(&self, id: &str) -> bool {
        matches!(
            self.rooms.get(id).map(|r| &r.conversation),
            Some(Target::Channel(name)) if self.is_private(name) && self.rooms.get(id).is_some_and(|r| hermod_proto::RoomKind::Private.matches(&r.key.auth_key(), id))
        )
    }

    /// Makes a public channel and adds it: anyone on the server can find
    /// it by its name and join. `rules` are what it starts with, if any.
    pub(super) fn create_channel(
        &mut self,
        name: String,
        rules: &[Moderate],
        reach: Reach,
    ) -> Vec<Out> {
        // Its first roster names this account as its admin.
        let id = RoomKey::for_channel(&name, &self.domain, reach).id();
        let Some((roster, trusted)) = self.first_roster(&id) else {
            self.say("This device is not linked to your account yet.");
            return Vec::new();
        };
        let rules = self.first_rules(&id, false, rules, reach);
        self.channel_asks
            .insert(name.clone(), super::ChannelAsk::Create);
        self.creating.insert(name.clone(), trusted);
        vec![room(RoomRequest::ChannelCreate {
            name,
            roster,
            rules,
            federated: reach == Reach::Federated,
        })]
    }

    /// A new channel's first rules, signed under its first roster, from
    /// the rules asked for that need no keys of the channel's: its longest
    /// turn and its history. None when nothing is asked: the channel's
    /// first admin then signs its first rules once it is made.
    fn first_rules(
        &self,
        room: &str,
        private: bool,
        asked: &[Moderate],
        reach: Reach,
    ) -> Option<SignedPolicy> {
        let mut policy = Policy {
            room: room.to_string(),
            version: 1,
            roster: 1,
            private,
            // A channel on this server only says so in its rules, so its
            // members' apps take nobody from another server into it.
            local_to: (reach == Reach::Local).then(|| self.domain.clone()),
            ..Policy::default()
        };
        let mut any = false;
        for rule in asked {
            match rule {
                Moderate::TalkLimit(seconds) => policy.talk_limit = *seconds,
                Moderate::History(retention) => policy.history = Some(*retention),
                Moderate::Quality(range) => policy.quality = *range,
                _ => continue,
            }
            any = true;
        }
        any.then(|| self.keys.secret().map(|s| s.sign_policy(&policy)))
            .flatten()
    }

    /// Makes a channel, and keeps how it starts for when it is made.
    pub(super) fn new_channel(&mut self, mut new: NewChannel) -> Vec<Out> {
        new.name = one_line(&new.name, 64);
        if new.name.is_empty() {
            return Vec::new();
        }
        // The server's rules for a new channel's name, said here first:
        // an invite-only channel's name may never reach a server.
        if let Err(why) = hermod_proto::validate_channel_name(&new.name) {
            self.say(format!("Invalid channel name: {why}."));
            return Vec::new();
        }
        if hermod_proto::reserved_name(&new.name, true) {
            self.say(format!(
                "The name {} is reserved. Choose another name.",
                new.name
            ));
            return Vec::new();
        }
        if self.has_channel(&new.name) {
            self.say(format!("{} is already in your channels.", new.name));
            return Vec::new();
        }
        let name = new.name.clone();
        let invite_only = new.invite_only;
        // An invite-only channel can have any name, a public channel's
        // too, and could then be taken for it: asked about first. The
        // list is the one this app has, so the server is not asked, and
        // does not learn the name.
        if invite_only
            && !new.anyway
            && let Some(public) = self.public_named_like(&name)
        {
            // What a sign in front of the name said goes along.
            let open = self.made_reach(&name, new.open) == Reach::Federated;
            self.emit(super::Event::Confirm {
                question: format!(
                    "There is already a public channel called {public} on this server. Use the name anyway?"
                ),
                command: Box::new(super::Command::NewChannel(NewChannel {
                    anyway: true,
                    open,
                    ..new
                })),
            });
            return Vec::new();
        }
        // Its longest turn and history go with it as its first rules; the
        // rest, as its welcome needs the channel's keys, once it is made.
        let (first, later): (Vec<Moderate>, Vec<Moderate>) =
            std::mem::take(&mut new.rules).into_iter().partition(|r| {
                matches!(
                    r,
                    Moderate::TalkLimit(_) | Moderate::History(_) | Moderate::Quality(_)
                )
            });
        let reach = self.made_reach(&name, new.open);
        let out = if invite_only {
            self.create_private_channel(name.clone(), &first, reach)
        } else {
            self.create_channel(name.clone(), &first, reach)
        };
        if out.is_empty() {
            return out;
        }
        let told = first
            .iter()
            .filter_map(|rule| match rule {
                Moderate::TalkLimit(seconds) if *seconds > 0 => {
                    Some(format!("Talk time limit in {name}: {seconds} seconds."))
                }
                Moderate::History(retention) => Some(format!(
                    "{name} keeps {}.",
                    super::describe_retention(retention)
                )),
                Moderate::Quality(Some(range)) => Some(format!(
                    "Voice in {name} is sent at {}.",
                    super::describe_quality_range(Some(*range))
                )),
                _ => None,
            })
            .collect();
        self.first_rules_told
            .insert(hermod_proto::channel_key(&name), told);
        new.rules = later;
        if !new.rules.is_empty() || !new.invite.is_empty() {
            self.channel_setup.insert(
                hermod_proto::channel_key(&name),
                (tokio::time::Instant::now() + super::ANSWER_WAIT, new),
            );
        }
        out
    }

    /// A creation request is identified by name until the first signed
    /// roster comes back. Do not run a stale setup against a later channel
    /// with the same name. Signed edits already submitted reconcile separately.
    fn unfinished_setup(&mut self, setup: NewChannel) {
        let mut left = Vec::new();
        if setup
            .rules
            .iter()
            .any(|r| matches!(r, Moderate::Welcome(_)))
        {
            left.push("the welcome message");
        }
        if setup
            .rules
            .iter()
            .any(|r| !matches!(r, Moderate::Welcome(_)))
        {
            left.push("the remaining rules");
        }
        if !setup.invite.is_empty() {
            left.push("the invitations");
        }
        self.say(format!(
            "Setup of {} stopped. Hermod did not send {}. Check the channel before trying again.",
            setup.name,
            left.join(" and ")
        ));
    }

    pub(super) fn stop_setup(&mut self, name: &str) {
        if let Some((_, setup)) = self.channel_setup.remove(&hermod_proto::channel_key(name)) {
            self.unfinished_setup(setup);
        }
    }

    pub(super) fn stop_room_setup(&mut self, id: &str) {
        if let Some(super::Target::Channel(name)) = self.conversation_of(id) {
            self.stop_setup(&name);
        }
    }

    pub(super) fn expire_setup(&mut self, all: bool) {
        let now = tokio::time::Instant::now();
        let names: Vec<_> = self
            .channel_setup
            .values()
            .filter(|(due, _)| all || *due <= now)
            .map(|(_, setup)| setup.name.clone())
            .collect();
        for name in names {
            self.stop_setup(&name);
        }
        self.expire_links(all);
    }

    /// A channel being made with [`super::Command::NewChannel`]: once
    /// this account is seen to be its admin, its first rules are taken
    /// and its encryption is ready, its welcome and invitations go.
    pub(super) fn set_up_channel(&mut self, id: &str) -> Vec<Out> {
        if self.channel_setup.is_empty() {
            return Vec::new();
        }
        let Some(super::Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone())
        else {
            return Vec::new();
        };
        let key = hermod_proto::channel_key(&name);
        if !self.channel_setup.contains_key(&key)
            || self.acting_admin(id).is_none()
            // Its first rules taken, so what is set next builds on them.
            || self.channel_rules(id).is_none()
            || !self.keys.is_ready(id)
            || !self.room_clean(id)
        {
            return Vec::new();
        }
        // Its rules first; then, once they are taken, the invitations, so
        // those invited join a channel with its welcome in place.
        if self.pending_rules.contains_key(id) || self.welcome_waiting.contains_key(id) {
            return Vec::new();
        }
        let Some((deadline, mut setup)) = self.channel_setup.remove(&key) else {
            return Vec::new();
        };
        if tokio::time::Instant::now() >= deadline {
            self.unfinished_setup(setup);
            return Vec::new();
        }
        let mut out = Vec::new();
        if !setup.rules.is_empty() {
            for rule in std::mem::take(&mut setup.rules) {
                out.extend(self.moderate(&name, rule));
            }
            if !setup.invite.is_empty() {
                self.channel_setup.insert(key, (deadline, setup));
            }
            return out;
        }
        for who in setup.invite {
            out.extend(self.invite_to_channel(&name, &who));
        }
        out
    }

    /// Makes an invite-only channel: a random key, and this account its
    /// admin. The server is told only its room, its first roster and the
    /// `rules` it starts with, if any.
    pub(super) fn create_private_channel(
        &mut self,
        name: String,
        rules: &[Moderate],
        reach: Reach,
    ) -> Vec<Out> {
        let name = one_line(&name, 64);
        if name.is_empty() {
            return Vec::new();
        }
        if name.contains('@') {
            self.say("A channel's name cannot have @ in it. A channel is made on your own server.");
            return Vec::new();
        }
        if name.starts_with(hermod_proto::CHANNEL_SIGN) {
            self.say("A channel's name cannot start with #.");
            return Vec::new();
        }
        if self.has_channel(&name) {
            self.say(format!("{name} is already in your channels."));
            return Vec::new();
        }
        let key = RoomKey::random();
        let id = key.id();
        let Some((roster, trusted)) = self.first_roster(&id) else {
            self.say("This device is not linked to your account yet.");
            return Vec::new();
        };
        let rules = self.first_rules(&id, true, rules, reach);
        let auth_key = key.auth_key();
        self.creating_private
            .insert(id.clone(), (name, key, trusted));
        if reach == Reach::Federated {
            self.creating_open.insert(id.clone());
        }
        vec![room(RoomRequest::PrivateChannelCreate {
            auth_key,
            room: id,
            roster,
            rules,
            federated: reach == Reach::Federated,
        })]
    }

    /// Whether a channel of this name is in the lists. Names are compared
    /// as [`hermod_proto::channel_key`] folds them, everywhere.
    pub(super) fn has_channel(&self, name: &str) -> bool {
        self.vault.channels.iter().any(|c| same_channel(c, name))
    }

    /// The account adds a channel that is in its list already. One whose
    /// server shut this account out on its word alone ([`Engine::banned`])
    /// is asked for again: the server may let it in now, as when the
    /// admins' change that lets its server in reached the server after
    /// this device asked. Refused again, it stays as it was.
    pub(super) fn add_kept_channel(&mut self, name: &str) -> Vec<Out> {
        let id = self
            .vault
            .channels
            .iter()
            .find(|c| same_channel(c, name))
            .map(|c| self.channel_room(c).id());
        let shut_out = id
            .as_ref()
            .and_then(|id| self.rooms.get_mut(id))
            .and_then(|r| {
                (r.shut_out && !r.closed && !r.opened).then(|| {
                    r.shut_out = false;
                })
            });
        match (id, shut_out) {
            (Some(id), Some(())) => {
                self.say(format!(
                    "{} is already in your channels. Asking its server again.",
                    name.trim()
                ));
                self.open_room(&id).into_iter().collect()
            }
            _ => {
                self.say(format!("{} is already in your channels.", name.trim()));
                Vec::new()
            }
        }
    }

    /// The server made the invite-only channel.
    pub(super) fn private_channel_created(&mut self, id: &str) -> Vec<Out> {
        let Some((name, key, trusted)) = self.creating_private.remove(id) else {
            return Vec::new();
        };
        if self.has_channel(&name) {
            self.say(format!(
                "Another channel called {name} was added meanwhile, so the new one was not."
            ));
            return Vec::new();
        }
        let open = self.creating_open.remove(id);
        self.say(if open {
            format!(
                "Created the invite-only channel {name} on {}, open to people on other servers. Invite people to it now.",
                self.domain
            )
        } else {
            format!(
                "Created the invite-only channel {name}, on this server only. Invite people to it now."
            )
        });
        let told = self
            .first_rules_told
            .remove(&hermod_proto::channel_key(&name));
        for line in told.into_iter().flatten() {
            self.say(line);
        }
        let k = hermod_proto::channel_key(&name);
        let room_key = to_b64(&key.to_bytes());
        self.edit(move |v| {
            // Never over a channel of that name another device added.
            if v.channels.iter().any(|c| same_channel(c, &name))
                || v.private_channels.contains_key(&k)
            {
                return;
            }
            v.private_channels.insert(k.clone(), room_key.clone());
            v.channel_rosters.insert(k.clone(), trusted.clone());
            if open {
                v.open_channels.insert(k.clone());
            } else {
                v.open_channels.remove(&k);
            }
            v.channels.push(name.clone());
        })
    }

    /// How far the identity key `key` can be trusted for the account
    /// `address`, by what this account knows of them.
    pub(super) fn trust(&self, address: &str, key: &[u8]) -> Trust {
        if let Some(c) = self
            .vault
            .contacts
            .iter()
            .find(|c| self.contact_address(&c.name) == address)
        {
            return if c.new_key.is_some() || !c.keys().iter().any(|k| k == key) {
                Trust::Changed
            } else if c.verified {
                Trust::Verified
            } else {
                Trust::Contact
            };
        }
        // Verified once and taken off the list since: other keys now are
        // theirs changing, not someone new.
        let changed = self.vault.removed.iter().any(|r| {
            r.verified
                && self.contact_address(&r.name) == address
                && from_b64(&r.key).is_none_or(|k| k != key)
        });
        if changed {
            Trust::Changed
        } else {
            Trust::Stranger
        }
    }

    /// The identity to seal a channel's keys to for `address` (`who` as
    /// the user named them), with how far it is trusted. Refuses a contact
    /// whose published key is not the one trusted for them, or whose new
    /// keys wait to be accepted: the server could have put its own there.
    pub(super) fn sealing_identity(
        &mut self,
        address: &str,
        who: &str,
    ) -> Result<(IdentityInfo, Trust), Vec<Out>> {
        let Some(identity) = self.directory.get(address).and_then(|l| l.identity.clone()) else {
            self.say(format!("Looking up {who}. Try again in a moment."));
            return Err(self.lookup(address, true).into_iter().collect());
        };
        match self.trust(address, &identity.identity_key) {
            Trust::Changed => {
                tracing::warn!(%address, "not sealing channel keys to a changed key");
                self.say(format!(
                    "{who}'s keys are not the ones you accepted for them, so nothing was sent. Compare safety words with {who}, accept their new keys, then try again."
                ));
                Err(Vec::new())
            }
            trust => Ok((identity, trust)),
        }
    }

    /// Invites someone to a channel: its name and key, sealed to their
    /// inbox. They join only if they choose to (or, if they set it, at once
    /// when they verified you). Any member may, as anyone holding the key
    /// could pass it on anyway.
    pub(super) fn invite_to_channel(&mut self, channel: &str, who: &str) -> Vec<Out> {
        self.invite_answering(channel, who, None)
    }

    /// As [`Session::invite_to_channel`], for an invitation that
    /// answers a request to join made with `request`: it carries that
    /// token, by which the asker's device knows it for the answer.
    pub(super) fn invite_answering(
        &mut self,
        channel: &str,
        who: &str,
        request: Option<&hermod_proto::RequestToken>,
    ) -> Vec<Out> {
        if !self.has_channel(channel) {
            self.say(format!("{channel} is not in your channels."));
            return Vec::new();
        }
        let address = self.contact_address(who);
        // Nobody on another server gets into a channel that is on this
        // server only.
        if self.reach_of(channel) == Reach::Local && self.elsewhere(&address).is_some() {
            self.say(self.local_only(channel));
            return Vec::new();
        }
        // An invite they could not use is not sent.
        if self
            .channel_rules(&self.channel_id(channel))
            .is_some_and(|rules| !rules.allows(&address))
        {
            self.say(format!(
                "{who} cannot join {channel}: they are banned there, or their server is not one the channel takes people from."
            ));
            return Vec::new();
        }
        let (identity, trust) = match self.sealing_identity(&address, who) {
            Ok(found) => found,
            Err(out) => return out,
        };
        // An invite-only channel takes them only with a join ticket:
        // one for one account goes in the invitation.
        let Ok(ticket) = self.invitation_ticket(channel) else {
            return Vec::new();
        };
        let Some(secret) = self.keys.secret() else {
            return Vec::new();
        };
        let room_key = self.channel_room(channel).to_bytes();
        // The invite names the channel as its own server does, and that
        // server.
        let (local, hub) = super::channel_parts(channel);
        let hub = hub.map_or_else(|| self.domain.clone(), str::to_ascii_lowercase);
        let Some(staff) = self
            .vault
            .channel_rosters
            .get(&hermod_proto::channel_key(channel))
            .filter(|s| !s.admins.is_empty())
        else {
            self.say("Wait for the verified staff list before inviting anyone.");
            return Vec::new();
        };
        match secret.invite(
            &self.address,
            &address,
            &identity,
            &room_key,
            &hub,
            Some(&staff.pin),
            Some(local),
            self.maker_of(channel).as_deref(),
            self.vault.profile.share.as_ref(),
            ticket.as_ref(),
            request,
        ) {
            Ok(data) => {
                let said = if trust == Trust::Stranger {
                    format!(
                        "Invited {who} to {channel}. {who} is not in your contacts, so the invite went to keys nobody has verified: if the server gave the wrong ones, someone else could join. Add {who} and compare safety words to be sure."
                    )
                } else {
                    format!("Invited {who} to {channel}.")
                };
                match ticket {
                    // Sent once the channel's server has taken the ticket.
                    Some(ticket) => self.invite_with_ticket(channel, &ticket, address, data, said),
                    None => {
                        self.say(said);
                        vec![room(RoomRequest::Deliver { to: address, data })]
                    }
                }
            }
            Err(e) => {
                self.say(format!("Could not invite {who}: {e}."));
                Vec::new()
            }
        }
    }

    /// An invitation to a channel from `from` (their name as the directory
    /// gives it). It waits for the user, unless they chose to join
    /// invitations from verified contacts at once and `from` is one, with
    /// the invitation signed by the key they verified.
    pub(super) fn channel_invitation(&mut self, from: &str, invite: &Invite) -> Vec<Out> {
        let (Some(channel), Some(bytes)) = (invite.channel.clone(), invite.room_key()) else {
            return Vec::new();
        };
        let address = self.contact_address(from);
        let trust = self.trust(&address, &invite.identity.identity_key);
        if trust == Trust::Changed {
            tracing::warn!("a channel invitation signed with a key not trusted for {from}");
            self.say(format!(
                "A channel invite from {from} was signed with keys you have not accepted for them, so it was ignored."
            ));
            return Vec::new();
        }
        let channel = one_line(&channel, 64);
        if channel.is_empty() {
            return Vec::new();
        }
        let hub = self.elsewhere(&format!("@{}", invite.hub));
        let Some(pin) = invite.pin.as_ref().filter(|p| p.valid()) else {
            self.say("That invite has no verified staff list. Ask for another invite.");
            return Vec::new();
        };
        let key = self.invitation_key(&channel, hub.as_deref(), bytes);
        let id = key.id();
        if invite.ticket.is_some() && hermod_proto::RoomKind::Public.matches(&key.auth_key(), &id) {
            return Vec::new();
        }
        if self
            .vault
            .channels
            .iter()
            .any(|c| self.channel_room(c).id() == id)
        {
            return Vec::new();
        }
        // Declined or left since it was sent: the server playing it again.
        if self
            .vault
            .declined
            .iter()
            .any(|d| d.room == id && invite.time <= d.at)
        {
            tracing::debug!("an invitation to a channel declined or left since");
            return Vec::new();
        }
        let contact = self.contact(from).is_some_and(|c| c.added);
        // This account asked to join the channel, and the invitation
        // carries the token of that request, which only the channel's
        // staff were shown: it is the answer, from whoever of them sent
        // it. One that only names the channel is an invitation like any
        // other.
        let asked = self.asked_of(&channel, &invite.hub, invite.request.as_ref());
        // From someone whose invites are not taken: dropped, and they are
        // not told.
        if !(self.takes_from(&address, contact) || asked && !self.is_blocked(&address)) {
            tracing::debug!("a channel invitation this account does not take");
            return Vec::new();
        }
        let mut answered = if asked {
            self.ask_answered(&channel, &invite.hub)
        } else {
            Vec::new()
        };
        if self.vault.auto_join && contact && trust == Trust::Verified {
            self.speaker.tone(Tone::Invitation);
            let ticket = super::links::PendingTicket::new(invite.ticket.as_ref(), true);
            answered.extend(self.join_channel(
                &channel,
                bytes,
                Some(from),
                hub.as_deref(),
                pin.clone(),
                Some(ticket),
            ));
            return answered;
        }
        let public = self.named_reach(&channel, hub.as_deref(), &bytes).is_some();
        // Who made it, as the sender says: an address, or nothing.
        let maker = invite
            .maker
            .as_deref()
            .map(|m| one_line(m, 320))
            .filter(|m| {
                !public && hermod_proto::typed_person(m).is_ok_and(|(_, domain)| domain.is_some())
            });
        self.speaker.tone(Tone::Invitation);
        let text = invitation_text(&InvitationInfo {
            maker: maker.as_deref().map(|m| self.full_address(m)),
            on: hub.clone().unwrap_or_else(|| self.domain.clone()),
            id: String::new(),
            from: self.display(&address),
            address: self.full_address(&address),
            channel: match &hub {
                Some(hub) => hermod_proto::channel_address(&channel, hub),
                None => channel.clone(),
            },
            private: !public,
            contact,
            verified: trust == Trust::Verified,
        });
        self.say(if contact {
            format!("{text} Join or decline it in Invites and requests.")
        } else {
            format!("{text} Join, decline or block it in Invites and requests.")
        });
        self.notify("Channel invite", &text);
        let invitation = Invitation {
            pin: pin.clone(),
            from: address,
            channel,
            key: to_b64(&bytes),
            identity: to_b64(&invite.identity.identity_key),
            at: invite.time,
            hub,
            ticket: invite.ticket.as_ref().map(|t| t.to_text()),
            maker,
        };
        answered.extend(self.edit(move |v| {
            v.invitations.retain(|i| i.key != invitation.key);
            v.invitations.push(invitation.clone());
            let over = v.invitations.len().saturating_sub(MOST_INVITATIONS);
            v.invitations.drain(..over);
        }));
        answered
    }

    // --- welcome messages ----------------------------------------------------

    /// Sets or clears a channel's welcome message, as its admin: the hash
    /// goes in the signed rules, and the message, sealed, to the server
    /// once it has taken them ([`Self::send_waiting_welcome`]). Rules can
    /// wait on this device behind others still on their way, and the
    /// server keeps no message its rules do not pin.
    pub(super) fn set_welcome(&mut self, channel: &str, id: &str, text: String) -> Vec<Out> {
        let text = one_line(&text, hermod_proto::MAX_WELCOME_CHARS);
        if self.welcome_waiting.contains_key(id) {
            self.say(format!("Still waiting for the previous welcome message in {channel}. Try again once it is confirmed."));
            return Vec::new();
        }
        if text.is_empty() {
            let words = format!("{channel} has no welcome message now.");

            return self.publish_edit(id, RuleChange::Welcome(None), Some(words), false);
        }
        let note = WelcomeNote {
            text: text.clone(),
            // Random, so a short message cannot be guessed from its hash.
            nonce: RoomKey::random().to_bytes().to_vec(),
        };
        let Ok(json) = serde_json::to_vec(&note) else {
            return Vec::new();
        };
        if !self.room_clean(id) {
            self.say(format!(
                "Checking who is in {channel} and removing anyone who should not be there. Try again in a moment."
            ));
            return Vec::new();
        }
        if self.keys.epoch(id).is_none() {
            self.say(format!(
                "Encryption for {channel} is still being set up. Try again in a moment."
            ));
            return Vec::new();
        }
        let hash = sha2::Sha256::digest(&json).to_vec();
        self.say(format!("Welcome message pending for {channel}."));
        self.welcome_waiting.insert(
            id.to_string(),
            super::PendingWelcome {
                json,
                sent: None,
                deadline: tokio::time::Instant::now() + std::time::Duration::from_secs(30),
            },
        );
        self.publish_edit(id, RuleChange::Welcome(Some(hash)), None, false)
    }

    /// Sends the welcome message this device set as an admin, sealed, once
    /// the server has taken rules that pin it. Dropped if the rules now
    /// pin another, or none.
    pub(super) fn send_waiting_welcome(&mut self, id: &str) -> Vec<Out> {
        let Some(waiting) = self.welcome_waiting.get(id) else {
            return Vec::new();
        };
        let json = &waiting.json;
        let hash = sha2::Sha256::digest(json).to_vec();
        let pinned = self.channel_rules(id).and_then(|rules| rules.welcome);
        if pinned != Some(hash) {
            if !self.pending_rules.contains_key(id) {
                // Rules that pin it are no longer on their way.
                self.welcome_waiting.remove(id);
                self.stop_room_setup(id);
                self.say("The rules no longer match your welcome message. Check the channel and try again.");
            }
            return Vec::new();
        }
        // A policy receipt can arrive before the group's matching revision.
        // Keep the pinned bytes until this device can seal them itself.
        if waiting.sent.is_some()
            || !self.room_clean(id)
            || self.pending_rules.get(id).is_some_and(|p| p.is_busy())
        {
            return Vec::new();
        }
        let (Ok((epoch, data)), Some(admin)) = (
            self.keys.seal_welcome(id, json),
            self.admin_signature(id, "welcome"),
        ) else {
            return Vec::new();
        };
        if let Some(w) = self.welcome_waiting.get_mut(id) {
            w.sent = Some((epoch, data.clone()));
        }
        // A refusal of the admin's own change needs to be heard.
        if let Some(r) = self.rooms.get_mut(id) {
            r.resealed = None;
        }
        vec![room(RoomRequest::SetWelcome {
            room: id.to_string(),
            epoch,
            data,
            admin: Some(admin),
        })]
    }

    /// One of the server's sealed copies of a channel's welcome message.
    /// The server keeps a few, and sends each: any may be stale, or not
    /// the message the rules pin.
    pub(super) fn welcome_copy(&mut self, id: &str, epoch: u64, data: Vec<u8>) -> Vec<Out> {
        if let Some(w) = self.welcome_waiting.get(id)
            && w.sent
                .as_ref()
                .is_some_and(|(e, d)| *e == epoch && *d == data)
            && self.channel_rules(id).and_then(|p| p.welcome).as_deref()
                == Some(sha2::Sha256::digest(&w.json).as_slice())
            && let Ok(note) = serde_json::from_slice::<WelcomeNote>(&w.json)
            && let Some(super::Target::Channel(name)) = self.conversation_of(id)
        {
            let _ = self.history.set_welcome(id, Some(&w.json));
            self.welcome_waiting.remove(id);
            self.say(format!(
                "People joining {name} are now told: {}",
                one_line(&note.text, hermod_proto::MAX_WELCOME_CHARS)
            ));
        }
        if let Some(r) = self.rooms.get_mut(id)
            && !r.welcome.iter().any(|(e, d)| *e == epoch && *d == data)
        {
            r.welcome.push((epoch, data));
            // The newest first; older ones are kept only while few.
            r.welcome.sort_by_key(|c| std::cmp::Reverse(c.0));
            r.welcome.truncate(MOST_WELCOME_COPIES);
        }
        let mut out = self.check_welcome(id);
        out.extend(self.set_up_channel(id));
        out
    }

    /// The welcome message the rules pin, as kept here, if any.
    pub(super) fn welcome_text(&mut self, id: &str) -> Option<String> {
        let want = self.channel_rules(id)?.welcome?;
        let json = self.history.welcome(id).ok().flatten()?;
        if sha2::Sha256::digest(&json).as_slice() != want.as_slice() {
            return None;
        }
        serde_json::from_slice::<WelcomeNote>(&json)
            .ok()
            .map(|n| one_line(&n.text, hermod_proto::MAX_WELCOME_CHARS))
    }

    /// Brings a channel's welcome message up to date: reads a copy from
    /// the server if it is the one the rules pin, says it the first time
    /// it is seen here, and seals it again for the group's current epoch
    /// if no copy the server has for that epoch is the pinned one, so
    /// those who join next can read it. A copy that does not open, or
    /// opens to another message, counts as missing. Run when a copy, the
    /// rules or the group change.
    pub(super) fn check_welcome(&mut self, id: &str) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        let Some(rules) = self.channel_rules(id) else {
            return Vec::new();
        };
        let Some(want) = rules.welcome else {
            // None now: nothing to keep.
            let _ = self.history.set_welcome(id, None);
            return Vec::new();
        };
        let pinned = |json: &[u8]| sha2::Sha256::digest(json).as_slice() == want.as_slice();
        let kept = self.history.welcome(id).ok().flatten();
        let have = kept.as_ref().filter(|json| pinned(json)).cloned();
        // The epochs of the copies that are the pinned message, and the
        // message from the newest of them.
        let copies = self
            .rooms
            .get(id)
            .map(|r| r.welcome.clone())
            .unwrap_or_default();
        let mut good = Vec::new();
        let mut found = None;
        for (epoch, data) in &copies {
            if let Some(json) = self
                .keys
                .open_welcome(id, *epoch, data)
                .filter(|json| pinned(json))
            {
                good.push(*epoch);
                found.get_or_insert(json);
            }
        }
        let json = match (have, found) {
            (Some(json), _) => json,
            (None, None) => return Vec::new(),
            (None, Some(json)) => {
                let Ok(note) = serde_json::from_slice::<WelcomeNote>(&json) else {
                    return Vec::new();
                };
                if let Err(e) = self.history.set_welcome(id, Some(&json)) {
                    tracing::warn!("keeping a welcome message: {e:#}");
                }
                let text = one_line(&note.text, hermod_proto::MAX_WELCOME_CHARS);
                self.say(if kept.is_some() {
                    format!("New welcome message in {name}: {text}")
                } else {
                    format!("Welcome to {name}: {text}")
                });
                json
            }
        };
        // Sealed again for this epoch, if no copy for it is the pinned one.
        let Some(now) = self.keys.epoch(id) else {
            return Vec::new();
        };
        if good.iter().any(|e| *e >= now) {
            return Vec::new();
        }
        let Some(r) = self.rooms.get(id) else {
            return Vec::new();
        };
        if !r.secured || r.resealed.is_some_and(|e| e >= now) || !self.reseals_welcome(id, now) {
            return Vec::new();
        }
        // Sealed for the group as it is: not while someone in it does not
        // check out. It is tried again once they are out.
        if !self.room_clean(id) {
            return Vec::new();
        }
        match self.keys.seal_welcome(id, &json) {
            Ok((epoch, data)) => {
                if let Some(r) = self.rooms.get_mut(id) {
                    r.resealed = Some(epoch);
                }
                vec![room(RoomRequest::SetWelcome {
                    room: id.to_string(),
                    epoch,
                    data,
                    admin: None,
                })]
            }
            Err(_) => Vec::new(),
        }
    }

    /// Whether this device seals the welcome message again for `epoch`:
    /// one account among the members online does, the same one as every
    /// other device works out, so the whole channel does not do it at once.
    fn reseals_welcome(&mut self, id: &str, epoch: u64) -> bool {
        let members: HashSet<String> = self
            .keys
            .members(id)
            .into_iter()
            .map(|m| m.address)
            .collect();
        let Some(r) = self.rooms.get(id) else {
            return false;
        };
        let rank = |address: &str| {
            sha2::Sha256::new()
                .chain_update(id.as_bytes())
                .chain_update(epoch.to_be_bytes())
                .chain_update(address.as_bytes())
                .finalize()
        };
        r.subs
            .values()
            .flatten()
            .filter(|a| members.contains(*a))
            .chain(std::iter::once(&self.address))
            .min_by_key(|a| rank(a))
            .is_some_and(|a| *a == self.address)
    }

    /// A request this device made in the background was refused, as the
    /// server's error for room `id` and `request` says. Gives what to send
    /// next if it was one, or none if the error is for the user to hear.
    pub(super) fn background_failed(
        &mut self,
        id: &str,
        request: &str,
        message: &str,
    ) -> Option<Vec<Out>> {
        match request {
            // A hand-off of history the server will not take, as for a
            // device it was handed to already: nothing to say.
            "history_key" | "history_bundle" | "history_bundle_bad" => {
                tracing::debug!("a hand-off of history was refused: {message}");
                Some(Vec::new())
            }
            "set_welcome" if self.rooms.get(id).is_some_and(|r| r.resealed.is_some()) => {
                // Another member's copy will do; this one is not tried
                // again this epoch.
                tracing::debug!("a welcome message copy was refused: {message}");
                Some(Vec::new())
            }
            "move_channel" => {
                let m = self.moves.get_mut(id).filter(|m| m.sent)?;
                m.sent = false;
                // Another of the channel's admins moved it first. Their
                // move is followed once it checks out, and takes this
                // one's place: nothing is tried against the room the
                // channel left.
                if self.rooms.get(id).is_some_and(|r| r.moved.is_some()) {
                    tracing::info!("a channel move was refused: the channel moved already");
                    return Some(Vec::new());
                }
                let m = self.moves.get_mut(id)?;
                m.tries += 1;
                if m.tries < MOVE_TRIES {
                    tracing::info!("a channel move was refused, trying again: {message}");
                    return Some(self.try_move(id));
                }
                let open = self.moves.remove(id).is_some_and(|m| m.open);
                let name = self.room_name(id);
                if open {
                    // Nobody is shut out by opening a channel, so it is
                    // not tried again: the owner asks again.
                    self.say(format!("Could not open {name} to other servers: {message}"));
                    let room = id.to_string();
                    return Some(self.edit(move |v| {
                        v.pending_moves.remove(&room);
                        v.pending_opens.remove(&room);
                        v.move_without.remove(&room);
                    }));
                }
                self.say(format!(
                    "Could not change {name}'s encryption key: {message}. Anyone it should shut out may still hold the old key. It is tried again when you next connect."
                ));
                Some(Vec::new())
            }
            _ => None,
        }
    }
}

/// How far an account's published identity key can be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Trust {
    /// A contact the user verified, and the key they verified.
    Verified,
    /// A contact, and the key trusted for them, not verified.
    Contact,
    /// Not a contact: nobody has checked this key.
    Stranger,
    /// A contact, but not the key trusted for them, or their new keys
    /// wait to be accepted: the server may have put its own there.
    Changed,
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Tells the server of the channel in room `id` that this account
    /// leaves it for good, if the room is one this device has: the
    /// server forgets the membership, and the place is free. What this
    /// device signs to leave the group goes with it, so that a member's
    /// device takes its place out at once.
    pub(super) fn leave_for_good(&mut self, id: &str) -> Vec<Out> {
        if !self.rooms.contains_key(id) {
            return Vec::new();
        }
        self.send_leave(id)
    }
}

/// Whether two channel names are the same channel's.
pub(super) fn same_channel(a: &str, b: &str) -> bool {
    hermod_proto::channel_key(a) == hermod_proto::channel_key(b)
}

/// Takes a channel off the lists, with everything kept for it by name:
/// its key, the admins trusted for it and its newest rules version, so a
/// different channel given the same name later starts afresh.
pub(super) fn forget_channel(v: &mut super::Vault, name: &str, room: &str) {
    v.join_tickets.remove(room);
    v.move_passes.remove(room);
    v.refused_joins.remove(room);
    let k = hermod_proto::channel_key(name);
    v.channels.retain(|c| hermod_proto::channel_key(c) != k);
    v.private_channels.remove(&k);
    v.channel_rosters.remove(&k);
    v.room_floors.remove(room);
    v.group_heads.remove(room);
    v.rules_versions.remove(&k);
    v.pending_moves.remove(room);
    v.pending_opens.remove(room);
    v.move_without.remove(room);
    v.open_channels.remove(&k);
    v.channel_makers.remove(&k);
    v.nicknames.remove(&k);
    v.disconnected.remove(&k);
    v.connection_owed.remove(&k);
    // A channel made or joined later under the same name is another
    // channel: it is not scanned, and is no priority channel, until the
    // account says so.
    v.listening.scan.retain(|c| *c != k);
    if v.listening.priority.as_deref() == Some(k.as_str()) {
        v.listening.priority = None;
    }
}

/// A channel declined or left: invitations to it sent before then are
/// dropped if the server plays them again.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Declined {
    room: String,
    /// When, in seconds since 1970.
    at: u64,
}

/// Most channels remembered as declined or left; older ones go first.
const MOST_DECLINED: usize = 200;

/// Remembers that the channel in `room` was declined or left now. Kept as
/// long as the inbox keeps invitations; older ones are refused anyway.
pub(super) fn decline(v: &mut super::Vault, room: &str) {
    let now = super::unix_now();
    let keep = super::INVITE_DAYS * 86_400;
    v.declined
        .retain(|d| d.room != room && d.at.saturating_add(keep) >= now);
    v.declined.push(Declined {
        room: room.to_string(),
        at: now,
    });
    let over = v.declined.len().saturating_sub(MOST_DECLINED);
    v.declined.drain(..over);
}

/// Copies of a welcome message kept per room.
const MOST_WELCOME_COPIES: usize = 8;

/// Times a refused move is sent again in one session.
const MOVE_TRIES: u32 = 3;

/// A move of a channel to a new room that this device, as an admin, is
/// making to retire an old key or open the channel to other servers.
pub(super) struct PendingMove {
    key: RoomKey,
    /// The move opens the channel to other servers.
    open: bool,
    sent: bool,
    /// Times the server refused it.
    tries: u32,
    /// The ticket for the new room that went with the move, once it
    /// was sent: an invite-only room's members show it.
    pass: Option<hermod_proto::MovePass>,
    /// Whoever was kicked with a change of key when the move was
    /// sealed, and so was out of the group it was sealed for.
    without: std::collections::BTreeSet<String>,
}

/// Whom a change of key is still owed once a channel has moved.
/// `kicked` is whoever this account kicked from the room the channel
/// left, with a change of key. `sealed_without` is whom this device's
/// own move was sealed without, when the move that was followed is
/// that one.
///
/// Another admin's move counts for none of them. Its note opened on
/// this device, but that does not say it was sealed for the group as
/// this device has it: a device opens a note sealed a few epochs back,
/// when the kicked account's devices were still in the group and got
/// the new key with everyone else. So the channel moves once more,
/// from the new room.
fn still_owed(
    kicked: Option<&std::collections::BTreeSet<String>>,
    sealed_without: Option<&std::collections::BTreeSet<String>>,
) -> Option<std::collections::BTreeSet<String>> {
    let owed: std::collections::BTreeSet<String> = kicked?
        .iter()
        .filter(|who| !sealed_without.is_some_and(|sealed| sealed.contains(*who)))
        .cloned()
        .collect();
    (!owed.is_empty()).then_some(owed)
}

/// Where a channel moved, as the server said.
#[derive(Debug, Clone)]
pub(super) struct Moved {
    pub new_room: String,
    /// The version of the channel's rules in the new room.
    pub version: u64,
    /// The signature of one of the channel's admins over the move.
    pub signature: Vec<u8>,
    /// The epoch the move note is sealed in, and the note.
    pub epoch: u64,
    pub data: Vec<u8>,
    /// The signature is one of the admins trusted for the channel, and
    /// the move is newer than the rules seen: an admin did move it.
    pub checked: bool,
    /// The user was told this device cannot follow it.
    pub told: bool,
}

/// An invitation to a channel, waiting for the user to join or decline.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Invitation {
    pin: hermod_proto::moderation::RosterPin,
    /// Who sent it, as an address.
    pub(super) from: String,
    channel: String,
    /// The channel's room key, base64.
    pub(super) key: String,
    /// The identity key it was signed with, base64.
    #[serde(default)]
    identity: String,
    at: u64,
    /// The domain of the server the channel is on, where that is not
    /// this account's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hub: Option<String>,
    /// The join ticket it carries for an invite-only channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ticket: Option<String>,
    /// The address of the account that made the channel, as the sender
    /// says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    maker: Option<String>,
}

impl Invitation {
    fn id(&self) -> String {
        let hash = sha2::Sha256::digest(self.key.as_bytes());
        to_b64(&hash[..6])
    }
}

/// Most invitations kept waiting; older ones go first.
const MOST_INVITATIONS: usize = 50;

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    // --- moving a channel to a new key -------------------------------------

    /// Rotate a private channel's key after removing someone.
    pub(super) fn start_move(&mut self, id: &str, channel: &str) -> Vec<Out> {
        self.start_move_as(id, channel, false)
    }

    pub(super) fn open_to_servers(&mut self, id: &str, channel: &str) -> Vec<Out> {
        self.start_move_as(id, channel, true)
    }

    fn move_key(&self, id: &str, channel: &str, open: bool) -> Option<RoomKey> {
        let old = &self.rooms.get(id)?.key;
        if self.private_room(id) {
            Some(RoomKey::random())
        } else if open
            && self.reach_of(channel) == Reach::Local
            && self.public_room(channel) == *old
        {
            Some(RoomKey::for_channel(
                super::channel_parts(channel).0,
                &self.domain,
                Reach::Federated,
            ))
        } else {
            None
        }
    }

    fn start_move_as(&mut self, id: &str, channel: &str, open: bool) -> Vec<Out> {
        let Some(key) = self.move_key(id, channel, open) else {
            return Vec::new();
        };
        let public = !self.private_room(id);
        self.moves.insert(
            id.to_string(),
            PendingMove {
                key,
                open,
                sent: false,
                tries: 0,
                pass: None,
                without: Default::default(),
            },
        );
        let room = id.to_string();
        let mut out = self.edit(move |v| {
            v.pending_moves.insert(room.clone(), public);
            if open {
                v.pending_opens.insert(room.clone());
            } else {
                v.pending_opens.remove(&room);
            }
        });
        out.extend(self.try_move(id));
        out
    }

    /// Sends the move, if one is waiting and can go now.
    pub(super) fn try_move(&mut self, id: &str) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            self.moves.remove(id);
            return Vec::new();
        };
        if !self.moves.contains_key(id) {
            // Left waiting by an earlier session, or another device.
            let Some(&public) = self.vault.pending_moves.get(id) else {
                return Vec::new();
            };
            let open = self.vault.pending_opens.contains(id);
            let Some(key) = self
                .move_key(id, &name, open)
                .filter(|_| public != self.private_room(id))
            else {
                let room = id.to_string();
                return self.edit(move |v| {
                    v.pending_moves.remove(&room);
                    v.pending_opens.remove(&room);
                    v.move_without.remove(&room);
                });
            };
            self.moves.insert(
                id.to_string(),
                PendingMove {
                    key,
                    open,
                    sent: false,
                    tries: 0,
                    pass: None,
                    without: Default::default(),
                },
            );
        }
        // Not into a room the channel has left already: that move is
        // followed first.
        if self.moves[id].sent
            || !self
                .rooms
                .get(id)
                .is_some_and(|r| r.secured && r.moved.is_none())
        {
            return Vec::new();
        }
        // The channel's state must have come, to know who its admins are.
        let Some(roster) = self
            .rooms
            .get(id)
            .and_then(|r| r.channel.as_ref())
            .filter(|c| c.next.is_some() || c.broken)
            .map(|c| c.roster)
        else {
            return Vec::new();
        };
        let admin = self
            .keys
            .secret()
            .filter(|_| self.is_admin_of(&name))
            .cloned();
        let Some(admin) = admin else {
            // No longer an admin: the move is not ours to make.
            self.moves.remove(id);
            let room = id.to_string();
            return self.edit(move |v| {
                v.pending_moves.remove(&room);
                v.move_without.remove(&room);
            });
        };
        let Some(challenge) = self.challenge.clone() else {
            return Vec::new();
        };
        // Rule changes on their way first, so the new room gets them.
        if self.pending_rules.get(id).is_some_and(|p| p.is_busy()) {
            return Vec::new();
        }
        let Some(mut rules) = self.channel_rules(id) else {
            return Vec::new();
        };
        // Whoever the rules shut out must be out of the group first, and
        // everyone left in it must check out, as for audio and text: the
        // new key is sealed for the group as it is.
        let policy = self.policy(id);
        // Wait until the hub's backed removals have settled before
        // sealing a new room key. A pending move never authorizes a kick.
        let without = self.vault.move_without.get(id).cloned().unwrap_or_default();
        if self
            .keys
            .members(id)
            .iter()
            .any(|m| without.contains(&m.address))
        {
            return Vec::new();
        }
        if !self.room_clean(id) || self.keys.members(id).iter().any(|m| !policy.trusted(m)) {
            return Vec::new();
        }
        let (key, public, open) = {
            let m = &self.moves[id];
            (m.key.clone(), !self.private_room(id), m.open)
        };
        let new_room = key.id();
        // The members' devices take nobody into an invite-only room's
        // encrypted group without a ticket, and the tickets of the room
        // the channel leaves are not for the new one. So the move
        // carries one: made and signed here for the new room, with no
        // terms, and sealed with the key, so that only the members of
        // the group as it is now get it. No server is told of it.
        let pass = (!public).then(|| {
            let ticket = hermod_proto::JoinTicket::random();
            let record = admin.sign_ticket(
                &new_room,
                &self.address,
                (&ticket.hash(), &ticket.key()),
                &hermod_proto::TicketTerms::default(),
                self.sign_time(),
            );
            hermod_proto::MovePass { ticket, record }
        });
        let note = MoveNote {
            key: key.to_bytes().to_vec(),
            pass: pass.clone(),
        };
        if self.rooms[id].key.moved_key(&note, &new_room).is_none() {
            return Vec::new();
        }
        let Ok(json) = serde_json::to_vec(&note) else {
            return Vec::new();
        };
        let Ok((epoch, data)) = self.keys.seal_move(id, &json) else {
            return Vec::new();
        };
        // Whoever joined with a listen-only link signed that for the
        // room the channel leaves, and it says nothing of the new one.
        // So the new room's rules list them as Listeners: the members'
        // devices then hold them to listening there by the staff's
        // signature, whatever the channel's server lets through.
        let held: std::collections::BTreeSet<String> = self
            .keys
            .members(id)
            .into_iter()
            .map(|m| m.address)
            .filter(|address| self.is_listener(id, address))
            .collect();
        let mut unlisted = 0;
        for address in &held {
            let mark = hermod_proto::moderation::listener_mark(address);
            if rules.listeners.contains(&mark) {
                continue;
            }
            if rules.listeners.len() >= hermod_proto::moderation::MAX_LISTENERS {
                unlisted += 1;
                continue;
            }
            rules.listeners.push(mark);
        }
        if unlisted > 0 {
            self.say(format!(
                "{name} has {} Listeners, which is the most a channel can have. {unlisted} who joined with a listen-only link could not be put on the list as the channel changes its key: only the channel's server holds them to listening from now on.",
                hermod_proto::moderation::MAX_LISTENERS
            ));
        }
        rules.version += 1;
        rules.room = new_room.clone();
        rules.private = !public;
        rules.roster = roster;
        // Opened, it is no longer for one server only. Otherwise it
        // reaches as far as it did.
        rules.local_to =
            (!open && self.reach_of(&name) == Reach::Local).then(|| self.domain.clone());
        let version = rules.version;
        let policy = admin.sign_policy(&rules);
        if let Some(m) = self.moves.get_mut(id) {
            m.sent = true;
            m.pass = pass;
            m.without = without;
        }
        vec![room(RoomRequest::MoveChannel {
            room: id.to_string(),
            new_room: new_room.clone(),
            auth_key: key.auth_key(),
            // The server that hosts it knows it by its name there.
            name: public.then(|| super::channel_parts(&name).0.to_string()),
            policy,
            version,
            move_signature: admin.sign_move(id, &new_room, version),
            epoch,
            data,
            signature: self.staff_signature(&admin, &challenge, id, &format!("move {new_room}")),
            open,
        })]
    }

    /// The server says channel `id` moved.
    pub(super) fn moved(&mut self, id: &str, moved: Moved) -> Vec<Out> {
        let Some(r) = self.rooms.get_mut(id) else {
            return Vec::new();
        };
        // The same move again keeps what is known of it.
        let same = r.moved.as_ref().is_some_and(|m| {
            m.new_room == moved.new_room
                && m.version == moved.version
                && m.signature == moved.signature
                && m.epoch == moved.epoch
                && m.data == moved.data
        });
        if !same {
            r.moved = Some(moved);
        }
        let mut out = self.check_moved(id);
        // The last removal can be accepted just before retirement.
        // An in-flight snapshot then has no live group to answer it.
        // Ask for the bounded move replay against our verified notice.
        if let Some(r) = self.rooms.get(id)
            && let Some(m) = r.moved.as_ref().filter(|m| m.checked)
            && self.keys.epoch(id).is_some_and(|epoch| epoch < m.epoch)
        {
            if r.opened {
                out.extend(r.group.fetch_move(id));
            } else if let Some(wait) = self.need_host(id) {
                out.extend(wait);
            } else {
                // Returning to a retired room: bind only for the replay
                // covered by this signed move, never for live membership.
                out.extend(self.fetch(id));
            }
        }
        // An old invitation can still find the move notice. There is
        // no active group to bind in the retired room, so no later
        // snapshot will tell a new device it cannot follow the move.
        if self.rooms.get(id).is_some_and(|r| r.moved.is_some()) && self.keys.epoch(id).is_none() {
            out.extend(self.move_unreadable(id));
        }
        out
    }

    /// Checks that a move the server announced is the staff's: signed by
    /// an admin or an owner trusted for the channel, never by a
    /// moderator, and newer than the rules seen. Nothing is done on the server's word alone. Gives whether it
    /// is, or none while the channel's admins are not known yet.
    fn check_move_signature(&self, id: &str, name: &str) -> Option<bool> {
        let r = self.rooms.get(id)?;
        let m = r.moved.as_ref()?;
        if m.checked {
            return Some(true);
        }
        let k = hermod_proto::channel_key(name);
        // The admins trusted for the channel, as the vault keeps them:
        // the room a channel left has no admins of its own any more.
        let admins = self.channel_admins(name);
        if admins.is_empty() {
            return None;
        }
        let seen = self
            .vault
            .rules_versions
            .get(&k)
            .copied()
            .into_iter()
            .chain(
                r.channel
                    .as_ref()
                    .and_then(|c| c.rules.as_ref())
                    .map(|p| p.version),
            )
            .max()
            .unwrap_or(0);
        let message = hermod_proto::keys::channel_move_message(id, &m.new_room, m.version);
        let good = m.version > seen
            && admins
                .iter()
                .filter(|a| a.level >= hermod_proto::moderation::Level::Admin)
                .any(|a| hermod_proto::keys::verify(&a.key, &message, &m.signature));
        Some(good)
    }

    /// Follows a channel's move, once it checks out and the note can be
    /// read: the group must have caught up to the epoch it is sealed in.
    pub(super) fn check_moved(&mut self, id: &str) -> Vec<Out> {
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return Vec::new();
        };
        // Followed already, by another of the account's devices: the lists
        // name the new room, and this one is on its way out.
        if self
            .rooms
            .get(id)
            .and_then(|r| r.moved.as_ref())
            .is_some_and(|m| self.channel_room(&name).id() == m.new_room)
        {
            return Vec::new();
        }
        match self.check_move_signature(id, &name) {
            None => return Vec::new(),
            Some(false) => {
                tracing::warn!(channel = %name, "a move not signed by one of the channel's admins, or an old one");
                if let Some(r) = self.rooms.get_mut(id) {
                    r.moved = None;
                }
                self.say(format!(
                    "The server said {name} changed its key, but its staff did not sign that change, or it is an old one, so it was ignored."
                ));
                return Vec::new();
            }
            Some(true) => {}
        }
        let Some(m) = self.rooms.get_mut(id).and_then(|r| r.moved.as_mut()) else {
            return Vec::new();
        };
        m.checked = true;
        let (new_room, epoch, data) = (m.new_room.clone(), m.epoch, m.data.clone());
        // Our own move: we know the key.
        if let Some(m) = self
            .moves
            .get(id)
            .filter(|m| m.sent && m.key.id() == new_room)
        {
            let (key, pass) = (m.key.to_bytes(), m.pass.clone());
            return self.follow_move(id, &name, &new_room, key, pass);
        }
        match self.keys.epoch(id) {
            Some(now) if now < epoch => return Vec::new(),
            None => return Vec::new(),
            _ => {}
        }
        let note = self
            .keys
            .open_move(id, epoch, &data)
            .and_then(|json| serde_json::from_slice::<MoveNote>(&json).ok())
            .and_then(|note| {
                let key = self.rooms.get(id)?.key.moved_key(&note, &new_room)?;
                Some((key.to_bytes(), note.pass))
            });
        match note {
            Some((key, pass)) => self.follow_move(id, &name, &new_room, key, pass),
            None => self.move_unreadable(id),
        }
    }

    /// The channel moved somewhere this device cannot learn: it was not
    /// in the group when the move was sealed, so its key or invitation is
    /// out of date. Nothing is deleted: the channel stays, with its
    /// history, until the user gets a new invitation (which takes its
    /// place if the admins' signature on the move checked out) or removes
    /// it. Without admins to check the move with, as for an account that
    /// never saw the channel's state, the user hears it is the server's
    /// word. Called once the room's state has come.
    pub(super) fn move_unreadable(&mut self, id: &str) -> Vec<Out> {
        let Some(r) = self.rooms.get_mut(id) else {
            return Vec::new();
        };
        let Target::Channel(name) = r.conversation.clone() else {
            return Vec::new();
        };
        let Some(m) = r.moved.as_mut() else {
            return Vec::new();
        };
        if std::mem::replace(&mut m.told, true) {
            return Vec::new();
        }
        let checked = m.checked;
        self.say(if checked {
            format!(
                "{name} changed its key, and this device was not given the new one, so you cannot hear it now. Ask a member for a new invite. Its history stays here."
            )
        } else {
            format!(
                "The server says {name} changed its key, which this device cannot check or follow. Ask a member for a new invite."
            )
        });
        Vec::new()
    }

    /// Takes channel `name` from room `id` to `new_room`, whose key is
    /// `key`. `pass` is the ticket for the new room that the move
    /// carried: kept with the channel, for this account's devices to
    /// show when they come into the new room's group.
    fn follow_move(
        &mut self,
        id: &str,
        name: &str,
        new_room: &str,
        key: [u8; 32],
        pass: Option<hermod_proto::MovePass>,
    ) -> Vec<Out> {
        let (local_name, hub) = super::channel_parts(name);
        let reach = self.named_reach(local_name, hub, &key);
        let public = reach.is_some();
        let destination = self.invitation_key(local_name, hub, key);
        if public == self.is_private(name)
            || destination.id() != new_room
            || id == new_room
            || (public && pass.is_some())
            || self.channel_room(name).id() != id
        {
            return self.move_unreadable(id);
        }
        // Whoever was kicked with a change of key, when the move was
        // not this device's own, sealed after they were out: another
        // admin moved the channel first, for a reason of their own.
        // The change of key is still owed, in the new room.
        let sealed_without = self
            .moves
            .get(id)
            .filter(|m| m.sent && m.key.to_bytes() == key)
            .map(|m| &m.without);
        let owed = still_owed(self.vault.move_without.get(id), sealed_without);
        // Our own move that opens it to other servers.
        let opening = self.moves.remove(id).is_some_and(|m| m.open);
        // Those of the group who are connected follow the move too, each
        // by itself, and read nothing sealed in the new room before they
        // have joined it: messages there wait for them a moment.
        let present: HashSet<String> = self
            .rooms
            .get(id)
            .map(|r| r.subs.values().flatten().cloned().collect())
            .unwrap_or_default();
        let who: HashSet<String> = self
            .keys
            .members(id)
            .into_iter()
            .map(|m| m.address)
            .filter(|a| *a != self.address && present.contains(a))
            .collect();
        self.settle(new_room, who);
        // On this account's own server, and other servers can reach it
        // from now on: by our own move, or because its new room is the
        // one its name gives such a channel.
        let opened = hub.is_none()
            && self.reach_of(name) == Reach::Local
            && (opening || reach == Some(Reach::Federated));
        if let Err(e) = self.history.move_room(id, new_room) {
            tracing::warn!("moving a channel's history: {e:#}");
        }
        // What waited to be sent to the channel came along too.
        self.arm_outbox();
        // The keys kept to read the old room's stored history: its items
        // came along, and the server keeps nothing more there.
        self.keys.drop_history_keys(id);
        // What guests and Listeners signed for the room the channel
        // left holds them in the new one.
        self.joins_moved(id, new_room);
        self.say(if opened {
            format!("{name} is open to other servers now, as {}. Links to it that were made before no longer work.",hermod_proto::channel_address(name, &self.domain))
        } else if public {
            format!("{name} moved to a new room.")
        } else {
            format!("{name} changed its key, so anyone shut out cannot rejoin with the old one.")
        });
        let k = hermod_proto::channel_key(name);
        let room_key = to_b64(&key);
        let old = id.to_string();
        let new = new_room.to_string();
        self.edit(move |v| {
            v.pending_moves.remove(&old);
            v.group_heads.remove(&old);
            v.pending_opens.remove(&old);
            v.move_without.remove(&old);
            if let Some(owed) = owed.clone().filter(|_| !public) {
                v.move_without.insert(new.clone(), owed);
                v.pending_moves.insert(new.clone(), false);
            }
            // The ticket for the room the channel left is for nothing
            // now. The one for the new room is kept only for an
            // invite-only room: a public one takes anyone.
            v.move_passes.remove(&old);
            v.refused_joins.remove(&old);
            match pass.clone().filter(|_| !public) {
                Some(pass) => {
                    v.move_passes.insert(new.clone(), pass);
                }
                None => {
                    v.move_passes.remove(&new);
                }
            }
            if opened {
                v.open_channels.insert(k.clone());
            }
            if !public {
                v.private_channels.insert(k.clone(), room_key.clone());
            }
        })
    }

    // --- invitations and links -----------------------------------------------

    /// Adds a channel by its name and key: a public one if the key is the
    /// one its name gives. An invite-only one whose name another channel
    /// has gets a number; nothing in the lists is ever replaced, except a
    /// channel that its admins moved to this very key.
    pub(super) fn join_channel(
        &mut self,
        channel: &str,
        key: [u8; 32],
        from: Option<&str>,
        hub: Option<&str>,
        pin: hermod_proto::moderation::RosterPin,
        ticket: Option<super::links::PendingTicket>,
    ) -> Vec<Out> {
        let channel = one_line(channel, 64);
        if channel.is_empty() {
            return Vec::new();
        }
        // One on another server is kept, and named, with that server.
        let full = |name: &str| match hub {
            Some(hub) => hermod_proto::channel_address(name, hub),
            None => name.to_string(),
        };
        let id = self.invitation_key(&channel, hub, key).id();
        let ticket = ticket.filter(|_| self.named_reach(&channel, hub, &key).is_none());
        let k64 = to_b64(&key);
        let joined = id.clone();
        let drop_invites = move |v: &mut super::Vault| {
            v.invitations.retain(|i| i.key != k64);
            v.declined.retain(|d| d.room != joined);
        };
        if self
            .vault
            .channels
            .iter()
            .any(|c| self.channel_room(c).id() == id)
        {
            // One that did not open because this account is no longer a
            // member is tried again with the new ticket.
            let closed = !self.rooms.get(&id).is_some_and(|r| r.opened);
            if let Some(ticket) = ticket.filter(|t| closed && !t.ticket.is_empty()) {
                self.say(format!(
                    "{channel} is already in your channels. Trying it again with this invite."
                ));
                self.ticket_said.remove(&id);
                let room = id.clone();
                // Refused, it takes the channel off no list: this
                // account was in it, and its history is here.
                let ticket = super::links::PendingTicket {
                    again: true,
                    ..ticket
                };
                let mut out = self.edit(move |v| {
                    drop_invites(v);
                    v.join_tickets.insert(room.clone(), ticket.clone());
                });
                out.extend(self.open_room(&id));
                return out;
            }
            self.say(format!("{channel} is already in your channels."));
            return self.edit(drop_invites);
        }
        // One of ours that its admins moved here, which this device could
        // not follow: this is its new key.
        let moved_here = self
            .rooms
            .iter()
            .find_map(|(old, r)| match &r.conversation {
                Target::Channel(name)
                    if r.moved
                        .as_ref()
                        .is_some_and(|m| m.checked && m.new_room == id) =>
                {
                    Some((old.clone(), name.clone()))
                }
                _ => None,
            });
        if let Some((old, name)) = moved_here {
            // The invitation's own ticket lets this account in there:
            // it has none from the move.
            let mut out = self.follow_move(&old, &name, &id, key, None);
            out.extend(self.edit(drop_invites));
            return out;
        }
        let reach = self.named_reach(&channel, hub, &key);
        let public = reach.is_some();
        // One on this account's own server that other servers can reach.
        let open = hub.is_none() && reach == Some(Reach::Federated);
        if public && self.has_channel(&full(&channel)) {
            // Its key comes from its name, so it cannot go under another.
            self.say(format!(
                "You are in another channel called {}. Leave it first to join this one.",
                super::channel_words(&full(&channel))
            ));
            return Vec::new();
        }
        let mut name = full(&channel);
        let mut n = 2;
        while self.has_channel(&name) {
            name = full(&format!("{channel} ({n})"));
            n += 1;
        }
        let shown = super::channel_words(&name);
        self.say(match (from, public) {
            (Some(from), true) => format!("{from} added you to {shown}."),
            (Some(from), false) => {
                format!("{from} added you to the invite-only channel {shown}.")
            }
            (None, true) => format!("Joined {shown}."),
            (None, false) => format!("Joined the invite-only channel {shown}."),
        });
        let k = hermod_proto::channel_key(&name);
        let room_key = to_b64(&key);
        self.edit(move |v| {
            drop_invites(v);
            // Never over a channel of that name another device added.
            if v.channels.iter().any(|c| same_channel(c, &name))
                || v.private_channels.contains_key(&k)
            {
                return;
            }
            // Keep the pin and join in the same vault change. The pin grants
            // no roles until the opening staff list reaches it.
            v.channel_rosters.entry(k.clone()).or_insert_with(|| {
                super::moderation::TrustedRoster {
                    pin: pin.clone(),
                    admins: vec![],
                }
            });
            if !public {
                v.private_channels.insert(k.clone(), room_key.clone());
                if let Some(ticket) = &ticket {
                    v.join_tickets.insert(id.clone(), ticket.clone());
                }
            }
            // An invite-only one says so when it opens.
            if open {
                v.open_channels.insert(k.clone());
            } else {
                v.open_channels.remove(&k);
            }
            v.channels.push(name.clone());
        })
    }

    /// The invitations waiting, for the lists.
    pub(super) fn invitations(&self) -> Vec<InvitationInfo> {
        self.vault
            .invitations
            .iter()
            .map(|i| {
                let public = from_b64(&i.key)
                    .and_then(|k| <[u8; 32]>::try_from(k).ok())
                    .is_some_and(|k| self.named_reach(&i.channel, i.hub.as_deref(), &k).is_some());
                let verified = from_b64(&i.identity)
                    .is_some_and(|key| self.trust(&i.from, &key) == Trust::Verified);
                InvitationInfo {
                    maker: i
                        .maker
                        .as_deref()
                        .filter(|_| !public)
                        .map(|m| self.full_address(m)),
                    on: i.hub.clone().unwrap_or_else(|| self.domain.clone()),
                    id: i.id(),
                    from: self.display(&i.from),
                    address: self.full_address(&i.from),
                    channel: match &i.hub {
                        Some(hub) => hermod_proto::channel_address(&i.channel, hub),
                        None => i.channel.clone(),
                    },
                    private: !public,
                    contact: self
                        .vault
                        .contacts
                        .iter()
                        .any(|c| c.added && self.contact_address(&c.name) == i.from),
                    verified,
                }
            })
            .collect()
    }

    /// The address of the channel a waiting invitation is for, if the
    /// channel is on another server.
    pub(super) fn invitation_elsewhere(&self, id: &str) -> Option<String> {
        let invite = self.vault.invitations.iter().find(|i| i.id() == id)?;
        let hub = invite.hub.as_deref()?;
        Some(hermod_proto::channel_address(&invite.channel, hub))
    }

    pub(super) fn answer_invitation(&mut self, id: &str, join: bool) -> Vec<Out> {
        let Some(invite) = self
            .vault
            .invitations
            .iter()
            .find(|i| i.id() == id)
            .cloned()
        else {
            self.say("That invite is no longer waiting.");
            return Vec::new();
        };
        let Some(key) = from_b64(&invite.key).and_then(|k| <[u8; 32]>::try_from(k).ok()) else {
            return Vec::new();
        };
        if !join {
            self.say(format!("Declined the invite to {}.", invite.channel));
            let room = self
                .invitation_key(&invite.channel, invite.hub.as_deref(), key)
                .id();
            return self.edit(move |v| {
                v.invitations.retain(|i| i.key != invite.key);
                decline(v, &room);
            });
        }
        let ticket = super::links::PendingTicket {
            ticket: invite.ticket.clone().unwrap_or_default(),
            invited: true,
            guest: None,
            listener: false,
            again: false,
        };
        self.join_channel(
            &invite.channel,
            key,
            None,
            invite.hub.as_deref(),
            invite.pin,
            Some(ticket),
        )
    }

    /// Joins a channel from a link someone shared.
    pub(super) fn join_link(&mut self, text: &str) -> Vec<Out> {
        let link = match text.parse::<ChannelLink>() {
            Ok(link) => link,
            Err(e) => {
                self.say(e);
                return Vec::new();
            }
        };
        // The server the channel is on, if not this account's own.
        let hub = match hermod_proto::federation::federation_domain(&link.domain) {
            Ok(domain) => self.elsewhere(&format!("@{domain}")),
            Err(_) if link.domain.eq_ignore_ascii_case(&self.domain) => None,
            Err(_) => {
                self.say(format!(
                    "That link is for a channel on {}, which is not a server's name.",
                    one_line(&link.domain, 64)
                ));
                return Vec::new();
            }
        };
        // Shown, spoken and kept: one line, as any channel name.
        let name = one_line(&link.name, 64);
        if name.is_empty() || name.contains('@') || name.starts_with(hermod_proto::CHANNEL_SIGN) {
            self.say("That link has no channel name.");
            return Vec::new();
        }
        // A channel on one server only is for that server's accounts.
        if let (true, Some(hub)) = (link.local, &hub) {
            self.say(format!(
                "That link is for a channel that is on {hub} only. People on other servers cannot join it."
            ));
            return Vec::new();
        }
        let reach = if link.local {
            Reach::Local
        } else {
            Reach::Federated
        };
        let key = link.key.unwrap_or_else(|| {
            RoomKey::for_channel(&name, hub.as_deref().unwrap_or(&self.domain), reach).to_bytes()
        });
        // An invite-only channel's link carries a join ticket, which is
        // kept until the channel has opened.
        let ticket = link.key.map(|_| super::links::PendingTicket {
            guest: link.guest.filter(|_| link.ticket.is_some()),
            listener: link.listener && link.ticket.is_some(),
            ..super::links::PendingTicket::new(link.ticket.as_ref(), false)
        });
        // What the link says of whoever joins with it, before joining:
        // a guest's device signs for the pass as it is said here.
        if link.ticket.is_some() {
            match (link.guest, link.listener) {
                (Some(seconds), listens) => self.say(format!(
                    "This link is a guest pass: you are a member of {name} for {} from when you join{}.",
                    super::links::span_words(seconds.into()),
                    if listens {
                        ", and you only listen there"
                    } else {
                        ""
                    }
                )),
                (None, true) => self.say(format!(
                    "This link is listen-only: you hear and read in {name}, and do not talk, write or react there."
                )),
                (None, false) => {}
            }
        }
        if link.key.is_none() {
            let name = hub
                .as_deref()
                .map_or_else(|| name.clone(), |h| hermod_proto::channel_address(&name, h));
            if self.vault.channels.iter().any(|joined| {
                self.channel_room(joined).id()
                    == RoomKey::for_channel(&link.name, &link.domain, reach).id()
            }) {
                self.say(format!("{name} is already in your channels."));
                return Vec::new();
            }
            self.asked_reach
                .insert(hermod_proto::channel_key(&name), reach);
            self.channel_asks
                .insert(name.clone(), super::ChannelAsk::Link);
            return vec![room(RoomRequest::ChannelFind {
                name,
                reach: Some(reach),
            })];
        }
        let Some(pin) = link.pin else {
            self.say(super::links::ticket_refused_words(
                &name,
                hermod_proto::TicketRefusal::Needed,
                false,
            ));
            return Vec::new();
        };
        self.join_channel(&name, key, None, hub.as_deref(), pin, ticket)
    }

    /// Joins the channels the server has everyone join, each once: one
    /// this account left is not joined again.
    pub(super) fn join_server_channels(&mut self, names: Vec<String>) -> Vec<Out> {
        let mut out = Vec::new();
        let mut joined = Vec::new();
        for name in names.into_iter().take(hermod_proto::MAX_AUTO_JOIN) {
            let name = one_line(&name, 64);
            let key = hermod_proto::channel_key(&name);
            if hermod_proto::validate_channel_name(&name).is_err()
                || self.vault.server_channels_joined.contains(&key)
            {
                continue;
            }
            joined.push(key);
            if !self.has_channel(&name) {
                self.channel_asks
                    .insert(name.clone(), super::ChannelAsk::Add);
                out.push(room(RoomRequest::ChannelFind { name, reach: None }));
            }
        }
        if !joined.is_empty() {
            out.extend(self.edit(move |v| v.server_channels_joined.extend(joined.clone())));
        }
        out
    }

    pub(super) fn set_auto_join(&mut self, on: bool) -> Vec<Out> {
        self.say(if on {
            "Invites from verified contacts now join automatically."
        } else {
            "Invites now wait for you to join or decline them."
        });
        self.edit(move |v| v.auto_join = on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kick with a change of key is done only by a move that this
    /// device sealed after the kicked account was out of the group.
    /// Any other move leaves it owed: before, a move by another admin
    /// counted whenever the kicked account was out of the group as
    /// this device had it, though the move's note may have been sealed
    /// an epoch earlier, for a group that still had them.
    #[test]
    fn a_change_of_key_stays_owed_after_another_admins_move() {
        use std::collections::BTreeSet;
        let set = |who: &[&str]| who.iter().map(|w| w.to_string()).collect::<BTreeSet<_>>();
        let kicked = set(&["sam@example.org", "ana@example.net"]);
        // Nobody was kicked: nothing is owed.
        assert_eq!(still_owed(None, None), None);
        assert_eq!(still_owed(None, Some(&kicked)), None);
        // Another admin's move: all of it is owed.
        assert_eq!(still_owed(Some(&kicked), None), Some(kicked.clone()));
        // This device's own move, sealed without both: done.
        assert_eq!(still_owed(Some(&kicked), Some(&kicked)), None);
        // Its own move, sealed before Ana was kicked: owed for Ana.
        assert_eq!(
            still_owed(Some(&kicked), Some(&set(&["sam@example.org"]))),
            Some(set(&["ana@example.net"]))
        );
        assert_eq!(still_owed(Some(&kicked), Some(&set(&[]))), Some(kicked));
    }

    #[test]
    fn channel_names_fold_one_way() {
        // Letters outside ASCII fold too, as the protocol folds names.
        assert!(same_channel("ÉCOLE", "école"));
        assert!(same_channel(" Lab ", "lab"));
        assert!(!same_channel("Lab", "Lab (2)"));
    }

    #[test]
    fn declined_channels_are_kept_for_a_while_and_bounded() {
        let mut v = super::super::Vault::default();
        decline(&mut v, "old");
        v.declined[0].at -= super::super::INVITE_DAYS * 86_400 + 1;
        decline(&mut v, "new");
        assert_eq!(
            v.declined.len(),
            1,
            "the one older than the inbox keeps went"
        );
        assert_eq!(v.declined[0].room, "new");
        decline(&mut v, "new");
        assert_eq!(v.declined.len(), 1, "once per room");
        for i in 0..MOST_DECLINED + 20 {
            decline(&mut v, &format!("room {i}"));
        }
        assert_eq!(v.declined.len(), MOST_DECLINED);
        assert!(
            v.declined
                .iter()
                .any(|d| d.room == format!("room {}", MOST_DECLINED + 19))
        );
        assert!(!v.declined.iter().any(|d| d.room == "new"));
    }

    #[test]
    fn forgetting_a_channel_forgets_everything_kept_by_its_name() {
        let mut v = super::super::Vault {
            channels: vec!["Den".into(), "Lab".into()],
            ..Default::default()
        };
        v.private_channels.insert("den".into(), "x".into());
        v.private_channels.insert("lab".into(), "y".into());
        let trusted = |tag: u8| super::super::moderation::TrustedRoster {
            pin: hermod_proto::moderation::RosterPin {
                origin: "room".into(),
                index: 1,
                hash: vec![tag; 32],
            },
            admins: Vec::new(),
        };
        v.channel_rosters.insert("den".into(), trusted(1));
        v.channel_rosters.insert("lab".into(), trusted(2));
        v.rules_versions.insert("den".into(), 4);
        v.pending_moves.insert("room".into(), false);
        v.listening.scan = ["den".to_string(), "lab".to_string()].into_iter().collect();
        v.listening.priority = Some("den".into());
        forget_channel(&mut v, "DEN", "room");
        assert_eq!(v.listening.scan.iter().collect::<Vec<_>>(), ["lab"]);
        assert_eq!(v.listening.priority, None);
        assert_eq!(v.channels, ["Lab"]);
        assert_eq!(v.private_channels.keys().collect::<Vec<_>>(), ["lab"]);
        assert_eq!(v.channel_rosters.keys().collect::<Vec<_>>(), ["lab"]);
        assert!(v.rules_versions.is_empty() && v.pending_moves.is_empty());
    }
}
