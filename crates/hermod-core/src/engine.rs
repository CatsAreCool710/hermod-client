//! The client's connection to a server: logging in, keeping the lists,
//! talking and listening. It knows nothing about windows; the UI sends it
//! [`Command`]s and gets [`Event`]s back.
//!
//! Audio goes through the [`Mic`] and [`Speaker`] traits so tests can run
//! the engine without sound devices.
//!
//! The engine keeps one connection, logged in (see `docs/privacy.md`). It
//! carries the account's keys and devices, its vault (the lists, sealed so
//! only its devices can read them), its inbox of sealed invitations,
//! linking new devices, and conversations: the engine opens each room by
//! proving it knows the room's key, keeps the room's MLS group up to date
//! (see `hermod-e2ee`), says it is here with sealed notes, and seals every
//! audio frame, so the server passes on only what it cannot open.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use hermod_e2ee::account::clean_code;
use hermod_e2ee::{
    AccountSecret, Device, Invite, Link, LocalKey, Member, RoomKey, TURN_LEN, Turn, link_code,
    new_turn, safety_words,
};
use hermod_proto::{
    AccountInfo, AdminRequest, AudioDown, AudioUp, Availability, BlockTarget, ChannelInfo,
    ClientMessage, ContactInfo, DEFAULT_PORT, DeviceCert, DeviceInfo, ECHO, IdentityInfo,
    InboxItem, InviteInfo, MAX_STATUS_MESSAGE, PROTOCOL_VERSION, PendingBot, PendingSignup,
    Retention, RoomEvent, RoomRequest, SecurityEvent, ServerMessage, ServerRole, SortOrder, Status,
    Target, address_key, is_echo, same_address, user_key,
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use backon::BackoffBuilder;
use tracing::Instrument;

use crate::audio::Tone;
use crate::history::{History, HistoryItem, Limits};
pub use crate::secret::Hidden;
use crate::transport::{self, Frame, QuicDoc};

mod accounts;
mod ahead;
mod channels;
mod connect;
mod contact_links;
mod devices;
mod dues;
pub mod email;
mod groups;
mod handoff;
mod joins;
mod keylogs;
mod leaving;
mod links;
pub mod listen;
mod listening;
mod listing;
mod local;
mod log_views;
mod messages;
mod moderation;
mod outbox;
mod own_log;
mod pairing;
mod passes;
mod people;
mod pins;
pub(crate) mod read_marks;
mod receipts;
mod tail;
pub use ahead::{MOBILE_CAP_MB, VoiceAhead};
mod reporting;
mod split;
pub use handoff::{history_handed_words, newcomer_words};
pub use leaving::{LeaveInfo, LeaveKind, LeaveMember, Ownership, leave_question};
pub use links::{LINK_GUEST, LINK_LASTS, LINK_USES, LinkTerms, link_lines, link_terms_words};
pub use listing::{
    JoinRequestInfo, join_request_lines, listed_line, listing_notice, public_list_lines,
};
pub use moderation::Moderate;
pub use reporting::{
    AccountAct, CHANNEL_REPORT_CAUTION, ChannelReportAct, ChannelReportShown, ReportAct,
    ReportDraftAct, ReportDraftShown, ReportPick, ReportRequest, ReportWho, channel_report_words,
    forward_words, item_line, items_words, listed_for, state_words,
};

/// A new channel, and how it starts: see [`Command::NewChannel`].
/// Private unless said otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewChannel {
    pub name: String,
    /// Only those invited can join, and the server does not know its
    /// name; otherwise anyone on the server can find it and join. True
    /// if not given.
    #[serde(default = "invite_only_by_default")]
    pub invite_only: bool,
    /// Rules to set once it is made, as its admin: such as
    /// [`Moderate::TalkLimit`], [`Moderate::History`] and
    /// [`Moderate::Welcome`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Moderate>,
    /// Contacts to invite once it is made, by name or address.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invite: Vec<String>,
    /// Open to people on other servers: they can find it, or be
    /// invited to it, and join. Otherwise it lives on this account's own
    /// server only, which is how channels start. A name typed with `&`
    /// or `#` in front says which, whatever this says.
    #[serde(default)]
    pub open: bool,
    /// Make a private channel though the server's public list, as
    /// this app last got it, has a public channel of the same name or
    /// one that looks like it. Without this the engine asks first
    /// ([`Event::Confirm`]).
    #[serde(default)]
    pub anyway: bool,
}
pub use contact_links::{
    ContactLinkAct, contact_link_lines, contact_link_terms, contact_link_words,
};
pub use listen::{ListenMode, Listening, SwitchAnnounce};
pub use listening::{ListenAct, listening_lines};
pub use local::{local_account_words, local_cannot_reach};
pub use pairing::pair_ticket_words;
pub use passes::{guest_pass_words, guest_words, listener_words};
pub use people::{Hearer, describe_audience};

/// New channels are private unless made public.
fn invite_only_by_default() -> bool {
    true
}

impl Default for NewChannel {
    fn default() -> NewChannel {
        NewChannel {
            name: String::new(),
            invite_only: invite_only_by_default(),
            rules: Vec::new(),
            invite: Vec::new(),
            open: false,
            anyway: false,
        }
    }
}

/// How to log in.
#[derive(Debug, Clone)]
pub struct Login {
    /// A host, host:port, or a ws:// or wss:// URL. Empty to find the
    /// server from the address's domain. A host alone is reached over TLS
    /// (wss://), unless it is on this computer or the local network.
    pub server: String,
    /// An address, name@domain. A bare name works when `server` is given.
    pub username: String,
    pub secret: Secret,
    /// To stay logged in on this device: a name for it, shown on the
    /// account page. The server then hands back a device token
    /// ([`Event::DeviceToken`]) to log in with next time.
    pub remember_as: Option<String>,
    /// Where this device keeps its encryption keys for the account
    /// (`crate::links::key_store`). `None` keeps them in memory only, so
    /// each session is a new device; fine for tests.
    pub key_store: Option<PathBuf>,
    /// Keep trying even if the very first connection fails, as Hermod
    /// in the background does: it may start before the network is up.
    /// Without it, a first connection that fails ends the session with
    /// the reason, for the login page to show. Either way, once logged
    /// in, a lost connection is always tried again.
    pub keep_trying: bool,
}

#[derive(Clone)]
pub enum Secret {
    /// Recover login only, without opening the device key store.
    Reset,
    Password(Hidden),
    /// A saved device token, or a one-time login link's token.
    Token(Hidden),
    /// Make the account first, with this password, then log in: as the
    /// server's sign-up setting allows, or as the server invitation
    /// `invite` does. An account that waits for approval ends the session
    /// with [`Event::SignupPending`].
    Signup {
        password: Hidden,
        invite: Option<String>,
        /// For the admins who approve sign-ups.
        note: String,
    },
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print secrets, not even in debug output.
        f.write_str(match self {
            Secret::Reset => "Reset",
            Secret::Password(_) => "Password(..)",
            Secret::Token(_) => "Token(..)",
            Secret::Signup { .. } => "Signup(..)",
        })
    }
}

/// What a `hermod://login?...` link from the account page carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginLink {
    pub address: String,
    pub server: String,
    pub token: Hidden,
}

/// Makes a login link, as the account page does: what
/// [`parse_login_link`] reads.
pub fn make_login_link(address: &str, server: &str, token: &str) -> String {
    let mut url = reqwest::Url::parse("hermod://login").expect("a valid URL");
    url.query_pairs_mut()
        .append_pair("address", address)
        .append_pair("server", server)
        .append_pair("token", token);
    url.into()
}

/// Reads a login link, such as the app is started with when one is opened.
pub fn parse_login_link(link: &str) -> Option<LoginLink> {
    let url = reqwest::Url::parse(link.trim()).ok()?;
    if url.scheme() != "hermod" || url.host_str() != Some("login") {
        return None;
    }
    let get = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    let link = LoginLink {
        address: get("address")?,
        server: get("server").unwrap_or_default(),
        token: get("token")?.into(),
    };
    // A link is a click away from anyone, so it must not send the app's
    // login in the clear across a network.
    if link.token.is_empty()
        || !(link.server.is_empty() || crate::links::link_server_host(&link.server, "").is_ok())
    {
        return None;
    }
    Some(link)
}

/// The web page for an account, on the host the app connects to:
/// wss://hermod.example.org/ws gives https://hermod.example.org/account.
pub fn account_page(websocket: &str) -> Option<String> {
    web_base(websocket).map(|base| format!("{base}/account"))
}

/// The server's web pages and API, on the host the app connects to:
/// wss://hermod.example.org/ws gives https://hermod.example.org.
pub fn web_base(websocket: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(websocket).ok()?;
    let scheme = match url.scheme() {
        "wss" => "https",
        "ws" => "http",
        _ => return None,
    };
    url.set_scheme(scheme).ok()?;
    url.host_str()?;
    Some(url.origin().ascii_serialization())
}

/// How a status reads: "away, walking the dog".
pub fn describe_status(status: &Status) -> String {
    if status.message.is_empty() {
        status.availability.label().to_string()
    } else {
        format!("{}, {}", status.availability.label(), status.message)
    }
}

/// What `https://DOMAIN/.well-known/hermod` says.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Discovery {
    pub domain: String,
    /// Where to connect, such as wss://hermod.example.org/ws.
    pub websocket: String,
    pub protocol: u32,
    /// Where it takes QUIC, the first choice; none for the WebSocket alone.
    #[serde(default)]
    pub quic: Option<QuicDoc>,
    /// Whether its web pages, and with them logging in through the
    /// browser, are there.
    pub web_login: bool,
    /// Public origin for shared links, when the server publishes one.
    #[serde(default)]
    pub web: Option<String>,
    /// What its Owners call it.
    #[serde(default)]
    pub name: Option<String>,
    /// Who may sign up.
    #[serde(default)]
    pub signups: Option<hermod_proto::SignupMode>,
    /// The server software's name and version.
    #[serde(default)]
    pub server: Option<String>,
    /// What it says about itself ([`crate::about`]).
    #[serde(flatten)]
    pub about: hermod_proto::about::About,
}

/// Finds the server for a domain, so users only need their address: users
/// can be kim@example.org while the server runs on hermod.example.org.
pub async fn discover(domain: &str) -> anyhow::Result<Discovery> {
    discover_on(&format!("https://{domain}")).await
}

/// Reads the discovery document of the web pages at `base`.
pub async fn discover_on(base: &str) -> anyhow::Result<Discovery> {
    discover_at(&format!("{base}/.well-known/hermod")).await
}

/// Finds the server for `address`'s domain: its discovery document, and
/// a line saying where it is.
async fn discover_address(address: &str) -> anyhow::Result<(Discovery, String)> {
    let (_, domain) = hermod_proto::split_address(address.trim());
    let Some(domain) = domain.filter(|d| !d.is_empty()) else {
        anyhow::bail!("Type your full address, like kim@example.org, or fill in the server.");
    };
    let doc = discover(domain)
        .await
        .with_context(|| format!("Could not find the Hermod server for {domain}"))?;
    let found = format!("Found the server for {domain} at {}.", doc.websocket);
    Ok((doc, found))
}

/// Reads a discovery document from `url`.
pub async fn discover_at(url: &str) -> anyhow::Result<Discovery> {
    let client = crate::transport::http_client()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;
    let response = client.get(url).send().await?.error_for_status()?;
    let doc: Discovery = response
        .json()
        .await
        .context("the answer was not a Hermod discovery document")?;
    if !doc.websocket.starts_with("wss://") && !doc.websocket.starts_with("ws://") {
        anyhow::bail!("the discovery document gives no WebSocket address");
    }
    // The password would go in the clear: only to a test server here.
    if doc.websocket.starts_with("ws://") {
        let host = reqwest::Url::parse(&doc.websocket)
            .ok()
            .and_then(|u| {
                u.host_str()
                    .map(|h| h.trim_matches(['[', ']']).to_lowercase())
            })
            .unwrap_or_default();
        if !is_local_host(&host) {
            anyhow::bail!(
                "the server gives an unencrypted address ({host}), so the app will not connect"
            );
        }
    }
    if doc.protocol != PROTOCOL_VERSION {
        anyhow::bail!(
            "the server uses protocol version {} and this app uses version {PROTOCOL_VERSION}. One of them needs updating",
            doc.protocol
        );
    }
    Ok(doc)
}

/// A missing discovery response need not prevent browser login. For
/// sharing, require an explicit origin even when login might be available.
struct WebPages {
    login: bool,
    share: Option<String>,
}

impl WebPages {
    fn from_discovery(doc: Option<&Discovery>) -> Self {
        Self {
            login: doc.is_none_or(|d| d.web_login),
            share: doc.filter(|d| d.web_login).and_then(|d| d.web.clone()),
        }
    }
}

/// Where to connect for this login, and which web pages it offers.
async fn connect_route(
    login: &Login,
) -> anyhow::Result<(String, Option<QuicDoc>, WebPages, Option<String>)> {
    if !login.server.trim().is_empty() {
        // A server typed in: ask it about QUIC, briefly. Without an answer,
        // the WebSocket alone.
        let ws = server_url(&login.server);
        let doc = match web_base(&ws) {
            // Where to find QUIC and its certificate is only taken from a
            // document that came over https, or from a test server here:
            // over plain http anyone in between could point us elsewhere.
            Some(base) if !trusted_base(&base) => {
                tracing::info!("not asking about QUIC over plain http");
                None
            }
            Some(base) => tokio::time::timeout(Duration::from_secs(3), discover_on(&base))
                .await
                .ok()
                .and_then(Result::ok),
            None => None,
        };
        let web = WebPages::from_discovery(doc.as_ref());
        return Ok((ws, doc.and_then(|d| d.quic), web, None));
    }
    let (doc, found) = discover_address(&login.username).await?;
    let web = WebPages::from_discovery(Some(&doc));
    Ok((doc.websocket, doc.quic, web, Some(found)))
}

/// Whether what a server's web pages at `base` say can be trusted for how
/// to connect: they came over https, or from a test server on this
/// computer or the local network.
fn trusted_base(base: &str) -> bool {
    reqwest::Url::parse(base)
        .is_ok_and(|url| url.scheme() == "https" || url.host_str().is_some_and(is_local_host))
}

/// The WebSocket for `server` as typed, or else for the address's domain.
pub(crate) async fn find_server(
    server: &str,
    address: &str,
    events: &mut (dyn FnMut(Event) + Send),
) -> anyhow::Result<String> {
    if !server.trim().is_empty() {
        return Ok(server_url(server));
    }
    let (doc, found) = discover_address(address).await?;
    events(Event::Say(found));
    Ok(doc.websocket)
}

/// Said when talking to the chosen conversation with none chosen.
pub const NOTHING_SELECTED: &str = "No conversation is selected to talk to. Select one in Hermod, or name it, as in hermod-cli talk Lobby.";

/// Said when replying with no one heard from yet.
pub const NO_ONE_HEARD: &str =
    "No one has talked to you yet since Hermod connected, so there is no one to reply to.";

/// Where talking that names no conversation goes ([`Command::Talk`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TalkMode {
    /// The conversation chosen in the program running Hermod.
    #[default]
    Selected,
    /// The conversation last heard from, so talking answers it; the
    /// chosen one until someone talks.
    LastHeard,
}

/// Where this device's pushes go ([`Command::PushSubscribe`]). Whoever
/// has the endpoint can push to the device, so it is never logged.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushTarget {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

impl std::fmt::Debug for PushTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PushTarget([REDACTED])")
    }
}

/// Whether the admins of this account's server may pass a report on
/// to the admins of another server: the one the reported person is
/// on, or the one that hosts the conversation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportForward {
    /// It stays with this account's server. What the apps start with,
    /// and what a report that does not say is taken as.
    #[default]
    No,
    /// They may, without the reporter's address.
    Allowed,
    /// They may, and the reporter's address goes with it.
    WithName,
}

/// Someone on another server, as they are said aloud: "Kim from
/// example.net".
pub fn said_from(name: &str, domain: &str) -> String {
    format!("{name} from {domain}")
}

/// Whether two people go by the same name, as it is heard: letter case
/// and the space around it do not tell them apart.
pub fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The other server a report concerns, if any: the one `who` (a full
/// address, or a name on this account's server) is on or, for someone on
/// this account's server, the one that hosts the channel `conversation`.
/// `own` is this account's address.
pub fn report_server(own: &str, who: &str, conversation: Option<&Target>) -> Option<String> {
    let own = domain_of(own);
    let elsewhere = |address: &str| domain_of(address).filter(|d| Some(d) != own.as_ref());
    elsewhere(who).or_else(|| match conversation {
        Some(Target::Channel(name)) => elsewhere(name),
        _ => None,
    })
}

/// From the UI to the engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Command {
    EmailAnswer(Hidden),
    Email(hermod_proto::email::Request),
    /// Start talking to a conversation (key or button pressed).
    TalkStart(Target),
    /// Stop talking (key or button let go).
    TalkStop,
    /// Start talking where the [`TalkMode`] says: for a key binding or
    /// script that names no conversation.
    Talk,
    /// Stop talking if a turn is on, else as [`Command::Talk`].
    TalkToggle,
    /// Start talking to the conversation last heard from, whatever the
    /// [`TalkMode`].
    TalkReply,
    /// The conversation chosen in the program running Hermod, where
    /// [`Command::Talk`] goes in [`TalkMode::Selected`]. A script setting
    /// it moves the choice in that program too.
    Select(Option<Target>),
    /// Where [`Command::Talk`] goes.
    SetTalkMode(TalkMode),
    /// Add a channel that exists to the list.
    AddChannel(String),
    /// Make a new public channel and add it: anyone on the server can find
    /// it by its name.
    CreateChannel(String),
    /// Make a new private channel and add it: only those invited can
    /// join, and the server does not know its name.
    CreatePrivateChannel(String),
    /// Make a new channel, public or private, set up as it says once
    /// it is made: its rules, and who is invited.
    NewChannel(NewChannel),
    /// Invite a contact to a channel.
    InviteToChannel {
        channel: String,
        who: String,
    },
    /// Join a waiting invitation (by its id in [`Event::Invitations`]).
    AcceptInvitation(String),
    /// Decline a waiting invitation.
    DeclineInvitation(String),
    /// Join invitations from verified contacts at once, or have every
    /// invitation wait.
    SetAutoJoin(bool),
    /// Play the voice messages from contacts that were missed, oldest
    /// first, when the app connects again; or have them wait. Kept with
    /// the account, off to start with. Talking or
    /// [`Command::StopPlaying`] ends such a run, and what it did not
    /// play to the end stays missed. A channel's voice messages never
    /// play by themselves. Answered with [`Event::PlayMissed`].
    SetPlayMissed(bool),
    /// Read receipts in contact conversations, kept with the account and
    /// off to start with. Reciprocal: on, the contact's devices learn
    /// how far you read and heard, and you see how far they did, if they
    /// have them on too; off, neither. Never in channels, and never
    /// announced. Answered with [`Event::Receipts`].
    SetReceipts(bool),
    /// When this device downloads the voice messages it missed: as it
    /// catches up, or when each is played ([`VoiceAhead`]). On a metered
    /// network ([`Command::SetMetered`]) under [`VoiceAhead::Always`], at
    /// most `cap_mb` megabytes a day ([`MOBILE_CAP_MB`] to start with).
    /// Kept for this device only, off to start with: the app keeps it and
    /// gives it on start.
    SetVoiceAhead {
        when: VoiceAhead,
        cap_mb: u32,
    },
    /// Whether the network this device is on now is metered, such as
    /// mobile data. The desktop never says so.
    SetMetered(bool),
    /// Turn down someone who added you as a contact (by name or address,
    /// from [`Event::ContactRequests`]). They are not told. To accept,
    /// add them back: [`Command::AddContact`].
    DeclineContact(String),
    /// Take no more contact requests or channel invites from a person, or
    /// from everyone on another server. They are not told.
    Block(BlockTarget),
    /// Take them again.
    Unblock(BlockTarget),
    /// Whose contact requests and channel invites reach this account.
    SetInvitesFrom(InvitesFrom),
    /// Make this account local to its server (`on`), or let it reach
    /// other servers again. A local account is not found from another
    /// server and takes nothing from one; it cannot add contacts on
    /// other servers or use a channel other servers can reach. If the
    /// account is in such channels, the engine asks first, naming the
    /// owned channels it keeps and the others it leaves. Return the
    /// exact [`Event::Confirm`] command. Refused when the server's admins set
    /// it. Answered with [`Event::LocalAccount`].
    SetLocalAccount {
        on: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        review: Option<hermod_proto::binding::Id>,
    },
    /// As one of the server's owners: make a pairing ticket, which lets
    /// one other server pair with this one, so that each is on the
    /// other's allow list. It lasts `minutes`, from 1 to 1440, or 30
    /// if none. Answered with [`Event::PairTicket`], or the server says
    /// why not.
    PairTicket {
        #[serde(default)]
        minutes: Option<u32>,
    },
    /// Say whom this account blocks.
    ListBlocked,
    /// Add a channel from a link someone shared.
    JoinLink(String),
    /// Ask before adding a channel from a link: [`Event::Confirm`] says
    /// what the channel is, as in "Join test? A private channel made by
    /// kim@example.org. It is not one of example.org's own channels.",
    /// and yes sends [`Command::JoinLink`]. For a link a person opened,
    /// pasted or typed.
    AskJoinLink(String),
    /// Make a link to a channel, to share: [`Event::ChannelLink`]. For
    /// a private channel it lasts 7 days and lets 25 people in.
    ChannelLink(String),
    /// Give a channel in the lists a name of this account's own, said
    /// and shown before its real one, or take it away with `None`. It
    /// is kept with the account's other settings, on its own devices
    /// only: no server and no other member learns it.
    SetNickname {
        channel: String,
        nickname: Option<String>,
    },
    /// Make a link to a channel that lasts and lets in what `terms`
    /// say. A public channel's link has no such limits.
    CreateChannelLink {
        channel: String,
        terms: LinkTerms,
    },
    /// List a private channel's open invite links:
    /// [`Event::ChannelLinks`].
    ChannelLinks(String),
    /// Revoke one invite link, by the number the list gives it.
    RevokeChannelLink {
        channel: String,
        link: u64,
    },
    /// Revoke every invite link of a channel, as one of its admins.
    RevokeChannelLinks(String),
    /// Ask for a server's public list of channels: this account's own
    /// server's, or that of the domain given. [`Event::PublicChannels`].
    PublicChannels(Option<String>),
    /// Ask the admins of a private channel on a public list to let
    /// this account in. They see its address.
    AskToJoin(String),
    /// Show who waits to join a channel, to one of its admins:
    /// [`Event::JoinRequests`].
    JoinRequests(String),
    /// Answer someone's request to join a channel, as one of its admins:
    /// let them in, with an invitation, or decline. `who` is their
    /// address, from [`Event::JoinRequests`].
    AnswerJoinRequest {
        channel: String,
        who: String,
        let_in: bool,
    },
    /// Add someone as a contact, or add back someone who added us.
    AddContact(String),
    /// Follow a contact link (`hermod://contact/DOMAIN/NAME#TICKET`):
    /// send the account it is for a contact request that carries the
    /// link's ticket, which reaches them whatever requests they take
    /// otherwise. [`Command::AskJoinLink`] with such a link says whom
    /// it is for and asks first.
    AddContactLink(String),
    /// Make, list or revoke this account's contact links.
    ContactLink(ContactLinkAct),
    /// Take a channel or contact off the list. A contact's conversation is
    /// closed for both sides. A channel is left for good, unless this
    /// account is its only Owner among members who stay: then the
    /// engine says so ([`Event::Leaving`]) and leaves nothing.
    Remove(Target),
    /// Ask what leaving a channel means, to ask the user the right
    /// question: [`Event::Leaving`].
    Leaving(String),
    /// Offer to transfer ownership. The recipient must accept.
    Ownership {
        channel: String,
        what: Ownership,
    },
    HandOver {
        channel: String,
        to: String,
    },
    /// Say who is online in a channel.
    Who(String),
    /// Say who can hear a conversation, from its encrypted group
    /// ([`Event::Audience`]).
    WhoCanHear(Target),
    /// The name to show instead of the address: sealed in the account's
    /// profile, shared with contacts and fellow members. Empty for none.
    SetDisplayName(String),
    /// Ask the server's admins to mark the account as a bot, saying what
    /// it does and who runs it (`Some`), or take the mark or the request
    /// away (`None`). Only for programs built on the engine, such as
    /// bridges and voice models: the apps people use offer no way to ask.
    AskBot(Option<String>),
    /// The staff of a channel and its rules, as
    /// [`Event::ChannelStaff`], for an app's channel settings: nothing is
    /// said.
    ChannelStaff(String),
    /// The terminal looks up a public name in the current listing.
    ServerChannel(ServerChannelAction, String),
    /// Resolve the typed name against a deletion receipt or a current
    /// name block in this authenticated staff session.
    ChannelNameBlock {
        name: String,
        blocked: bool,
    },
    /// A form carries the exact public row the user reviewed.
    ListedChannel {
        action: ServerChannelAction,
        reference: hermod_proto::PublicChannelRef,
        revision: u64,
    },
    /// A public channel's capacity override. None restores the server default.
    LimitChannel {
        reference: hermod_proto::PublicChannelRef,
        revision: u64,
        most: Option<u32>,
    },
    /// Make the report a request asks for and give it back in words
    /// ([`Event::ReportReview`]), to read before it is sent. Nothing is
    /// sent.
    ReportReview(ReportRequest),
    /// Send a report to this account's server's admins: what the
    /// request names, copied out as plain text and plain recordings.
    /// Never a signed message: a report proves nothing about who said
    /// what. Only the report last read in review
    /// ([`Command::ReportReview`]) for the same request goes, as it was
    /// read, also after the connection was lost and made again. A
    /// request with no such report is not sent: its report is made and
    /// given back in words ([`Event::ReportReview`]), as for a review.
    Report(ReportRequest),
    /// List the reports that were not sent, which this device keeps as
    /// drafts, read one again before sending it, or delete one
    /// ([`Event::ReportDrafts`]).
    ReportDrafts(ReportDraftAct),
    /// List the reports this account sent ([`Event::SentReports`]).
    SentReports,
    /// Ask the server how many channels of each kind this account made
    /// there and still has, and how many it may have
    /// ([`Event::ChannelLimits`], with `asked` set).
    ChannelLimits,
    /// Take back a report this account sent, by its number in the list
    /// last shown, while the admins have not resolved it.
    WithdrawReport(usize),
    /// As server staff, read, resolve, delete or pass on a report, by
    /// the number [`Event::Admin`] gave it.
    StaffReport {
        number: u32,
        act: ReportAct,
    },
    /// As server staff, warn or suspend an account, keep it out of
    /// public channels, or undo that. `who` is the account's name or
    /// address, or `#N` for whoever report N is about, which also names
    /// that report in the server's record of what the staff did.
    StaffAccount {
        who: String,
        act: AccountAct,
    },
    /// As one of a channel's staff: list, read or delete the reports
    /// members sent to the channel's staff, which this device keeps
    /// ([`Event::ChannelReports`]).
    ChannelReports {
        channel: String,
        act: ChannelReportAct,
    },
    /// Say "To Testers, 4 can hear" when a turn starts (this device's
    /// setting; on unless told otherwise).
    SayListeners(bool),
    /// Always say which server someone on another server is on when
    /// they talk, write or nudge (this device's setting; off unless
    /// told otherwise). Off, it is said the first time in each
    /// conversation, and when two people there share a name.
    SayServers(bool),
    /// Mute a conversation, or not: its messages and nudges are kept but
    /// make no sound and are not spoken.
    SetMuted(Target, bool),
    /// Read a conversation's messages aloud, or not; `None` follows the
    /// app's own setting.
    SetReadAloud(Target, Option<bool>),
    /// How loud a conversation's voices play, in percent (0 to
    /// [`hermod_proto::MAX_VOLUME`], 100 as they come). A contact's is
    /// their voice everywhere, channels included.
    SetVolume(Target, u16),
    /// This computer's own volume for a conversation, in percent, which
    /// counts instead of the account's; `None` follows the account's again.
    SetLocalVolume(Target, Option<u16>),
    /// Pin a conversation to the top of the lists, or not, on every device
    /// of the account.
    SetPinned(Target, bool),
    /// This device's own pin for a conversation, which counts instead of
    /// the account's; `None` follows the account's again.
    SetLocalPinned(Target, Option<bool>),
    /// How the lists are ordered on every device of the account.
    SetSort(SortOrder),
    /// This device's own order, which counts instead of the account's;
    /// `None` follows the account's again.
    SetLocalSort(Option<SortOrder>),
    /// Unread first: after the pinned ones, conversations with anything
    /// unread or missed come first, each group in the order chosen. It
    /// changes the order that counts here: this device's own while it
    /// keeps one, or else the account's.
    SetUnreadFirst(bool),
    /// Mute or unmute a conversation's voices: turns there are dropped
    /// unheard. A contact's is their voice everywhere, channels included.
    SetVoiceMuted(Target, bool),
    /// Hear nobody, or everyone again, on this computer.
    SetDeafened(bool),
    /// Hands-free (VOX) on or off, on this computer: a turn starts when
    /// you speak and ends once you stop.
    SetVox(bool),
    /// From the microphone, with VOX on: you started speaking (true) or
    /// stopped (false).
    VoiceHeard(bool),
    /// From the microphone: this device could not keep up with the
    /// microphone's own processing; true when that is off for the rest of
    /// the turn.
    MicTooSlow(bool),
    /// The microphone and speakers to use, by name from
    /// [`crate::audio::input_devices`] and
    /// [`crate::audio::output_devices`]; `None` for the default. They
    /// change at once, for every Hermod app on this computer.
    UseDevices {
        microphone: Option<String>,
        speakers: Option<String>,
    },
    /// A channel admin's command, or [`Moderate::Show`] for anyone.
    Moderate {
        channel: String,
        what: Moderate,
    },
    /// Hear only this contact; `None` hears everyone again. A channel
    /// is refused: channels are disconnected instead
    /// ([`Command::SetConnected`]).
    Solo(Option<Target>),
    /// Connect a channel, or disconnect it, for the whole account. A
    /// disconnected channel stays in the lists and the account stays a
    /// member; its devices do not open the channel, so nothing comes
    /// from it live, no push wakes a device for it, and the account
    /// does not count among those who can hear. What was said meanwhile
    /// comes from the channel's history when it is connected again. A
    /// contact is refused.
    SetConnected(Target, bool),
    /// Connect every channel, or disconnect every one, as
    /// [`Command::SetConnected`] does one.
    SetAllConnected(bool),
    /// Change how the account listens to its channels, or say how it
    /// does: all channels, one channel at a time or scanning, the scan
    /// list, the priority channel, the hold time, talking back to the
    /// last channel heard, and how a change of channel is announced.
    /// Kept for the whole account. The settings come back as
    /// [`Event::Listening`].
    Listen(ListenAct),
    /// Get a contact's attention, or a channel's for its admins.
    Nudge(Target),
    /// Send a text message. With `reply_to`, it answers that item of the
    /// conversation's history (its number on this device, as
    /// [`crate::history::HistoryItem::id`]): the link travels inside the
    /// sealed message.
    SendMessage {
        to: Target,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<i64>,
    },
    /// Show a conversation's history on this device ([`Event::History`]).
    History(Target),
    /// Play the next missed turn of a conversation, and the ones after it.
    PlayMissed(Target),
    /// Play one voice item of the history.
    PlayItem {
        conversation: Target,
        id: i64,
    },
    /// Play the last turn played again.
    PlayAgain,
    /// Say the server's message of the day again.
    Motd,
    StopPlaying,
    /// Mark a voice item heard, or not: not heard marks its
    /// conversation unread from it, on every device of the account.
    MarkHeard {
        conversation: Target,
        id: i64,
        heard: bool,
    },
    /// Mark every conversation read and heard, or one, on every device
    /// of the account. It can be undone for 10 seconds
    /// ([`Command::UndoMark`]).
    MarkRead(Option<Target>),
    /// Mark a conversation unread from item `id`, or from its newest
    /// item from someone else, on every device of the account.
    MarkUnread {
        conversation: Target,
        id: Option<i64>,
    },
    /// Undo the last [`Command::MarkRead`], within 10 seconds of it.
    UndoMark,
    /// The conversation the person has in front of them, and the app in
    /// the foreground; `None` when none is. What is in it is read, and
    /// what comes to it while it is.
    Viewing(Option<Target>),
    /// The app showed or read aloud in full the text item `id`: it is
    /// read.
    ReadItem {
        conversation: Target,
        id: i64,
    },
    /// The app went to the background (`true`) or came back: what was
    /// read and heard is saved for the account's other devices at once.
    Background(bool),
    /// Delete an item from this device; with `everywhere`, from the server
    /// too (one's own, or anyone's for a channel's admins).
    DeleteItem {
        conversation: Target,
        id: i64,
        everywhere: bool,
    },
    /// React to an item with an emoji or a short word (`on`), or take the
    /// reaction back: everyone in the conversation sees it.
    React {
        conversation: Target,
        id: i64,
        emoji: String,
        on: bool,
    },
    /// Delete a conversation's history from this device, or every one's.
    ClearHistory(Option<Target>),
    /// How long the server keeps a conversation's history: a contact's for
    /// both sides (the lower setting wins), a channel's for its admins.
    SetRetention(Target, Retention),
    /// How long the server keeps this account's history, in every
    /// conversation: **Keep on the server for**, one of [`KEEP_CHOICES`]
    /// within what the server keeps at most. [`Event::Keep`] answers, on
    /// every device of the account.
    SetKeep(Retention),
    /// How much this device keeps.
    HistoryLimits(Limits),
    SetStatus(Status),
    /// This device has been idle a while (`true`), or is in use again: the
    /// others see it as away while idle, if the account is available. Busy
    /// and invisible stay as they are. The app decides when, from how long
    /// nobody has used the computer.
    SetIdle(bool),
    /// Wake this device by push while it is not connected (UnifiedPush or
    /// Web Push): `endpoint` from the push distributor, `p256dh` and
    /// `auth` base64url, as in Web Push. Give it each time the app
    /// starts, before or after logging in. The engine then watches every
    /// room it opens, so talk there wakes the device, and the server
    /// pushes when the inbox gets something. Needs a kept login.
    PushSubscribe(PushTarget),
    /// No more pushes to this device.
    PushUnsubscribe,
    /// Show the safety words to compare with a contact, or with a member
    /// of a channel by address ([`Event::SafetyWords`]).
    SafetyWords(String),
    /// Mark a contact or a channel member verified, or not, after
    /// comparing safety words.
    SetVerified(String, bool),
    /// Take a verified contact's or member's new keys, letting their audio
    /// through.
    AcceptKeys(String),
    /// On a device the account already has: link the new device that shows
    /// this code.
    LinkDevice(String),
    /// On a device that is not linked: start the account over with new
    /// keys. Other devices then need linking again, and saved lists are
    /// lost.
    StartOver,
    ReviewDeletion,
    ConfirmAccount(u32),
    CancelAccount,
    EraseCopy(u32),
    ReviewClosure(String),
    ConfirmClosure(u32),
    CancelClosure(u32),
    /// New account keys, kept lists: for a lost or stolen device. Every
    /// other device is logged out and must be linked again.
    ChangeKeys,
    /// Make a new recovery key; the old one stops working.
    SetUpRecovery,
    /// Get the account's keys back with a recovery key, on a device that
    /// is not linked.
    Recover(Hidden),
    /// An account request that needs no bookkeeping here, such as
    /// administration or push settings. [`ClientMessage::ForgetDevice`]
    /// logs out for good: this device's keys are deleted when the session
    /// ends.
    Send(ClientMessage),
    /// The code [`Event::SecondFactorNeeded`] asked for: one from the
    /// authenticator app, or a backup code. [`Command::Quit`] gives the
    /// login up instead.
    SecondFactor(Hidden),
    /// Change the account's password, proving the current one. Both stay
    /// on this device (the change is an OPAQUE login and registration);
    /// [`Event::PasswordChanged`] follows, or a message saying why not.
    ChangePassword {
        current: Hidden,
        new: Hidden,
    },
    /// Gives this session's login back to the server, keeping this
    /// device's keys: for a session that was not to be remembered, on
    /// leaving. The keys are shared with remembered sessions of the account
    /// on this computer, so they must not go.
    GiveBackLogin,
    /// Set the diagnostic log's level in the program running Hermod,
    /// until it next starts: how a terminal command reaches Hermod
    /// running in the background.
    Log(crate::logs::Level),
    Quit,
    /// A command from a program connected through the control socket. The
    /// control socket wraps every command it passes on in this, so a talk
    /// turn a script starts can be told from one started here; a program
    /// cannot unwrap it to pass as the one running Hermod.
    Scripted(Box<Command>),
}

/// Whose contact requests and channel invites reach an account. The app
/// applies it, not the server, which does not know who the account's
/// contacts are: what does not pass is dropped, and its sender is not
/// told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvitesFrom {
    /// Anyone, on this server or another.
    #[default]
    Anyone,
    /// Only people on the account's own server.
    Server,
    /// Only the account's contacts: channel invites from them, and no
    /// contact requests.
    Contacts,
}

impl InvitesFrom {
    pub const ALL: [InvitesFrom; 3] = [
        InvitesFrom::Anyone,
        InvitesFrom::Server,
        InvitesFrom::Contacts,
    ];

    /// The word commands name it by.
    pub fn name(self) -> &'static str {
        match self {
            InvitesFrom::Anyone => "anyone",
            InvitesFrom::Server => "server",
            InvitesFrom::Contacts => "contacts",
        }
    }

    pub fn named(word: &str) -> Option<InvitesFrom> {
        InvitesFrom::ALL
            .into_iter()
            .find(|from| from.name().eq_ignore_ascii_case(word.trim()))
    }

    /// How a list of choices names it.
    pub fn label(self) -> &'static str {
        match self {
            InvitesFrom::Anyone => "Anyone",
            InvitesFrom::Server => "People on my server",
            InvitesFrom::Contacts => "My contacts",
        }
    }

    /// What is said when it is chosen.
    pub fn said(self) -> &'static str {
        match self {
            InvitesFrom::Anyone => {
                "Contact requests and channel invites now reach you from anyone."
            }
            InvitesFrom::Server => {
                "Contact requests and channel invites now reach you only from people on your server. Others are dropped, and their senders are not told."
            }
            InvitesFrom::Contacts => {
                "Channel invites now reach you only from your contacts, and contact requests from nobody. Others are dropped, and their senders are not told."
            }
        }
    }
}

/// How someone blocked reads in a list: their address, or "everyone at
/// example.net" for a server.
pub fn blocked_lines(people: &[String], domains: &[String]) -> Vec<String> {
    people
        .iter()
        .cloned()
        .chain(domains.iter().map(|domain| format!("everyone at {domain}")))
        .collect()
}

/// Why someone on another server cannot be added, or a channel there
/// cannot be joined: "You cannot add kim@example.net: your server does not
/// talk to example.net."
pub fn cannot_add_text(address: &str, problem: hermod_proto::LookupProblem) -> String {
    use hermod_proto::LookupProblem;
    let domain = hermod_proto::split_address(address).1.unwrap_or_default();
    match problem {
        LookupProblem::NotFederating => {
            format!("You cannot add {address}: your server does not talk to {domain}.")
        }
        LookupProblem::Refused => {
            format!("You cannot add {address}: {domain} does not talk to your server.")
        }
        LookupProblem::Unreachable => {
            format!("You cannot add {address}: {domain} could not be reached. Try again later.")
        }
        LookupProblem::LocalAccount => {
            format!("Your account is local to its server, so it cannot reach {address}.")
        }
    }
}

/// A channel's name and, for one on another server, that server. A
/// channel on the account's own server is kept by its name alone, one
/// on another server by its whole address, `#General@example.org`.
pub fn channel_parts(name: &str) -> (&str, Option<&str>) {
    match hermod_proto::split_channel(name) {
        Some((local, domain)) => (local, Some(domain)),
        None => (name, None),
    }
}

/// A channel as it is listed and said: "General on example.org" for one
/// on another server, its name alone for one on this account's own.
pub fn channel_words(name: &str) -> String {
    match channel_parts(name) {
        (local, Some(domain)) => format!("{local} on {domain}"),
        _ => name.to_string(),
    }
}

/// A conversation as it is said: a channel as [`channel_words`] has it,
/// a contact by name.
pub fn target_words(target: &Target) -> String {
    match target {
        Target::Channel(name) => channel_words(name),
        Target::Contact(name) => name.clone(),
    }
}

/// Why nothing reaches a conversation that the server of `hub` hosts:
/// "example.org is not answering".
pub fn hub_problem_words(hub: &str, problem: hermod_proto::LookupProblem) -> String {
    use hermod_proto::LookupProblem;
    match problem {
        LookupProblem::NotFederating => format!("your server does not talk to {hub}"),
        LookupProblem::Refused => format!("{hub} does not talk to your server"),
        LookupProblem::Unreachable => format!("{hub} is not answering"),
        LookupProblem::LocalAccount => "your account is local to its server".to_string(),
    }
}

/// What is said, once, when the server that hosts conversations cannot
/// be reached: `name` is the conversation there, if there is only one.
pub fn hub_lost_text(
    hub: &str,
    name: Option<&str>,
    problem: hermod_proto::LookupProblem,
) -> String {
    use hermod_proto::LookupProblem;
    match (problem, name) {
        (LookupProblem::Unreachable, Some(name)) => {
            format!("Cannot reach {hub}. {name} will come back when it does.")
        }
        (LookupProblem::Unreachable, None) => {
            format!("Cannot reach {hub}. Your conversations there will come back when it does.")
        }
        (problem, Some(name)) => format!(
            "{name} cannot be opened: {}.",
            hub_problem_words(hub, problem)
        ),
        (problem, None) => format!(
            "Your conversations on {hub} cannot be opened: {}.",
            hub_problem_words(hub, problem)
        ),
    }
}

/// What a history list shows where the server that hosts a conversation
/// had to drop messages for this account's server: "Some messages in
/// General from 14:02 to 14:40 may be missing: example.net could not be
/// reached."
pub fn gap_text(conversation: &str, from: i64, to: i64, domain: &str) -> String {
    format!(
        "Some messages in {conversation} from {} to {} may be missing: {domain} could not be reached.",
        crate::history::when(from),
        crate::history::when(to)
    )
}

/// How an invitation to a channel reads: "Invitation from
/// kim@example.net, who is not a contact, to Lobby.", or "Kim invites you
/// to Lobby." from a contact.
pub fn invitation_text(invitation: &InvitationInfo) -> String {
    let channel = &channel_words(&invitation.channel);
    // What the channel is, so that one name is not taken for another:
    // whose it is, and who made it.
    let about = if invitation.on.is_empty() {
        String::new()
    } else {
        format!(
            " {}",
            channel_about(
                invitation.private,
                invitation.maker.as_deref(),
                &invitation.on
            )
        )
    };
    if invitation.contact {
        return format!("{} invites you to {channel}.{about}", invitation.from);
    }
    let from = if invitation.address.is_empty() {
        &invitation.from
    } else {
        &invitation.address
    };
    format!("Invitation from {from}, who is not a contact, to {channel}.{about}")
}

/// What a channel is, said before someone joins it: "One of
/// example.org's public channels.", or "A private channel made by
/// kim@example.org. It is not one of example.org's own channels." A
/// public channel is its server's, by name. A private one is
/// whoever's made it, and can have any name, a public channel's too.
/// `maker` is the address of who made it, if that is known, and
/// `domain` the server the channel is on.
pub fn channel_about(private: bool, maker: Option<&str>, domain: &str) -> String {
    if !private {
        return format!("One of {domain}'s public channels.");
    }
    match maker {
        Some(maker) => {
            format!("A private channel made by {maker}. It is not one of {domain}'s own channels.")
        }
        None => format!("A private channel. It is not one of {domain}'s own channels."),
    }
}

/// What is asked before a channel link is joined: "Join test? A private
/// channel made by kim@example.org. It is not one of example.org's own
/// channels." Who made it is what the link says.
pub fn link_question(link: &hermod_proto::ChannelLink) -> String {
    format!(
        "Join {}? {}",
        one_line(&link.name, 64),
        channel_about(
            link.key.is_some(),
            link.maker.as_deref().map(|m| one_line(m, 320)).as_deref(),
            &link.domain
        )
    )
}

/// The server someone is on, for blocking everyone there: none for an
/// address without one.
pub fn domain_of(address: &str) -> Option<String> {
    hermod_proto::split_address(address)
        .1
        .map(str::to_ascii_lowercase)
}

/// An invitation to a channel, waiting for an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvitationInfo {
    /// What to answer it by.
    pub id: String,
    /// Who sent it.
    pub from: String,
    /// The sender's full address, name@domain, to block them by.
    #[serde(default)]
    pub address: String,
    pub channel: String,
    pub private: bool,
    /// The sender is in your contacts.
    pub contact: bool,
    /// The sender is a contact you verified, and the invitation is signed
    /// with the key you verified for them.
    pub verified: bool,
    /// The address of the account that made the channel, as the sender
    /// says: a claim, shown before joining. The channel's staff list
    /// says who did once it is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    /// The domain of the server the channel is on.
    #[serde(default)]
    pub on: String,
}

/// Someone who added you as a contact, waiting for you to accept (add
/// them back) or decline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactRequestInfo {
    /// What commands name them by.
    pub name: String,
    /// Their full address, name@domain, as shown to people.
    pub address: String,
    /// The name they chose to be shown by, once they shared it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// When they added you (Unix time).
    pub since: u64,
}

/// A label for everyday use. Keep full identities for commands and trust checks.
/// With no signed-in account there is no safe domain to omit.
pub fn person_for<'a>(address: &'a str, account: &str) -> &'a str {
    let (name, domain) = hermod_proto::split_address(address);
    match (domain, hermod_proto::split_address(account).1) {
        (Some(server), Some(home))
            if !name.is_empty() && hermod_proto::same_domain(server, home) =>
        {
            name
        }
        _ => address,
    }
}

impl ContactRequestInfo {
    /// How it reads in a list: "Jill Ticket (jill@example.org)", or the
    /// address alone.
    pub fn who(&self) -> String {
        self.who_for("")
    }

    pub fn who_for(&self, account: &str) -> String {
        let address = person_for(&self.address, account);
        match &self.display_name {
            Some(shown) => format!("{shown} ({address})"),
            None => address.to_string(),
        }
    }
}

/// What server staff do to a channel ([`Command::ServerChannel`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerChannelAction {
    /// Close it for everyone.
    Close,
    /// Suspend the channel until staff lift the hold.
    Suspend(String),
    /// Lift its suspension.
    Unsuspend,
    Lift(usize),
    Delist(bool),
    LockJoins(bool),
}

impl ServerChannelAction {
    fn change(self, view: hermod_proto::StaffView<'_>) -> Option<hermod_proto::ChannelAction> {
        use hermod_proto::{ChannelAction, StaffView};
        let holds = match view {
            StaffView::Public(h) | StaffView::PrivateCase(h) => h,
            StaffView::EvidenceOnly => return None,
        };
        let action = match self {
            Self::Suspend(reason) => ChannelAction::Suspend { reason },
            Self::Close => ChannelAction::Delete { confirmed: true },
            Self::Unsuspend if holds.len() == 1 => ChannelAction::Lift {
                hold: holds[0].hold,
            },
            Self::Unsuspend => return None,
            Self::Lift(n) => ChannelAction::Lift {
                hold: holds.get(n.checked_sub(1)?)?.hold,
            },
            Self::Delist(suppressed) => ChannelAction::Delist { suppressed },
            Self::LockJoins(locked) => ChannelAction::LockJoins { locked },
        };
        action.permitted_in(view).then_some(action)
    }
}

/// One of a channel's staff ([`Event::ChannelStaff`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaffMember {
    pub address: String,
    /// As the user knows them: a contact's name, or the address.
    pub name: String,
    pub level: hermod_proto::moderation::Level,
}

/// From the engine to the UI.
// A history item travels whole, as the apps keep it: boxing it would
// change every app for a few bytes per event.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    EmailPrompt(email::EmailPrompt),
    Email(hermod_proto::email::Event),
    /// Logged in. `server` is the WebSocket URL connected to; `role` is
    /// this account's place on the server's staff, if any: offer what it
    /// may do ([`AdminRequest::needs`]).
    Connected {
        name: String,
        address: String,
        server: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<ServerRole>,
        /// Over QUIC; false for the WebSocket fallback.
        quic: bool,
        /// Whether the server has its web pages (the account and admin
        /// pages, logging in through the browser): offer them only then.
        #[serde(default = "crate::yes")]
        web: bool,
        /// Logged in again by itself after the connection was lost
        /// ([`Event::Reconnecting`]): the session carries on, so nothing
        /// is set up anew or moved.
        #[serde(default)]
        resumed: bool,
    },
    /// The connection to the server was lost, or the server is
    /// restarting. The session is kept: the engine connects and logs in
    /// again by itself, for as long as it runs, and `Connected` with
    /// `resumed` follows once it is back. Until then, talking and
    /// everything else that needs the server is refused.
    Reconnecting,
    /// The server gave this device a token to log in with next time. Keep
    /// it somewhere safe, such as the system keyring.
    DeviceToken(Hidden),
    /// Our own status, as set from this or another of our devices.
    OwnStatus(Status),
    /// Our own display name, as set from this or another of our devices.
    OwnProfile {
        display_name: String,
    },
    /// Whether the server's admins marked our account as a bot, and
    /// whether it asked and waits ([`Command::AskBot`]).
    OwnBot {
        bot: bool,
        pending: bool,
    },
    /// Who can hear a conversation, from its encrypted group: each account
    /// with a device in it that checks out, you left out; `online`, how
    /// many others are online there now; `strangers`, in a contact's
    /// conversation, anyone in its group besides the two of you.
    Audience {
        conversation: Target,
        hearers: Vec<Hearer>,
        online: u32,
        strangers: Vec<String>,
        /// Members of a channel who disconnected it, as the app calls
        /// them: they are not among `hearers`, and hear nothing said
        /// there until they connect it again.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        disconnected: Vec<String>,
        /// Members of a channel who are in it now and play another
        /// channel on every device they have there: they are not among
        /// `hearers`, and what is said is kept for them as a missed
        /// voice message.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        elsewhere: Vec<String>,
    },
    /// Something important enough to stop and tell the user, as in a
    /// message box: someone who should not be is in a conversation, or
    /// someone new and unverified joined one before talking there.
    Warning(String),
    /// This account's place on the server's staff changed while logged in.
    AdminChanged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<ServerRole>,
    },
    /// For server staff: what their role lets them see. Waiting sign-ups,
    /// accounts and bot requests for admins and owners; the server's
    /// settings (which only owners change); reports and blocked channel
    /// names for every role.
    Admin {
        pending: Vec<PendingSignup>,
        accounts: Vec<AccountInfo>,
        /// Accounts asking to be marked as bots, with what each does.
        bots: Vec<PendingBot>,
        settings: hermod_proto::ServerSettings,
        /// Case summaries and continuing suspension receipts, oldest first.
        #[serde(default)]
        reports: Vec<hermod_proto::CaseSummary>,
        /// This device's number for each of `reports`, which stays the
        /// report's own while the app runs ([`Command::StaffReport`]).
        #[serde(default)]
        report_numbers: Vec<u32>,
        /// Open reports the server did not send: they did not fit.
        #[serde(default)]
        more_reports: u32,
        #[serde(default)]
        blocked_names: Vec<String>,
        /// The domain of this account's server, which the reports are
        /// for: one about someone on another is said so.
        #[serde(default)]
        domain: String,
    },
    /// A separately authorized read of one report.
    CaseDetail {
        /// A control socket reader, assigned locally. Never accepted on the wire.
        #[serde(skip)]
        reader: Option<u64>,
        number: u32,
        detail: Box<hermod_proto::CaseDetail>,
    },
    /// The current public channels on this server.
    ServerChannels(Vec<hermod_proto::ServerChannel>),
    /// A channel's staff, owners first, and its rules in words as
    /// `channel info` says them: answer to [`Command::ChannelStaff`], and
    /// again whenever the staff change.
    ChannelStaff {
        channel: String,
        staff: Vec<StaffMember>,
        summary: String,
        /// Desktop editing only. An empty value means no welcome is
        /// set. None means the editor must not offer an empty replacement.
        #[serde(skip)]
        welcome: Option<String>,
    },
    /// The server's name as its owners set it, if they did: at login and
    /// when it changes.
    ServerName(Option<String>),
    /// The server's talk time limit, in seconds, at login. A channel
    /// made here can only set a shorter one.
    ServerTalkLimit(u32),
    /// The conversation lists, in display order: channels, then contacts
    /// with Echo first; in each, the pinned first, then the rest as
    /// [`Event::Sort`] says.
    Lists {
        channels: Vec<ChannelInfo>,
        contacts: Vec<ContactInfo>,
    },
    /// Invitations to channels waiting to be joined or declined,
    /// whether those from verified contacts join at once, and whose
    /// invitations and contact requests reach this account at all.
    Invitations {
        waiting: Vec<InvitationInfo>,
        auto_join: bool,
        from: InvitesFrom,
    },
    /// The people and the servers this account takes no contact requests
    /// or channel invites from: when logged in, if there are any, and
    /// whenever the list changes. Addresses are `name@domain`.
    Blocked {
        people: Vec<String>,
        domains: Vec<String>,
    },
    /// People who added you as a contact and wait for an answer.
    ContactRequests {
        waiting: Vec<ContactRequestInfo>,
    },
    /// Deafened, or not: when logged in, and whenever it changes.
    Deafened(bool),
    /// Hands-free (VOX) on, or not: when logged in, and whenever it
    /// changes.
    Vox(bool),
    /// How the lists are ordered: the account's order, and this device's
    /// own, which counts instead when set. When the lists first come, and
    /// whenever either changes.
    Sort {
        account: SortOrder,
        here: Option<SortOrder>,
        /// Unread first, as it counts here.
        #[serde(default)]
        unread_first: bool,
    },
    /// A link to a channel, to copy or show. For a private channel
    /// it holds the channel's key and a join ticket, and `about` says
    /// how long it lasts and how many people it lets in.
    ChannelLink {
        channel: String,
        link: String,
        /// Same ticket, directly in the app. Only present alongside a private web link.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app_link: Option<String>,
        private: bool,
        about: String,
    },
    /// A private channel's open invite links, with `lines` to say
    /// or show: all of them for one of its admins or owners, otherwise
    /// those this account made. Never a link itself.
    ChannelLinks {
        channel: String,
        links: Vec<hermod_proto::TicketInfo>,
        lines: Vec<String>,
    },
    /// A new contact link, to copy or show: whoever holds it can send
    /// this account a contact request. `about` says how long it lasts
    /// and how many people it lets do that.
    ContactLink {
        link: String,
        about: String,
    },
    /// A new pairing ticket of this account's server, to copy or show,
    /// this once: whoever holds it can pair one server with this one
    /// ([`Command::PairTicket`]). `about` says when it ends and what to
    /// do with it.
    PairTicket {
        ticket: String,
        about: String,
    },
    /// This account's open contact links, with `lines` to say or show.
    /// Never a link itself.
    ContactLinks {
        links: Vec<hermod_proto::TicketInfo>,
        lines: Vec<String>,
    },
    /// A server's public list of channels, with `lines` to say or show:
    /// this account's own server's when `domain` is `None`. A public
    /// channel is joined by its name ([`Command::AddChannel`]); an
    /// private one that takes `requests` is asked for
    /// ([`Command::AskToJoin`]). `more` says the server has more
    /// channels than it lists at once.
    PublicChannels {
        domain: Option<String>,
        channels: Vec<hermod_proto::ListedChannel>,
        more: bool,
        lines: Vec<String>,
    },
    /// Whether this account is local to its server, `domain`: other
    /// servers are told nothing of it, and it reaches none. `locked`
    /// says the server's admins set it, so [`Command::SetLocalAccount`]
    /// is refused. Sent after login when the account is local, and when
    /// it changes; an app that was not sent it has an account that is
    /// not local. [`local_account_words`] says it.
    LocalAccount {
        on: bool,
        locked: bool,
        domain: String,
    },
    /// Whether missed voice messages from contacts play by themselves
    /// when the app connects again ([`Command::SetPlayMissed`]): sent
    /// after login, and when it changes on any device of the account.
    PlayMissed(bool),
    /// Whether read receipts are on ([`Command::SetReceipts`]): sent after
    /// login, and when it changes on any device of the account.
    Receipts(bool),
    /// The engine did not do what a command asked, and asks first:
    /// `question` is put to the user, and `command` is sent if they say
    /// yes. Nothing is sent otherwise. A private channel whose name
    /// a public channel of this account's server has is asked about
    /// this way: "There is already a public channel called test on this
    /// server. Use the name anyway?"
    Confirm {
        question: String,
        command: Box<Command>,
    },
    /// Numbered only on this device, bound to the exact signed offer.
    OwnershipOffered {
        channel: String,
        number: usize,
        text: String,
    },
    StaffClosure {
        number: u32,
        question: String,
    },
    AccountReview {
        number: u32,
        question: String,
    },
    EraseCopy {
        number: u32,
        question: String,
    },
    /// What leaving a channel means, in answer to [`Command::Leaving`],
    /// or to [`Command::Remove`] when this account must first make
    /// someone else its Owner or delete it.
    Leaving(LeaveInfo),
    /// Who waits to join a channel this account is an admin or owner
    /// of, with `lines` to say or show. Sent when it changes, and, with
    /// `asked`, in answer to [`Command::JoinRequests`]. Each new
    /// request is also said once ([`Event::Say`]).
    JoinRequests {
        channel: String,
        waiting: Vec<JoinRequestInfo>,
        lines: Vec<String>,
        #[serde(default)]
        asked: bool,
    },
    /// Something to tell the user, shown in the activity log and spoken.
    Say(String),
    /// A report as it would be sent, in words, for the person to read:
    /// answer to [`Command::ReportReview`]. [`Command::Report`] with
    /// `request` sends it.
    ReportReview {
        request: ReportRequest,
        text: String,
    },
    /// The reports this device keeps for the staff of `channel`, oldest
    /// first: answer to [`Command::ChannelReports`].
    ChannelReports {
        channel: String,
        reports: Vec<ChannelReportShown>,
    },
    /// The reports that were not sent, which this device keeps as
    /// drafts, oldest first: whenever they change, and with `asked`
    /// as the answer to [`ReportDraftAct::List`].
    ReportDrafts {
        drafts: Vec<ReportDraftShown>,
        asked: bool,
    },
    /// A report for the staff of `channel` arrived and is kept. The
    /// engine says so, once for those that arrive together.
    ChannelReportArrived {
        channel: String,
    },
    /// How many channels of each kind this account made on its server
    /// and still has, and how many it may have, with a line for each
    /// kind. The engine asks when it logs in and when one of the
    /// account's channels is made or deleted; `asked` says the person
    /// asked ([`Command::ChannelLimits`]), so a terminal shows the lines.
    ChannelLimits {
        public: hermod_proto::ChannelPool,
        private: hermod_proto::ChannelPool,
        lines: Vec<String>,
        asked: bool,
    },
    /// The reports this account sent, newest first, and a line for each:
    /// answer to [`Command::SentReports`].
    SentReports {
        reports: Vec<hermod_proto::SentReport>,
        lines: Vec<String>,
    },
    /// A conversation's encryption is set up on this device: talk in it
    /// is sealed so only its members' devices can listen.
    Secured(Target),
    /// Whether we are in a talk turn: from asking for the floor until we
    /// let go, are refused, or are cut off. The floor being granted plays a
    /// tone instead. `to` is the conversation the turn is (or was to be)
    /// in; `scripted` says a program connected through the control socket
    /// asked for it, not the program running Hermod.
    Talking {
        on: bool,
        to: Option<Target>,
        scripted: bool,
    },
    /// Where talking that names no conversation goes: the mode, the
    /// conversation chosen in the program running Hermod, and the one
    /// last heard from. Sent when any of them changes.
    TalkTargets {
        mode: TalkMode,
        selected: Option<Target>,
        last_heard: Option<Target>,
        /// The channel the push-to-talk key talks to now in place of
        /// the selected conversation: one a voice plays from, or was
        /// just heard from, while the account scans or talks back to
        /// the last channel heard. It comes before `mode`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held: Option<Target>,
    },
    /// How the account listens to its channels ([`Command::Listen`]),
    /// with channels as the lists name them. Sent when it changes, and
    /// once the account's settings are read.
    Listening {
        mode: ListenMode,
        scan: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<String>,
        /// The hold time in seconds.
        hold: u8,
        talk_back: bool,
        announce: SwitchAnnounce,
    },
    /// This device is not linked to the account yet. Show `code`, to be
    /// typed on a device the account has ([`Command::LinkDevice`]), or
    /// offer to start over ([`Command::StartOver`]).
    NeedsLink {
        code: String,
    },
    /// This device has the account's keys now.
    Linked,
    /// A new recovery key, to show the user once so they write it down:
    /// its words, with a space between.
    RecoveryKey {
        words: Hidden,
    },
    /// A login link for another device, as asked for with
    /// `Command::Send(ClientMessage::LoginLink)`: to show as a QR code for
    /// a phone to scan. It works once, within `seconds`; anyone who has it
    /// can log in as this account.
    LoginLink {
        link: Hidden,
        seconds: u32,
    },
    /// A new device of the account waits to be linked: ask for its code.
    LinkRequested,
    /// The words to compare with a contact, by voice or in person: two
    /// rows of words, one for each of the two accounts, in the same order
    /// on both sides.
    SafetyWords {
        /// A contact's name, or a channel member's address.
        contact: String,
        /// Not a contact: a member of a channel, verified from **Who can
        /// hear**.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        member: bool,
        words: Vec<SafetyRow>,
    },
    /// Someone's keys changed: a contact's, by name, or, with `channel`,
    /// a channel member's, by address, said once for each channel they
    /// are in. If they were verified, their audio is held until
    /// [`Command::AcceptKeys`].
    KeysChanged {
        contact: String,
        verified: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
    },
    /// The server turned the login down; `Closed` follows with the reason.
    /// What that means for a saved login is in the [`Refusal`].
    LoginRefused(Refusal),
    /// Someone nudged us, or a channel we are in.
    Nudged {
        conversation: Target,
        from: String,
    },
    /// Worth a desktop or phone notification, for an app not in front: a
    /// message, a reaction to ours, a nudge, a contact request or an
    /// invitation. Never for a muted conversation, nor while busy. What
    /// it says is said or shown as usual too.
    Notify {
        title: String,
        body: String,
    },
    /// The server's key for push (VAPID, base64url), to give the push
    /// distributor; `None` when the server sends no pushes. After each
    /// login.
    PushKey(Option<String>),
    /// A history item came or changed: a message (`live` when it just
    /// came, to be read out), a turn heard, missed or played.
    Item {
        conversation: Target,
        item: HistoryItem,
        live: bool,
    },
    /// A conversation's history on this device, oldest first.
    History {
        conversation: Target,
        items: Vec<HistoryItem>,
    },
    /// A history item is gone, by its id here.
    ItemRemoved {
        conversation: Target,
        id: i64,
    },
    /// Turns waiting to be played, per conversation.
    Missed(Vec<(Target, u32)>),
    /// Text messages not read yet, per conversation: not read on any of
    /// the account's devices.
    Unread(Vec<(Target, u32)>),
    /// From the server's admins, to everyone.
    Announcement {
        text: String,
        at: i64,
    },
    /// A warning from the server's admins, to this account alone. It
    /// comes once.
    AdminWarning {
        text: String,
        at: i64,
    },
    /// The server's message of the day, if any.
    Motd(Option<String>),
    /// How long the server keeps this account's history, as it asked
    /// (**Keep on the server for**), and the most the server keeps (`most`),
    /// which the choices stay within ([`keep_choices`]). At login, and
    /// with `changed` when this or another device of the account changed
    /// it: the apps say so then ([`keep_changed`]).
    Keep {
        keep: Retention,
        most: Retention,
        changed: bool,
    },
    /// How long the server keeps a conversation's history: when its
    /// room opens, and with `changed` when its setting changed, which
    /// the apps say then.
    Retention {
        conversation: Target,
        retention: Retention,
        changed: bool,
    },
    /// The account a sign-up made waits for an admin to approve it; the
    /// session ends (`Closed` follows).
    SignupPending {
        address: String,
    },
    /// This account's password was changed from here. Other devices are
    /// logged out; a new device token comes as [`Event::DeviceToken`].
    /// Every app says [`PASSWORD_CHANGED`].
    PasswordChanged,
    /// The password was right, and the account has a second factor on:
    /// ask for a code and answer with [`Command::SecondFactor`]. `totp`
    /// says an authenticator app is on (else only backup codes work, as
    /// for an account with passkeys alone, which can also log in through
    /// the browser). `problem` says what was wrong with the code before.
    SecondFactorNeeded {
        totp: bool,
        problem: Option<String>,
    },
    /// An answer about the account's second factors, to a
    /// [`ClientMessage::Security`] request sent with [`Command::Send`]. A
    /// new authenticator app's secret and backup codes come here only, so
    /// they are shown, not spoken into the activity log.
    Security(SecurityEvent),
    /// The account's devices that stay logged in, newest first.
    Devices(Vec<DeviceInfo>),
    /// A server invitation was made: `code` and `link` are shown this once.
    /// `scripted` when a program connected through the control socket
    /// asked for it: the socket gives it to that program alone.
    InviteCreated {
        invite: InviteInfo,
        code: String,
        link: String,
        #[serde(default)]
        scripted: bool,
    },
    /// The server invitations this account may see.
    Invites(Vec<InviteInfo>),
    /// The session is over; the text says why.
    Closed(String),
}

/// Whether `msg` asks the server for a new server invitation.
fn asks_invite(msg: &ClientMessage) -> bool {
    matches!(
        msg,
        ClientMessage::Invite {
            request: hermod_proto::InviteRequest::Create { .. }
        }
    )
}

/// An invitation from the server, with its maker's name on one line.
fn clean_invite(invite: InviteInfo) -> InviteInfo {
    InviteInfo {
        by: invite.by.map(|b| one_line(&b, MAX_SERVER_TEXT)),
        ..invite
    }
}

/// How a device reads in a list: "Kim's laptop (this device), logged in
/// 1 Dec 09:00, last used 14:05".
pub fn describe_device(d: &DeviceInfo) -> String {
    let mut text = d.name.clone();
    if d.this_device {
        text.push_str(" (this device)");
    }
    text.push_str(&format!(
        ", logged in {}",
        crate::history::when(d.created_at)
    ));
    if let Some(seen) = d.last_seen {
        text.push_str(&format!(", last used {}", crate::history::when(seen)));
    }
    text
}

/// How an invite reads in a list: "Invite 3: 1 use left, expires
/// 17 Dec 14:05, created by Kim".
pub fn describe_invite(i: &InviteInfo) -> String {
    let left = if i.uses_left == 1 {
        "1 use left".to_string()
    } else {
        format!("{} uses left", i.uses_left)
    };
    let by = match &i.by {
        Some(by) => format!(", created by {by}"),
        None => ", created on the server".to_string(),
    };
    format!(
        "Invite {}: {left}, expires {}{by}",
        i.id,
        crate::history::when(i.expires_at)
    )
}

/// Why the server turned a login down, as far as a saved login goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// The password, or the saved login or link, is not (or no longer)
    /// good: a saved login is forgotten.
    Invalid,
    /// Something only a person can change: the account is disabled or
    /// waits for an admin, or this version is too old for the server. A
    /// saved login is kept, but trying again by itself does not help.
    Blocked,
    /// For now: too many attempts or connections, the server busy or
    /// failing, a login that took too long. A saved login is kept; trying
    /// again later may work.
    ForNow,
}

/// What a suspended account is told: until when, in this device's own
/// time, and what the staff said, if anything. `domain` is the
/// account's server, or empty if it is not known yet.
pub fn suspended_words(domain: &str, until: i64, reason: &str) -> String {
    let on = match domain {
        "" => String::new(),
        domain => format!(" on {domain}"),
    };
    let mut words = format!(
        "Your account{on} is suspended until {}.",
        crate::history::when_full(until)
    );
    let reason = one_line(reason, hermod_proto::MAX_REASON_CHARS);
    if !reason.is_empty() {
        words.push_str(&format!(" The Admins said: {reason}"));
    }
    words
}

/// What someone is told when a server's staff keep their account out of
/// public channels: `server`'s staff, for an account on `own`.
pub fn restricted_words(server: &str, own: &str) -> String {
    if server.is_empty() || server.eq_ignore_ascii_case(own) {
        format!("An Admin of {own} keeps your account out of public channels.")
    } else {
        format!("An Admin of {server} keeps your account out of public channels there.")
    }
}

/// What someone is told when the staff of `server`, which hosts the
/// channel, suspended it.
/// What someone is told who opens a channel that has as many members
/// as the server that hosts it allows: `channel` as the vault has it,
/// so one on another server names that server.
pub fn channel_full_words(channel: &str, members: u32) -> String {
    let (name, allows) = match channel_parts(channel) {
        (_, Some(domain)) => (channel_words(channel), format!("{domain} allows")),
        _ => (channel.to_string(), "this server allows".to_string()),
    };
    let members = members_words(members);
    format!("{name} is full: it has {members}, the most {allows}.")
}

/// What to say when a channel on another server has room, but not for
/// another account of `server`, this account's own: the accounts of
/// one other server hold only a share of a channel's places.
pub fn server_share_words(channel: &str, server: &str, members: u32) -> String {
    let name = channel_words(channel);
    let members = members_words(members);
    format!(
        "{name} takes no more members from {server}: it has {members} from there, the most it allows one other server."
    )
}

fn members_words(members: u32) -> String {
    match members {
        1 => "1 member".to_string(),
        n => format!("{n} members"),
    }
}

pub fn channel_suspended_words(channel: &str, server: &str) -> String {
    format!(
        "An Admin of {server} suspended {channel}. Nobody can open it until the suspension is lifted. It stays in your channels, with its history."
    )
}

/// What a refusal at login means, from the server's message. The server
/// says it in words only (the protocol has no code for it), so only the
/// messages it sends for a bad password or a dead login count as
/// [`Refusal::Invalid`]; anything not known is [`Refusal::ForNow`], so a
/// good saved login is never thrown away on a passing fault.
pub fn refusal(message: &str) -> Refusal {
    // The server words some of these in lower case with no final stop,
    // and some as sentences.
    let m = message.trim().trim_end_matches('.').to_lowercase();
    let starts = |s: &str| m.starts_with(s);
    if m == "wrong username or password"
        || m == "wrong address or password"
        || starts("that login link or saved login is no longer valid")
        || starts("this app is not allowed to talk")
    {
        Refusal::Invalid
    } else if m == "this account is disabled"
        || m == "this account is waiting for an admin to approve it"
        || starts("this server uses protocol version")
        || m == "that device id is not valid"
    {
        Refusal::Blocked
    } else {
        Refusal::ForNow
    }
}

/// The microphone side.
pub trait Mic {
    /// Where the paired speakers send their output for echo cancellation.
    fn echo_reference(&self) -> Option<Arc<crate::audio::EchoReference>> {
        None
    }

    /// A phone starts its input stream as soon as a press starts waiting.
    /// Starting input is separate from sending any sound.
    fn prepare(&self, _waiting: bool) {}
    /// Start sending encoded frames to the packet channel, at `quality`,
    /// in packets of `length` where the quality has a choice of them.
    fn begin_turn(
        &self,
        tag: u64,
        quality: crate::audio::Quality,
        length: crate::audio::PacketLength,
    );
    /// The turn that is on goes on in packets of `length`, from its
    /// next packet. A microphone that cannot change its packets keeps
    /// them.
    fn packet_length(&self, _length: crate::audio::PacketLength) {}
    /// Opus prepares for `percent` loss, in this turn from its next
    /// packet and in the turns after. A microphone without Opus's copy
    /// of the packet before does nothing.
    fn expected_loss(&self, _percent: u8) {}
    /// Stop; the packet channel then gets one empty packet once the last
    /// frame is out.
    fn end_turn(&self, tag: u64, flush: bool);
    /// Opens the microphone chosen in [`crate::audio_settings`] in place
    /// of this one. Says which it is, or why there is none.
    fn reopen(&self) -> Result<String, String> {
        Err("the microphone cannot change here".into())
    }
}

/// Where a stored turn is in the speaker pipeline. Durations are in output time.
pub enum ReplayProgress {
    /// A synchronous consumer with no output queue.
    Direct,
    /// The output was closed or replaced. No successful completion can be inferred.
    Unavailable,
    Buffered {
        played: Duration,
        queued: Duration,
    },
}

/// The speaker side.
pub trait Speaker {
    /// Bind to this engine's current input when opening or replacing devices.
    fn set_echo_reference(&mut self, _reference: Option<Arc<crate::audio::EchoReference>>) {}

    /// An incoming turn starts, encoded with `codec`.
    fn voice_started(&mut self, stream: u32, codec: crate::audio::Codec);
    /// Begin playing a recording. Direct outputs can use their ordinary decoder.
    fn replay_started(&mut self, stream: u32, codec: crate::audio::Codec) {
        self.voice_started(stream, codec);
    }
    /// Deliver the tail of the decoder and any time stretcher before checking progress.
    fn replay_flush(&mut self, _stream: u32) {}
    fn replay_progress(&self, _stream: u32) -> ReplayProgress {
        ReplayProgress::Direct
    }
    /// One encoded frame of an incoming turn.
    fn voice_frame(&mut self, stream: u32, seq: u32, payload: &[u8]);
    fn voice_ended(&mut self, stream: u32);
    /// An incoming turn stops playing now, what is waiting of it dropped,
    /// as deafening or muting its talker does. Speakers that cannot drop
    /// it end it as usual.
    fn voice_cut(&mut self, stream: u32) {
        self.voice_ended(stream);
    }
    fn tone(&mut self, tone: Tone);
    /// How loud to play an incoming turn, from its start: 1.0 as it
    /// comes. Speakers that cannot change it ignore it.
    fn voice_gain(&mut self, _stream: u32, _gain: f32) {}
    /// While you talk, how loud every voice plays, from 0.0 (not at all,
    /// and what is said meanwhile is dropped) to 1.0 (as usual); `None`
    /// once you stop. Speakers that cannot change it ignore it.
    fn duck(&mut self, _gain: Option<f32>) {}
    /// Half duplex: while you talk (`true`), nothing plays but the sounds
    /// of your own turn; every other voice and sound is dropped, not
    /// played later. Speakers that cannot ignore it.
    fn hush(&mut self, _on: bool) {}
    /// Plays a stream `speed` times as fast, its pitch kept: for a stored
    /// turn, just after it starts. Speakers that cannot ignore it.
    fn voice_speed(&mut self, _stream: u32, _speed: f32) {}
    /// Opens the speakers chosen in [`crate::audio_settings`] in place of
    /// these. Says which they are, or why there are none.
    fn reopen(&mut self) -> Result<String, String> {
        Err("the speakers cannot change here".into())
    }
}

/// Said when Echo is asked for after it was removed.
const ECHO_REMOVED: &str =
    "Echo, the test contact, is not in your contacts. Adding a contact named echo brings it back.";

/// How long after connecting to wait for the first contact to come
/// online, before counting them.
const ARRIVALS_FIRST: Duration = Duration::from_secs(3);
/// How long after the last contact came online, or a conversation opened,
/// to wait for more before counting them.
const ARRIVALS_SETTLE: Duration = Duration::from_millis(1500);
/// The longest to wait, from the lists loading, before counting them.
const ARRIVALS_AT_MOST: Duration = Duration::from_secs(10);

/// What is said of the contacts online just after connecting.
pub fn online_count_text(online: usize) -> String {
    match online {
        0 => "No contacts online.".to_string(),
        1 => "1 contact online.".to_string(),
        n => format!("{n} contacts online."),
    }
}

/// How a list row gives a volume set: ", volume 150%", or with this
/// computer's own, ", volume 80% here"; nothing as
/// it comes.
pub fn volume_words(volume: Option<u16>, local: Option<u16>) -> String {
    match (local, volume) {
        (Some(v), None) if v != 100 => format!(", volume {v}%"),
        (Some(_), None) => String::new(),
        (Some(v), _) => format!(", volume {v}% here"),
        (None, Some(v)) if v != 100 => format!(", volume {v}%"),
        _ => String::new(),
    }
}

/// What is said when someone adds you as a contact.
pub fn contact_request_text(address: &str) -> String {
    format!(
        "{address} wants to add you as a contact. Answer it under Invites and requests, or with contact requests."
    )
}

/// What is said when the server plans a restart: "The server restarts in 5
/// minutes: Updating."
pub fn restart_planned_text(seconds: u32, reason: Option<&str>) -> String {
    let when = hermod_proto::duration_words(seconds);
    match reason.map(str::trim).filter(|r| !r.is_empty()) {
        Some(reason) => {
            let end = if reason.ends_with(['.', '!', '?']) {
                ""
            } else {
                "."
            };
            format!("The server restarts in {when}: {reason}{end}")
        }
        None => format!("The server restarts in {when}."),
    }
}

/// Whether a host is this computer or the local network, where a test
/// server may run without TLS: loopback, localhost, a name under
/// .localhost or .test, or a private IP address.
pub fn is_local_host(host: &str) -> bool {
    use std::net::IpAddr;
    let host = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".test") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || v4.is_private())
        }
        Err(_) => false,
    }
}

/// Text from elsewhere (the server, other people) made safe to show and
/// speak: no control characters, which could move a terminal's cursor or
/// change its colors, no marks that change the way text reads, and no
/// characters that take no room. Line breaks are kept (only `\n`: the
/// Unicode line and paragraph separators, which some terminals and
/// screen readers also break at, go); tabs become spaces. The servers
/// clean text the same way, with the same code.
pub use hermod_proto::text::printable;

/// As [`printable`], on one line and at most `max` characters long.
fn one_line(text: &str, max: usize) -> String {
    let text = printable(text).replace('\n', " ");
    crate::history::cut(text.trim(), max).to_string()
}

/// The longest message from the server shown, in characters.
const MAX_SERVER_TEXT: usize = 500;

/// Turns what the user typed into a WebSocket URL. A host without a scheme
/// is reached over TLS (wss://, on the standard port unless one is given),
/// so the password never goes in the clear; only a test server on this
/// computer or the local network gets plain ws:// on Hermod's port.
pub fn server_url(server: &str) -> String {
    let server = server.trim().trim_end_matches('/');
    let typed_scheme = server.contains("://");
    let Ok(mut url) = reqwest::Url::parse(&if typed_scheme {
        server.to_string()
    } else {
        format!("wss://{server}")
    }) else {
        // Not an address: connecting says so.
        return server.to_string();
    };
    if !typed_scheme && url.host_str().is_some_and(is_local_host) {
        // Both are special schemes, so this cannot fail.
        let _ = url.set_scheme("ws");
    }
    if url.path() == "/" {
        url.set_path("/ws");
    }
    // The parser leaves out a port that is the scheme's own (80 for
    // ws), so whether one was typed is read from the text.
    let typed_port = url
        .host_str()
        .is_some_and(|host| server.to_ascii_lowercase().contains(&format!("{host}:")));
    if url.scheme() == "ws" && url.port().is_none() && !typed_port {
        let _ = url.set_port(Some(DEFAULT_PORT));
    }
    url.to_string()
}

/// A conversation as people say it: "General" or "Sam".
pub fn target_name(target: &Target) -> &str {
    match target {
        Target::Channel(name) | Target::Contact(name) => name,
    }
}

/// Where our own talk turn stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Talk {
    Idle,
    /// No microphone input before a grant for this live request.
    Requesting,
    Talking,
    /// Flush only frames captured after an authorized grant.
    Releasing,
    /// The input ended before its reply. Give any grant straight back.
    Canceled,
}

impl Talk {
    /// Release and cancellation already emitted the final state, even
    /// while the microphone drains or the floor is being returned.
    fn needs_stop_event(self) -> bool {
        matches!(self, Self::Requesting | Self::Talking)
    }
}

#[test]
fn a_disconnect_or_cutoff_after_release_cannot_end_the_press_twice() {
    for state in [Talk::Idle, Talk::Canceled, Talk::Releasing] {
        assert!(!state.needs_stop_event());
    }
    for state in [Talk::Requesting, Talk::Talking] {
        assert!(state.needs_stop_event());
    }
}

/// Where a message goes, or what the connection loop should do.
enum Out {
    Audio {
        stream: u32,
        seq: u32,
        frame: Frame,
    },
    Release {
        stream: u32,
        echo: bool,
    },
    /// On the connection now.
    Account(Frame),
    /// A room request: held until the server sends the challenge that
    /// opens rooms, right after login.
    Room(Frame),
}

/// Only successful sends on this connection reach this receipt.
#[derive(Default)]
struct SentAudio(Option<(u32, u32)>);
impl SentAudio {
    fn release(&mut self, stream: u32) -> hermod_proto::voice::TalkTail {
        use hermod_proto::voice::TalkTail;
        self.0
            .take_if(|(id, _)| *id == stream)
            .map_or(TalkTail::Empty, |(_, last)| TalkTail::FinalSeq(last))
    }
}
fn end_frame(echo: bool, stream: u32, tail: hermod_proto::voice::TalkTail) -> Frame {
    let msg = if echo {
        ClientMessage::EchoEnd { stream, tail }
    } else {
        ClientMessage::Room {
            request: RoomRequest::TalkEnd { stream, tail },
        }
    };
    Frame::Text(msg.to_json())
}
fn account(msg: ClientMessage) -> Out {
    Out::Account(Frame::Text(msg.to_json()))
}

fn room(request: RoomRequest) -> Out {
    Out::Room(Frame::Text(ClientMessage::Room { request }.to_json()))
}

/// Whose keys seal our turn's audio.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// The Echo contact: a key that never leaves this device.
    Echo,
    /// A room, by id.
    Room(String),
}

/// Only a response to this request can settle a wait for the floor.
/// Contact checks and other room operations use the same connection.
fn floor_refusal(room: Option<String>, request: Option<&str>) -> Option<Source> {
    match (room, request) {
        (Some(id), Some("talk_start")) => Some(Source::Room(id)),
        _ => None,
    }
}

/// An incoming talk turn.
struct Incoming {
    from: String,
    source: Source,
    /// Who the turn's signed note says is talking: their address and
    /// device. Audio sealed by anyone else in the room is dropped. None for
    /// Echo.
    talker: Option<(String, String)>,
    /// The turn's id: only audio sealed for this turn opens.
    turn: Turn,
    /// What its audio is encoded with.
    codec: crate::audio::Codec,
    /// The first frame's authenticated counter: frames are put in order
    /// by their counters from it, not by the server's numbers.
    base: Option<u64>,
    /// A verified contact whose keys changed: not played until accepted.
    held: bool,
    /// Not heard (solo on another conversation): its audio is dropped.
    ignored: bool,
    /// Its audio as played, by sealed counter, to keep in the history.
    recorded: Vec<(u64, Vec<u8>)>,
    /// When it started, by our clock.
    at: u64,
    started: tokio::time::Instant,
    tail: tail::Tail,
    /// When a frame of it last came that opened as the talker's: a
    /// turn whose end never comes (the message lost, the server gone
    /// quiet) ends here after [`STREAM_SILENCE`] without one. A frame
    /// that does not open, or one played already and sent again, does
    /// not count: any server can send those for as long as it likes.
    /// For a turn whose audio is dropped unopened, every frame counts.
    heard: tokio::time::Instant,
    /// When it ends here whatever comes: the longest a talk may be
    /// where it is, and [`STREAM_SILENCE`] more. None where no limit
    /// is known.
    ends_by: Option<tokio::time::Instant>,
    /// Already told the user a frame would not open.
    warned: bool,
    /// The turn's log span.
    span: tracing::Span,
    /// Frames played and frames that would not open, for the log.
    frames: u32,
    failed: u32,
    /// Frames sealed in the epoch after this device's, by a talker that
    /// took in a change first, with when they came: opened once this
    /// device takes it in, if it does within [`AHEAD_KEEP`].
    ahead: Vec<(Came, Vec<u8>)>,
}

/// One account's row of safety words ([`Event::SafetyWords`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetyRow {
    /// Whose keys the words stand for: an address.
    pub address: String,
    /// Whether that is this account.
    pub own: bool,
    pub words: Vec<String>,
}

impl SafetyRow {
    /// The row as one line to show or speak: whose keys it stands for,
    /// then its words.
    pub fn line(&self) -> String {
        let whose = if self.own {
            format!("{} (you)", self.address)
        } else {
            self.address.clone()
        };
        format!("{whose}: {}", self.words.join(" "))
    }
}

/// What members post to a room, sealed with its group's keys.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Note {
    /// Here, this available. `hello` asks the others to say they are
    /// here too. `profile` is our profile key and version: the status
    /// message and display name are in the profile.
    Presence {
        #[serde(default)]
        availability: Availability,
        #[serde(default)]
        hello: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<hermod_e2ee::ProfileShare>,
        /// This device does not play the channel live: the account
        /// listens to one channel at a time or scans, and this is not a
        /// channel the device plays. Members whose devices in a channel
        /// all say so do not count among those who can hear it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        elsewhere: bool,
    },
    /// Sent with a request to talk, so listeners know who it is. `turn`
    /// is the turn's random id: its audio opens only with it. `codec` is
    /// what its audio is encoded with.
    Talk {
        turn: String,
        #[serde(default, skip_serializing_if = "is_opus")]
        codec: crate::audio::Codec,
    },
    /// A text message, sent as an MLS application message. `id` is a UUID
    /// (version 7), so a copy that comes twice shows once. `reply_to` is
    /// the id of the message or turn it answers, if it answers one: sealed
    /// with the rest, so the server does not learn what answers what.
    Text {
        id: String,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<String>,
    },
    /// Get the others' attention.
    Nudge,
    /// Delete a message or turn (`id`, its own id) for everyone: sent, as
    /// a text message is, by its sender or by one of the channel's admins.
    /// The server's word alone deletes nothing here.
    Remove { id: String },
    /// A reaction to a message or turn (`id`, its own id): an emoji or a
    /// short word, added (`on`) or taken back. Sealed like a message, so
    /// the server does not learn who reacted to what.
    React { id: String, emoji: String, on: bool },
    /// The sender's account disconnected the channel, or connected it
    /// again: sealed like a message, so only the members learn it, and
    /// from the member's own device. A disconnected member's devices do
    /// not open the room, so the others do not count the account among
    /// those who can hear.
    Connection { connected: bool },
    /// A read receipt: when the newest of the contact's messages read,
    /// and of their voice messages heard, were sent, by their clock.
    /// Sealed only as a history item ([`hermod_proto::RoomRequest::Seen`]).
    Seen { read: i64, heard: i64 },
}

fn is_opus(codec: &crate::audio::Codec) -> bool {
    *codec == crate::audio::Codec::Opus
}

/// A note as sealed: its body, stamped with the time, and the sending
/// device's signature on it, so no other member can pass a note off as
/// someone else's and an old one cannot be played again later.
#[derive(Serialize, Deserialize)]
struct SignedNote {
    body: String,
    signature: String,
}

#[derive(Serialize, Deserialize)]
struct Stamped {
    /// Seconds since 1970.
    at: u64,
    #[serde(flatten)]
    note: Note,
}

/// How long the server keeps invitations, in days.
const INVITE_DAYS: u64 = 30;

/// How far a note's time may be from ours: clocks differ a little.
const NOTE_FRESH_SECONDS: u64 = 300;

/// A difference from the server's clock this big is said: well inside
/// [`NOTE_FRESH_SECONDS`], so it is said before it matters.
const CLOCK_SAY_SECONDS: u64 = 120;

/// How often notes from one sender that were not believed for their time
/// are said.
const CLOCK_TOLD_EVERY: Duration = Duration::from_secs(600);

/// How long a difference between clocks is, in words: "12 minutes",
/// "3 days 4 hours".
fn gap_words(seconds: u64) -> String {
    let span = jiff::Span::new()
        .seconds(
            i64::try_from(seconds)
                .unwrap_or(i64::MAX)
                .min(3_000_000_000),
        )
        .round(
            jiff::SpanRound::new()
                .largest(jiff::Unit::Day)
                .smallest(jiff::Unit::Minute)
                .days_are_24_hours(),
        );
    match span {
        Ok(span) => span_words(&span),
        Err(_) => format!("{} minutes", seconds / 60),
    }
}

/// A span of time in words, as people say it: "1 minute", "1.5 seconds",
/// "3 days 4 hours".
pub(crate) fn span_words(span: &jiff::Span) -> String {
    use jiff::fmt::friendly::{Designator, FractionalUnit, Spacing, SpanPrinter};
    SpanPrinter::new()
        .designator(Designator::Verbose)
        .spacing(Spacing::BetweenUnitsAndDesignators)
        .comma_after_designator(false)
        .fractional(Some(FractionalUnit::Second))
        .span_to_string(span)
}

// The idle integration program advances the test host and its devices
// together. Authentication and the MLS observation must use the same clock.
#[cfg(debug_assertions)]
static TEST_AHEAD: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

#[cfg(debug_assertions)]
#[doc(hidden)]
pub fn move_test_clock(seconds: i64) {
    hermod_e2ee::move_test_clock(seconds);
    TEST_AHEAD.store(seconds, std::sync::atomic::Ordering::Relaxed);
}

fn unix_now() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    #[cfg(debug_assertions)]
    let now = now.saturating_add_signed(TEST_AHEAD.load(std::sync::atomic::Ordering::Relaxed));
    now
}

/// Said when the account's saved lists open with its key and are not in
/// the form this build reads: they are left as they are.
const VAULT_UNREAD: &str = "Your saved lists are in a form this version of Hermod does not read. They are left as they are, and what you change now is not saved.";

/// A sealed copy of the vault, opened.
#[derive(Debug)]
enum Lists {
    Read(Box<Vault>),
    /// It does not open with this account's key.
    NoKey,
    /// It opens, and is not a vault as this build reads one.
    Unread(serde_json::Error),
}

fn read_vault(secret: &hermod_e2ee::account::AccountSecret, sealed: &[u8]) -> Lists {
    let Ok(plain) = secret.open_vault(sealed) else {
        return Lists::NoKey;
    };
    match serde_json::from_slice(&plain) {
        Ok(vault) => Lists::Read(Box::new(vault)),
        Err(e) => Lists::Unread(e),
    }
}

/// What the account keeps in its vault, sealed so only its devices can
/// read it: the lists and the status. The server sees only its size.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Vault {
    #[serde(default)]
    channels: Vec<String>,
    #[serde(default)]
    contacts: Vec<SavedContact>,
    #[serde(default)]
    status: Status,
    /// Goes up with every save, so an older copy handed back by the server
    /// can be told from the newest.
    #[serde(default)]
    counter: u64,
    /// The admins trusted for each channel, by channel (as
    /// [`hermod_proto::channel_key`] folds its name): the newest roster
    /// of its chain this account accepted, the first seen or one that
    /// follows from it.
    #[serde(default)]
    channel_rosters: std::collections::BTreeMap<String, moderation::TrustedRoster>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    room_floors: std::collections::BTreeMap<String, groups::Floor>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    group_heads: std::collections::BTreeMap<String, groups::SavedHead>,
    /// The newest version seen of the signed device lists of this account
    /// and of its contacts, by address: an older list is never taken, on
    /// any device or after a restart.
    #[serde(default)]
    device_lists: std::collections::BTreeMap<String, u64>,
    /// The identity keys pinned for accounts seen in channels who are not
    /// contacts, by address ([`pins`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    members: std::collections::BTreeMap<String, pins::MemberPin>,
    /// For each server whose accounts were looked up, by domain in lower
    /// case: the key its key log's tags are checked with, and the newest
    /// head of the log accepted ([`keylogs`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    key_logs: std::collections::BTreeMap<String, hermod_proto::keylog::KnownLog>,
    /// Status floor for each issuer, checked against its signed key log.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    proposers: std::collections::BTreeMap<String, hermod_proto::keylog::Proposer>,
    /// What this account keeps of its own entries in its server's key
    /// log ([`own_log`]).
    #[serde(default)]
    own_log: own_log::OwnLog,
    /// Contacts taken off the list, by us or by them: the keys trusted for
    /// them, so adding them again, or an invitation from them, with other
    /// keys counts as their keys changing rather than someone new.
    #[serde(default)]
    removed: Vec<RemovedContact>,
    /// The newest version of each channel's rules accepted, by channel
    /// (lower case): the server may not hand back older ones, which could
    /// leave out a ban, on another device or after a restart.
    #[serde(default)]
    rules_versions: std::collections::BTreeMap<String, u64>,
    /// Private channels' room keys, base64, by channel (lower case).
    #[serde(default)]
    private_channels: std::collections::BTreeMap<String, String>,
    /// Invitations to channels waiting for an answer.
    #[serde(default)]
    invitations: Vec<channels::Invitation>,
    /// The join tickets this account joined private channels with,
    /// by room, each kept until the room opens or the ticket is
    /// refused.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    join_tickets: std::collections::BTreeMap<String, links::PendingTicket>,
    /// For each private channel's room that the channel moved to
    /// while this account was a member: the ticket for that room which
    /// the admin who moved the channel made and signed, and sealed for
    /// the members of the room it left ([`hermod_proto::MoveNote`]).
    /// Every device of the account signs for it and shows it when it
    /// comes into the room's encrypted group, for as long as the
    /// channel is there: the ticket the account once joined with names
    /// another room.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    move_passes: std::collections::BTreeMap<String, hermod_proto::MovePass>,
    /// For each private channel's room: the accounts that came into
    /// its encrypted group with no ticket that checks out, and are
    /// still in it. This account's devices take them out and seal
    /// nothing for the room while they are there. Kept here so that
    /// they are remembered when a device connects again or the app
    /// starts again: a server that hosts the channel can refuse the
    /// change that takes such an account out, and close the
    /// connection.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    refused_joins: std::collections::BTreeMap<String, std::collections::BTreeSet<joins::Refused>>,
    /// For each channel's room: the kicks its staff signed, for as long
    /// as a ticket made before one can last. A device of a kicked
    /// account that comes back with such a ticket is turned down, so a
    /// server that hosts the channel cannot let it back in with its old
    /// ticket ([`hermod_proto::due::used_backing`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    kicks: std::collections::BTreeMap<String, Vec<hermod_proto::due::ChannelAction>>,
    /// The listed private channels this account asked to join and
    /// has no answer about yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    asked: Vec<listing::Asked>,
    /// Invitations from verified contacts join at once.
    #[serde(default)]
    auto_join: bool,
    /// Missed voice messages from contacts play by themselves when the
    /// app connects again.
    #[serde(default)]
    play_missed: bool,
    /// Read receipts in contact conversations, both ways ([`receipts`]).
    #[serde(default)]
    receipts: bool,
    /// Whose contact requests and channel invites are taken.
    #[serde(default)]
    invites_from: InvitesFrom,
    /// Channels the server has everyone join that were offered to this
    /// account already, by channel key: each is joined once, so one left
    /// stays left.
    #[serde(default)]
    server_channels_joined: std::collections::BTreeSet<String>,
    /// How the lists are ordered, after the pinned conversations.
    #[serde(default)]
    sort: SortOrder,
    /// Unread first: conversations with anything unread or missed come
    /// before the rest, after the pinned ones.
    #[serde(default)]
    unread_first: bool,
    /// The test contact Echo was taken off the contacts list; adding a
    /// contact named echo brings it back.
    #[serde(default)]
    echo_removed: bool,
    /// Channels declined or left lately, so the server cannot hand an old
    /// invitation to them back.
    #[serde(default)]
    declined: Vec<channels::Declined>,
    /// Channels this account's admins must move to a new key, by room,
    /// with the expected kind (true for public). Keep it until the move is made,
    /// so a ban is never left half done by a lost connection.
    #[serde(default)]
    pending_moves: std::collections::BTreeMap<String, bool>,
    /// The rooms in `pending_moves` whose move opens the channel to
    /// other servers.
    #[serde(default)]
    pending_opens: std::collections::BTreeSet<String>,
    /// The accounts that must be out of a room's encrypted group
    /// before the move in `pending_moves` is made, by room: whoever
    /// was kicked with a change of key. The new key is sealed for the
    /// group as it is at that moment, so it is not made while one of
    /// their devices is in it, whichever of this account's devices
    /// makes it.
    #[serde(default)]
    move_without: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// The channels on this account's own server that other servers can
    /// reach, by name as [`hermod_proto::channel_key`] folds it.
    /// Every other channel there lives on that server only. A public
    /// channel's room comes from its name and from this.
    #[serde(default)]
    open_channels: std::collections::BTreeSet<String>,
    /// Who made each channel, by the channel's name as
    /// [`hermod_proto::channel_key`] folds it: the address its first
    /// staff list names, kept from when this account's apps saw it.
    #[serde(default)]
    channel_makers: std::collections::BTreeMap<String, String>,
    /// The names this account gave channels for itself, by the
    /// channel's name as [`hermod_proto::channel_key`] folds it.
    #[serde(default)]
    nicknames: std::collections::BTreeMap<String, String>,
    /// The channels this account disconnected, by the channel's name as
    /// [`hermod_proto::channel_key`] folds it: its devices do not open
    /// their rooms, and the account stays a member.
    #[serde(default)]
    disconnected: std::collections::BTreeSet<String>,
    /// The channels this account connected again whose members have not
    /// been told yet, by the same key: a device of the account tells
    /// them once it has the channel open.
    #[serde(default)]
    connection_owed: std::collections::BTreeSet<String>,
    /// How the account listens to its channels: all of them, one at a
    /// time, or scanning, with the scan list and the hold time.
    #[serde(default)]
    listening: listen::Listening,
    /// The display name and the profile key.
    #[serde(default)]
    profile: people::OwnProfile,
    /// Conversations' mute and read-aloud switches, where set.
    #[serde(default)]
    conversations: std::collections::BTreeMap<String, people::ConversationPrefs>,
    /// The servers this account blocks, by domain: what their people
    /// say or write is not played, shown or kept on this account's
    /// devices, in any channel or conversation, wherever it is hosted.
    /// The account's own server keeps a copy of the list to refuse their
    /// contact requests and channel invites; this one is what the
    /// devices go by, and no server can read it or take a name off it.
    #[serde(default)]
    blocked_servers: std::collections::BTreeSet<String>,
}

/// What is kept of a contact taken off the list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RemovedContact {
    name: String,
    /// The identity key trusted for them, base64.
    key: String,
    #[serde(default)]
    verified: bool,
}

/// Removed contacts kept; the oldest go first.
const MAX_REMOVED: usize = 500;

impl Vault {
    /// Takes a contact off the list, remembering the keys trusted for them.
    fn remove_contact(&mut self, name: &str) {
        let (gone, kept): (Vec<SavedContact>, Vec<SavedContact>) =
            std::mem::take(&mut self.contacts)
                .into_iter()
                .partition(|c| hermod_proto::same_address(&c.name, name.trim()));
        self.contacts = kept;
        for c in gone {
            self.removed
                .retain(|r| !hermod_proto::same_address(&r.name, &c.name));
            self.removed.push(RemovedContact {
                name: c.name,
                key: c.key,
                verified: c.verified,
            });
        }
        let extra = self.removed.len().saturating_sub(MAX_REMOVED);
        self.removed.drain(..extra);
    }

    /// A contact is on the list again: what was kept of them is in it now.
    fn forget_removed(&mut self, name: &str) {
        self.removed
            .retain(|r| !hermod_proto::same_address(&r.name, name.trim()));
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SavedContact {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offer: Option<hermod_proto::record::Signed<hermod_proto::contact::Pair>>,
    #[serde(default)]
    ended: bool,
    /// As the directory spells it.
    name: String,
    /// The identity key trusted for them, base64: the first one seen, or
    /// one accepted since.
    key: String,
    #[serde(default)]
    verified: bool,
    /// New keys seen while verified, waiting to be accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_key: Option<String>,
    /// The key of the room the two share, base64.
    room: String,
    /// We added them. False while they added us and we have not added
    /// them back.
    added: bool,
    /// When the room in `room` was settled (seconds since 1970): an
    /// invitation older than this is an old one played again.
    #[serde(default)]
    since: u64,
    /// The domain of the server that hosts the room, where that is not
    /// this account's own: the contact's, when they added first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hub: Option<String>,
}

impl SavedContact {
    fn room_key(&self) -> Option<RoomKey> {
        let bytes: [u8; 32] = hermod_proto::from_b64(&self.room)?.try_into().ok()?;
        Some(RoomKey::from_bytes(bytes))
    }

    /// The keys trusted for them. A new key waiting to be accepted is not
    /// one of them: until then their new devices stay out of the room.
    fn keys(&self) -> Vec<Vec<u8>> {
        hermod_proto::from_b64(&self.key).into_iter().collect()
    }
}

type Edit = Box<dyn Fn(&mut Vault) + Send>;

/// A room this device follows.
struct Room {
    group: Box<groups::Exchange>,
    // Keep the last confirmed contact for offline composing only.
    contact_before_loss: bool,
    key: RoomKey,
    conversation: Target,
    /// The domain of the server that hosts it, where that is not this
    /// account's own.
    hub: Option<String>,
    /// This device does not follow the room: the account disconnected
    /// the channel. Nothing is asked of the server about it.
    closed: bool,
    /// The server said we are in.
    opened: bool,
    /// The server shut this account out on its word alone, which the
    /// channel's signed rules, if this device has any, do not back: the
    /// room is not asked for again this session unless the account adds
    /// the channel again ([`Engine::banned`]).
    shut_out: bool,
    /// The server that hosts it cannot be asked, and why. Nothing is
    /// sent there until it is back.
    unreachable: Option<hermod_proto::LookupProblem>,
    /// The room's other connections, by number, with whose they are once
    /// their presence said.
    subs: HashMap<u32, Option<String>>,
    /// How available each of the room's other connections said it is:
    /// each device of an account says so for itself.
    avail: HashMap<u32, Availability>,
    /// A `Fetch` is out.
    fetching: bool,
    /// Changes turned away in a row; after a few, give up until something
    /// changes.
    failures: u32,
    /// Times someone took this device out of the group; after a few, stop
    /// joining again until the next session.
    removals: u32,
    /// The room was told we are here, with our status, since it was last
    /// found to hold only members who check out.
    announced: bool,
    /// [`Event::Secured`] was sent and our presence posted.
    secured: bool,
    /// The user heard about a failure already.
    warned: bool,
    /// Every member of the group checks out and is known: only then does
    /// audio go to it. A member who should not be there could otherwise
    /// listen until they are taken out.
    clean: bool,
    /// The longest turn here, in seconds; 0 for none known.
    talk_limit: u32,
    /// The highest voice quality the server that hosts it allows.
    quality: crate::audio::Quality,
    /// The shortest packets of Standard, High and UHQ voice the
    /// server that hosts it allows.
    packet_ms: crate::audio::PacketLength,
    /// For a channel: its admins and rules.
    channel: Option<moderation::ChannelInfo>,
    /// How long the server keeps its history, and its newest number there.
    retention: Retention,
    last: u64,
    /// Asked the server for what was said since this device last caught
    /// up.
    caught_up: bool,
    /// First unverified stored text row, its epoch and original wait.
    text_gap: Option<messages::TextGap>,
    /// Highest stored turn announced while opening or paging through
    /// missed turns. Some(0) starts a page with no newer notice yet.
    pending_voice: Option<u64>,
    voice_due: Option<tokio::time::Instant>,
    /// The server's sealed copies of a channel's welcome message: their
    /// epochs and bytes. Any may be stale or not the one the rules pin.
    welcome: Vec<(u64, Vec<u8>)>,
    /// The epoch this device sealed the welcome message again for, in the
    /// background, so it does so once.
    resealed: Option<u64>,
    /// Where the channel moved, as the server said.
    moved: Option<channels::Moved>,
    /// The epoch this device last told the room it sees
    /// ([`Session::mark_epoch`]).
    marked: Option<u64>,
    /// Members who see another group in this device's epoch.
    split: Option<split::Split>,
}

/// What the directory said about an account.
struct Listing {
    name: String,
    identity: Option<IdentityInfo>,
    /// The devices that are the account's: certified by its identity key
    /// and on its newest signed device list.
    devices: Vec<DeviceCert>,
    /// That list, as the account signed it, when it is as new as any
    /// seen: the backing that takes a device off it out of groups.
    list: Option<hermod_proto::SignedDeviceList>,
}

/// How long a device goes before it renews its own keys in a group, so
/// that keys stolen from it once stop opening what is said later.
const RENEW_EVERY: Duration = Duration::from_secs(7 * 24 * 3600);

/// A device also renews its keys in a room after sending a number of
/// messages and turns there, drawn from this range for each room after
/// each renewal: a count that is always the same would tell the server
/// how much each device sends.
const RENEW_AFTER_SENDING: std::ops::RangeInclusive<u32> = 80..=120;

/// How many sends, drawn anew each time, a device renews its keys after.
fn renew_limit() -> u32 {
    rand::random_range(RENEW_AFTER_SENDING)
}

/// After a change to a group, a device tells the room which group it
/// sees ([`split`]) after a random wait of up to this long, so the marks
/// do not all show the moment each device applied the change.
const MARK_DELAY: Duration = Duration::from_secs(3);

/// How long this device waits before it posts an epoch mark.
fn mark_delay() -> Duration {
    Duration::from_millis(rand::random_range(0..=MARK_DELAY.as_millis() as u64))
}

/// How often the rooms are checked for keys due to be renewed.
const RENEW_CHECK: Duration = Duration::from_secs(600);

/// Whether a device's keys in a room are due to be renewed: `age` since it
/// last renewed them (or joined), `sent` messages and turns since, of the
/// `limit` drawn for the room ([`renew_limit`]), and `spread`, a part of
/// the period that differs per device so that a room's devices do not all
/// renew at the same moment.
fn renew_due(age: Duration, sent: u32, limit: u32, spread: Duration) -> bool {
    sent >= limit || age >= RENEW_EVERY + spread
}

/// How long a change of this device's to a room's group waits for the
/// server's answer, while nobody talks there, before it is given up on
/// as turned away: [`Session::changes_due`].
const CHANGE_ANSWER_WAIT: Duration = Duration::from_secs(60);

/// How often rooms with a change waiting are looked at.
const CHANGES_CHECK: Duration = Duration::from_secs(10);

/// Times this device may be taken out of a group and join again in one
/// session. A few are normal while others catch up with changed keys;
/// many more means someone keeps taking us out, and joining again would
/// never end.
const MAX_REMOVALS: u32 = 30;

/// Times this device may be taken out of the group of a private
/// channel it joined with a ticket before it takes that as the members'
/// devices turning the ticket down ([`Session::join_turned_down`]).
const MAX_TICKET_REMOVALS: u32 = 5;

/// How long after joining with a ticket that holds. Later, being taken
/// out is looked at as for any member ([`MAX_REMOVALS`]).
const TICKET_JOIN_WINDOW: Duration = Duration::from_secs(600);

/// Least time between two directory lookups of one account, unless asked.
const LOOKUP_EVERY: Duration = Duration::from_secs(30);

/// Soonest to look an account up again when a member shows keys or a
/// device the directory did not list.
const RECHECK_AFTER: Duration = Duration::from_secs(3);

/// Who is allowed in a room's group.
struct Policy {
    me: String,
    my_key: Vec<u8>,
    my_devices: HashSet<String>,
    /// For a contact's room: their address. Nobody else belongs.
    contact: Option<String>,
    pins: HashMap<String, Vec<Vec<u8>>>,
    /// Members verified by safety words who are not contacts: the hash of
    /// the key verified ([`pins::key_hash`]), by address.
    verified_members: HashMap<String, String>,
    directory: HashMap<String, (Option<Vec<u8>>, HashSet<String>)>,
    /// Addresses being looked up again because a member showed keys the
    /// directory did not have: kept, unheard, until it answers.
    refreshing: HashSet<String>,
    /// A channel's rules: who is banned, which servers' accounts may join.
    rules: Option<hermod_proto::moderation::Policy>,
    /// A channel's guests whose passes ended, as the server that hosts
    /// it told the room: taken out, as someone banned is. Never anyone
    /// on the channel's staff.
    ended: Vec<String>,
    /// Accounts that came into a private channel's group with a
    /// ticket that did not check out: taken out, as someone banned is.
    /// Each is an address as addresses are compared, with the identity
    /// key its device showed. The key is part of it: anyone who gets
    /// into the group can show a device under another member's
    /// address, and that must not take the member's own devices out.
    refused: HashSet<joins::Refused>,
}

impl Policy {
    /// Whether `m` belongs in the group by what every member can check
    /// for itself: the directory, the account's signed device list, the
    /// channel's signed rules, and whose room it is. Members who do not
    /// are taken out. Nothing only this account knows counts here, so
    /// that honest members come to the same answer and do not take each
    /// other's members out.
    fn belongs(&self, m: &Member) -> bool {
        if m.address == self.me {
            return m.identity_key == self.my_key && self.my_devices.contains(&m.device);
        }
        if self.contact.as_ref().is_some_and(|c| *c != m.address) {
            return false;
        }
        if self.rules.as_ref().is_some_and(|r| !r.allows(&m.address)) {
            return false;
        }
        if self.ended.iter().any(|e| same_address(e, &m.address)) {
            return false;
        }
        if !self.refused.is_empty() && self.refused.contains(&joins::refused(m)) {
            return false;
        }
        if self.refreshing.contains(&m.address) {
            return true;
        }
        match self.directory.get(&m.address) {
            Some((key, devices)) => {
                key.as_ref() == Some(&m.identity_key) && devices.contains(&m.device)
            }
            // Not looked up yet: kept until the directory answers, but
            // the room is not clean meanwhile.
            None => true,
        }
    }

    /// Whether `m` is heard and sent to: it belongs, and for a contact or
    /// a verified member its identity key is one this account trusts for
    /// them. A verified contact or member whose keys changed stays in the
    /// group, unheard, and nothing is sent while they are in it, until the
    /// user accepts the new keys.
    fn trusted(&self, m: &Member) -> bool {
        if !self.belongs(m) {
            return false;
        }
        m.address == self.me
            || (self
                .pins
                .get(&m.address)
                .is_none_or(|pins| pins.contains(&m.identity_key))
                && self
                    .verified_members
                    .get(&m.address)
                    .is_none_or(|pin| *pin == pins::key_hash(&m.identity_key)))
    }

    /// Whether the directory has said who `m` is.
    fn known(&self, m: &Member) -> bool {
        m.address == self.me
            || (self.directory.contains_key(&m.address) && !self.refreshing.contains(&m.address))
    }
}

struct StaffReview {
    name: String,
    operation: hermod_proto::binding::Id,
    reviewed: Option<(u32, hermod_proto::record::Digest)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChannelAsk {
    Create,
    Add,
    Link,
}

struct Session<'a, M: Mic, S: Speaker> {
    /// What outlives this connection.
    kept: &'a mut Kept,
    /// This session carries on one whose connection was lost.
    resumed: bool,
    /// The server said it is restarting, and when it expects to be back.
    restarting: Option<u32>,
    /// The app asked the server to end this login: the connection
    /// closing next is the answer, not a fault.
    leaving: bool,
    /// The log span of our talk turn, while one is on.
    turn_span: tracing::Span,
    /// The log span of each room, by room id.
    room_spans: HashMap<String, tracing::Span>,
    url: String,
    /// Whether the connection is QUIC.
    quic: bool,
    /// Whether the server's web pages are there, as its discovery
    /// document said (yes when it did not say).
    web: WebPages,
    /// The address, or bare name, the login was for, as typed. Empty for
    /// a token alone.
    login_as: String,
    mic: &'a M,
    speaker: &'a mut S,
    events: &'a mut (dyn FnMut(Event) + Send),
    /// Our name as the server spells it, and our address in lower case.
    me: String,
    address: String,
    domain: String,
    talk: Talk,
    /// No voices play: from [`crate::audio_settings`] when the session
    /// starts, and as [`Command::SetDeafened`] changes it.
    deafened: bool,
    /// When each sender's notes were last said not to be believed for
    /// their time, so it is said once in a while, not for every one.
    clock_told: HashMap<String, Instant>,
    /// Said this session that the device could not keep up.
    told_too_slow: bool,
    /// The newest server invite asked for came from a program connected
    /// through the control socket: its code goes to that program only.
    invite_scripted: bool,
    /// The turn on was started by VOX, so VOX ends it.
    vox_turn: bool,
    /// When we asked for the floor, to give up if no answer comes.
    asked_at: Option<tokio::time::Instant>,
    /// Said for this turn that another server is taking long to give
    /// the floor.
    slow_floor_said: bool,
    /// Shared by room and Echo requests for the life of the connection.
    press: u32,
    /// Identifies the encoder turn even across a reconnect.
    capture: u64,
    /// When we let go of a granted floor, to end the turn even if the
    /// encoder never hands over its last frame.
    released_at: Option<tokio::time::Instant>,
    /// A turn VOX is starting: it never goes ahead past a warning, which
    /// only the talk key does.
    vox_asking: bool,
    /// A device in use went away during a turn: opened again once it is
    /// over.
    reopen_due: bool,
    /// A held press can carry a removal, never wait through a join.
    removal_press: Option<groups::Press>,
    /// A held press can also wait through a check of the room's signed
    /// state ([`Session::wait_for_check`]).
    check_press: Option<groups::CheckPress>,
    floor_epoch: Option<(Vec<u8>, u64)>,
    wait_announced: HashSet<String>,
    restart_edits: Vec<(hermod_proto::binding::Attempt, usize)>,
    seq: u32,
    talk_to: Option<Source>,
    /// The conversation of our turn, and whether a script asked for it,
    /// for [`Event::Talking`].
    talk_target: Option<Target>,
    talk_scripted: bool,
    /// The conversation chosen in the program running Hermod.
    selected: Option<Target>,
    /// The conversation last heard from, for replying.
    last_heard: Option<Target>,
    talk_mode: TalkMode,
    my_stream: Option<u32>,
    /// Incoming turns by stream. Echo's and rooms' never share a number:
    /// the server sets `ECHO_STREAM` on Echo's.
    streams: HashMap<u32, Incoming>,
    keys: Device,
    echo: LocalKey,
    /// The account's published keys and devices.
    identity: Option<IdentityInfo>,
    devices: Vec<DeviceCert>,
    /// The challenge that opens rooms, sent right after login.
    challenge: Option<Vec<u8>>,
    /// The last time signed for another server ([`Self::sign_time`]).
    signed_at: std::cell::Cell<u64>,
    /// The reports this account sent, by id, in the order last listed
    /// ([`Command::WithdrawReport`] names one by its place).
    sent_reports: Vec<String>,
    /// As server staff: the reports last sent by the server.
    staff_reports: Vec<hermod_proto::CaseSummary>,
    pending_case: Option<(u32, String, Option<u64>)>,
    reviewed_channel: Option<(String, u64, Vec<hermod_proto::Suspension>)>,
    deleted_names: HashMap<String, hermod_proto::binding::Id>,
    deleting_names: HashMap<String, String>,
    name_blocks: HashMap<String, hermod_proto::binding::Id>,
    staff_role: Option<ServerRole>,
    /// The servers whose staff keep this account out of public
    /// channels, and when that was last said: it is said once for the
    /// channels closed together, not once for each.
    restricted_said: HashMap<String, Instant>,
    /// The rooms of the channels this account was told are suspended:
    /// it is said once, and again only after the channel has opened.
    suspended_said: HashSet<String>,
    /// The channels that were full when this account opened them, by
    /// room: said once, not at every connection while it lasts.
    full_said: HashSet<String>,
    /// The rooms of the channels that did not open because this account
    /// is no longer a member: said once.
    ticket_said: HashSet<String>,
    /// Join tickets whose hashes went to a channel's server, by hash,
    /// with what happens when the server has taken each.
    pending_links: HashMap<Vec<u8>, links::PendingLink>,
    /// The rooms whose invite links this device asked to revoke all at
    /// once, so the answer is worded for that.
    revoking_all: HashSet<String>,
    /// This account's own server's public list, as it last gave it.
    public_list: Option<Vec<hermod_proto::ListedChannel>>,
    /// The asks for this account's own server's public list that wait
    /// for an answer, oldest first: whether the user asked. The engine
    /// asks by itself as it logs in, and that answer is only kept.
    list_asks: std::collections::VecDeque<bool>,
    /// The members of each channel who said they disconnected it, by
    /// room, with when they said so: read from this device's store when
    /// first asked for.
    away: HashMap<String, std::collections::BTreeMap<String, u64>>,
    /// How the private channels that are open stand on their
    /// server's public list, by room.
    listed: HashMap<String, hermod_proto::Listing>,
    /// Who waits to join the channels this account is an admin of, by
    /// room.
    join_requests: HashMap<String, Vec<hermod_proto::JoinRequest>>,
    /// The requests to join that were said in this session: the room,
    /// the asker's address and when they asked.
    requests_said: HashSet<(String, String, u64)>,
    /// The rooms whose place on the public list this device asked to
    /// change, so the answer is said.
    listing_asked: HashSet<String>,
    /// Copies of reports on their way to a channel's staff, until the
    /// directory has answered about each of them.
    staff_notes: Vec<reporting::StaffNote>,
    /// The channels whose staff were told of a new report, and when:
    /// many that arrive together are said once.
    staff_reports_said: HashMap<String, Instant>,
    /// Reports to a channel's staff taken from the inbox, by their
    /// number there, until the channel's staff list and rules as they
    /// stand now are known. The inbox keeps each until then.
    held_reports: Vec<(i64, hermod_proto::report::ChannelReport)>,
    /// Waiting to be linked: our side, with the code shown.
    link: Option<Link>,
    /// Linking another device: the code typed.
    linking: Option<String>,
    vault: Vault,
    vault_version: u64,
    vault_loaded: bool,
    /// A copy of the lists opened with this account's key and was not
    /// lists this build reads: nothing is saved over it.
    vault_unread: bool,
    /// This session changed the account's keys: a copy of the lists that
    /// does not open with them was saved with the old ones, by a device
    /// the change shuts out, and is older than this device's.
    keys_changed: bool,
    /// Changes not yet saved, applied again on top of what another device
    /// saved meanwhile.
    edits: Vec<Edit>,
    /// The account's read marks, with this device's changes
    /// ([`read_marks`]).
    read_marks: read_marks::ReadMarks,
    read_marks_version: u64,
    /// Rooms catch up only once the marks are here.
    read_marks_loaded: bool,
    /// Changes to the marks not yet saved.
    read_marks_edits: Vec<read_marks::Edit>,
    /// How many of `read_marks_edits` the save on its way holds.
    read_marks_saving: Option<PendingSave>,
    /// When the changes gathered are saved.
    read_marks_at: Option<tokio::time::Instant>,
    /// What the last mark asked for undoes to, while it may.
    read_marks_undo: Option<read_marks::Undo>,
    /// Whether another of the account's devices is connected now, as the
    /// server says: read notes go only while one is.
    others_connected: bool,
    /// What was read or heard, for the next read note.
    read_notes: Vec<read_marks::Edit>,
    /// When the next read note goes.
    read_notes_at: Option<tokio::time::Instant>,
    /// The conversation in front of the person ([`Command::Viewing`]).
    viewed: Option<Target>,
    /// What conversations caught up with, missed voice and new messages,
    /// said together at `summary_at`.
    waiting_summary: Vec<(Target, (u32, u32))>,
    summary_at: Option<tokio::time::Instant>,
    /// How many of `edits` the save on its way holds.
    saving: Option<PendingSave>,
    rooms: HashMap<String, Room>,
    /// This device has been idle for a while ([`Command::SetIdle`]):
    /// shown as away while the account is available.
    idle: bool,
    /// Where pushes go, once the app asked for them.
    push: Option<PushTarget>,
    /// Whether the server sends pushes: it gave a key.
    push_on: bool,
    /// Rooms watched for push, and when: set again daily, as the server
    /// forgets watches not set again for a month.
    watched: HashMap<String, std::time::Instant>,
    /// Contacts seen online, to say when that changes.
    online: HashSet<String>,
    /// Just after connecting, the contacts there were then, whose coming
    /// online is counted in one sentence rather than said one by one;
    /// `None` once that is said.
    arriving: Option<HashSet<String>>,
    /// When to count them: a moment after the last of them came, and
    /// never later than [`ARRIVALS_AT_MOST`] after the lists loaded.
    arrivals_due: Option<tokio::time::Instant>,
    /// When the lists first loaded, to bound [`Session::arrivals_due`].
    arrivals_from: tokio::time::Instant,
    directory: HashMap<String, Listing>,
    looked_up: HashMap<String, Instant>,
    /// Accounts being added, waiting for the directory.
    adding: HashSet<String>,
    resolving: HashMap<String, groups::Resolving>,
    /// The people (by address) and the servers this account takes no
    /// notes from, as the server last said.
    blocked_people: Vec<String>,
    blocked_domains: Vec<String>,
    /// The servers hosting conversations of ours that were said to be
    /// out of reach, so each is said once.
    down_hubs: HashSet<String>,
    /// Whether the account is local to its server, and whether the
    /// server's admins set that, once the server said so.
    local_account: Option<(bool, bool)>,
    local_review: Option<local::Review>,
    /// The initiating action and exact name, including the requested host.
    channel_asks: HashMap<String, ChannelAsk>,
    /// What the sign typed in front of a channel's name said of it, by
    /// name as [`hermod_proto::channel_key`] folds it: `&` for one on
    /// this server only, `#` for one that other servers can reach. Kept
    /// from when a command is read until it is carried out.
    asked_reach: HashMap<String, hermod_proto::Reach>,
    /// The private channels being made for other servers to reach,
    /// by room.
    creating_open: HashSet<String>,
    /// The first rosters of channels asked to be made, until the server
    /// answers.
    creating: HashMap<String, moderation::TrustedRoster>,
    /// The person asked for the channel limits, and the answer is on its
    /// way.
    limits_asked: bool,
    /// Private channels asked for, by room: name, key and first roster.
    creating_private: HashMap<String, (String, RoomKey, moderation::TrustedRoster)>,
    /// How channels being made start, by [`hermod_proto::channel_key`]:
    /// done once this account is seen to be the admin.
    channel_setup: HashMap<String, (tokio::time::Instant, NewChannel)>,
    /// What a channel being made starts with, said once it is made: by
    /// [`hermod_proto::channel_key`].
    first_rules_told: HashMap<String, Vec<String>>,
    /// This account's signed device list, as the server has it, checked.
    device_list: Option<hermod_proto::DeviceList>,
    /// The version of the device list this device sent last.
    list_sent: Option<u64>,
    /// Accounts whose device list the server rolled back, said once.
    list_warned: HashSet<String>,
    /// What lookups asked of servers' key logs ([`keylogs`]).
    key_logs: keylogs::Asked,
    /// Reading this account's own entries in its server's log
    /// ([`own_log`]).
    reading_log: own_log::Reading,
    /// Comparing key logs with other members ([`log_views`]).
    log_views: log_views::Views,
    /// One warning per unresolved signed head and one per audit gap.
    removals_told: HashSet<(String, Option<hermod_proto::record::Digest>)>,
    /// When this device last renewed its keys in a room (seconds since
    /// 1970), and what it sent there since.
    renewed: HashMap<String, u64>,
    renewed_unsaved: HashSet<String>,
    sent_since: HashMap<String, u32>,
    /// For each room, how many sends this device renews its keys after
    /// this time ([`renew_limit`]).
    renew_after: HashMap<String, u32>,
    /// Rooms whose epoch mark waits to be posted, and when it goes
    /// ([`mark_delay`]).
    marks_due: HashMap<String, tokio::time::Instant>,
    /// When to look again for rooms whose keys are due to be renewed.
    renew_at: tokio::time::Instant,
    /// See [`renew_due`]: this session's share of the spread.
    renew_spread: Duration,
    /// Channels this device, as an admin, is moving to a new room, by room.
    moves: HashMap<String, channels::PendingMove>,
    /// Channel rule changes this device made that the server has not
    /// taken yet, by room.
    pending_rules: HashMap<String, moderation::PendingRules>,
    controls: accounts::Controls,
    staff_closure: Option<StaffReview>,
    /// Signed offers waiting for the verified group and an explicit reply.
    owner_inbox: Vec<(
        hermod_proto::record::Signed<hermod_proto::control::OwnerChange>,
        Option<String>,
    )>,
    /// Welcome messages this device set as an admin, by room, as their
    /// JSON. Each goes to the server sealed once it has taken rules that
    /// pin it, as it keeps no other.
    welcome_waiting: HashMap<String, PendingWelcome>,
    /// Only this conversation is heard, while set.
    solo: Option<Target>,
    inbox: Vec<InboxItem>,
    /// Invitations waiting for the directory to confirm their sender.
    invites: Vec<(i64, Invite)>,
    /// Contact requests that came with a contact ticket and wait for
    /// this account's server to say whether it holds.
    ticket_waits: Vec<(i64, Invite)>,
    /// Whose contact request came with a ticket that holds, while the
    /// request is taken.
    ticket_passed: HashSet<String>,
    /// Contact links being made: the ticket's hash to the link and its
    /// terms, until the server has the hash.
    pending_contact_links: HashMap<Vec<u8>, (String, LinkTerms)>,
    /// The ticket of a contact link being followed, by the address it
    /// is for, until the contact request is sealed.
    contact_link_tickets: HashMap<String, hermod_proto::JoinTicket>,
    /// We made the account's keys and wait for the server to take them:
    /// another new device may have set the account up first.
    provisional: bool,
    /// The sealed lists last sent, kept on this device once saved.
    sent_vault: Option<Vec<u8>>,
    /// A recovery key typed in, waiting for the server's sealed copy.
    recovering: Option<Hidden>,
    /// See [`Policy::refreshing`].
    refreshing: HashSet<String>,
    /// Accounts to look up again, and when: see [`Session::recheck_due`].
    recheck: HashMap<String, tokio::time::Instant>,
    /// The rooms with messages that wait to be sent, and when the oldest
    /// of them is given up on: see [`Session::flush_outbox`].
    outbox: HashSet<String>,
    outbox_at: Option<tokio::time::Instant>,
    /// The rooms that channels just moved to, where messages wait for
    /// the people who were there to arrive, and when the first of those
    /// waits is over: see [`Session::settling_why`].
    settling: HashMap<String, outbox::Settling>,
    settle_at: Option<tokio::time::Instant>,
    /// When to say again which group this device sees, where a split
    /// was seen: see [`Session::split_due`].
    split_check: Option<tokio::time::Instant>,
    /// Rooms where a change of this device's to the group waits for
    /// the server's answer, since when (or since the last talk there),
    /// and when to look at them next: see [`Session::changes_due`].
    unanswered: HashMap<String, Instant>,
    changes_check: Option<tokio::time::Instant>,
    /// What this device sent to each room that the server has not
    /// answered yet, oldest first, and what it turned away for an epoch
    /// the group has left, to seal again once this device is past it:
    /// see [`Session::message_refused`].
    sent_notes: HashMap<String, VecDeque<messages::SentNote>>,
    /// Still sealed, awaiting the recipient's verified epoch.
    incoming_text: messages::IncomingText,
    to_reseal: HashMap<String, Vec<messages::SentNote>>,
    /// The rooms whose server was found with an older group than this
    /// device had, said once each: see [`Session::group_went_back`].
    groups_went_back: HashSet<String>,
    /// The rooms where someone talks, by the turn's stream, and since
    /// when: the hub holds a joiner's change while someone talks.
    talks_in: HashMap<String, (u32, Instant)>,
    // At most one sealed start per room, until its commit arrives.
    early_starts: HashMap<String, (Came, u32, Vec<u8>)>,
    /// The voices playing from channels and the channel the push-to-talk
    /// key is held on, as the listening settings decide.
    scanner: listen::Scanner,
    /// When the hold time ends.
    listen_at: Option<tokio::time::Instant>,
    /// When to tell the channels which of them this device plays live.
    tell_at: Option<tokio::time::Instant>,
    /// For each channel's room, its guests and those who joined with a
    /// listen-only ticket, as the server that hosts it said.
    passes: HashMap<String, passes::Passes>,
    /// The requests to join this device sent and has no answer from
    /// the server about yet: the channel as it was typed, and the
    /// request's token as text.
    asking: HashMap<String, String>,
    /// For each private channel's room this account joined with a
    /// ticket: the ticket as its maker signed it, as the channel's
    /// server handed it over. This device shows it in the change that
    /// brings it into the encrypted group.
    join_notes: HashMap<String, hermod_proto::TicketRecord>,
    /// With each of those: what this account signed to join with the
    /// ticket, as the channel's server kept it and handed it back.
    /// Shown with the ticket.
    join_accepts: HashMap<String, hermod_proto::JoinAccept>,
    /// The rooms this device joined with a ticket in this session, and
    /// when the channel's server let it in.
    ticket_joins: HashMap<String, Instant>,
    /// For each private channel's room: the accounts that came into
    /// its group with a ticket that did not check out, while this
    /// device was connected. They do not belong in the group
    /// ([`Session::joins_judged`]). The vault has them too
    /// ([`Vault::refused_joins`]), and what counts is both: another
    /// device of this account may clear the vault's before this one
    /// has seen the account go.
    refused_joins: HashMap<String, HashSet<joins::Refused>>,
    /// The keys this server signs with, as `welcome` gave them: what its
    /// closures of its own accounts are checked against.
    report_times: Option<hermod_proto::report::ReportTimes>,
    server_keys: Vec<hermod_proto::federation::ServerKey>,
    /// Why accounts were taken out of rooms' groups, by room id and
    /// account, until it is said that they are gone.
    out_why: HashMap<(String, String), dues::OutWhy>,
    /// The rooms whose leave this device sent and has not forgotten yet:
    /// the vault's list of channels then needs no second one.
    left_sent: HashSet<String>,
    /// This account's own newest device list, as signed.
    own_list: Option<hermod_proto::SignedDeviceList>,
    /// The pairing tickets this device made that the server has not
    /// answered for yet.
    pair_tickets: Vec<hermod_proto::JoinTicket>,
    /// Where the push-to-talk key talked when that was last looked at.
    key_now: Option<Target>,
    /// The held channel the apps were last told.
    held_said: Option<Target>,
    /// The listening settings the apps were last told.
    listening_told: Option<listen::Listening>,
    /// The connections of each room that said their device plays
    /// another channel, by room.
    elsewhere: HashMap<String, HashSet<u32>>,
    /// Whether this device last told each room that it plays another
    /// channel.
    told_elsewhere: HashMap<String, bool>,
    /// Logged out for good: delete the keys when the session ends.
    wipe: bool,
    /// The server's message of the day, as it last said.
    motd_now: Option<String>,
    /// Audio for turns not announced yet, with when it came.
    early: Vec<EarlyFrame>,
    closed_streams: VecDeque<u32>,
    /// How long this session has spent handling what came and what the
    /// app asked, rather than reading the connection: see [`Came`].
    busy: Duration,
    /// Our turn's id, for sealing its audio.
    turn: Turn,
    /// When to sound that our turn is nearly at its time limit.
    warn_at: Option<tokio::time::Instant>,
    /// The id of our last Echo turn: only its playback opens.
    echo_turn: Turn,
    /// An Echo recording was made and its playback is still to come.
    echo_pending: bool,
    /// Others' turn ids seen lately, so a note sent again is ignored.
    seen_turns: HashMap<Turn, Instant>,
    /// Set to end the session, with the reason.
    end: Option<String>,
    /// This device's own history.
    history: History,
    /// Makes the tokens that delete what this device sent from the
    /// server's store.
    removal_key: zeroize::Zeroizing<[u8; 32]>,
    /// How many items of a conversation's history to show.
    history_shown: u32,
    /// How long the server keeps history at most.
    server_retention: Retention,
    /// How long this account keeps its history (**Keep on the server
    /// for**), as the server said at login.
    keep: Retention,
    /// Rooms whose group this device is joining: once the server takes
    /// the join, it asks to be handed their history.
    handoff_wanted: HashMap<String, hermod_proto::binding::Admission>,
    /// The parts of history bundles that opened, by room and due, with
    /// the epochs they handed.
    handoff_parts: HashMap<(String, u64), handoff::Parts>,
    /// Hand-offs of history this device was asked to carry, waiting for
    /// their joiners to check out, by room and due, with when it was
    /// asked.
    held_handoffs: HashMap<String, HashMap<u64, (hermod_proto::due::Due, tokio::time::Instant)>>,
    /// The last hand-off of each room's history, while the stored items
    /// it should open are fetched.
    handoff_checks: HashMap<String, handoff::Check>,
    /// Rooms whose history was handed again after a bad bundle.
    handoff_retried: HashSet<String>,
    /// The devices on each account's signed device list as this device
    /// last saw it, by address: its own and its contacts'.
    seen_devices: BTreeMap<String, BTreeSet<String>>,
    /// Devices new on this account's list, to be said once the server's
    /// list of logins names them.
    new_own_devices: Vec<String>,
    /// The server's channels as staff last listed them, to name one by.
    server_channels: Vec<hermod_proto::ServerChannel>,
    /// Who nudged us lately.
    nudges: HashMap<String, Instant>,
    /// A stored turn playing, or waiting to.
    replay: Option<messages::Replay>,
    /// When a run of contacts' missed voice messages starts by itself.
    auto_play_at: Option<tokio::time::Instant>,
    /// The items such a run could not play, which it leaves out.
    auto_skipped: Vec<i64>,
    /// What [`Event::PlayMissed`] last said.
    said_play_missed: Option<bool>,
    /// What [`Event::Receipts`] last said.
    said_receipts: Option<bool>,
    /// Read receipts gathering to be sent, by room, and when they go.
    receipts_pending: BTreeMap<String, receipts::Seen>,
    receipts_at: Option<tokio::time::Instant>,
    /// The last receipt sent in each room this session.
    receipts_sent: HashMap<String, receipts::Seen>,
    /// The contact's newest receipt in each room.
    seen_by: HashMap<String, receipts::Seen>,
    /// Rooms whose kept receipt was asked for this session.
    seen_asked: HashSet<String>,
    /// A stored talk being downloaded: room and number.
    downloading: Option<(String, u64)>,
    /// Missed voice messages downloaded ahead of playing ([`ahead`]).
    ahead: ahead::Ahead,
    /// The frames of the stored talk being downloaded that came so far:
    /// it comes in parts ([`RoomEvent::Turn`]).
    downloaded: Vec<Vec<u8>>,
    last_played: Option<(String, i64)>,
    /// Our turn's audio as sent, and when it started.
    own_frames: Vec<(u64, Vec<u8>)>,
    /// What our turn is encoded with.
    own_codec: crate::audio::Codec,
    /// The quality of the turn being sent.
    own_quality: crate::audio::Quality,
    /// How much voice each packet of the turn being sent carries, in ms.
    own_packet_ms: u32,
    /// Where automatic quality and automatic packets have brought our
    /// turns, from how the connection kept up, and the choices that
    /// was for: a changed choice starts from the top again.
    adapt: crate::adapt::Adapt,
    /// The automatic quality last said, or the one it starts at.
    quality_said: crate::audio::Quality,
    /// The share of our voice's packets lost over QUIC, smoothed over
    /// the seconds measured, and the loss Opus was last told to prepare
    /// for from it ([`Session::follow_loss`]).
    lost_share: Option<f64>,
    loss_told: u8,
    adapt_for: (
        crate::audio_settings::QualityChoice,
        crate::audio_settings::PacketsChoice,
    ),
    /// The server whose changed highest voice quality was last said,
    /// and that quality ([`Session::limits_changed`]).
    quality_told: Option<(String, crate::audio::Quality)>,
    /// The same for its shortest voice packets.
    packets_told: Option<(String, crate::audio::PacketLength)>,
    /// Half duplex hushed the speakers for our turn.
    hushed: bool,
    /// Our turn began: how it goes out is tallied from now.
    link_begin: bool,
    /// Our turn is over: how its last part went out is judged.
    link_judge: bool,
    own_at: u64,
    own_started: Instant,
    /// A password change waiting for the server's answer.
    changing: Option<PasswordChange>,
    /// Others' profiles as this device knows them, by address.
    profiles: HashMap<String, people::KnownProfile>,
    /// For each private conversation, the members whose keys changed
    /// since this account last spoke there ([`pins`]).
    keys_changed_in: HashMap<String, std::collections::BTreeSet<String>>,
    /// This device's own pins, by conversation (as the vault's prefs key
    /// them): true pinned, false not, whatever the account says.
    local_pins: HashMap<String, bool>,
    /// This device's own order for the lists, if it has one.
    local_sort: Option<SortOrder>,
    /// This device's own Unread first, while it keeps its own order.
    local_unread_first: Option<bool>,
    /// The order last told the app, to tell it again only on a change.
    sort_told: Option<(SortOrder, Option<SortOrder>, bool)>,
    /// `profiles`, `spoke` or the pins and order changed and are to be
    /// kept.
    people_changed: bool,
    /// Who had devices in each group when last looked, by room: joins and
    /// leaves are told from it.
    group_accounts: HashMap<String, std::collections::BTreeSet<String>>,
    /// Strangers in contacts' rooms the user was warned of, by room.
    strangers_told: HashMap<String, std::collections::BTreeSet<String>>,
    /// Our profile key and version as last sent this session.
    profile_sent: Option<hermod_e2ee::ProfileShare>,
    /// Our display name as last told the UI.
    own_shown: Option<String>,
    /// Where our account stands as a bot, from the server
    /// ([`Event::OwnBot`]).
    own_bot: Option<(bool, bool)>,
    /// Accounts the server's admins marked as bots, by address, from the
    /// directory.
    bots: HashSet<String>,
    /// Whether the server was told to hide this connection.
    hidden_sent: bool,
    /// Say who can hear as a turn starts.
    say_listeners: bool,
    /// Always say which server someone on another server is on.
    say_servers: bool,
    /// The people on other servers whose server was said in a
    /// conversation in this session, by room and address
    /// ([`Session::said`]).
    said_from: HashSet<(String, String)>,
}

/// A password change from this device, between its two steps: the OPAQUE
/// login with the current password and the registration of the new one.
struct PasswordChange {
    login: hermod_opaque::ClientLogin,
    registration: hermod_opaque::ClientRegistration,
    current: Hidden,
    new: Hidden,
}

/// Why a session ended.
enum End {
    /// For good: logged out, or something only the person can sort out.
    /// The text is the reason `Closed` gives.
    Final(String),
    /// The server turned the login down, with its reason.
    Refused(Refusal, String),
    /// The connection broke, or the server closed it without saying why.
    Lost(String),
    /// The server said it is restarting and closed the connection: it
    /// expects to be back in about this many seconds.
    Restarting(u32),
}

/// The connection broke while sending: counts as [`End::Lost`].
#[derive(Debug)]
struct LinkLost(String);

impl std::fmt::Display for LinkLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Connection lost: {}", self.0)
    }
}

impl std::error::Error for LinkLost {}

/// What kind of message or command `value` is, for the log: the name of
/// its variant, and nothing of what it carries.
pub fn kind(value: &impl std::fmt::Debug) -> String {
    format!("{value:?}")
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(40)
        .collect()
}

/// Sends on the connection; a failure is the connection being lost.
async fn send_on(link: &mut transport::Link, frame: Frame) -> anyhow::Result<()> {
    if let Frame::Text(text) = &frame
        && tracing::enabled!(tracing::Level::TRACE)
    {
        // The message's kind only: the "type" its JSON starts with.
        let kind: String = text
            .split('"')
            .nth(3)
            .unwrap_or_default()
            .chars()
            .take(40)
            .collect();
        tracing::trace!(message = %kind, "to the server");
    }
    link.send(frame)
        .await
        .map_err(|e| anyhow::Error::new(LinkLost(format!("{e:#}"))))
}

/// What is done with a note that opens as an invitation, before its
/// sender is looked up ([`sift`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sift {
    /// The sender is looked up, and the invitation looked at then.
    Lookup,
    /// The account's server is asked first whether the contact
    /// link's ticket that came with it holds.
    Ticket,
    /// It is not taken, and nobody is asked anything.
    Drop,
}

/// Sorts an invitation by what the account takes (`from`): whether its
/// sender is on the account's own server (`local`) or a contact the
/// account added (`contact`), whether it is a contact request with a
/// contact link's ticket (`ticket`), and whether it answers this
/// account's request to join a channel (`asked`).
///
/// Looking a sender up asks the sender's server, which learns from
/// the question that this account's device is connected. So nobody is
/// looked up whose invitation would be dropped anyway.
fn sift(from: InvitesFrom, local: bool, contact: bool, ticket: bool, asked: bool) -> Sift {
    let taken = match from {
        InvitesFrom::Anyone => true,
        InvitesFrom::Server => local,
        InvitesFrom::Contacts => contact,
    };
    if taken || asked || (ticket && contact) {
        Sift::Lookup
    } else if ticket {
        Sift::Ticket
    } else {
        Sift::Drop
    }
}

/// What the engine keeps from one connection to the next, so that a lost
/// connection costs a pause and not a trip back to the login page.
struct Kept {
    /// The login to come back with: the device token the session started
    /// with, or the one the server gave it. In memory only.
    token: Option<Hidden>,
    /// The person did not ask to stay logged in on this device: the token
    /// is asked for all the same, to reconnect with, but it is never
    /// handed to the app to save, and it is given back to the server when
    /// the session ends.
    session_only: bool,
    /// Our address once logged in, to log in as again.
    address: String,
    /// Logged in at least once.
    got_in: bool,
    /// Logged in on the connection that just ended.
    in_now: bool,
    /// This device's settings the app gave the engine
    /// ([`Kept::is_setting`]), given to each new connection's session.
    settings: Vec<Command>,
    /// What the server last said was wrong before it closed the
    /// connection, such as that the password was changed: the reason
    /// given if it then refuses the kept login. With when it said so:
    /// only what came just before the connection ended counts.
    told: Option<(String, std::time::Instant)>,
    /// Asked to log out for good while not connected: this device's keys
    /// and history are deleted when the engine stops.
    wipe: bool,
    /// How QUIC links ended lately: whether to try it first.
    quic: transport::QuicTrust,
    /// The connection that just ended went over QUIC.
    on_quic: bool,
    /// As server staff: the ids of the reports seen while the app runs.
    /// A report's number is its place here, so it stays the same when
    /// others are resolved, and when the connection is lost and made
    /// again: `server suspend #2` names the report that was number 2
    /// when it was read out.
    report_numbers: Vec<String>,
    /// A run of contacts' missed voice messages was about to start, or
    /// was going, when the connection ended. The next connection starts
    /// it again with what is still missed, though nothing new is.
    auto_play_owed: bool,
    /// Changes to the lists not saved yet when the connection ended: the
    /// next connection makes them again on top of the copy it loads, as
    /// it does over another device's. Otherwise a change whose save the
    /// server never took, such as dropping an invite link it refused, is
    /// lost, and the old copy comes back.
    edits: Vec<Edit>,
    pending_rules: HashMap<String, moderation::PendingRules>,
    pending_welcome: HashMap<String, PendingWelcome>,
    /// Retain cleanup tokens across reconnect, until the vault write
    /// containing their particular removal is acknowledged.
    contact_edits: HashMap<hermod_proto::binding::Id, (u64, usize)>,
    retire_edits: HashMap<String, (hermod_proto::binding::Id, usize)>,
    /// The same for the read marks: what was read here reaches the
    /// account's other devices with the next connection.
    read_marks_edits: Vec<read_marks::Edit>,
    /// What accounts signed to join a channel with a ticket, by room, as
    /// the channel's server handed it on, checked or not: the newest
    /// that checks out says whether its account joined to listen only
    /// ([`Session::ticket_listener`]), and what a guest signed says
    /// when its pass ends. Kept across connections, which the server
    /// can end: a server that then leaves it out frees nobody.
    joins: HashMap<String, Vec<hermod_proto::JoinAccept>>,
    /// The room each room a channel moved to was moved from, as this
    /// device followed the moves: what a guest or a Listener signed for
    /// the room the channel left still holds them in the room it is in
    /// now ([`Session::rooms_back`]).
    moved_from: HashMap<String, String>,
    /// Accounts this device let into a channel's group by a link that
    /// checks out, not the one a move carried, by room: the account,
    /// as addresses are compared, and when it signed to join. A guest
    /// pass signed before that is not the last word on the account
    /// ([`passes::pass_is_over`]).
    rejoined: HashMap<String, Vec<(String, u64)>>,
    /// Verified restart decisions for answering other returning devices.
    /// A dropped connection loses a pending inquiry, never the checks
    /// this device has already completed for an active channel.
    granting: HashMap<String, groups::Service>,
    /// The reports on their way to the server, by id: whom or what each
    /// is about, as said.
    reports_out: HashMap<String, String>,
    /// What goes besides a report once the server says that it has
    /// it, by the report's id: the copy for a channel's staff, and
    /// whom to block. Kept across connections: the server can end one
    /// between taking the report and saying so.
    reports_after: HashMap<String, reporting::After>,
    /// The report the person last read in review, with the request it
    /// was made from. Sending that request sends this report, and not
    /// one made again from what the device holds by then. Kept across
    /// connections: the server can end one while the person reads.
    reviewed: Option<(reporting::ReportRequest, reporting::Made)>,
}

impl Kept {
    fn rule_deadline(&self) -> Option<tokio::time::Instant> {
        self.pending_rules
            .values()
            .filter_map(|p| p.deadline)
            .chain(self.pending_welcome.values().map(|w| w.deadline))
            .min()
    }

    fn expire_rules(&mut self, events: &mut (dyn FnMut(Event) + Send), final_end: bool) {
        let now = tokio::time::Instant::now();
        self.pending_welcome.retain(|_,w|{
            if final_end||w.deadline<=now{
                events(Event::Say("The connection ended before the welcome message was confirmed. Check the channel rules.".into()));
                false
            }else{true}
        });
        self.pending_rules.retain(|id,pending|{
            if final_end||pending.deadline.is_some_and(|at|at<=now) {
                self.pending_welcome.remove(id);
                events(Event::Say("The connection ended before your channel changes were confirmed. Check the rules before trying again.".into()));
                false
            } else { true }
        });
    }

    fn new(login: &Login) -> Kept {
        Kept {
            // A saved device token is still good after a login with it; a
            // one-time link's is not, but the server then gives a new one.
            token: match &login.secret {
                Secret::Token(token) => Some(token.clone()),
                _ => None,
            },
            session_only: login.remember_as.is_none(),
            address: String::new(),
            got_in: false,
            in_now: false,
            settings: Vec::new(),
            told: None,
            wipe: false,
            quic: transport::QuicTrust::default(),
            on_quic: false,
            report_numbers: Vec::new(),
            auto_play_owed: false,
            edits: Vec::new(),
            pending_rules: HashMap::new(),
            pending_welcome: HashMap::new(),
            contact_edits: HashMap::new(),
            retire_edits: HashMap::new(),
            read_marks_edits: Vec::new(),
            joins: HashMap::new(),
            moved_from: HashMap::new(),
            rejoined: HashMap::new(),
            granting: HashMap::new(),
            reports_out: HashMap::new(),
            reports_after: HashMap::new(),
            reviewed: None,
        }
    }

    /// Whether `command` sets something of this device that every
    /// session needs told again.
    fn is_setting(command: &Command) -> bool {
        matches!(
            command,
            Command::SayListeners(_)
                | Command::SayServers(_)
                | Command::HistoryLimits(_)
                | Command::Solo(_)
                | Command::Select(_)
                | Command::SetTalkMode(_)
                | Command::SetVoiceAhead { .. }
                | Command::SetMetered(_)
                | Command::PushSubscribe(_)
                | Command::PushUnsubscribe
        )
    }

    /// Remembers a setting, in place of the last of its kind.
    fn keep_setting(&mut self, command: &Command) {
        if !Kept::is_setting(command) {
            return;
        }
        // These are the two values of one switch. Turning it off must
        // also release the subscription held only in this engine's memory.
        let push = |c: &Command| matches!(c, Command::PushSubscribe(_) | Command::PushUnsubscribe);
        self.settings.retain(|kept| {
            std::mem::discriminant(kept) != std::mem::discriminant(command)
                && !(push(kept) && push(command))
        });
        self.settings.push(command.clone());
    }

    /// The login for the next connection: the first one as asked, later
    /// ones with the kept token. None if there is nothing to log in with.
    fn login(&self, first: &Login) -> Option<Login> {
        if !self.got_in {
            return Some(first.clone());
        }
        Some(Login {
            server: first.server.clone(),
            username: self.address.clone(),
            secret: Secret::Token(self.token.clone()?),
            remember_as: None,
            key_store: first.key_store.clone(),
            keep_trying: first.keep_trying,
        })
    }
}

/// What a press of the talk key, or anything else that needs the server,
/// is answered with while the connection is down.
pub const NOT_CONNECTED: &str = "Not connected. Reconnecting.";
/// Said once when the connection is lost or the server restarts.
pub const CONNECTION_LOST: &str = "Connection lost. Reconnecting.";
/// Said when the session is back.
pub const RECONNECTED: &str = "Reconnected.";
/// How long before the connection ends what the server said still counts
/// as why it ended.
const TOLD_BEFORE_CLOSING: Duration = Duration::from_secs(10);
/// The longest a server's own estimate of its restart is waited out
/// before trying anyway.
const MAX_RESTART_WAIT: Duration = Duration::from_secs(300);
/// The pauses between tries: 1, 2, 4... seconds, at most this.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(30);

/// The pauses between tries to reconnect: 1, 2, 4... up to 30 seconds,
/// each with a random part so that everyone a server dropped does not
/// come back in the same instant. It never gives up.
fn retry_pauses() -> impl Iterator<Item = Duration> {
    backon::ExponentialBuilder::default()
        .with_min_delay(Duration::from_secs(1))
        .with_max_delay(MAX_RETRY_WAIT)
        .with_factor(2.0)
        .with_jitter()
        .without_max_times()
        .build()
        .map(|pause| pause.min(MAX_RETRY_WAIT))
}

/// Answers a command while there is no connection. Settings are kept for
/// the next session; talking is refused out loud; the rest is refused
/// too, but for what only looks something up, which is let pass in
/// silence. Gives the reason to stop, if asked to.
fn offline_command<S: Speaker>(
    command: Option<Command>,
    kept: &mut Kept,
    speaker: &mut S,
    events: &mut (dyn FnMut(Event) + Send),
) -> Option<String> {
    let Some(command) = command else {
        return Some(LOGGED_OUT.into());
    };
    let (command, scripted) = match command {
        Command::Scripted(inner) => (*inner, true),
        other => (other, false),
    };
    match command {
        Command::Quit => return Some(LOGGED_OUT.into()),
        ref setting if Kept::is_setting(setting) => kept.keep_setting(setting),
        Command::Talk | Command::TalkToggle | Command::TalkReply => {
            speaker.tone(Tone::Busy);
            events(Event::Say(NOT_CONNECTED.into()));
        }
        Command::Log(level) => crate::logs::set_level(level),
        Command::TalkStart(to) => {
            speaker.tone(Tone::Busy);
            events(Event::Talking {
                on: false,
                to: Some(to),
                scripted,
            });
            events(Event::Say(NOT_CONNECTED.into()));
        }
        Command::SetVox(on) => {
            set_vox(on, events);
            events(Event::Say(vox_words(on).into()));
        }
        // Nothing is on, and nothing is asked of the server.
        Command::TalkStop
        | Command::VoiceHeard(_)
        | Command::MicTooSlow(_)
        | Command::StopPlaying
        | Command::History(_)
        | Command::MarkHeard { .. }
        | Command::MarkRead(_)
        | Command::MarkUnread { .. }
        | Command::UndoMark
        | Command::Viewing(_)
        | Command::ReadItem { .. }
        | Command::Background(_)
        | Command::GiveBackLogin => {}
        Command::Send(ClientMessage::ForgetDevice { device: None }) => {
            // Logging out for good: the keys here go when the engine
            // stops, which the app asks for next. The server cannot be
            // told now.
            kept.wipe = true;
            kept.token = None;
            events(Event::Say(
                "Logged out on this device. The server could not be told: this login stays listed under Devices on your account until you remove it there.".into(),
            ));
        }
        _ => events(Event::Say(NOT_CONNECTED.into())),
    }
    None
}

/// Waits `pause` with no connection, answering commands meanwhile. The
/// reason to stop, if asked to before it is over.
async fn offline<S: Speaker>(
    pause: Duration,
    packets: &mut UnboundedReceiver<crate::audio::MicPacket>,
    commands: &mut UnboundedReceiver<Command>,
    kept: &mut Kept,
    speaker: &mut S,
    events: &mut (dyn FnMut(Event) + Send),
) -> Option<String> {
    let until = tokio::time::Instant::now() + pause;
    loop {
        tokio::select! {
            _ = sleep_until(kept.rule_deadline()) => kept.expire_rules(events,false),
            _ = tokio::time::sleep_until(until) => return None,
            command = commands.recv() => {
                if let Some(reason) = offline_command(command, kept, speaker, events) {
                    return Some(reason);
                }
            }
            packet = packets.recv() => {
                if packet.is_none() {
                    return Some("The microphone stopped.".into());
                }
            }
        }
    }
}

/// Keeps hands-free on or off, and tells the app.
fn set_vox(on: bool, events: &mut dyn FnMut(Event)) {
    if let Err(e) = crate::audio_settings::update(|s| s.vox = on) {
        tracing::warn!("keeping voice activity: {e:#}");
    }
    events(Event::Vox(on));
}

fn vox_words(on: bool) -> &'static str {
    if on {
        "Voice activity on: talking starts when you speak and stops when you go quiet."
    } else {
        "Voice activity off: talk with the push-to-talk key."
    }
}

/// Deletes this device's keys and history for an account, as logging out
/// for good does, when there is no session to do it.
async fn wipe_device(key_store: &std::path::Path) -> anyhow::Result<()> {
    let store_key = crate::links::store_key(key_store).map_err(anyhow::Error::msg)?;
    let keys = Device::open_with_key(Some(key_store), Some(&*store_key)).await?;
    keys.destroy()
        .await
        .context("Deleting this device's encryption keys")?;
    crate::history::destroy(key_store).context("Deleting this device's history")?;
    crate::links::forget_store_key(key_store);
    Ok(())
}

/// Logs in and runs until the UI quits or the session ends for good.
///
/// A connection that is lost, or a server that says it is restarting, does
/// not end the session: the engine says so once ([`Event::Reconnecting`],
/// "Connection lost. Reconnecting.", the connection-lost sound), then
/// connects and logs in again with the device's kept login, pausing 1, 2,
/// 4... up to 30 seconds between tries (after the time a restarting
/// server gave), for as long as it runs. Back in, it says "Reconnected."
/// and the session carries on: its rooms are joined again from the lists.
///
/// The kept login is the device token. When the person did not ask to
/// stay logged in, the engine still asks the server for one, keeps it in
/// memory only, never hands it to the app, and gives it back when the
/// session ends; so reconnecting never asks for the password again, and
/// nothing is left on disk.
///
/// A fault in the engine itself (a panic) is treated like a lost
/// connection: it is said, and the session is taken up again, unless it
/// keeps happening.
///
/// Not tried again: a login the server refuses for good (the password
/// was changed, the device logged out, the keys changed, the account
/// disabled) and a protocol version it does not speak. Those end the
/// session with the reason, as a first login that fails does.
pub async fn run<M: Mic, S: Speaker>(
    login: Login,
    mic: &M,
    mut packets: UnboundedReceiver<crate::audio::MicPacket>,
    speaker: &mut S,
    mut commands: UnboundedReceiver<Command>,
    events: &mut (dyn FnMut(Event) + Send),
) {
    use futures_util::FutureExt;
    speaker.set_echo_reference(mic.echo_reference());
    let mut kept = Kept::new(&login);
    // When the engine last stopped on a fault of its own.
    let mut faults: Vec<std::time::Instant> = Vec::new();
    let reason = loop {
        // A panic in the engine must not leave the app with a session
        // that looks alive and is not: it is caught here, said, and the
        // session is taken up again like after a lost connection. What
        // is kept is plain data, safe to read after a panic. The panic
        // hook has written the crash report by now.
        let ran = std::panic::AssertUnwindSafe(run_kept(
            &login,
            &mut kept,
            mic,
            &mut packets,
            speaker,
            &mut commands,
            events,
        ))
        .catch_unwind()
        .await;
        match ran {
            Ok(reason) => break reason,
            Err(_) => {
                tracing::error!("the engine stopped unexpectedly");
                // Said now, and the app carries on: the next start need
                // not say that Hermod closed unexpectedly.
                crate::crash::mark_seen();
                faults.retain(|at| at.elapsed() < FAULT_WINDOW);
                faults.push(std::time::Instant::now());
                if faults.len() >= MAX_FAULTS || kept.login(&login).is_none() || !kept.got_in {
                    break ENGINE_STOPPED.to_string();
                }
                mic.end_turn(0, false);
                speaker.tone(Tone::ConnectionLost);
                events(Event::Reconnecting);
                events(Event::Say(format!("{ENGINE_STOPPED} Reconnecting.")));
            }
        }
    };
    kept.expire_rules(events, true);
    tracing::info!("closed: {reason}");
    if kept.wipe
        && let Some(key_store) = &login.key_store
        && let Err(e) = wipe_device(key_store).await
    {
        tracing::warn!("deleting this device's keys and history: {e:#}");
    }
    let lost = reason != LOGGED_OUT && reason != LOGIN_CANCELLED;
    let logged_out = reason == LOGGED_OUT;
    if lost {
        speaker.tone(Tone::ConnectionLost);
    } else if logged_out {
        speaker.tone(Tone::Disconnected);
    }
    events(Event::Closed(reason));
    if lost || logged_out {
        // Long enough for the sound to play before the speakers close.
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
}

/// What is said when the engine itself stops on a fault.
pub const ENGINE_STOPPED: &str =
    "Hermod's connection to the server stopped unexpectedly. A crash report is in the log folder.";
/// The engine is started again after a fault of its own, but not more
/// than this many times in [`FAULT_WINDOW`]: then the fault only repeats.
const MAX_FAULTS: usize = 3;
const FAULT_WINDOW: Duration = Duration::from_secs(120);

/// [`run`] without its handling of the engine's own faults: runs until
/// the session ends for good, and gives the reason.
async fn run_kept<M: Mic, S: Speaker>(
    login: &Login,
    kept: &mut Kept,
    mic: &M,
    packets: &mut UnboundedReceiver<crate::audio::MicPacket>,
    speaker: &mut S,
    commands: &mut UnboundedReceiver<Command>,
    events: &mut (dyn FnMut(Event) + Send),
) -> String {
    // The pauses of the outage in progress; None while all is well.
    let mut pauses: Option<Box<dyn Iterator<Item = Duration> + Send>> = None;
    let mut pause: Option<Duration> = None;
    loop {
        if let Some(pause) = pause.take() {
            tracing::info!(
                seconds = pause.as_secs_f32(),
                "waiting before connecting again"
            );
            if let Some(reason) = offline(pause, packets, commands, kept, speaker, events).await {
                break reason;
            }
        }
        let Some(mut attempt) = kept.login(login) else {
            break "The connection was lost, and this device has no saved login. Log in again."
                .to_string();
        };
        let resumed = kept.got_in;
        kept.in_now = false;
        kept.on_quic = false;
        let try_quic = kept.quic.allowed();
        let span = tracing::info_span!("conn", id = %crate::logs::span_id());
        let ended = async {
            // Finding and reaching the server can take a while when the
            // network is down: while coming back, commands are answered
            // meanwhile, so a press of the talk key is refused at once.
            let mut terms = (None, None);
            if matches!(attempt.secret, Secret::Signup { .. } | Secret::Reset) {
                attempt.server = find_server(&attempt.server, &attempt.username, events).await?;
                let mut flow = email::Flow {
                    url: &attempt.server,
                    commands,
                    events,
                };
                if matches!(attempt.secret, Secret::Reset) {
                    return Ok(End::Final(
                        flow.reset(&attempt.username).await.unwrap_or_else(|s| s),
                    ));
                }
                terms = match flow.signup().await {
                    Ok(terms) => terms,
                    Err(reason) => return Ok(End::Final(reason)),
                };
            }
            let route = if resumed {
                let connecting = connect(&attempt, try_quic);
                tokio::pin!(connecting);
                loop {
                    tokio::select! {
                        _ = sleep_until(kept.rule_deadline()) => kept.expire_rules(events,false),
                        route = &mut connecting => break route,
                        command = commands.recv() => {
                            if let Some(reason) =
                                offline_command(command, kept, speaker, events)
                            {
                                return Ok(End::Final(reason));
                            }
                        }
                    }
                }
            } else {
                connect(&attempt, try_quic).await
            };
            let (mut route, found) = route?;
            route.terms = terms;
            kept.on_quic = route.link.is_quic();
            if let Some(found) = found.filter(|_| !resumed) {
                events(Event::Say(found));
            }
            session(
                attempt, route, resumed, kept, mic, packets, speaker, commands, events,
            )
            .await
        }
        .instrument(span)
        .await;

        if kept.on_quic && quic_lost(&ended) {
            kept.quic.lost();
        }
        // Whether to try again, and after how long at least.
        let (why, wait_first) = match ended {
            Ok(End::Final(reason)) => break reason,
            Ok(End::Restarting(seconds)) => (
                "The server is restarting.".to_string(),
                Duration::from_secs(u64::from(seconds)).min(MAX_RESTART_WAIT),
            ),
            Ok(End::Lost(reason)) => (reason, Duration::ZERO),
            Ok(End::Refused(Refusal::ForNow, text)) if kept.got_in || login.keep_trying => {
                (text, Duration::ZERO)
            }
            Ok(End::Refused(refusal, text)) => {
                events(Event::LoginRefused(refusal));
                // What the server said before it closed the connection
                // says more than its refusing the login after.
                break match kept.told.take().filter(|_| resumed) {
                    Some((told, _)) => told,
                    None => text,
                };
            }
            Err(e) => {
                let lost = e.downcast_ref::<LinkLost>().is_some();
                tracing::warn!("session ended: {e:#}");
                // Coming back, anything before the login counts as not
                // reaching the server yet. Logged in, only a broken
                // connection does: any other fault would only repeat.
                if lost || ((resumed || login.keep_trying) && !kept.in_now) {
                    (format!("{e:#}"), Duration::ZERO)
                } else {
                    break format!("{e:#}");
                }
            }
        };
        if !kept.got_in && !login.keep_trying {
            // The first login never got in: for the login page to say.
            break why;
        }
        tracing::info!("connection ended, trying again: {why}");
        if kept.in_now || pauses.is_none() {
            // A new outage: said once, then tried quietly.
            speaker.tone(Tone::ConnectionLost);
            events(Event::Reconnecting);
            events(Event::Say(if kept.got_in {
                CONNECTION_LOST.to_string()
            } else {
                format!("{}. Trying again.", sentence(&why))
            }));
            pauses = None;
        }
        let next = pauses
            .get_or_insert_with(|| Box::new(retry_pauses()))
            .next()
            .unwrap_or(MAX_RETRY_WAIT);
        pause = Some(wait_first + next);
    }
}

/// A connection to the server, not logged in yet.
struct Route {
    terms: (Option<String>, Option<u64>),
    url: String,
    web: WebPages,
    link: transport::Link,
}

/// Whether a connection ended because its link broke or went silent,
/// not because the server closed it or a login was refused.
fn quic_lost(ended: &anyhow::Result<End>) -> bool {
    match ended {
        Ok(End::Lost(reason)) => reason != SERVER_CLOSED,
        Ok(_) => false,
        Err(e) => e.downcast_ref::<LinkLost>().is_some(),
    }
}

/// Finds the server for `login` and connects to it, over QUIC first if
/// `try_quic` and the server takes it. Also what to say of finding it,
/// if anything.
async fn connect(login: &Login, try_quic: bool) -> anyhow::Result<(Route, Option<String>)> {
    let (url, quic, web, found) = connect_route(login).await?;
    tracing::info!("connecting to {url}");
    let quic = quic.filter(|_| try_quic);
    let link = transport::connect(&url, quic.as_ref()).await?;
    Ok((
        Route {
            url,
            web,
            link,
            terms: (None, None),
        },
        found,
    ))
}

/// How long to wait for the server to give us the floor.
const FLOOR_WAIT: Duration = Duration::from_secs(5);

/// Storage acknowledgments have no wire id. Reopen the connection on a
/// missed deadline so a late answer cannot finish the next write.
const ANSWER_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
struct PendingSave {
    count: usize,
    due: tokio::time::Instant,
}

/// Arm the timer only for a sealed message the server can accept.
/// On failure, keep unsaved edits local and never enter the waiting state.
fn save_deadline(
    size: usize,
    limit: usize,
    now: tokio::time::Instant,
) -> Option<tokio::time::Instant> {
    (size <= limit).then(|| now + ANSWER_WAIT)
}

#[test]
fn a_save_at_the_limit_has_a_deadline_and_oversized_edits_never_wait() {
    let start = tokio::time::Instant::now();
    for limit in [hermod_proto::MAX_VAULT, hermod_proto::MAX_MARKS] {
        assert_eq!(
            save_deadline(limit, limit, start),
            Some(start + ANSWER_WAIT)
        );
        assert_eq!(save_deadline(limit + 1, limit, start), None);
    }
}

/// How long the floor may take, when another server gives it, before
/// the app says it is waiting for that server.
const SLOW_FLOOR: Duration = Duration::from_secs(1);

/// What the server says to a message past its budget, which it drops.
const SLOW_DOWN: &str = "You are sending too fast. Slow down.";

/// How long the encoder has to hand over a turn's last frame after
/// letting go, before the turn ends without it.
const RELEASE_WAIT: Duration = Duration::from_secs(2);

/// How long an incoming turn may go without a frame before it ends here:
/// voice is sent all through a turn, silence included.
const STREAM_SILENCE: Duration = Duration::from_secs(15);
/// How long before a turn's time limit to sound a warning.
const TIME_WARNING: Duration = Duration::from_secs(5);
/// What a session ended by quitting says.
const LOGGED_OUT: &str = "Logged out.";
/// How long quitting waits for changes to the vault to be saved.
const QUIT_SAVING: Duration = Duration::from_secs(3);
/// What a login given up while it asked for a code says.
const LOGIN_CANCELLED: &str = "Login canceled.";
/// The server closed the connection without saying why.
const SERVER_CLOSED: &str = "The server closed the connection.";
/// How long audio may wait for its turn's start message.
const EARLY_KEEP: Duration = Duration::from_secs(1);
/// At most a second of it, in the shortest packets.
const MAX_EARLY: usize = 100;
/// How long audio sealed in the epoch after this device's may wait for
/// the change that brings it there: over federation the audio and the
/// change come different ways ([`Incoming::ahead`]).
const AHEAD_KEEP: Duration = Duration::from_secs(2);

/// When audio came that waits for something to come after it ([`EARLY_KEEP`],
/// [`AHEAD_KEEP`]): by the clock, and by how long the session had then
/// spent busy ([`Session::busy`]). It has waited only as long as the
/// session was free to read what it waits for. The connection is read
/// one message at a time: while a slow change is taken in, the message
/// that starts a turn may already be waiting behind it, and the time
/// spent on the change is not time it failed to come.
#[derive(Clone, Copy)]
struct Came {
    at: Instant,
    busy: Duration,
}

/// Datagrams can beat the start on the live link. When the start
/// has arrived but is sealed in the next epoch, wait for its commit
/// within the same bound as an ongoing turn. Never reset arrival time.
struct EarlyFrame {
    stream: u32,
    came: Came,
    bytes: Vec<u8>,
    ahead: bool,
}

impl EarlyFrame {
    fn fresh(&self, now: Instant, busy: Duration) -> bool {
        let limit = if self.ahead { AHEAD_KEEP } else { EARLY_KEEP };
        self.came.waited(now, busy) < limit
    }
}

impl Came {
    /// How long it has waited at `now`, with the session busy for
    /// `busy` in all.
    fn waited(self, now: Instant, busy: Duration) -> Duration {
        now.saturating_duration_since(self.at)
            .saturating_sub(busy.saturating_sub(self.busy))
    }
}
/// Most incoming turns followed at once; more are not heard.
const MAX_INCOMING: usize = 16;

/// The signed rule pins the hash first. Only an echo of our exact sealed
/// copy proves the server took the message as well.
struct PendingWelcome {
    json: Vec<u8>,
    sent: Option<(u64, Vec<u8>)>,
    deadline: tokio::time::Instant,
}

/// Sleeps until `at`, or forever without one.
async fn sleep_until(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// What every first message of a login carries besides the secret.
#[derive(Clone)]
struct Hello {
    url: String,
    terms: (Option<String>, Option<u64>),
    username: String,
    device: Option<String>,
    key_device: Option<String>,
}

/// The next frame from the server: `pending`, if a frame is waiting
/// there, or the next one in.
async fn next_frame(
    pending: &mut Option<Frame>,
    link: &mut transport::Link,
) -> Option<Result<Frame, String>> {
    if let Some(frame) = pending.take() {
        return Some(Ok(frame));
    }
    link.recv().await
}

/// A frame as if the server had sent `message` as an error: how a login
/// that fails on this side (a wrong password shows here, not on the
/// server) ends the same way as one the server refuses.
fn error_frame(message: &str) -> Frame {
    Frame::Text(
        ServerMessage::Error {
            message: message.to_string(),
        }
        .to_json(),
    )
}

/// "passwords need 8 characters" as a sentence.
fn capitalize_sentence(text: &str) -> String {
    let text = text.trim().trim_end_matches('.');
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect::<String>() + ".",
        None => String::new(),
    }
}

/// Turns an OPAQUE failure into words for the person.
fn opaque_problem(e: hermod_opaque::Error) -> String {
    match e {
        hermod_opaque::Error::WrongPassword => "Wrong address or password.".into(),
        hermod_opaque::Error::Malformed => {
            "Login failed: the server's reply was not valid. Try again.".into()
        }
        hermod_opaque::Error::Internal(e) => format!("Login failed: {e}"),
    }
}

/// The steps of a login before the session proper. A token is sent as it
/// is. A password never leaves this device: the login is an OPAQUE
/// exchange (the app runs Argon2 on the password, off the async threads),
/// and an account with a second factor on is asked for a code
/// ([`Event::SecondFactorNeeded`], answered with
/// [`Command::SecondFactor`]). A sign-up registers the password the same
/// way. The server's answer after these steps (a welcome, or why not),
/// to handle as the session's first message; or, as `Err`, why the
/// session ends at once.
async fn login_steps(
    link: &mut transport::Link,
    hello: Hello,
    secret: Secret,
    kept: &mut Kept,
    commands: &mut UnboundedReceiver<Command>,
    events: &mut (dyn FnMut(Event) + Send),
) -> anyhow::Result<Result<Option<Frame>, End>> {
    let Hello {
        username,
        device,
        key_device,
        url,
        terms: (email, rules),
    } = hello.clone();
    // The next frame, or why the connection ended.
    async fn next(link: &mut transport::Link) -> Result<Frame, End> {
        match link.recv().await {
            Some(Ok(frame)) => Ok(frame),
            Some(Err(e)) => Err(End::Lost(format!("Connection lost: {e}"))),
            None => Err(End::Lost(SERVER_CLOSED.into())),
        }
    }
    let send = |msg: ClientMessage| Frame::Text(msg.to_json());
    match secret {
        Secret::Reset => Ok(Err(End::Final(LOGIN_CANCELLED.into()))),
        Secret::Token(token) => {
            let first = ClientMessage::TokenLogin {
                token: token.expose().to_string(),
                protocol: PROTOCOL_VERSION,
                device,
                key_device,
            };
            send_on(link, send(first)).await?;
            Ok(Ok(None))
        }
        Secret::Password(password) => {
            let (client, request) = match hermod_opaque::login_start(password.expose()) {
                Ok(started) => started,
                Err(e) => return Ok(Ok(Some(error_frame(&opaque_problem(e))))),
            };
            let first = ClientMessage::LoginStart {
                username,
                request,
                protocol: PROTOCOL_VERSION,
                device,
                key_device,
            };
            send_on(link, send(first)).await?;
            let frame = match next(link).await {
                Ok(frame) => frame,
                Err(reason) => return Ok(Err(reason)),
            };
            let response = match &frame {
                Frame::Text(t) => match ServerMessage::from_json(t) {
                    Ok(ServerMessage::LoginChallenge { response }) => response,
                    _ => return Ok(Ok(Some(frame))),
                },
                Frame::Binary(_) => return Ok(Ok(Some(frame))),
            };
            let finished =
                tokio::task::spawn_blocking(move || client.finish(password.expose(), &response))
                    .await?;
            let finalization = match finished {
                Ok(finalization) => finalization,
                Err(e) => return Ok(Ok(Some(error_frame(&opaque_problem(e))))),
            };
            send_on(link, send(ClientMessage::LoginFinish { finalization })).await?;
            // A welcome, or a code to give first.
            loop {
                let frame = match next(link).await {
                    Ok(frame) => frame,
                    Err(reason) => return Ok(Err(reason)),
                };
                let (totp, problem) = match &frame {
                    Frame::Text(t) => match ServerMessage::from_json(t) {
                        Ok(ServerMessage::SecondFactorNeeded { totp, problem }) => (totp, problem),
                        _ => return Ok(Ok(Some(frame))),
                    },
                    Frame::Binary(_) => return Ok(Ok(Some(frame))),
                };
                events(Event::SecondFactorNeeded {
                    totp,
                    problem: problem.map(|p| one_line(&p, MAX_SERVER_TEXT)),
                });
                // Wait for the code, or for the server to give up.
                let code = loop {
                    tokio::select! {
                        command = commands.recv() => match command {
                            None | Some(Command::Quit) => {
                                return Ok(Err(End::Final(LOGIN_CANCELLED.into())));
                            }
                            Some(Command::SecondFactor(code)) => break code,
                            Some(setting) if Kept::is_setting(&setting)=>kept.keep_setting(&setting),
                            Some(other) => {
                                tracing::info!(
                                    command = %kind(&other),
                                    "a command while logging in; ignored"
                                );
                            }
                        },
                        frame = next(link) => match frame {
                            Ok(frame) => return Ok(Ok(Some(frame))),
                            Err(reason) => return Ok(Err(reason)),
                        },
                    }
                };
                send_on(
                    link,
                    send(ClientMessage::LoginCode {
                        code: code.expose().trim().to_string(),
                    }),
                )
                .await?;
            }
        }
        Secret::Signup {
            password,
            invite,
            note,
        } => {
            if let Err(problem) = hermod_opaque::check_new_password(password.expose()) {
                return Ok(Ok(Some(error_frame(&problem))));
            }
            let (client, request) = match hermod_opaque::register_start(password.expose()) {
                Ok(started) => started,
                Err(e) => return Ok(Ok(Some(error_frame(&opaque_problem(e))))),
            };
            let for_login = password.clone();
            let first = ClientMessage::SignupStart {
                username,
                email: email.clone(),
                rules,
                request,
                protocol: PROTOCOL_VERSION,
                invite: invite.filter(|i| !i.trim().is_empty()),
                note,
                device,
                key_device,
            };
            send_on(link, send(first)).await?;
            let frame = match next(link).await {
                Ok(frame) => frame,
                Err(reason) => return Ok(Err(reason)),
            };
            let response = match &frame {
                Frame::Text(t) => match ServerMessage::from_json(t) {
                    Ok(ServerMessage::SignupChallenge { response }) => response,
                    _ => return Ok(Ok(Some(frame))),
                },
                Frame::Binary(_) => return Ok(Ok(Some(frame))),
            };
            let finished =
                tokio::task::spawn_blocking(move || client.finish(password.expose(), &response))
                    .await?;
            let record = match finished {
                Ok(record) => record,
                Err(e) => return Ok(Ok(Some(error_frame(&opaque_problem(e))))),
            };
            send_on(link, send(ClientMessage::SignupFinish { record })).await?;
            let Some(address) = email else {
                return Ok(Ok(None));
            };
            let frame = match next(link).await {
                Ok(frame) => frame,
                Err(reason) => return Ok(Err(reason)),
            };
            let Frame::Text(t) = &frame else {
                return Ok(Ok(Some(frame)));
            };
            use hermod_proto::email::Event as Reply;
            let Ok(ServerMessage::Email {
                event: Reply::SignupCode { username },
            }) = ServerMessage::from_json(t)
            else {
                return Ok(Ok(Some(frame)));
            };
            let mut flow = email::Flow {
                url: &url,
                commands,
                events,
            };
            match flow.verify(&username, &address, false).await {
                Ok(Reply::SignupVerified { pending: true }) => Ok(Ok(Some(Frame::Text(
                    ServerMessage::SignupPending {
                        address: hello.username,
                    }
                    .to_json(),
                )))),
                Ok(Reply::SignupVerified { pending: false }) => {
                    *link = transport::connect(&url, None).await?;
                    Box::pin(login_steps(
                        link,
                        hello,
                        Secret::Password(for_login),
                        kept,
                        commands,
                        events,
                    ))
                    .await
                }
                Err(reason) => Ok(Err(End::Final(reason))),
                _ => Ok(Err(End::Final("Check your sign-up and try again.".into()))),
            }
        }
    }
}

/// One connection's session, from logging in on `route` to its end.
/// `resumed` when it carries on a session whose connection was lost.
#[allow(clippy::too_many_arguments)]
async fn session<M: Mic, S: Speaker>(
    login: Login,
    route: Route,
    resumed: bool,
    kept: &mut Kept,
    mic: &M,
    packets: &mut UnboundedReceiver<crate::audio::MicPacket>,
    speaker: &mut S,
    commands: &mut UnboundedReceiver<Command>,
    events: &mut (dyn FnMut(Event) + Send),
) -> anyhow::Result<End> {
    let Route {
        url,
        web,
        mut link,
        terms,
    } = route;
    // For a suspension that is said before the server names itself.
    let login_domain = domain_of(&login.username).unwrap_or_default();
    tracing::debug!(key_store = ?login.key_store, username = %login.username, "opening keys");
    let key_store = login.key_store.clone();
    // The key store and the history are encrypted files (SQLCipher), with a
    // key kept apart from them. A build that links plain SQLite would keep
    // them in the clear, so it refuses instead.
    let store_key = match &key_store {
        Some(path) => {
            if !hermod_e2ee::cipher_available().await {
                anyhow::bail!(
                    "This copy of Hermod was built without file encryption (SQLCipher), so it will not keep keys on this computer."
                );
            }
            Some(crate::links::store_key(path).map_err(|e| {
                anyhow::anyhow!("Could not open this device's encryption keys: {e}")
            })?)
        }
        None => None,
    };
    let echo = LocalKey::new()?;
    // From here on, every way out of the session closes the key store
    // and the history, so that they are let go of before the app hears
    // that the session closed: an app that logs in again at once finds
    // them free.
    let mut keys = match Device::open_with_key(key_store.as_deref(), store_key.as_deref()).await {
        Ok(keys) => keys,
        Err(e) if e.downcast_ref::<hermod_e2ee::KeyStoreInUse>().is_some() => {
            anyhow::bail!(
                "This account is open in another Hermod app on this computer. Close that one first"
            )
        }
        Err(e) => return Err(e.context("Could not open this device's encryption keys")),
    };
    tracing::info!(
        device = keys.id(),
        bound_to = keys.address(),
        has_secret = keys.secret().is_some(),
        "keys opened"
    );
    let opened = open_history(
        &mut keys,
        key_store.as_ref().map(|k| crate::history::path_for(k)),
        store_key.as_deref(),
    )
    .await;
    let (history, removal_key) = match opened {
        Ok(opened) => opened,
        Err(e) => {
            close_stores(keys, None).await;
            return Err(e);
        }
    };
    // Room requests made before the challenge came.
    let mut room_queue: Vec<Frame> = Vec::new();
    // How our turn is going out, to lower its quality when the
    // connection cannot keep up.
    let mut health = transport::TurnHealth::default();
    let mut sent = SentAudio::default();

    // A device token is always asked for: to stay logged in with, or
    // else only to come back with after a lost connection ([`Kept`]). A
    // login with a device token gets no new one.
    let device = Some(
        login
            .remember_as
            .clone()
            .unwrap_or_else(|| format!("{} (until it closes)", crate::links::device_label())),
    );
    let key_device = Some(keys.id().to_string());
    let login_as = login.username.trim().to_string();
    let hello = Hello {
        url: url.clone(),
        terms,
        username: login.username,
        device,
        key_device,
    };
    // The server's answer after the login's own steps, handled first.
    let mut pending =
        match login_steps(&mut link, hello, login.secret, kept, commands, events).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(end)) => {
                close_stores(keys, Some(history)).await;
                return Ok(end);
            }
            Err(e) => {
                close_stores(keys, Some(history)).await;
                return Err(e);
            }
        };

    // What the last connection had not saved yet.
    let edits = std::mem::take(&mut kept.edits);
    let read_marks_edits = std::mem::take(&mut kept.read_marks_edits);
    let pending_rules = std::mem::take(&mut kept.pending_rules);
    let welcome_waiting = std::mem::take(&mut kept.pending_welcome);
    let mut s = Session {
        kept,
        resumed,
        restarting: None,
        leaving: false,
        turn_span: tracing::Span::none(),
        room_spans: HashMap::new(),
        url: url.clone(),
        quic: link.is_quic(),
        web,
        login_as,
        mic,
        speaker,
        events,
        me: String::new(),
        address: String::new(),
        domain: String::new(),
        talk: Talk::Idle,
        deafened: crate::audio_settings::get().deafened,
        vox_turn: false,
        clock_told: HashMap::new(),
        told_too_slow: false,
        invite_scripted: false,
        asked_at: None,
        slow_floor_said: false,
        press: 0,
        capture: 0,
        released_at: None,
        vox_asking: false,
        reopen_due: false,
        removal_press: None,
        check_press: None,
        floor_epoch: None,
        wait_announced: HashSet::new(),
        restart_edits: Vec::new(),
        seq: 0,
        talk_to: None,
        talk_target: None,
        selected: None,
        last_heard: None,
        talk_mode: TalkMode::Selected,
        talk_scripted: false,
        my_stream: None,
        streams: HashMap::new(),
        keys,
        echo,
        identity: None,
        devices: Vec::new(),
        challenge: None,
        signed_at: std::cell::Cell::new(0),
        sent_reports: Vec::new(),
        staff_reports: Vec::new(),
        pending_case: None,
        reviewed_channel: None,
        deleted_names: HashMap::new(),
        deleting_names: HashMap::new(),
        name_blocks: HashMap::new(),
        staff_role: None,
        restricted_said: HashMap::new(),
        suspended_said: HashSet::new(),
        full_said: HashSet::new(),
        ticket_said: HashSet::new(),
        pending_links: HashMap::new(),
        revoking_all: HashSet::new(),
        public_list: None,
        list_asks: std::collections::VecDeque::new(),
        away: HashMap::new(),
        listed: HashMap::new(),
        join_requests: HashMap::new(),
        requests_said: HashSet::new(),
        listing_asked: HashSet::new(),
        staff_notes: Vec::new(),
        staff_reports_said: HashMap::new(),
        held_reports: Vec::new(),
        link: None,
        linking: None,
        vault: Vault::default(),
        vault_version: 0,
        vault_loaded: false,
        vault_unread: false,
        keys_changed: false,
        edits,
        read_marks: read_marks::ReadMarks::default(),
        read_marks_version: 0,
        read_marks_loaded: false,
        read_marks_edits,
        read_marks_saving: None,
        read_marks_at: None,
        read_marks_undo: None,
        others_connected: false,
        read_notes: Vec::new(),
        read_notes_at: None,
        viewed: None,
        waiting_summary: Vec::new(),
        summary_at: None,
        saving: None,
        rooms: HashMap::new(),
        idle: false,
        push: None,
        push_on: false,
        watched: HashMap::new(),
        online: HashSet::new(),
        arriving: None,
        arrivals_due: None,
        arrivals_from: tokio::time::Instant::now(),
        directory: HashMap::new(),
        looked_up: HashMap::new(),
        adding: HashSet::new(),
        resolving: HashMap::new(),
        blocked_people: Vec::new(),
        blocked_domains: Vec::new(),
        down_hubs: HashSet::new(),
        local_account: None,
        local_review: None,
        channel_asks: HashMap::new(),
        asked_reach: HashMap::new(),
        creating_open: HashSet::new(),
        creating: HashMap::new(),
        limits_asked: false,
        creating_private: HashMap::new(),
        channel_setup: HashMap::new(),
        first_rules_told: HashMap::new(),
        device_list: None,
        list_sent: None,
        list_warned: HashSet::new(),
        key_logs: keylogs::Asked::default(),
        reading_log: own_log::Reading::default(),
        log_views: log_views::Views::default(),
        removals_told: HashSet::new(),
        renewed: HashMap::new(),
        renewed_unsaved: HashSet::new(),
        sent_since: HashMap::new(),
        renew_after: HashMap::new(),
        marks_due: HashMap::new(),
        renew_at: tokio::time::Instant::now() + Duration::from_secs(60),
        renew_spread: Duration::from_secs(rand::random_range(0..24 * 3600)),
        moves: HashMap::new(),
        pending_rules,
        controls: Default::default(),
        staff_closure: None,
        owner_inbox: Vec::new(),
        welcome_waiting,
        solo: None,
        inbox: Vec::new(),
        invites: Vec::new(),
        ticket_waits: Vec::new(),
        ticket_passed: HashSet::new(),
        pending_contact_links: HashMap::new(),
        contact_link_tickets: HashMap::new(),
        provisional: false,
        sent_vault: None,
        recovering: None,
        refreshing: HashSet::new(),
        recheck: HashMap::new(),
        split_check: None,
        scanner: listen::Scanner::default(),
        listen_at: None,
        tell_at: None,
        passes: HashMap::new(),
        asking: HashMap::new(),
        join_notes: HashMap::new(),
        join_accepts: HashMap::new(),
        ticket_joins: HashMap::new(),
        refused_joins: HashMap::new(),
        report_times: None,
        server_keys: Vec::new(),
        left_sent: HashSet::new(),
        out_why: HashMap::new(),
        own_list: None,
        pair_tickets: Vec::new(),
        key_now: None,
        held_said: None,
        listening_told: None,
        elsewhere: HashMap::new(),
        told_elsewhere: HashMap::new(),
        outbox: HashSet::new(),
        outbox_at: None,
        settling: HashMap::new(),
        settle_at: None,
        unanswered: HashMap::new(),
        changes_check: None,
        sent_notes: HashMap::new(),
        incoming_text: messages::IncomingText::default(),
        to_reseal: HashMap::new(),
        groups_went_back: HashSet::new(),
        talks_in: HashMap::new(),
        early_starts: HashMap::new(),
        wipe: false,
        motd_now: None,
        early: Vec::new(),
        closed_streams: VecDeque::new(),
        busy: Duration::ZERO,
        turn: new_turn(),
        warn_at: None,
        echo_turn: new_turn(),
        echo_pending: false,
        seen_turns: HashMap::new(),
        end: None,
        history,
        removal_key,
        history_shown: 500,
        server_retention: Retention::NONE,
        keep: Retention::ANY,
        handoff_wanted: HashMap::new(),
        handoff_parts: HashMap::new(),
        held_handoffs: HashMap::new(),
        handoff_checks: HashMap::new(),
        handoff_retried: HashSet::new(),
        seen_devices: BTreeMap::new(),
        new_own_devices: Vec::new(),
        server_channels: Vec::new(),
        nudges: HashMap::new(),
        replay: None,
        auto_play_at: None,
        auto_skipped: Vec::new(),
        said_play_missed: None,
        said_receipts: None,
        receipts_pending: BTreeMap::new(),
        receipts_at: None,
        receipts_sent: HashMap::new(),
        seen_by: HashMap::new(),
        seen_asked: HashSet::new(),
        downloading: None,
        ahead: ahead::Ahead::default(),
        downloaded: Vec::new(),
        last_played: None,
        own_frames: Vec::new(),
        own_codec: crate::audio::Codec::Opus,
        own_quality: crate::audio_settings::QualityChoice::AUTO_START,
        own_packet_ms: hermod_proto::FRAME_MS,
        adapt: crate::adapt::Adapt::default(),
        quality_said: crate::audio_settings::QualityChoice::AUTO_START,
        lost_share: None,
        loss_told: crate::audio::START_LOSS_PERCENT,
        adapt_for: Default::default(),
        quality_told: None,
        packets_told: None,
        hushed: false,
        link_begin: false,
        link_judge: false,
        own_at: 0,
        own_started: Instant::now(),
        changing: None,
        profiles: HashMap::new(),
        keys_changed_in: HashMap::new(),
        local_pins: HashMap::new(),
        local_sort: None,
        local_unread_first: None,
        sort_told: None,
        people_changed: false,
        group_accounts: HashMap::new(),
        strangers_told: HashMap::new(),
        profile_sent: None,
        own_shown: None,
        own_bot: None,
        bots: HashSet::new(),
        hidden_sent: false,
        say_listeners: true,
        say_servers: false,
        said_from: HashSet::new(),
    };

    // However the session ends (the server closing it after a log out, a
    // broken connection, an error), a log out still deletes the keys.
    // Asked to quit while changes to the vault were on their way: they
    // are given until then to be saved, so a setting changed just before
    // quitting is not lost.
    let mut quit_by: Option<tokio::time::Instant> = None;
    // Whether the server left them unsaved till then: it has stopped
    // answering, and is not waited for again on the way out.
    let mut unanswered = false;
    let ended: anyhow::Result<End> = async {
    s.load_people().await?;
    // What an earlier session left waiting to be sent.
    s.arm_outbox();
    // This device's settings, as the app gave them to an earlier
    // connection's session.
    for setting in s.kept.settings.clone() {
        s.command(setting).await?;
    }
    loop {
        let rule_deadline=s.rule_deadline();
        let save_due=[s.saving,s.read_marks_saving].into_iter().flatten().map(|save|save.due).min();
        let voice_due=s.rooms.values().filter(|r|r.opened && !r.closed).filter_map(|r|r.voice_due).min();
        let floor_deadline = s.floor_deadline();
        let slow_floor_at = s.slow_floor_at();
        let warn_at = s.warn_at;
        let replay_at = s.replay_due();
        let read_state_at = s.read_state_due();
        let ahead_at = s.ahead_due();
        let receipts_at = s.receipts_due();
        let renew_at = s.renew_at;
        let recheck_at = s.recheck.values().min().copied();
        let marks_at = s.marks_due.values().min().copied();
        let streams_quiet_at = s
            .streams
            .values()
            .flat_map(|i| [Some(i.heard + STREAM_SILENCE), i.ends_by, i.tail.deadline()])
            .flatten()
            .min();
        if s.press == u32::MAX && s.talk == Talk::Idle {
            return Ok(End::Lost("Reconnecting to start a fresh voice session.".into()))
        }
        let out = tokio::select! {
            _ = crate::audio::device_gone() => {
                s.device_gone();
                Vec::new()
            }

            _ = sleep_until(streams_quiet_at) => {
                s.end_quiet_streams();
                Vec::new()
            }

            _ = sleep_until(replay_at) => {
                if quit_by.is_none() && s.auto_play_starting() && !commands.is_empty() {
                    continue;
                }
                s.replay_tick()
            }

            _ = sleep_until(read_state_at) => s.read_state_tick(),

            _ = sleep_until(ahead_at) => s.ahead_tick(),

            _ = sleep_until(receipts_at) => s.send_receipts(),

            _ = sleep_until(rule_deadline) => { s.expire_rules(false);Vec::new() }
            _ = sleep_until(save_due) => {
                let reason="The server did not confirm a save. Reconnecting to check your changes.";s.say(reason);return Ok(End::Lost(reason.into()));
            }
            _ = sleep_until(voice_due) => {
                let reason="The server did not return missed voice messages. Reconnecting to fetch them again.";s.say(reason);return Ok(End::Lost(reason.into()));
            }
            _ = sleep_until(floor_deadline) => {
                s.floor_timeout()
            }

            _ = sleep_until(slow_floor_at) => {
                s.slow_floor();
                Vec::new()
            }

            _ = sleep_until(warn_at) => {
                s.warn_at = None;
                s.speaker.tone(Tone::TimeWarning);
                Vec::new()
            }

            _ = sleep_until(Some(renew_at)) => s.renew_keys().await?,

            _ = sleep_until(recheck_at) => s.recheck_due(),

            _ = sleep_until(marks_at) => s.marks_now(),

            _ = sleep_until(s.split_check) => s.split_due(),

            _ = sleep_until(s.reading_log.next) => s.read_own_log(),

            _ = sleep_until(s.listen_at) => {
                s.listen_due();
                Vec::new()
            }

            _ = sleep_until(s.tell_at) => s.tell_due(),

            _ = sleep_until(s.outbox_at) => {
                s.outbox_due();
                Vec::new()
            }

            _ = sleep_until(s.settle_at) => s.settle_due(),

            _ = sleep_until(s.changes_check) => s.changes_due(),

            _ = sleep_until(s.arrivals_due) => {
                s.arrivals_counted();
                Vec::new()
            }

            _ = sleep_until(quit_by) => {
                unanswered = true;
                return Ok(End::Final(LOGGED_OUT.into()));
            }

            msg = next_frame(&mut pending, &mut link) => {
                let msg = match msg {
                    Some(Ok(m)) => m,
                    // A server that said it is restarting closes the
                    // connection next, however that shows here.
                    _ if s.restarting.is_some() => {
                        return Ok(End::Restarting(s.restarting.unwrap_or_default()));
                    }
                    // We asked the server to end this login, and it has.
                    _ if s.wipe || s.leaving => return Ok(End::Final(SERVER_CLOSED.into())),
                    Some(Err(e)) => return Ok(End::Lost(format!("Connection lost: {e}"))),
                    None => return Ok(End::Lost(SERVER_CLOSED.into())),
                };
                match msg {
                    Frame::Text(t) => {
                        let Ok(event) = ServerMessage::from_json(&t) else {
                            s.say("Got a message from the server that this version does not understand.");
                            continue;
                        };
                        tracing::trace!(message = %kind(&event), "from the server");
                        if let ServerMessage::Error { message } = &event
                            && s.me.is_empty()
                        {
                            // Refused at login: for good, or for now.
                            return Ok(End::Refused(
                                refusal(message),
                                one_line(message, MAX_SERVER_TEXT),
                            ));
                        }
                        if let ServerMessage::Suspended { until, reason } = &event {
                            // At login, or while logged in: the saved
                            // login is kept for when it ends.
                            let domain = if s.domain.is_empty() {
                                &login_domain
                            } else {
                                &s.domain
                            };
                            s.kept.told = None;
                            return Ok(End::Refused(
                                Refusal::Blocked,
                                suspended_words(domain, *until, reason),
                            ));
                        }
                        let handling = Instant::now();
                        let out = s.server_message(event).await?;
                        s.busy += handling.elapsed();
                        out
                    }
                    Frame::Binary(bytes) => {
                        s.audio_in(&bytes);
                        Vec::new()
                    }
                }
            }

            packet = packets.recv() => {
                let Some(packet) = packet else {
                    return Ok(End::Final("The microphone stopped.".into()));
                };
                if packet.0 == s.capture && s.capture != 0 {
                    s.mic_packet(packet.1)
                } else {
                    Vec::new()
                }
            }

            command = commands.recv(), if quit_by.is_none() => {
                // A phone forgetting its saved login needs the same bounded
                // server close as a temporary login. Quit alone keeps it.
                let command = if matches!(command, Some(Command::Send(ClientMessage::EndLogin))) {
                    s.kept.session_only = true;
                    Some(Command::Quit)
                } else {
                    command
                };
                match command {
                    None | Some(Command::Quit)
                        if (s.edits.is_empty() || !s.vault_loaded || s.vault_unread)
                            && !s.marks_pending() =>
                    {
                        return Ok(End::Final(LOGGED_OUT.into()));
                    }
                    None | Some(Command::Quit) => {
                        quit_by = Some(tokio::time::Instant::now() + QUIT_SAVING);
                        // What was read and heard goes now, not in a while,
                        // and so do read receipts.
                        let mut out = s.save_marks();
                        out.extend(s.send_receipts());
                        out
                    }
                    // Coming back, and not logged in again yet: answered
                    // as while the connection was down.
                    Some(command) if s.resumed && s.me.is_empty() => {
                        if let Some(reason) =
                            offline_command(Some(command), s.kept, s.speaker, s.events)
                        {
                            return Ok(End::Final(reason));
                        }
                        Vec::new()
                    }
                    Some(command) => {
                        tracing::trace!(command = %kind(&command), "asked to");
                        s.kept.keep_setting(&command);
                        let handling = Instant::now();
                        let out = s.command(command).await?;
                        s.busy += handling.elapsed();
                        out
                    }
                }
            }
        };
        let handling = Instant::now();
        s.save_people().await?;
        let mut out = out;
        if s.talk == Talk::Canceled {
            out.extend(s.interrupt_floor());
            s.turn_over();
        }
        if s.challenge.is_some() {
            for m in room_queue.drain(..) {
                send_on(&mut link, m).await?;
            }
        }
        if std::mem::take(&mut s.link_begin) {
            health.begin(&link);
        }
        for o in out {
            match o {
                Out::Release { stream, echo } =>
                    send_on(&mut link, end_frame(echo, stream, sent.release(stream))).await?,
                Out::Audio { stream, seq, frame } => {
                    let at = Instant::now();
                    send_on(&mut link, frame).await?;
                    sent.0 = Some((stream, seq));
                    health.sent(at.elapsed());
                    if let Some(window) = health.window(&link) {
                        s.connection_measured(&window);
                    }
                }
                Out::Account(m) => send_on(&mut link, m).await?,
                Out::Room(m) if s.challenge.is_some() => send_on(&mut link, m).await?,
                Out::Room(m) => room_queue.push(m),
            }
        }
        if std::mem::take(&mut s.link_judge) {
            #[cfg(feature = "voice-timing")]
            transport::handoff::ended();
            if let Some(window) = health.rest(&link) {
                s.connection_measured(&window);
            }
            s.say_auto_quality();
        }
        s.busy += handling.elapsed();
        if let Some(reason) = s.end.take() {
            return Ok(End::Final(reason));
        }
        if quit_by.is_some()
            && (s.edits.is_empty() || !s.vault_loaded || s.vault_unread)
            && !s.marks_pending()
        {
            return Ok(End::Final(LOGGED_OUT.into()));
        }
    }
    }
    .await;

    // Whatever was on stops with the connection: our turn, and the turns
    // being heard.
    s.expire_setup(true);
    s.connection_gone();
    // However it ended, the changes to the lists and the read marks it
    // had not saved go to the next connection's.
    if matches!(&ended, Ok(End::Final(_))) {
        s.expire_rules(true);
    } else {
        for pending in s.pending_rules.values_mut() {
            pending.connection_lost();
        }
        s.kept.pending_rules = std::mem::take(&mut s.pending_rules);
        s.kept.pending_welcome = std::mem::take(&mut s.welcome_waiting);
    }
    s.kept.edits = std::mem::take(&mut s.edits);
    s.kept.read_marks_edits = std::mem::take(&mut s.read_marks_edits);
    if let Some((_, at)) = &s.kept.told
        && at.elapsed() > TOLD_BEFORE_CLOSING
    {
        s.kept.told = None;
    }
    if matches!(&ended, Ok(End::Final(_)))
        && s.kept.session_only
        && !s.me.is_empty()
        && !s.wipe
        && !unanswered
    {
        // The session ends for good, and its login was only for coming
        // back with: the server is told to forget it.
        // The server answers by closing the connection, which is waited
        // for: closing it from here could overtake the message.
        let end = Frame::Text(ClientMessage::EndLogin.to_json());
        unanswered = tokio::time::timeout(Duration::from_secs(2), async {
            if link.send(end).await.is_ok() {
                while let Some(Ok(_)) = link.recv().await {}
            }
        })
        .await
        .is_err();
        s.kept.token = None;
    }
    // Not waiting long on a server that has stopped answering, and not
    // at all on one that already left a wait unanswered: the waits on
    // the way out would add up past what quitting may take.
    if unanswered {
        link.abort();
    } else {
        let _ = tokio::time::timeout(Duration::from_secs(3), link.close()).await;
    }
    // The history file is closed before it may be deleted.
    if let Err(e) = s.history.close().await {
        tracing::warn!("closing the history: {e:#}");
    }
    if s.wipe {
        // Logged out for good: this install's keys and history go too.
        s.keys
            .destroy()
            .await
            .context("Deleting this device's encryption keys")?;
        if let Some(key_store) = &key_store {
            crate::history::destroy(key_store).context("Deleting this device's history")?;
            crate::links::forget_store_key(key_store);
        }
    } else if let Err(e) = s.keys.close().await {
        tracing::warn!("closing the key store: {e:#}");
    }
    ended
}

/// Closes this device's key store and history on a way out of a session
/// that did not get to run. Closed, not dropped: a dropped store is
/// closed later, on a thread of sqlx's own, and holds its lock till then.
async fn close_stores(keys: Device, history: Option<History>) {
    if let Some(history) = history
        && let Err(e) = history.close().await
    {
        tracing::warn!("closing the history: {e:#}");
    }
    if let Err(e) = keys.close().await {
        tracing::warn!("closing the key store: {e:#}");
    }
}

/// Opens this device's history, next to its keys, sealed with a key of
/// its own that the key store keeps.
async fn open_history(
    keys: &mut Device,
    path: Option<PathBuf>,
    file_key: Option<&[u8; 32]>,
) -> anyhow::Result<(History, zeroize::Zeroizing<[u8; 32]>)> {
    use chacha20poly1305::KeyInit;
    let key = match keys
        .recall("history key")
        .await?
        .and_then(|k| hermod_proto::from_b64(&k))
        .and_then(|k| <[u8; 32]>::try_from(k).ok())
    {
        Some(key) => zeroize::Zeroizing::new(key),
        None => {
            let key: [u8; 32] = chacha20poly1305::XChaCha20Poly1305::generate_key(
                &mut chacha20poly1305::aead::OsRng,
            )
            .into();
            keys.remember("history key", &hermod_proto::to_b64(&key))
                .await?;
            zeroize::Zeroizing::new(key)
        }
    };
    let history = History::open(path, *key, file_key).await?;
    // Deletion tokens come from their own key, made from the history key.
    let removal = {
        use hmac::Mac;
        let mut mac = <hmac::Hmac<sha2::Sha256> as hmac::KeyInit>::new_from_slice(&*key)
            .expect("HMAC takes any key");
        mac.update(b"hermod deletion tokens v1");
        zeroize::Zeroizing::new(<[u8; 32]>::from(mac.finalize().into_bytes()))
    };
    Ok((history, removal))
}

/// Eight digits as people read them: 1234 5678.
fn spaced(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a} {b}")
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// The connection is gone, or going: our turn ends as if cut off, and
    /// the turns being heard end, so nothing is left half on. What was
    /// said so far is kept like any turn.
    fn connection_gone(&mut self) {
        self.local_review = None;
        self.incoming_text = messages::IncomingText::default();
        self.cancel_press();
        if self.talk != Talk::Idle {
            self.mic.end_turn(self.capture, false);
            if self.talk.needs_stop_event() {
                self.emit_talking(false);
            }
            self.turn_over();
        }
        let streams: Vec<u32> = self.streams.keys().copied().collect();
        for stream in streams {
            self.finish_incoming(stream, Some("the connection was lost".into()), true);
        }
        self.talks_in.clear();
        self.early_starts.clear();
        self.early.clear();
        self.closed_streams.clear();
        // No channel is held for the push-to-talk key across a lost
        // connection, and the apps are told so: the next connection
        // starts with none, and would not say what has not changed.
        self.scanner.clear();
        self.listen_at = None;
        self.key_changed(false);
        // A run of contacts' missed voice messages ends with the
        // session, and what it did not play to the end stays missed.
        // The next connection takes it up again.
        if self.auto_play_running() {
            self.kept.auto_play_owed = true;
            self.end_auto_play();
        }
    }

    /// The log span for one talk turn, ours or one heard, under its
    /// room's span.
    fn new_turn_span(&mut self, source: Option<&Source>) -> tracing::Span {
        let id = crate::logs::span_id();
        match source {
            Some(Source::Room(room)) => {
                let room = self.room_span(room);
                tracing::debug_span!(parent: &room, "talk", id = %id)
            }
            _ => tracing::debug_span!("talk", id = %id),
        }
    }

    /// The log span for a room: a short random id, made the first time
    /// the room is seen, so its lines can be read together without the
    /// log naming it.
    fn room_span(&mut self, id: &str) -> tracing::Span {
        self.room_spans
            .entry(id.to_string())
            .or_insert_with(|| tracing::debug_span!("room", id = %crate::logs::span_id()))
            .clone()
    }

    fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        tracing::debug!("queued an announcement");
        (self.events)(Event::Say(text));
    }

    fn emit(&mut self, event: Event) {
        (self.events)(event);
    }

    /// Those who added us and wait for an answer, oldest first.
    fn contact_requests(&self) -> Vec<ContactRequestInfo> {
        let mut waiting: Vec<ContactRequestInfo> = self
            .vault
            .contacts
            .iter()
            .filter(|c| !c.added)
            .map(|c| {
                let address = self.full_address(&c.name);
                ContactRequestInfo {
                    name: c.name.clone(),
                    display_name: self.display_name_of(&self.contact_address(&c.name)),
                    address,
                    since: c.since,
                }
            })
            .collect();
        waiting.sort_by_key(|r| r.since);
        waiting
    }

    /// Turns down a contact request: they stay out of the list, and are
    /// not told. Kept as a removed contact, so their keys are still
    /// checked if they come back.
    fn decline_contact(&mut self, who: &str) -> Vec<Out> {
        let address = self.contact_address(who.trim());
        let Some(name) = self
            .vault
            .contacts
            .iter()
            .find(|c| !c.added && self.contact_address(&c.name) == address)
            .map(|c| c.name.clone())
        else {
            self.say(format!("No contact request from {address}."));
            return Vec::new();
        };
        let shown = self.person_name(&address);
        self.say(format!(
            "Declined {shown}. They are not told, and stay out of your contacts."
        ));
        self.edit(move |v| v.remove_contact(&name))
    }

    fn contact(&self, name: &str) -> Option<&SavedContact> {
        // By address, so a contact on this server is found with or
        // without its domain, and one on another only with it.
        let address = self.contact_address(name);
        self.vault
            .contacts
            .iter()
            .find(|c| self.contact_address(&c.name) == address)
    }

    /// The domain of an address, if it is another server's.
    fn elsewhere(&self, address: &str) -> Option<String> {
        hermod_proto::split_address(address)
            .1
            .filter(|domain| !domain.eq_ignore_ascii_case(&self.domain))
            .map(str::to_ascii_lowercase)
    }

    /// Whether this account takes no notes from `address`: it blocked
    /// them, or their whole server.
    fn is_blocked(&self, address: &str) -> bool {
        let address = self.contact_address(address);
        let domain = hermod_proto::split_address(&address).1.unwrap_or_default();
        self.blocked_people.contains(&address)
            || self.blocked_domains.iter().any(|d| d == domain)
            || self.server_blocked(&address)
    }

    /// Whether `address` is on a server this account blocks on its
    /// devices: nothing from them is played, shown or kept, in rooms on
    /// any server. Never this account's own server, whatever the list
    /// says.
    pub(super) fn server_blocked(&self, address: &str) -> bool {
        self.elsewhere(address)
            .is_some_and(|domain| self.vault.blocked_servers.contains(&domain))
    }

    /// The servers this account blocks, as listed: what its devices
    /// keep, and what its server keeps for it.
    fn blocked_servers(&self) -> Vec<String> {
        let mut all = self.vault.blocked_servers.clone();
        all.extend(self.blocked_domains.iter().cloned());
        all.into_iter().collect()
    }

    fn emit_blocked(&mut self) {
        self.emit(Event::Blocked {
            people: self
                .blocked_people
                .iter()
                .map(|a| self.full_address(a))
                .collect(),
            domains: self.blocked_servers(),
        });
    }

    /// Whether a contact request or a channel invite from `address` is
    /// taken at all, as the account chose ([`InvitesFrom`]). `contact`:
    /// they are in the contacts.
    fn takes_from(&self, address: &str, contact: bool) -> bool {
        if self.is_blocked(address) {
            return false;
        }
        match self.vault.invites_from {
            InvitesFrom::Anyone => true,
            InvitesFrom::Server => self.elsewhere(address).is_none(),
            InvitesFrom::Contacts => contact,
        }
    }

    /// Blocks a person or a server, or takes the block away. The server
    /// keeps the list and answers with all of it. A blocked server is
    /// also kept in the vault, which is what this account's devices go
    /// by in channels and conversations ([`Session::server_blocked`]).
    fn block(&mut self, who: BlockTarget, blocked: bool) -> Vec<Out> {
        let mut out = Vec::new();
        let (who, shown) = match who {
            BlockTarget::Person(name) => {
                let name = name.trim();
                if name.is_empty() || is_echo(name) {
                    self.say(
                        "Say whom to block. Use a name, an address, or @ and a server's domain.",
                    );
                    return Vec::new();
                }
                let address = self.contact_address(name);
                if address == self.address {
                    self.say("That is you.");
                    return Vec::new();
                }
                let shown = self.full_address(&address);
                (BlockTarget::Person(address), shown)
            }
            BlockTarget::Domain(domain) => {
                let Ok(domain) = hermod_proto::validate_domain(&domain) else {
                    self.say(format!("{} is not a server's domain.", domain.trim()));
                    return Vec::new();
                };
                if domain == self.domain {
                    self.say("You cannot block your own server.");
                    return Vec::new();
                }
                let listed = self.vault.blocked_servers.contains(&domain);
                if blocked
                    && !listed
                    && self.vault.blocked_servers.len() >= hermod_proto::MAX_BLOCKED
                {
                    self.say(format!(
                        "You block {} servers already. Unblock one first.",
                        hermod_proto::MAX_BLOCKED
                    ));
                    return Vec::new();
                }
                if blocked {
                    self.say(format!(
                        "Blocked everyone at {domain}. Their contact requests and channel invites no longer reach you, and what they say or write in any channel or conversation is not played, shown or kept on your devices. They are not told. In a channel you share, they still hear you."
                    ));
                } else {
                    self.say(format!("Unblocked everyone at {domain}."));
                }
                if blocked != listed {
                    let name = domain.clone();
                    out.extend(self.edit(move |v| {
                        if blocked {
                            v.blocked_servers.insert(name.clone());
                        } else {
                            v.blocked_servers.remove(&name);
                        }
                    }));
                    self.emit_blocked();
                }
                out.push(account(ClientMessage::Block {
                    who: BlockTarget::Domain(domain),
                    blocked,
                }));
                return out;
            }
        };
        self.say(if blocked {
            format!(
                "Blocked {shown}. Their contact requests and channel invites no longer reach you. They are not told."
            )
        } else {
            format!("Unblocked {shown}.")
        });
        out.push(account(ClientMessage::Block { who, blocked }));
        out
    }

    /// The server's word on whom this account blocks: what waits from
    /// them goes.
    fn blocked_changed(&mut self, people: Vec<String>, domains: Vec<String>) -> Vec<Out> {
        self.blocked_people = people;
        self.blocked_domains = domains;
        self.emit_blocked();
        let requests: Vec<String> = self
            .vault
            .contacts
            .iter()
            .filter(|c| !c.added && self.is_blocked(&c.name))
            .map(|c| c.name.clone())
            .collect();
        let invitations: Vec<String> = self
            .vault
            .invitations
            .iter()
            .filter(|i| self.is_blocked(&i.from))
            .map(|i| i.key.clone())
            .collect();
        if requests.is_empty() && invitations.is_empty() {
            return Vec::new();
        }
        self.edit(move |v| {
            for name in &requests {
                v.remove_contact(name);
            }
            v.invitations.retain(|i| !invitations.contains(&i.key));
        })
    }

    fn set_invites_from(&mut self, from: InvitesFrom) -> Vec<Out> {
        self.say(from.said());
        self.edit(move |v| v.invites_from = from)
    }

    fn contact_address(&self, name: &str) -> String {
        let (local, domain) = hermod_proto::split_address(name);
        address_key(local, domain.unwrap_or(&self.domain))
    }

    /// Someone's full address as shown to people, name@domain, with the
    /// name spelled as the contact list or the directory has it.
    fn full_address(&self, address: &str) -> String {
        let address = self.contact_address(address);
        let spelled = self
            .vault
            .contacts
            .iter()
            .find(|c| self.contact_address(&c.name) == address)
            .map(|c| c.name.clone())
            .or_else(|| self.directory.get(&address).map(|l| l.name.clone()));
        match (spelled, hermod_proto::split_address(&address).1) {
            (Some(spelled), Some(domain)) => {
                format!("{}@{domain}", hermod_proto::split_address(&spelled).0)
            }
            _ => address,
        }
    }

    // An actionable name, even when two members share a display name.
    fn person_name(&self, address: &str) -> String {
        person_for(&self.full_address(address), &self.address).to_string()
    }

    /// How to call someone: the display name they shared, their contact
    /// name, the directory's spelling, or the start of their address.
    /// Short, as it is said often. Lists also show the account name.
    /// Someone on another server is called with it, as in "Kim
    /// (example.net)": a display name never hides where they are.
    fn display(&self, address: &str) -> String {
        let address = self.contact_address(address);
        let name = self.short_name(&address);
        match self.elsewhere(&address) {
            Some(domain) => format!("{name} ({domain})"),
            None => name,
        }
    }

    /// How to call someone when they talk, write or nudge in room `id`
    /// and it is said aloud. Someone on another server is "Kim from
    /// example.net" the first time in that conversation in this session,
    /// whenever someone else there goes by the same name, and always if
    /// the user asked for that; otherwise just "Kim". Lists and dialogs
    /// use [`Session::display`], which always shows the server.
    pub(super) fn said(&mut self, id: &str, address: &str) -> String {
        let address = self.contact_address(address);
        let name = self.short_name(&address);
        let Some(domain) = self.elsewhere(&address) else {
            return name;
        };
        let first = self.said_from.insert((id.to_string(), address.clone()));
        if first || self.say_servers || self.shares_name(id, &address, &name) {
            said_from(&name, &domain)
        } else {
            name
        }
    }

    /// Whether someone else in room `id`'s group goes by `name`.
    fn shares_name(&mut self, id: &str, address: &str, name: &str) -> bool {
        let others: HashSet<String> = self
            .keys
            .members(id)
            .into_iter()
            .map(|m| m.address)
            .filter(|other| !same_address(other, address))
            .collect();
        others
            .iter()
            .any(|other| same_name(&self.short_name(other), name))
    }

    fn short_name(&self, address: &str) -> String {
        if let Some(name) = self.display_name_of(address) {
            return name;
        }
        let spelled = self
            .vault
            .contacts
            .iter()
            .find(|c| self.contact_address(&c.name) == address)
            .map(|c| &c.name)
            .or_else(|| self.directory.get(address).map(|l| &l.name));
        hermod_proto::split_address(spelled.map_or(address, |name| name.as_str()))
            .0
            .to_string()
    }

    // --- the lists --------------------------------------------------------

    /// Whether a contact's device is in our shared room: they added us back.
    fn mutual(&mut self, c: &SavedContact) -> bool {
        let address = self.contact_address(&c.name);
        let Some(id) = c.room_key().map(|k| k.id()) else {
            return false;
        };
        self.rooms.get(&id).is_some_and(|r| {
            r.group.accepted_contact()
                || (r.unreachable.is_some() && r.contact_before_loss && !c.ended)
        }) && self.keys.members(&id).iter().any(|m| m.address == address)
    }

    fn here(&self, id: &str) -> HashSet<String> {
        self.rooms
            .get(id)
            .map(|r| r.subs.values().flatten().cloned().collect())
            .unwrap_or_default()
    }

    fn lists_changed(&mut self) {
        let mut channels = Vec::new();
        for name in self.vault.channels.clone() {
            let id = self.channel_room(&name).id();
            let prefs = self.prefs(&Target::Channel(name.clone()));
            channels.push(ChannelInfo {
                online: self.online_in(&id),
                can_hear: self.hearing_now(&id).len() as u32,
                disconnected: self.disconnected(&name),
                guest_until: self.guest_until(&id, &self.address),
                listener: self.listens_only(&id),
                level: self.my_level(&name),
                most_quality: Some(self.most_quality(&id))
                    .filter(|q| *q < crate::audio::Quality::Uhq),
                private: self.is_private(&name),
                muted: prefs.muted,
                read_aloud: prefs.read_aloud,
                volume: prefs.volume,
                local_volume: self.local_volume(&Target::Channel(name.clone())),
                voice_muted: prefs.voice_muted,
                pinned: prefs.pinned,
                local_pinned: self.local_pin(&Target::Channel(name.clone())),
                unreachable: self.rooms.get(&id).is_some_and(|r| r.unreachable.is_some())
                    || self.local_blocks_channel(&name),
                no_reports: self.channel_rules(&id).is_some_and(|r| r.no_reports),
                listed: self.listed.get(&id).map(|l| l.name.clone()),
                asking: self.join_requests.get(&id).map_or(0, |w| w.len() as u32),
                no_join_requests: self.channel_rules(&id).is_some_and(|r| r.no_join_requests),
                newcomer_history: self.channel_rules(&id).map(|r| r.newcomer_history()),
                guest_history: self.channel_rules(&id).is_some_and(|r| r.guest_history),
                local: self.reach_of(&name) == hermod_proto::Reach::Local,
                on: Some(match channel_parts(&name) {
                    (_, Some(domain)) => domain.to_ascii_lowercase(),
                    _ => self.domain.clone(),
                }),
                maker: self
                    .vault
                    .channel_makers
                    .get(&hermod_proto::channel_key(&name))
                    .cloned(),
                maker_name: self
                    .vault
                    .channel_makers
                    .get(&hermod_proto::channel_key(&name))
                    .map(|maker| {
                        if self.contact_address(maker) == self.address {
                            "you".to_string()
                        } else {
                            self.display(maker)
                        }
                    }),
                nickname: self
                    .vault
                    .nicknames
                    .get(&hermod_proto::channel_key(&name))
                    .cloned(),
                name,
            });
        }
        let echo_prefs = self.prefs(&Target::Contact(ECHO.into()));
        let mut contacts = Vec::new();
        if !self.vault.echo_removed {
            contacts.push(ContactInfo {
                name: ECHO.into(),
                address: ECHO.into(),
                display_name: None,
                online: true,
                mutual: true,
                status: Status::default(),
                verified: false,
                can_hear: false,
                strangers: Vec::new(),
                muted: false,
                read_aloud: None,
                volume: None,
                local_volume: None,
                voice_muted: false,
                bot: false,
                pinned: echo_prefs.pinned,
                local_pinned: self.local_pin(&Target::Contact(ECHO.into())),
                unreachable: false,
                local_account: false,
            });
        }
        for c in self.vault.contacts.clone().into_iter().filter(|c| c.added) {
            let address = self.contact_address(&c.name);
            let id = c.room_key().map(|k| k.id()).unwrap_or_default();
            let online = self.here(&id).contains(&address);
            let prefs = self.prefs(&Target::Contact(c.name.clone()));
            contacts.push(ContactInfo {
                name: c.name.clone(),
                address: self.full_address(&address),
                display_name: self.display_name_of(&address),
                bot: self.is_bot(&address),
                online,
                mutual: self.mutual(&c),
                status: if online {
                    Status {
                        availability: self.availability_of(&address),
                        message: self.status_message_of(&address),
                    }
                } else {
                    Status::default()
                },
                verified: c.verified,
                can_hear: self.hearing(&id).iter().any(|l| l.address == address),
                strangers: self.strangers(&id),
                muted: prefs.muted,
                read_aloud: prefs.read_aloud,
                volume: prefs.volume,
                local_volume: self.local_volume(&Target::Contact(c.name.clone())),
                voice_muted: prefs.voice_muted,
                pinned: prefs.pinned,
                local_pinned: self.local_pin(&Target::Contact(c.name.clone())),
                unreachable: self.rooms.get(&id).is_some_and(|r| r.unreachable.is_some()),
                local_account: self.local_blocks_contact(&c.name),
            });
        }
        self.sort_lists(&mut channels, &mut contacts);
        self.emit(Event::Lists { channels, contacts });
        self.emit(Event::Invitations {
            waiting: self.invitations(),
            auto_join: self.vault.auto_join,
            from: self.vault.invites_from,
        });
        if self.said_play_missed != Some(self.vault.play_missed) {
            self.said_play_missed = Some(self.vault.play_missed);
            self.emit(Event::PlayMissed(self.vault.play_missed));
            // Turned off, on this device or another: a run that is
            // going ends, and one about to start does not.
            if !self.vault.play_missed {
                self.end_auto_play();
            }
        }
        if self.said_receipts != Some(self.vault.receipts) {
            self.said_receipts = Some(self.vault.receipts);
            self.emit(Event::Receipts(self.vault.receipts));
            self.receipts_changed();
        }
        let requests = self.contact_requests();
        self.emit(Event::ContactRequests { waiting: requests });
    }

    /// On connecting: the contacts there are now come online in a rush,
    /// so they are counted once they have, rather than each said.
    fn await_arrivals(&mut self) {
        let contacts: HashSet<String> = self
            .vault
            .contacts
            .clone()
            .into_iter()
            .filter(|c| c.added)
            .map(|c| self.contact_address(&c.name))
            .collect();
        if contacts.is_empty() {
            return;
        }
        let now = tokio::time::Instant::now();
        self.arriving = Some(contacts);
        self.arrivals_from = now;
        self.arrivals_due = Some(now + ARRIVALS_FIRST);
    }

    /// One of those contacts came, or their conversation opened: wait a
    /// moment more for the rest.
    fn arrivals_continue(&mut self) {
        if self.arriving.is_some() {
            let latest = self.arrivals_from + ARRIVALS_AT_MOST;
            self.arrivals_due = Some((tokio::time::Instant::now() + ARRIVALS_SETTLE).min(latest));
        }
    }

    /// Says how many contacts are online, once they have come.
    fn arrivals_counted(&mut self) {
        self.arrivals_due = None;
        if self.arriving.take().is_none() {
            return;
        }
        // Echo, the test contact, is always online while it is listed.
        let echo = usize::from(!self.vault.echo_removed);
        self.say(online_count_text(self.online.len() + echo));
    }

    /// Says when contacts come online or go.
    fn presence_changed(&mut self) {
        let (mut came, mut went) = (false, false);
        for c in self.vault.contacts.clone().into_iter().filter(|c| c.added) {
            let address = self.contact_address(&c.name);
            let online = c
                .room_key()
                .is_some_and(|k| self.here(&k.id()).contains(&address));
            let who = self.display(&address);
            let arriving = self.arriving.as_ref().is_some_and(|a| a.contains(&address));
            if online && arriving {
                // Counted with the rest, once they have come.
                if self.online.insert(address.clone()) {
                    self.arrivals_continue();
                }
            } else if !online && arriving {
                self.online.remove(&address);
            } else if online && self.online.insert(address.clone()) {
                came = true;
                let status = Status {
                    availability: self.availability_of(&address),
                    message: self.status_message_of(&address),
                };
                if status.availability == Availability::Available && status.message.is_empty() {
                    self.say(format!("{who} is online."));
                } else {
                    self.say(format!("{who} is {}.", describe_status(&status)));
                }
            } else if !online && self.online.remove(&address) {
                went = true;
                self.say(format!("{who} is offline."));
            }
        }
        // One sound for all who came or went at once (on logging in, say).
        if came {
            self.speaker.tone(Tone::ContactOnline);
        }
        if went {
            self.speaker.tone(Tone::ContactOffline);
        }
        self.lists_changed();
    }

    // --- the vault --------------------------------------------------------

    /// Changes the vault here and saves it.
    fn edit(&mut self, f: impl Fn(&mut Vault) + Send + 'static) -> Vec<Out> {
        f(&mut self.vault);
        self.edits.push(Box::new(f));
        let mut out = self.save_vault();
        out.extend(self.vault_changed());
        out
    }

    /// As [`Session::edit`], for what changes nothing the session does
    /// with the lists: notes kept for the account's devices only, such as
    /// what they know of key logs. The lists are saved, and the rooms are
    /// not looked at again.
    fn note(&mut self, f: impl Fn(&mut Vault) + Send + 'static) -> Vec<Out> {
        f(&mut self.vault);
        self.edits.push(Box::new(f));
        self.save_vault()
    }

    fn save_vault(&mut self) -> Vec<Out> {
        if self.saving.is_some() || self.edits.is_empty() || !self.vault_loaded || self.vault_unread
        {
            return Vec::new();
        }
        let Some(secret) = self.keys.secret() else {
            return Vec::new();
        };
        self.vault.counter += 1;
        let Ok(plain) = serde_json::to_vec(&self.vault) else {
            self.vault.counter -= 1;
            self.say("Could not prepare your account list to save. Your changes have not synced.");
            return Vec::new();
        };
        let data = secret.seal_vault(&plain);
        let Some(due) = save_deadline(
            data.len(),
            hermod_proto::MAX_VAULT,
            tokio::time::Instant::now(),
        ) else {
            self.vault.counter -= 1;
            self.say("Your account list is too large to save. Remove some items and try again.");
            return vec![];
        };
        self.saving = Some(PendingSave {
            count: self.edits.len(),
            due,
        });
        self.sent_vault = Some(data.clone());
        vec![account(ClientMessage::VaultPut {
            version: self.vault_version,
            data,
        })]
    }

    /// What another device saved, or what was there when ours was turned
    /// away: our unsaved changes go on top of it.
    async fn got_vault(&mut self, version: u64, data: Option<Vec<u8>>) -> anyhow::Result<Vec<Out>> {
        self.vault_version = version;
        self.saving = None;
        self.sent_vault = None;
        // A copy that opens with the account's key and is not lists this
        // build reads is not a lost key: it is never saved over. `Err`
        // says whether it was such a copy.
        let open = |s: &Self, sealed: &[u8]| -> Result<Vault, bool> {
            match s.keys.secret().map(|secret| read_vault(secret, sealed)) {
                Some(Lists::Read(vault)) => Ok(*vault),
                Some(Lists::NoKey) | None => Err(false),
                Some(Lists::Unread(e)) => {
                    tracing::warn!("a copy of the lists opened and could not be read: {e}");
                    Err(true)
                }
            }
        };
        // This device's copy of the newest lists it saw.
        let local = self
            .keys
            .recall("vault")
            .await?
            .and_then(|b| hermod_proto::from_b64(&b))
            .map(|sealed| (open(self, &sealed), sealed));
        let local_unread = matches!(local, Some((Err(true), _)));
        let local = local.and_then(|(vault, sealed)| Some((vault.ok()?, sealed)));
        let server = data.as_ref().map(|sealed| (open(self, sealed), sealed));
        let server_unread = matches!(server, Some((Err(true), _)));
        let server = server.map(|(vault, sealed)| (vault.ok(), sealed));
        // The server's copy; or this device's, with none from the server
        // that opens.
        let unread = server_unread || local_unread && !matches!(server, Some((Some(_), _)));
        // Until a copy comes that reads: another device may save one.
        self.vault_unread = unread;
        let mut overwrite = false;
        let mut vault = match (server, local) {
            // Not saved over: with this device's copy to go by, or with
            // empty lists.
            (_, local) if unread => {
                self.say(VAULT_UNREAD);
                local.map(|(ours, _)| ours).unwrap_or_default()
            }
            // The server's copy is as new as ours, or newer.
            (Some((Some(theirs), sealed)), local)
                if local
                    .as_ref()
                    .is_none_or(|(l, _)| theirs.counter >= l.counter) =>
            {
                self.keys
                    .remember("vault", &hermod_proto::to_b64(sealed))
                    .await?;
                theirs
            }
            // Saved with the keys this session replaced, by another device
            // just before: this device's lists are newer, and are saved
            // over it.
            (Some((None, _)), _) if self.keys_changed && self.vault_loaded => {
                tracing::info!("a copy of the lists saved with the old keys");
                overwrite = true;
                self.vault.clone()
            }
            // Missing, older or unreadable while ours opens: the server
            // lost it or is handing back an old copy. Ours wins.
            (_, Some((ours, _))) => {
                tracing::warn!("the server's copy of the lists is older or missing");
                self.say("The server gave back an older copy of your lists, or none. Using this device's copy.");
                overwrite = true;
                ours
            }
            (None, None) => Vault::default(),
            (Some(_), None) => {
                self.say("Your saved lists were encrypted with keys this account no longer has, so they start empty.");
                overwrite = true;
                Vault::default()
            }
        };
        for edit in &self.edits {
            edit(&mut vault);
        }
        let status_changed = vault.status != self.vault.status;
        let servers_changed = vault.blocked_servers != self.vault.blocked_servers;
        let first = !self.vault_loaded;
        self.vault = vault;
        self.vault_loaded = true;
        if servers_changed {
            // Another device blocked a server, or took a block away.
            self.emit_blocked();
        }
        if first {
            self.await_arrivals();
        }
        if overwrite {
            self.edits.push(Box::new(|_| {}));
        }
        // Hidden, if invisible, before any room is opened.
        let mut out: Vec<Out> = self.visibility().into_iter().collect();
        if first {
            out.extend(self.read_own_log());
        }
        out.extend(self.save_vault());
        out.extend(self.review_saved_lists().await?);
        out.extend(self.after_lists());
        out.extend(self.vault_changed());
        if status_changed {
            let status = self.vault.status.clone();
            self.emit(Event::OwnStatus(status));
            out.extend(self.visibility());
            out.extend(self.announce_all(false));
        }
        if first {
            out.extend(self.process_inbox());
            out.extend(self.lookup_contacts());
            // The vault says how new the account's device list must be.
            out.extend(self.publish_device_list(false));
        }
        Ok(out)
    }

    /// The vault changed: follow its rooms and show its lists.
    fn vault_changed(&mut self) -> Vec<Out> {
        let mut out = self.sync_rooms();
        self.listening_changed();
        self.presence_changed();
        out.extend(self.profile_changed());
        out
    }

    // --- rooms --------------------------------------------------------------

    /// Channels and contacts, with their remote host if any.
    fn wanted(&self) -> Vec<(RoomKey, Target, Option<String>)> {
        let mut want: Vec<(RoomKey, Target, Option<String>)> = self
            .vault
            .channels
            .iter()
            .map(|name| {
                (
                    self.channel_room(name),
                    Target::Channel(name.clone()),
                    self.elsewhere(name),
                )
            })
            .collect();
        for c in self.vault.contacts.iter().filter(|c| c.added) {
            if let Some(key) = c.room_key() {
                want.push((key, Target::Contact(c.name.clone()), c.hub.clone()));
            }
        }
        want
    }

    fn sync_rooms(&mut self) -> Vec<Out> {
        if !self.vault_loaded {
            return Vec::new();
        }
        let want = self.wanted();
        let ids: HashSet<String> = want.iter().map(|(k, _, _)| k.id()).collect();
        let gone: Vec<String> = self
            .rooms
            .keys()
            .filter(|id| !ids.contains(*id))
            .cloned()
            .collect();
        let mut out = Vec::new();
        for id in gone {
            // A channel this account left, here or on another of its
            // devices: this device's leave goes first, while it is still
            // in the group to sign it.
            // Once: the room is forgotten here, so a later join and
            // leave starts afresh.
            if !self.left_sent.remove(&id)
                && self
                    .rooms
                    .get(&id)
                    .is_some_and(|r| matches!(r.conversation, Target::Channel(_)))
            {
                out.extend(self.send_leave(&id));
            }
            self.rooms.remove(&id);
            self.full_said.remove(&id);
            self.kept.granting.remove(&id);
            self.keys.forget(&id);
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
        for (key, conversation, hub) in want {
            let id = key.id();
            // A new entry can arrive before the old vault edit is saved.
            // Let the acknowledgement finish that instance before opening
            // another one. Never apply the same cleanup to both.
            if self.kept.retire_edits.contains_key(&id) {
                continue;
            }
            if let Some(r) = self.rooms.get_mut(&id) {
                // A channel's spelling, or a contact's name, may change.
                r.conversation = conversation;
                r.hub = hub;
                continue;
            }
            self.rooms.insert(
                id.clone(),
                Room {
                    group: Box::default(),
                    contact_before_loss: false,
                    key,
                    conversation,
                    hub,
                    closed: false,
                    opened: false,
                    shut_out: false,
                    unreachable: None,
                    subs: HashMap::new(),
                    avail: HashMap::new(),
                    fetching: false,
                    failures: 0,
                    removals: 0,
                    announced: false,
                    secured: false,
                    warned: false,
                    clean: false,
                    talk_limit: 0,
                    quality: crate::audio::Quality::High,
                    packet_ms: crate::audio::PacketLength::default(),
                    channel: None,
                    retention: Retention::NONE,
                    last: 0,
                    caught_up: false,
                    text_gap: None,
                    pending_voice: None,
                    voice_due: None,
                    welcome: Vec::new(),
                    resealed: None,
                    moved: None,
                    marked: None,
                    split: None,
                },
            );
            out.extend(self.check_end(&id));
            if self.follows(&id) {
                out.extend(self.open_room(&id));
            } else if let Some(r) = self.rooms.get_mut(&id) {
                r.closed = true;
            }
        }
        // Channels the account disconnected stay, and are not followed.
        out.extend(self.follow_connections());
        out
    }

    fn open_room(&mut self, id: &str) -> Option<Out> {
        if self
            .rooms
            .get(id)
            .is_some_and(|r| matches!(r.conversation, Target::Contact(_)))
        {
            return self.contact_start(id);
        }
        let r = self.rooms.get(id).filter(|r| !r.closed)?;
        if self.controls.defer_open(id) {
            return None;
        }
        self.open_request(&r.key, r.hub.as_deref(), self.watch_id(id))
    }

    /// The time to sign something for another server with: the clock's,
    /// but never the same twice. That server takes each signature once,
    /// and two made in one second for the same thing would be the same.
    pub(super) fn sign_time(&self) -> u64 {
        let at = unix_now().max(self.signed_at.get() + 1);
        self.signed_at.set(at);
        at
    }

    /// The request that opens the room of `key`. One that the server of
    /// `hub` hosts is opened through this account's own server, with a
    /// proof made for that server, this account and this moment.
    fn open_request(&self, key: &RoomKey, hub: Option<&str>, watch: Option<String>) -> Option<Out> {
        let challenge = self.challenge.as_ref()?;
        let (at, proof) = match hub {
            Some(hub) => {
                let at = self.sign_time();
                (
                    Some(at),
                    key.prove_remote(challenge, hub, &self.address, at),
                )
            }
            None => (None, key.prove(challenge)),
        };
        // The join ticket this account came with, until it is in.
        let pending = self
            .vault
            .join_tickets
            .get(&key.id())
            .filter(|_| hermod_proto::RoomKind::Private.matches(&key.auth_key(), &key.id()));
        let ticket = pending.and_then(|t| hermod_proto::JoinTicket::from_text(&t.ticket));
        // This device signs that the account joins with this ticket:
        // as a guest for the time the link said, or as a member, and
        // to listen only if the link said so. It signs with the
        // account's key, and with the ticket's own, which proves that
        // it holds the ticket. The ticket itself goes to no server.
        // The channel's server lets a new member in only with that. The
        // members' devices go by it too, not by a server's word: they
        // take a guest out of the group at the end of a pass, hold a
        // Listener to listening, and check the ticket against it.
        let accept = match (pending, &ticket, self.keys.secret()) {
            (Some(pending), Some(ticket), Some(secret)) => Some(secret.sign_join_accept(
                &key.id(),
                &self.address,
                ticket,
                pending.guest.unwrap_or(0),
                pending.listener,
                self.sign_time(),
            )),
            _ => None,
        };
        Some(room(RoomRequest::Open {
            room: key.id(),
            hub: hub.map(str::to_string),
            at,
            auth_key: key.auth_key(),
            proof,
            watch,
            accept,
            keep: Some(self.keep),
        }))
    }

    /// A conversation as it is said: "General on example.org", or "Kim
    /// (example.net)" for a contact on another server.
    pub(super) fn said_name(&self, target: &Target) -> String {
        match target {
            Target::Channel(name) => channel_words(name),
            Target::Contact(name) => self.display(name),
        }
    }

    /// Why nothing can be sent to room `id` now, if the server that
    /// hosts it cannot be asked: "example.org is not answering".
    pub(super) fn unreachable_why(&self, id: &str) -> Option<String> {
        let r = self.rooms.get(id)?;
        Some(hub_problem_words(r.hub.as_deref()?, r.unreachable?))
    }

    /// The server that hosts room `id` cannot be asked. Said once for
    /// each server, however many conversations it hosts.
    fn hub_unreachable(&mut self, id: &str, problem: hermod_proto::LookupProblem) {
        let Some(r) = self.rooms.get_mut(id) else {
            return;
        };
        let Some(hub) = r.hub.clone() else {
            return;
        };
        r.opened = false;
        r.clean = false;
        if r.unreachable.is_none() {
            r.contact_before_loss = r.group.accepted_contact();
        }
        *r.group = Default::default();
        self.incoming_text.forget(id);
        r.unreachable = Some(problem);
        r.subs.clear();
        r.avail.clear();
        r.fetching = false;
        r.announced = false;
        let name = r.conversation.clone();
        let name = self.said_name(&name);
        // A new connection proves the same signer and asks for this
        // exact attempt. Losing a reply never rejects a draft.
        self.keys.hold_output(id);
        self.unanswered.remove(id);
        self.room_gone(id);
        if self.down_hubs.insert(hub.clone()) {
            let there = self
                .rooms
                .values()
                .filter(|r| r.hub.as_deref() == Some(hub.as_str()))
                .count();
            self.speaker.tone(Tone::ConnectionLost);
            self.say(hub_lost_text(
                &hub,
                (there == 1).then_some(name.as_str()),
                problem,
            ));
        }
        self.presence_changed();
        self.lists_changed();
    }

    /// Room `id` opened again after its server was out of reach. Said
    /// once for each server.
    fn hub_back(&mut self, id: &str, hub: &str) {
        if !self.down_hubs.remove(hub) {
            return;
        }
        let there = self
            .rooms
            .values()
            .filter(|r| r.hub.as_deref() == Some(hub))
            .count();
        self.speaker.tone(Tone::Reconnected);
        self.say(if there == 1 {
            let name = self.rooms.get(id).map(|r| r.conversation.clone());
            let name = name.map(|c| self.said_name(&c)).unwrap_or_default();
            format!("{name} is back.")
        } else {
            format!("Your conversations on {hub} are back.")
        });
    }

    /// The server that hosts room `id` dropped messages kept there
    /// while this account's server could not be reached. Shown in the
    /// history list and said, once.
    fn gap(&mut self, id: &str, from: i64, to: i64) {
        let Some(r) = self.rooms.get(id) else {
            return;
        };
        if r.hub.is_none() || from > to {
            return;
        }
        // Gaps come again each time the room opens: the newest one said
        // is remembered.
        let seen = format!("gap:{id}");
        let told = self
            .history
            .seen(&seen)
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(i64::MIN);
        if to <= told {
            return;
        }
        if let Err(e) = self.history.set_seen(&seen, Some(&to.to_string())) {
            tracing::warn!("remembering a gap: {e:#}");
        }
        let name = r.conversation.clone();
        let text = gap_text(&self.said_name(&name), from, to, &self.domain);
        let uid = format!("gap-{from}-{to}");
        self.keep_notice(id, &uid, to, &text);
        self.say(text);
    }

    /// This device's push watch on room `id`: the same each time for the
    /// same push endpoint, so nothing needs keeping, and nobody else can
    /// guess it.
    fn watch_id(&self, id: &str) -> Option<String> {
        use sha2::{Digest, Sha256};
        let push = self.push.as_ref().filter(|_| self.push_on)?;
        let mut hash = Sha256::new();
        hash.update(b"hermod push watch\0");
        hash.update(push.endpoint.as_bytes());
        hash.update(b"\0");
        hash.update(id.as_bytes());
        Some(hex::encode(&hash.finalize()[..16]))
    }

    /// Watches open room `id` for push, unless done in the last day.
    fn watch_room(&mut self, id: &str) -> Option<Out> {
        let watch = self.watch_id(id)?;
        if self
            .watched
            .get(id)
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(24 * 3600))
        {
            return None;
        }
        let out = room(RoomRequest::Watch {
            room: id.to_string(),
            watch,
        });
        self.watched
            .insert(id.to_string(), std::time::Instant::now());
        Some(out)
    }

    fn push_subscribe(&mut self, target: PushTarget) -> Vec<Out> {
        if self.push.as_ref() != Some(&target) {
            self.watched.clear();
        }
        self.push = Some(target);
        if !self.kept.in_now {
            // Sent once logged in.
            return Vec::new();
        }
        self.push_now()
    }

    /// Subscribes the inbox and watches the open rooms.
    fn push_now(&mut self) -> Vec<Out> {
        let Some(push) = self.push.clone().filter(|_| self.push_on) else {
            return Vec::new();
        };
        let mut out = vec![account(ClientMessage::PushSubscribe {
            endpoint: push.endpoint,
            p256dh: push.p256dh,
            auth: push.auth,
        })];
        let open: Vec<String> = self
            .rooms
            .iter()
            .filter(|(_, r)| r.opened)
            .map(|(id, _)| id.clone())
            .collect();
        out.extend(open.iter().filter_map(|id| self.watch_room(id)));
        out
    }

    fn push_unsubscribe(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        if self.kept.in_now && self.push_on {
            self.kept
                .settings
                .retain(|c| !matches!(c, Command::PushUnsubscribe));
            out.push(account(ClientMessage::PushUnsubscribe));
            let open: Vec<String> = self
                .rooms
                .iter()
                .filter(|(_, r)| r.opened)
                .map(|(id, _)| id.clone())
                .collect();
            for id in open {
                if let Some(watch) = self.watch_id(&id) {
                    out.push(room(RoomRequest::Unwatch { room: id, watch }));
                }
            }
        }
        self.push = None;
        self.watched.clear();
        out
    }

    /// The room of a conversation in our lists.
    fn room_of(&self, target: &Target) -> Option<String> {
        self.rooms
            .iter()
            .find(|(_, r)| r.conversation == *target)
            .map(|(id, _)| id.clone())
    }

    fn room_name(&self, id: &str) -> String {
        self.rooms
            .get(id)
            .map(|r| target_name(&r.conversation).to_string())
            .unwrap_or_default()
    }

    /// Asks the server where a room's group stands.
    fn fetch(&mut self, id: &str) -> Option<Out> {
        if self.changes_check.is_none() {
            self.changes_check = Some(tokio::time::Instant::now() + CHANGES_CHECK);
        }
        let r = self.rooms.get_mut(id)?;
        if r.fetching || (!r.opened && !r.moved.as_ref().is_some_and(|m| m.checked)) || r.closed {
            return None;
        }
        r.clean = false;
        match r.group.start(&mut self.keys, &r.key, r.hub.clone()) {
            Ok(out) => {
                r.fetching = true;
                self.unanswered.insert(id.into(), Instant::now());
                Some(out)
            }
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "could not start a group binding");
                self.group_failed(id, "waiting for a verified membership");
                None
            }
        }
    }

    /// Reauthenticate after a lost reply. Only the answer naming the
    /// whole attempt and submission can settle a durable change.
    fn changes_due(&mut self) -> Vec<Out> {
        self.expire_incoming_text();
        let mut retry = Vec::new();
        let now = Instant::now();
        let longest = Duration::from_secs(hermod_proto::MOST_TALK_SECONDS + 10);
        self.talks_in.retain(|_, (_, at)| at.elapsed() < longest);
        self.early_starts
            .retain(|_, (came, _, _)| came.waited(now, self.busy) < AHEAD_KEEP);
        let open: Vec<String> = self
            .rooms
            .iter()
            .filter(|(_, r)| {
                r.opened
                    || (r.fetching
                        && !r.closed
                        && (r.group.closed_notice
                            || r.moved.as_ref().is_some_and(|m| m.checked)
                            || matches!(r.conversation, Target::Contact(_))))
            })
            .map(|(id, _)| id.clone())
            .collect();
        self.unanswered.retain(|id, _| open.contains(id));
        let mut out = Vec::new();
        self.kept
            .granting
            .retain(|id, s| s.current() && self.rooms.contains_key(id));
        for id in &open {
            if self.rooms[id]
                .text_gap
                .as_ref()
                .is_some_and(messages::TextGap::retry_due)
                && !self.rooms[id].caught_up
            {
                retry.push(id.clone());
            }
            out.extend(self.poll_grant(id));
            if let Some(next) = self.rooms[id].group.contact_poll() {
                out.push(next);
                continue;
            }
            out.extend(self.rooms[id].group.competing_start());
            if let Some(next) = self.rooms[id].group.waiting_state(id, &mut self.keys) {
                out.push(next);
                continue;
            }
            if !self.keys.is_waiting(id)
                && !self.rooms[id].fetching
                && !self.rooms[id].group.expiring()
            {
                self.unanswered.remove(id);
                continue;
            }
            let talk = self.talks_in.contains_key(id);
            let since = self.unanswered.entry(id.clone()).or_insert(now);
            if talk {
                *since = now;
                continue;
            }
            if !self.rooms[id].group.expiring() && now.duration_since(*since) < CHANGE_ANSWER_WAIT {
                // An unadmitted device misses the notification when
                // another commit overtakes its snapshot. Leave the
                // ordinary timeout and durable submission checks intact.
                if self.rooms[id].fetching
                    && matches!(self.rooms[id].conversation, Target::Channel(_))
                    && !self.keys.is_waiting(id)
                    && self.keys.epoch(id).is_none()
                {
                    out.extend(self.rooms[id].group.refresh_join(id));
                }
                continue;
            }
            self.unanswered.remove(id);
            let _room = self.room_span(id).entered();
            tracing::debug!("checking the current group after a missed answer");
            if let Some(r) = self.rooms.get_mut(id) {
                r.fetching = false;
            }
            if !self.rooms[id].opened && matches!(self.rooms[id].conversation, Target::Contact(_)) {
                out.extend(self.contact_start(id))
            } else {
                out.extend(self.fetch(id));
            }
        }
        self.changes_check =
            (!open.is_empty()).then(|| tokio::time::Instant::now() + CHANGES_CHECK);
        for id in retry {
            if self.room_clean(&id) {
                out.extend(self.catch_up(&id));
            }
        }
        out
    }

    /// Tells the user once that a conversation's encryption is stuck.
    fn group_failed(&mut self, id: &str, why: impl std::fmt::Display) {
        let Some(r) = self.rooms.get_mut(id) else {
            return;
        };
        if !std::mem::replace(&mut r.warned, true) {
            let name = target_name(&r.conversation).to_string();
            self.say(format!("Could not set up encryption for {name}: {why}."));
        }
    }

    fn policy(&self, id: &str) -> Policy {
        let mut pins: HashMap<String, Vec<Vec<u8>>> = HashMap::new();
        for c in &self.vault.contacts {
            pins.insert(self.contact_address(&c.name), c.keys());
        }
        let contact = self.rooms.get(id).and_then(|r| match &r.conversation {
            Target::Contact(name) => Some(self.contact_address(name)),
            Target::Channel(_) => None,
        });
        Policy {
            me: self.address.clone(),
            my_key: self
                .identity
                .as_ref()
                .map(|i| i.identity_key.clone())
                .unwrap_or_default(),
            my_devices: self.my_devices(),
            contact,
            pins,
            verified_members: self.verified_member_pins(),
            refreshing: self.refreshing.clone(),
            rules: self.channel_rules(id),
            ended: self.ended_guests(id),
            refused: self.refused_in(id),
            directory: self
                .directory
                .iter()
                .map(|(address, l)| {
                    let key = l.identity.as_ref().map(|i| i.identity_key.clone());
                    (
                        address.clone(),
                        (key, l.devices.iter().map(|d| d.device.clone()).collect()),
                    )
                })
                .collect(),
        }
    }

    /// Release waiting output only after the verified admission gate.
    fn tidy(&mut self, id: &str) -> Vec<Out> {
        if self.rooms.get(id).is_some_and(|r| r.group.conflicting_head) {
            return self.mark_epoch(id, None, false).into_iter().collect();
        }
        let (mut out, clean) = self.review_group(id);
        let Some(r) = self.rooms.get_mut(id) else {
            return out;
        };
        let became = clean && !r.clean;
        let changed = r.clean != clean;
        if changed {
            tracing::debug!(clean, "room membership checked");
            r.clean = clean;
        }
        if changed {
            // Who can hear follows whether talking is allowed.
            self.lists_changed();
        }
        if self.room_clean(id) {
            if self.wait_announced.remove(id) {
                self.say(format!("{} is ready again.", self.room_name(id)));
            }
            if became {
                out.extend(self.in_sync(id));
                if let Some(joined) = self.handoff_wanted.remove(id)
                    && self
                        .keys
                        .checkpoint(id)
                        .ok()
                        .flatten()
                        .is_some_and(|p| p.own() == &joined)
                {
                    out.extend(self.ask_for_history(id));
                }
            }
            self.kept_guest_ready(id);
            self.listener_told(id);
            // in_sync marks the very first verified epoch as secured.
            // A returning device may have no more directory work to do.
            if self
                .rooms
                .get(id)
                .is_some_and(|r| r.secured && !r.announced)
            {
                out.extend(self.announce(id, None, true));
            }
            // Which group this device sees, once for each epoch, after a
            // moment: not at the instant every device applied the change.
            self.mark_later(id);
            // What waited for the room's server to answer goes now.
            out.extend(self.flush_outbox(id));
            // So does the word that this account is connected again.
            out.extend(self.pay_connection(id));
        }
        if !clean && changed {
            out.extend(self.pause_speech(id));
        }
        out.extend(self.resume_press(id));
        out.extend(self.resume_check_press(id));
        // History for joiners that were not checked yet.
        out.extend(self.held_handoffs_now(id));
        out
    }

    /// Whether anything sealed for the room may go to it now (audio,
    /// text, notes, a channel's new key): everyone in it checks out,
    /// against the newest rules for a channel.
    /// Who would hear a turn started now: the listeners, once talking
    /// there is allowed. While the room is still being checked (after a
    /// key change, say) talking is refused, so nobody is listed as hearing.
    fn hearing(&mut self, id: &str) -> Vec<hermod_e2ee::audience::Listener> {
        if self.keys.is_ready(id) && self.room_clean(id) {
            self.listeners(id)
        } else {
            Vec::new()
        }
    }

    fn room_clean(&self, id: &str) -> bool {
        self.rooms
            .get(id)
            .is_some_and(|r| r.clean && !r.channel.as_ref().is_some_and(|c| c.missing))
    }

    fn tidy_all(&mut self) -> Vec<Out> {
        let ids: Vec<String> = self.rooms.keys().cloned().collect();
        ids.iter().flat_map(|id| self.tidy(id)).collect()
    }

    /// The admission gate needs the latest signed device lists. Fetch
    /// them before asking the gate to release the room, including when
    /// the address is known but this device or identity key is new.
    fn lookup_members(&mut self, members: &[hermod_e2ee::Member]) -> Vec<Out> {
        let mut out = Vec::new();
        let unknown: HashSet<String> = members
            .iter()
            .map(|m| m.address.clone())
            .filter(|a| *a != self.address && !self.directory.contains_key(a))
            .collect();
        for address in unknown {
            out.extend(self.lookup(&address, false));
        }
        // Members whose keys or devices the directory did not list: their
        // account may have changed since we looked. Ask again, at most
        // every few seconds, before checking again.
        let changed: HashSet<String> = members
            .iter()
            .filter(|m| m.address != self.address)
            .filter(|m| {
                self.directory.get(&m.address).is_some_and(|l| {
                    l.identity.as_ref().map(|i| &i.identity_key) != Some(&m.identity_key)
                        || !l.devices.iter().any(|d| d.device == m.device)
                })
            })
            .map(|m| m.address.clone())
            .collect();
        for address in changed {
            let asked = self.looked_up.get(&address).map(|at| at.elapsed());
            match asked {
                // Asked a moment ago, perhaps just before their account
                // changed: nobody is taken out on old news. They are kept,
                // unheard, and looked up again shortly.
                Some(age) if age < RECHECK_AFTER => {
                    tracing::debug!(
                        "a member's keys or device the directory did not list; looking again shortly"
                    );
                    self.refreshing.insert(address.clone());
                    self.recheck
                        .insert(address, tokio::time::Instant::now() + (RECHECK_AFTER - age));
                }
                _ => {
                    if self.refreshing.insert(address.clone()) {
                        out.extend(self.lookup(&address, true));
                    }
                }
            }
        }
        out
    }

    /// The group is current and each member passed the admission gate.
    fn in_sync(&mut self, id: &str) -> Vec<Out> {
        self.audio_caught_up(id);
        let resealed = self.reseal(id);
        let mut out = self.in_sync_now(id);
        out.extend(resealed);
        out
    }

    fn incoming_turn(&mut self, id: String, stream: u32, note: Vec<u8>) {
        // Only for a room this device has open, and only with a
        // note that a member sealed and signed: otherwise it is
        // nobody we can name, so not played.
        let Some(conversation) = self
            .rooms
            .get(&id)
            .filter(|r| r.opened)
            .map(|r| r.conversation.clone())
        else {
            tracing::debug!(stream, "voice in a room not open here");
            return;
        };
        let Some((talker, turn, codec)) = self.talker(&id, &note) else {
            tracing::debug!(stream, "voice whose note does not check out");
            return;
        };
        // A turn's note comes once: the same turn again is the
        // server playing it a second time.
        self.seen_turns
            .retain(|_, at| at.elapsed().as_secs() <= 2 * NOTE_FRESH_SECONDS);
        if self.seen_turns.insert(turn, Instant::now()).is_some() {
            tracing::warn!(stream, "voice that was already played");
            return;
        }
        if self.streams.len() >= MAX_INCOMING && !self.streams.contains_key(&stream) {
            tracing::debug!(stream, "too many voices at once");
            return;
        }
        let from = self.display(&talker.address);
        let (said_in, said_of) = (id.clone(), talker.address.clone());
        if self.listener_drops(&id, &talker.address) {
            // A Listener the server gave the floor all the
            // same: not heard, not said, and not kept.
            tracing::warn!("not heard: a listener was given the floor");
            let talker = Some((talker.address, talker.device));
            self.ignore_stream(stream, from, Source::Room(id), talker);
            return;
        }
        if self.server_blocked(&talker.address) {
            // On a server this account blocks: not heard, not
            // said, and not kept.
            tracing::debug!("not heard: their server is blocked");
            let talker = Some((talker.address, talker.device));
            self.ignore_stream(stream, from, Source::Room(id), talker);
            return;
        }
        if self.voice_muted(&conversation, &talker.address) {
            // Muted: not heard, not said.
            tracing::debug!(%from, "not heard: voice muted");
            let talker = Some((talker.address, talker.device));
            self.ignore_stream(stream, from, Source::Room(id), talker);
            return;
        }
        if same_address(&talker.address, &self.address)
            && !crate::audio_settings::get().hear_yourself
        {
            // Yourself, from another device: said, not heard.
            tracing::debug!("not heard: this account's other device");
            let talker = Some((talker.address, talker.device));
            self.ignore_stream(stream, from, Source::Room(id), talker);
            self.say(match conversation {
                Target::Channel(c) => {
                    let c = channel_words(&c);
                    format!("You are talking in {c} from another device.")
                }
                Target::Contact(c) => {
                    format!("You are talking to {c} from another device.")
                }
            });
            return;
        }
        let talker = Some((talker.address, talker.device));
        if self.deafened {
            // Deafened: said, but not heard.
            tracing::debug!(%from, "not heard: deafened");
            self.ignore_stream(stream, from.clone(), Source::Room(id), talker);
            self.say(match conversation {
                Target::Channel(c) => {
                    let c = channel_words(&c);
                    format!("{from} talking in {c}, not heard: you are deafened.")
                }
                Target::Contact(_) => {
                    format!("{from} talking to you, not heard: you are deafened.")
                }
            });
            return;
        }
        if self.solo.as_ref().is_some_and(|solo| *solo != conversation) {
            // Solo on another conversation: not heard, not said,
            // and its audio dropped as it comes.
            tracing::debug!(%from, "not heard: solo");
            self.ignore_stream(stream, from, Source::Room(id), talker);
            return;
        }
        if !self.voice_starts(&id, stream) {
            // A channel this device does not play live, or a
            // voice that starts while another plays as the
            // account scans: not heard, not said, and kept as
            // a missed voice message.
            tracing::debug!(%from, "not heard: not played live");
            self.ignore_stream(stream, from, Source::Room(id), talker);
            return;
        }
        let held = match &conversation {
            Target::Contact(name) => self.contact(name).is_some_and(|c| c.new_key.is_some()),
            Target::Channel(_) => false,
        };
        self.incoming_start(
            stream,
            from.clone(),
            Source::Room(id),
            talker,
            (turn, codec),
            held,
        );
        // As it is said: with their server the first time.
        let from = self.said(&said_in, &said_of);
        self.say(match conversation {
            _ if held => format!(
                "{from} is talking, but their audio is held until you accept their new keys."
            ),
            Target::Channel(c) => format!("{from} talking in {}.", channel_words(&c)),
            Target::Contact(_) => format!("{from} talking to you."),
        });
    }

    /// Opens the audio of turns in room `id` that came sealed in the
    /// epoch after this device's, now that it has taken in a change.
    fn audio_caught_up(&mut self, id: &str) {
        if let Some((came, stream, note)) = self.early_starts.remove(id)
            && came.waited(Instant::now(), self.busy) < AHEAD_KEEP
            && self.talks_in.get(id).is_some_and(|(s, _)| *s == stream)
        {
            self.incoming_turn(id.to_owned(), stream, note);
        }
        let room = Source::Room(id.to_string());
        let (now, busy) = (Instant::now(), self.busy);
        let waiting: Vec<Vec<u8>> = self
            .streams
            .values_mut()
            .filter(|i| i.source == room)
            .flat_map(|i| std::mem::take(&mut i.ahead))
            .filter(|(came, _)| came.waited(now, busy) < AHEAD_KEEP)
            .map(|(_, bytes)| bytes)
            .collect();
        for bytes in waiting {
            self.audio_in(&bytes);
        }
    }

    fn in_sync_now(&mut self, id: &str) -> Vec<Out> {
        let ready = self.keys.is_ready(id);
        let Some(r) = self.rooms.get_mut(id) else {
            return Vec::new();
        };
        r.failures = 0;
        r.warned = false;
        let newly = ready && !std::mem::replace(&mut r.secured, true);
        let conversation = r.conversation.clone();
        let mut out = Vec::new();
        if newly {
            self.controls.bound(id);
            self.arrivals_continue();
            // Joined, or joined again: the room is told once it is clean.
            if let Some(r) = self.rooms.get_mut(id) {
                r.announced = false;
            }
            self.emit(Event::Secured(conversation));
            self.lists_changed();
        }
        if ready {
            self.text_caught_up(id);
            out.extend(self.catch_up(id));
        }
        // Who joined or left, from the group itself.
        if ready {
            self.audience_changed(id, newly);
        }
        // Called on the transition to a verified, writable epoch.
        if self.room_clean(id) {
            out.extend(self.check_welcome(id));
            out.extend(self.send_waiting_welcome(id));
            out.extend(self.try_move(id));
            out.extend(self.set_up_channel(id));
        }
        // A move made by another admin can be read.
        out.extend(self.check_moved(id));
        out.extend(self.audit_removals());
        out
    }

    /// The server that hosts room `id` has an older group than this
    /// device was in (epoch `local`), or none: as a server restored from
    /// a backup does. With none, the device starts a new group. An older
    /// one it does not join: the key store refuses an epoch older than
    /// it has seen, or the server could take the group back to before
    /// someone was taken out. Said once for the room, as for a key log
    /// that went back, and instead of the failure to join.
    fn group_went_back(&mut self, id: &str, local: u64, epoch: Option<u64>) {
        tracing::warn!(local, ?epoch, "the server's group went back");
        if !self.groups_went_back.insert(id.to_string()) {
            return;
        }
        if let Some(r) = self.rooms.get_mut(id) {
            r.warned = true;
        }
        let name = self.room_name(id);
        self.say(group_went_back_text(&name, epoch.is_none()));
    }

    /// What this device shows the members of room `id` when it comes
    /// into the room's encrypted group: the ticket this account joined
    /// the room with and what it signed for it, as the channel's
    /// server handed both back, or else the ticket that the move to
    /// this room carried, signed for here. What the account signed
    /// says which room the server's pair is for: after a move the
    /// server still hands on the ticket for the room the channel left.
    fn join_note(&self, id: &str) -> hermod_proto::JoinNote {
        if !self.private_room(id) {
            return hermod_proto::JoinNote::default();
        }
        let joined = self.join_notes.get(id);
        let accept = self.join_accepts.get(id).filter(|accept| {
            self.rooms_back(id).iter().any(|origin| {
                joined.is_some_and(|ticket| ticket.taken_with(origin, accept))
                    && self
                        .identity
                        .as_ref()
                        .is_some_and(|i| accept.holds(origin, &i.identity_key))
            })
        });
        // A later newcomer knows only this room. Show the ticket
        // signed for this key when our ordinary admission predates
        // the move. Never replace a guest or listen-only acceptance.
        let use_pass = accept.is_none_or(|a| {
            a.seconds == 0 && !a.listener && joined.is_some_and(|record| !record.taken_with(id, a))
        });
        match (use_pass, self.vault.move_passes.get(id), self.keys.secret()) {
            (true, Some(pass), Some(secret)) => hermod_proto::JoinNote {
                ticket: Some(pass.record.clone()),
                accept: Some(secret.sign_join_accept(
                    id,
                    &self.address,
                    &pass.ticket,
                    0,
                    false,
                    self.sign_time(),
                )),
            },
            _ => hermod_proto::JoinNote {
                ticket: accept.and(joined).cloned(),
                accept: accept.cloned(),
            },
        }
    }

    /// Counts that this device was taken out of the group of room
    /// `id`, and says whether that is the members' devices turning it
    /// down ([`Session::join_turned_down`]): a private channel
    /// whose staff this account is not on, and the device was taken
    /// out a few times after it joined with a ticket, or with nothing
    /// to show, or many times whatever it showed.
    fn turned_down(&mut self, id: &str) -> bool {
        let judged = match self.rooms.get(id).map(|r| &r.conversation) {
            Some(Target::Channel(name)) => self.is_private(name) && !self.is_admin_of(name),
            _ => false,
        };
        let with_ticket = self
            .ticket_joins
            .get(id)
            .is_some_and(|at| at.elapsed() < TICKET_JOIN_WINDOW);
        let nothing_shown = self.join_note(id).ticket.is_none();
        let Some(r) = self.rooms.get_mut(id) else {
            return false;
        };
        r.removals += 1;
        let most = if with_ticket || nothing_shown {
            MAX_TICKET_REMOVALS
        } else {
            MAX_REMOVALS
        };
        judged && r.removals > most
    }

    /// Looks up again the accounts whose members were kept, unheard,
    /// because the directory had been asked about them only a moment
    /// before they showed keys or a device it did not list.
    fn recheck_due(&mut self) -> Vec<Out> {
        let now = tokio::time::Instant::now();
        let due: Vec<String> = self
            .recheck
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(address, _)| address.clone())
            .collect();
        let mut out = Vec::new();
        for address in due {
            self.recheck.remove(&address);
            self.refreshing.insert(address.clone());
            out.extend(self.lookup(&address, true));
        }
        out
    }

    /// Renews this device's own keys in the rooms where they are due: an
    /// MLS commit that changes nothing but this device's keys, so that
    /// someone who copied its keys once cannot read what comes after.
    async fn renew_keys(&mut self) -> anyhow::Result<Vec<Out>> {
        self.renew_at = tokio::time::Instant::now() + RENEW_CHECK;
        let mut out = Vec::new();
        // Not in the middle of a turn: its frames are sealed for the epoch.
        if !matches!(self.talk, Talk::Idle) {
            return Ok(out);
        }
        // Commits of ours the server took since the last check renewed the
        // keys: kept, so a restart does not forget when.
        for id in std::mem::take(&mut self.renewed_unsaved) {
            if let Some(at) = self.renewed.get(&id) {
                self.keys
                    .remember(&format!("renewed {id}"), &at.to_string())
                    .await?;
            }
        }
        let ids: Vec<String> = self
            .rooms
            .iter()
            .filter(|(_, r)| r.secured && r.opened)
            .map(|(id, _)| id.clone())
            .collect();
        let now = unix_now();
        for id in ids {
            if !self.keys.is_ready(&id) || self.keys.is_waiting(&id) {
                continue;
            }
            let last = match self.renewed.get(&id) {
                Some(at) => *at,
                None => {
                    let name = format!("renewed {id}");
                    let kept = self
                        .keys
                        .recall(&name)
                        .await?
                        .and_then(|at| at.parse::<u64>().ok());
                    let at = match kept {
                        Some(at) => at,
                        None => {
                            // Joining made new keys: counted from now.
                            self.keys.remember(&name, &now.to_string()).await?;
                            now
                        }
                    };
                    self.renewed.insert(id.clone(), at);
                    at
                }
            };
            let sent = self.sent_since.get(&id).copied().unwrap_or(0);
            let limit = self.renew_limit_of(&id);
            let age = Duration::from_secs(now.saturating_sub(last));
            if !renew_due(age, sent, limit, self.renew_spread) {
                continue;
            }
            let Some(key) = self.rooms.get(&id).map(|r| r.key.clone()) else {
                continue;
            };
            out.extend(self.renew_group(&id, &key));
        }
        Ok(out)
    }

    /// Counts something sent to a room, towards renewing this device's
    /// keys there.
    pub(super) fn count_sent(&mut self, id: &str) {
        let limit = self.renew_limit_of(id);
        let n = self.sent_since.entry(id.to_string()).or_default();
        *n = n.saturating_add(1);
        if *n >= limit {
            // Soon, but not in the middle of what is being sent.
            self.renew_at = self
                .renew_at
                .min(tokio::time::Instant::now() + Duration::from_secs(5));
        }
    }

    /// How many sends this device renews its keys in room `id` after,
    /// drawn once for each renewal.
    fn renew_limit_of(&mut self, id: &str) -> u32 {
        *self
            .renew_after
            .entry(id.to_string())
            .or_insert_with(renew_limit)
    }

    /// Posts room `id`'s epoch mark after a random wait ([`mark_delay`]),
    /// unless one waits already.
    fn mark_later(&mut self, id: &str) {
        self.marks_due
            .entry(id.to_string())
            .or_insert_with(|| tokio::time::Instant::now() + mark_delay());
    }

    /// Posts the epoch marks whose wait is over.
    fn marks_now(&mut self) -> Vec<Out> {
        let now = tokio::time::Instant::now();
        let due: Vec<String> = self
            .marks_due
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| id.clone())
            .collect();
        due.iter()
            .filter_map(|id| {
                self.marks_due.remove(id);
                self.mark_epoch(id, None, false)
            })
            .collect()
    }

    // --- presence and notes -------------------------------------------------

    /// Seals a note for a room.
    fn seal(&mut self, id: &str, note: &Note) -> Option<Vec<u8>> {
        let body = serde_json::to_string(&Stamped {
            at: unix_now(),
            note: note.clone(),
        })
        .ok()?;
        let signature = hermod_proto::to_b64(&self.keys.sign(id, body.as_bytes()));
        let plain = serde_json::to_vec(&SignedNote { body, signature }).ok()?;
        self.keys.encrypt(id, &plain).ok()
    }

    /// Opens a note from a room: who sent it, signed by their device and
    /// fresh, or `None`.
    fn open_note(&mut self, id: &str, sealed: &[u8]) -> Option<(Note, Member)> {
        // The note counts as heard only if the member whose place
        // sealed it signed it: any member can seal one under another's
        // key, and one that counted would shut the real member out.
        let mut signed = None;
        let theirs = |opened: &hermod_e2ee::Opened| {
            let Some(member) = &opened.sender else {
                return false;
            };
            let Ok(note) = serde_json::from_slice::<SignedNote>(&opened.payload) else {
                return false;
            };
            let checks = hermod_proto::from_b64(&note.signature)
                .is_some_and(|signature| member.verify(id, note.body.as_bytes(), &signature));
            signed = Some(note);
            checks
        };
        let opened = match self.keys.decrypt(id, sealed, theirs) {
            Ok(opened) => opened,
            Err(hermod_e2ee::OpenError::NotTheirs) => {
                tracing::warn!("a note whose signature does not match its sender");
                return None;
            }
            Err(e) => {
                tracing::debug!(error = %e, "a note that does not open");
                return None;
            }
        };
        let (signed, member) = (signed?, opened.sender?);
        let stamped: Stamped = serde_json::from_str(&signed.body).ok()?;
        if stamped.at.abs_diff(unix_now()) > NOTE_FRESH_SECONDS {
            tracing::warn!(at = stamped.at, "a stale note, perhaps replayed");
            self.note_off_clock(&member.address, stamped.at as i64 - unix_now() as i64);
            return None;
        }
        // Someone still in the group who should not be (banned, not the
        // contact, keys the directory does not know) is not heard or
        // listed, even while their removal is being refused.
        if !self.policy(id).trusted(&member) {
            tracing::warn!("a note from a member who should not be in the room");
            // If they turn out to belong, what they said was missed: once
            // everyone checks out, the room is asked who is there again.
            if let Some(r) = self.rooms.get_mut(id) {
                r.announced = false;
            }
            return None;
        }
        Some((stamped.note, member))
    }

    /// Tells a room, or one connection in it, that we are here. Not
    /// while someone in its group does not check out: the note says our
    /// status, and is sealed for everyone in the group. It goes once they
    /// are out (see [`Session::tidy`]).
    fn announce(&mut self, id: &str, to: Option<u32>, hello: bool) -> Option<Out> {
        if !self.keys.is_ready(id) {
            return None;
        }
        if !self.room_clean(id) {
            if let Some(r) = self.rooms.get_mut(id) {
                r.announced = false;
            }
            return None;
        }
        // Invisible: nothing says we are here. When that ends, the rooms
        // are greeted again.
        if self.invisible() {
            if let Some(r) = self.rooms.get_mut(id) {
                r.announced = false;
            }
            return None;
        }
        let elsewhere = !self.plays_live(id);
        let note = Note::Presence {
            availability: self.shown_availability(),
            hello,
            profile: self.own_share(),
            elsewhere,
        };
        let data = self.seal(id, &note)?;
        // What the whole room was told last. A greeting back to one
        // connection tells the others nothing.
        if to.is_none() {
            if let Some(r) = self.rooms.get_mut(id) {
                r.announced = true;
            }
            self.told_elsewhere.insert(id.to_string(), elsewhere);
        }
        Some(room(RoomRequest::Post {
            room: id.to_string(),
            to,
            data,
        }))
    }

    /// How available this device says it is: the account's status, but
    /// away while idle if the account is available.
    fn shown_availability(&self) -> Availability {
        match self.vault.status.availability {
            Availability::Available if self.idle => Availability::Away,
            other => other,
        }
    }

    /// How available someone is, from what each of their connected
    /// devices said: busy on any wins, then available on any, so a phone
    /// in use is not hidden by an idle computer, and away only if every
    /// device is.
    fn availability_of(&self, address: &str) -> Availability {
        let rank = |a: Availability| match a {
            Availability::Busy => 3,
            Availability::Available | Availability::Invisible => 2,
            Availability::Away => 1,
        };
        self.rooms
            .values()
            .flat_map(|r| {
                r.subs.iter().filter_map(|(sub, who)| {
                    (who.as_deref() == Some(address))
                        .then(|| r.avail.get(sub).copied())
                        .flatten()
                })
            })
            .max_by_key(|a| rank(*a))
            .unwrap_or_default()
    }

    /// This device became idle, or is in use again: the others are told
    /// when that changes how available it shows.
    fn set_idle(&mut self, idle: bool) -> Vec<Out> {
        if self.idle == idle {
            return Vec::new();
        }
        let before = self.shown_availability();
        self.idle = idle;
        if self.shown_availability() == before {
            return Vec::new();
        }
        self.announce_all(false)
    }

    /// Tells the app something is worth a notification, unless we are
    /// busy.
    pub(super) fn notify(&mut self, title: &str, body: &str) {
        if self.vault.status.availability == Availability::Busy {
            return;
        }
        self.emit(Event::Notify {
            title: title.to_string(),
            body: body.to_string(),
        });
    }

    fn announce_all(&mut self, hello: bool) -> Vec<Out> {
        let ids: Vec<String> = self.rooms.keys().cloned().collect();
        ids.iter()
            .flat_map(|id| {
                self.mark_later(id);
                self.announce(id, None, hello)
            })
            .collect()
    }

    fn posted(&mut self, id: String, from: u32, data: Vec<u8>) -> Vec<Out> {
        let _room = self.room_span(&id).entered();
        if Self::is_epoch_mark(&data) {
            return self.epoch_marked(&id, from, &data);
        }
        let Some((note, member)) = self.open_note(&id, &data) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Note::Presence {
            availability,
            hello,
            profile,
            elsewhere,
        } = note
        {
            let quiet = self.elsewhere.entry(id.clone()).or_default();
            let changed = if elsewhere {
                quiet.insert(from)
            } else {
                quiet.remove(&from)
            };
            if changed {
                // Who can hear follows what each device plays.
                self.lists_changed();
            }
            let Some(r) = self.rooms.get_mut(&id) else {
                return out;
            };
            r.subs.insert(from, Some(member.address.clone()));
            // Nobody says they are invisible: they would not post.
            let availability = match availability {
                Availability::Invisible => Availability::Available,
                other => other,
            };
            r.avail.insert(from, availability);
            if let Some(share) = profile {
                out.extend(self.profile_shared(&member.address, share));
            }
            if hello {
                out.extend(self.announce(&id, Some(from), false));
                out.extend(self.mark_epoch(&id, Some(from), true));
            }
            if !self.directory.contains_key(&member.address) && member.address != self.address {
                out.extend(self.lookup(&member.address, false));
            }
            self.presence_changed();
        }
        out
    }

    /// Who sealed a note to talk, by name, if anyone we know.
    fn note_sender(&mut self, id: &str, note: &[u8]) -> Option<String> {
        self.talker(id, note)
            .map(|(m, _, _)| self.display(&m.address))
    }

    /// The member who sealed and signed a note to talk, and the turn it
    /// starts, if it checks out.
    fn talker(&mut self, id: &str, note: &[u8]) -> Option<(Member, Turn, crate::audio::Codec)> {
        let (Note::Talk { turn, codec }, member) = self.open_note(id, note)? else {
            return None;
        };
        let turn = hermod_proto::from_b64(&turn)?.try_into().ok()?;
        Some((member, turn, codec))
    }

    // --- the directory, contacts and invitations --------------------------

    /// Asks the directory about an account, unless it was asked lately.
    /// `force` asks now whatever, and for a fresh answer: for an account
    /// on another server, the server asks that server again rather than
    /// answer from what it kept, which may be from before a device of
    /// theirs that shows in a group was on their list.
    fn lookup(&mut self, address: &str, force: bool) -> Option<Out> {
        let address = self.contact_address(address);
        if !force
            && self
                .looked_up
                .get(&address)
                .is_some_and(|at| at.elapsed() < LOOKUP_EVERY)
        {
            return None;
        }
        self.looked_up.insert(address.clone(), Instant::now());
        tracing::debug!(%address, force, "looking up an account");
        let log_size = self.log_size_for(&address);
        Some(room(RoomRequest::Directory {
            name: address,
            fresh: force,
            log_size,
        }))
    }

    /// Looks up every contact, to notice keys and devices that changed.
    fn lookup_contacts(&mut self) -> Vec<Out> {
        let addresses: Vec<String> = self
            .vault
            .contacts
            .iter()
            .filter(|c| !self.local_blocks_contact(&c.name))
            .map(|c| self.contact_address(&c.name))
            .collect();
        addresses
            .iter()
            .filter_map(|a| self.lookup(a, false))
            .collect()
    }

    /// A contact's device came or went: their devices or keys may have
    /// changed.
    fn check_contact_of(&mut self, id: &str) -> Option<Out> {
        let Some(Target::Contact(name)) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return None;
        };
        let address = self.contact_address(&name);
        // A contact's room has few connections, so asking each time is
        // cheap, and a key change is noticed at once.
        self.lookup(&address, true)
    }

    /// Another server could not be asked about `name`: nothing is known
    /// that was not known before.
    fn lookup_failed(&mut self, name: &str, problem: hermod_proto::LookupProblem) -> Vec<Out> {
        let address = self.contact_address(name);
        tracing::debug!(%address, ?problem, "an account could not be looked up");
        self.refreshing.remove(&address);
        if self.adding.remove(&address) {
            self.say(cannot_add_text(&address, problem));
        }
        self.staff_notes_failed(&address);
        self.ticket_passed.remove(&address);
        let (theirs, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.invites)
            .into_iter()
            .partition(|(_, i)| same_address(&i.from, &address));
        self.invites = rest;
        // A server that could not be reached may be back later: its
        // notes stay in the inbox, and are looked at again after the next
        // login. One this server does not talk to never will be.
        if problem == hermod_proto::LookupProblem::Unreachable {
            return Vec::new();
        }
        theirs
            .into_iter()
            .map(|(id, _)| account(ClientMessage::InboxAck { id }))
            .collect()
    }

    fn directory_entry(
        &mut self,
        name: String,
        identity: Option<IdentityInfo>,
        devices: Vec<DeviceCert>,
        device_list: Option<hermod_proto::SignedDeviceList>,
        profile: Option<Vec<u8>>,
    ) -> Vec<Out> {
        let address = self.contact_address(&name);
        tracing::debug!(%address, devices = devices.len(), "an account's directory entry");
        self.refreshing.remove(&address);
        self.looked_up.insert(address.clone(), Instant::now());
        let listing = Listing {
            name: name.clone(),
            identity: identity.filter(IdentityInfo::verify),
            devices,
            list: None,
        };
        let mut out = Vec::new();
        // Only certificates the account's key signed count, and only for
        // devices on the newest device list that key signed: the server
        // cannot keep a device the account took off.
        let key = listing.identity.as_ref().map(|i| i.identity_key.clone());
        // A member's key first: a list under a new key is judged by it.
        if let Some(key) = &key {
            out.extend(self.check_member_keys(&address, key));
        }
        let signed = device_list.clone();
        let list = self.their_device_list(&address, key.as_deref(), device_list, &mut out);
        let devices = listing
            .devices
            .into_iter()
            .filter(|d| key.as_ref().is_some_and(|k| d.verify(k)) && d.address == address)
            .filter(|d| list.as_ref().is_some_and(|l| l.has(&d.device, &d.key)))
            .collect();
        let list = list.and(signed);
        self.directory.insert(
            address.clone(),
            Listing {
                devices,
                list,
                ..listing
            },
        );
        if let (Some(key), Some(sealed)) = (&key, &profile) {
            self.profile_listed(&address, key, sealed);
        }

        if self.adding.remove(&address) {
            out.extend(self.finish_add(&address));
        }
        out.extend(self.staff_notes_for(&address));
        // Keys first: a contact's changed key is noticed, and held if they
        // were verified, before any invitation from them is looked at.
        if let Some(key) = key {
            out.extend(self.check_keys(&address, key));
        }
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.invites)
            .into_iter()
            .partition(|(_, i)| same_address(&i.from, &address));
        self.invites = rest;
        for (id, invite) in mine {
            out.extend(self.invitation(id, invite));
        }
        // A ticket that held got its request this far, and no further.
        self.ticket_passed.remove(&address);
        out.extend(self.restart_listed(&address));
        out.extend(self.tidy_all());
        out.extend(self.audit_removals());
        out
    }

    /// The devices of this account that are its own: on its signed device
    /// list and certified. Before the list is known, the certified ones.
    fn my_devices(&self) -> HashSet<String> {
        self.devices
            .iter()
            .filter(|d| {
                self.device_list
                    .as_ref()
                    .is_none_or(|l| l.has(&d.device, &d.key))
            })
            .map(|d| d.device.clone())
            .collect()
    }

    /// Checks another account's signed device list as the directory gave
    /// it: signed by their identity key, for their address, and not older
    /// than one seen before, on any of this account's devices, by a
    /// contact or a pinned member ([`pins`]). Gives the list to go by, or
    /// none: then none of their devices counts.
    fn their_device_list(
        &mut self,
        address: &str,
        key: Option<&[u8]>,
        list: Option<hermod_proto::SignedDeviceList>,
        out: &mut Vec<Out>,
    ) -> Option<hermod_proto::DeviceList> {
        let key = key?;
        let list = list?
            .open(key)
            .filter(|l| same_address(&l.address, address))?;
        let seen = self
            .member_list_seen(address, key)
            .max(self.vault.device_lists.get(address).copied().unwrap_or(0));
        if list.version < seen {
            tracing::warn!(%address, version = list.version, seen, "a device list rolled back");
            if self.list_warned.insert(address.to_string()) {
                let who = self.display(address);
                self.say(format!(
                    "The server gave an older list of {who}'s devices than you have seen, perhaps to bring back a device they removed. Nothing goes to {who}'s devices until the newest list comes back."
                ));
            }
            return None;
        }
        // A contact's is remembered for every device of this account, and
        // a pinned member's with their pin.
        out.extend(self.remember_member_list(address, key, list.version));
        if self
            .vault
            .contacts
            .iter()
            .any(|c| self.contact_address(&c.name) == address)
        {
            self.contact_list_seen(address, &list);
        }
        let contact = self
            .vault
            .contacts
            .iter()
            .any(|c| self.contact_address(&c.name) == address);
        if contact && self.vault.device_lists.get(address).copied().unwrap_or(0) < list.version {
            let (address, version) = (address.to_string(), list.version);
            out.extend(self.edit(move |v| {
                let at = v.device_lists.entry(address.clone()).or_default();
                *at = (*at).max(version);
            }));
        }
        Some(list)
    }

    /// The server said what this account's devices are. Its signed device
    /// list is taken if the account's key signed it and it is not older
    /// than one seen; then this device makes sure the list is right.
    fn own_devices(
        &mut self,
        devices: Vec<DeviceCert>,
        list: Option<hermod_proto::SignedDeviceList>,
    ) -> Vec<Out> {
        self.devices = devices;
        let key = self.identity.as_ref().map(|i| i.identity_key.clone());
        let signed = list.clone();
        let list = list
            .zip(key)
            .and_then(|(list, key)| list.open(&key))
            .filter(|l| same_address(&l.address, &self.address));
        let seen = self
            .device_list
            .as_ref()
            .map_or(0, |l| l.version)
            .max(self.own_list_version());
        match list {
            Some(list) if list.version >= seen => {
                let mut out = self.own_list_seen(&list);
                if let Some(signed) = &signed {
                    out.extend(self.made_list(signed));
                }
                self.device_list = Some(list);
                self.own_list = signed;
                out.extend(self.publish_device_list(false));
                return out;
            }
            Some(list) => {
                tracing::warn!(
                    version = list.version,
                    seen,
                    "the server gave an older list of this account's devices"
                );
            }
            None => {}
        }
        self.publish_device_list(false)
    }

    /// The newest version of this account's device list the vault knows.
    fn own_list_version(&self) -> u64 {
        self.vault
            .device_lists
            .get(&self.address)
            .copied()
            .unwrap_or(0)
    }

    /// Signs and sends this account's device list if it is not as it
    /// should be: the devices on the newest list that the server still
    /// has certificates for, and this one. A device another one logged
    /// out for good is not on the server's list any more, so it comes off
    /// here; with `leaving`, this device comes off too. Other devices are
    /// never added: each adds itself, so the server cannot bring one back.
    fn publish_device_list(&mut self, leaving: bool) -> Vec<Out> {
        let (Some(secret), Some(cert)) = (self.keys.secret().cloned(), self.keys.cert()) else {
            return Vec::new();
        };
        // The vault says how new a list must be; our certificate must be
        // with the server before the list names this device.
        if !self.vault_loaded || !self.devices.contains(&cert) {
            return Vec::new();
        }
        let seen = self.own_list_version();
        // A list older than one this account has seen is the server
        // handing an old one back: nothing is taken from it.
        let current = self.device_list.clone().filter(|l| l.version >= seen);
        let mut wanted: Vec<hermod_proto::keys::DeviceEntry> = current
            .iter()
            .flat_map(|l| l.devices.iter().cloned())
            .filter(|d| {
                self.devices
                    .iter()
                    .any(|c| c.device == d.device && c.key == d.key)
            })
            .filter(|d| !(leaving && d.device == cert.device))
            .collect();
        if !leaving && !wanted.iter().any(|d| d.device == cert.device) {
            wanted.push(hermod_proto::keys::DeviceEntry {
                device: cert.device.clone(),
                key: cert.key.clone(),
            });
        }
        let mut out = Vec::new();
        if let Some(current) = &current
            && current.devices == wanted
        {
            // As it should be. Remembered, so it cannot be rolled back.
            if current.version > seen {
                let (address, version) = (self.address.clone(), current.version);
                out.extend(self.edit(move |v| {
                    let at = v.device_lists.entry(address.clone()).or_default();
                    *at = (*at).max(version);
                }));
            }
            return out;
        }
        let version = current.as_ref().map_or(seen, |l| l.version.max(seen)) + 1;
        if self.list_sent == Some(version) && !leaving {
            return out;
        }
        self.list_sent = Some(version);
        tracing::info!(
            version,
            devices = wanted.len(),
            "signing this account's device list"
        );
        let list = secret.sign_device_list(&self.address, version, wanted);
        out.extend(self.made_list(&list));
        out.push(account(ClientMessage::SetDeviceList { list }));
        out
    }

    /// Compares an account's published key with the one trusted for them.
    fn check_keys(&mut self, address: &str, key: Vec<u8>) -> Vec<Out> {
        let Some(c) = self
            .vault
            .contacts
            .iter()
            .find(|c| self.contact_address(&c.name) == address)
            .cloned()
        else {
            return Vec::new();
        };
        let new_key = hermod_proto::to_b64(&key);
        if c.keys().contains(&key) || c.new_key.as_ref() == Some(&new_key) {
            return Vec::new();
        }
        let name = c.name.clone();
        self.keys_changed(&name, c.verified);
        if c.verified {
            self.edit(move |v| {
                if let Some(c) = v.contacts.iter_mut().find(|c| c.name == name) {
                    c.new_key = Some(new_key.clone());
                }
            })
        } else {
            self.edit(move |v| {
                if let Some(c) = v.contacts.iter_mut().find(|c| c.name == name) {
                    c.key = new_key.clone();
                }
            })
        }
    }

    /// Tells the user someone's keys changed.
    fn keys_changed(&mut self, name: &str, verified: bool) {
        self.speaker.tone(Tone::KeysChanged);
        self.say(if verified {
            format!(
                "Warning: {name}'s keys changed since you verified them. Their audio is held until you accept the new keys. Compare safety words with {name} first, in person or by phone."
            )
        } else {
            format!(
                "{name}'s keys changed, perhaps because they set up the app again. Compare safety words with them if you want to be sure."
            )
        });
        self.emit(Event::KeysChanged {
            contact: name.to_string(),
            verified,
            channel: None,
        });
    }

    /// What to save for someone becoming a contact whose published key is
    /// `key`: the key to trust, whether verified, and a new key waiting to
    /// be accepted. Keys trusted for them before, on the list or before
    /// they were taken off it, still count: other keys now are a key
    /// change, held until accepted if they were verified.
    fn trust_for(&mut self, name: &str, key: &str) -> (String, bool, Option<String>) {
        let before = self
            .contact(name)
            .map(|c| (c.key.clone(), c.verified))
            .or_else(|| {
                self.vault
                    .removed
                    .iter()
                    .find(|r| hermod_proto::same_address(&r.name, name.trim()))
                    .map(|r| (r.key.clone(), r.verified))
            });
        // A channel member's pin: kept as a hash, so a change cannot be
        // held, only said.
        let member = self.vault.members.get(&self.contact_address(name)).cloned();
        match (before, member) {
            (None, Some(pin)) => {
                let same =
                    hermod_proto::from_b64(key).is_some_and(|k| pins::key_hash(&k) == pin.key);
                if !same {
                    self.keys_changed(name, false);
                }
                (
                    key.to_string(),
                    same && pin.verified && pin.new_key.is_none(),
                    None,
                )
            }
            (before, _) => self.trust_before(name, key, before),
        }
    }

    /// [`Self::trust_for`] when they were a contact before, or nobody.
    fn trust_before(
        &mut self,
        name: &str,
        key: &str,
        before: Option<(String, bool)>,
    ) -> (String, bool, Option<String>) {
        match before {
            None => (key.to_string(), false, None),
            Some((old, verified)) if old == key => (old, verified, None),
            Some((old, true)) => {
                self.keys_changed(name, true);
                (old, true, Some(key.to_string()))
            }
            Some((_, false)) => {
                self.keys_changed(name, false);
                (key.to_string(), false, None)
            }
        }
    }

    fn add_contact(&mut self, name: &str) -> Vec<Out> {
        let (local, _) = hermod_proto::split_address(name.trim());
        let local = local.trim().to_string();
        if is_echo(&local) {
            if !self.vault.echo_removed {
                self.say(format!("{ECHO} is in your contacts already."));
                return Vec::new();
            }
            self.say(format!(
                "Added {ECHO}, the test contact, back: it plays back what you say."
            ));
            let out = self.edit(|v| v.echo_removed = false);
            self.lists_changed();
            return out;
        }
        if local.is_empty() {
            return Vec::new();
        }
        let address = self.contact_address(name.trim());
        if let Some(domain) = self.elsewhere(&address)
            && hermod_proto::federation::federation_domain(&domain).is_err()
        {
            self.say(format!("{domain} is not a server's domain."));
            return Vec::new();
        }
        if address == self.address {
            self.say("That is you.");
            return Vec::new();
        }
        if let Some(c) = self.contact(&address)
            && c.added
            && !c.ended
        {
            let name = self.person_name(&c.name);
            self.say(format!("{name} is already in your contacts."));
            return Vec::new();
        }
        let out = self.lookup(&address, true);
        self.adding.insert(address);
        out.into_iter().collect()
    }

    /// The directory answered about someone being added.
    fn finish_add(&mut self, address: &str) -> Vec<Out> {
        let Some(listing) = self.directory.get(address) else {
            return Vec::new();
        };
        let name = listing.name.clone();
        let Some(identity) = listing.identity.clone() else {
            // On another server, the whole address says where there is
            // none.
            self.say(format!(
                "There is no account called {}.",
                match self.elsewhere(address) {
                    Some(_) => address,
                    None => hermod_proto::split_address(address).0,
                }
            ));
            return Vec::new();
        };
        let key = hermod_proto::to_b64(&identity.identity_key);
        // They added us first: join the room they made. With new keys
        // waiting to be accepted, they stay out of it until then.
        if let Some(c) = self.contact(&name).cloned()
            && !c.added
            && !c.ended
            && (c.keys().contains(&identity.identity_key) || c.new_key.as_ref() == Some(&key))
        {
            let shown = self.person_name(address);
            self.say(format!("Added {shown}. Waiting for contact confirmation."));
            return self.edit(move |v| {
                if let Some(c) = v
                    .contacts
                    .iter_mut()
                    .find(|c| hermod_proto::same_address(&c.name, &name))
                {
                    c.added = true;
                }
            });
        }
        self.resolve_contact(address)
    }

    fn invite_contact(
        &mut self,
        address: &str,
        inviter: hermod_proto::binding::Account,
        recipient: hermod_proto::binding::Account,
    ) -> Vec<Out> {
        let Some(listing) = self.directory.get(address) else {
            return Vec::new();
        };
        let name = listing.name.clone();
        let Some(identity) = listing
            .identity
            .clone()
            .filter(|i| i.identity_key.as_slice() == recipient.identity)
        else {
            return Vec::new();
        };
        let key = hermod_proto::to_b64(&identity.identity_key);
        let Some(secret) = self.keys.secret() else {
            return Vec::new();
        };
        // Whoever adds first hosts the conversation: this account's
        // server.
        let room_key = RoomKey::random();
        // From a contact link: its ticket goes in the sealed request.
        let ticket = self.contact_link_tickets.remove(address);
        let pair = hermod_proto::contact::Pair {
            channel: hermod_proto::binding::Channel {
                host: self.domain.clone(),
                creation: hermod_proto::binding::Id::fresh(),
                origin_hash: hermod_proto::moderation::first_link(&room_key.id()),
            },
            room: room_key.id(),
            generation: 1,
            inviter,
            recipient,
        };
        let Some(offer) = secret.offer_contact(&pair) else {
            self.say("Could not verify the two accounts. No invitation was sent.");
            return Vec::new();
        };
        let invite = match secret.contact_invite(
            &offer,
            &identity,
            &room_key,
            self.vault.profile.share.as_ref(),
            ticket.as_ref(),
        ) {
            Ok(sealed) => sealed,
            Err(e) => {
                self.say(format!("Could not invite {name}: {e}."));
                return Vec::new();
            }
        };
        let shown = self.person_name(address);
        self.say(format!(
            "Added {shown}. You can talk once they accept your contact request."
        ));
        let (key, verified, new_key) = self.trust_for(&name, &key);
        let member = self.contact_address(&name);
        let saved = SavedContact {
            ended: false,
            offer: Some(offer),
            name: name.clone(),
            key,
            verified,
            new_key,
            room: hermod_proto::to_b64(&room_key.to_bytes()),
            added: true,
            since: unix_now(),
            hub: None,
        };
        let mut out = vec![room(RoomRequest::Deliver {
            to: address.to_string(),
            data: invite,
        })];
        out.extend(self.edit(move |v| {
            v.contacts
                .retain(|c| !hermod_proto::same_address(&c.name, &saved.name));
            v.forget_removed(&saved.name);
            v.members.remove(&member);
            v.contacts.push(saved.clone());
        }));
        out
    }

    /// Opens the notes in the inbox, once there is somewhere to check them.
    fn process_inbox(&mut self) -> Vec<Out> {
        if self.challenge.is_none() || !self.vault_loaded {
            return Vec::new();
        }
        let Some(secret) = self.keys.secret().cloned() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in std::mem::take(&mut self.inbox) {
            match secret.open_invite(&self.address, &item.data) {
                // One being looked into already: the server sends the
                // inbox again after each login.
                Ok(_)
                    if self
                        .invites
                        .iter()
                        .chain(&self.ticket_waits)
                        .any(|(id, _)| *id == item.id) => {}
                Ok(invite) if self.sift_invite(&invite) == Sift::Lookup => {
                    out.extend(self.lookup(&invite.from, true));
                    self.invites.push((item.id, invite));
                }
                // Only a contact link's ticket could get this one taken.
                // The account's own server is asked about the ticket
                // before the sender's server is asked about the sender:
                // a made-up ticket then tells the sender's server
                // nothing about this account.
                Ok(invite) if self.sift_invite(&invite) == Sift::Ticket => {
                    let address = self.contact_address(&invite.from);
                    match self.ask_contact_ticket(item.id, &address, &invite) {
                        Some(ask) => out.extend(ask),
                        None => out.push(account(ClientMessage::InboxAck { id: item.id })),
                    }
                }
                // Not an invitation: a report to a channel's staff,
                // or nothing this device keeps.
                _ => match secret.open_channel_report(&item.data) {
                    Some(report) => out.extend(self.channel_report_arrived(item.id, report)),
                    None => {
                        // Or the answer to a request to join a channel.
                        if let Some(note) = secret.open_join_declined(&item.data) {
                            out.extend(self.join_declined(&note));
                        }
                        out.push(account(ClientMessage::InboxAck { id: item.id }));
                    }
                },
            }
        }
        out
    }

    /// What to do with a note that opens as an invitation, by what is
    /// known before its sender is looked up.
    fn sift_invite(&self, invite: &Invite) -> Sift {
        if hermod_proto::split_address(&invite.from).1.is_none() || self.is_blocked(&invite.from) {
            return Sift::Drop;
        }
        sift(
            self.vault.invites_from,
            self.elsewhere(&invite.from).is_none(),
            self.contact(&invite.from).is_some_and(|c| c.added),
            invite.channel.is_none() && invite.ticket.is_some(),
            // An invitation to a channel this account asked to join
            // is taken from whoever on its staff sends it: one that
            // carries the token of this account's request.
            invite
                .channel
                .as_ref()
                .is_some_and(|c| self.asked_of(c, &invite.hub, invite.request.as_ref())),
        )
    }

    /// An invitation whose sender the directory has answered about.
    fn invitation(&mut self, item: i64, invite: Invite) -> Vec<Out> {
        let mut out = vec![account(ClientMessage::InboxAck { id: item })];
        // The inbox keeps notes for 30 days; anything older is a replay.
        if invite.time.saturating_add(INVITE_DAYS * 86_400) < unix_now() {
            tracing::warn!("an invitation too old to be real");
            return out;
        }
        let address = self.contact_address(&invite.from);
        let Some(listing) = self.directory.get(&address) else {
            return out;
        };
        let name = listing.name.clone();
        if listing.identity.as_ref().map(|i| &i.identity_key) != Some(&invite.identity.identity_key)
        {
            self.say(format!(
                "An invite from {name} did not match their published keys, so it was ignored."
            ));
            return out;
        }
        // Their profile key: it opens only a profile their identity key
        // signed, so taking it from the invitation is safe.
        if let Some(share) = invite.profile.clone() {
            out.extend(self.profile_shared(&address, share));
        }
        if invite.channel.is_some() {
            out.extend(self.channel_invitation(&name, &invite));
            return out;
        }
        let Some(bytes) = invite.room_key() else {
            return out;
        };
        // Profile refreshes can use the existing room without
        // proposing another contact. Only a full signed invitation
        // can create or replace one.
        let Some(offer) = invite.contact.clone() else {
            return out;
        };
        let theirs = RoomKey::from_bytes(bytes);
        let room_b64 = hermod_proto::to_b64(&bytes);
        let key = hermod_proto::to_b64(&invite.identity.identity_key);
        // Where the room is, if not on this account's own server: on
        // theirs, as they added first.
        let hub = self.elsewhere(&format!("@{}", invite.hub));
        let known = self.contact(&name).cloned();
        // A contact request from someone whose requests are not taken is
        // dropped, and they are not told.
        if !known.as_ref().is_some_and(|c| c.added)
            && !self.takes_from(&address, false)
            && !(self.ticket_passed.contains(&address) && !self.is_blocked(&address))
        {
            // One that came with a contact link's ticket waits for the
            // account's server to say whether the ticket holds. It is
            // not taken out of the inbox until then.
            if let Some(ask) = self.ask_contact_ticket(item, &address, &invite) {
                return ask;
            }
            tracing::debug!("a contact request this account does not take");
            return out;
        }
        // Replacing either key ends consent. Even a trusted contact
        // must explicitly accept a fresh offer. A replay of the old
        // invitation cannot clear the closure.
        if known
            .as_ref()
            .is_some_and(|c| c.ended && (c.room == room_b64 || invite.time < c.since))
        {
            return out;
        }
        match known.filter(|c| !c.ended) {
            None => {
                self.speaker.tone(Tone::ContactRequest);
                {
                    let shown = self.person_name(&address);
                    self.say(contact_request_text(&shown));
                    self.notify("Contact request", &format!("{shown} wants to add you."));
                }
                // Someone removed before, back with other keys: the server
                // alone may be behind it.
                let (key, verified, new_key) = self.trust_for(&name, &key);
                let member = self.contact_address(&name);
                let saved = SavedContact {
                    ended: false,
                    offer: Some(offer),
                    name: name.clone(),
                    key,
                    verified,
                    new_key,
                    room: room_b64,
                    added: false,
                    since: invite.time,
                    hub,
                };
                out.extend(self.edit(move |v| {
                    v.contacts
                        .retain(|c| !c.ended || !hermod_proto::same_address(&c.name, &saved.name));
                    if !v
                        .contacts
                        .iter()
                        .any(|c| hermod_proto::same_address(&c.name, &saved.name))
                    {
                        v.forget_removed(&saved.name);
                        v.members.remove(&member);
                        v.contacts.push(saved.clone());
                    }
                }));
            }
            Some(c) if c.room == room_b64 => {}
            Some(c) if invite.time <= c.since => {
                tracing::warn!("an invitation from {name} older than the room we share");
            }
            // An existing contact moves rooms only on the word of the key
            // already trusted for them: the directory alone could be lying.
            Some(c) if c.key != key => {
                tracing::warn!("an invitation signed with a key not trusted for {name}");
                self.say(format!(
                    "An invite from {name} was signed with keys you have not accepted for them, so it was ignored."
                ));
            }
            Some(c) => {
                let mine = c.room_key().map(|k| k.id());
                // Both added each other at once: the room with the smaller
                // id wins, on both sides.
                if c.added && mine.as_ref().is_some_and(|m| *m < theirs.id()) {
                    return out;
                }
                if c.added
                    && let Some(mine) = mine
                {
                    out.push(room(RoomRequest::Close { room: mine }));
                } else {
                    self.speaker.tone(Tone::ContactRequest);
                    {
                        let shown = self.person_name(&address);
                        self.say(contact_request_text(&shown));
                        self.notify("Contact request", &format!("{shown} wants to add you."));
                    }
                }
                out.extend(self.edit(move |v| {
                    if let Some(c) = v
                        .contacts
                        .iter_mut()
                        .find(|c| hermod_proto::same_address(&c.name, &name))
                    {
                        c.ended = false;
                        c.offer = Some(offer.clone());
                        c.room = room_b64.clone();
                        c.since = invite.time;
                        c.hub = hub.clone();
                    }
                }));
            }
        }
        out
    }

    // --- talk ---------------------------------------------------------------

    /// Seals a frame from the encoder for where our turn goes. `None`
    /// drops it: audio never leaves unencrypted.
    fn audio(&mut self, payload: Vec<u8>) -> Option<Out> {
        let sealed = match &self.talk_to {
            Some(Source::Echo) => self.echo.encrypt(&self.turn, &payload),
            // Someone who should not be there turned up mid-turn: nothing
            // more goes out until they are taken out.
            Some(Source::Room(id)) if !self.room_clean(id) => return None,
            Some(Source::Room(id)) => {
                if self.own_frames.len() < messages::MAX_RECORDED {
                    let kept = self.own_codec.kept_packet(&payload).to_vec();
                    self.own_frames.push((u64::from(self.seq), kept));
                }
                self.keys.encrypt_audio(id, &self.turn, &payload)
            }
            None => return None,
        };
        let stream = self.my_stream?;
        let seq = self.seq;
        let frame = AudioUp {
            stream,
            seq,
            payload: sealed.ok()?,
        }
        .encode();
        self.seq += 1;
        Some(Out::Audio {
            stream,
            seq,
            frame: Frame::Binary(frame),
        })
    }

    fn turn_end(&self) -> Option<Out> {
        Some(Out::Release {
            stream: self.my_stream?,
            echo: matches!(self.talk_to, Some(Source::Echo)),
        })
    }

    fn interrupt_floor(&self) -> Option<Out> {
        let source = self.talk_to.as_ref()?;
        let press = self.press;
        Some(match self.my_stream {
            Some(stream) => Out::Account(end_frame(
                matches!(source, Source::Echo),
                stream,
                hermod_proto::voice::TalkTail::Cut,
            )),
            None => match source {
                Source::Echo => account(ClientMessage::EchoCancel { press }),
                Source::Room(_) => room(RoomRequest::TalkCancel { press }),
            },
        })
    }
    fn return_grant(source: &Source, stream: u32) -> Out {
        Out::Account(end_frame(
            matches!(source, Source::Echo),
            stream,
            hermod_proto::voice::TalkTail::Empty,
        ))
    }

    /// Our turn is over: nothing of it is left but what the history keeps.
    fn turn_over(&mut self) {
        self.mic.prepare(false);
        let _turn = self.turn_span.clone().entered();
        let frames = std::mem::take(&mut self.own_frames);
        if let Some(Source::Room(id)) = self.talk_to.clone() {
            let address = self.address.clone();
            let turn = self.turn;
            let millis = u32::try_from(self.own_started.elapsed().as_millis()).unwrap_or(u32::MAX);
            let codec = self.own_codec.kept();
            self.keep_turn(&id, &address, (&turn, codec), self.own_at, millis, frames);
        }
        self.warn_at = None;
        self.talk = Talk::Idle;
        self.link_judge = true;
        self.speaker.duck(None);
        if std::mem::take(&mut self.hushed) {
            self.speaker.hush(false);
        }
        self.floor_epoch = None;
        self.talk_to = None;
        if self.reopen_due {
            self.device_gone();
        }
        // The hold time starts again where this device just talked.
        if let Some(to) = self.talk_target.take() {
            self.talked_to(&to);
        }
        self.talk_scripted = false;
        self.my_stream = None;
        self.capture = 0;
    }

    /// Says whether our turn is on, where, and who asked for it.
    fn emit_talking(&mut self, on: bool) {
        self.emit(Event::Talking {
            on,
            to: self.talk_target.clone(),
            scripted: self.talk_scripted,
        });
    }

    /// Waiting for the server to give us the floor.
    fn awaiting_floor(&self) -> bool {
        matches!(self.talk, Talk::Requesting | Talk::Canceled)
    }

    /// A room is gone from this device: our turn there ends, and so do
    /// turns we were hearing there.
    fn room_gone(&mut self, id: &str) {
        self.controls.forget_room(id);
        if let Some((_, stream, _)) = self.early_starts.remove(id) {
            self.forget_audio(stream);
        }
        self.talks_in.remove(id);
        if self.welcome_waiting.remove(id).is_some() {
            self.say("The channel closed before the welcome message was confirmed.");
        }
        self.incoming_text.forget(id);
        self.wait_announced.remove(id);
        self.cancel_press_in(id);
        if self.talk_to == Some(Source::Room(id.to_string())) && self.talk != Talk::Idle {
            self.cut_off(Some("you are no longer in that conversation".into()));
        }
        let streams: Vec<u32> = self
            .streams
            .iter()
            .filter(|(_, i)| i.source == Source::Room(id.to_string()))
            .map(|(s, _)| *s)
            .collect();
        for stream in streams {
            self.forget_audio(stream);
            if let Some(incoming) = self.streams.remove(&stream)
                && !incoming.ignored
            {
                tracing::debug!(
                    stream,
                    frames = incoming.frames,
                    "talking ended with its room"
                );
                self.speaker.voice_cut(stream);
            }
        }
        self.voices_cut();
    }

    /// Now, for audio that waits ([`Came`]).
    fn came(&self) -> Came {
        Came {
            at: Instant::now(),
            busy: self.busy,
        }
    }

    /// Opens an incoming frame and plays it.
    fn audio_in(&mut self, bytes: &[u8]) {
        let Ok(frame) = AudioDown::decode(bytes) else {
            return;
        };
        let Some(incoming) = self.streams.get_mut(&frame.stream) else {
            if self.closed_streams.contains(&frame.stream) {
                return;
            }
            // Over QUIC a turn's first frames can beat the message that
            // starts it: keep them a moment.
            let (now, busy) = (Instant::now(), self.busy);
            self.early.retain(|f| f.fresh(now, busy));
            if self.early.len() < MAX_EARLY {
                let ahead = self
                    .early_starts
                    .values()
                    .any(|(_, s, _)| *s == frame.stream);
                self.early.push(EarlyFrame {
                    stream: frame.stream,
                    came: self.came(),
                    bytes: bytes.to_vec(),
                    ahead,
                });
            }
            return;
        };
        // A ready datagram can win the select against a ready timer.
        if incoming.tail.expired(tokio::time::Instant::now()) {
            self.incoming_end(frame.stream, None);
            return;
        }
        if incoming.held || incoming.ignored {
            // Dropped unopened, so nothing says whose it is.
            incoming.heard = tokio::time::Instant::now();
            return;
        }
        let opened = match &incoming.source {
            // Only this device can seal Echo's frames: their numbers can
            // stand.
            Source::Echo => self
                .echo
                .decrypt(&incoming.turn, &frame.payload)
                .map(|voice| (voice, frame.seq)),
            // Only the talker the turn's note named is played: another
            // member cannot slip their audio into someone else's turn.
            // Nor does such a frame count as heard, under whose key it
            // was sealed.
            Source::Room(id) => {
                match self
                    .keys
                    .decrypt_audio(id, &incoming.turn, &frame.payload, |o| {
                        o.sender.as_ref().is_some_and(|m| {
                            incoming
                                .talker
                                .as_ref()
                                .is_some_and(|(a, d)| *a == m.address && *d == m.device)
                        })
                    }) {
                    Ok(o) => {
                        // In order by the sealed counter, which the server
                        // cannot change.
                        let base = *incoming.base.get_or_insert(o.counter);
                        let Some(seq) = o
                            .counter
                            .checked_sub(base)
                            .and_then(|d| u32::try_from(d).ok())
                        else {
                            return;
                        };
                        Ok((o.payload, seq))
                    }
                    Err(hermod_e2ee::OpenError::NotTheirs) => {
                        tracing::debug!(stream = frame.stream, "a frame from someone not talking");
                        return;
                    }
                    // Late or repeated: datagrams can come out of order.
                    Err(hermod_e2ee::OpenError::Replayed | hermod_e2ee::OpenError::Own) => {
                        return;
                    }
                    // Sealed in the epoch after this device's: kept until
                    // it takes in the change.
                    Err(hermod_e2ee::OpenError::Failed(_))
                        if incoming.ahead.len() < MAX_EARLY
                            && self.keys.audio_ahead(id, &frame.payload) =>
                    {
                        let came = Came {
                            at: Instant::now(),
                            busy: self.busy,
                        };
                        incoming.ahead.push((came, bytes.to_vec()));
                        return;
                    }
                    Err(hermod_e2ee::OpenError::Failed(e)) => Err(e),
                }
            }
        };
        let stream = frame.stream;
        match opened {
            Ok((voice, seq)) => {
                incoming.frames += 1;
                incoming.heard = tokio::time::Instant::now();
                if incoming.source != Source::Echo
                    && incoming.recorded.len() < messages::MAX_RECORDED
                {
                    let kept = incoming.codec.kept_packet(&voice).to_vec();
                    incoming.recorded.push((u64::from(seq), kept));
                }
                self.speaker.voice_frame(stream, seq, &voice);
                if incoming.tail.opened(frame.seq) {
                    self.incoming_end(stream, None);
                }
            }
            Err(e) if !incoming.warned => {
                tracing::warn!(stream, "a frame would not open: {e:#}");
                incoming.failed += 1;
                incoming.warned = true;
                let from = incoming.from.clone();
                self.say(format!("Could not decrypt {from}'s audio."));
            }
            Err(_) => incoming.failed += 1,
        }
    }

    /// Says when this device's clock and the server's differ by enough
    /// that others may not believe what it sends, or it them: signed notes
    /// count only within [`NOTE_FRESH_SECONDS`] of the clock that opens
    /// them. The server's time is only compared, never used.
    fn compare_clocks(&mut self, server_now: i64) {
        let off = (unix_now() as i64).saturating_sub(server_now);
        if off.unsigned_abs() <= CLOCK_SAY_SECONDS {
            return;
        }
        let way = if off > 0 { "ahead of" } else { "behind" };
        tracing::warn!(seconds = off, "this clock and the server's differ");
        self.emit(Event::Warning(format!(
            "This device's clock is {} {way} the server's. Set the right time: while clocks differ by over five minutes, others may not hear you, nor you them.",
            gap_words(off.unsigned_abs())
        )));
    }

    /// Something `address` signed was not believed for its time: says so,
    /// once in a while, instead of it being missed unsaid.
    fn note_off_clock(&mut self, address: &str, off: i64) {
        let now = Instant::now();
        if self
            .clock_told
            .get(address)
            .is_some_and(|t| now.duration_since(*t) < CLOCK_TOLD_EVERY)
        {
            return;
        }
        self.clock_told.insert(address.to_string(), now);
        let way = if off > 0 { "ahead of" } else { "behind" };
        let who = self.display(address);
        self.say(format!(
            "Something {who} sent was not played or shown: it was signed {} {way} this device's clock. One of your clocks is wrong, or it was sent again by someone else.",
            gap_words(off.unsigned_abs())
        ));
    }

    /// Turns hands-free on or off, and keeps it for next time.
    fn set_vox(&mut self, on: bool) {
        if !on && self.vox_turn {
            self.release();
        }
        set_vox(on, &mut |e| self.emit(e));
        self.say(vox_words(on));
    }

    /// With VOX on, you started speaking (a turn starts, as the talk key's
    /// would) or stopped (the turn VOX started ends). It starts none while
    /// a turn is on, or another's voice plays: the floor is theirs, and
    /// their voice from the speakers must not start one.
    fn voice_heard(&mut self, speaking: bool) -> Vec<Out> {
        if !speaking {
            if self.vox_turn {
                self.release();
            }
            return Vec::new();
        }
        if !crate::audio_settings::get().vox
            || !matches!(self.talk, Talk::Idle)
            || !self.streams.is_empty()
        {
            return Vec::new();
        }
        self.vox_asking = true;
        let out = self.talk(false);
        self.vox_asking = false;
        self.vox_turn = !matches!(self.talk, Talk::Idle);
        out
    }

    /// Deafens or undeafens this computer, and keeps it for next time.
    fn set_deafened(&mut self, on: bool) {
        self.deafened = on;
        if on {
            // Voices playing now stop too, not only the next turns.
            self.cut_streams(|_| true);
            // So does a run of contacts' missed voice messages that
            // started by itself: what it did not play to the end stays
            // missed, for when this device hears again.
            self.end_auto_play();
        }
        if let Err(e) = crate::audio_settings::update(|s| s.deafened = on) {
            tracing::warn!("keeping deafened: {e:#}");
        }
        self.emit(Event::Deafened(on));
        self.speaker
            .tone(if on { Tone::Deafened } else { Tone::Undeafened });
        self.say(if on {
            "Deafened: you hear no one until you turn it off. Who is talking is still announced."
        } else {
            "Not deafened: you hear everyone again."
        });
    }

    /// A microphone or speakers in use went away: what is chosen is
    /// opened again, or the system's default, now or once the turn on is
    /// over.
    fn device_gone(&mut self) {
        if self.talk != Talk::Idle {
            self.reopen_due = true;
            return;
        }
        self.reopen_due = false;
        let devices = self.reopen_devices();
        self.say(format!("A sound device went away. {devices}"));
    }

    fn reopen_devices(&mut self) -> String {
        let mic = match self.mic.reopen() {
            Ok(name) => format!("Microphone: {name}."),
            Err(e) => format!("No microphone, so you can listen but not talk: {e}."),
        };
        let speakers = match self.speaker.reopen() {
            Ok(name) => format!("Speakers: {name}."),
            Err(e) => format!("No speakers: {e}."),
        };
        self.speaker.set_echo_reference(self.mic.echo_reference());
        format!("{mic} {speakers}")
    }

    /// Opens the microphone and speakers chosen, for every Hermod app
    /// on this computer, and says which are in use.
    fn use_devices(&mut self, microphone: Option<String>, speakers: Option<String>) {
        if self.talk != Talk::Idle {
            self.say("Stop talking first, then choose the microphone and speakers again.");
            return;
        }
        if let Err(e) = crate::audio_settings::update(|s| {
            s.microphone = microphone.filter(|m| !m.is_empty());
            s.speakers = speakers.filter(|m| !m.is_empty());
        }) {
            tracing::warn!("keeping the audio devices: {e:#}");
        }
        let devices = self.reopen_devices();
        self.say(devices);
    }

    fn emit_talk_targets(&mut self) {
        self.emit(Event::TalkTargets {
            mode: self.talk_mode,
            selected: self.selected.clone(),
            last_heard: self.last_heard.clone(),
            held: self.held_target(),
        });
    }

    /// Talks where the [`TalkMode`] says.
    fn talk(&mut self, scripted: bool) -> Vec<Out> {
        // A channel held after a voice, as the account scans or talks
        // back, comes first.
        let to = self.held_target().or_else(|| match self.talk_mode {
            TalkMode::LastHeard => self.last_heard.clone().or_else(|| self.selected.clone()),
            TalkMode::Selected => self.selected.clone(),
        });
        match to {
            Some(to) => self.talk_start(to, scripted),
            None => {
                self.speaker.tone(Tone::Busy);
                self.say(NOTHING_SELECTED);
                Vec::new()
            }
        }
    }

    /// Talks to the conversation last heard from.
    fn talk_reply(&mut self, scripted: bool) -> Vec<Out> {
        match self.last_heard.clone() {
            Some(to) => self.talk_start(to, scripted),
            None => {
                self.speaker.tone(Tone::Busy);
                self.say(NO_ONE_HEARD);
                Vec::new()
            }
        }
    }

    /// Stops the turn on, or starts one as [`Command::Talk`] does.
    fn talk_toggle(&mut self, scripted: bool) -> Vec<Out> {
        if self.removal_press.is_some() || self.check_press.is_some() {
            self.cancel_press();
            return Vec::new();
        }
        if matches!(self.talk, Talk::Requesting | Talk::Talking) {
            self.release();
            Vec::new()
        } else {
            self.talk(scripted)
        }
    }

    /// Asks for the floor in `to`; `scripted` when a program connected
    /// through the control socket asked.
    fn talk_start(&mut self, to: Target, scripted: bool) -> Vec<Out> {
        // A repeat cannot cancel a held membership check or grant itself
        // the floor. Keep the original target, press id and deadline.
        if self.talk == Talk::Requesting
            || self.removal_press.is_some()
            || self.check_press.is_some()
        {
            if !self.slow_floor_said {
                self.slow_floor_said = true;
                self.say("Still waiting to talk.");
            }
            return Vec::new();
        }
        self.slow_floor_said = false;
        // Voice activity marks its own turn after the request.
        self.vox_turn = false;
        // Talking ends a run of contacts' missed voice messages that
        // started by itself: what it did not play to the end stays
        // missed.
        self.end_auto_play();
        // Not talking after all: says so, for the press that asked.
        let refuse = |s: &mut Self, why: String| {
            s.mic.prepare(false);
            s.speaker.tone(Tone::Busy);
            s.emit(Event::Talking {
                on: false,
                to: Some(to.clone()),
                scripted,
            });
            s.say(why);
            Vec::new()
        };
        if self.talk == Talk::Talking {
            // The turn on now stays on, and the microphone with it: says
            // so, rather than that talking stopped, so it can be stopped.
            self.speaker.tone(Tone::Busy);
            self.emit_talking(true);
            let name = self
                .talk_target
                .as_ref()
                .map_or("a conversation", target_name)
                .to_string();
            self.say(format!("Already talking to {name}. Stop first."));
            return Vec::new();
        }
        if self.talk != Talk::Idle {
            // The last turn is still being sent.
            return refuse(
                self,
                "Still sending what you just said. Press again.".into(),
            );
        }
        // A new id for every turn: its audio opens only with it.
        let turn = new_turn();
        let quality = self.turn_quality(&to);
        let Some(press) = self.press.checked_add(1) else {
            return refuse(self, "Please reconnect before talking again.".into());
        };
        let (source, request) = match &to {
            Target::Contact(c) if is_echo(c) && self.vault.echo_removed => {
                return refuse(self, ECHO_REMOVED.into());
            }
            Target::Contact(c) if is_echo(c) => {
                self.echo_turn = turn;
                self.echo_pending = false;
                (Source::Echo, account(ClientMessage::EchoStart { press }))
            }
            _ => {
                let name = target_name(&to).to_string();
                let Some(id) = self.room_of(&to) else {
                    return refuse(self, format!("{name} is not in your lists."));
                };
                // A channel the account disconnected is not open.
                if let Target::Channel(channel) = &to
                    && self.disconnected(channel)
                {
                    return refuse(self, Self::closed_words(channel));
                }
                // A Listener does not talk: said here, without asking
                // the server, which would refuse too.
                if self.listens_only(&id) {
                    let shown = self.said_name(&to);
                    return refuse(self, listener_words(&shown));
                }
                if let Target::Contact(_) = &to
                    && let Some(c) = self.contact(&name).cloned()
                {
                    if !self.mutual(&c) {
                        return refuse(
                            self,
                            format!("{name} has not accepted your contact request yet."),
                        );
                    }
                    if c.new_key.is_some() {
                        return refuse(
                            self,
                            format!(
                                "{name}'s keys changed since you verified them. Verify or accept the new keys before talking."
                            ),
                        );
                    }
                }
                if let Some(why) = self.unreachable_why(&id) {
                    let name = self.said_name(&to);
                    return refuse(self, format!("Cannot talk in {name}: {why}."));
                }
                if let Some(why) = self.split_why(&id) {
                    let name = self.said_name(&to);
                    return refuse(self, format!("Cannot talk in {name}: {why}."));
                }
                if let Some(held) = self.held_in(&id) {
                    let who = self.display(&held);
                    return refuse(
                        self,
                        format!(
                            "{who}'s keys changed since you verified them. Verify or accept the new keys before talking in {name}."
                        ),
                    );
                }
                if let Some(out) = self.volunteer(&id, &to, scripted) {
                    return out;
                }
                if !self.keys.is_ready(&id) && self.wait_announced.contains(&id) {
                    self.emit(Event::Talking {
                        on: false,
                        to: Some(to.clone()),
                        scripted,
                    });
                    return Vec::new();
                }
                if !self.keys.is_ready(&id) {
                    if let Some(out) = self.wait_for_check(&id, &to, scripted) {
                        return out;
                    }
                    return refuse(
                        self,
                        format!(
                            "Encryption for {name} is still being set up. Try again in a moment."
                        ),
                    );
                }
                if !self.room_clean(&id) {
                    if let Some(out) = self.wait_for_check(&id, &to, scripted) {
                        return out;
                    }
                    return refuse(
                        self,
                        format!(
                            "Checking who is in {name}, or taking out someone who should not be there. Try again in a moment."
                        ),
                    );
                }

                let changed = self.changed_since_spoke(&id, !self.vox_asking);
                if !changed.is_empty() {
                    let names = |list: &[String]| -> Vec<String> {
                        list.iter()
                            .map(|a| format!("{} ({a})", self.display(a)))
                            .collect()
                    };
                    let mut said = Vec::new();
                    let keys = names(&changed);
                    if !keys.is_empty() {
                        said.push(format!(
                            "The keys of {} changed since you last spoke there.",
                            keys.join(", ")
                        ));
                    }
                    let text = format!(
                        "Before you talk in {name}: {} They will hear what you say. {}",
                        said.join(" "),
                        if self.vox_asking {
                            "Voice activity does not start past this warning: press the push-to-talk key to talk anyway."
                        } else {
                            "Press talk again to talk anyway."
                        }
                    );
                    self.speaker.tone(Tone::Busy);
                    self.emit(Event::Talking {
                        on: false,
                        to: Some(to.clone()),
                        scripted,
                    });
                    self.emit(Event::Warning(text));
                    return Vec::new();
                }
                let note = Note::Talk {
                    turn: hermod_proto::to_b64(&turn),
                    codec: crate::audio::codec_of(quality),
                };
                let Some(note) = self.seal(&id, &note) else {
                    return refuse(self, format!("Encryption for {name} is not ready."));
                };
                self.count_sent(&id);
                (
                    Source::Room(id.clone()),
                    room(RoomRequest::TalkStart {
                        press,
                        admin: self.takeover(&id),
                        owner: Some(self.owner(&id, &hermod_proto::to_b64(&turn))),
                        room: id,
                        note,
                        quality,
                    }),
                )
            }
        };
        self.turn_span = self.new_turn_span(self.talk_to.clone().as_ref());
        let _turn = self.turn_span.clone().entered();
        tracing::debug!(to = target_name(&to), "asking for the floor");
        self.own_frames.clear();
        self.own_at = unix_now();
        self.own_started = Instant::now();
        self.talk_to = Some(source);
        self.turn = turn;
        self.own_codec = crate::audio::codec_of(quality);
        self.own_quality = quality;
        self.floor_epoch = match self.talk_to.as_ref() {
            Some(Source::Room(id)) => self.keys.group_epoch(id),
            _ => None,
        };
        self.press = press;
        self.mic.prepare(true);
        self.talk = Talk::Requesting;
        self.asked_at = Some(tokio::time::Instant::now());
        self.slow_floor_said = false;
        self.seq = 0;
        self.talk_target = Some(to);
        self.talk_scripted = scripted;
        vec![request]
    }

    /// The step of the ladder the connection has brought our turns to:
    /// the quality and the packets for the next turn, before a
    /// channel's and a server's limits. A choice changed in the
    /// settings since starts from the top.
    fn auto_step(&self) -> (crate::audio::Quality, crate::audio::PacketLength) {
        let settings = crate::audio_settings::get();
        let steps = crate::adapt::ladder(settings.quality, settings.packet_ms);
        let level = if self.adapt_for == (settings.quality, settings.packet_ms) {
            self.adapt.level()
        } else {
            0
        };
        steps[level.min(steps.len() - 1)]
    }

    /// How a second of our turn went out, or its last part
    /// ([`crate::adapt`]). On a connection that did not keep up, the
    /// choice the settings leave to the app goes a step down: longer
    /// packets, then lower qualities. After enough seconds that went
    /// well, a step back up. A changed quality counts from the next
    /// turn, and is said once this one is over
    /// ([`Session::say_auto_quality`]). Changed packets count at once,
    /// from the next packet of a turn that is on.
    fn connection_measured(&mut self, window: &crate::adapt::Window) {
        self.follow_loss(window);
        let settings = crate::audio_settings::get();
        let choice = (settings.quality, settings.packet_ms);
        if self.adapt_for != choice {
            self.adapt = crate::adapt::Adapt::default();
            self.adapt_for = choice;
        }
        let steps = crate::adapt::ladder(choice.0, choice.1);
        let Some(moved) = self.adapt.window(window, steps.len()) else {
            return;
        };
        let after = self.auto_step();
        tracing::info!(
            ?moved,
            quality = after.0.name(),
            packet_ms = after.0.packet_ms(after.1),
            "the connection changed how voice is sent"
        );
        // A turn that is on keeps its quality and codec. Its packets
        // follow: Opus takes any length from one packet to the next.
        if matches!(self.talk, Talk::Talking)
            && self.own_codec == crate::audio::Codec::Opus
            && let Some(to) = self.talk_target.clone()
        {
            let length = self.turn_packets(&to);
            let ms = self.own_quality.packet_ms(length);
            if ms != self.own_packet_ms {
                self.own_packet_ms = ms;
                self.mic.packet_length(length);
            }
        }
    }

    /// Opus's copy of the packet before follows the loss measured, as
    /// WebRTC's does: on a clean connection less of the bitrate goes to
    /// the copy and more to the voice, and on a poor one the copy grows.
    /// Whatever the quality setting, fixed or automatic. Only QUIC's
    /// counts tell loss; over the WebSocket nothing changes.
    fn follow_loss(&mut self, window: &crate::adapt::Window) {
        if window.sent == 0 {
            return;
        }
        let share = (window.lost as f64 / window.sent as f64).min(1.0);
        // Rises at once, falls over several seconds: a burst of loss is
        // likely to come again soon.
        let smoothed = match self.lost_share {
            Some(was) if share < was => was + (share - was) / 4.0,
            _ => share,
        };
        self.lost_share = Some(smoothed);
        let percent = crate::audio::loss_to_prepare_for(smoothed);
        if percent != self.loss_told {
            tracing::debug!(percent, "voice prepares for this much loss");
            self.loss_told = percent;
            self.mic.expected_loss(percent);
        }
    }

    /// Our turn is over. With automatic quality, says the quality the
    /// next one goes at when the connection changed it: once, and not
    /// while you talk.
    fn say_auto_quality(&mut self) {
        if crate::audio_settings::get().quality.fixed().is_some() {
            self.quality_said = crate::audio_settings::QualityChoice::AUTO_START;
            return;
        }
        let now = self.auto_step().0;
        let said = std::mem::replace(&mut self.quality_said, now);
        if now == said {
            return;
        }
        let words = now.name().replace('-', " ");
        self.say(if now < said {
            format!("Your connection could not keep up: your voice is now sent at {words} quality.")
        } else {
            format!("Your connection is better: your voice is sent at {words} quality again.")
        });
    }

    /// The quality a turn to `to` is sent at: the one chosen, or with
    /// automatic quality where the connection has brought it, kept within
    /// a channel's rule, and never above what the server that hosts the
    /// conversation allows.
    fn turn_quality(&self, to: &Target) -> crate::audio::Quality {
        let quality = self.auto_step().0;
        let Some(id) = self.room_of(to) else {
            return quality;
        };
        let quality = match self.channel_rules(&id) {
            Some(rules) => rules.voice_quality(quality),
            None => quality,
        };
        quality.min(self.most_quality(&id))
    }

    /// How long the packets of a turn to `to` are: the length chosen,
    /// or with automatic packets where the connection has brought
    /// them, and never shorter than the server that hosts the
    /// conversation allows. (A quality whose own packets are longer
    /// goes in those.)
    fn turn_packets(&self, to: &Target) -> crate::audio::PacketLength {
        let least = self
            .room_of(to)
            .and_then(|id| self.rooms.get(&id))
            .map(|r| r.packet_ms)
            .unwrap_or_default();
        self.auto_step().1.max(least)
    }

    /// The highest voice quality the server that hosts a room allows.
    pub(crate) fn most_quality(&self, id: &str) -> crate::audio::Quality {
        self.rooms
            .get(id)
            .map_or(crate::audio::Quality::Uhq, |r| r.quality)
    }

    /// The server that hosts a room changed what it allows there: the
    /// talk time limit, the highest voice quality and the shortest
    /// voice packets. Every open room of the server says so, and the
    /// first one to say it sets the quality and the packets for all of
    /// them, so a change is said once for the server, not once for each
    /// conversation.
    fn limits_changed(
        &mut self,
        id: &str,
        talk_limit: u32,
        quality: crate::audio::Quality,
        packet_ms: crate::audio::PacketLength,
    ) {
        let Some(r) = self.rooms.get_mut(id) else {
            return;
        };
        r.talk_limit = talk_limit;
        if let Some(channel) = &mut r.channel {
            channel.talk_limit = talk_limit;
        }
        let was = std::mem::replace(&mut r.quality, quality);
        let was_packets = std::mem::replace(&mut r.packet_ms, packet_ms);
        let server = r.hub.clone().unwrap_or_else(|| self.domain.clone());
        // The quality and the packets are the server's, for all its
        // rooms: they hold in every one at once, so a talk started
        // after the change is said is held to it wherever it goes.
        for other in self.rooms.values_mut() {
            if other.hub.as_ref().unwrap_or(&self.domain) == &server {
                other.quality = quality;
                other.packet_ms = packet_ms;
            }
        }
        if was_packets != packet_ms {
            let told = (server.clone(), packet_ms);
            if self.packets_told.as_ref() != Some(&told) {
                self.say(format!(
                    "The shortest voice packets on {} are now {} ms.",
                    told.0,
                    packet_ms.ms()
                ));
                self.packets_told = Some(told);
            }
        }
        if was == quality {
            return;
        }
        self.lists_changed();
        let told = (server, quality);
        if self.quality_told.as_ref() != Some(&told) {
            self.say(format!(
                "The highest voice quality on {} is now {}.",
                told.0,
                quality.name().replace('-', " ")
            ));
            self.quality_told = Some(told);
        }
    }

    /// Lets go of the floor. The end of the turn goes out once the encoder
    /// has flushed.
    fn release(&mut self) {
        self.vox_turn = false;
        let _turn = self.turn_span.clone().entered();
        self.cancel_press();
        match self.talk {
            Talk::Talking => {
                self.mic.end_turn(self.capture, true);
                self.talk = Talk::Releasing;
                self.released_at = Some(tokio::time::Instant::now());
                self.speaker.tone(Tone::OwnEnd);
            }
            Talk::Requesting => {
                self.mic.prepare(false);
                self.talk = Talk::Canceled;
            }
            _ => return,
        }
        self.emit_talking(false);
    }

    fn mic_packet(&mut self, packet: Vec<u8>) -> Vec<Out> {
        if packet.is_empty() {
            if self.talk == Talk::Releasing {
                let end = self.turn_end();
                tracing::debug!(packets = self.seq, "finished sending voice");
                if self.seq == 0 {
                    self.echo_pending = false;
                    self.say("No audio was sent. Check your microphone and try again.");
                }
                self.turn_over();
                return end.into_iter().collect();
            }
            return Vec::new();
        }
        if matches!(self.talk, Talk::Talking | Talk::Releasing) {
            if self.seq == u32::MAX {
                let end = self.turn_end();
                self.cut_off(Some("the turn reached its packet limit".into()));
                return end.into_iter().collect();
            }
            return self.audio(packet).into_iter().collect();
        }
        Vec::new()
    }

    fn granted(&mut self, press: u32, stream: u32, source: Source) -> Vec<Out> {
        if (stream & hermod_proto::ECHO_STREAM != 0) != matches!(source, Source::Echo) {
            return Vec::new();
        }
        if self.my_stream == Some(stream) {
            return Vec::new();
        }
        if press != self.press || self.talk_to.as_ref() != Some(&source) || !self.awaiting_floor() {
            return vec![Self::return_grant(&source, stream)];
        }
        let live = self.talk == Talk::Requesting
            && self
                .asked_at
                .take()
                .is_some_and(|at| at.elapsed() < FLOOR_WAIT);
        let valid = live
            && match &source {
                Source::Echo => !self.vault.echo_removed,
                Source::Room(id) => {
                    self.room_clean(id)
                        && self.keys.is_ready(id)
                        && self.floor_epoch.is_some()
                        && self.keys.group_epoch(id) == self.floor_epoch
                        && !self.listens_only(id)
                        && self.held_in(id).is_none()
                        && self.unreachable_why(id).is_none()
                        && self.split_why(id).is_none()
                        && self.rooms.get(id).is_some_and(|r| {
                            !r.closed
                                && r.opened
                                && !r.fetching
                                && !r.shut_out
                                && !r.group.expiring()
                                && Some(&r.conversation) == self.talk_target.as_ref()
                        })
                }
            };
        if !valid {
            if self.talk == Talk::Requesting {
                self.emit_talking(false);
                self.say("The conversation changed or the grant arrived too late. Press again when ready.");
            }
            self.turn_over();
            return vec![Self::return_grant(&source, stream)];
        }
        let Some(to) = self.talk_target.clone() else {
            self.turn_over();
            return vec![Self::return_grant(&source, stream)];
        };
        // The request fixes the quality and its signed note fixes the codec.
        // Packet length can still change while we wait for the grant.
        if self.own_quality != self.turn_quality(&to) {
            self.emit_talking(false);
            self.say("Voice quality changed before you could talk. Press again.");
            self.turn_over();
            return vec![Self::return_grant(&source, stream)];
        }
        if let Source::Room(id) = &source {
            self.finish_tail(id);
        }
        let length = self.turn_packets(&to);
        self.own_packet_ms = self.own_quality.packet_ms(length);
        self.own_started = Instant::now();
        self.own_at = unix_now();
        if source == Source::Echo {
            self.echo_pending = true;
        }
        self.my_stream = Some(stream);
        self.talk = Talk::Talking;
        self.capture = crate::audio::capture_tag();
        self.mic.begin_turn(self.capture, self.own_quality, length);
        self.mic.prepare(false);
        self.link_begin = true;
        let settings = crate::audio_settings::get();
        if settings.duplex == crate::audio_settings::Duplex::Half {
            self.speaker.duck(Some(0.0));
            self.speaker.hush(true);
            self.hushed = true;
        } else if settings.while_talking != crate::audio_settings::WhileTalking::Play {
            self.speaker.duck(Some(settings.while_talking.gain()));
        }
        self.speaker.tone(Tone::Granted);
        self.emit_talking(true);
        if let Source::Room(id) = &source {
            self.spoke_in(id);
            self.say_listeners(id);
        }
        self.warn_at = self
            .turn_limit(&source)
            .map(|limit| tokio::time::Instant::now() + limit.saturating_sub(TIME_WARNING));
        Vec::new()
    }

    /// How long a turn may be where `source` is, when it is long enough to
    /// be worth a warning before the end.
    fn turn_limit(&self, source: &Source) -> Option<Duration> {
        let Source::Room(id) = source else {
            return None;
        };
        let seconds = self.rooms.get(id)?.talk_limit;
        let limit = Duration::from_secs(seconds.into());
        (limit > 2 * TIME_WARNING).then_some(limit)
    }

    /// When to say that the floor is taking long, if it is asked of
    /// another server and that was not said for this turn yet.
    fn slow_floor_at(&self) -> Option<tokio::time::Instant> {
        if self.slow_floor_said || !matches!(self.talk, Talk::Requesting) {
            return None;
        }
        self.floor_hub()?;
        self.asked_at.map(|at| at + SLOW_FLOOR)
    }

    /// The server that gives the floor for the turn asked for, if it is
    /// not this account's own.
    fn floor_hub(&self) -> Option<String> {
        let Some(Source::Room(id)) = &self.talk_to else {
            return None;
        };
        self.rooms.get(id)?.hub.clone()
    }

    /// The floor is taking long: a held key with no tone is not left
    /// silent.
    fn slow_floor(&mut self) {
        self.slow_floor_said = true;
        if let Some(hub) = self.floor_hub() {
            self.say(format!("Waiting for {hub}."));
        }
    }

    /// When to give up waiting for the floor, if we are waiting.
    fn floor_deadline(&self) -> Option<tokio::time::Instant> {
        match self.talk {
            Talk::Requesting | Talk::Canceled => self.asked_at.map(|at| at + FLOOR_WAIT),
            Talk::Releasing => self.released_at.map(|at| at + RELEASE_WAIT),
            _ => self
                .removal_press
                .as_ref()
                .map(|press| press.started)
                .or(self.check_press.as_ref().map(|press| press.started))
                .map(|started| started + FLOOR_WAIT),
        }
    }

    /// A timeout withdraws just this press, including a grant still in transit.
    fn floor_timeout(&mut self) -> Vec<Out> {
        if self.check_press.is_some() {
            self.cancel_press();
            self.say("A change is still being checked. Press again in a moment.");
            return Vec::new();
        }
        if self.removal_press.is_some() {
            self.cancel_press();
            self.say("Membership is still being updated. Press again when the room is ready.");
            return Vec::new();
        }
        let _turn = self.turn_span.clone().entered();
        if self.talk == Talk::Releasing {
            // The encoder did not hand over its last frame: the turn
            // ends without it.
            tracing::warn!("the microphone did not finish; talking ends anyway");
            self.released_at = None;
            self.mic.end_turn(self.capture, false);
            return self.mic_packet(Vec::new());
        }
        tracing::warn!(state = ?self.talk, "no answer to the request to talk");
        self.asked_at = None;
        let back = self.interrupt_floor();
        self.refused("The server did not answer. Try again.".into());
        back.into_iter().collect()
    }

    /// Our request to talk was turned down.
    fn refused(&mut self, why: String) {
        let _turn = self.turn_span.clone().entered();
        tracing::debug!(state = ?self.talk, "floor refused: {why}");
        match self.talk {
            Talk::Requesting => {
                // Said before the turn is cleared, so it says where.
                self.emit_talking(false);
                self.turn_over();
                self.speaker.tone(Tone::Busy);
            }
            Talk::Canceled => {
                self.turn_over();
                self.speaker.tone(Tone::Busy);
            }
            _ => {}
        }
        self.say(why);
    }

    /// The server cut our turn short.
    fn cut_off(&mut self, reason: Option<String>) {
        let _turn = self.turn_span.clone().entered();
        self.mic.end_turn(self.capture, false);
        if self.talk.needs_stop_event() {
            self.speaker.tone(Tone::CutOff);
            self.emit_talking(false);
        }
        self.turn_over();
        self.say(format!(
            "Stopped talking: {}.",
            reason.unwrap_or_else(|| "ended by the server".into())
        ));
    }

    fn incoming_start(
        &mut self,
        stream: u32,
        from: String,
        source: Source,
        talker: Option<(String, String)>,
        (turn, codec): (Turn, crate::audio::Codec),
        held: bool,
    ) {
        let span = self.new_turn_span(Some(&source));
        let _turn = span.clone().entered();
        let heard = match &source {
            Source::Echo => Some(Target::Contact(hermod_proto::ECHO.into())),
            Source::Room(id) => self.rooms.get(id).map(|r| r.conversation.clone()),
        };
        if heard.is_some() && heard != self.last_heard {
            self.last_heard = heard;
            self.emit_talk_targets();
        }
        self.closed_streams.retain(|s| *s != stream);
        let ends_by = self.stream_ends_by(&source);
        self.streams.insert(
            stream,
            Incoming {
                from,
                source,
                talker,
                turn,
                codec,
                base: None,
                held,
                ignored: false,
                recorded: Vec::new(),
                at: unix_now(),
                started: tokio::time::Instant::now(),
                tail: tail::Tail::default(),
                heard: tokio::time::Instant::now(),
                ends_by,
                warned: false,
                span,
                frames: 0,
                failed: 0,
                ahead: Vec::new(),
            },
        );
        tracing::debug!(stream, held, "incoming voice");
        self.speaker.voice_started(stream, codec);
        let gain = {
            let incoming = &self.streams[&stream];
            let heard = match &incoming.source {
                Source::Echo => None,
                Source::Room(id) => self.rooms.get(id).map(|r| r.conversation.clone()),
            };
            let talker = incoming
                .talker
                .as_ref()
                .map(|(address, _)| address.as_str());
            self.gain_for(heard.as_ref(), talker)
        };
        if gain != 1.0 {
            self.speaker.voice_gain(stream, gain);
        }
        self.speaker.tone(Tone::IncomingStart);
        let early = std::mem::take(&mut self.early);
        let (now, busy) = (Instant::now(), self.busy);
        for frame in early.into_iter().filter(|f| f.fresh(now, busy)) {
            if frame.stream == stream {
                self.audio_in(&frame.bytes);
            } else {
                self.early.push(frame);
            }
        }
    }

    /// When an incoming turn from `source` that starts now ends on this
    /// device, whatever its server sends.
    fn stream_ends_by(&self, source: &Source) -> Option<tokio::time::Instant> {
        let Source::Room(id) = source else {
            return None;
        };
        let seconds = self.rooms.get(id)?.talk_limit;
        (seconds > 0).then(|| {
            tokio::time::Instant::now() + Duration::from_secs(seconds.into()) + STREAM_SILENCE
        })
    }

    /// A turn not to be heard: kept track of only so its audio is dropped
    /// as it comes, instead of waiting among the early audio.
    fn ignore_stream(
        &mut self,
        stream: u32,
        from: String,
        source: Source,
        talker: Option<(String, String)>,
    ) {
        self.closed_streams.retain(|s| *s != stream);
        let ends_by = self.stream_ends_by(&source);
        self.streams.insert(
            stream,
            Incoming {
                from,
                source,
                talker,
                ends_by,
                // Its audio is dropped unopened.
                turn: [0; TURN_LEN],
                codec: crate::audio::Codec::Opus,
                base: None,
                held: false,
                ignored: true,
                span: tracing::Span::none(),
                recorded: Vec::new(),
                at: unix_now(),
                started: tokio::time::Instant::now(),
                tail: tail::Tail::default(),
                heard: tokio::time::Instant::now(),
                warned: false,
                frames: 0,
                failed: 0,
                ahead: Vec::new(),
            },
        );
        self.early.retain(|frame| frame.stream != stream);
    }

    /// Solo changed: turns under way from other conversations go quiet.
    /// Ones already silenced stay so until they end: their audio is gone.
    fn solo_changed(&mut self) {
        let Some(solo) = self.solo.clone() else {
            if self.streams.values().any(|i| i.ignored) {
                self.say("Anyone already talking stays silent until they stop.");
            }
            return;
        };
        let silence: Vec<u32> = self
            .streams
            .iter()
            .filter(|(_, i)| !i.ignored)
            .filter(|(_, i)| match &i.source {
                Source::Room(id) => self.rooms.get(id).is_none_or(|r| r.conversation != solo),
                Source::Echo => true,
            })
            .map(|(s, _)| *s)
            .collect();
        for stream in silence {
            if let Some(i) = self.streams.get_mut(&stream) {
                i.ignored = true;
                self.speaker.voice_cut(stream);
                if i.tail.deadline().is_some() {
                    self.incoming_end(stream, None);
                }
            }
        }
        self.voices_cut();
    }

    /// Stops the incoming turns `which` picks at once: from now on they
    /// are not heard, as if ignored from their start.
    fn cut_streams(&mut self, which: impl Fn(&Incoming) -> bool) {
        let cut: Vec<u32> = self
            .streams
            .iter_mut()
            .filter(|(_, i)| !i.ignored && which(i))
            .map(|(stream, i)| {
                i.ignored = true;
                *stream
            })
            .collect();
        for stream in cut {
            tracing::debug!(stream, "cut off while playing");
            self.speaker.voice_cut(stream);
            if self.streams[&stream].tail.deadline().is_some() {
                self.incoming_end(stream, None);
            }
        }
        self.voices_cut();
    }

    /// Ends the incoming turns no frame came for in [`STREAM_SILENCE`],
    /// and those that have lasted longer than a talk may.
    fn end_quiet_streams(&mut self) {
        let now = tokio::time::Instant::now();
        let quiet: Vec<u32> = self
            .streams
            .iter()
            .filter(|(_, i)| {
                i.tail.expired(now)
                    || i.heard + STREAM_SILENCE <= now
                    || i.ends_by.is_some_and(|by| by <= now)
            })
            .map(|(stream, _)| *stream)
            .collect();
        for stream in quiet {
            if self.streams[&stream].tail.deadline().is_none() {
                tracing::warn!(stream, "incoming voice went quiet without ending");
            }
            self.incoming_end(stream, None);
        }
    }

    fn incoming_end(&mut self, stream: u32, reason: Option<String>) {
        self.finish_incoming(stream, reason, false);
    }

    fn finish_incoming(&mut self, stream: u32, reason: Option<String>, cut: bool) {
        let Some(incoming) = self.streams.remove(&stream) else {
            return;
        };
        self.forget_audio(stream);
        if incoming.source == Source::Echo {
            // Its recording cannot be played again.
            self.echo_turn = new_turn();
        }
        if incoming.ignored {
            self.voices_cut();
            return;
        }
        let _turn = incoming.span.clone().entered();
        tracing::debug!(
            stream,
            frames = incoming.frames,
            failed = incoming.failed,
            "incoming voice over"
        );
        if cut {
            self.speaker.voice_cut(stream);
        } else {
            self.speaker.voice_ended(stream);
        }
        if let (Source::Room(id), Some((address, _))) = (&incoming.source, &incoming.talker) {
            let millis = incoming
                .tail
                .duration_ms(incoming.started, tokio::time::Instant::now());
            self.keep_turn(
                id,
                address,
                (&incoming.turn, incoming.codec.kept()),
                incoming.at,
                millis,
                incoming.recorded,
            );
        }
        match reason {
            Some(why) => self.say(format!(
                "{} stopped: {}.",
                incoming.from,
                why.trim_end_matches('.')
            )),
            None => self.say(format!("{} done.", incoming.from)),
        }
        // The hold time starts where the account scans or talks back.
        if incoming.tail.deadline().is_none() {
            self.voice_over(stream);
        }
    }

    // --- linking ------------------------------------------------------------

    /// This device has the account secret: certify it, then get the vault.
    fn device_ready(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        if let Some(cert) = self.keys.cert()
            && !self.devices.contains(&cert)
        {
            out.push(account(ClientMessage::SetDevice { cert }));
        }
        out.push(account(ClientMessage::VaultGet));
        out.push(account(ClientMessage::MarksGet));
        out
    }

    /// Waits to be linked by a device the account has.
    fn start_link(&mut self) -> Vec<Out> {
        let code = link_code();
        let link = Link::start(&self.address, &code);
        let out = vec![account(ClientMessage::LinkStart {
            message: link.message.clone(),
        })];
        self.link = Some(link);
        // Not through say: the code is not written to the log.
        tracing::debug!("said: the code to link this device");
        self.emit(Event::Say(format!(
            "This device is not linked to your account yet. On a device where you already use Hermod, choose Link a device and type the code {}. Or start over with new keys, which unlinks your other devices.",
            spaced(&code)
        )));
        self.emit(Event::NeedsLink { code });
        out
    }

    async fn welcome(
        &mut self,
        name: String,
        domain: String,
        identity: Option<IdentityInfo>,
        devices: Vec<DeviceCert>,
        device_list: Option<hermod_proto::SignedDeviceList>,
    ) -> anyhow::Result<Vec<Out>> {
        self.address = address_key(&name, &domain);
        self.keys
            .bind(&self.address)
            .await
            .context("This device's encryption keys")?;
        self.me = name;
        self.domain = domain.to_lowercase();
        self.devices = devices;
        if let Some(query) = self.recover_change(identity.as_ref()).await? {
            self.identity = identity;
            return Ok(vec![query]);
        }
        // The lists come once the vault is in; by then the account's keys
        // are published, so others can add it.
        let mut out = Vec::new();
        match (&identity, self.keys.secret().cloned()) {
            (None, secret) => {
                tracing::info!("first device of the account");
                // The account's first device makes its keys.
                let secret = secret.unwrap_or_else(AccountSecret::generate);
                self.keys.set_secret(secret.clone()).await?;
                let info = secret.identity_info();
                self.identity = Some(info.clone());
                let made = info.clone();
                out.push(account(ClientMessage::SetIdentity {
                    identity: info,
                    device: None,
                    device_list: None,
                }));
                out.extend(self.made_identity(&made));
                // Ready once the server answers with the devices.
                self.provisional = true;
            }
            (Some(published), Some(secret)) if secret.identity_info() == *published => {
                self.identity = identity;
                let devices = std::mem::take(&mut self.devices);
                out.extend(self.own_devices(devices, device_list));
                out.extend(self.listed_bindings());
                out.extend(self.device_ready());
            }
            (Some(_), had) => {
                tracing::info!(had_secret = had.is_some(), "this device needs linking");
                self.identity = identity;
                // No vault until linked: show Echo meanwhile.
                self.lists_changed();
                if had.is_some() {
                    self.keys.clear_secret().await?;
                    self.say(
                        "This account started over on another device since this one was last used.",
                    );
                }
                out.extend(self.start_link());
            }
        }
        Ok(out)
    }

    async fn link_answered(
        &mut self,
        message: Vec<u8>,
        sealed: Vec<u8>,
    ) -> anyhow::Result<Vec<Out>> {
        let Some(link) = self.link.take() else {
            return Ok(Vec::new());
        };
        let secret = link.receive(&message, &sealed);
        match secret {
            Ok(secret) if self.identity.as_ref() == Some(&secret.identity_info()) => {
                self.keys.set_secret(secret).await?;
                self.say("This device is linked to your account.");
                self.emit(Event::Linked);
                Ok(self.device_ready())
            }
            Ok(_) => {
                self.say("The keys that came do not match your account's. Try again.");
                Ok(self.start_link())
            }
            Err(_) => {
                self.say("The code did not match. Try again with the new code.");
                Ok(self.start_link())
            }
        }
    }

    /// A new recovery key: the account secret sealed with it goes to the
    /// server, and the words to the user.
    fn set_up_recovery(&mut self) -> Vec<Out> {
        let Some(secret) = self.keys.secret() else {
            self.say("This device has to be linked before it can create a recovery key.");
            return Vec::new();
        };
        let words = hermod_e2ee::recovery_key();
        let data = match secret.seal_for_recovery(&self.address, &words.join(" ")) {
            Ok(data) => data,
            Err(e) => {
                self.say(format!("Could not create a recovery key: {e}."));
                return Vec::new();
            }
        };
        tracing::info!("made a new recovery key");
        self.emit(Event::RecoveryKey {
            words: Hidden::new(words.join(" ")),
        });
        vec![account(ClientMessage::RecoveryPut { data })]
    }

    /// The server's sealed copy of the account secret came, for the key
    /// the user typed.
    async fn recovered(&mut self, data: Option<Vec<u8>>) -> anyhow::Result<Vec<Out>> {
        let Some(key) = self.recovering.take() else {
            return Ok(Vec::new());
        };
        if self.link.is_none() {
            return Ok(Vec::new());
        }
        let Some(data) = data else {
            self.say("No recovery key was set up for this account. Link this device from another one, or start over.");
            return Ok(Vec::new());
        };
        match AccountSecret::recover(&self.address, key.expose(), &data) {
            Ok(secret) if self.identity.as_ref() == Some(&secret.identity_info()) => {
                self.link = None;
                self.keys.set_secret(secret).await?;
                tracing::info!("restored the account keys with the recovery key");
                self.say("Your account's keys are restored. This device is ready.");
                self.emit(Event::Linked);
                Ok(self.device_ready())
            }
            Ok(_) => {
                self.say("That recovery key is for keys this account no longer uses. Link this device from another one, or start over.");
                Ok(Vec::new())
            }
            Err(e) => {
                self.say(format!(
                    "Could not restore: {e}. Check the words and try again."
                ));
                Ok(Vec::new())
            }
        }
    }

    // --- handlers -------------------------------------------------------------

    /// Why a login's welcome is not to be believed, if it is not: it must
    /// be for the account the login named. Otherwise a server could pass
    /// itself off as another account's, and have the app keep its login
    /// under that account, or send it that account's saved login next time.
    fn wrong_account(&self, name: &str, address: &str, domain: &str) -> Option<String> {
        let safe = one_line(address, MAX_SERVER_TEXT);
        if !same_address(address, &format!("{name}@{domain}")) {
            return Some(format!(
                "The server's reply was inconsistent: it named the account {safe} and {}. The session was ended.",
                one_line(&format!("{name}@{domain}"), MAX_SERVER_TEXT)
            ));
        }
        let ok = match hermod_proto::split_address(&self.login_as) {
            // A token alone names no account.
            _ if self.login_as.is_empty() => true,
            (_, Some(_)) => same_address(&self.login_as, address),
            // A bare name: the server it was typed for has the domain.
            (local, None) => user_key(local) == user_key(name),
        };
        (!ok).then(|| {
            format!(
                "The server logged you in as {safe}, not as {}. The session was ended so nothing is kept for the wrong account.",
                self.login_as
            )
        })
    }

    /// A channel as it was typed, as it is kept: its name for one on
    /// this account's own server (`General`, `#General` or its whole
    /// address), its whole address for one on another server. Or what is
    /// wrong with what was typed.
    fn typed_channel(&self, typed: &str) -> Result<String, String> {
        self.typed_channel_reach(typed).map(|(name, _)| name)
    }

    /// As [`Self::typed_channel`], with what the sign in front says of a
    /// channel on this account's own server: `&General` lives on it
    /// only, `#General` can be reached by other servers, and a bare
    /// name says neither.
    fn typed_channel_reach(
        &self,
        typed: &str,
    ) -> Result<(String, Option<hermod_proto::Reach>), String> {
        let typed = hermod_proto::typed_channel(typed)?;
        if typed.name.starts_with(hermod_proto::CHANNEL_SIGN) {
            return Err("A channel's name cannot start with #.".into());
        }
        if typed.name.starts_with(hermod_proto::LOCAL_CHANNEL_SIGN) {
            return Err("A channel's name cannot start with &.".into());
        }
        Ok(
            match typed
                .domain
                .filter(|d| !d.eq_ignore_ascii_case(&self.domain))
            {
                Some(domain) => (
                    hermod_proto::channel_address(typed.name, &domain.to_ascii_lowercase()),
                    None,
                ),
                None => (typed.name.to_string(), typed.reach),
            },
        )
    }

    /// Keeps what the sign in front of a channel's name says, for the
    /// commands that find or make a channel by its name.
    fn note_reach(&mut self, command: &Command) {
        let typed = match command {
            Command::AddChannel(name)
            | Command::CreateChannel(name)
            | Command::CreatePrivateChannel(name) => name,
            Command::NewChannel(new) => &new.name,
            Command::Scripted(inner) => return self.note_reach(inner),
            _ => return,
        };
        if let Ok((name, reach)) = self.typed_channel_reach(typed) {
            let key = hermod_proto::channel_key(&name);
            match reach {
                Some(reach) => self.asked_reach.insert(key, reach),
                None => self.asked_reach.remove(&key),
            };
        }
    }

    /// Whether a channel being made is for other servers to reach: as
    /// the sign typed in front of its name said, or else as `open` asks.
    /// New channels live on their own server only.
    fn made_reach(&mut self, name: &str, open: bool) -> hermod_proto::Reach {
        self.asked_reach
            .remove(&hermod_proto::channel_key(name))
            .unwrap_or(if open {
                hermod_proto::Reach::Federated
            } else {
                hermod_proto::Reach::Local
            })
    }

    /// Reads the people and the channels a command names as they were
    /// typed: a person's whole address may have `@` in front, a channel
    /// has `#` in front or is a bare name, and one typed where the other
    /// is asked for is refused with what to type.
    fn as_typed(&self, command: Command) -> Result<Command, String> {
        let person = |typed: String| hermod_proto::typed_address(&typed).map(str::to_string);
        Ok(match command {
            Command::AddChannel(name) => Command::AddChannel(self.typed_channel(&name)?),
            Command::CreateChannel(name) => Command::CreateChannel(self.typed_channel(&name)?),
            Command::CreatePrivateChannel(name) => {
                Command::CreatePrivateChannel(self.typed_channel(&name)?)
            }
            Command::NewChannel(mut new) => {
                new.name = self.typed_channel(&new.name)?;
                new.invite = new
                    .invite
                    .into_iter()
                    .map(person)
                    .collect::<Result<_, _>>()?;
                Command::NewChannel(new)
            }
            Command::InviteToChannel { channel, who } => Command::InviteToChannel {
                channel: self.typed_channel(&channel)?,
                who: person(who)?,
            },
            Command::ChannelLink(channel) => Command::ChannelLink(self.typed_channel(&channel)?),
            Command::Listen(ListenAct::ScanAdd(channel)) => {
                Command::Listen(ListenAct::ScanAdd(self.typed_channel(&channel)?))
            }
            Command::Listen(ListenAct::ScanRemove(channel)) => {
                Command::Listen(ListenAct::ScanRemove(self.typed_channel(&channel)?))
            }
            Command::Listen(ListenAct::Priority(Some(channel))) => {
                Command::Listen(ListenAct::Priority(Some(self.typed_channel(&channel)?)))
            }
            Command::SetNickname { channel, nickname } => Command::SetNickname {
                channel: self.typed_channel(&channel)?,
                nickname,
            },
            Command::CreateChannelLink { channel, terms } => Command::CreateChannelLink {
                channel: self.typed_channel(&channel)?,
                terms,
            },
            Command::ChannelLinks(channel) => Command::ChannelLinks(self.typed_channel(&channel)?),
            Command::RevokeChannelLink { channel, link } => Command::RevokeChannelLink {
                channel: self.typed_channel(&channel)?,
                link,
            },
            Command::RevokeChannelLinks(channel) => {
                Command::RevokeChannelLinks(self.typed_channel(&channel)?)
            }
            Command::AskToJoin(channel) => Command::AskToJoin(self.typed_channel(&channel)?),
            Command::JoinRequests(channel) => Command::JoinRequests(self.typed_channel(&channel)?),
            Command::AnswerJoinRequest {
                channel,
                who,
                let_in,
            } => Command::AnswerJoinRequest {
                channel: self.typed_channel(&channel)?,
                who: person(who)?,
                let_in,
            },
            Command::ChannelStaff(channel) => Command::ChannelStaff(self.typed_channel(&channel)?),
            Command::Who(channel) => Command::Who(self.typed_channel(&channel)?),
            Command::Ownership { channel, what } => Command::Ownership {
                channel: self.typed_channel(&channel)?,
                what,
            },
            Command::Leaving(channel) => Command::Leaving(self.typed_channel(&channel)?),
            Command::HandOver { channel, to } => Command::HandOver {
                channel: self.typed_channel(&channel)?,
                to: person(to)?,
            },
            Command::ChannelReports { channel, act } => Command::ChannelReports {
                channel: self.typed_channel(&channel)?,
                act,
            },
            Command::Moderate { channel, what } => Command::Moderate {
                channel: self.typed_channel(&channel)?,
                what: match what {
                    Moderate::Kick(who) => Moderate::Kick(person(who)?),
                    Moderate::KickRekey(who) => Moderate::KickRekey(person(who)?),
                    Moderate::Ban(who) => Moderate::Ban(person(who)?),
                    Moderate::Unban(who) => Moderate::Unban(person(who)?),
                    Moderate::Listener(who, on) => Moderate::Listener(person(who)?, on),
                    Moderate::KeepGuest(who) => Moderate::KeepGuest(person(who)?),
                    Moderate::Staff(who, level) => Moderate::Staff(person(who)?, level),
                    other => other,
                },
            },
            Command::AddContact(who) => Command::AddContact(person(who)?),
            Command::DeclineContact(who) => Command::DeclineContact(person(who)?),
            Command::Block(BlockTarget::Person(who)) => {
                Command::Block(BlockTarget::Person(person(who)?))
            }
            Command::Unblock(BlockTarget::Person(who)) => {
                Command::Unblock(BlockTarget::Person(person(who)?))
            }
            Command::SafetyWords(who) => Command::SafetyWords(person(who)?),
            Command::SetVerified(who, verified) => Command::SetVerified(person(who)?, verified),
            Command::AcceptKeys(who) => Command::AcceptKeys(person(who)?),
            // `#3` here is whoever report 3 is about, not a channel.
            Command::StaffAccount { who, act }
                if !who
                    .trim()
                    .strip_prefix('#')
                    .is_some_and(|n| n.parse::<usize>().is_ok()) =>
            {
                Command::StaffAccount {
                    who: person(who)?,
                    act,
                }
            }
            Command::Scripted(inner) => Command::Scripted(Box::new(self.as_typed(*inner)?)),
            other => other,
        })
    }

    async fn command(&mut self, command: Command) -> anyhow::Result<Vec<Out>> {
        let refused = match &command {
            Command::TalkStart(to) => Some((to.clone(), false)),
            Command::Scripted(inner) => match inner.as_ref() {
                Command::TalkStart(to) => Some((to.clone(), true)),
                _ => None,
            },
            _ => None,
        };
        // A repeated press must not clear the indication for the original
        // one even if its new destination would be refused.
        if let Some((to, scripted)) = &refused
            && (self.talk.needs_stop_event()
                || self.check_press.is_some()
                || self.removal_press.is_some())
        {
            return Ok(self.talk_start(to.clone(), *scripted));
        }
        let refuse_press = |s: &mut Self| {
            if let Some((to, scripted)) = &refused {
                s.emit(Event::Talking {
                    on: false,
                    to: Some(to.clone()),
                    scripted: *scripted,
                });
            }
        };
        self.note_reach(&command);
        let command = match self.as_typed(command) {
            Ok(command) => command,
            Err(problem) => {
                refuse_press(self);
                self.say(problem);
                return Ok(Vec::new());
            }
        };
        // A channel the account disconnected is not open: what needs it
        // open says so.
        if let Some(channel) = self.wants_closed_channel(&command) {
            refuse_press(self);
            self.say(Self::closed_words(&channel));
            return Ok(Vec::new());
        }
        // An account that is local to its server reaches no other: what
        // would is refused here, with whom it cannot reach.
        if let Some(problem) = self.local_account_refuses(&command) {
            refuse_press(self);
            self.forget_asked_reach(&command);
            self.say(problem);
            return Ok(Vec::new());
        }
        Ok(match command {
            Command::TalkStart(to) => self.talk_start(to, false),
            Command::Scripted(inner) => match *inner {
                // The control socket lets only these through; checked here
                // too, whoever wraps a command.
                ref c if !crate::control::allowed(c) => {
                    self.say(crate::control::ONLY_WHERE_RUNNING);
                    Vec::new()
                }
                Command::TalkStart(to) => self.talk_start(to, true),
                Command::Talk => self.talk(true),
                Command::TalkToggle => self.talk_toggle(true),
                Command::TalkReply => self.talk_reply(true),
                other => {
                    let scripted_invite = matches!(&other, Command::Send(m) if asks_invite(m));
                    let out = Box::pin(self.command(other)).await?;
                    if scripted_invite {
                        self.invite_scripted = true;
                    }
                    out
                }
            },
            Command::Talk => self.talk(false),
            Command::TalkToggle => self.talk_toggle(false),
            Command::TalkReply => self.talk_reply(false),
            Command::Select(chosen) => {
                if self.selected != chosen {
                    // A change, as a radio's channel knob; not the first
                    // choice as the app starts.
                    if self.selected.is_some() && chosen.is_some() {
                        self.speaker.tone(Tone::ChannelChanged);
                    }
                    self.cancel_press();
                    if self.talk == Talk::Requesting {
                        self.release();
                    }
                    self.selected = chosen;
                    // The person chose where the key talks: a hold
                    // time on another channel is over.
                    self.scanner.release();
                    self.emit_talk_targets();
                    // Which channel is live follows the selection where
                    // the account listens to one at a time or scans.
                    self.listening_changed();
                }
                Vec::new()
            }
            Command::SetTalkMode(mode) => {
                if self.talk_mode != mode {
                    self.talk_mode = mode;
                    self.emit_talk_targets();
                }
                Vec::new()
            }
            Command::TalkStop => {
                self.release();
                Vec::new()
            }
            Command::AddChannel(name) if self.has_channel(&name) => self.add_kept_channel(&name),
            Command::CreateChannel(name) if self.has_channel(&name) => {
                self.say(format!("{} is already in your channels.", name.trim()));
                Vec::new()
            }
            // A channel is made on its maker's own server.
            Command::CreateChannel(name) if self.elsewhere(&name).is_some() => {
                self.say(
                    "You can make channels on your own server only. To join a channel on another server, add it.",
                );
                Vec::new()
            }
            Command::AddChannel(name) => {
                self.channel_asks.insert(name.clone(), ChannelAsk::Add);
                // Kept until the answer, which says what was not found.
                let reach = self
                    .asked_reach
                    .get(&hermod_proto::channel_key(&name))
                    .copied();
                vec![room(RoomRequest::ChannelFind { name, reach })]
            }
            Command::CreatePrivateChannel(name) => self.new_channel(NewChannel {
                name,
                invite_only: true,
                ..Default::default()
            }),
            Command::InviteToChannel { channel, who } => self.invite_to_channel(&channel, &who),
            Command::AcceptInvitation(id) => self.answer_invitation(&id, true),
            Command::DeclineContact(who) => self.decline_contact(&who),
            Command::Block(who) => self.block(who, true),
            Command::Unblock(who) => self.block(who, false),
            Command::SetInvitesFrom(from) => self.set_invites_from(from),
            Command::SetLocalAccount { on, review } => self.set_local_account(on, review),
            Command::PairTicket { minutes } => self.pair_ticket(minutes),
            Command::ListBlocked => {
                let people: Vec<String> = self
                    .blocked_people
                    .iter()
                    .map(|a| self.full_address(a))
                    .collect();
                let lines = blocked_lines(&people, &self.blocked_servers());
                self.say(if lines.is_empty() {
                    "You block nobody.".to_string()
                } else {
                    format!("You block {}.", lines.join(", "))
                });
                Vec::new()
            }
            Command::DeclineInvitation(id) => self.answer_invitation(&id, false),
            Command::SetAutoJoin(on) => self.set_auto_join(on),
            Command::SetPlayMissed(on) => self.set_play_missed(on),
            Command::SetReceipts(on) => self.set_receipts(on),
            Command::SetVoiceAhead { when, cap_mb } => {
                self.set_voice_ahead(when, cap_mb);
                Vec::new()
            }
            Command::SetMetered(metered) => {
                self.set_metered(metered);
                Vec::new()
            }
            Command::AddContactLink(text) => self.follow_contact_link(&text, false),
            Command::ContactLink(act) => self.contact_link(act),
            // A contact link given where a channel's is taken.
            Command::JoinLink(text) if text.parse::<hermod_proto::ContactLink>().is_ok() => {
                self.follow_contact_link(&text, false)
            }
            Command::AskJoinLink(text) if text.parse::<hermod_proto::ContactLink>().is_ok() => {
                self.follow_contact_link(&text, true)
            }
            Command::JoinLink(text) => self.join_link(&text),
            Command::AskJoinLink(text) => {
                match text.parse::<hermod_proto::ChannelLink>() {
                    Ok(link) => self.emit(Event::Confirm {
                        question: link_question(&link),
                        command: Box::new(Command::JoinLink(text)),
                    }),
                    Err(e) => self.say(e),
                }
                Vec::new()
            }
            Command::ChannelLink(channel) => self.create_link(&channel, LinkTerms::default()),
            Command::SetNickname { channel, nickname } => self.set_nickname(&channel, nickname),
            Command::CreateChannelLink { channel, terms } => self.create_link(&channel, terms),
            Command::ChannelLinks(channel) => self.list_links(&channel),
            Command::RevokeChannelLink { channel, link } => self.revoke_link(&channel, link),
            Command::RevokeChannelLinks(channel) => self.revoke_links(&channel),
            Command::PublicChannels(domain) => self.public_channels(domain),
            Command::AskToJoin(channel) => self.ask_to_join(&channel),
            Command::JoinRequests(channel) => {
                self.show_join_requests(&channel);
                Vec::new()
            }
            Command::AnswerJoinRequest {
                channel,
                who,
                let_in,
            } => self.answer_join_request(&channel, &who, let_in),
            Command::CreateChannel(name) => {
                let reach = self.made_reach(&name, false);
                self.create_channel(name, &[], reach)
            }
            Command::NewChannel(new) => self.new_channel(new),
            Command::AddContact(name) => self.add_contact(&name),
            Command::Remove(Target::Channel(name)) => self.list_leaving(&name, true),
            Command::Leaving(name) => self.list_leaving(&name, false),
            Command::Ownership { channel, what } => self.ownership(&channel, what),
            Command::HandOver { channel, to } => self.ownership(&channel, Ownership::HandOver(to)),
            Command::Remove(Target::Contact(name)) => {
                if is_echo(&name) {
                    if self.vault.echo_removed {
                        self.say(ECHO_REMOVED);
                        return Ok(Vec::new());
                    }
                    self.say(format!(
                        "Removed {ECHO}, the test contact. Adding a contact named echo brings it back."
                    ));
                    let out = self.edit(|v| v.echo_removed = true);
                    self.lists_changed();
                    return Ok(out);
                }
                let mut out = Vec::new();
                if let Some(key) = self.contact(&name).and_then(SavedContact::room_key) {
                    let id = key.id();
                    self.forget_history(&id);
                    let opened = self.rooms.get(&id).is_some_and(|r| r.opened);
                    // The server only closes a room this connection opened.
                    let open = match (&self.challenge, opened) {
                        (_, true) => None,
                        (Some(_), false) => {
                            let hub = self.contact(&name).and_then(|c| c.hub.clone());
                            self.open_request(&key, hub.as_deref(), None)
                        }
                        (None, false) => None,
                    };
                    if opened || open.is_some() {
                        out.extend(open);
                        out.push(room(RoomRequest::Close { room: id }));
                    }
                }
                self.say(format!("Removed {name}."));
                let gone = name.clone();
                out.extend(self.edit(move |v| v.remove_contact(&name)));
                // They had our profile key: those who remain get a new one.
                out.extend(self.rotate_profile_key(&gone));
                out
            }
            Command::Moderate { channel, what } => self.moderate(&channel, what),
            Command::Nudge(to) => self.nudge(to),
            Command::SendMessage { to, text, reply_to } => {
                self.send_message(to, crate::emoji::expand(&text), reply_to)
            }
            Command::History(of) => {
                self.show_history(of);
                Vec::new()
            }
            Command::PlayMissed(of) => self.play_missed(of),
            Command::PlayItem { conversation, id } => self.play_item(conversation, id),
            Command::PlayAgain => self.play_again(),
            Command::Motd => {
                self.say_motd();
                Vec::new()
            }
            Command::StopPlaying => {
                // And a run of contacts' missed voice messages that was
                // about to start.
                self.auto_play_at = None;
                self.stop_replay();
                Vec::new()
            }
            Command::MarkHeard {
                conversation,
                id,
                heard: true,
            } => {
                self.mark_heard(conversation, id, true);
                Vec::new()
            }
            Command::MarkHeard {
                conversation,
                id,
                heard: false,
            } => self.mark_unread(conversation, Some(id)),
            Command::MarkRead(of) => self.mark_read(of),
            Command::MarkUnread { conversation, id } => self.mark_unread(conversation, id),
            Command::UndoMark => self.undo_mark(),
            Command::Viewing(conversation) => self.viewing(conversation),
            Command::ReadItem { conversation, id } => {
                if let Some(room) = self.room_of(&conversation) {
                    let ours = self
                        .history
                        .item(id)
                        .ok()
                        .flatten()
                        .is_some_and(|i| i.room == room);
                    if ours {
                        self.read_here(&room, &[id]);
                    }
                }
                Vec::new()
            }
            Command::Background(_) => {
                let mut out = self.save_marks();
                out.extend(self.send_receipts());
                out
            }
            Command::DeleteItem {
                conversation,
                id,
                everywhere,
            } => self.delete_item(conversation, id, everywhere),
            Command::React {
                conversation,
                id,
                emoji,
                on,
            } => self.react(conversation, id, &crate::emoji::expand(&emoji), on),
            Command::ClearHistory(of) => {
                self.clear_history(of);
                Vec::new()
            }
            Command::SetRetention(of, retention) => self.set_retention(of, retention),
            Command::SetKeep(keep) => self.set_keep(keep),
            Command::HistoryLimits(limits) => {
                self.history.set_limits(limits);
                Vec::new()
            }
            // Solo is for contacts: a channel is disconnected, or its
            // voice muted, instead.
            Command::Solo(Some(Target::Channel(channel))) => {
                self.say(format!(
                    "Solo is for contacts. To stop hearing {}, disconnect it or mute its voice.",
                    channel_words(&channel)
                ));
                Vec::new()
            }
            Command::SetConnected(to, connected) => self.set_connected(to, connected),
            Command::SetAllConnected(connected) => self.set_all_connected(connected),
            Command::Listen(act) => self.listen(act),
            Command::Solo(target) => {
                match &target {
                    Some(t) => self.say(format!("Solo: only {} is heard.", target_words(t))),
                    None => self.say("Solo off: every conversation is heard."),
                }
                self.solo = target;
                self.solo_changed();
                Vec::new()
            }
            Command::Who(channel) => {
                let id = self.channel_room(&channel).id();
                let mut names: Vec<String> = self
                    .here(&id)
                    .iter()
                    .filter(|a| **a != self.address)
                    .map(|a| self.display(a))
                    .collect();
                names.sort();
                if names.is_empty() {
                    self.say(format!("Nobody else is online in {channel}."));
                } else {
                    self.say(format!("Online in {channel}: {}.", names.join(", ")));
                }
                Vec::new()
            }
            Command::SetStatus(status) => {
                let status = Status {
                    message: one_line(&status.message, MAX_STATUS_MESSAGE),
                    ..status
                };
                self.emit(Event::OwnStatus(status.clone()));
                if status.availability == Availability::Invisible {
                    self.say("You are invisible: your contacts see you as offline. The server still knows you are connected, and the members of your conversations can still see that you are in them and count you among those who can hear.");
                }
                // Hidden or shown first, then the profile's new version.
                let mut out = Vec::new();
                let mut edited = self.edit(move |v| {
                    let before = std::mem::replace(&mut v.status, status.clone());
                    people::status_bump(v, &before);
                });
                out.extend(self.visibility());
                out.append(&mut edited);
                out.extend(self.announce_all(false));
                out
            }
            Command::WhoCanHear(to) => {
                self.who_can_hear(&to);
                Vec::new()
            }
            Command::SetIdle(idle) => self.set_idle(idle),
            Command::PushSubscribe(target) => self.push_subscribe(target),
            Command::PushUnsubscribe => self.push_unsubscribe(),
            Command::SetDisplayName(name) => self.set_display_name(name),
            Command::AskBot(about) => self.ask_bot(about),
            Command::ChannelStaff(channel) => self.channel_staff(&channel),
            Command::ChannelNameBlock { name, blocked } => {
                let name = hermod_proto::channel_key(name.trim());
                let operation = hermod_proto::binding::Id::fresh();
                let ask = if blocked {
                    self.deleted_names
                        .get(&name)
                        .map(|&deletion| AdminRequest::BlockName {
                            deletion,
                            operation,
                        })
                } else {
                    self.name_blocks
                        .get(&name)
                        .map(|&block| AdminRequest::UnblockName { block, operation })
                };
                match ask {
                    Some(action) if self.staff_role >= Some(ServerRole::Admin) => {
                        vec![account(ClientMessage::Admin(action))]
                    }
                    _ => {
                        self.say(if blocked{"Delete the public channel first. Its name can then be blocked in this session."}else{"Choose a blocked name from a fresh server list."});
                        Vec::new()
                    }
                }
            }
            Command::ServerChannel(action, channel) => {
                let key = hermod_proto::channel_key(channel.trim());
                let row = self
                    .server_channels
                    .iter()
                    .find(|c| hermod_proto::channel_key(&c.name) == key);
                self.public_action(action, row.map(|r| (r.reference, r.revision)))
            }
            Command::ListedChannel {
                action,
                reference,
                revision,
            } => self.public_action(action, Some((reference, revision))),
            Command::LimitChannel {
                reference,
                revision,
                most,
            } => self.listed_request(
                Some((reference, revision)),
                |reference, revision, operation| AdminRequest::SetChannelMembers {
                    reference,
                    revision,
                    operation,
                    most,
                },
            ),
            Command::ReportReview(request) => {
                self.review_report(request);
                Vec::new()
            }
            Command::Report(request) => self.send_report(request),
            Command::ReportDrafts(act) => {
                self.report_drafts(act);
                Vec::new()
            }
            Command::SentReports => vec![account(ClientMessage::SentReports)],
            Command::ChannelLimits => {
                self.limits_asked = true;
                vec![account(ClientMessage::ChannelLimits)]
            }
            Command::WithdrawReport(number) => self.withdraw_report(number),
            Command::StaffReport { number, act } => self.staff_report(number, act),
            Command::StaffAccount { who, act } => self.staff_account(&who, act),
            Command::ChannelReports { channel, act } => {
                self.channel_reports(&channel, act);
                Vec::new()
            }
            Command::SayListeners(on) => {
                self.say_listeners = on;
                Vec::new()
            }
            Command::SayServers(on) => {
                self.say_servers = on;
                Vec::new()
            }
            Command::Log(level) => {
                crate::logs::set_level(level);
                Vec::new()
            }
            Command::SetMuted(to, muted) => self.set_prefs(to, move |p| p.muted = muted),
            Command::SetReadAloud(to, read) => self.set_prefs(to, move |p| p.read_aloud = read),
            Command::SetVoiceMuted(to, muted) => {
                if muted {
                    // Their turn playing now stops too.
                    let rooms: Vec<String> = self
                        .rooms
                        .iter()
                        .filter(|(_, r)| r.conversation == to)
                        .map(|(id, _)| id.clone())
                        .collect();
                    let address = match &to {
                        Target::Contact(name) => Some(self.contact_address(name)),
                        Target::Channel(_) => None,
                    };
                    self.cut_streams(|i| {
                        matches!(&i.source, Source::Room(id) if rooms.contains(id))
                            || i.talker
                                .as_ref()
                                .is_some_and(|(a, _)| address.as_deref() == Some(a.as_str()))
                    });
                }
                self.set_prefs(to, move |p| p.voice_muted = muted)
            }
            Command::SetPinned(to, pinned) => self.set_pin(to, pinned),
            Command::SetLocalPinned(to, pinned) => {
                self.set_local_pin(to, pinned);
                Vec::new()
            }
            Command::SetSort(order) => {
                self.say(format!(
                    "Lists sorted {} on every device of your account{}.",
                    order.describe(),
                    match self.local_sort {
                        Some(here) => format!(", but here {}", here.describe()),
                        None => String::new(),
                    }
                ));
                let out = self.edit(move |v| v.sort = order);
                self.lists_changed();
                out
            }
            Command::SetLocalSort(order) => {
                // This device's own order starts with the account's
                // Unread first, and following the account again drops it.
                self.local_unread_first = match order {
                    Some(_) => self.local_unread_first.or(Some(self.vault.unread_first)),
                    None => None,
                };
                self.local_sort = order;
                self.people_changed = true;
                self.say(match order {
                    Some(o) => format!("Lists sorted {} on this device.", o.describe()),
                    None => format!(
                        "Lists sorted as your account says: {}.",
                        self.vault.sort.describe()
                    ),
                });
                self.lists_changed();
                Vec::new()
            }
            Command::SetUnreadFirst(on) => {
                let out = if self.local_sort.is_some() {
                    self.local_unread_first = Some(on);
                    self.people_changed = true;
                    Vec::new()
                } else {
                    self.edit(move |v| v.unread_first = on)
                };
                let whose = if self.local_sort.is_some() {
                    "on this device"
                } else {
                    "on every device of your account"
                };
                self.say(if on {
                    format!("Unread first, {whose}.")
                } else {
                    format!("Unread no longer first, {whose}.")
                });
                self.lists_changed();
                out
            }
            Command::SetLocalVolume(to, percent) => {
                self.set_local_volume(to, percent.map(|p| p.min(hermod_proto::MAX_VOLUME)));
                Vec::new()
            }
            Command::SetDeafened(on) => {
                self.set_deafened(on);
                Vec::new()
            }
            Command::SetVox(on) => {
                self.set_vox(on);
                Vec::new()
            }
            Command::VoiceHeard(speaking) => self.voice_heard(speaking),
            Command::MicTooSlow(turned_off) => {
                if !self.told_too_slow {
                    self.told_too_slow = true;
                    self.emit(Event::Warning(if turned_off {
                        "This device could not keep up with echo cancellation, automatic gain and noise suppression, so they were off until you stopped talking. Turn some off in the audio settings if it happens again.".into()
                    } else {
                        "This device cannot keep up with echo cancellation, automatic gain and noise suppression: your voice may lag. Turn some off in the audio settings.".into()
                    }));
                }
                Vec::new()
            }
            Command::UseDevices {
                microphone,
                speakers,
            } => {
                self.use_devices(microphone, speakers);
                Vec::new()
            }
            Command::SetVolume(to, percent) => {
                let percent = percent.min(hermod_proto::MAX_VOLUME);
                self.set_prefs(to, move |p| p.volume = (percent != 100).then_some(percent))
            }
            Command::SafetyWords(name) => {
                let Some(c) = self.contact(&name).cloned() else {
                    return Ok(self.member_safety_words(&name));
                };
                // New keys waiting to be accepted are the ones to check.
                let theirs = c.new_key.as_ref().unwrap_or(&c.key);
                let (Some(mine), Some(theirs)) = (
                    self.identity.as_ref().map(|i| i.identity_key.clone()),
                    hermod_proto::from_b64(theirs),
                ) else {
                    return Ok(Vec::new());
                };
                let words = safety_words(
                    &self.address,
                    &mine,
                    &self.contact_address(&c.name),
                    &theirs,
                );
                self.emit(Event::SafetyWords {
                    contact: c.name.clone(),
                    member: false,
                    words: words
                        .into_iter()
                        .map(|row| SafetyRow {
                            own: row.address == self.address,
                            address: row.address,
                            words: row.words.into_iter().map(str::to_string).collect(),
                        })
                        .collect(),
                });
                Vec::new()
            }
            Command::SetVerified(name, verified) => {
                let Some(c) = self.contact(&name).cloned() else {
                    return Ok(match self.member_pin(&name) {
                        Some((_, p)) if p.new_key.is_some() && verified => {
                            let who = self.display(&name);
                            self.say(format!("Accept {who}'s new keys first."));
                            Vec::new()
                        }
                        Some((address, _)) => self.verify_member(address, verified),
                        None => Vec::new(),
                    });
                };
                if c.new_key.is_some() && verified {
                    self.say(format!("Accept {}'s new keys first.", c.name));
                    return Ok(Vec::new());
                }
                self.say(if verified {
                    format!("Marked {} as verified.", c.name)
                } else {
                    format!("{} is no longer marked verified.", c.name)
                });
                self.edit(move |v| {
                    if let Some(c) = v
                        .contacts
                        .iter_mut()
                        .find(|c| hermod_proto::same_address(&c.name, &name))
                    {
                        c.verified = verified;
                    }
                })
            }
            Command::AcceptKeys(name) => {
                let Some(c) = self.contact(&name).cloned() else {
                    return Ok(match self.member_pin(&name) {
                        Some((address, p)) if p.new_key.is_some() => {
                            self.accept_member_keys(address)
                        }
                        _ => Vec::new(),
                    });
                };
                if c.new_key.is_none() {
                    return Ok(Vec::new());
                }
                self.say(format!(
                    "Accepted {}'s new keys. They are no longer marked verified; compare safety words again to verify them.",
                    c.name
                ));
                let mut out = self.edit(move |v| {
                    if let Some(c) = v
                        .contacts
                        .iter_mut()
                        .find(|c| hermod_proto::same_address(&c.name, &name))
                    {
                        if let Some(new) = c.new_key.take() {
                            c.key = new;
                        }
                        c.verified = false;
                    }
                });
                out.extend(self.tidy_all());
                out
            }
            Command::LinkDevice(code) => {
                if self.keys.secret().is_none() {
                    self.say("This device is not linked itself yet.");
                    return Ok(Vec::new());
                }
                self.linking = Some(clean_code(&code));
                vec![account(ClientMessage::LinkFetch)]
            }
            Command::StartOver => self.key_review(hermod_proto::identity::Mode::StartOver),
            Command::ChangeKeys => self.key_review(hermod_proto::identity::Mode::Linked),
            Command::ReviewDeletion => self.deletion_review(),
            Command::CancelAccount => self.cancel_account(),
            Command::ConfirmAccount(n) => self.confirm_account(n).await?,
            Command::EraseCopy(n) => self.confirm_erasure(n),
            Command::ReviewClosure(name) => {
                let operation = hermod_proto::binding::Id::fresh();
                self.staff_closure = Some(StaffReview {
                    name: name.clone(),
                    operation,
                    reviewed: None,
                });
                vec![account(ClientMessage::Admin(AdminRequest::ReviewClosure {
                    name,
                    operation,
                }))]
            }
            Command::CancelClosure(n) => {
                if self
                    .staff_closure
                    .as_ref()
                    .and_then(|r| r.reviewed)
                    .is_some_and(|(number, _)| number == n)
                {
                    self.staff_closure = None;
                }
                Vec::new()
            }
            Command::ConfirmClosure(n) => {
                if let Some(StaffReview {
                    name,
                    operation,
                    reviewed: Some((expected, subject)),
                }) = self.staff_closure.take()
                    && n == expected
                {
                    vec![account(ClientMessage::Admin(AdminRequest::FinalClosure {
                        name,
                        operation,
                        subject,
                        confirmed: true,
                    }))]
                } else {
                    self.say("Review that account again before closing it.");
                    Vec::new()
                }
            }
            Command::SetUpRecovery => self.set_up_recovery(),
            Command::Recover(key) => {
                if self.link.is_none() {
                    self.say("This device has the account's keys already.");
                    Vec::new()
                } else {
                    self.recovering = Some(key);
                    vec![account(ClientMessage::RecoveryGet)]
                }
            }
            Command::Send(msg) => {
                let mut out = Vec::new();
                if asks_invite(&msg) {
                    // Asked for here; a script's is marked after this.
                    self.invite_scripted = false;
                }
                if msg == (ClientMessage::ForgetDevice { device: None }) {
                    self.clear_staff(None);
                    self.wipe = true;
                    // Logged out for good: this device comes off the
                    // account's signed device list first.
                    out.extend(self.publish_device_list(true));
                }
                out.push(account(msg));
                out
            }
            Command::GiveBackLogin => {
                self.clear_staff(None);
                self.leaving = true;
                vec![account(ClientMessage::ForgetDevice { device: None })]
            }
            Command::Email(request) => vec![account(ClientMessage::Email {
                protocol: PROTOCOL_VERSION,
                request,
            })],
            Command::EmailAnswer(_) | Command::SecondFactor(_) => {
                self.say("Nothing is waiting for a code: you are logged in already.");
                Vec::new()
            }
            Command::ChangePassword { current, new } => self.change_password(current, new),
            Command::Quit => Vec::new(),
        })
    }

    /// The first step of changing the password: an OPAQUE login with the
    /// current one and a registration of the new one, together. The
    /// server's answer comes as [`ServerMessage::PasswordChallenge`].
    fn change_password(&mut self, current: Hidden, new: Hidden) -> Vec<Out> {
        if let Err(problem) = hermod_opaque::check_new_password(new.expose()) {
            self.say(capitalize_sentence(&problem));
            return Vec::new();
        }
        let started =
            hermod_opaque::login_start(current.expose()).and_then(|(login, login_request)| {
                let (registration, registration_request) =
                    hermod_opaque::register_start(new.expose())?;
                Ok((login, login_request, registration, registration_request))
            });
        let (login, login_request, registration, registration_request) = match started {
            Ok(started) => started,
            Err(e) => {
                self.say(capitalize_sentence(&opaque_problem(e)));
                return Vec::new();
            }
        };
        self.changing = Some(PasswordChange {
            login,
            registration,
            current,
            new,
        });
        vec![account(ClientMessage::ChangePasswordStart {
            login: login_request,
            registration: registration_request,
        })]
    }

    /// The last step of changing the password, from the server's answers:
    /// proves the current password and sends the new one's record.
    async fn finish_password_change(
        &mut self,
        login_response: Vec<u8>,
        registration_response: Vec<u8>,
    ) -> anyhow::Result<Vec<Out>> {
        let Some(change) = self.changing.take() else {
            tracing::warn!("a password change answer nobody asked for");
            return Ok(Vec::new());
        };
        // Argon2 runs twice: off the async threads.
        let finished = tokio::task::spawn_blocking(move || {
            let finalization = change
                .login
                .finish(change.current.expose(), &login_response)?;
            let record = change
                .registration
                .finish(change.new.expose(), &registration_response)?;
            Ok::<_, hermod_opaque::Error>((finalization, record))
        })
        .await?;
        match finished {
            Ok((finalization, record)) => Ok(vec![account(ClientMessage::ChangePasswordFinish {
                login: finalization,
                record,
            })]),
            Err(hermod_opaque::Error::WrongPassword) => {
                self.say("Current password is wrong. Your password was not changed.");
                Ok(Vec::new())
            }
            Err(e) => {
                self.say(capitalize_sentence(&opaque_problem(e)));
                Ok(Vec::new())
            }
        }
    }

    /// Handles a message from the server; returns what to send.
    fn public_action(
        &mut self,
        action: ServerChannelAction,
        row: Option<(hermod_proto::PublicChannelRef, u64)>,
    ) -> Vec<Out> {
        let Some(c) = self
            .server_channels
            .iter()
            .find(|c| Some((c.reference, c.revision)) == row)
        else {
            self.say("Choose a public channel from a fresh list. Type server channels.");
            return Vec::new();
        };
        let Some(change) = action.change(hermod_proto::StaffView::Public(&c.suspensions)) else {
            self.say("Choose a suspension from the current public channel list.");
            return Vec::new();
        };
        let operation = uuid::Uuid::now_v7().to_string();
        if matches!(&change, hermod_proto::ChannelAction::Delete { .. }) {
            self.deleting_names
                .insert(operation.clone(), hermod_proto::channel_key(&c.name));
        }
        self.listed_request(row, move |reference, revision, _| {
            AdminRequest::PublicChannelAction {
                reference,
                revision,
                operation,
                change,
            }
        })
    }

    fn listed_request(
        &mut self,
        row: Option<(hermod_proto::PublicChannelRef, u64)>,
        request: impl FnOnce(hermod_proto::PublicChannelRef, u64, String) -> AdminRequest,
    ) -> Vec<Out> {
        let Some((reference, revision)) = row.filter(|pair| {
            self.server_channels
                .iter()
                .any(|r| (r.reference, r.revision) == *pair)
        }) else {
            self.say("Choose a public channel from a fresh list. Type server channels.");
            return Vec::new();
        };
        self.server_channels.retain(|r| r.reference != reference);
        vec![account(ClientMessage::Admin(request(
            reference,
            revision,
            uuid::Uuid::now_v7().to_string(),
        )))]
    }

    fn clear_staff(&mut self, role: Option<ServerRole>) {
        self.staff_role = role;
        self.server_channels.clear();
        self.staff_closure = None;
        self.name_blocks.clear();
        self.deleted_names.clear();
        self.deleting_names.clear();
        self.staff_reports.clear();
        self.pending_case = None;
        self.reviewed_channel = None;
    }

    async fn server_message(&mut self, event: ServerMessage) -> anyhow::Result<Vec<Out>> {
        let mut out = Vec::new();
        match event {
            ServerMessage::AccountControl { answer } => {
                out.extend(self.account_answer(*answer).await)
            }
            ServerMessage::ClosureReview {
                name,
                operation,
                subject,
            } => {
                if let Some(review) = self.staff_closure.as_mut()
                    && hermod_proto::user_key(&review.name) == hermod_proto::user_key(&name)
                    && review.operation == operation
                    && review.reviewed.is_none()
                {
                    // The server resolves spelling. Show and confirm its
                    // exact result, only for the account we asked about.
                    review.name = name.clone();
                    let number = u32::from_le_bytes(operation.0[..4].try_into().unwrap());
                    review.reviewed = Some((number, subject));
                    let question = format!(
                        "Close {name} permanently? This may delete their private channels. If the account is suspended, its private channels will close even with an accepted successor."
                    );
                    self.emit(Event::StaffClosure { number, question });
                }
            }
            ServerMessage::Welcome {
                report_times,
                name,
                address,
                domain,
                server,
                role,
                auto_join,
                device_token,
                push_key,
                identity,
                devices,
                device_list,
                motd,
                history,
                talk_seconds,
                keep,
                now: server_now,
                server_name,
                server_keys,
                ..
            } => {
                self.report_times = Some(report_times);
                if self
                    .kept
                    .reviewed
                    .as_ref()
                    .is_some_and(|(_, made)| made.times != report_times)
                {
                    self.say("The server changed how long it keeps reports. Review your report again before sending.");
                }
                self.clear_staff(role);
                self.server_keys = server_keys;
                // The server says so after this if another device is here.
                self.set_others_connected(false);
                let server_name = server_name.map(|n| one_line(&n, MAX_SERVER_TEXT));
                self.compare_clocks(server_now);
                if let Some(why) = self.wrong_account(&name, &address, &domain) {
                    tracing::warn!("the server logged in another account than asked");
                    self.end = Some(why);
                    return Ok(out);
                }
                if self.resumed {
                    self.say(RECONNECTED);
                } else {
                    let server = match &server_name {
                        Some(named) => named.clone(),
                        None => one_line(&server, MAX_SERVER_TEXT),
                    };
                    self.say(format!(
                        "Logged in to {server} as {}.",
                        one_line(&address, MAX_SERVER_TEXT)
                    ));
                }
                self.push_on = push_key.is_some();
                self.emit(Event::PushKey(push_key));
                if self.push_on
                    && let Some(push) = self.push.clone()
                {
                    out.push(account(ClientMessage::PushSubscribe {
                        endpoint: push.endpoint,
                        p256dh: push.p256dh,
                        auth: push.auth,
                    }));
                }
                if let Some(token) = device_token {
                    let token = Hidden::new(token);
                    self.kept.token = Some(token.clone());
                    // Only a login the person asked to keep is handed to
                    // the app to save.
                    if !self.kept.session_only {
                        self.emit(Event::DeviceToken(token));
                    }
                } else if self.kept.token.is_some() && !self.resumed {
                    // Logged in with a saved login, which stays the
                    // app's to keep or give back.
                    self.kept.session_only = false;
                }
                self.kept.address = address.clone();
                self.kept.got_in = true;
                self.kept.in_now = true;
                if self
                    .kept
                    .settings
                    .iter()
                    .any(|c| matches!(c, Command::PushUnsubscribe))
                {
                    out.extend(self.push_unsubscribe());
                }
                self.kept.told = None;
                self.speaker.tone(if self.resumed {
                    Tone::Reconnected
                } else {
                    Tone::Connected
                });
                self.emit(Event::Connected {
                    name: name.clone(),
                    address,
                    server: self.url.clone(),
                    role,
                    quic: self.quic,
                    web: self.web.login,
                    resumed: self.resumed,
                });
                self.emit(Event::ServerName(server_name));
                self.emit(Event::ServerTalkLimit(talk_seconds));
                self.emit(Event::Deafened(self.deafened));
                self.emit(Event::Vox(crate::audio_settings::get().vox));
                self.server_history(history);
                self.motd(motd, true);
                self.keep = keep;
                self.emit(Event::Keep {
                    keep,
                    most: history,
                    changed: false,
                });
                out.extend(
                    self.welcome(name, domain, identity, devices, device_list)
                        .await?,
                );
                out.extend(self.send_unsent_leaves());
                self.missed_changed();
                self.unanswered_drafts();
                out.extend(self.join_server_channels(auto_join));
                // For the New channel dialog, which shows them.
                out.push(account(ClientMessage::ChannelLimits));
                // The server's public list, kept to warn of an
                // private channel named like a public one. Nobody
                // asked for it, so it is not shown.
                self.list_asks.clear();
                self.list_asks.push_back(false);
                out.push(room(RoomRequest::ChannelList { domain: None }));
            }
            ServerMessage::Announcement { at, text, .. } => self.announcement(at, text),
            ServerMessage::Warning { at, text, .. } => self.warning(at, text),
            // Ends the session before it gets here.
            ServerMessage::Suspended { .. } => {}
            ServerMessage::Motd { motd } => self.motd(motd, false),
            ServerMessage::Keep { keep } => {
                self.keep = keep;
                self.emit(Event::Keep {
                    keep,
                    most: self.server_retention,
                    changed: true,
                });
            }
            ServerMessage::LocalAccount { on, locked } => {
                out.extend(self.local_account_told(on, locked));
            }
            ServerMessage::ContactTickets { answer } => {
                out.extend(self.contact_tickets_answered(answer));
            }
            ServerMessage::BotState { bot, pending } => self.bot_state(bot, pending),
            ServerMessage::IdentityChanged { identity } => {
                let ours = self.keys.secret().map(AccountSecret::identity_info);
                self.identity = Some(identity.clone());
                if std::mem::take(&mut self.provisional) {
                    // Another new device set the account up first: link
                    // to it instead.
                    self.keys.clear_secret().await?;
                    out.extend(self.start_link());
                } else if ours.as_ref() != Some(&identity) {
                    if ours.is_some() {
                        self.keys.clear_secret().await?;
                        self.end = Some(
                            "This account's keys were set up on another device. Log in again to link this device."
                                .into(),
                        );
                    } else {
                        out.extend(self.start_link());
                    }
                }
            }
            ServerMessage::Devices {
                devices,
                device_list,
            } => {
                out.extend(self.own_devices(devices, device_list));
                out.extend(self.listed_bindings());
                if std::mem::take(&mut self.provisional) {
                    out.extend(self.device_ready());
                    // A new account: a recovery key from the start.
                    out.extend(self.set_up_recovery());
                }
                out.extend(self.tidy_all());
            }
            ServerMessage::Recovery { data } => out.extend(self.recovered(data).await?),
            // Our save's answer brings what is newer; an older answer
            // landing between would lose the edits in flight.
            ServerMessage::Vault { .. } if self.saving.is_some() => {}
            ServerMessage::Vault { version, data }
            | ServerMessage::VaultConflict { version, data } => {
                out.extend(self.got_vault(version, data).await?);
            }
            // Our sealed profile is kept; nothing to tell.
            ServerMessage::ProfileSaved => {}
            ServerMessage::Blocked { people, domains } => {
                out.extend(self.blocked_changed(people, domains));
            }
            ServerMessage::VaultSaved { version } => {
                self.vault_version = version;
                if let Some(sent) = self.sent_vault.take() {
                    self.keys
                        .remember("vault", &hermod_proto::to_b64(&sent))
                        .await?;
                }
                if let Some(PendingSave { count: n, .. }) = self.saving.take() {
                    let saved = n.min(self.edits.len());
                    self.edits.drain(..saved);
                    out.extend(self.retirements_saved(saved));
                    self.restarts_saved(saved);
                    out.extend(self.saved_endings(saved));
                }
                out.extend(self.save_vault());
                out.extend(self.review_saved_lists().await?);
            }
            ServerMessage::Marks { version, data }
            | ServerMessage::MarksConflict { version, data } => {
                out.extend(self.got_marks(version, data));
            }
            ServerMessage::MarksSaved { version } => out.extend(self.marks_saved(version)),
            ServerMessage::MarksChanged { version } => out.extend(self.marks_changed(version)),
            ServerMessage::MarksNote { data } => self.got_read_note(&data),
            ServerMessage::AccountConnections { others } => self.set_others_connected(others),
            ServerMessage::VaultChanged { version } => {
                if version > self.vault_version
                    && self.saving.is_none()
                    && self.keys.secret().is_some()
                {
                    out.push(account(ClientMessage::VaultGet));
                }
            }
            ServerMessage::Inbox { items } => {
                self.inbox.extend(items);
                out.extend(self.process_inbox());
            }
            ServerMessage::LinkWaiting => {
                if self.keys.secret().is_some() {
                    self.say("A new device is waiting to be linked. Choose Link a device and type the code it shows.");
                    self.emit(Event::LinkRequested);
                }
            }
            ServerMessage::LinkPending { message } => {
                let (Some(code), Some(secret)) = (self.linking.take(), self.keys.secret().cloned())
                else {
                    return Ok(out);
                };
                let link = Link::start(&self.address, &code);
                let ours = link.message.clone();
                match link.send(&message, &secret) {
                    Ok(sealed) => {
                        out.push(account(ClientMessage::LinkAnswer {
                            message: ours,
                            sealed,
                        }));
                        self.say("Sent your keys to the new device. If the code was right, it is linked now.");
                    }
                    Err(e) => self.say(format!("Could not link the device: {e}.")),
                }
            }
            ServerMessage::LinkAnswered { message, sealed } => {
                out.extend(self.link_answered(message, sealed).await?)
            }
            ServerMessage::EchoGranted { press, stream } => {
                out.extend(self.granted(press, stream, Source::Echo))
            }
            ServerMessage::EchoRefused { press, message } => {
                if self.press == press
                    && self.talk_to == Some(Source::Echo)
                    && self.awaiting_floor()
                {
                    self.refused(one_line(&message, MAX_SERVER_TEXT));
                }
            }
            ServerMessage::EchoStarted { stream } => {
                // No announcement: speech here would talk over the start
                // of the playback. The incoming tone says it.
                // Only the playback of a recording we just made, once.
                if !std::mem::take(&mut self.echo_pending)
                    || (self.streams.len() >= MAX_INCOMING && !self.streams.contains_key(&stream))
                {
                    tracing::debug!(stream, "an Echo playback nobody asked for");
                    return Ok(out);
                }
                let turn = (self.echo_turn, self.own_codec);
                self.incoming_start(stream, ECHO.into(), Source::Echo, None, turn, false);
            }
            ServerMessage::EchoEnded { stream, reason } => {
                if self.my_stream == Some(stream) && self.talk_to == Some(Source::Echo) {
                    self.cut_off(reason);
                } else if self
                    .streams
                    .get(&stream)
                    .is_some_and(|i| i.source == Source::Echo)
                {
                    self.incoming_end(stream, reason);
                }
            }
            ServerMessage::ServerName { name } => {
                let name = name.map(|n| one_line(&n, MAX_SERVER_TEXT));
                self.say(match &name {
                    Some(name) => format!("The server is now called {name}."),
                    None => "The server no longer has a name.".into(),
                });
                self.emit(Event::ServerName(name));
            }
            ServerMessage::PublicDeletion {
                operation,
                name,
                deletion,
            } => {
                let canonical = hermod_proto::channel_key(&name);
                if self.staff_role >= Some(ServerRole::Admin)
                    && self.deleting_names.remove(&operation).as_ref() == Some(&canonical)
                {
                    self.deleted_names.insert(canonical, deletion);
                    let name = one_line(&name, MAX_SERVER_TEXT);
                    self.say(format!(
                        "Deleted the public channel {name}. You can now block its name."
                    ));
                }
            }
            ServerMessage::AdminState {
                pending,
                accounts,
                bots,
                mut settings,
                reports,
                more_reports,
                blocked_names,
            } => {
                if self.staff_role.is_none() {
                    return Ok(out);
                }
                let (reports, report_numbers) = self.staff_reports(reports);
                self.name_blocks = blocked_names
                    .iter()
                    .map(|b| (hermod_proto::channel_key(&b.name), b.block))
                    .collect();
                let blocked_names = blocked_names
                    .into_iter()
                    .map(|n| one_line(&n.name, MAX_SERVER_TEXT))
                    .collect();
                settings.name = settings.name.map(|n| one_line(&n, MAX_SERVER_TEXT));
                let bots = bots
                    .into_iter()
                    .map(|b| PendingBot {
                        name: one_line(&b.name, MAX_SERVER_TEXT),
                        about: one_line(&b.about, MAX_SERVER_TEXT),
                        ..b
                    })
                    .collect();
                // Names and notes come from strangers signing up: each on
                // one line, so none can pass as another line in a terminal.
                let pending = pending
                    .into_iter()
                    .map(|p| PendingSignup {
                        name: one_line(&p.name, MAX_SERVER_TEXT),
                        note: one_line(&p.note, MAX_SERVER_TEXT),
                        ..p
                    })
                    .collect();
                let accounts = accounts
                    .into_iter()
                    .map(|a| AccountInfo {
                        name: one_line(&a.name, MAX_SERVER_TEXT),
                        ..a
                    })
                    .collect();
                self.emit(Event::Admin {
                    pending,
                    accounts,
                    bots,
                    settings,
                    reports,
                    report_numbers,
                    more_reports,
                    blocked_names,
                    domain: domain_of(&self.address).unwrap_or_default(),
                });
            }
            ServerMessage::Notice { message } => {
                let message = self.with_report_numbers(one_line(&message, MAX_SERVER_TEXT));
                // A server that ends a login says why in a notice, then
                // closes the connection.
                self.kept.told = Some((message.clone(), std::time::Instant::now()));
                self.say(message);
            }
            ServerMessage::RestartPlanned { seconds, reason } => {
                self.say(restart_planned_text(seconds, reason.as_deref()));
            }
            ServerMessage::RestartCancelled => {
                self.say("The planned server restart is canceled.");
            }
            ServerMessage::PairTicketCreated { hash, expires_at } => {
                self.pair_ticket_created(&hash, expires_at);
            }
            ServerMessage::Restarting { seconds } => {
                // The server closes the connection next; the session is
                // kept and comes back by itself ([`run`]).
                tracing::info!(seconds, "the server is restarting");
                self.restarting = Some(seconds);
            }
            ServerMessage::AdminChanged { role } => {
                self.clear_staff(role);
                self.say(match role {
                    Some(ServerRole::Owner) => "You now own the server.",
                    Some(ServerRole::Admin) => "You are now a server Admin.",
                    Some(ServerRole::Moderator) => "You are now a server Moderator.",
                    None => "You no longer have a server role.",
                });
                self.emit(Event::AdminChanged { role });
            }
            ServerMessage::ReportSent { id, added_to } => {
                out.extend(self.report_sent(&id, added_to.is_some()));
            }
            ServerMessage::ReportRefused { id, reason } => self.report_refused(&id, &reason),
            ServerMessage::ReportWithdrawn { .. } => self.report_withdrawn(),
            ServerMessage::ReportReviewed { about, .. } => self.report_reviewed(&about),
            ServerMessage::SentReports { reports } => self.sent_reports(reports),
            ServerMessage::ChannelLimits { public, private } => {
                let lines = crate::commands::channel_limit_lines(&public, &private);
                let asked = std::mem::take(&mut self.limits_asked);
                self.emit(Event::ChannelLimits {
                    public,
                    private,
                    lines,
                    asked,
                });
            }
            ServerMessage::CaseDetail { detail } => self.case_detail(*detail),
            ServerMessage::ServerChannels { channels } => {
                if self.staff_role.is_none() {
                    return Ok(out);
                }
                let channels: Vec<hermod_proto::ServerChannel> = channels
                    .into_iter()
                    .filter(|c| {
                        !c.name.trim().is_empty() && !hermod_proto::valid_room(c.name.trim())
                    })
                    .map(|c| hermod_proto::ServerChannel {
                        name: one_line(&c.name, MAX_SERVER_TEXT),
                        owners: c
                            .owners
                            .iter()
                            .map(|o| one_line(o, MAX_SERVER_TEXT))
                            .collect(),
                        ..c
                    })
                    .collect();
                self.server_channels = channels.clone();
                self.emit(Event::ServerChannels(channels));
            }
            ServerMessage::Room { event } => out.extend(self.room_event(event)),
            ServerMessage::SignupPending { address } => {
                let address = one_line(&address, MAX_SERVER_TEXT);
                self.emit(Event::SignupPending {
                    address: address.clone(),
                });
                self.end = Some(format!(
                    "Your account {address} is created and is waiting for an Admin to approve it. Log in once they have."
                ));
            }
            ServerMessage::PasswordChallenge {
                login,
                registration,
            } => out.extend(self.finish_password_change(login, registration).await?),
            ServerMessage::Email { event } => {
                use hermod_proto::email::Event as Mail;
                if matches!(
                    event,
                    Mail::Policy { .. }
                        | Mail::Notice { .. }
                        | Mail::Changed { .. }
                        | Mail::Rules { .. }
                        | Mail::Status { .. }
                        | Mail::ChangeCode
                        | Mail::Problem { .. }
                        | Mail::Sent
                ) {
                    self.emit(Event::Email(event));
                }
            }
            ServerMessage::Security { event } => {
                if let SecurityEvent::BrowserApproved = &event {
                    self.say("The browser is logged in as you.");
                }
                self.emit(Event::Security(event));
            }
            // Steps of a login, which come before the session: not now.
            ServerMessage::LoginChallenge { .. }
            | ServerMessage::SignupChallenge { .. }
            | ServerMessage::SecondFactorNeeded { .. } => {
                tracing::warn!("a login step from the server after logging in; ignored");
            }
            ServerMessage::PasswordChanged { device_token } => {
                if let Some(token) = device_token {
                    let token = Hidden::new(token);
                    self.kept.token = Some(token.clone());
                    if !self.kept.session_only {
                        self.emit(Event::DeviceToken(token));
                    }
                }
                // Each app says it: PASSWORD_CHANGED.
                self.emit(Event::PasswordChanged);
            }
            ServerMessage::LoginToken { token, seconds } => {
                let link = make_login_link(&self.kept.address, &self.url, &token);
                self.emit(Event::LoginLink {
                    link: link.into(),
                    seconds,
                });
            }
            ServerMessage::DeviceList { devices } => {
                self.name_new_devices(&devices);
                let devices = devices
                    .into_iter()
                    .map(|d| DeviceInfo {
                        name: one_line(&d.name, MAX_SERVER_TEXT),
                        ..d
                    })
                    .collect();
                self.emit(Event::Devices(devices));
            }
            ServerMessage::InviteCreated { invite, code, link } => {
                let scripted = std::mem::take(&mut self.invite_scripted);
                let Some(invitation) = link
                    .parse::<hermod_proto::InviteLink>()
                    .ok()
                    .filter(|i| i.code == code && i.domain.eq_ignore_ascii_case(&self.domain))
                else {
                    self.say("The server sent an invalid invitation link.");
                    return Ok(out);
                };
                let link = invitation.share(self.web.share.as_deref());
                self.emit(Event::InviteCreated {
                    invite: clean_invite(invite),
                    code: one_line(&code, MAX_SERVER_TEXT),
                    link,
                    scripted,
                });
            }
            ServerMessage::Invites { invites } => {
                self.emit(Event::Invites(
                    invites.into_iter().map(clean_invite).collect(),
                ));
            }
            ServerMessage::Error { message } => {
                let message = self.with_report_numbers(one_line(&message, MAX_SERVER_TEXT));
                tracing::warn!("server refused a request");
                // If the server closes the connection next and then
                // refuses the kept login, this is why.
                self.kept.told = Some((capitalize_sentence(&message), std::time::Instant::now()));
                // A request to talk to Echo is only ever turned down for
                // going over the server's message budget; any other error
                // is about something else, and the turn waits on.
                if self.talk_to == Some(Source::Echo)
                    && self.awaiting_floor()
                    && message == SLOW_DOWN
                {
                    self.refused(message)
                } else {
                    self.say(message)
                }
            }
        }
        Ok(out)
    }

    /// Handles a room event; returns what to send.
    fn room_event(&mut self, event: RoomEvent) -> Vec<Out> {
        let mut out = Vec::new();
        match event {
            RoomEvent::Ready { challenge } => {
                if challenge.len() != 32 {
                    self.end = Some("Login failed: the server's reply was not valid.".into());
                    return out;
                }
                self.challenge = Some(challenge);
                out.extend(self.visibility());
                let ids: Vec<String> = self.rooms.keys().cloned().collect();
                for id in ids {
                    out.extend(self.check_end(&id));
                    out.extend(self.open_room(&id));
                }
                out.extend(self.process_inbox());
                out.extend(self.lookup_contacts());
                out.extend(self.read_own_log());
            }
            RoomEvent::DirectoryEntry {
                name,
                problem: Some(problem),
                ..
            } => out.extend(self.lookup_failed(&name, problem)),
            RoomEvent::DirectoryEntry {
                name,
                identity,
                devices,
                device_list,
                profile,
                bot,
                server_keys,
                log,
                problem: None,
            } => {
                let address = self.contact_address(&name);
                // Keys and devices are taken only as their server logged
                // them.
                if let Some(identity) = &identity {
                    let (checked, more) = self.log_checks(
                        &address,
                        identity,
                        device_list.as_ref(),
                        log.as_deref(),
                        &server_keys,
                    );
                    out.extend(more);
                    match checked {
                        keylogs::Checked::Used => out.extend(self.hosts_available()),
                        keylogs::Checked::Again => return out,
                        keylogs::Checked::Failed => {
                            out.extend(
                                self.lookup_failed(&name, hermod_proto::LookupProblem::Unreachable),
                            );
                            return out;
                        }
                    }
                }
                let changed = if bot {
                    self.bots.insert(address)
                } else {
                    self.bots.remove(&address)
                };
                if changed {
                    self.lists_changed();
                }
                out.extend(self.directory_entry(name, identity, devices, device_list, profile))
            }
            RoomEvent::Channel {
                query,
                problem: Some(problem),
                ..
            } => {
                self.channel_asks.remove(&query);
                self.creating.remove(&query);
                self.stop_setup(&query);
                self.say(cannot_add_text(query.trim(), problem));
            }
            // A private channel on the public list: its name is
            // found, and joining it takes an invitation.
            RoomEvent::Channel {
                query,
                name: Some(name),
                created: false,
                invite_only: true,
                problem: None,
                ..
            } => {
                let create = self.channel_asks.remove(&query) == Some(ChannelAsk::Create);
                self.creating.remove(&query);
                if create {
                    self.stop_setup(&query);
                }
                let shown = channel_words(&one_line(&name, 320));
                self.say(if create {
                    format!(
                        "There is a private channel called {shown} on the public list already. Choose another name."
                    )
                } else {
                    format!(
                        "{shown} is a private channel. Ask to join it, and its Admins can let you in."
                    )
                });
            }
            RoomEvent::Channel {
                query,
                name,
                created,
                local,
                rosters,
                problem: None,
                ..
            } => {
                let Some(asked) = self.channel_asks.remove(&query) else {
                    return out;
                };
                let create = asked == ChannelAsk::Create;
                match name {
                    Some(name) => {
                        let (label, domain) = channel_parts(&name);
                        let host = domain.unwrap_or(&self.domain);
                        let reach = if local {
                            hermod_proto::Reach::Local
                        } else {
                            hermod_proto::Reach::Federated
                        };
                        let origin = hermod_proto::channel_room_id(label, host, reach);
                        let matches = hermod_proto::typed_channel(&query).is_ok_and(|asked| {
                            channels::same_channel(asked.name, label)
                                && hermod_proto::same_domain(
                                    asked.domain.unwrap_or(&self.domain),
                                    host,
                                )
                                && asked.reach.is_none_or(|r| r == reach)
                        });
                        if !matches
                            || created != create
                            || (local && domain.is_some())
                            || self
                                .asked_reach
                                .get(&hermod_proto::channel_key(&query))
                                .is_some_and(|r| *r != reach)
                        {
                            self.creating.remove(&query);
                            self.say("The channel lookup did not match your request.");
                            return out;
                        }
                        let mut starting = None;
                        if created {
                            if self
                                .creating
                                .get(&query)
                                .is_none_or(|staff| staff.pin.origin != origin)
                            {
                                self.say("The channel does not match the one you created.");
                                return out;
                            }
                            out.extend(self.channel_created(&query, &name));
                            out.push(account(ClientMessage::ChannelLimits));
                        } else {
                            self.creating.remove(&query);
                            let state = hermod_proto::moderation::ChannelState {
                                rosters,
                                ..Default::default()
                            };
                            let key = hermod_proto::channel_key(&name);
                            let known = self.vault.channel_rosters.get(&key);
                            let checked = moderation::lookup_roster(&state, &origin, host, known)
                                .or_else(|| {
                                    // A public channel may have started locally. Only
                                    // this name at this host can be its predecessor.
                                    if local || known.is_some() {
                                        return None;
                                    }
                                    let first = hermod_proto::channel_room_id(
                                        label,
                                        host,
                                        hermod_proto::Reach::Local,
                                    );
                                    moderation::lookup_roster(&state, &first, host, None)
                                });
                            let Some(checked) = checked else {
                                self.say(format!("Waiting for {}. Its signed starting staff list is missing or could not be verified. Try joining again later.",channel_words(&name)));
                                out.extend(self.edit(move |v| {
                                    v.server_channels_joined.remove(&key);
                                }));
                                return out;
                            };
                            starting = Some(checked);
                        }
                        // Said each time, so nobody joins without knowing.
                        let verb = match asked {
                            ChannelAsk::Link => "Joined",
                            ChannelAsk::Create => "Created",
                            ChannelAsk::Add => "Added",
                        };
                        // One on this account's own server that other
                        // servers can reach.
                        let open = !local && self.elsewhere(&name).is_none();
                        self.say(match self.elsewhere(&name) {
                            Some(hub) => format!(
                                "{verb} {}. Channels are public: your server and {hub} can see who is in them.",
                                channel_words(&name)
                            ),
                            None if open => format!(
                                "{verb} {name} on {}, a public channel that is open to other servers. Your server can see who is in it, and so can the server of anyone in it.",
                                self.domain
                            ),
                            None => format!(
                                "{verb} {name}, a public channel on this server only. The server can see who is in it."
                            ),
                        });
                        let told = self
                            .first_rules_told
                            .remove(&hermod_proto::channel_key(&name));
                        if created {
                            for line in told.into_iter().flatten() {
                                self.say(line);
                            }
                        }
                        out.extend(self.edit(move |v| {
                            if !v.channels.iter().any(|c| channels::same_channel(c, &name)) {
                                // Its room comes from its name and from
                                // whether other servers can reach it.
                                let key = hermod_proto::channel_key(&name);
                                if let Some(staff) = &starting {
                                    v.channel_rosters
                                        .entry(key.clone())
                                        .or_insert_with(|| staff.clone());
                                }
                                if open {
                                    v.open_channels.insert(key);
                                } else {
                                    v.open_channels.remove(&key);
                                }
                                v.channels.push(name.clone());
                            }
                        }));
                    }
                    None if create => self.say(format!(
                        "There is a channel called {} already. Join it instead.",
                        query.trim()
                    )),
                    None => {
                        let asked = self.asked_reach.remove(&hermod_proto::channel_key(&query));
                        self.say(match asked {
                            Some(hermod_proto::Reach::Local) => format!(
                                "There is no channel called {} that is on this server only.",
                                query.trim()
                            ),
                            Some(hermod_proto::Reach::Federated) => format!(
                                "There is no channel called {} that is open to other servers.",
                                query.trim()
                            ),
                            None => format!("There is no channel called {}.", query.trim()),
                        })
                    }
                }
            }
            // A private channel on this account's own server that
            // other servers can reach: its room does not say so.
            RoomEvent::ChannelOpen { room: id } => {
                let name = match self.rooms.get(&id).map(|r| &r.conversation) {
                    Some(Target::Channel(name)) => Some(name.clone()),
                    _ => None,
                };
                if let Some(name) = name
                    && self.is_private(&name)
                    && self.reach_of(&name) == hermod_proto::Reach::Local
                {
                    let key = hermod_proto::channel_key(&name);
                    out.extend(self.edit(move |v| {
                        v.open_channels.insert(key.clone());
                    }));
                    self.say(format!(
                        "{name} is open to people on other servers, as {}.",
                        hermod_proto::channel_address(&name, &self.domain)
                    ));
                    self.lists_changed();
                }
            }
            RoomEvent::Delivered { .. } => {}
            RoomEvent::LogEntries {
                head,
                from,
                entries,
                frontier,
            } => out.extend(self.own_log_entries(head, from, entries, frontier)),
            RoomEvent::LogConsistency {
                domain,
                sizes,
                head,
                proofs,
                problem: None,
            } => out.extend(self.log_consistency(domain, sizes, head, proofs)),
            // A server that could not be asked shows nothing either way.
            RoomEvent::LogConsistency { .. } => {}
            // Not a server out of reach: the account is local to its
            // own, and the room is one other servers can reach.
            RoomEvent::Unreachable {
                room: id,
                problem: hermod_proto::LookupProblem::LocalAccount,
                ..
            } => out.extend(self.local_refused(&id)),
            RoomEvent::Unreachable {
                room: id, problem, ..
            } => self.hub_unreachable(&id, problem),
            // Open it again, with a proof made now.
            RoomEvent::Reachable { room: id } => {
                if self.rooms.get(&id).is_some_and(|r| !r.opened) {
                    out.extend(self.open_room(&id));
                }
            }
            RoomEvent::Gap {
                room: id, from, to, ..
            } => self.gap(&id, from, to),
            RoomEvent::Opened {
                room: id,
                others,
                talk_limit,
                quality,
                packet_ms,
                channel,
                retention,
                last,
                ticket,
                accept,
                ..
            } => {
                if let Some(r) = self.rooms.get(&id)
                    && let Target::Channel(name) = &r.conversation
                {
                    let pin = self
                        .vault
                        .channel_rosters
                        .get(&hermod_proto::channel_key(name));
                    let host = r.hub.as_deref().unwrap_or(&self.domain);
                    // A retired room has no current roster. Leave it closed
                    // until the separately verified move arrives. Do not
                    // consume the ticket or fetch any live state here.
                    if channel.is_none() && pin.is_some() {
                        self.say(format!(
                            "Waiting for {}. Its staff list or signed move has not arrived.",
                            channel_words(name)
                        ));
                        return out;
                    }
                    if !pin.is_some_and(|known| {
                        channel.as_ref().is_some_and(|staff| {
                            known.authorizes_open(staff, &id, host, self.private_room(&id))
                        })
                    }) {
                        self.say(format!(
                            "Waiting for {}. The staff list does not match the one you trusted.",
                            channel_words(name)
                        ));
                        out.push(room(RoomRequest::Close { room: id }));
                        return out;
                    }
                }
                let mut back = None;
                // The ticket this account joined with, as its maker
                // signed it: shown when this device comes into the
                // group. Held as the server gave it; the members'
                // devices check it, and this device's change carries at
                // most what a note may hold.
                let private = self.private_room(&id);
                match ticket.filter(|_| private) {
                    Some(record) => {
                        self.join_notes.insert(id.clone(), record);
                    }
                    None => {
                        self.join_notes.remove(&id);
                    }
                }
                match accept.filter(|_| private) {
                    Some(accept) => {
                        self.join_accepts.insert(id.clone(), *accept);
                    }
                    None => {
                        self.join_accepts.remove(&id);
                    }
                }
                self.suspended_said.remove(&id);
                self.full_said.remove(&id);
                self.ticket_said.remove(&id);
                self.listing_reset(&id);
                // The ticket it came in with has done its work.
                if self.vault.join_tickets.contains_key(&id) {
                    self.ticket_joins.insert(id.clone(), Instant::now());
                    let room = id.clone();
                    out.extend(self.edit(move |v| {
                        v.join_tickets.remove(&room);
                    }));
                }
                let mut kept = None;
                if let Some(r) = self.rooms.get_mut(&id) {
                    kept = Some((r.conversation.clone(), retention));
                    r.opened = true;
                    r.subs = others.into_iter().map(|s| (s, None)).collect();
                    r.avail.clear();
                    r.quality = quality;
                    r.packet_ms = packet_ms;
                    r.retention = retention;
                    r.last = last;
                    r.caught_up = false;
                    // Every copy kept comes again after this.
                    r.welcome.clear();
                    back = r.unreachable.take().and(r.hub.clone());
                }
                if let Some(hub) = back {
                    self.hub_back(&id, &hub);
                    self.lists_changed();
                }
                // For the conversation's settings to show; not said.
                if let Some((conversation, retention)) = kept {
                    self.emit(Event::Retention {
                        conversation,
                        retention,
                        changed: false,
                    });
                }
                out.extend(self.opened_rules(&id, channel, talk_limit));
                if let Some(r) = self
                    .rooms
                    .get(&id)
                    .filter(|r| matches!(r.conversation, Target::Contact(_)) && r.fetching)
                {
                    out.extend(r.group.opened_contact(&id, &mut self.keys).ok());
                } else if let Some(wait) = self.need_host(&id) {
                    out.extend(wait);
                } else {
                    out.extend(self.fetch(&id));
                }
            }
            RoomEvent::Nudged { room: id, data, .. } => self.nudged(id, data),
            RoomEvent::Seen { room: id, item, .. } => self.got_seen(id, item),
            RoomEvent::Message {
                room: id,
                seq,
                data,
                kept,
                ..
            } => self.message(id, seq, data, kept),
            // Asked for by no due this device carries yet.
            RoomEvent::HistoryBundle {
                room: id,
                due,
                part,
                parts,
                data,
            } => out.extend(self.history_bundle(&id, due, part, parts, &data)),
            RoomEvent::History {
                room: id,
                messages,
                more,
            } => out.extend(self.history_page(id, messages, more)),
            RoomEvent::Missed {
                room: id,
                turns,
                more,
            } => out.extend(self.missed_turns(id, turns, more)),
            RoomEvent::Turn {
                room: id,
                seq,
                epoch,
                note,
                from,
                frames,
                more,
                ..
            } => out.extend(self.turn_fetched(id, seq, epoch, note, (from, frames, more))),
            RoomEvent::TurnStored { room: id, turn } => self.turn_stored(id, turn),
            RoomEvent::Removed { room: id, seq } => self.removed(id, seq),
            RoomEvent::PrivateChannel { room: id } => {
                out.extend(self.private_channel_created(&id));
                out.push(account(ClientMessage::ChannelLimits));
            }
            RoomEvent::Welcome {
                room: id,
                epoch,
                data,
            } => out.extend(self.welcome_copy(&id, epoch, data)),
            RoomEvent::RetentionChanged {
                room: id,
                retention,
            } => self.retention_changed(id, retention),
            RoomEvent::Limits {
                room: id,
                talk_limit,
                quality,
                packet_ms,
            } => self.limits_changed(&id, talk_limit, quality, packet_ms),
            RoomEvent::ChannelChanged {
                edit,
                room: id,
                state,
                talk_limit,
            } => out.extend(self.rules_changed(&id, state, talk_limit, edit)),
            RoomEvent::RulesOutdated {
                edit,
                room: id,
                state,
                talk_limit,
            } => out.extend(self.rules_outdated(&id, state, talk_limit, edit)),
            RoomEvent::Passes {
                room: id,
                guests,
                listeners,
            } => self.passes_arrived(&id, guests, listeners),
            RoomEvent::Due {
                room: id,
                id: n,
                carry,
                due,
            } => out.extend(self.due_arrived(&id, n, carry, due)),
            RoomEvent::GuestEnded { room: id } => self.guest_ended(&id),
            RoomEvent::ListenOnly { room: id, press } => {
                if press.is_none_or(|p| {
                    p == self.press
                        && self.talk_to == Some(Source::Room(id.clone()))
                        && self.awaiting_floor()
                }) {
                    self.listen_only(&id, press.is_some());
                }
            }
            RoomEvent::Kicked { room: id } => out.extend(self.kicked(&id)),
            RoomEvent::Banned { room: id, state } => out.extend(self.banned(&id, state)),
            RoomEvent::Restricted { room: id, server } => self.restricted(&id, &server),
            RoomEvent::ChannelSuspended { room: id, server } => {
                self.channel_suspended(&id, &server);
            }
            RoomEvent::ChannelFull {
                room: id,
                members,
                from_server,
            } => self.channel_full(&id, members, from_server),
            RoomEvent::TicketRefused { room: id, why } => {
                out.extend(self.ticket_refused(&id, why));
            }
            RoomEvent::TicketCreated { hash, .. } => out.extend(self.ticket_created(&hash)),
            RoomEvent::Tickets { room: id, tickets } => self.links_listed(&id, tickets),
            RoomEvent::TicketsRevoked { room: id, count } => self.links_revoked(&id, count),
            RoomEvent::ChannelList {
                domain,
                channels,
                more,
                problem,
            } => self.public_list_arrived(domain, channels, more, problem),
            RoomEvent::Asked {
                name,
                result,
                problem,
            } => out.extend(self.asked(&name, result, problem)),
            RoomEvent::ChannelListed { room: id, listing } => self.channel_listed(&id, listing),
            RoomEvent::JoinRequests { room: id, waiting } => {
                out.extend(self.join_requests_arrived(&id, waiting));
            }
            RoomEvent::Joined { room: id, sub } => {
                if let Some(r) = self.rooms.get_mut(&id) {
                    r.subs.insert(sub, None);
                }
                out.extend(self.check_contact_of(&id));
            }
            RoomEvent::Left { room: id, sub } => {
                if let Some(r) = self.rooms.get_mut(&id) {
                    r.subs.remove(&sub);
                    r.avail.remove(&sub);
                }
                self.presence_changed();
                out.extend(self.check_contact_of(&id));
            }
            RoomEvent::Closed { room: id }
                if self
                    .rooms
                    .get(&id)
                    .is_some_and(|r| matches!(r.conversation, Target::Channel(_))) =>
            {
                self.keys.hold_output(&id);
                if let Some(r) = self.rooms.get_mut(&id) {
                    r.clean = false;
                    r.opened = false;
                    r.group.closed_notice = true;
                }
                out.extend(self.pause_speech(&id));
                out.extend(self.check_end(&id));
            }
            RoomEvent::Closed { room: id } => {
                let Some(r) = self.rooms.remove(&id) else {
                    return out;
                };
                self.keys.forget(&id);
                self.room_gone(&id);
                if let Target::Contact(name) = r.conversation {
                    self.say(format!("{name} removed you as a contact."));
                    // On the server's word alone: the keys trusted for them
                    // are kept, so they cannot come back with others
                    // unnoticed.
                    let gone = name.clone();
                    out.extend(self.edit(move |v| v.remove_contact(&name)));
                    out.extend(self.rotate_profile_key(&gone));
                }
            }
            RoomEvent::Group { hub, answer } => out.extend(self.group_event(hub, *answer)),
            RoomEvent::Moved {
                room: id,
                new_room,
                version,
                signature,
                epoch,
                data,
            } => out.extend(self.moved(
                &id,
                channels::Moved {
                    new_room,
                    version,
                    signature,
                    epoch,
                    data,
                    checked: false,
                    told: false,
                },
            )),
            RoomEvent::Posted {
                room: id,
                from,
                data,
            } => out.extend(self.posted(id, from, data)),
            RoomEvent::TalkGranted {
                room: id,
                stream,
                press,
            } => out.extend(self.granted(press, stream, Source::Room(id))),
            RoomEvent::Busy {
                room: id,
                note,
                press,
            } => {
                if press != self.press {
                    return out;
                }
                // Only an answer to our own request for this room counts.
                if self.talk_to != Some(Source::Room(id.clone())) || !self.awaiting_floor() {
                    tracing::debug!("a busy answer for a request we did not make");
                    return out;
                }
                // The talker's note was opened when their turn began, and
                // will not open twice; their name is known from then.
                let known = self.streams.values().find_map(|i| match &i.source {
                    Source::Room(r) if *r == id && !i.ignored => Some(i.from.clone()),
                    _ => None,
                });
                let who = known
                    .or_else(|| self.note_sender(&id, &note))
                    .unwrap_or_else(|| "Someone".into());
                self.refused(format!("{who} is talking. Wait for them to finish."));
            }
            RoomEvent::TalkStarted {
                room: id,
                stream,
                note,
                ..
            } => {
                self.finish_tail(&id);
                if self.streams.contains_key(&stream) {
                    return out;
                }
                self.closed_streams.retain(|s| *s != stream);
                self.talks_in.insert(id.clone(), (stream, Instant::now()));
                self.early_starts.remove(&id);
                // Notes and audio use the same epoch marker. This is
                // only a hint to buffer sealed bytes. Verify the note,
                // speaker and membership after the missing change.
                if self.rooms.get(&id).is_some_and(|r| r.opened)
                    && self.early_starts.len() < MAX_INCOMING
                    && self.keys.audio_ahead(&id, &note)
                {
                    let (now, busy) = (Instant::now(), self.busy);
                    self.early.retain(|f| f.fresh(now, busy));
                    for frame in self.early.iter_mut().filter(|f| f.stream == stream) {
                        frame.ahead = true;
                    }
                    self.early_starts.insert(id, (self.came(), stream, note));
                } else {
                    self.incoming_turn(id, stream, note);
                }
            }
            RoomEvent::TalkEnded {
                room: id,
                stream,
                tail,
                reason,
            } => {
                self.room_end(&id, stream, tail, reason);
            }
            RoomEvent::Error {
                edit,
                press,
                message,
                room: id,
                request,
            } => {
                let message = one_line(&message, MAX_SERVER_TEXT);
                tracing::warn!("room request refused");
                if let (
                    Some(id),
                    Some(request @ ("set_admins" | "set_policy" | "edit_unknown")),
                    Some(edit),
                ) = (&id, request.as_deref(), edit)
                {
                    let message = if request == "edit_unknown" {
                        "The server could not confirm that change. Check the channel rules before trying again.".to_string()
                    } else {
                        message
                    };
                    out.extend(self.rules_refused(id, request, edit, message));
                    return out;
                }
                if let (Some(id), Some("create_ticket")) = (&id, request.as_deref()) {
                    self.ticket_not_created(id);
                }
                if let (Some(id), Some("list_channel" | "unlist_channel")) =
                    (&id, request.as_deref())
                {
                    self.listing_refused(id);
                }
                // A message turned away: sealed again if the group moved on
                // under it, said otherwise.
                if let (Some(id), Some("message")) = (&id, request.as_deref())
                    && self.message_refused(id, &message)
                {
                    return out;
                }
                // A refusal of something this device did in the background,
                // such as moving a channel or sealing its welcome message
                // again, is dealt with there rather than said as it is.
                if let (Some(id), Some(request)) = (&id, &request)
                    && let Some(handled) = self.background_failed(id, request, &message)
                {
                    out.extend(handled);
                    return out;
                }
                if let Some(source) = floor_refusal(id, request.as_deref()) {
                    if press == Some(self.press)
                        && self.talk_to.as_ref() == Some(&source)
                        && self.awaiting_floor()
                    {
                        self.refused(message);
                    }
                    return out;
                }
                self.say(message);
            }
        }
        out
    }
}

/// Said once when the server that hosts a conversation has an older
/// encrypted group for it than this device had: `restarts` when it has
/// none, and this device starts a new one.
pub fn group_went_back_text(name: &str, restarts: bool) -> String {
    let then = if restarts {
        "This device starts it again."
    } else {
        "This device does not go back to it, so you cannot hear or read it here."
    };
    format!(
        "The server has an older state of {name}'s encryption than this device had: its owners may have restored a backup. {then}"
    )
}

/// A channel's voice quality rule, as said: "any quality", "low quality
/// only", or "low to standard quality".
pub fn describe_quality_range(range: Option<hermod_proto::moderation::QualityRange>) -> String {
    let words = |q: crate::audio::Quality| q.name().replace('-', " ");
    match range {
        None => "any quality".into(),
        Some(r) if r.lowest >= r.highest => format!("{} quality only", words(r.lowest)),
        Some(r) => format!("{} to {} quality", words(r.lowest), words(r.highest)),
    }
}

/// What every app says when this account's password was changed from
/// this device ([`Event::PasswordChanged`]).
pub const PASSWORD_CHANGED: &str = "Password changed. Your other devices are logged out.";

/// What **Keep on the server for** is, as every app explains it: how
/// long the server keeps the account's history, and that devices keep
/// their own up to their limits whatever it says, except what a new
/// device takes on.
pub const KEEP_HELP: &str = "For your account, on every device. How long your server keeps your messages and voice messages, so that your devices can catch up on what came while they were away, and a new device of yours can take on history. Your devices keep their own history up to their History on this device limits, whatever this is set to. A conversation's own setting may keep less.";

/// What a conversation's **Keep on the server for** is, as every app
/// explains it.
pub const CONVERSATION_KEEP_HELP: &str = "How long the server keeps this conversation's messages and voice messages for members who are away. For a contact, the shorter of your two choices counts; your account's Keep on the server for still applies, and your devices keep their own history whatever this says.";

/// One choice of how long history is kept: for **Keep on the server for**
/// ([`Command::SetKeep`]) and a conversation's history setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepChoice {
    /// The word the terminal clients take for it.
    pub word: &'static str,
    /// What it is, for the user.
    pub label: &'static str,
    pub keep: Retention,
}

/// The choices of how long history is kept, shortest first. The last,
/// as long as the server allows, is **Keep on the server for**'s default.
pub const KEEP_CHOICES: [KeepChoice; 5] = [
    KeepChoice {
        word: "none",
        label: "Nothing",
        keep: Retention::NONE,
    },
    KeepChoice {
        word: "day",
        label: "A day of messages, an hour of voice",
        keep: Retention {
            text_days: 1,
            voice_hours: 1,
            ..Retention::ANY
        },
    },
    KeepChoice {
        word: "week",
        label: "A week of messages, a day of voice",
        keep: Retention {
            text_days: 7,
            voice_hours: 24,
            ..Retention::ANY
        },
    },
    KeepChoice {
        word: "month",
        label: "A month of messages, a day of voice",
        keep: Retention {
            text_days: 30,
            voice_hours: 24,
            ..Retention::ANY
        },
    },
    KeepChoice {
        word: "all",
        label: "As long as the server allows",
        keep: Retention::ANY,
    },
];

/// The choices of [`KEEP_CHOICES`] within `most`, what the server keeps
/// at most ([`Event::Keep`]): none of them keeps longer.
pub fn keep_choices(most: Retention) -> Vec<KeepChoice> {
    KEEP_CHOICES
        .into_iter()
        .filter(|c| keeps_within(&c.keep, &most))
        .collect()
}

/// Whether `keep` keeps history no longer than `most`: as long as the
/// server allows always does. The number kept per conversation is not
/// compared: a choice sets none of its own.
pub fn keeps_within(keep: &Retention, most: &Retention) -> bool {
    *keep == Retention::ANY
        || (keep.text_days <= most.text_days && keep.voice_hours <= most.voice_hours)
}

/// What **Keep on the server for** is set to, for the user: its choice's
/// label, or how long, for a setting made otherwise.
pub fn keep_label(keep: &Retention) -> String {
    KEEP_CHOICES
        .iter()
        .find(|c| c.keep == *keep)
        .map_or_else(|| describe_retention(keep), |c| c.label.to_string())
}

/// What the apps say when **Keep on the server for** changed, here or on
/// another device of the account.
pub fn keep_changed(keep: &Retention) -> String {
    format!("Keep on the server for is now: {}.", keep_label(keep))
}

/// How long history is kept, for the user.
pub fn describe_retention(r: &Retention) -> String {
    let part = |n: u32, unit: &str, count: u32, what: &str| -> String {
        if n == 0 || count == 0 {
            return format!("no {what}");
        }
        let time = if n == u32::MAX {
            "as long as the server allows".to_string()
        } else {
            format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
        };
        if count == u32::MAX {
            format!("{what} for {time}")
        } else {
            format!("{what} for {time}, at most {count}")
        }
    };
    format!(
        "{}, and {}",
        part(r.text_days, "day", r.text_count, "messages"),
        part(r.voice_hours, "hour", r.voice_count, "voice messages")
    )
}

/// An error's text, ready to end with a full stop of our own.
fn sentence(text: &str) -> &str {
    text.trim_end_matches(['.', ' '])
}

/// A running engine on its own thread.
pub struct Handle {
    commands: UnboundedSender<Command>,
}

impl Handle {
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Another way to send commands, such as from the control socket. Unlike
    /// the handle, dropping it does not stop the engine.
    pub fn sender(&self) -> CommandSender {
        CommandSender(self.commands.clone())
    }
}

/// Sends commands to the engine; see [`Handle::sender`].
#[derive(Clone)]
pub struct CommandSender(UnboundedSender<Command>);

impl CommandSender {
    pub fn send(&self, command: Command) {
        let _ = self.0.send(command);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
    }
}

/// Starts the engine with the real microphone and speakers on a thread of
/// its own. `notify` is called from that thread for every event.
pub fn start(login: Login, mut notify: impl FnMut(Event) + Send + 'static) -> Handle {
    let (commands_tx, commands_rx) = unbounded_channel();
    let voice_tx = commands_tx.clone();
    std::thread::Builder::new()
        .name("hermod-engine".into())
        .spawn(move || {
            // Multi-threaded: the key store blocks in place for its database.
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(r) => r,
                Err(e) => return notify(Event::Closed(format!("Could not start: {e}"))),
            };
            let (packets_tx, packets_rx) = unbounded_channel();
            // Audio devices are opened here: cpal streams must stay on the
            // thread that made them on some platforms.
            let mic = match crate::audio::Capture::start(packets_tx.clone()) {
                Ok(c) => {
                    notify(Event::Say(format!("Microphone: {}.", c.device_name)));
                    Some(c)
                }
                Err(e) => {
                    notify(Event::Say(format!(
                        "No microphone, so you can listen but not talk: {}.",
                        sentence(&format!("{e:#}"))
                    )));
                    None
                }
            };
            let mut speaker = match crate::audio::Speakers::start() {
                Ok(s) => {
                    notify(Event::Say(format!("Speakers: {}.", s.device_name())));
                    Some(s)
                }
                Err(e) => {
                    notify(Event::Say(format!(
                        "No speakers: {}.",
                        sentence(&format!("{e:#}"))
                    )));
                    None
                }
            };
            let mic = OptionalMic {
                mic: std::cell::RefCell::new(mic),
                packets: packets_tx,
                voice: voice_tx,
                loss: std::cell::Cell::new(crate::audio::START_LOSS_PERCENT),
            };
            if let Some(m) = &*mic.mic.borrow() {
                mic.hear(m);
            }
            runtime.block_on(run(
                login,
                &mic,
                packets_rx,
                &mut speaker,
                commands_rx,
                &mut notify,
            ));
        })
        .expect("engine thread");
    Handle {
        commands: commands_tx,
    }
}

/// A microphone that may be missing. Without one, a turn sends nothing.
struct OptionalMic {
    mic: std::cell::RefCell<Option<crate::audio::Capture>>,
    packets: UnboundedSender<crate::audio::MicPacket>,
    /// Where VOX tells the engine you started or stopped speaking.
    voice: UnboundedSender<Command>,
    /// The loss Opus was last told to prepare for, for a microphone
    /// opened again.
    loss: std::cell::Cell<u8>,
}

impl OptionalMic {
    /// VOX tells the engine, through its commands.
    fn hear(&self, mic: &crate::audio::Capture) {
        let voice = self.voice.clone();
        mic.on_news(move |news| {
            let _ = voice.send(match news {
                crate::audio::MicNews::Speaking(on) => Command::VoiceHeard(on),
                crate::audio::MicNews::TooSlow { turned_off } => Command::MicTooSlow(turned_off),
            });
        });
    }
}

impl Mic for OptionalMic {
    fn echo_reference(&self) -> Option<Arc<crate::audio::EchoReference>> {
        self.mic
            .borrow()
            .as_ref()
            .map(crate::audio::Capture::echo_reference)
    }

    fn begin_turn(
        &self,
        tag: u64,
        quality: crate::audio::Quality,
        length: crate::audio::PacketLength,
    ) {
        if let Some(m) = &*self.mic.borrow() {
            m.begin_turn(tag, quality, length);
        }
    }
    fn packet_length(&self, length: crate::audio::PacketLength) {
        if let Some(m) = &*self.mic.borrow() {
            m.packet_length(length);
        }
    }
    fn expected_loss(&self, percent: u8) {
        self.loss.set(percent);
        if let Some(m) = &*self.mic.borrow() {
            m.expected_loss(percent);
        }
    }
    fn reopen(&self) -> Result<String, String> {
        // The old one lets go of its device first.
        *self.mic.borrow_mut() = None;
        let mic = crate::audio::Capture::start(self.packets.clone())
            .map_err(|e| sentence(&format!("{e:#}")).to_string())?;
        let name = mic.device_name.clone();
        self.hear(&mic);
        mic.expected_loss(self.loss.get());
        *self.mic.borrow_mut() = Some(mic);
        Ok(name)
    }
    fn end_turn(&self, tag: u64, flush: bool) {
        match &*self.mic.borrow() {
            Some(m) => m.end_turn(flush),
            // Nothing to flush: finish the turn straight away.
            None => {
                let _ = self.packets.send((tag, Vec::new()));
            }
        }
    }
}

/// Speakers that may be missing, and can change while the app runs.
impl Speaker for Option<crate::audio::Speakers> {
    fn set_echo_reference(&mut self, reference: Option<Arc<crate::audio::EchoReference>>) {
        if let Some(s) = self {
            s.set_echo_reference(reference);
        }
    }

    fn replay_started(&mut self, stream: u32, codec: crate::audio::Codec) {
        if let Some(s) = self {
            s.replay_started(stream, codec);
        }
    }
    fn replay_flush(&mut self, stream: u32) {
        if let Some(s) = self {
            s.replay_flush(stream);
        }
    }
    fn replay_progress(&self, stream: u32) -> ReplayProgress {
        self.as_ref()
            .map_or(ReplayProgress::Unavailable, |s| s.replay_progress(stream))
    }
    fn voice_started(&mut self, stream: u32, codec: crate::audio::Codec) {
        if let Some(s) = self {
            s.voice_started(stream, codec);
        }
    }
    fn voice_frame(&mut self, stream: u32, seq: u32, payload: &[u8]) {
        if let Some(s) = self {
            s.voice_frame(stream, seq, payload);
        }
    }
    fn voice_ended(&mut self, stream: u32) {
        if let Some(s) = self {
            s.voice_ended(stream);
        }
    }
    fn voice_cut(&mut self, stream: u32) {
        if let Some(s) = self {
            s.voice_cut(stream);
        }
    }
    fn tone(&mut self, tone: Tone) {
        if let Some(s) = self {
            s.tone(tone);
        }
    }
    fn voice_gain(&mut self, stream: u32, gain: f32) {
        if let Some(s) = self {
            s.voice_gain(stream, gain);
        }
    }
    fn duck(&mut self, gain: Option<f32>) {
        if let Some(s) = self {
            s.duck(gain);
        }
    }
    fn hush(&mut self, on: bool) {
        if let Some(s) = self {
            s.hush(on);
        }
    }
    fn voice_speed(&mut self, stream: u32, speed: f32) {
        if let Some(s) = self {
            s.voice_speed(stream, speed);
        }
    }
    fn reopen(&mut self) -> Result<String, String> {
        // The old ones let go of their device first.
        *self = None;
        let speakers =
            crate::audio::Speakers::start().map_err(|e| sentence(&format!("{e:#}")).to_string())?;
        let name = speakers.device_name().to_string();
        *self = Some(speakers);
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::{gap_words, server_url};

    #[test]
    fn a_release_reports_only_the_handed_off_prefix_of_its_grant() {
        use hermod_proto::voice::TalkTail;
        let mut sent = super::SentAudio::default();
        assert_eq!(sent.release(7), TalkTail::Empty);
        sent.0 = Some((7, 0));
        assert_eq!(sent.release(8), TalkTail::Empty);
        assert_eq!(sent.release(7), TalkTail::FinalSeq(0));
        assert_eq!(sent.release(7), TalkTail::Empty);
        sent.0 = Some((8, 42));
        assert_eq!(sent.release(8), TalkTail::FinalSeq(42));
    }

    /// Audio that waits for its turn's start, or for a change, has waited
    /// only while the session was free to read: time spent taking in
    /// other messages does not count, however long.
    #[test]
    fn audio_waits_only_while_the_session_reads() {
        use super::{Came, EARLY_KEEP};
        use std::time::{Duration, Instant};
        let at = Instant::now();
        let came = Came {
            at,
            busy: Duration::from_secs(4),
        };
        let later = at + Duration::from_millis(2_300);
        // Idle all the while: it waited the whole time, past the limit.
        assert_eq!(
            came.waited(later, Duration::from_secs(4)),
            Duration::from_millis(2_300)
        );
        assert!(came.waited(later, Duration::from_secs(4)) >= EARLY_KEEP);
        // Busy for 1.9 s of it, taking in a slow change: 400 ms of waiting.
        let busy = Duration::from_millis(5_900);
        assert_eq!(came.waited(later, busy), Duration::from_millis(400));
        assert!(came.waited(later, busy) < EARLY_KEEP);
        // Never less than nothing, nor before it came.
        assert_eq!(came.waited(later, Duration::from_secs(9)), Duration::ZERO);
        if let Some(before) = at.checked_sub(Duration::from_secs(1)) {
            assert_eq!(came.waited(before, busy), Duration::ZERO);
        }
    }

    #[test]
    fn background_errors_do_not_answer_a_floor_request() {
        use super::{Source, floor_refusal};
        let room = Some("one".to_string());
        let pending = Some(Source::Room("one".into()));
        assert_eq!(floor_refusal(None, None), None);
        assert_eq!(floor_refusal(None, Some("talk_start")), None);
        for request in [None, Some("group"), Some("message")] {
            assert_eq!(floor_refusal(room.clone(), request), None);
        }
        assert_ne!(
            floor_refusal(Some("two".into()), Some("talk_start")),
            pending
        );
        assert_eq!(floor_refusal(room, Some("talk_start")), pending);
    }

    #[test]
    fn a_sealed_start_waits_for_the_commit_from_the_original_arrival_time() {
        use super::{Came, EarlyFrame};
        use std::time::{Duration, Instant};
        let at = Instant::now();
        let busy = Duration::ZERO;
        let mut frame = EarlyFrame {
            stream: 1,
            came: Came { at, busy },
            bytes: Vec::new(),
            ahead: false,
        };
        assert!(frame.fresh(at + Duration::from_millis(999), busy));
        assert!(!frame.fresh(at + Duration::from_secs(1), busy));
        // The start arrived within that second and needs a commit.
        frame.ahead = true;
        assert!(frame.fresh(at + Duration::from_millis(1_008), busy));
        assert!(frame.fresh(at + Duration::from_millis(1_999), busy));
        assert!(!frame.fresh(at + Duration::from_secs(2), busy));
    }

    #[test]
    fn only_a_broken_or_silent_link_counts_against_quic() {
        use super::{End, LinkLost, SERVER_CLOSED, quic_lost};
        let lost = |e: anyhow::Result<End>| quic_lost(&e);
        assert!(lost(Ok(End::Lost(
            "Connection lost: the server stopped answering".into()
        ))));
        assert!(lost(Err(anyhow::Error::new(LinkLost("reset".into())))));
        assert!(!lost(Ok(End::Lost(SERVER_CLOSED.into()))));
        assert!(!lost(Ok(End::Restarting(10))));
        assert!(!lost(Ok(End::Final("Logged out.".into()))));
        assert!(!lost(Err(anyhow::anyhow!("a login fault"))));
    }

    /// A contact is found by any spelling of their name that the server
    /// takes as theirs, with capitals beyond ASCII too, as the server
    /// compares names (PRECIS). Before, ASCII capitals alone were.
    #[test]
    fn a_contact_is_found_by_any_case_of_their_name() {
        use super::{SavedContact, Vault};
        let contact = |name: &str| SavedContact {
            offer: None,
            ended: false,
            name: name.into(),
            key: "a2V5".into(),
            verified: true,
            new_key: None,
            room: String::new(),
            added: true,
            since: 0,
            hub: None,
        };
        let mut v = Vault {
            contacts: vec![
                contact("\u{c9}mile@example.org"),
                contact("Kim@example.org"),
            ],
            ..Vault::default()
        };
        v.remove_contact("\u{e9}MILE@example.org");
        assert_eq!(v.contacts, [contact("Kim@example.org")]);
        assert_eq!(v.removed.len(), 1);
        v.forget_removed("\u{c9}MILE@EXAMPLE.ORG");
        assert!(v.removed.is_empty());
    }

    #[test]
    fn a_full_channel_names_the_server_that_sets_the_limit() {
        use super::channel_full_words;
        assert_eq!(
            channel_full_words("General", 100),
            "General is full: it has 100 members, the most this server allows."
        );
        assert_eq!(
            channel_full_words("Den", 1),
            "Den is full: it has 1 member, the most this server allows."
        );
        assert_eq!(
            channel_full_words("#Lobby@example.net", 1000),
            "Lobby on example.net is full: it has 1000 members, the most example.net allows."
        );
        // The channel has room, but this account's server has its share.
        assert_eq!(
            super::server_share_words("#Lobby@example.net", "example.org", 500),
            "Lobby on example.net takes no more members from example.org: it has 500 members from there, the most it allows one other server."
        );
        assert_eq!(
            super::server_share_words("#Lobby@example.net", "example.org", 1),
            "Lobby on example.net takes no more members from example.org: it has 1 member from there, the most it allows one other server."
        );
    }

    #[test]
    fn blocked_servers_are_kept_in_the_vault() {
        let mut vault = super::Vault {
            channels: vec!["Lobby".into()],
            ..super::Vault::default()
        };
        assert!(vault.blocked_servers.is_empty());
        vault.blocked_servers.insert("example.net".into());
        let saved = serde_json::to_string(&vault).unwrap();
        let again: super::Vault = serde_json::from_str(&saved).unwrap();
        assert_eq!(again, vault);
        assert!(again.blocked_servers.contains("example.net"));
    }

    /// Nobody is looked up whose invitation would be dropped anyway,
    /// and a contact link's ticket is asked about before its sender
    /// is: looking a sender up asks the sender's server.
    #[test]
    fn an_invitation_is_sorted_before_its_sender_is_looked_up() {
        use super::{InvitesFrom, Sift, sift};
        // from, local, contact, ticket, asked
        for (from, local, contact, ticket, asked, expected) in [
            (
                InvitesFrom::Anyone,
                false,
                false,
                false,
                false,
                Sift::Lookup,
            ),
            (InvitesFrom::Anyone, false, false, true, false, Sift::Lookup),
            // Own server only: someone elsewhere gets through with a
            // ticket that holds, or as the answer to a request.
            (InvitesFrom::Server, true, false, false, false, Sift::Lookup),
            (InvitesFrom::Server, false, false, false, false, Sift::Drop),
            (InvitesFrom::Server, false, true, false, false, Sift::Drop),
            (InvitesFrom::Server, false, false, true, false, Sift::Ticket),
            (InvitesFrom::Server, false, true, true, false, Sift::Lookup),
            (InvitesFrom::Server, false, false, false, true, Sift::Lookup),
            // Contacts only: the same, and being on the same server
            // is not enough.
            (
                InvitesFrom::Contacts,
                true,
                true,
                false,
                false,
                Sift::Lookup,
            ),
            (InvitesFrom::Contacts, true, false, false, false, Sift::Drop),
            (
                InvitesFrom::Contacts,
                false,
                false,
                false,
                false,
                Sift::Drop,
            ),
            (
                InvitesFrom::Contacts,
                true,
                false,
                true,
                false,
                Sift::Ticket,
            ),
            (
                InvitesFrom::Contacts,
                false,
                false,
                true,
                false,
                Sift::Ticket,
            ),
            (
                InvitesFrom::Contacts,
                false,
                false,
                false,
                true,
                Sift::Lookup,
            ),
        ] {
            assert_eq!(
                sift(from, local, contact, ticket, asked),
                expected,
                "{from:?} local {local} contact {contact} ticket {ticket} asked {asked}"
            );
        }
    }

    #[test]
    fn a_gap_between_clocks_reads_in_words() {
        assert_eq!(gap_words(720), "12 minutes");
        assert_eq!(gap_words(3 * 86_400 + 4 * 3600 + 20), "3 days 4 hours");
        assert_eq!(gap_words(60), "1 minute");
        let words = |ms| crate::audio_settings::vox_hang_words(ms);
        assert_eq!(words(500), "0.5 seconds");
        assert_eq!(words(1000), "1 second");
        assert_eq!(words(1500), "1.5 seconds");
        assert_eq!(gap_words(1_800_000_000).split(' ').nth(1), Some("days"));
    }

    #[test]
    fn keys_are_renewed_by_age_or_by_use() {
        use super::{RENEW_AFTER_SENDING, RENEW_EVERY, renew_due};
        use std::time::Duration;
        let spread = Duration::from_secs(3600);
        assert!(!renew_due(Duration::ZERO, 0, 100, spread));
        assert!(
            !renew_due(RENEW_EVERY, 0, 100, spread),
            "not before its spread"
        );
        assert!(renew_due(RENEW_EVERY + spread, 0, 100, spread));
        assert!(!renew_due(Duration::ZERO, 99, 100, spread));
        assert!(renew_due(Duration::ZERO, 100, 100, spread));
        // The count is drawn from 80 to 120, and is not always the same;
        // nor is the wait before an epoch mark, of up to 3 seconds.
        let limits: std::collections::HashSet<u32> =
            (0..200).map(|_| super::renew_limit()).collect();
        assert!(limits.iter().all(|n| RENEW_AFTER_SENDING.contains(n)));
        assert!(limits.len() > 10, "{limits:?}");
        let waits: std::collections::HashSet<Duration> =
            (0..200).map(|_| super::mark_delay()).collect();
        assert!(waits.iter().all(|w| *w <= super::MARK_DELAY));
        assert!(waits.len() > 10);
    }

    #[test]
    fn only_what_everyone_can_check_takes_a_member_out() {
        use super::{Member, Policy};
        use std::collections::{HashMap, HashSet};
        let member = |address: &str, device: &str, key: u8| Member {
            address: address.into(),
            device: device.into(),
            identity_key: vec![key; 32],
            device_key: vec![9; 32],
            leaf: 0,
        };
        let mut policy = Policy {
            me: "kim@example.org".into(),
            my_key: vec![1; 32],
            my_devices: HashSet::from(["laptop-0001".to_string()]),
            contact: None,
            pins: HashMap::new(),
            verified_members: HashMap::new(),
            directory: HashMap::from([(
                "sam@example.org".to_string(),
                (
                    Some(vec![2; 32]),
                    HashSet::from(["phone-00001".to_string()]),
                ),
            )]),
            refreshing: HashSet::new(),
            ended: Vec::new(),
            refused: HashSet::new(),
            rules: None,
        };
        let sam = member("sam@example.org", "phone-00001", 2);
        assert!(policy.belongs(&sam) && policy.trusted(&sam));
        // A device that is not on Sam's signed device list, or shows
        // another identity key than Sam publishes, does not belong.
        assert!(!policy.belongs(&member("sam@example.org", "tablet-0001", 2)));
        assert!(!policy.belongs(&member("sam@example.org", "phone-00001", 3)));
        // Nor does a device of ours that is off our own list.
        assert!(policy.belongs(&member("kim@example.org", "laptop-0001", 1)));
        assert!(!policy.belongs(&member("kim@example.org", "old-laptop1", 1)));
        // The key this account trusts for Sam is another one: only this
        // account knows that, so Sam stays in the group, but is not heard
        // and nothing is sent while Sam is in it.
        policy
            .pins
            .insert("sam@example.org".into(), vec![vec![7; 32]]);
        assert!(policy.belongs(&sam));
        assert!(!policy.trusted(&sam));
        policy.pins.clear();
        // So with a member verified by safety words, who is no contact.
        policy
            .verified_members
            .insert("sam@example.org".into(), super::pins::key_hash(&[7; 32]));
        assert!(policy.belongs(&sam) && !policy.trusted(&sam));
        policy
            .verified_members
            .insert("sam@example.org".into(), super::pins::key_hash(&[2; 32]));
        assert!(policy.trusted(&sam));
        policy.verified_members.clear();
        // A ban is in the signed rules, which everyone sees.
        policy.rules = Some(hermod_proto::moderation::Policy {
            banned: vec!["Sam@example.org".into()],
            ..Default::default()
        });
        assert!(!policy.belongs(&sam) && !policy.trusted(&sam));
        // A guest whose pass ended, as the room was told, does not
        // belong either. No such word takes this account's own device
        // out.
        policy.rules = None;
        policy.ended = vec!["SAM@example.org".into(), "kim@example.org".into()];
        assert!(!policy.belongs(&sam) && !policy.trusted(&sam));
        assert!(policy.belongs(&member("kim@example.org", "laptop-0001", 1)));
        policy.ended.clear();
        assert!(policy.belongs(&sam));
        // Nor does an account that came in with a join ticket that did
        // not check out, however its address is written.
        policy.refused = HashSet::from([super::joins::refused(&member("Sam@Example.org", "x", 2))]);
        assert!(!policy.belongs(&sam) && !policy.trusted(&sam));
        assert!(policy.belongs(&member("kim@example.org", "laptop-0001", 1)));
        policy.refused.clear();
        assert!(policy.belongs(&sam));
        // In a room for two contacts, nobody else belongs.
        policy.rules = None;
        policy.contact = Some("ana@example.org".into());
        assert!(!policy.belongs(&sam));
    }

    #[test]
    fn a_login_link_made_is_read_back() {
        use crate::engine::{make_login_link, parse_login_link};
        let link = make_login_link("Kim@example.org", "wss://ptt.example.org/ws", "a&b=c");
        let read = parse_login_link(&link).expect("read back");
        assert_eq!(read.address, "Kim@example.org");
        assert_eq!(read.server, "wss://ptt.example.org/ws");
        assert_eq!(read.token, "a&b=c");
    }

    #[test]
    fn links() {
        use super::{LoginLink, account_page, parse_login_link};
        assert_eq!(
            parse_login_link(
                "hermod://login?address=Kim%40example.org&server=wss%3A%2F%2Fptt.example.org%2Fws&token=abc"
            ),
            Some(LoginLink {
                address: "Kim@example.org".into(),
                server: "wss://ptt.example.org/ws".into(),
                token: "abc".into()
            })
        );
        assert_eq!(
            parse_login_link("https://evil.example/login?address=a&token=b"),
            None
        );
        assert_eq!(
            parse_login_link("hermod://login?address=a&server=https%3A%2F%2Fx&token=b"),
            None
        );
        assert_eq!(parse_login_link("hermod://login?address=a"), None);
        // Unencrypted only to this computer.
        let with_server = |server: &str| {
            parse_login_link(&format!(
                "hermod://login?address=a&server={}&token=b",
                percent_encoding::utf8_percent_encode(server, percent_encoding::NON_ALPHANUMERIC)
            ))
        };
        for local in [
            "ws://localhost:7373/ws",
            "ws://LOCALHOST/ws",
            "ws://127.0.0.1:7373/ws",
            "ws://[::1]:7373/ws",
        ] {
            assert!(with_server(local).is_some(), "{local}");
        }
        for remote in [
            "ws://ptt.example.org/ws",
            "ws://192.168.1.20:7373/ws",
            "ws://localhost.example.org/ws",
            "ws://127.0.0.1.example.org/ws",
            "ws://[::2]/ws",
            "http://127.0.0.1/ws",
            "ptt.example.org",
        ] {
            assert!(with_server(remote).is_none(), "{remote}");
        }
        assert_eq!(
            account_page("wss://ptt.example.org/ws").as_deref(),
            Some("https://ptt.example.org/account")
        );
        assert_eq!(
            account_page("ws://127.0.0.1:7373/ws").as_deref(),
            Some("http://127.0.0.1:7373/account")
        );
    }

    #[test]
    fn urls() {
        // On this computer or the local network: a plain test server.
        assert_eq!(server_url("127.0.0.1"), "ws://127.0.0.1:7373/ws");
        assert_eq!(server_url("localhost:9000"), "ws://localhost:9000/ws");
        assert_eq!(server_url("hermod.test"), "ws://hermod.test:7373/ws");
        assert_eq!(server_url("ptt.localhost"), "ws://ptt.localhost:7373/ws");
        assert_eq!(server_url("192.168.1.20"), "ws://192.168.1.20:7373/ws");
        assert_eq!(server_url("10.0.0.5:8000"), "ws://10.0.0.5:8000/ws");
        // Port 80 typed is kept, not taken for none.
        assert_eq!(server_url("localhost:80"), "ws://localhost/ws");
        assert_eq!(server_url("ws://hermod.test:80"), "ws://hermod.test/ws");
        assert_eq!(server_url("ws://[::1]:80/ws"), "ws://[::1]/ws");
        // Anywhere else, TLS, on the standard port unless one is given.
        assert_eq!(server_url("example.org"), "wss://example.org/ws");
        assert_eq!(server_url("example.org:9000"), "wss://example.org:9000/ws");
        assert_eq!(server_url("203.0.113.7"), "wss://203.0.113.7/ws");
        assert_eq!(server_url("[2001:db8::1]"), "wss://[2001:db8::1]/ws");
        assert_eq!(
            server_url("chat.test.example.org"),
            "wss://chat.test.example.org/ws"
        );
        // A scheme typed is taken as it is.
        assert_eq!(server_url("ws://example.org"), "ws://example.org:7373/ws");
        assert_eq!(
            server_url("wss://ptt.example.org"),
            "wss://ptt.example.org/ws"
        );
        assert_eq!(
            server_url("wss://ptt.example.org/hermod/ws/"),
            "wss://ptt.example.org/hermod/ws"
        );
        assert_eq!(server_url("[::1]"), "ws://[::1]:7373/ws");
        assert_eq!(server_url("[::1]:8000"), "ws://[::1]:8000/ws");
    }

    #[test]
    fn planned_restarts_are_said_plainly() {
        assert_eq!(
            crate::engine::restart_planned_text(300, Some("Updating")),
            "The server restarts in 5 minutes: Updating."
        );
        assert_eq!(
            crate::engine::restart_planned_text(60, Some("Back soon!")),
            "The server restarts in 1 minute: Back soon!"
        );
        assert_eq!(
            crate::engine::restart_planned_text(10, Some("  ")),
            "The server restarts in 10 seconds."
        );
    }

    #[test]
    fn local_hosts() {
        use super::is_local_host;
        for host in [
            "localhost",
            "LOCALHOST.",
            "a.localhost",
            "kim.test",
            "127.0.0.1",
            "172.16.4.1",
            "[::1]",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(is_local_host(host), "{host}");
        }
        for host in [
            "example.org",
            "198.51.100.7",
            "2001:db8::1",
            "test",
            "localhost.example.org",
        ] {
            assert!(!is_local_host(host), "{host}");
        }
    }

    #[test]
    fn printable_text() {
        use super::{one_line, printable};
        assert_eq!(printable("a\x1b[2Jb\r\nc\td\u{202e}e"), "a[2Jb\nc de");
        assert_eq!(printable("a\u{2028}b\u{2029}c\u{85}d"), "abcd");
        // Marks that turn text around one character at a time, and
        // characters that take no room, which the app's own list missed.
        assert_eq!(
            printable("K\u{200b}i\u{200d}m\u{200e}\u{200f}\u{61c}\u{2060}\u{feff}!"),
            "Kim!"
        );
        assert_eq!(one_line(" a\nb ", 2), "a ");
        assert_eq!(
            one_line("kim\nSam asks for an account", 500),
            "kim Sam asks for an account"
        );
    }

    /// Only what the server says of a bad password or a dead login throws
    /// a saved login away.
    #[test]
    fn refusals_at_login() {
        use super::{Refusal, refusal};
        for m in [
            "wrong username or password",
            "Wrong address or password.",
            "that login link or saved login is no longer valid; log in with your password",
            "This app is not allowed to talk. Approve it again and allow talking.",
        ] {
            assert_eq!(refusal(m), Refusal::Invalid, "{m}");
        }
        for m in [
            "this account is disabled",
            "this account is waiting for an Admin to approve it",
            "This server uses protocol version 9 and your app uses 8. Update the app or the server.",
        ] {
            assert_eq!(refusal(m), Refusal::Blocked, "{m}");
        }
        for m in [
            "too many attempts; wait a minute and try again",
            "too many failed logins for this name; wait a quarter of an hour and try again",
            "this account already has 8 connections; close some first",
            "server error",
            "timed out waiting for login",
            "Login timed out. Try again.",
            "Too many attempts. Wait a minute and try again.",
            "the server is busy; try again in a moment",
            "this login was revoked or the account disabled while logging in",
            "something new",
        ] {
            assert_eq!(refusal(m), Refusal::ForNow, "{m}");
        }
    }

    /// A copy of the lists that opens with the account's key and does
    /// not read is told from one whose key is gone: only the second may
    /// be started again empty.
    #[test]
    fn lists_that_open_and_do_not_read_are_not_lists_whose_key_is_lost() {
        use super::{Lists, Vault, read_vault};
        let secret = hermod_e2ee::account::AccountSecret::generate();
        let vault = Vault {
            channels: vec!["Lobby".into()],
            ..Vault::default()
        };
        let sealed = secret.seal_vault(&serde_json::to_vec(&vault).unwrap());
        assert!(matches!(read_vault(&secret, &sealed), Lists::Read(v) if *v == vault));
        let other = hermod_e2ee::account::AccountSecret::generate();
        assert!(matches!(read_vault(&other, &sealed), Lists::NoKey));
        for not_lists in [&b"not lists"[..], br#"{"channels": "Lobby"}"#] {
            let sealed = secret.seal_vault(not_lists);
            assert!(matches!(read_vault(&secret, &sealed), Lists::Unread(_)));
        }
    }
}

#[cfg(test)]
mod share_pages {
    use super::*;

    #[test]
    fn share_only_through_the_published_home_page() {
        let mut doc: Discovery = serde_json::from_value(serde_json::json!({
            "domain":"example.org", "websocket":"wss://example.org/ws",
            "protocol":1, "web_login":true, "web":"https://ptt.example.org"
        }))
        .unwrap();
        let channel: hermod_proto::ChannelLink =
            "hermod://channel/example.net/Book%20club".parse().unwrap();
        let pages = WebPages::from_discovery(Some(&doc));
        assert_eq!(
            channel.share(pages.share.as_deref()),
            "https://ptt.example.org/open#channel/example.net/Book%20club"
        );
        doc.web_login = false;
        for d in [Some(&doc), None] {
            assert_eq!(
                channel.share(WebPages::from_discovery(d).share.as_deref()),
                channel.to_string()
            );
        }
    }
}
