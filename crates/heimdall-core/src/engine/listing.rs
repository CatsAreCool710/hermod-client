//! A server's public list of channels, and asking to join one.
//!
//! A server's public list has its public channels, and the invite-only
//! channels their owners put there with a name and a description. A
//! listed channel is still invite-only: nobody joins it without an
//! invitation. Someone who sees it on the list can ask to join; the
//! channel's server shows the request to the channel's admins, and one
//! of them lets the person in, with an invitation, or declines, with a
//! sealed note that names nobody.

use heimdall_proto::moderation::Level;
use heimdall_proto::{
    AskResult, JoinDeclined, JoinRequest, ListedChannel, Listing, LookupProblem, RoomRequest,
    same_address,
};

use super::{Event, Mic, Out, Session, Speaker, Target, Tone, one_line, room};

/// The most requests to join this account keeps waiting for an answer.
const MOST_ASKED: usize = 50;

/// A listed channel this account asked to join, kept in the vault until
/// an answer comes or the request is too old to wait any longer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Asked {
    /// The channel's name on the list.
    pub(super) channel: String,
    /// The domain of the server whose list it is on, in lower case.
    pub(super) hub: String,
    /// When this account asked, in Unix seconds.
    pub(super) at: u64,
    /// The token this account's device made for the request, as text.
    /// The channel's server keeps it with the request and shows it to
    /// the channel's staff, and their answer carries it back: an
    /// invitation or a refusal that names the channel and has another
    /// token, or none, is no answer to this request. None for a
    /// request made by an app from before there were tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) token: Option<String>,
}

impl Asked {
    /// Whether `token` is the one this request was made with.
    fn has(&self, token: Option<&heimdall_proto::RequestToken>) -> bool {
        match (&self.token, token) {
            (Some(mine), Some(theirs)) => {
                heimdall_proto::RequestToken::from_text(mine).is_some_and(|mine| mine == *theirs)
            }
            _ => false,
        }
    }

    fn is(&self, channel: &str, hub: &str) -> bool {
        self.hub.eq_ignore_ascii_case(hub)
            && heimdall_proto::channel_key(&self.channel) == heimdall_proto::channel_key(channel)
    }

    fn waits(&self, now: u64) -> bool {
        self.at
            .saturating_add(heimdall_proto::JOIN_REQUEST_DAYS * 86_400)
            > now
    }
}

/// Someone who asked to join a channel, for its admins.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct JoinRequestInfo {
    /// Their full address, name@domain: what to answer the request by.
    pub address: String,
    /// Their name as it is shown.
    pub name: String,
    /// When they asked, in Unix seconds.
    pub at: u64,
}

/// What an app says before an owner puts `channel` on the public list.
pub fn listing_notice(channel: &str) -> String {
    format!(
        "Listing {} shows its name and description to the server and to everyone on its public list.",
        super::channel_parts(channel).0
    )
}

/// A server's public list in words, a line for each channel.
pub fn public_list_lines(
    domain: Option<&str>,
    channels: &[ListedChannel],
    more: bool,
) -> Vec<String> {
    let server = domain.map_or_else(|| "Your server".to_string(), str::to_string);
    if channels.is_empty() {
        return vec![format!("{server} has no channels on its public list.")];
    }
    let mut lines: Vec<String> = channels.iter().map(listed_line).collect();
    if more {
        lines.push(format!(
            "{server} has more channels than fit in one list. Look a channel up by its name to find it."
        ));
    }
    lines
}

/// One channel on a public list, in words.
pub fn listed_line(channel: &ListedChannel) -> String {
    if !channel.invite_only {
        return format!("{}: public", channel.name);
    }
    let kind = if channel.requests {
        "invite only"
    } else {
        "invite only, takes no requests to join"
    };
    match &channel.description {
        Some(about) => format!("{}: {kind}. {about}", channel.name),
        None => format!("{}: {kind}", channel.name),
    }
}

/// The requests to join a channel in words, a line for each.
pub fn join_request_lines(channel: &str, waiting: &[JoinRequestInfo]) -> Vec<String> {
    let shown = super::channel_words(channel);
    if waiting.is_empty() {
        return vec![format!("Nobody is waiting to join {shown}.")];
    }
    waiting
        .iter()
        .map(|request| {
            format!(
                "{} ({}) asks to join {shown}, {}.",
                request.name,
                request.address,
                super::messages::ago(i64::try_from(request.at).unwrap_or(i64::MAX))
            )
        })
        .collect()
}

fn cannot_list_text(domain: &str, problem: LookupProblem) -> String {
    match problem {
        LookupProblem::NotFederating => {
            format!("Your server does not talk to {domain}, so its public list cannot be shown.")
        }
        LookupProblem::Refused => {
            format!("{domain} does not talk to your server, so its public list cannot be shown.")
        }
        LookupProblem::Unreachable => {
            format!("{domain} could not be reached. Try again later.")
        }
        LookupProblem::LocalAccount => {
            format!("Your account is local to its server, so it cannot reach {domain}.")
        }
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Asks for a server's public list: this account's own server's, or
    /// that of `domain`.
    pub(super) fn public_channels(&mut self, domain: Option<String>) -> Vec<Out> {
        let domain = domain
            .map(|d| d.trim().trim_start_matches('@').to_ascii_lowercase())
            .filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case(&self.domain));
        if let Some(domain) = &domain
            && heimdall_proto::federation::federation_domain(domain).is_err()
        {
            self.say(format!("{domain} is not a server's domain."));
            return Vec::new();
        }
        if domain.is_none() {
            self.list_asks.push_back(true);
        }
        vec![room(RoomRequest::ChannelList { domain })]
    }

    /// A server's public list came. What it says is cut to what a list
    /// may say, since another server wrote it.
    pub(super) fn public_list_arrived(
        &mut self,
        domain: Option<String>,
        channels: Vec<ListedChannel>,
        more: bool,
        problem: Option<LookupProblem>,
    ) {
        let domain = domain.filter(|d| !d.eq_ignore_ascii_case(&self.domain));
        // The list the engine asked for by itself is kept, not shown.
        let asked = domain.is_some() || self.list_asks.pop_front().unwrap_or(true);
        if let Some(problem) = problem {
            if !asked {
                return;
            }
            let server = domain.as_deref().unwrap_or(&self.domain).to_string();
            self.say(cannot_list_text(&server, problem));
            return;
        }
        let more = more || channels.len() > heimdall_proto::MOST_LISTED_CHANNELS;
        let channels: Vec<ListedChannel> = channels
            .into_iter()
            .take(heimdall_proto::MOST_LISTED_CHANNELS)
            .filter(|c| {
                heimdall_proto::validate_channel_name(&c.name).is_ok_and(|name| name == c.name)
            })
            .map(|c| ListedChannel {
                description: c
                    .description
                    .map(|d| one_line(&d, heimdall_proto::MAX_CHANNEL_DESCRIPTION))
                    .filter(|d| c.invite_only && !d.is_empty()),
                requests: c.invite_only && c.requests,
                ..c
            })
            .collect();
        if domain.is_none() {
            let local = channels.iter().any(|c| c.local);
            let was = self.public_list.as_ref().map(|l| l.iter().any(|c| c.local));
            self.public_list = Some(channels.clone());
            if was != Some(local) {
                self.emit(Event::ServerLists { local });
            }
        }
        if !asked {
            return;
        }
        let lines = public_list_lines(domain.as_deref(), &channels, more);
        self.emit(Event::PublicChannels {
            domain,
            channels,
            more,
            lines,
        });
    }

    /// The name and server of a channel as its public list has them:
    /// the name, and the domain in lower case.
    fn listed_parts(&self, channel: &str) -> (String, String) {
        let (name, hub) = super::channel_parts(channel);
        (
            name.to_string(),
            hub.map_or_else(|| self.domain.clone(), str::to_ascii_lowercase),
        )
    }

    /// Asks the admins of a listed invite-only channel to let this
    /// account in.
    pub(super) fn ask_to_join(&mut self, channel: &str) -> Vec<Out> {
        if self.has_channel(channel) {
            self.say(format!("{} is already in your channels.", channel.trim()));
            return Vec::new();
        }
        // The request has a token, which its answer must carry. Asking
        // again sends the one this account has for the channel, from
        // whichever of its devices asked first.
        let (name, hub) = self.listed_parts(channel);
        let now = super::unix_now();
        let token = self
            .vault
            .asked
            .iter()
            .find(|a| a.waits(now) && a.is(&name, &hub))
            .and_then(|a| a.token.as_deref())
            .and_then(heimdall_proto::RequestToken::from_text)
            .unwrap_or_else(heimdall_proto::RequestToken::random);
        self.asking.insert(one_line(channel, 320), token.to_text());
        vec![room(RoomRequest::AskToJoin {
            name: channel.to_string(),
            token: Some(token),
        })]
    }

    /// The server's answer to asking to join `channel`.
    pub(super) fn asked(
        &mut self,
        channel: &str,
        result: Option<AskResult>,
        problem: Option<LookupProblem>,
    ) -> Vec<Out> {
        let channel = one_line(channel, 320);
        let shown = super::channel_words(&channel);
        let (name, hub) = self.listed_parts(&channel);
        let token = self.asking.remove(&channel);
        let Some(result) = result else {
            self.say(match problem {
                Some(LookupProblem::NotFederating) => {
                    format!("You can't ask to join {shown}: your server does not talk to {hub}.")
                }
                Some(LookupProblem::Refused) => {
                    format!("You can't ask to join {shown}: {hub} does not talk to your server.")
                }
                Some(LookupProblem::LocalAccount) => {
                    format!("Your account is local to its server, so it cannot reach {hub}.")
                }
                _ => format!(
                    "You can't ask to join {shown} right now: {hub} could not be reached. Try again later."
                ),
            });
            return Vec::new();
        };
        self.say(match result {
            AskResult::Sent => format!(
                "Asked to join {shown}. Its admins see your address and that you asked. If one of them lets you in, you get an invitation to it."
            ),
            AskResult::Waiting => {
                format!("You have asked to join {shown} already. Its admins have not answered.")
            }
            AskResult::NotListed => {
                format!("There is no invite-only channel called {shown} on the public list.")
            }
            AskResult::Closed => format!(
                "{shown} takes no requests to join. You need an invitation or an invite link from a member."
            ),
            AskResult::Member => format!(
                "The server has you as a member of {shown} already. If it is not in your channels, ask a member for an invite link."
            ),
            AskResult::TooMany => {
                format!("You cannot ask to join {shown} right now. Try again later.")
            }
        });
        // Kept with the token the server has now: the one just sent.
        if !matches!(result, AskResult::Sent | AskResult::Waiting)
            || token.is_none()
            || self
                .vault
                .asked
                .iter()
                .any(|a| a.is(&name, &hub) && a.token == token)
        {
            return Vec::new();
        }
        let now = super::unix_now();
        self.edit(move |v| {
            // A request that waits keeps the time it was made.
            let at = v
                .asked
                .iter()
                .find(|a| a.waits(now) && a.is(&name, &hub))
                .map_or(now, |a| a.at);
            v.asked.retain(|a| a.waits(now) && !a.is(&name, &hub));
            if v.asked.len() >= MOST_ASKED {
                v.asked.remove(0);
            }
            v.asked.push(Asked {
                channel: name.clone(),
                hub: hub.clone(),
                at,
                token: token.clone(),
            });
        })
    }

    /// Whether this account asked to join the channel `channel` of the
    /// server `hub` with `token`, and still waits for an answer. What
    /// names the channel and carries another token, or none, answers
    /// nothing this account asked: whoever sends it knows the
    /// channel's name, not the request.
    pub(super) fn asked_of(
        &self,
        channel: &str,
        hub: &str,
        token: Option<&heimdall_proto::RequestToken>,
    ) -> bool {
        let now = super::unix_now();
        self.vault
            .asked
            .iter()
            .any(|a| a.waits(now) && a.is(channel, hub) && a.has(token))
    }

    /// The request to join `channel` of `hub` has its answer.
    pub(super) fn ask_answered(&mut self, channel: &str, hub: &str) -> Vec<Out> {
        if !self.vault.asked.iter().any(|a| a.is(channel, hub)) {
            return Vec::new();
        }
        let (channel, hub) = (channel.to_string(), hub.to_string());
        self.edit(move |v| v.asked.retain(|a| !a.is(&channel, &hub)))
    }

    /// A note from the inbox says a request to join was declined. It is
    /// signed by nobody, so it counts only for a request this account
    /// made and still waits on, and only with that request's token,
    /// which the channel's staff were shown.
    pub(super) fn join_declined(&mut self, note: &JoinDeclined) -> Vec<Out> {
        if !self.asked_of(&note.channel, &note.hub, Some(&note.token)) {
            tracing::debug!("a note that declines a request this account does not wait on");
            return Vec::new();
        }
        let name = one_line(&note.channel, 64);
        let shown = if note.hub.eq_ignore_ascii_case(&self.domain) {
            name
        } else {
            format!("{name} on {}", note.hub.to_ascii_lowercase())
        };
        self.say(format!("Your request to join {shown} was declined."));
        self.ask_answered(&note.channel, &note.hub)
    }

    /// The room of an invite-only channel this account has open and is
    /// an admin or owner of, for its requests to join. Says why not
    /// otherwise.
    fn requests_room(&mut self, channel: &str) -> Option<String> {
        if !self.has_channel(channel) {
            self.say(format!("{channel} is not in your channels."));
            return None;
        }
        let shown = super::channel_words(channel);
        if !self.is_private(channel) {
            self.say(format!(
                "{shown} is a public channel: anyone can join it, and nobody asks to."
            ));
            return None;
        }
        if self.my_level(channel) < Some(Level::Admin) {
            self.say(format!(
                "Only admins and owners of {shown} see and answer requests to join it."
            ));
            return None;
        }
        let id = self.channel_id(channel);
        if !self.rooms.get(&id).is_some_and(|r| r.opened) {
            self.say(format!(
                "{shown} is not open right now. Try again when it is."
            ));
            return None;
        }
        Some(id)
    }

    /// Those who wait to join the channel in room `id`, as its admins
    /// are shown them.
    fn waiting_in(&self, id: &str) -> Vec<JoinRequestInfo> {
        self.join_requests
            .get(id)
            .into_iter()
            .flatten()
            .map(|request| JoinRequestInfo {
                address: self.full_address(&request.from),
                name: self.display(&request.from),
                at: request.at,
            })
            .collect()
    }

    fn emit_join_requests(&mut self, channel: &str, id: &str, asked: bool) {
        let waiting = self.waiting_in(id);
        let lines = join_request_lines(channel, &waiting);
        self.emit(Event::JoinRequests {
            channel: channel.to_string(),
            waiting,
            lines,
            asked,
        });
    }

    /// Shows the requests to join a channel to one of its admins.
    pub(super) fn show_join_requests(&mut self, channel: &str) {
        if let Some(id) = self.requests_room(channel) {
            self.emit_join_requests(channel, &id, true);
        }
    }

    /// The channel's server says who waits to join the channel in room
    /// `id` now. Each new request is said once.
    pub(super) fn join_requests_arrived(
        &mut self,
        id: &str,
        waiting: Vec<JoinRequest>,
    ) -> Vec<Out> {
        let Some(Target::Channel(channel)) = self.rooms.get(id).map(|r| r.conversation.clone())
        else {
            return Vec::new();
        };
        if self.my_level(&channel) < Some(Level::Admin) {
            return Vec::new();
        }
        let waiting: Vec<JoinRequest> = waiting
            .into_iter()
            .take(heimdall_proto::MOST_JOIN_REQUESTS as usize)
            .map(|request| JoinRequest {
                from: one_line(&request.from, 320),
                at: request.at,
                token: request.token,
            })
            .filter(|request| {
                let (name, domain) = heimdall_proto::split_address(&request.from);
                !name.is_empty() && domain.is_some() && !name.contains(char::is_whitespace)
            })
            // Not from someone this account blocks, or from a server it
            // blocks: nothing of theirs is said or shown here either.
            .filter(|request| !self.is_blocked(&request.from))
            .collect();
        let shown = super::channel_words(&channel);
        let mut out = Vec::new();
        let mut new = false;
        for request in &waiting {
            let address = self.contact_address(&request.from);
            if !self
                .requests_said
                .insert((id.to_string(), address.clone(), request.at))
            {
                continue;
            }
            new = true;
            // Their keys are needed to answer, either way.
            out.extend(self.lookup(&address, false));
            let name = self.display(&address);
            self.say(format!("{name} asks to join {shown}."));
        }
        if new {
            self.speaker.tone(Tone::Invitation);
        }
        let changed = self.join_requests.get(id).map(Vec::as_slice) != Some(waiting.as_slice());
        if waiting.is_empty() {
            self.join_requests.remove(id);
        } else {
            self.join_requests.insert(id.to_string(), waiting);
        }
        if changed {
            self.emit_join_requests(&channel, id, false);
            self.lists_changed();
        }
        out
    }

    /// Answers someone's request to join a channel, as one of its admins:
    /// lets them in, with an invitation that carries a join ticket for
    /// one account, or declines, with a sealed note that says only that
    /// the request was declined. The channel's server is told that the
    /// request has its answer, not which.
    pub(super) fn answer_join_request(
        &mut self,
        channel: &str,
        who: &str,
        let_in: bool,
    ) -> Vec<Out> {
        let Some(id) = self.requests_room(channel) else {
            return Vec::new();
        };
        let shown = super::channel_words(channel);
        let address = self.contact_address(who);
        let Some(request) = self
            .join_requests
            .get(&id)
            .into_iter()
            .flatten()
            .find(|r| same_address(&r.from, &address))
            .cloned()
        else {
            self.say(format!(
                "{who} is not waiting to join {shown}: they did not ask, or the request has its answer already."
            ));
            return Vec::new();
        };
        let action = heimdall_proto::join_request_action(&request.from);
        let Some(signature) = self.admin_signature(&id, &action) else {
            self.say("Still connecting for conversations. Try again in a moment.");
            return Vec::new();
        };
        let name = self.display(&address);
        let answered = room(RoomRequest::AnswerJoinRequest {
            room: id.clone(),
            who: request.from,
            signature,
        });
        if let_in {
            // The invitation goes once the channel's server has taken its
            // ticket. Nothing waiting for a ticket means nothing was sent,
            // and why was said. It carries the request's token, so the
            // asker's device takes it as the answer.
            let before = self.pending_links.len();
            let mut out = self.invite_answering(channel, &address, request.token.as_ref());
            if self.pending_links.len() == before {
                return out;
            }
            out.push(answered);
            out
        } else {
            let Some(identity) = self
                .directory
                .get(&address)
                .and_then(|l| l.identity.clone())
            else {
                self.say(format!("Looking up {name}. Try again in a moment."));
                return self.lookup(&address, true).into_iter().collect();
            };
            let hub = self.listed_parts(channel).1;
            let listed = self
                .listed
                .get(&id)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| super::channel_parts(channel).0.to_string());
            // A request from before there were tokens has none: its
            // asker's app takes no note as the answer, and none is
            // made up that it would.
            let token = request
                .token
                .clone()
                .unwrap_or_else(heimdall_proto::RequestToken::random);
            let note = JoinDeclined::new(&hub, &listed, token);
            let data = match heimdall_e2ee::account::seal_join_declined(&identity, &note) {
                Ok(data) => data,
                Err(e) => {
                    self.say(format!("Could not decline {name}'s request: {e}."));
                    return Vec::new();
                }
            };
            self.say(format!(
                "Declined {name}'s request to join {shown}. They are told only that it was declined."
            ));
            // The server drops the request before the asker reads the
            // note, so one who asks again at once is not told they wait.
            vec![answered, room(RoomRequest::Deliver { to: address, data })]
        }
    }

    /// Puts an invite-only channel on its server's public list, as one
    /// of its owners, or changes what the list says of it.
    pub(super) fn list_channel(
        &mut self,
        channel: &str,
        id: &str,
        description: Option<String>,
    ) -> Vec<Out> {
        let shown = super::channel_words(channel);
        if let Some(hub) = self.elsewhere(channel) {
            self.say(format!(
                "{shown} is on another server: only an account of {hub} can put it on that server's public list."
            ));
            return Vec::new();
        }
        let description = description
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        if description.as_ref().is_some_and(|d| {
            d.chars().count() > heimdall_proto::MAX_CHANNEL_DESCRIPTION
                || d.chars().any(char::is_control)
        }) {
            self.say(format!(
                "A description has at most {} characters, on one line.",
                heimdall_proto::MAX_CHANNEL_DESCRIPTION
            ));
            return Vec::new();
        }
        let name = super::channel_parts(channel).0.to_string();
        let action =
            heimdall_proto::list_channel_action(&name, description.as_deref().unwrap_or_default());
        let Some(signature) = self.admin_signature(id, &action) else {
            self.say("Still connecting for conversations. Try again in a moment.");
            return Vec::new();
        };
        self.listing_asked.insert(id.to_string());
        vec![room(RoomRequest::ListChannel {
            room: id.to_string(),
            name,
            description,
            signature,
        })]
    }

    /// Takes an invite-only channel off its server's public list, as one
    /// of its owners.
    pub(super) fn unlist_channel(&mut self, channel: &str, id: &str) -> Vec<Out> {
        let shown = super::channel_words(channel);
        if !self.listed.contains_key(id) {
            self.say(format!("{shown} is not on the public list."));
            return Vec::new();
        }
        let Some(signature) = self.admin_signature(id, heimdall_proto::UNLIST_CHANNEL_ACTION)
        else {
            self.say("Still connecting for conversations. Try again in a moment.");
            return Vec::new();
        };
        self.listing_asked.insert(id.to_string());
        vec![room(RoomRequest::UnlistChannel {
            room: id.to_string(),
            signature,
        })]
    }

    /// The channel's server says how the channel in room `id` stands on
    /// its public list.
    pub(super) fn channel_listed(&mut self, id: &str, listing: Option<Listing>) {
        let Some(Target::Channel(channel)) = self.rooms.get(id).map(|r| r.conversation.clone())
        else {
            return;
        };
        let listing = listing
            .map(|l| Listing {
                name: one_line(&l.name, 64),
                description: l
                    .description
                    .map(|d| one_line(&d, heimdall_proto::MAX_CHANNEL_DESCRIPTION))
                    .filter(|d| !d.is_empty()),
            })
            .filter(|l| !l.name.is_empty());
        let changed = self.listed.get(id) != listing.as_ref();
        let shown = super::channel_words(&channel);
        if self.listing_asked.remove(id) {
            let server = self.listed_parts(&channel).1;
            self.say(match &listing {
                Some(Listing {
                    name,
                    description: Some(about),
                }) => format!(
                    "{shown} is on {server}'s public list as {name}, with this description: {about}"
                ),
                Some(Listing { name, .. }) => {
                    format!("{shown} is on {server}'s public list as {name}, with no description.")
                }
                None => format!(
                    "{shown} is off {server}'s public list. Requests to join it that waited are dropped."
                ),
            });
        }
        match listing {
            Some(listing) => {
                self.listed.insert(id.to_string(), listing);
            }
            None => {
                self.listed.remove(id);
            }
        }
        if changed {
            self.lists_changed();
        }
    }

    /// A request about the public list was refused: nothing more is
    /// said when the list changes.
    pub(super) fn listing_refused(&mut self, id: &str) {
        self.listing_asked.remove(id);
    }

    /// The room of a channel opened: its server says again whether it is
    /// listed and who waits, if so.
    pub(super) fn listing_reset(&mut self, id: &str) {
        self.listed.remove(id);
        self.join_requests.remove(id);
    }

    /// What the rules of the invite-only channel in room `id` say of
    /// the public list, for [`super::Moderate::Show`].
    pub(super) fn listing_words(&self, channel: &str, id: &str) -> Option<String> {
        let listing = self.listed.get(id)?;
        let server = self.listed_parts(channel).1;
        let requests = if self
            .channel_rules(id)
            .is_some_and(|rules| rules.no_join_requests)
        {
            "It takes no requests to join."
        } else {
            "People who see it there can ask to join."
        };
        Some(match &listing.description {
            Some(about) => format!(
                "On {server}'s public list as {}: the server and everyone who sees the list know that name and this description: {about} {requests}",
                listing.name
            ),
            None => format!(
                "On {server}'s public list as {}: the server and everyone who sees the list know that name. {requests}",
                listing.name
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(name: &str, about: Option<&str>, invite_only: bool, requests: bool) -> ListedChannel {
        ListedChannel {
            local: true,
            name: name.into(),
            description: about.map(str::to_string),
            invite_only,
            requests,
        }
    }

    #[test]
    fn a_public_list_reads_as_a_line_for_each_channel() {
        let channels = [
            listed("General", Some("Talk about everything"), true, true),
            listed("Lobby", None, false, false),
            listed("Members", None, true, false),
        ];
        assert_eq!(
            public_list_lines(None, &channels, false),
            [
                "General: invite only. Talk about everything",
                "Lobby: public",
                "Members: invite only, takes no requests to join",
            ]
        );
        assert_eq!(
            public_list_lines(Some("example.net"), &channels[1..2], true),
            [
                "Lobby: public",
                "example.net has more channels than fit in one list. Look a channel up by its name to find it.",
            ]
        );
        assert_eq!(
            public_list_lines(None, &[], false),
            ["Your server has no channels on its public list."]
        );
        assert_eq!(
            public_list_lines(Some("example.net"), &[], false),
            ["example.net has no channels on its public list."]
        );
    }

    #[test]
    fn requests_to_join_read_as_a_line_each() {
        let waiting = [JoinRequestInfo {
            address: "kim@example.org".into(),
            name: "Kim".into(),
            at: super::super::unix_now() - 2 * 3600,
        }];
        assert_eq!(
            join_request_lines("General", &waiting),
            ["Kim (kim@example.org) asks to join General, 2 hours ago."]
        );
        assert_eq!(
            join_request_lines("#General@example.net", &[]),
            ["Nobody is waiting to join General on example.net."]
        );
    }

    #[test]
    fn the_notice_names_the_channel_and_who_sees_it() {
        assert_eq!(
            listing_notice("General"),
            "Listing General shows its name and description to the server and to everyone on its public list."
        );
    }

    #[test]
    fn a_request_is_for_one_channel_of_one_server_and_waits_thirty_days() {
        let token = heimdall_proto::RequestToken::random();
        let asked = Asked {
            channel: "General".into(),
            hub: "example.org".into(),
            at: 1_000,
            token: Some(token.to_text()),
        };
        assert!(asked.is("GENERAL", "Example.Org"));
        assert!(!asked.is("General", "example.net"));
        assert!(!asked.is("Lobby", "example.org"));
        assert!(asked.waits(1_000 + 29 * 86_400));
        assert!(!asked.waits(1_000 + 30 * 86_400));
        // Its answer carries the token it was made with: no other, and
        // not none.
        assert!(asked.has(Some(&token)));
        assert!(!asked.has(Some(&heimdall_proto::RequestToken::random())));
        assert!(!asked.has(None));
        // A request an app from before made has no token, and nothing
        // is its answer.
        let old = Asked {
            token: None,
            ..asked
        };
        assert!(!old.has(Some(&token)) && !old.has(None));
    }
}
