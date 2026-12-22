//! What the user types in a terminal client, turned into what to do: the
//! terminal client, its one-shot commands and the terminal UI share it.

use crate::engine::{AccountAct, ReportAct, ReportForward, ReportPick, ReportRequest, ReportWho};
use crate::engine::{
    Command, ContactRequestInfo, Event, InvitationInfo, Moderate, ServerChannelAction, TalkMode,
    describe_status, invitation_text, volume_words,
};
use hermod_proto::{
    AdminRequest, BlockTarget, ChannelInfo, ClientMessage, ContactInfo, DeviceInfo, InviteInfo,
    InviteRequest, Retention, SecurityEvent, SecurityRequest, ServerRole, SignupMode, Status,
    Target, is_echo, moderation::Level,
};

/// A row of the conversation list.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Channel(ChannelInfo),
    Contact(ContactInfo),
}

impl Item {
    pub fn name(&self) -> &str {
        match self {
            Item::Channel(c) => &c.name,
            Item::Contact(c) => &c.name,
        }
    }

    pub fn target(&self) -> Target {
        match self {
            Item::Channel(c) => Target::Channel(c.name.clone()),
            Item::Contact(c) => Target::Contact(c.name.clone()),
        }
    }

    /// How the row reads, as in the desktop app's list.
    pub fn label(&self) -> String {
        self.label_for("")
    }

    /// The visible and spoken row for a signed-in account.
    pub fn label_for(&self, account: &str) -> String {
        match self {
            Item::Channel(c) => {
                // Public or private is said with its name.
                let kind = "channel";
                let muted = if c.muted { ", notifications muted" } else { "" };
                let mut staff = match c.level {
                    Some(level) => format!(", you are {}", level_article(level)),
                    None => String::new(),
                };
                // How this account stands there, where it is no full
                // member.
                if c.listener {
                    staff.push_str(", you are a Listener");
                }
                if let Some(until) = c.guest_until {
                    staff.push_str(&format!(", {}", crate::engine::guest_words(until)));
                }
                // For its admins: who waits to be let in.
                match c.asking {
                    0 => {}
                    1 => staff.push_str(", 1 request to join"),
                    n => staff.push_str(&format!(", {n} requests to join")),
                }
                format!(
                    "{}: {kind}{staff}, {}{muted}{}{}",
                    channel_spoken(c),
                    if c.disconnected {
                        // Nothing comes from it, and nobody is counted.
                        "disconnected".to_string()
                    } else if c.unreachable {
                        "cannot be reached".to_string()
                    } else {
                        crate::engine::describe_audience(c.can_hear, c.online)
                    },
                    if c.voice_muted { ", voice muted" } else { "" },
                    volume_words(c.volume, c.local_volume)
                ) + pin_words(c.pinned, c.local_pinned)
            }
            Item::Contact(c) if is_echo(&c.name) => {
                format!("{}: test contact, plays back what you say", c.name)
            }
            Item::Contact(c) => {
                let state = if c.local_account {
                    "not reachable: your account is local to this server".to_string()
                } else if c.unreachable {
                    "cannot be reached".to_string()
                } else if !c.mutual {
                    "request pending".to_string()
                } else if !c.online {
                    "offline".to_string()
                } else if c.status == Status::default() {
                    "online".to_string()
                } else {
                    format!("online, {}", describe_status(&c.status))
                };
                let verified = if c.verified { ", verified" } else { "" };
                let muted = if c.muted { ", notifications muted" } else { "" };
                let strangers = if c.strangers.is_empty() {
                    ""
                } else {
                    ", someone else is in this conversation"
                };
                let address = if c.address.is_empty() {
                    &c.name
                } else {
                    &c.address
                };
                let address = crate::engine::person_for(address, account);
                let name = match &c.display_name {
                    Some(shown) => format!("{shown} ({address})"),
                    None => address.to_owned(),
                };
                let name = if c.bot { format!("{name}, bot") } else { name };
                format!(
                    "{name}: contact, {state}{verified}{muted}{}{}{strangers}",
                    if c.voice_muted { ", voice muted" } else { "" },
                    volume_words(c.volume, c.local_volume)
                ) + pin_words(c.pinned, c.local_pinned)
            }
        }
    }
}

/// A channel in the list as it is said and shown, never with its sign
/// and always with its kind, so that two channels of one name are not
/// taken for each other:
///
/// * "test, public, this server only" and "test, private, made by Kim,
///   this server only" for channels that live on the account's own
///   server only;
/// * "test on example.org, public" and "test on example.org, private,
///   made by Kim" for channels that other servers can reach, on the
///   account's own server or another.
///
/// Who made a private channel is said once the app knows, and as
/// "made by you" for the account's own. A nickname the account gave the
/// channel comes first, with the rest after it: "Friends (test,
/// private, made by Kim, this server only)".
pub fn channel_spoken(c: &ChannelInfo) -> String {
    let (name, domain) = crate::engine::channel_parts(&c.name);
    let mut spoken = name.to_string();
    if !c.local
        && let Some(domain) = domain.or(c.on.as_deref())
    {
        spoken.push_str(&format!(" on {domain}"));
    }
    if c.private {
        spoken.push_str(", private");
        if let Some(maker) = c.maker_name.as_deref().or(c.maker.as_deref()) {
            spoken.push_str(&format!(", made by {maker}"));
        }
    } else {
        spoken.push_str(", public");
    }
    if c.local {
        spoken.push_str(", this server only");
    }
    match c.nickname.as_deref().filter(|n| !n.trim().is_empty()) {
        Some(nickname) => format!("{nickname} ({spoken})"),
        None => spoken,
    }
}

/// What the terminals say when someone chooses to leave a channel
/// ([`Event::Leaving`]), and the command a yes sends, if leaving is
/// what is asked. The only Owner gets the commands that hand the
/// channel over or delete it, and no yes.
pub fn leaving(info: &crate::engine::LeaveInfo) -> (Vec<String>, Option<Command>) {
    use crate::engine::LeaveKind;
    let channel = &info.channel;
    let leave = Command::Remove(Target::Channel(channel.clone()));
    match info.kind {
        LeaveKind::Leave | LeaveKind::LastPrivate => (vec![info.question.clone()], Some(leave)),
        LeaveKind::LastOwner => (
            vec![
                info.question.clone(),
                format!("To disconnect, type yes. To delete it, type channel delete {channel}."),
            ],
            Some(Command::SetConnected(
                Target::Channel(channel.clone()),
                false,
            )),
        ),
        // Nobody this device can see to hand it to: deleting is all.
        LeaveKind::HandOver if info.members.is_empty() => (
            vec![
                info.question.clone(),
                format!("To delete it, type channel delete {channel}."),
            ],
            None,
        ),
        LeaveKind::HandOver => {
            let names: Vec<&str> = info.members.iter().map(|m| m.name.as_str()).collect();
            (
                vec![
                    info.question.clone(),
                    format!(
                        "To offer ownership, type channel hand-over followed by their name and in {channel}. After they accept, you can leave. Eligible members: {}.",
                        names.join(", ")
                    ),
                    format!("To delete it, type channel delete {channel}."),
                ],
                None,
            )
        }
    }
}

/// What the terminals say of an event whatever they show: the lines it
/// reads as. Events that change what a terminal shows, or that it says
/// in its own words, give none here. `attached`: the terminal works the
/// Hermod running elsewhere on this computer.
pub fn event_lines(event: &Event, attached: bool) -> Vec<String> {
    match event {
        Event::Say(text) => vec![text.clone()],
        Event::Warning(text) => vec![format!("Warning: {text}")],
        Event::OwnStatus(status) => vec![format!("Your status: {}.", describe_status(status))],
        Event::Audience {
            conversation,
            hearers,
            online,
            strangers,
            disconnected,
            elsewhere,
        } => vec![audience_lines(
            conversation,
            hearers,
            *online,
            strangers,
            (disconnected, elsewhere),
        )],
        Event::ChannelLink {
            channel,
            link,
            private,
            about,
            app_link,
        } => vec![if let Some(app) = app_link {
            format!("Invite link to {channel}. {about} Whoever runs your server could change the page and use this link to join. Copy web link: {link}\nCopy app link: {app}\nPaste the app link into Hermod.")
        } else if *private {
            format!("Invite link to {channel}: {link} {about}")
        } else {
            format!("Link to {channel}: {link}")
        }],
        Event::ChannelLinks { lines, .. } => lines.clone(),
        Event::ContactLink { link, about } => vec![format!("Contact link: {link} {about}")],
        Event::PairTicket { ticket, about } => {
            vec![format!("Pairing ticket: {ticket}"), about.clone()]
        }
        Event::ContactLinks { lines, .. } => lines.clone(),
        Event::PublicChannels { lines, .. } => lines.clone(),
        // Each program asks it its own way.
        Event::Confirm { question, .. } => vec![question.clone()],
        Event::OwnershipOffered { channel, number, text } => vec![format!(
            "{text} Use channel accept {number} in {channel} or channel decline {number} in {channel}."
        )],
        Event::StaffClosure { number, question } => vec![format!(
            "{question} To confirm, type server confirm-closure {number}."
        )],
        Event::AccountReview { number, question } => vec![format!(
            "{question} To confirm, type account confirm {number}. To cancel, type account cancel."
        )],
        Event::EraseCopy { number, question } => vec![format!(
            "{question} To erase it, type channel erase-copy {number}."
        )],
        Event::Leaving(info) => leaving(info).0,
        // Each new request is said as it comes: the list only when asked.
        Event::JoinRequests {
            lines, asked: true, ..
        } => lines.clone(),
        Event::Retention {
            conversation,
            retention,
            changed: true,
        } => vec![format!(
            "The server now keeps {} of {}.",
            crate::engine::describe_retention(retention),
            crate::engine::target_name(conversation)
        )],
        Event::PasswordChanged => vec![crate::engine::PASSWORD_CHANGED.into()],
        Event::Keep {
            keep,
            changed: true,
            ..
        } => vec![crate::engine::keep_changed(keep)],
        Event::RecoveryKey { words } => vec![
            "Your recovery key. Write these twelve words down and keep them private; they get your account back without another device:".into(),
            words.expose().to_string(),
        ],
        Event::LinkRequested if attached => vec![
            "A new device wants to be linked. Link it in the program running Hermod, with the code the new device shows.".into(),
        ],
        Event::LinkRequested => vec![
            "A new device wants to be linked. Type account link followed by the code it shows."
                .into(),
        ],
        Event::SafetyWords {
            contact,
            member,
            words,
        } => {
            let group = if *member { "channel" } else { "contact" };
            let mut lines = vec![format!("Safety words with {contact}, in two rows.")];
            lines.extend(words.iter().map(|row| format!("{}.", row.line())));
            lines.push(format!(
                "Compare both rows with {contact}, who sees the same two rows in the same order. If they match, type {group} verify {contact}."
            ));
            lines
        }
        Event::KeysChanged {
            contact,
            verified: true,
            channel,
        } => {
            let group = if channel.is_some() { "channel" } else { "contact" };
            vec![format!(
                "{contact}'s audio is held until you type {group} accept {contact}, best after comparing safety words again with {group} words {contact}."
            )]
        }
        Event::Security(event) => vec![security_lines(event)],
        _ => Vec::new(),
    }
}

/// What a terminal says as the engine says talking is `on`, after it was
/// `was`. A turn is announced as it starts; its end only when this
/// terminal stopped it (`by_us`) or a script did, as the engine says why
/// itself otherwise. `script`: a script started or stopped it.
pub fn talking_said(
    was: bool,
    on: bool,
    by_us: bool,
    script: bool,
    to: Option<&Target>,
) -> Option<String> {
    let to = to.map_or("a conversation", crate::engine::target_name);
    match (was, on) {
        (false, true) if script => Some(format!("A script started talking to {to}.")),
        (false, true) => Some(format!("Talking to {to}.")),
        (true, false) if by_us || script => Some("Stopped talking.".into()),
        _ => None,
    }
}

/// What a terminal says at login to someone on the server's staff.
pub fn staff_greeting(role: ServerRole) -> &'static str {
    match role {
        ServerRole::Owner => {
            "You own this server: type server for its settings, accounts and reports, and help for the staff commands."
        }
        ServerRole::Admin => {
            "You are a server Admin: type server for its accounts, sign-ups and reports, and help for the staff commands."
        }
        ServerRole::Moderator => {
            "You are a server Moderator: type server reports for reports, server channels for its channels, and help for the staff commands."
        }
    }
}

/// "an Owner", "an Admin" or "a Moderator", of a channel's staff.
pub fn level_article(level: Level) -> &'static str {
    match level {
        Level::Owner => "an Owner",
        Level::Admin => "an Admin",
        Level::Moderator => "a Moderator",
    }
}

/// "Owner", "Admin" or "Moderator", a channel's role as people read it.
/// [`Level::name`] is the word typed and sent.
pub fn level_word(level: Level) -> &'static str {
    match level {
        Level::Owner => "Owner",
        Level::Admin => "Admin",
        Level::Moderator => "Moderator",
    }
}

/// "Owner", "Admin" or "Moderator", a server role as people read it.
/// [`ServerRole::name`] is the word typed and sent.
pub fn role_word(role: ServerRole) -> &'static str {
    match role {
        ServerRole::Owner => "Owner",
        ServerRole::Admin => "Admin",
        ServerRole::Moderator => "Moderator",
    }
}

/// What a terminal says of the server's admin state ([`Event::Admin`]),
/// as far as `role` lets this account see it: news of who waits for an
/// account or a bot's mark and of new reports, each once (`seen` keeps
/// what was told), or all of it when the user asked (`show`). Nothing for
/// other events.
pub fn admin_lines(
    show: bool,
    seen: &mut std::collections::HashSet<String>,
    role: Option<ServerRole>,
    event: &Event,
) -> Vec<String> {
    let Event::Admin {
        pending,
        accounts,
        bots,
        settings,
        reports,
        report_numbers,
        more_reports,
        blocked_names,
        ..
    } = event
    else {
        return Vec::new();
    };
    let admin = role >= Some(ServerRole::Admin);
    let mut lines = Vec::new();
    for p in pending.iter().filter(|_| admin) {
        if seen.insert(p.name.clone()) && !show {
            let note = if p.note.is_empty() {
                String::new()
            } else {
                format!(": {}", p.note)
            };
            let verified = if p.verified_at.is_some() {
                ", email verified"
            } else {
                ""
            };
            lines.push(format!(
                "{} asks for an account{verified}{note}. Type server approve {} or server reject {}.",
                p.name, p.name, p.name
            ));
        }
    }
    for b in bots.iter().filter(|_| admin) {
        if seen.insert(format!("bot {}", b.name)) && !show {
            lines.push(bot_request_line(b));
        }
    }
    for (n, r) in reports.iter().enumerate() {
        if seen.insert(format!("report {}", r.id)) && !show {
            let number = report_number(report_numbers, n);
            lines.push(format!(
                "New report {number} about {}. Type server report {number} to read it.",
                about_words(&r.about)
            ));
        }
    }
    if show {
        if admin {
            lines.extend(settings_lines(settings));
            if pending.is_empty() {
                lines.push("No sign-up requests.".into());
            }
            for p in pending {
                let note = if p.note.is_empty() {
                    String::new()
                } else {
                    format!(", saying: {}", p.note)
                };
                let verified = if p.verified_at.is_some() {
                    ", email verified"
                } else {
                    ""
                };
                lines.push(format!("Waiting: {}{verified}{note}.", p.name));
            }
            lines.extend(bots.iter().map(bot_request_line));
            lines.push(accounts_line(accounts));
            lines.push(if blocked_names.is_empty() {
                "No channel names are blocked.".into()
            } else {
                format!("Blocked channel names: {}.", blocked_names.join(", "))
            });
        }
        lines.extend(report_lines(reports, report_numbers, *more_reports));
    }
    lines
}

/// Who made a report: their address, or "someone on example.net, who is
/// not named," for one another server passed on without it.
fn reporter(r: &hermod_proto::CaseDetail) -> String {
    match (&r.forwarded_by, r.from.is_empty()) {
        (Some(by), true) => format!("someone on {by}, who is not named,"),
        _ => r.from.clone(),
    }
}

/// The number a device gave report `n` of a list, or its place in the
/// list if it gave none.
fn report_number(numbers: &[u32], n: usize) -> u32 {
    numbers.get(n).copied().unwrap_or(n as u32 + 1)
}

/// Whom or what a report is about, in words: an address, "the channel
/// #Lobby@example.org" or "a private channel".
pub fn about_words(about: &hermod_proto::CaseSubject) -> String {
    use hermod_proto::CaseSubject;
    match about {
        CaseSubject::Person { address } => address.clone(),
        CaseSubject::Channel { address } => format!("the channel {address}"),
        CaseSubject::PrivateChannel {} => "a private channel".into(),
    }
}

fn report_servers(r: &hermod_proto::CaseDetail) -> Option<String> {
    if let Some(by) = &r.forwarded_by {
        return Some(format!("Passed on by {by}."));
    }
    if let Some(to) = &r.passed_to {
        return Some(format!("Passed on to {to}."));
    }
    let other = r.destination.as_ref()?;
    Some(format!(
        "{other} is another server; the reporter {}",
        match (r.summary.forward, r.forward_with_name, r.forward_note) {
            (false, _, _) => "does not allow passing it on.",
            (true, false, false) => "allows passing it on, without their name or their note.",
            (true, false, true) => "allows passing it on, with their note and without their name.",
            (true, true, false) => "allows passing it on, with their name and without their note.",
            (true, true, true) => "allows passing it on, with their name and their note.",
        }
    ))
}

/// The reports waiting, a line each with its number, for server staff.
/// `numbers` are the device's numbers for them, and `more` how many the
/// server did not send.
pub fn report_lines(
    reports: &[hermod_proto::CaseSummary],
    numbers: &[u32],
    more: u32,
) -> Vec<String> {
    if reports.is_empty() && more == 0 {
        return vec!["No reports are waiting.".into()];
    }
    let mut lines = vec![format!(
        "{} waiting. What a report holds is what its reporter copied, not proof of what was said.",
        match reports.len() + more as usize {
            1 => "1 report".to_string(),
            n => format!("{n} reports"),
        }
    )];
    lines.extend(all_report_lines(reports, numbers));
    if more > 0 {
        lines.push(format!(
            "{more} more did not fit here. Open Reports on the staff web page to read them."
        ));
    }
    lines.push(
        "Type server report and a report's number to read it in full. Type server resolve, its number, then acted, no-action or false once it is dealt with; server delete-report and its number deletes it."
            .into(),
    );
    if reports.iter().any(|r| r.forward) {
        lines.push(
            "Type server forward and a report's number to pass it on to the other server's Admins."
                .into(),
        );
    }
    lines
}

/// The queue cannot contain reporter details or evidence.
pub fn all_report_lines(reports: &[hermod_proto::CaseSummary], numbers: &[u32]) -> Vec<String> {
    reports
        .iter()
        .enumerate()
        .map(|(n, r)| {
            format!(
                "Report {}, {}: {}. About {}. {}",
                report_number(numbers, n),
                crate::history::when(r.at),
                r.category.label(),
                about_words(&r.about),
                if r.forward {
                    "Passing on allowed."
                } else {
                    "No permission to pass it on."
                }
            )
        })
        .collect()
}

pub fn report_in_full(r: &hermod_proto::CaseDetail, number: u32) -> Vec<String> {
    let mut lines = vec![
        format!(
            "Report {number}, {}, from {}",
            crate::history::when_full(r.summary.at),
            reporter(r).trim_end_matches(',')
        ),
        format!("About: {}", about_words(&r.summary.about)),
        format!("What happened: {}", r.summary.category.label()),
    ];
    match r.items.len() {
        0 => lines.push("No items.".into()),
        n => lines.push(format!(
            "{}, as the reporter copied them. They are not proof of what was said:",
            crate::engine::items_words(n)
        )),
    }
    let mut recordings = false;
    for item in &r.items {
        let recording = match &item.kind {
            hermod_proto::ReportedKind::Voice { kept_audio: 0, .. } => "no recording".to_string(),
            hermod_proto::ReportedKind::Voice { kept_audio, .. } => {
                recordings = true;
                format!(
                    "recording kept on the server, {} kilobytes",
                    kept_audio.div_ceil(1024)
                )
            }
            _ => String::new(),
        };
        lines.push(crate::engine::item_line(&item.from, item, &recording));
    }
    if !r.note.is_empty() {
        lines.push(format!("The reporter's note: {}", r.note));
    }
    if let Some(servers) = report_servers(r) {
        lines.push(servers);
    }
    if recordings {
        lines.push("To download a recording, open the report on the staff web page.".into());
    }
    if r.revision.is_some() {
        if r.summary.state == hermod_proto::ReportState::Open {
            lines.push(format!("Type server case-suspend {number} REASON to suspend the reported channel, or server case-delete {number} to delete the channel."));
        }
        lines.push(format!(
            "Type server case-lift {number} to lift a suspension authorized by this case."
        ));
    }
    lines
}

/// The server's channels, as staff see them: a line each.
pub fn server_channel_lines(channels: &[hermod_proto::ServerChannel]) -> Vec<String> {
    if channels.is_empty() {
        return vec!["The server has no public channels.".into()];
    }
    let mut lines = vec![match channels.len() {
        1 => "1 channel on the server:".to_string(),
        n => format!("{n} channels on the server:"),
    }];
    lines.extend(channels.iter().map(server_channel_line));
    lines.push(
        "For a listed public channel, type server delete CHANNEL, server channel-suspend CHANNEL or server channel-unsuspend CHANNEL. Refresh the list before another change.".into(),
    );
    lines
}

/// One public channel, without a routing handle.
pub fn server_channel_line(c: &hermod_proto::ServerChannel) -> String {
    let mut line = format!("{}:", c.name);
    if c.owners.is_empty() {
        line.push_str(" no Owners;");
    } else {
        line.push_str(&format!(" Owners {};", c.owners.join(", ")));
    }
    line.push_str(&format!(
        " {} member{}{}, {} online now",
        c.members,
        if c.members == 1 { "" } else { "s" },
        // Its own number, where the server's admins gave it one.
        match c.members_most {
            Some(0) => " with no limit".to_string(),
            Some(most) => format!(" of at most {most}"),
            None => String::new(),
        },
        c.online
    ));
    if c.delisted {
        line.push_str(", hidden from the directory");
    }
    if c.joins_locked {
        line.push_str(", joins locked");
    }
    for (index, hold) in c.suspensions.iter().enumerate() {
        line.push_str(&format!(
            ", suspension {}{}",
            index + 1,
            if hold.inherited {
                " from the Owner's account"
            } else {
                ""
            }
        ));
    }
    line.push('.');
    line
}

/// The list of this account's devices, as a terminal shows it when asked.
pub fn devices_shown(devices: &[DeviceInfo]) -> Vec<String> {
    let mut lines = vec![device_lines(devices)];
    if devices.iter().any(|d| !d.this_device) {
        lines.push("To log one out, type account logout-device and its number.".into());
    }
    lines
}

/// The answer a command sent from a terminal asks for, for that terminal
/// to show when it comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Devices,
    Invites,
}

pub fn asked(command: &Command) -> Option<Asked> {
    match command {
        Command::Send(
            ClientMessage::ListDevices | ClientMessage::ForgetDevice { device: Some(_) },
        ) => Some(Asked::Devices),
        Command::Send(ClientMessage::Invite { .. }) => Some(Asked::Invites),
        _ => None,
    }
}

/// What waits, where, one line each: missed voice messages to be played
/// and new messages to be read, as the engine last counted them.
pub fn missed_lines(missed: &[(Target, u32)], unread: &[(Target, u32)]) -> Vec<String> {
    if missed.is_empty() && unread.is_empty() {
        return vec!["No missed voice messages and no new messages.".into()];
    }
    let plural = |n: u32| if n == 1 { "" } else { "s" };
    let name = |target| crate::engine::printable(crate::engine::target_name(target));
    missed
        .iter()
        .map(|(target, n)| format!("{}: {n} missed voice message{}.", name(target), plural(*n)))
        .chain(
            unread
                .iter()
                .map(|(target, n)| format!("{}: {n} new message{}.", name(target), plural(*n))),
        )
        .collect()
}

/// Whether what comes in `conversation` is read out as it comes: not
/// for a muted conversation, nor one whose reading aloud is off.
pub fn shows_live(items: &[Item], conversation: &Target) -> bool {
    items
        .iter()
        .find(|i| &i.target() == conversation)
        .is_none_or(|i| match i {
            Item::Channel(c) => !c.muted && c.read_aloud != Some(false),
            Item::Contact(c) => !c.muted && c.read_aloud != Some(false),
        })
}

/// Whether a word is a whole address, such as name@example.org, rather
/// than a command.
pub fn is_address(word: &str) -> bool {
    !word.contains(|c: char| c.is_whitespace() || c == ':' || c == '/')
        && word.split_once('@').is_some_and(|(name, domain)| {
            !name.is_empty() && !domain.is_empty() && !domain.contains('@')
        })
}

/// The address for a new account: as typed, or a bare name on the domain
/// of the invitation. Says what is wrong otherwise.
pub fn complete_address(text: &str, domain: Option<&str>) -> Result<String, String> {
    let text = text.trim();
    let address = match domain {
        Some(domain) if !text.is_empty() && !text.contains('@') => format!("{text}@{domain}"),
        _ => text.to_string(),
    };
    if !is_address(&address) {
        return Err(match domain {
            Some(domain) => {
                format!("Type a name for your new account, or a full address ending in @{domain}.")
            }
            None => "Type the address to make, such as name@example.org.".to_string(),
        });
    }
    if let Some(domain) = domain
        && hermod_proto::split_address(&address)
            .1
            .is_some_and(|d| !d.eq_ignore_ascii_case(domain))
    {
        return Err(format!(
            "The invite is for {domain}, so the address must end in @{domain}."
        ));
    }
    Ok(address)
}

/// A terminal collects these values at a separate hidden prompt, never
/// in a command, shell argument, or the control socket.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MailInput {
    Change,
    Check,
    Test,
    StopReset,
    StopClosure,
    Approve,
}
impl MailInput {
    pub fn prompt(self) -> Option<&'static str> {
        match self {
            Self::Change | Self::Test => Some("Email address"),
            Self::Check => Some("Six-digit email code"),
            _ => None,
        }
    }
    pub fn answer(
        self,
        typed: String,
        pending: &[hermod_proto::email::Pending],
    ) -> Result<Command, &'static str> {
        use hermod_proto::email::{Kind, Request};
        let request = match self {
            Self::Change => Request::Change { email: typed },
            Self::Check => Request::VerifyChange { code: typed },
            Self::Test => Request::Test { email: typed },
            _ => {
                let kind = if self == Self::StopClosure {
                    Kind::Closure
                } else {
                    Kind::Reset
                };
                let op = pending
                    .iter()
                    .find(|p| p.kind == kind)
                    .ok_or("Type account email to check for pending requests.")?;
                let id = op.id.clone();
                if self == Self::Approve {
                    if op.applies_at.is_none() {
                        return Err("No new password is waiting yet.");
                    }
                    Request::ApproveReset { id }
                } else {
                    Request::Stop { kind, id }
                }
            }
        };
        Ok(Command::Email(request))
    }
}

pub fn mail_update(
    event: &hermod_proto::email::Event,
    pending: &mut Vec<hermod_proto::email::Pending>,
) -> String {
    use hermod_proto::email::Event;
    let mut words = crate::engine::email::describe(event);
    match event {
        Event::Notice { pending: p } => {
            pending.retain(|q| q.kind != p.kind);
            pending.push(p.clone());
        }
        Event::Status { status } => pending.clone_from(&status.pending),
        Event::Changed { .. } => pending.retain(|p| p.kind == hermod_proto::email::Kind::Closure),
        Event::ChangeCode => {
            words.push_str(" Type account email verify, or account email change to send again.")
        }
        _ => {}
    }
    for p in pending {
        match p.kind {
            hermod_proto::email::Kind::Reset => {
                words.push_str(" Type account email stop reset.");
                if p.applies_at.is_some() {
                    words.push_str(" To approve it now, type account email approve.");
                }
            }
            hermod_proto::email::Kind::Closure => {
                words.push_str(" Type account email stop deletion.")
            }
        }
    }
    words
}

fn mail_setting(args: &str) -> Input {
    use hermod_proto::email::{Change, MAX_WAIT_SECONDS, Request};
    let (key, value) = split_word(args);
    let mut change = Change::default();
    match (key.as_str(),value.trim()){
        ("","")=>return Input::Engine(Command::Email(Request::Policy)),
        ("test","")=>return Input::Mail(MailInput::Test),
        ("require",v@("on"|"off"))=>change.require=Some(v=="on"),
        ("reset",v@("on"|"off"))=>change.password_reset=Some(v=="on"),
        ("wait",v) if v.parse::<u32>().is_ok_and(|n|n<=MAX_WAIT_SECONDS)=>change.wait_seconds=v.parse().ok(),
        ("limit",v) if v.parse::<u32>().is_ok_and(|n|n>0)=>change.accounts_per_address=v.parse().ok(),
        _=>return Input::Say("Type server email, or add require on/off, reset on/off, wait SECONDS, limit COUNT, or test.".into())
    }
    Input::Engine(Command::Email(Request::Set { change }))
}

/// What a line asks for.
#[derive(Debug)]
pub enum Input {
    Mail(MailInput),
    /// Start talking to the chosen conversation, or stop if talking.
    Toggle,
    /// Choose a conversation and start talking to it.
    TalkTo(Target),
    Stop,
    Go(Target),
    /// The conversations, numbered; with `unread_only`, only those with
    /// anything unread or missed, keeping their numbers.
    List {
        unread_only: bool,
    },
    Help,
    /// Straight to the engine.
    Engine(Command),
    /// To the engine once the user types yes to the question.
    Confirm(Command, String),
    /// Ask the server for its admin state and show it.
    AdminShow,
    /// Show what a server says about itself: the one named (an address
    /// or a domain), or, when empty, the account's own.
    AboutServer(String),
    /// Say how many turns wait to be played, where.
    Missed,
    Log(crate::logs::Level),
    /// The sounds command, with what followed it.
    Sounds(String),
    /// The invitations command, with what followed it.
    Invitations(String),
    /// The contact requests command, with what followed it.
    ContactRequests(String),
    /// The requests command, with what followed it: contact requests
    /// and channel invites in one list.
    Requests(String),
    /// The audio group, with what followed it: see [`audio`].
    Audio(String),
    /// The settings command (`settings list`, `get NAME`, `set NAME VALUE`).
    Settings(crate::settings::Ask),
    /// Answer an item of the history last shown (`history reply N TEXT`).
    Reply {
        item: Pick,
        text: String,
    },
    /// Show the message an item of the history last shown answers
    /// (`history original N`).
    Original(Pick),
    /// Play a voice message of the history last shown (`history play
    /// N`): [`play_item`] makes the command.
    PlayItem(Pick),
    /// React to an item of the history last shown, or take the reaction
    /// back if it is there (`history react N EMOJI`).
    React {
        item: Pick,
        emoji: String,
    },
    /// Report whoever sent an item of the history last shown to the
    /// server's admins, with the items named
    /// (`history report N [N ...]`): [`report_items`] makes it.
    ReportItems {
        items: Vec<Pick>,
        options: ReportOptions,
    },
    /// Delete an item of the history last shown from this device, or with
    /// `everywhere` for everyone (`history delete N [everyone]`).
    DeleteItem {
        item: Pick,
        everywhere: bool,
    },
    /// Log out for good on this computer.
    Logout,
    /// Ask for the current and the new password, unseen, and change it.
    ChangePassword,
    /// Forget the device with this number in the last list of devices
    /// (`account devices`), after asking.
    ForgetDevice(usize),
    /// Ask for a link, unseen, and open it: a channel link adds the
    /// channel; a login link or invitation says what it is for.
    PasteLink,
    Login,
    Quit,
    /// Say whether talking is on, and where talking goes (`talk status`).
    TalkStatus,
    /// Something to tell the user instead.
    Say(String),
}

/// Talking as the engine last told it: for `talk status`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TalkState {
    /// The conversation of the turn on, if one is.
    pub talking_to: Option<Target>,
    pub mode: TalkMode,
    pub selected: Option<Target>,
    pub last_heard: Option<Target>,
    /// The channel the push-to-talk key talks to now in place of the
    /// selected conversation, while the account scans or talks back.
    pub held: Option<Target>,
}

impl TalkState {
    /// Where the push-to-talk key talks, with `current` selected in the
    /// app: a held channel first, then whoever talked last in reply
    /// mode, then the selected conversation.
    pub fn key_target(&self, current: Option<&Target>) -> Option<Target> {
        self.held.clone().or_else(|| match self.mode {
            TalkMode::LastHeard => self.last_heard.clone().or(current.cloned()),
            TalkMode::Selected => current.cloned(),
        })
    }

    /// Takes in what an engine event says about talking.
    pub fn event(&mut self, event: &Event) {
        match event {
            Event::Talking { on, to, .. } => {
                self.talking_to = if *on { to.clone() } else { None };
            }
            Event::TalkTargets {
                mode,
                selected,
                last_heard,
                held,
            } => {
                self.mode = *mode;
                self.selected = selected.clone();
                self.last_heard = last_heard.clone();
                self.held = held.clone();
            }
            Event::Reconnecting | Event::Closed(_) => self.talking_to = None,
            _ => {}
        }
    }

    /// One line each, `name: value`, for people and scripts alike.
    pub fn describe(&self, connected: bool) -> String {
        let name = |t: &Option<Target>| {
            t.as_ref().map_or("none".to_string(), |t| {
                crate::engine::target_name(t).to_string()
            })
        };
        let held = match &self.held {
            Some(t) => format!("\nheld: {}", crate::engine::target_name(t)),
            None => String::new(),
        };
        format!(
            "connected: {}\ntalking: {}\nmode: {}\nselected: {}\nlast heard: {}{held}",
            if connected { "yes" } else { "no" },
            self.talking_to
                .as_ref()
                .map_or("no".to_string(), |t| crate::engine::target_name(t)
                    .to_string()),
            match self.mode {
                TalkMode::Selected => "selected",
                TalkMode::LastHeard => "reply",
            },
            name(&self.selected),
            name(&self.last_heard),
        )
    }
}

/// Which item of the history `history reply` and `history original` mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// Its number in the history last shown, from 1.
    Number(usize),
    /// The newest message that came from someone else.
    Last,
}

impl Pick {
    /// The item meant, from the history last shown, oldest first: the
    /// numbers are those it was listed with.
    pub fn of<'a>(
        &self,
        shown: &'a [crate::history::HistoryItem],
    ) -> Result<&'a crate::history::HistoryItem, String> {
        if shown.is_empty() {
            return Err("Show the conversation's history first: type history.".into());
        }
        match self {
            Pick::Number(n) => n
                .checked_sub(1)
                .and_then(|i| shown.get(i))
                .ok_or_else(|| format!("The history shown has items 1 to {}.", shown.len())),
            Pick::Last => shown
                .iter()
                .rev()
                .find(|i| !i.own && matches!(i.kind, crate::history::ItemKind::Text { .. }))
                .ok_or_else(|| "No message from someone else is in the history shown.".into()),
        }
    }
}

/// `history reply N TEXT` and `history original N`.
fn history_item(sub: &str, args: &str) -> Input {
    let (which, text) = split_word(args);
    let pick = match which.as_str() {
        "last" => Some(Pick::Last),
        n => n.parse().ok().filter(|n| *n > 0).map(Pick::Number),
    };
    match (sub, pick) {
        ("reply", Some(item)) if !text.is_empty() => Input::Reply {
            item,
            text: text.to_string(),
        },
        ("reply", _) => Input::Say(
            "Type history reply, the number of the message in the history shown (or last), then your answer."
                .into(),
        ),
        ("react", Some(item)) if !text.is_empty() => Input::React {
            item,
            emoji: text.to_string(),
        },
        ("delete", Some(item)) if text.is_empty() => Input::DeleteItem {
            item,
            everywhere: false,
        },
        ("delete", Some(item))
            if matches!(
                text.to_lowercase().as_str(),
                "everyone" | "everywhere" | "for everyone" | "all"
            ) =>
        {
            Input::DeleteItem {
                item,
                everywhere: true,
            }
        }
        ("delete", _) => Input::Say(
            "Type history delete and the number of the item in the history shown (or last) to delete it from this device; add everyone to delete it for everyone."
                .into(),
        ),
        ("react", _) => Input::Say(
            "Type history react, the number of the item in the history shown (or last), then an emoji or a short word. The same again takes it back."
                .into(),
        ),
        ("play", Some(Pick::Number(n))) if text.is_empty() => Input::PlayItem(Pick::Number(n)),
        ("play", _) => Input::Say(
            "Type history play and the number of a voice message in the history shown. It is downloaded first if it is not on this device. Type play stop to stop it."
                .into(),
        ),
        (_, Some(item)) if text.is_empty() => Input::Original(item),
        _ => Input::Say(
            "Type history original and the number of the reply in the history shown (or last)."
                .into(),
        ),
    }
}

/// `history emoji WORDS`: the emoji whose names hold the words, each with
/// its short codes, to type in a message or a reaction.
pub fn emoji_lines(words: &str) -> String {
    if words.trim().is_empty() {
        return "Type history emoji and a word, such as history emoji heart. Short codes such as :thumbsup: become emoji in messages and reactions.".into();
    }
    let found = crate::emoji::search(words);
    if found.is_empty() {
        return format!("No emoji is called {}.", words.trim());
    }
    found
        .iter()
        .map(|e| {
            let codes: Vec<String> = e.shortcodes().map(|c| format!(":{c}:")).collect();
            if codes.is_empty() {
                crate::emoji::described(e)
            } else {
                format!("{} ({})", crate::emoji::described(e), codes.join(", "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What can follow a report command, in any order, the note last: `as`
/// and what happened, `pass-on`, `named`, `with-note`, `no-recordings`, and
/// `note` with the reporter's own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportOptions {
    /// Leave out the channel welcome message.
    pub omit_welcome: bool,
    /// What happened, if it was said.
    pub category: Option<hermod_proto::ReportCategory>,
    /// Whether the admins may pass the report on to another
    /// server's: they may not, unless `pass-on`, `named` or `with-note`
    /// says otherwise.
    pub forward: ReportForward,
    /// `with-note`: if it is passed on, the note goes too.
    pub forward_note: bool,
    /// Recordings of voice messages go with it: not after
    /// `no-recordings`.
    pub audio: bool,
    /// `admins`: it also goes to the staff of the channel it happened
    /// in. `admins-named`: with the reporter's address.
    pub channel_staff: bool,
    pub channel_staff_named: bool,
    /// `block`: whoever it is about is blocked too, once it is sent.
    pub block: bool,
    pub note: String,
}

impl Default for ReportOptions {
    fn default() -> Self {
        ReportOptions {
            omit_welcome: false,
            category: None,
            forward: ReportForward::default(),
            forward_note: false,
            audio: true,
            channel_staff: false,
            channel_staff_named: false,
            block: false,
            note: String::new(),
        }
    }
}

/// How the report commands read, after what each names.
pub const REPORT_OPTIONS: &str = "Add as and what happened: spam, harassment, hate, sexual, impersonation, illegal or other. Add note and your own words, last. When the person, the channel or the conversation is on another server, the report stays on your server unless you say otherwise: add pass-on to let your server's Admins pass it on to that server's, without your name and without your note, named to let them pass it on with your name, and with-note to let them pass it on with your note. Add no-recordings to leave the recordings of voice messages out. Channel reports include the welcome message if available. Add no-welcome to omit it. For someone in a channel, add admins to send the words, without recordings and without your name, to the channel's Admins too, or admins-named to send them with your name. Add block to block the person too, once the report is sent. You read the report before anything is sent.";

/// What a terminal says before a report is sent, after showing it.
pub const REPORT_ASK: &str = "Type yes to send it. Anything else cancels, and nothing is sent.";

/// What a terminal says when a report shown was not sent.
pub const REPORT_NOT_SENT: &str = "The report was not sent.";

/// What a terminal shows of a report before it is sent: `text` is the
/// report in words ([`crate::engine::Event::ReportReview`]).
pub fn review_lines(text: &str) -> Vec<String> {
    let mut lines = vec!["This will be sent:".to_string()];
    lines.extend(text.lines().map(str::to_string));
    lines.push(REPORT_ASK.into());
    lines
}

/// How many channels of one kind the account has made and still has on
/// its server, beside how many it may have: `kind` is "Private" or
/// "Public".
pub fn channel_pool_line(kind: &str, pool: &hermod_proto::ChannelPool) -> String {
    let (used, most) = (pool.used, pool.most);
    if !pool.allowed {
        return format!("{kind} channels: you cannot create them on this server.");
    }
    match most {
        0 => format!("{kind} channels: {used} used, with no limit."),
        _ if used >= most => format!(
            "{kind} channels: {used} of {most} used. That is the most this server allows one account. Deleting one frees a slot."
        ),
        _ => format!("{kind} channels: {used} of {most} used."),
    }
}

/// The lines of [`crate::engine::Event::ChannelLimits`]: the private
/// channels first, then the public ones.
pub fn channel_limit_lines(
    public: &hermod_proto::ChannelPool,
    private: &hermod_proto::ChannelPool,
) -> Vec<String> {
    vec![
        channel_pool_line("Private", private),
        channel_pool_line("Public", public),
    ]
}

/// What a terminal shows of the reports this account sent: the engine's
/// lines ([`crate::engine::Event::SentReports`]) and how to take one
/// back.
pub fn sent_report_lines(lines: Vec<String>) -> Vec<String> {
    if lines.is_empty() {
        return vec!["Your server holds no report from you.".into()];
    }
    let mut lines = lines;
    lines.push(
        "A report that reads received can be taken back: type account reports withdraw and its number."
            .into(),
    );
    lines
}

/// What a terminal shows of the reports that were not sent
/// ([`crate::engine::Event::ReportDrafts`]) and how to send or delete
/// one.
pub fn report_draft_lines(drafts: &[crate::engine::ReportDraftShown]) -> Vec<String> {
    if drafts.is_empty() {
        return vec!["No report drafts on this device.".into()];
    }
    let mut lines: Vec<String> = drafts.iter().map(|d| d.line.clone()).collect();
    lines.push(
        "Type account reports draft and a draft's number to read it and send it, or account reports draft delete and its number to delete it."
            .into(),
    );
    lines
}

#[test]
fn a_channel_report_can_exclude_its_welcome() {
    let (name, options) = report_options("Den no-welcome").unwrap();
    assert_eq!(name, "Den");
    assert!(options.omit_welcome);
    assert!(!report_options("Den").unwrap().1.omit_welcome);
}

/// Splits what follows a report command into what it names (the words
/// before the first option) and its options.
fn report_options(args: &str) -> Result<(String, ReportOptions), String> {
    const WORDS: [&str; 10] = [
        "no-welcome",
        "as",
        "pass-on",
        "named",
        "with-note",
        "no-recordings",
        "admins",
        "admins-named",
        "block",
        "note",
    ];
    let mut options = ReportOptions::default();
    let mut named = Vec::new();
    let mut rest = args.trim();
    let mut started = false;
    while !rest.is_empty() {
        let (word, after) = split_word(rest);
        if !started && !WORDS.contains(&word.as_str()) {
            named.push(rest.split_whitespace().next().unwrap_or_default());
            rest = after;
            continue;
        }
        started = true;
        rest = after;
        match word.as_str() {
            "as" => {
                let (what, after) = split_word(rest);
                options.category = Some(
                    hermod_proto::ReportCategory::named(&what).ok_or(
                        "After as, say what happened: spam, harassment, hate, sexual, impersonation, illegal or other.",
                    )?,
                );
                rest = after;
            }
            "pass-on" => {
                if options.forward == ReportForward::No {
                    options.forward = ReportForward::Allowed;
                }
            }
            "named" => options.forward = ReportForward::WithName,
            "with-note" => options.forward_note = true,
            "no-welcome" => options.omit_welcome = true,
            "no-recordings" => options.audio = false,
            "admins" => options.channel_staff = true,
            "admins-named" => {
                options.channel_staff = true;
                options.channel_staff_named = true;
            }
            "block" => options.block = true,
            "note" => {
                options.note = rest.to_string();
                break;
            }
            other => {
                return Err(format!("{other} is not part of a report. {REPORT_OPTIONS}"));
            }
        }
    }
    // A note that may go with it means the report may be passed on.
    if options.forward_note && options.forward == ReportForward::No {
        options.forward = ReportForward::Allowed;
    }
    Ok((named.join(" "), options))
}

/// A report about `about` with `options`, to be read before it is sent.
fn review(about: ReportWho, conversation: Option<Target>, options: ReportOptions) -> ReportRequest {
    ReportRequest {
        category: options.category,
        note: options.note,
        forward: options.forward,
        forward_note: options.forward_note,
        channel_staff: options.channel_staff,
        channel_staff_named: options.channel_staff_named,
        block: options.block,
        ..ReportRequest::about(about, conversation)
    }
}

/// `history report N [N ...]`: the items to report and how.
fn history_report(args: &str) -> Input {
    let usage = || {
        Input::Say(format!(
            "Type history report and the number of an item in the history shown, or last. It reports whoever sent it, with that item and up to 4 earlier ones of theirs from the day before it. With several numbers, exactly those items go. {REPORT_OPTIONS}"
        ))
    };
    let (named, options) = match report_options(args) {
        Ok(read) => read,
        Err(problem) => return Input::Say(problem),
    };
    let items: Option<Vec<Pick>> = named
        .split_whitespace()
        .map(|word| match word.to_lowercase().as_str() {
            "last" => Some(Pick::Last),
            n => n.parse().ok().filter(|n| *n > 0).map(Pick::Number),
        })
        .collect();
    match items {
        Some(items) if !items.is_empty() => Input::ReportItems { items, options },
        _ => usage(),
    }
}

/// `history report N [N ...]`: the report of whoever sent the first of
/// `found`, items of the history `shown` of `to`. One item brings up to
/// 4 earlier ones of its sender with it; several go exactly as named.
/// Their words are copied out as plain text, never the signed messages.
pub fn report_items(
    to: Option<Target>,
    shown: &[crate::history::HistoryItem],
    found: Vec<Result<&crate::history::HistoryItem, String>>,
    options: ReportOptions,
) -> Result<Command, String> {
    let found: Vec<&crate::history::HistoryItem> = found.into_iter().collect::<Result<_, _>>()?;
    let to = to.ok_or("Show the conversation's history first: type history.")?;
    let first = *found.first().ok_or("Say which item to report.")?;
    if first.own {
        return Err("That one is yours.".into());
    }
    if first.from.is_empty() {
        return Err("That one is a note from the app, not from a person.".into());
    }
    let ids: Vec<i64> = match found.as_slice() {
        [one] => crate::engine::listed_for(shown, one.id, 10)
            .into_iter()
            .filter(|(_, ticked)| *ticked)
            .map(|(item, _)| item.id)
            .collect(),
        // In the order they were said.
        several => shown
            .iter()
            .filter(|i| several.iter().any(|f| f.id == i.id) && !i.from.is_empty())
            .map(|i| i.id)
            .collect(),
    };
    let audio = options.audio;
    let mut request = review(ReportWho::Person(first.from.clone()), Some(to), options);
    request.items = ids
        .into_iter()
        .map(|item| ReportPick { item, audio })
        .collect();
    Ok(Command::ReportReview(request))
}

/// `history delete N [everyone]`: the command deleting item `found` of the
/// history of `to`. For everyone it is one's own, or anyone's for a
/// channel's staff (`staff`), and asked about first.
pub fn delete_item(
    to: Option<Target>,
    found: Result<&crate::history::HistoryItem, String>,
    everywhere: bool,
    staff: bool,
) -> Input {
    let found = match found {
        Ok(found) => found,
        Err(e) => return Input::Say(e),
    };
    let Some(conversation) = to else {
        return Input::Say("Show the conversation's history first: type history.".into());
    };
    let command = Command::DeleteItem {
        conversation: conversation.clone(),
        id: found.id,
        everywhere,
    };
    if !everywhere {
        return Input::Engine(command);
    }
    if !found.own && !(staff && matches!(conversation, Target::Channel(_))) {
        return Input::Say(
            "Only its sender, or a channel's staff, can delete it for everyone.".into(),
        );
    }
    Input::Confirm(
        command,
        "Delete this for everyone? The server deletes it, and others' devices stop showing it."
            .into(),
    )
}

/// `history react N EMOJI`: the command for item `found` of the history
/// of `to`, adding the reaction, or taking it back if it is there.
pub fn reaction(
    to: Option<Target>,
    found: Result<&crate::history::HistoryItem, String>,
    emoji: &str,
) -> Result<Command, String> {
    let found = found?;
    let to = to.ok_or("Show the conversation's history first: type history.")?;
    let emoji = emoji.trim().to_string();
    let on = !found.reactions.iter().any(|r| r.own && r.emoji == emoji);
    Ok(Command::React {
        conversation: to,
        id: found.id,
        emoji,
        on,
    })
}

/// `history play N`: plays the voice message `found` of the history
/// last shown, which is of conversation `to`.
pub fn play_item(
    to: Option<Target>,
    found: Result<&crate::history::HistoryItem, String>,
) -> Result<Command, String> {
    let found = found?;
    let to = to.ok_or("Show the conversation's history first: type history.")?;
    match found.kind {
        crate::history::ItemKind::Voice { .. } => Ok(Command::PlayItem {
            conversation: to,
            id: found.id,
        }),
        crate::history::ItemKind::Text { .. } => {
            Err("That item is a message, not a voice message.".into())
        }
    }
}

/// What the terminal clients say of a new request to be marked as a bot.
pub fn bot_request_line(b: &hermod_proto::PendingBot) -> String {
    format!(
        "{} asks for the bot label. What it does: {}. Type server approve-bot {} or server reject-bot {}.",
        b.name,
        b.about.trim_end_matches('.'),
        b.name,
        b.name
    )
}

/// The server's settings, a line each, for Owners and Admins.
pub fn settings_lines(s: &hermod_proto::ServerSettings) -> Vec<String> {
    let h = s.history;
    let i = s.invites;
    vec![
        match &s.name {
            Some(name) => format!("Name: {name}."),
            None => "No name.".into(),
        },
        match &s.description {
            Some(d) => format!("Description: {d}"),
            None => "No description.".into(),
        },
        match (&s.accent, &s.accent_dark) {
            (None, None) => "Web pages' accent colors: Hermod's.".into(),
            (light, dark) => format!(
                "Web pages' accent colors: {} in the light theme, {} in the dark theme.",
                light.as_deref().unwrap_or("Hermod's"),
                dark.as_deref().unwrap_or("Hermod's")
            ),
        },
        format!("Sign-ups: {}.", s.signups.as_str()),
        format!(
            "Talk time limit: {}.",
            hermod_proto::duration_words(s.talk_seconds)
        ),
        format!(
            "Highest voice quality: {}.",
            s.voice_quality.name().replace('-', " ")
        ),
        format!("Shortest voice packets: {} ms.", s.voice_packet_ms.ms()),
        format!(
            "History: text kept {} days, up to {} messages per conversation; voice kept {} hours, up to {} voice messages per conversation.",
            h.text_days, h.text_count, h.voice_hours, h.voice_count
        ),
        if i.members {
            format!(
                "Invites: any member can create them; they last {} days, up to {} unused per member.",
                i.days, i.per_member
            )
        } else {
            format!(
                "Invites: only Admins can create them; they last {} days.",
                i.days
            )
        },
        format!(
            "Announcements are kept {} days for people who are offline.",
            s.announcement_days
        ),
        format!(
            "Keys of conversations where something was said are refreshed every {} hours.",
            s.refresh_hours
        ),
        format!(
            "A device away for {} days is taken out of the conversations it is in.",
            s.idle_days
        ),
        channel_rules_line(&s.channels),
    ]
}

/// The server's channel rules in a line.
pub fn channel_rules_line(c: &hermod_proto::ChannelRules) -> String {
    let limit = |n: u32| {
        if n == 0 {
            "no limit".to_string()
        } else {
            n.to_string()
        }
    };
    format!(
        "Channels: public ones created by server Admins and Owners, private ones listed by {}, private ones created by {}; private channels per account: {}; members per public channel: {}; members per private channel: {}; {}.",
        c.public.name(),
        c.private.name(),
        limit(c.private_per_account),
        limit(c.public_members),
        limit(c.private_members),
        if c.auto_join.is_empty() {
            "none that everyone joins".to_string()
        } else {
            format!("everyone joins {}", c.auto_join.join(", "))
        }
    )
}

/// What `server set NAME VALUE` changes, or why not.
fn settings_change(rest: &str) -> Result<hermod_proto::SettingsChange, String> {
    use hermod_proto::SettingsChange;
    let (key, value) = match rest.split_once(char::is_whitespace) {
        Some((k, v)) => (k.to_lowercase(), v.trim()),
        None => (rest.to_lowercase(), ""),
    };
    if value.is_empty()
        && !matches!(
            key.as_str(),
            "name" | "description" | "accent" | "accent-dark"
        )
    {
        return Err(format!(
            "Type server set {SETTING_NAMES} followed by its value."
        ));
    }
    let number = || {
        value
            .parse::<u32>()
            .map_err(|_| format!("{value} is not a whole number."))
    };
    let mut c = SettingsChange::default();
    match key.as_str() {
        "name" => {
            c.name = Some(if value.eq_ignore_ascii_case("off") {
                String::new()
            } else {
                value.to_string()
            })
        }
        // The server checks these: the description's length, and the
        // colors' contrast, saying which background one fails against.
        "description" | "accent" | "accent-dark" => {
            let value = if value.eq_ignore_ascii_case("off") {
                String::new()
            } else {
                value.to_string()
            };
            match key.as_str() {
                "description" => c.description = Some(value),
                "accent" => c.accent = Some(value),
                _ => c.accent_dark = Some(value),
            }
        }
        "signups" => {
            c.signups = Some(
                SignupMode::parse(&value.to_lowercase())
                    .ok_or("Sign-ups are closed, approval or open.")?,
            )
        }
        "talk-limit" => {
            c.talk_seconds =
                Some(turn_seconds(value).ok_or_else(|| {
                    format!("{value} is not a talk time limit: try 90s, 2m or 60.")
                })?)
        }
        "voice-quality" | "quality" => {
            c.voice_quality = Some(
                hermod_proto::moderation::VoiceQuality::named(value).ok_or_else(|| {
                    format!(
                        "{value} is not a voice quality: minimal, ultra-low, very-low, low, medium, standard, high or uhq."
                    )
                })?,
            )
        }
        "voice-packets" | "packets" => {
            c.voice_packet_ms = Some(
                value
                    .trim()
                    .trim_end_matches("ms")
                    .trim()
                    .parse()
                    .ok()
                    .and_then(hermod_proto::moderation::PacketLength::of_ms)
                    .ok_or_else(|| {
                        format!("{value} is not a length of voice packets: 10, 20 or 40.")
                    })?,
            )
        }
        "text-days" => c.text_days = Some(number()?),
        "text-count" => c.text_count = Some(number()?),
        "voice-hours" => c.voice_hours = Some(number()?),
        "voice-count" => c.voice_count = Some(number()?),
        "member-invites" => {
            c.members_invite = Some(match value.to_lowercase().as_str() {
                "on" | "yes" => true,
                "off" | "no" => false,
                _ => return Err("member-invites is on or off.".into()),
            })
        }
        "invite-days" => c.invite_days = Some(number()?),
        "invites-per-member" => c.invites_per_member = Some(number()?),
        "announcement-days" => c.announcement_days = Some(number()?),
        "refresh-hours" => c.refresh_hours = Some(number()?),
        "idle-days" => c.idle_days = Some(number()?),
        "public-channels" | "private-channels" => {
            let makers = hermod_proto::ChannelMakers::named(value)
                .ok_or_else(|| format!("{key} is everyone, staff, admins or nobody."))?;
            if key == "public-channels" {
                c.public_channels = Some(makers);
            } else {
                c.private_channels = Some(makers);
            }
        }
        "private-channels-per-account" => c.private_channels_per_account = Some(number()?),
        "public-members-per-channel" => c.public_members_per_channel = Some(number()?),
        "private-members-per-channel" => c.private_members_per_channel = Some(number()?),
        "auto-join" => {
            c.auto_join = Some(if value.eq_ignore_ascii_case("none") {
                Vec::new()
            } else {
                value
                    .split(',')
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .collect()
            })
        }
        _ => {
            return Err(format!(
                "No server setting {key}. They are {SETTING_NAMES}."
            ));
        }
    }
    Ok(c)
}

const SETTING_NAMES: &str = "name, description, accent, accent-dark, signups, talk-limit, voice-quality, voice-packets, text-days, text-count, voice-hours, voice-count, member-invites, invite-days, invites-per-member, announcement-days, refresh-hours, idle-days, public-channels, private-channels, private-channels-per-account, public-members-per-channel, private-members-per-channel or auto-join";

/// The account list in the terminal clients: "3 accounts: Bo,
/// Kim (Admin), Sam (bot)".
pub fn accounts_line(accounts: &[hermod_proto::AccountInfo]) -> String {
    let names: Vec<String> = accounts
        .iter()
        .map(|a| {
            let mut n = a.name.clone();
            if let Some(role) = a.role {
                n.push_str(&format!(" ({})", role_word(role)));
            }
            for (on, word) in [
                (a.bot, " (bot)"),
                (a.disabled, " (disabled)"),
                (a.restricted, " (kept out of public channels)"),
                (a.local && !a.local_locked, " (local to this server)"),
                (a.local_locked, " (local to this server, set by the Admins)"),
            ] {
                if on {
                    n.push_str(word);
                }
            }
            if let Some(until) = a.suspended_until {
                n.push_str(&format!(
                    " (suspended until {})",
                    crate::history::when_full(until)
                ));
            }
            n
        })
        .collect();
    let count = match names.len() {
        1 => "1 account".to_string(),
        n => format!("{n} accounts"),
    };
    format!("{count}: {}.", names.join(", "))
}

/// How the history is listed in the terminal clients: each item with its
/// number, for `history reply` and `history original`.
pub fn history_lines(items: &[crate::history::HistoryItem]) -> Vec<String> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| format!("{}. {}", i + 1, item.line()))
        .collect()
}

/// Where in `shown` the message `item` answers is, if it is there.
pub fn original_at(
    item: &crate::history::HistoryItem,
    shown: &[crate::history::HistoryItem],
) -> Option<usize> {
    match &item.reply.as_ref()?.original {
        crate::history::Original::Known { id, .. } => shown.iter().position(|i| i.id == *id),
        _ => None,
    }
}

/// What `history original` says of an item: the message it answers.
pub fn original_line(
    item: &crate::history::HistoryItem,
    shown: &[crate::history::HistoryItem],
) -> String {
    use crate::history::Original;
    match item.reply.as_ref().map(|r| &r.original) {
        None => "That item does not answer another.".into(),
        Some(Original::Deleted) => "The message it answers was deleted.".into(),
        Some(Original::Unknown) => "The message it answers is not on this computer.".into(),
        Some(Original::Known { name, excerpt, .. }) => match original_at(item, shown) {
            Some(at) => format!("It answers {}. {}", at + 1, shown[at].line()),
            None => format!(
                "It answers a message from {name} that is not in the history shown: \"{excerpt}\""
            ),
        },
    }
}

/// The account commands about logging in safely: two-step verification, and
/// approving a browser's login. `sub` is the word after `account`.
fn account_security(sub: &str, args: &str) -> Input {
    let security = |request: SecurityRequest| {
        Input::Engine(Command::Send(ClientMessage::Security { request }))
    };
    let code: String = args.split_whitespace().collect::<Vec<_>>().join("");
    let (word, rest) = split_word(args);
    match sub {
        "code" if code.is_empty() => Input::Say(
            "Type account code followed by the code from your authenticator app, or a backup code."
                .into(),
        ),
        "code" => Input::Engine(Command::SecondFactor(code.into())),
        "security" | "passkeys" => security(SecurityRequest::Status),
        "totp" => match word.as_str() {
            "on" | "start" => security(SecurityRequest::TotpStart),
            "confirm" if !rest.trim().is_empty() => security(SecurityRequest::TotpConfirm {
                code: rest.split_whitespace().collect(),
            }),
            "off" if !rest.trim().is_empty() => security(SecurityRequest::TotpOff {
                code: rest.split_whitespace().collect(),
            }),
            "confirm" => Input::Say(
                "Type account totp confirm followed by the code your authenticator app shows."
                    .into(),
            ),
            "off" => Input::Say(
                "Type account totp off followed by a code from your authenticator app, or a backup code."
                    .into(),
            ),
            _ => Input::Say(
                "Type account totp on to set up an authenticator app, account totp confirm CODE to finish, or account totp off CODE to turn it off."
                    .into(),
            ),
        },
        "backup-codes" if code.is_empty() => Input::Say(
            "Type account backup-codes followed by a code from your authenticator app or a backup code: the new codes replace the old ones."
                .into(),
        ),
        "backup-codes" => security(SecurityRequest::NewBackupCodes { code }),
        "passkey" => match (word.as_str(), rest.trim().parse::<i64>()) {
            ("remove", Ok(id)) => Input::Confirm(
                Command::Send(ClientMessage::Security {
                    request: SecurityRequest::RemovePasskey { id },
                }),
                format!("Remove passkey {id}? It will no longer log you in."),
            ),
            _ => Input::Say(
                "Type account passkey remove followed by the passkey's number from account passkeys. Passkeys are added on the account web page."
                    .into(),
            ),
        },
        "approve" if code.is_empty() => Input::Say(
            "Type account approve followed by the code the browser's login page shows.".into(),
        ),
        _ => security(SecurityRequest::ApproveBrowser { code }),
    }
}

/// What an answer about the account's two-step verification says, for a terminal.
pub fn security_lines(event: &SecurityEvent) -> String {
    let domain_time = crate::history::when;
    match event {
        SecurityEvent::Status { status } => {
            let mut lines = vec![if status.totp {
                "Authenticator app: on. account totp off CODE turns it off.".to_string()
            } else {
                "Authenticator app: off. account totp on sets one up.".to_string()
            }];
            if status.passkeys.is_empty() {
                lines.push("Passkeys: none. Add one on the account web page.".into());
            } else {
                lines.push(format!("Passkeys: {}.", status.passkeys.len()));
                for p in &status.passkeys {
                    let used = p
                        .last_used_at
                        .map(|t| format!(", last used {}", domain_time(t)))
                        .unwrap_or_default();
                    lines.push(format!(
                        "  {}. {}, added {}{used}.",
                        p.id,
                        crate::engine::printable(&p.name),
                        domain_time(p.created_at)
                    ));
                }
                lines.push("account passkey remove N removes number N.".into());
            }
            if status.second_factor() {
                lines.push(format!(
                    "Backup codes left: {}. account backup-codes CODE creates new ones.",
                    status.backup_codes_left
                ));
            }
            lines.join("\n")
        }
        SecurityEvent::TotpSetup { secret, uri } => format!(
            "Add Hermod to your authenticator app with this setup key (time-based, 6 digits, every 30 seconds):\n{}\nOr open this setup link with the app: {}\nThen type account totp confirm followed by the code the app shows. Until then nothing changes.",
            crate::engine::printable(secret),
            crate::engine::printable(uri)
        ),
        SecurityEvent::BackupCodes { codes } => format!(
            "Your backup codes. Each logs you in once if you lose your authenticator app or passkeys. Keep them somewhere safe and private; older ones no longer work:\n{}",
            codes
                .iter()
                .map(String::as_str)
                .map(crate::engine::printable)
                .collect::<Vec<_>>()
                .join("\n")
        ),
        SecurityEvent::BrowserApproved => "The browser is logged in as you.".into(),
    }
}

/// Whether anything waits in `target`: unread messages or missed voice
/// messages, by the engine's counts.
pub fn waiting(target: &Target, missed: &[(Target, u32)], unread: &[(Target, u32)]) -> bool {
    missed
        .iter()
        .chain(unread)
        .any(|(t, n)| t == target && *n > 0)
}

/// What a line is read against.
pub struct Context<'a> {
    pub items: &'a [Item],
    pub current: Option<&'a Target>,
}

pub const HELP: &str = "\
Talking: F1, or Enter on an empty line, starts talking to the selected conversation; press again to stop. stop also stops.
  talk NAME talks to a conversation; talk to NAME if it is called on, off or the like. talk on starts talking where talking goes; talk off stops; talk toggle does either. talk reply talks to whoever talked last. talk mode reply makes talking go to whoever talked last, talk mode selected to the selected conversation. talk status says whether you are talking and where talking goes.
Everyday: list (or l) numbers the conversations; go NAME or go NUMBER selects one, and a name can be shortened. msg TEXT writes to the selected conversation, msg NAME: TEXT to another. nudge [NAME] gets a contact's attention, or a whole channel's if you are on its staff.
  play [NAME] plays missed voice messages; play again repeats the last; play stop stops; missed says where they and new messages wait. read all marks everything as read and heard on all your devices; read [NAME] marks one conversation; unread [NAME] marks its newest message as unread; undo takes back the last read all or read within 10 seconds. solo [NAME] hears only that contact; solo off hears everyone again. Solo is for contacts: disconnect a channel, or mute its voice, to stop hearing it. status available, away, busy or invisible, optionally followed by a status message. back is status available. Invisible shows you offline to your contacts; the server still knows you are connected, and members of your conversations still see you in them.
Listening: listen all hears every connected channel; listen one hears only the selected channel live, and keeps the voice of the others as missed voice messages; listen scan hears the channels of the scan list, one voice at a time. listen alone says how you listen. listen talkback on makes the push-to-talk key talk to the channel last heard for the hold time while you listen to all channels; listen talkback off stops that.
  scan add [CHANNEL] and scan remove [CHANNEL] change the scan list. scan priority CHANNEL names the channel whose voice cuts in; scan priority off names none. scan on is listen scan, and scan off is listen all. scan hold SECONDS sets the hold time, 0 to 30, 4 to start. scan announce speech, sound or off chooses how a change of channel is announced. channel connect all and channel disconnect all connect or disconnect every channel.
Commands come in groups: channel, contact, history, account, server, audio, sounds, settings. Each acts on the selected conversation unless you name one.
Channels: channel create NAME creates a private channel: people join with an invitation or a link, and the server does not know its name. Only the server's Admins and Owners can use channel create public NAME to create a public channel. A new channel is on your server only, written &NAME: people on other servers cannot find or join it. channel create open NAME, or channel create public open NAME, creates one that is open to other servers, written #NAME@DOMAIN. channel limits says how many channels of each kind you have created on this server and how many you can have, as in Private channels: 2 of 25 used. channel join NAME or LINK; a link is asked about first, with what the channel is and who made it. channel leave [CHANNEL] says what leaving means and asks first: the last member of a private channel deletes it by leaving, and its only Owner first makes someone else Owner with channel hand-over NAME [in CHANNEL], waits for acceptance and then leaves, or deletes it with channel delete. channel successor NAME [in CHANNEL] offers succession in a private channel. channel successor clear cancels the choice. Answer a numbered offer with channel accept N or channel decline N, or withdraw with channel withdraw N. Add in CHANNEL to name the channel. Accept changed keys with channel accept ADDRESS, including the server name. channel browse lists the channels on your server's public list, and channel browse DOMAIN another server's: its public channels, and the private channels their Owners put there. channel ask NAME asks the Admins of a private channel on the list to let you in; they see your address, and you get an invitation if one of them lets you in. A channel on another server is written with # in front and its server after it, as in channel join #General@example.org; a person is written kim@example.org. On your own server, channel join &General finds only a channel that is on your server only, channel join #General only one that is open to other servers, and channel join General either.
  channel who, channel hear (who can hear, from the encryption, verified or not), channel words ADDRESS shows the safety words to compare with a member who is not a contact, channel verify ADDRESS or channel unverify ADDRESS marks them, channel accept ADDRESS accepts a verified member's new keys, channel info, channel servers (the servers it takes people from, with the staff and the rules), channel invite NAME. channel link (or share) makes a link to it; for a private channel the link lasts 7 days and lets 25 people in, and channel link create sets that: expires and a time such as 45m, 1h, 7d or 2w, at most 366 days, or never; uses and a number from 1 to 100000, or unlimited; label NOTE, as in channel link create expires 1d uses 5 label Choir. guest 1h, 1d, 7d or any time up to 30d makes whoever joins with the link a guest for that long, and listen-only makes them a Listener, who hears and reads and cannot talk, write or react; both come before label. channel link list lists your open invite links, and channel link revoke N revokes one. End with in CHANNEL for a channel other than the selected one, as in channel who in Lobby. ch is short for channel.
  channel nickname TEXT gives the selected channel a name of your own, said and shown before its real one, as in Friends (test, private, made by Kim); channel nickname off takes it away. Only your own devices know it, and go and the other commands take it too. The list says each channel's kind: public or private, who made a private one, and this server only or the server it is on.
  channel disconnect [CHANNEL] stops everything from a channel on all your devices while you stay a member: no voice, no messages and no notifications come from it, and you do not count among those who can hear. channel connect [CHANNEL] opens it again, and what was said meanwhile comes from its history.
  channel mute and channel unmute mute or unmute its notifications (messages and nudges). channel voice off (or mute) mutes voice in it; channel voice on (or unmute) unmutes it. channel read on, off or default reads its messages aloud or not, whatever the app setting. channel volume PERCENT sets how loud it plays on every device of your account, 0 to 200, or default; a contact's own volume counts too. channel volume here PERCENT sets it for this computer only; channel volume here account follows the account's again. channel pin and channel unpin put it at the top of the lists or not, on every device; channel pin here and channel unpin here on this device only; channel pin here account follows the account's again.
  channel invites lists channel invites waiting; channel invites join N or decline N answers one; channel invites auto on joins those from verified contacts automatically, auto off has them wait.
Contacts: contact add ADDRESS, contact remove [NAME], contact words [NAME] shows the safety words, contact verify [NAME], contact unverify [NAME], contact accept [NAME] accepts their new keys. contact requests lists contact requests; contact requests accept N or decline N answers one. contact link makes a link that lets 1 person send you a contact request for 7 days, whatever requests you take otherwise; contact link create takes expires, uses and label as channel link create does; contact link list lists your open contact links; contact link revoke N or contact link revoke all ends them. requests lists contact requests and channel invites together; requests accept N, decline N or block N answers one, and requests block N server blocks everyone on their server. block ADDRESS stops contact requests and channel invites from someone; block @DOMAIN from everyone on a server, and what they say or write in any channel is not played, shown or kept; unblock ADDRESS or @DOMAIN takes them again; blocked lists whom you block. They are not told. settings set invites-from anyone, server or contacts sets whose contact requests and channel invites reach you at all. contact report [NAME] reports someone, by name or address, to your server's Admins; channel report [in CHANNEL] reports a channel. history report shows them what was said. contact hear [NAME] says who can hear your conversation. contact mute [NAME] and contact unmute [NAME] mute or unmute their notifications (messages and nudges). contact voice off [NAME] mutes their voice everywhere, channels included; contact voice on [NAME] unmutes it. contact read on, off or default [NAME]. contact volume PERCENT [NAME] sets how loud they play, everywhere, channels too, on every device of your account: 0 to 200, or default. contact volume here PERCENT [NAME] sets it for this computer only; contact volume here account [NAME] follows the account's again. contact pin [NAME] and contact unpin [NAME] put them at the top of the lists or not, on every device; contact pin here [NAME] and contact unpin here [NAME] on this device only; contact pin here account [NAME] follows the account's again. sort added, name, online or recent orders the lists on every device, as settings set sort does; sort here NAME does it on this device only, and sort here account follows the account's again. sort alone, or sort here, says which order is in force. sort unread on puts the conversations with anything unread or missed first, after the pinned ones; sort unread off stops that. list unread lists only those.
History: history [NAME] shows what this device saved, each item with a number. history reply N TEXT answers item N of the history last shown, and history play N plays voice message N of the history last shown, downloading it first if it is not on this device. history reply last TEXT the newest message from someone else in it; which message it answers is encrypted with the reply. history original N shows the message that item N answers. history react N EMOJI reacts to item N, and the same again removes the reaction. history report N reports whoever sent item N to your server's Admins, with that item and up to 4 earlier ones of theirs; history report N N N sends exactly those items. Words go as plain text and voice messages as plain recordings, never as signed messages. After any report command, add as and what happened (spam, harassment, hate, sexual, impersonation, illegal or other), then note and your own words. A report stays on your server. For someone, or a conversation, on another server, pass-on lets your server's Admins pass it on to that server's Admins, named lets your name be passed on with it, and with-note your note; no-recordings leaves recordings out. In a channel, admins also sends the words to the channel's Admins without your name, and admins-named with it. block also blocks the person when the report is sent. The report is shown first: yes sends it. history delete N deletes item N from this device; history delete N everyone deletes it for everyone (your own, or anyone's in a channel where you are staff). history emoji WORDS finds emoji by name, with their short codes: a short code such as :thumbsup: becomes the emoji in messages and reactions. history clear [NAME], or history clear all, deletes it from this device. History on this device has no time limit: settings set history-messages, history-voice-messages and history-megabytes set how much it keeps. contact keep [NAME] none, day, week, month or all sets how long the server keeps a contact conversation's messages and voice (channel keep for a channel's Admins); days of messages and hours of voice also work, as in contact keep Sam 7 24. history keep does the same for either. account keep says Keep on the server for, how long your server keeps your history in every conversation, for your devices to catch up and for a new device to take on; account keep none, day, week, month or all changes it, within what your server keeps. history mine is the same.
Email: account email shows verification and pending requests. Add change, verify, remove, stop reset, approve or stop deletion. Owners can use server email, server email test, server email require on/off, server email reset on/off, server email wait SECONDS, server email limit COUNT and server rules TEXT or off.
Account: account devices lists your logged-in devices; account logout-device N (or forget-device N) logs out number N. account password changes your password and logs out your other devices. account paste asks for a Hermod link (not shown) and opens it. account link CODE links a new device. account recovery creates a new recovery key. account recover restores keys on an unlinked device with your recovery key's twelve words: hermod-cli asks for them without showing them, and hermod-tui takes them after the command. account startover makes new keys on an unlinked device. account changekeys makes new keys and logs out every other device. account keep says or sets Keep on the server for (see History). account login after a disconnect. account logout forgets this computer's login and keys, after asking. account reports lists the reports you sent; account reports withdraw N takes one back while the Admins have not resolved it. account reports drafts lists the reports that were not sent, which this device keeps; account reports draft N reads one again and sends it, and account reports draft delete N deletes it.
  account security shows your two-step verification. account totp on sets up an authenticator app; account totp confirm CODE finishes; account totp off CODE turns it off. account backup-codes CODE creates new backup codes. account passkeys shows the same, passkeys included; account passkey remove N removes one. account code CODE answers a login that asks for a code. account approve CODE logs in a browser that shows that code.
Channel staff: channel info lists the staff (Owners, Admins and Moderators) and the rules. Moderators: channel kick NAME removes someone. From a public channel they can rejoin at once. From a private channel they need a new invite link. channel reports lists the reports members sent to the channel's Admins, which this device keeps; channel reports N reads one, and channel reports delete N deletes it from this device. Each can end with in CHANNEL.
Channel Admins: channel limit SECONDS sets the talk time limit; channel kick-and-change-key NAME (or kick-key NAME), in a private channel, removes someone and changes the channel's key at once, after asking, so that the server that hosts the channel cannot let them back in: use it when you do not trust that server. channel ban NAME, unban NAME, keep DAYS HOURS or keep off, quality LOWEST HIGHEST or quality any. channel allow-server DOMAIN takes people from that server, and the first one starts the channel's list of servers: people on any server that is not on it are removed and cannot rejoin. channel remove-server DOMAIN takes a server off the list, and channel any-server deletes the list. channel mod NAME makes someone a Moderator, channel unstaff NAME removes their role; channel staff NAME moderator or none does the same. channel listener NAME makes someone a Listener, who hears and reads and cannot talk, write or react, and channel listener NAME off makes them a full member again. channel keep-guest NAME makes a guest a member whose time does not end. channel reports off stops members sending reports to the channel's Admins, and channel reports on allows it again. channel set history-for-newcomers followed by none, hour, day, week or all says how far back people who join can read and hear, and channel set guest-history on gives guests the same; off, guests get nothing from before they joined. For a private channel, channel link list lists everyone's open invite links, channel link revoke N revokes any of them, channel link revoke-all revokes them all, and channel member-invites off lets only the channel's staff invite people; on lets members again. channel requests lists who asked to join a private channel that is on the public list; channel requests let-in ADDRESS sends that person an invitation, and channel requests decline ADDRESS declines, which tells them only that the request was declined. channel requests off stops people asking, and channel requests on allows it again. Each can end with in CHANNEL. channel welcome TEXT or welcome off sets the selected channel's welcome message.
Channel Owners: channel admin NAME and channel owner NAME, or channel staff NAME LEVEL (owner, admin, moderator or none), set someone's role. channel open opens a channel that is on your server only to other servers, after asking: it moves to #NAME@DOMAIN, old links to it stop working, and it cannot be made local again. channel listed on puts a private channel on your server's public list, after asking, and a description of up to 200 characters can follow, as in channel listed on For the choir: the server and everyone who sees the list learn the channel's name and the description. channel listed off takes it off the list. channel delete deletes it for everyone: its history and settings are deleted on the server, and this cannot be undone.
Invites: server invite create creates a code that lets one person sign up, even when sign-ups are closed; Admins can add the number of people and days, as in server invite create 5 30. server invite list lists unused invites; server invite revoke ID revokes one. Members can create them only if the server allows it.
Server: server motd says the server's message of the day again; it is said automatically when you log in only if it changed. server about says what your server says about itself: its name, description, sign-ups, languages, contact and its pages, as before signing up. server about DOMAIN says the same of another server.
Server Moderators: server shows what your role lets you see, with the reports waiting; server reports does too. server report N reads report N in full. server resolve N acted, no-action or false closes it; its reporter is told that it was looked at, never which. server delete-report N deletes it. server forward N passes report N on to the Admins of the other server it is about, if the reporter allowed that. server channels lists public channels. Use server delete CHANNEL, server channel-suspend CHANNEL because REASON or server channel-unsuspend CHANNEL on a fresh listing. After reading an authorized private report, use server case-suspend N REASON, server case-lift N or server case-delete N to act on that channel. server warn NAME TEXT sends someone a warning from the Admins, which their apps show once. server restrict NAME keeps an account out of public channels, with a reason for the record if you add one, and server unrestrict NAME lets it back in; a full address on another server keeps that account out of this server's public channels. In place of NAME, #N means whoever report N is about.
Server Admins: server shows the settings, sign-up requests and the accounts too. server approve NAME, reject NAME, disable NAME, enable NAME. server local NAME makes an account local to this server, after asking: other servers are told nothing about it, it reaches no other server, and the person cannot change it back; server federated NAME lets it reach other servers again. server approve-bot NAME and reject-bot NAME answer bot requests; reject-bot also removes the bot label. server announce TEXT sends an announcement to everyone. server motd TEXT sets the message of the day; server motd off clears it. server block NAME stops anyone creating a public channel by that name; server unblock NAME allows it again. server suspend NAME TIME REASON keeps an account from logging in for a time, from one minute to five years, as in server suspend Sam 7d Spam: the reason is optional, and the person is told it. server unsuspend NAME ends it early.
Server Owners: server restart 5m REASON restarts the server in five minutes, warning everyone now and as it gets closer; the reason is optional. server restart off cancels it. server pair makes a pairing ticket, shown once, that lets one other server pair with this one, so that each is on the other's allow list; it lasts 30 minutes, or as many as you add, as in server pair 60. Give it to the other server's operator, who enters it there with hermod-server federation pair use. server signups closed, approval or open sets who can sign up. server talk-limit 90s sets the talk time limit for the whole server, up to 10m. server set NAME VALUE changes any server setting: name (off for none), description (a sentence or two shown on the web pages and before signing up; off for none), accent and accent-dark (the web pages' color for links and buttons in the light and dark themes, such as #1d4ed8; off for Hermod's), signups, talk-limit, voice-quality (the highest voice quality anyone talks at on the server: minimal, ultra-low, very-low, low, medium, standard, high or uhq), voice-packets (the shortest voice packets anyone sends on the server: 10, 20 or 40 ms), text-days, text-count, voice-hours, voice-count, member-invites (on or off), invite-days, invites-per-member, announcement-days, refresh-hours (hours between fresh keys for conversations where something was said, 4 to 168), idle-days (days before a device that stayed away is taken out of conversations, 30 to 365), public-channels for listing private channels and private-channels for creating them (everyone, staff, admins for the server's Admins and Owners only, or nobody), private-channels-per-account (private channels one account can have), public-members-per-channel and private-members-per-channel (0 for no limit), auto-join (channels everyone joins once, separated by commas, or none). server staff NAME moderator, admin or none sets someone's role; Owners are made on the server itself.
Audio: audio says the microphone and speakers in use, and whether you are deafened. audio devices lists them, numbered; audio microphone N and audio speakers N choose one by number or part of its name, or default. audio deafen stops every voice playing, and again starts them; audio deafen on or off for one way. audio voice-activity turns voice activity on or off: talking starts when you speak and stops when you go quiet. They hold for every Hermod app on this computer.
Settings: settings list shows settings on this device. account settings shows choices on every device. settings get NAME; settings set NAME VALUE, as in settings set display-name Sam Jones or settings set say-listeners off.
  settings report FILE saves a diagnostic report to that file, to attach to a bug report: a zip file with the version, the system, this computer's settings, the log level, the last two log files and the newest crash report. Nothing is sent anywhere.
Sounds: sounds show lists each sound, numbered, on or off; sounds play N plays one, by its number or its file name, sounds off N and sounds on N turn it off and on, sounds set N FILE gives it your own file, sounds reset N the built-in one. sounds off and sounds on turn every sound off and on. sounds volume PERCENT sets how loud sounds play, 0 to 100, 50 by default. sounds lists the sound packs. sounds NAME uses one; sounds style lists the styles of built-in sounds, and sounds style NAME uses one; sounds built-in goes back to the built-in sounds. sounds new NAME creates a pack from the built-in sounds, to change. sounds play plays them all.
Other: log off, normal, detailed or everything; everything is for hunting one bug, and goes back to normal when Hermod next starts. quit, or F10.";

/// The help, with staff commands only for those who may use them: the
/// server's for its staff at `role` and above, channels' for those at
/// `level` (the highest this account has on any channel's staff) and
/// above.
pub fn help(role: Option<ServerRole>, level: Option<Level>) -> String {
    HELP.lines()
        .filter(|l| {
            let needs_level = [
                ("Channel staff:", Level::Moderator),
                ("Channel Admins:", Level::Admin),
                ("Channel Owners:", Level::Owner),
            ];
            let needs_role = [
                ("Server Moderators:", ServerRole::Moderator),
                ("Server Admins:", ServerRole::Admin),
                ("Server Owners:", ServerRole::Owner),
            ];
            needs_level
                .iter()
                .all(|(head, needs)| !l.starts_with(head) || level >= Some(*needs))
                && needs_role
                    .iter()
                    .all(|(head, needs)| !l.starts_with(head) || role >= Some(*needs))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The highest level this account has on any channel's staff, for
/// [`help`].
pub fn highest_level(items: &[Item]) -> Option<Level> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Channel(c) => c.level,
            Item::Contact(_) => None,
        })
        .max()
}

/// Whether this account is on the staff of `to`, a channel in `items`.
pub fn staff_of(items: &[Item], to: Option<&Target>) -> bool {
    let Some(Target::Channel(name)) = to else {
        return false;
    };
    items
        .iter()
        .any(|i| matches!(i, Item::Channel(c) if c.name == *name && c.level.is_some()))
}

fn split_word(line: &str) -> (String, &str) {
    match line.split_once(char::is_whitespace) {
        Some((w, r)) => (w.to_lowercase(), r.trim()),
        None => (line.to_lowercase(), ""),
    }
}

/// The setting `history mine` reads and sets: Keep on the server for.
const KEEP_SETTING: &str = "keep-on-server";

/// Reads one line: an everyday command, or a group and its subcommand.
pub fn parse(line: &str, ctx: &Context) -> Input {
    let (word, rest) = split_word(line.trim());
    let (group, sub, args) = match word.as_str() {
        "read" | "unread" | "undo" => return marking(&word, rest, ctx),
        "channel" | "ch" | "channels" => return channel_command(rest, ctx),
        "contact" | "contacts" | "ct" => {
            let (sub, args) = split_word(rest);
            ("contact", sub, args)
        }
        "history" | "hist" => {
            let (sub, args) = split_word(rest);
            match sub.as_str() {
                "reply" | "original" | "react" | "delete" | "play" => {
                    return history_item(&sub, args);
                }
                "report" => return history_report(args),
                "emoji" => return Input::Say(emoji_lines(args)),
                "clear" | "keep" | "show" => ("history", sub, args),
                // Keep on the server for, the account's setting.
                "mine" if args.is_empty() => {
                    return Input::Settings(crate::settings::Ask::Get(KEEP_SETTING.into()));
                }
                "mine" => {
                    return Input::Settings(crate::settings::Ask::Set(
                        KEEP_SETTING.into(),
                        args.to_string(),
                    ));
                }
                // history NAME shows that conversation's.
                _ => ("history", "show".to_string(), rest),
            }
        }
        "account" | "acct" => {
            let (sub, args) = split_word(rest);
            ("account", sub, args)
        }
        "server" | "admin" => {
            let (sub, args) = split_word(rest);
            ("server", sub, args)
        }
        "audio" => return Input::Audio(rest.to_string()),
        "requests" | "request" | "req" => return Input::Requests(rest.to_string()),
        "block" | "unblock" | "blocked" => return blocking(&word, rest),
        "listen" | "listening" => return listening(rest),
        "scan" => return scanning(rest, ctx),
        // Unread first: sort unread on or off.
        "sort" if split_word(rest).0 == "unread" => {
            let value = split_word(rest).1.trim().to_string();
            return Input::Settings(if value.is_empty() {
                crate::settings::Ask::Get("unread-first".into())
            } else {
                crate::settings::Ask::Set("unread-first".into(), value)
            });
        }
        // Sort and show's order: sort NAME for the account, sort here
        // NAME for this device only, sort here account to follow the
        // account again.
        "sort" => {
            use crate::settings::Ask;
            let (sub, more) = split_word(rest);
            return Input::Settings(match (sub.as_str(), more.trim()) {
                ("", _) => Ask::Get("sort".into()),
                ("here", "") => Ask::Get("sort-here".into()),
                ("here", value) => Ask::Set("sort-here".into(), value.to_string()),
                _ => Ask::Set("sort".into(), rest.trim().to_string()),
            });
        }
        "settings" | "setting" | "set" => {
            return match crate::settings::parse(rest) {
                Ok(ask) => Input::Settings(ask),
                Err(e) => Input::Say(e),
            };
        }
        "" | "talk" | "t" | "stop" | "s" | "list" | "l" | "ls" | "help" | "h" | "?" | "quit"
        | "exit" | "q" | "go" | "g" | "msg" | "m" | "nudge" | "play" | "missed" | "solo"
        | "status" | "back" | "sounds" | "sound" | "log" => {
            return command("", &word, rest, ctx);
        }
        _ => return Input::Say(format!("No command {word}. Type help for the list.")),
    };
    // What each group's subcommands are, as commands below.
    let inner = match (group, sub.as_str()) {
        (
            "contact",
            "add" | "remove" | "words" | "verify" | "unverify" | "accept" | "hear" | "mute"
            | "unmute" | "read" | "volume" | "voice" | "pin" | "unpin",
        ) => sub.as_str(),
        ("contact", "report") => return report_person(args, ctx),
        ("account", "settings") if args.is_empty() => return Input::Settings(crate::settings::Ask::Account),
        ("account","email")=>return match args.trim(){
            ""=>Input::Engine(Command::Email(hermod_proto::email::Request::Status)),
            "remove"=>Input::Confirm(Command::Email(hermod_proto::email::Request::Remove),"Remove your verified email address?".into()),
            "change"=>Input::Mail(MailInput::Change),
            "verify"=>Input::Mail(MailInput::Check),
            "stop reset"=>Input::Mail(MailInput::StopReset),
            "stop deletion"=>Input::Mail(MailInput::StopClosure),
            "approve"=>Input::Mail(MailInput::Approve),
            _=>Input::Say("Type account email, or add change, verify, remove, stop reset, approve or stop deletion.".into())
        },
        ("server","email")=>return mail_setting(args),
        ("server","rules") if args.is_empty()=>return mail_setting(""),
        ("server","rules")=>return Input::Engine(Command::Email(hermod_proto::email::Request::Set{
            change:hermod_proto::email::Change{rules:Some(if args=="off"{String::new()}else{args.to_string()}),..Default::default()}
        })),
        ("account", "reports" | "report") => return sent_reports(args),
        (
            "server",
            "report" | "resolve" | "delete-report" | "forward" | "case-suspend" | "case-lift"
            | "case-delete",
        ) => {
            return staff_report(&sub, args);
        }
        ("contact", "requests" | "request" | "req") => {
            return Input::ContactRequests(args.to_string());
        }
        ("contact", "block" | "unblock" | "blocked") => return blocking(&sub, args),
        ("contact", "link" | "links") => return contact_link(args),
        // Keep on the server for: the account's, or one contact's.
        ("account", "keep") if args.is_empty() => {
            return Input::Settings(crate::settings::Ask::Get(KEEP_SETTING.into()));
        }
        ("account", "keep") => {
            return Input::Settings(crate::settings::Ask::Set(
                KEEP_SETTING.into(),
                args.to_string(),
            ));
        }
        ("contact", "keep") => return keep(args, ctx),
        ("history", "show") => "history",
        ("history", "clear" | "keep") => sub.as_str(),
        (
            "account",
            "link" | "recovery" | "recover" | "startover" | "changekeys" | "login" | "logout"
            | "password" | "devices" | "forget-device" | "logout-device" | "paste",
        ) => sub.as_str(),
        ("account", "delete") => return Input::Engine(Command::ReviewDeletion),
        ("account", "cancel") => return Input::Engine(Command::CancelAccount),
        ("account", "confirm") => {
            return match args.parse() {
                Ok(n) => Input::Confirm(
                    Command::ConfirmAccount(n),
                    "Carry out the account change you just reviewed? This cannot be undone.".into(),
                ),
                Err(_) => Input::Say("Type the number from the current review.".into()),
            };
        }
        ("server", "close-account") if !args.is_empty() => {
            return Input::Engine(Command::ReviewClosure(args.into()));
        }
        ("server", "confirm-closure") => {
            return match args.parse() {
                Ok(n) => Input::Confirm(
                    Command::ConfirmClosure(n),
                    "Permanently close the reviewed account?".into(),
                ),
                Err(_) => Input::Say("Type the number from the current review.".into()),
            };
        }
        ("account", "passwd") => "password",
        (
            "account",
            "code" | "security" | "totp" | "backup-codes" | "passkeys" | "passkey" | "approve",
        ) => return account_security(&sub, args),
        ("account", "forget") => "forget-device",
        ("server", "invite" | "invites") => return server_invite(args),
        ("server", "about") => return Input::AboutServer(args.trim().to_string()),
        ("server", "" | "show" | "info") => "admin",
        (
            "server",
            "signups" | "approve" | "reject" | "approve-bot" | "reject-bot" | "disable" | "enable"
            | "announce" | "motd" | "restart" | "talk-limit" | "set" | "make-admin"
            | "remove-admin" | "staff" | "channels" | "delete" | "channel-suspend"
            | "channel-unsuspend" | "block" | "unblock" | "reports" | "warn" | "suspend"
            | "unsuspend" | "restrict" | "unrestrict" | "local" | "federated" | "pair",
        ) => sub.as_str(),
        (_, "") => {
            return Input::Say(format!(
                "Type {group} followed by what to do. help lists the {group} commands."
            ));
        }
        _ => {
            return Input::Say(format!("No {group} command {sub}. Type help for the list."));
        }
    };
    command(group, inner, args, ctx)
}

/// One command, `word` as named here; `group` is what was typed before it,
/// for hints.
fn command(group: &str, word: &str, rest: &str, ctx: &Context) -> Input {
    let shown = if group.is_empty() {
        word.to_string()
    } else {
        format!("{group} {word}")
    };
    let need = |what: &str| Input::Say(format!("Type {shown} followed by {what}."));
    match word {
        "talk" | "t" if !rest.is_empty() => {
            let (sub, more) = split_word(rest);
            match sub.as_str() {
                "on" | "start" if more.is_empty() => Input::Engine(Command::Talk),
                "off" | "stop" if more.is_empty() => Input::Stop,
                "toggle" if more.is_empty() => Input::Engine(Command::TalkToggle),
                "reply" if more.is_empty() => Input::Engine(Command::TalkReply),
                "status" if more.is_empty() => Input::TalkStatus,
                "mode" => match more.to_lowercase().as_str() {
                    "" => Input::TalkStatus,
                    "selected" | "chosen" => Input::Engine(Command::SetTalkMode(TalkMode::Selected)),
                    "reply" | "last" | "last-heard" => {
                        Input::Engine(Command::SetTalkMode(TalkMode::LastHeard))
                    }
                    _ => Input::Say(
                        "Type talk mode selected, to talk to the selected conversation, or talk mode reply, to talk to whoever talked last."
                            .into(),
                    ),
                },
                "to" if !more.is_empty() => match find(more, ctx.items) {
                    Ok(item) => Input::TalkTo(item.target()),
                    Err(e) => Input::Say(e),
                },
                _ => match find(rest, ctx.items) {
                    Ok(item) => Input::TalkTo(item.target()),
                    Err(e) => Input::Say(e),
                },
            }
        }
        "" | "talk" | "t" => Input::Toggle,
        "stop" | "s" => Input::Stop,
        "list" | "l" | "ls" => match rest.trim().to_lowercase().as_str() {
            "" | "all" => Input::List { unread_only: false },
            "unread" | "waiting" => Input::List { unread_only: true },
            _ => Input::Say(
                "Type list, or list unread for only the conversations with something unread or missed."
                    .into(),
            ),
        },
        "help" | "h" | "?" => Input::Help,
        "quit" | "exit" | "q" => Input::Quit,
        "login" => Input::Login,
        "sounds" | "sound" => Input::Sounds(rest.to_string()),
        "logout" => Input::Logout,
        "password" => Input::ChangePassword,
        "devices" => Input::Engine(Command::Send(ClientMessage::ListDevices)),
        "forget-device" | "logout-device" => match rest.trim().parse::<usize>() {
            Ok(n) if n > 0 => Input::ForgetDevice(n),
            _ => need("the device's number from account devices"),
        },
        "paste" => Input::PasteLink,
        "go" | "g" => match find(rest, ctx.items) {
            Ok(item) => Input::Go(item.target()),
            Err(e) => Input::Say(e),
        },
        "add" if !rest.is_empty() => Input::Engine(Command::AddContact(rest.to_string())),
        "add" => need("their address"),
        "remove" => match chosen(rest, ctx) {
            Ok(Target::Contact(name)) if is_echo(&name) => Input::Confirm(
                Command::Remove(Target::Contact(name.clone())),
                format!("Remove {name}, the test contact? Adding a contact named echo brings it back."),
            ),
            Ok(Target::Contact(name)) => Input::Confirm(
                Command::Remove(Target::Contact(name.clone())),
                format!("Remove {name}? Your conversation is closed for both of you."),
            ),
            Ok(target) => Input::Engine(Command::Remove(target)),
            Err(e) => Input::Say(e),
        },
        "solo" if rest.eq_ignore_ascii_case("off") => Input::Engine(Command::Solo(None)),
        "solo" => match chosen(rest, ctx) {
            Ok(target) => Input::Engine(Command::Solo(Some(target))),
            Err(e) => Input::Say(e),
        },
        "status" | "back" => status(if word == "back" { "available" } else { rest }),
        "hear" => match chosen(rest, ctx) {
            Ok(target) => Input::Engine(Command::WhoCanHear(target)),
            Err(e) => Input::Say(e),
        },
        "mute" | "unmute" => match chosen(rest, ctx) {
            Ok(target) => Input::Engine(Command::SetMuted(target, word == "mute")),
            Err(e) => Input::Say(e),
        },
        "pin" | "unpin" => {
            let (pin, name) = pinning(word == "pin", rest);
            match chosen(name, ctx) {
                Ok(target) => Input::Engine(pin.command(target)),
                Err(e) => Input::Say(e),
            }
        }
        "voice" => {
            let (how, name) = split_word(rest);
            match (voice_muted(&how), chosen(name, ctx)) {
                (Some(muted), Ok(target)) => Input::Engine(Command::SetVoiceMuted(target, muted)),
                (None, _) => need("on or off"),
                (_, Err(e)) => Input::Say(e),
            }
        }
        "volume" => {
            let (level, name) = split_word(rest);
            if level.eq_ignore_ascii_case("here") {
                let (level, name) = split_word(name);
                return match (local_volume(&level), chosen(name, ctx)) {
                    (Some(level), Ok(target)) => {
                        Input::Engine(Command::SetLocalVolume(target, level))
                    }
                    (None, _) => need(LOCAL_VOLUME_NEEDED),
                    (_, Err(e)) => Input::Say(e),
                };
            }
            match (volume(&level), chosen(name, ctx)) {
                (Some(level), Ok(target)) => Input::Engine(Command::SetVolume(target, level)),
                (None, _) => need(VOLUME_NEEDED),
                (_, Err(e)) => Input::Say(e),
            }
        }
        "read" => {
            let (how, name) = split_word(rest);
            match (read_aloud(&how), chosen(name, ctx)) {
                (Some(read), Ok(target)) => Input::Engine(Command::SetReadAloud(target, read)),
                (None, _) => need("on, off or default"),
                (_, Err(e)) => Input::Say(e),
            }
        }
        "admin" | "reports" => Input::AdminShow,
        "words" | "verify" | "unverify" | "accept" => match contact(rest, ctx) {
            Ok(name) => Input::Engine(match word {
                "words" => Command::SafetyWords(name),
                "verify" => Command::SetVerified(name, true),
                "unverify" => Command::SetVerified(name, false),
                _ => Command::AcceptKeys(name),
            }),
            Err(e) => Input::Say(e),
        },
        "link" => {
            let code: String = rest.chars().filter(|c| !c.is_whitespace()).collect();
            if code.is_empty() {
                need("the code the new device shows")
            } else {
                Input::Engine(Command::LinkDevice(code))
            }
        }
        "recover" if !rest.is_empty() => Input::Engine(Command::Recover(
            rest.split_whitespace().collect::<Vec<_>>().join(" ").into(),
        )),
        "recover" => need("your twelve recovery words"),
        "recovery" => Input::Confirm(
            Command::SetUpRecovery,
            "Make a new recovery key? The old one stops working.".into(),
        ),
        "startover" => Input::Confirm(
            Command::StartOver,
            "Start over with new keys? Your other devices must be linked again, and your saved contacts and channels are lost.".into(),
        ),
        "changekeys" => Input::Confirm(
            Command::ChangeKeys,
            "Change keys? Every other device is logged out and must be linked again; your lists are kept.".into(),
        ),
        "msg" | "m" => message(rest, ctx),
        "nudge" => match chosen(rest, ctx) {
            Ok(target) => Input::Engine(Command::Nudge(target)),
            Err(e) => Input::Say(e),
        },
        "history" | "hist" => match chosen(rest, ctx) {
            Ok(target) => Input::Engine(Command::History(target)),
            Err(e) => Input::Say(e),
        },
        "missed" => Input::Missed,
        "play" => match rest.to_lowercase().as_str() {
            "again" => Input::Engine(Command::PlayAgain),
            "stop" => Input::Engine(Command::StopPlaying),
            _ => match chosen(rest, ctx) {
                Ok(target) => Input::Engine(Command::PlayMissed(target)),
                Err(e) => Input::Say(e),
            },
        },
        "clear" if rest.eq_ignore_ascii_case("all") => Input::Confirm(
            Command::ClearHistory(None),
            "Delete the history of every conversation from this computer?".into(),
        ),
        "clear" => match chosen(rest, ctx) {
            Ok(target) => Input::Confirm(
                Command::ClearHistory(Some(target.clone())),
                format!(
                    "Delete the history of {} from this computer?",
                    crate::engine::target_name(&target)
                ),
            ),
            Err(e) => Input::Say(e),
        },
        "keep" => keep(rest, ctx),
        "announce" if !rest.is_empty() => admin(AdminRequest::Announce {
            text: rest.to_string(),
        }),
        "announce" => need("the announcement"),
        "pair" => match rest {
            "" => Input::Engine(Command::PairTicket { minutes: None }),
            minutes => match minutes.parse::<u32>() {
                Ok(minutes) => Input::Engine(Command::PairTicket {
                    minutes: Some(minutes),
                }),
                Err(_) => Input::Say(
                    "Type server pair, or server pair and how many minutes the pairing ticket lasts, from 1 to 1440."
                        .into(),
                ),
            },
        },
        "restart" => {
            let (wait, reason) = match rest.split_once(char::is_whitespace) {
                Some((w, r)) => (w, r.trim()),
                None => (rest, ""),
            };
            if matches!(wait.to_lowercase().as_str(), "off" | "cancel") {
                admin(AdminRequest::CancelRestart)
            } else if wait.is_empty() {
                need("how long until the restart, as in 5m, or off")
            } else {
                match wait_seconds(wait) {
                    Some(seconds) => admin(AdminRequest::PlanRestart {
                        seconds,
                        reason: (!reason.is_empty()).then(|| reason.to_string()),
                    }),
                    None => Input::Say(format!(
                        "{wait} is not a wait: try 5m, 1h30m or 90s, or off."
                    )),
                }
            }
        }
        "motd" if rest.eq_ignore_ascii_case("off") => admin(AdminRequest::SetMotd { motd: None }),
        "motd" if !rest.is_empty() => admin(AdminRequest::SetMotd {
            motd: Some(rest.to_string()),
        }),
        // On its own, it reads the message again: for everyone.
        "motd" => Input::Engine(Command::Motd),
        "set" => match settings_change(rest) {
            Ok(change) => admin(AdminRequest::SetSettings { change }),
            Err(e) => Input::Say(e),
        },
        // Short for server set signups and server set talk-limit.
        "signups" if !rest.is_empty() => match settings_change(&format!("signups {rest}")) {
            Ok(change) => admin(AdminRequest::SetSettings { change }),
            Err(e) => Input::Say(e),
        },
        "signups" => need("closed, approval or open"),
        "talk-limit" if !rest.is_empty() => {
            match settings_change(&format!("talk-limit {rest}")) {
                Ok(change) => admin(AdminRequest::SetSettings { change }),
                Err(e) => Input::Say(e),
            }
        }
        "talk-limit" => need("the talk time limit, as in 90s or 2m"),
        // Short for server staff NAME admin, and NAME none.
        "make-admin" | "remove-admin" if !rest.is_empty() => admin(AdminRequest::SetRole {
            name: rest.to_string(),
            role: (word == "make-admin").then_some(ServerRole::Admin),
        }),
        "make-admin" | "remove-admin" => need("the account's name"),
        "staff" => match rest.rsplit_once(char::is_whitespace) {
            Some((name, role)) => match role.to_lowercase().as_str() {
                "none" | "off" => admin(AdminRequest::SetRole {
                    name: name.trim().to_string(),
                    role: None,
                }),
                word => match ServerRole::named(word) {
                    Some(role) => admin(AdminRequest::SetRole {
                        name: name.trim().to_string(),
                        role: Some(role),
                    }),
                    None => need("the account's name and moderator, admin or none"),
                },
            },
            None => need("the account's name and moderator, admin or none"),
        },
        "channels" => admin(AdminRequest::PublicChannels),
        "delete" if !rest.is_empty() => Input::Confirm(
            Command::ServerChannel(ServerChannelAction::Close, rest.to_string()),
            format!(
                "Delete {rest} for everyone? Its history and settings are deleted on the server, and this cannot be undone."
            ),
        ),
        "delete" => need("the channel's name from server channels"),
        // server channel-suspend CHANNEL, or CHANNEL because REASON.
        "channel-suspend" if !rest.is_empty() => {
            // ASCII lower case keeps every byte where it was, so a
            // place found in it is a place in what was typed.
            let lower = rest.to_ascii_lowercase();
            let (channel, reason) = match lower.rfind(" because ") {
                Some(at) if at > 0 => (rest[..at].trim(), rest[at + " because ".len()..].trim()),
                _ => (rest, ""),
            };
            Input::Confirm(
                Command::ServerChannel(
                    ServerChannelAction::Suspend(reason.to_string()),
                    channel.to_string(),
                ),
                format!(
                    "Suspend {channel} for everyone? Everyone in it is put out, and nobody can open it until you lift the suspension. Nothing in it is deleted."
                ),
            )
        }
        "channel-unsuspend" if !rest.is_empty() => Input::Engine(Command::ServerChannel(
            ServerChannelAction::Unsuspend,
            rest.to_string(),
        )),
        "channel-suspend" | "channel-unsuspend" => {
            need("the channel's name from server channels")
        }
        "block" | "unblock" if !rest.is_empty()=>Input::Engine(Command::ChannelNameBlock{name:rest.to_string(),blocked:word=="block"}),
        "channel-delist"|"channel-list"|"channel-lock"|"channel-unlock" if !rest.is_empty()=>{
            let change=match word{
                "channel-delist"|"channel-list"=>ServerChannelAction::Delist(word=="channel-delist"),
                _=>ServerChannelAction::LockJoins(word=="channel-lock"),
            };
            Input::Engine(Command::ServerChannel(change,rest.into()))
        }
        "block" | "unblock" => need("the channel name"),
        "approve" | "reject" | "approve-bot" | "reject-bot" | "disable" | "enable"
            if !rest.is_empty() =>
        {
            let name = rest.to_string();
            admin(match word {
                "approve" => AdminRequest::Approve { name },
                "reject" => AdminRequest::Reject { name },
                "approve-bot" => AdminRequest::ApproveBot { name },
                "reject-bot" => AdminRequest::RejectBot { name },
                "disable" => AdminRequest::Disable { name },
                _ => AdminRequest::Enable { name },
            })
        }
        "approve" | "reject" | "approve-bot" | "reject-bot" | "disable" | "enable" => {
            need("the account's name")
        }
        "local" | "federated" if group == "server" && rest.is_empty() => {
            need("the account's name")
        }
        "local" if group == "server" => Input::Confirm(
            Command::Send(ClientMessage::Admin(AdminRequest::SetLocalAccount {
                name: rest.to_string(),
                local: true,
            })),
            local_account_question(rest),
        ),
        "federated" if group == "server" => admin(AdminRequest::SetLocalAccount {
            name: rest.to_string(),
            local: false,
        }),
        "warn" | "suspend" | "unsuspend" | "restrict" | "unrestrict" => {
            staff_account(word, rest).unwrap_or_else(need)
        }
        "log" => {
            use crate::logs::Level;
            match rest.to_lowercase().as_str() {
                "off" => Input::Log(Level::Off),
                "normal" => Input::Log(Level::Normal),
                "detailed" => Input::Log(Level::Detailed),
                "everything" | "trace" => Input::Log(Level::Everything),
                _ => need("off, normal, detailed or everything"),
            }
        }
        _ => Input::Say(format!("No command {word}. Type help for the list.")),
    }
}

/// `server invite create [PEOPLE] [DAYS]`, `list` or `revoke ID`.
fn server_invite(args: &str) -> Input {
    let words: Vec<&str> = args.split_whitespace().collect();
    let number = |w: Option<&&str>| w.map(|w| w.parse::<u32>());
    let invite = |request| Input::Engine(Command::Send(ClientMessage::Invite { request }));
    match words.first().map(|w| w.to_lowercase()).as_deref() {
        Some("create" | "new" | "make") => match (number(words.get(1)), number(words.get(2))) {
            (Some(Err(_)), _) | (_, Some(Err(_))) => Input::Say(
                "Type server invite create, optionally followed by the number of people and days, as in server invite create 5 30.".into(),
            ),
            (uses, days) => invite(InviteRequest::Create {
                uses: uses.and_then(Result::ok),
                days: days.and_then(Result::ok),
            }),
        },
        None | Some("list") => invite(InviteRequest::List),
        Some("revoke" | "withdraw" | "remove") => {
            match words.get(1).and_then(|w| w.parse::<i64>().ok()) {
                Some(id) => invite(InviteRequest::Revoke { id }),
                None => Input::Say(
                    "Type server invite revoke followed by the invite's number from server invite list.".into(),
                ),
            }
        }
        Some(other) => Input::Say(format!(
            "No server invite command {other}. Type server invite create, list or revoke."
        )),
    }
}

/// The device numbered `n` (from 1) in the last list of devices: the
/// command that logs it out, and the question to ask first.
pub fn forget_device(n: usize, devices: &[DeviceInfo]) -> Result<(Command, String), String> {
    let Some(d) = n.checked_sub(1).and_then(|i| devices.get(i)) else {
        return Err(if devices.is_empty() {
            "Type account devices first to list them.".into()
        } else {
            format!("There is no device {n}. Type account devices to list them again.")
        });
    };
    if d.this_device {
        return Err("That is this device. To log it out, type account logout.".into());
    }
    Ok((
        Command::Send(ClientMessage::ForgetDevice { device: Some(d.id) }),
        format!(
            "Log out {}? It must log in again, and be linked again, to be used.",
            d.name
        ),
    ))
}

/// The devices, numbered for `account logout-device N`.
pub fn device_lines(devices: &[DeviceInfo]) -> String {
    if devices.is_empty() {
        return "No devices are logged in.".into();
    }
    devices
        .iter()
        .enumerate()
        .map(|(n, d)| format!("{}: {}.", n + 1, crate::engine::describe_device(d)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The server invites listed, one a line.
pub fn invite_lines(invites: &[InviteInfo]) -> String {
    if invites.is_empty() {
        return "No unused invites.".into();
    }
    invites
        .iter()
        .map(|i| format!("{}.", crate::engine::describe_invite(i)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What to say of an invite just created: how to pass it on.
pub fn invite_made(invite: &InviteInfo, code: &str, link: &str) -> String {
    let people = if invite.uses_left == 1 {
        "one person".to_string()
    } else {
        format!("{} people", invite.uses_left)
    };
    format!(
        "Invite {}: {people} can sign up until {}. Give them the link, or the code with this server's address. It is shown only now.\nLink: {link}\nCode: {code}",
        invite.id,
        crate::history::when(invite.expires_at)
    )
}

/// A talk time limit: a bare number is seconds, or as in 90s or 2m.
fn turn_seconds(word: &str) -> Option<u32> {
    match word.parse::<u32>() {
        Ok(seconds) => Some(seconds),
        Err(_) => {
            let duration = word.parse::<jiff::SignedDuration>().ok()?;
            u32::try_from(duration.as_secs()).ok()
        }
    }
}

/// How long to wait, from a word: 5m, 1h30m, 90s (jiff's friendly
/// format), or a bare number of minutes.
pub fn wait_seconds(word: &str) -> Option<u32> {
    let duration = match word.parse::<u32>() {
        Ok(minutes) => jiff::SignedDuration::from_mins(i64::from(minutes)),
        Err(_) => word.parse::<jiff::SignedDuration>().ok()?,
    };
    u32::try_from(duration.as_secs()).ok()
}

/// How long a suspension lasts, from a word: 7d, 12h, 30m or 2w (jiff's
/// friendly format). A day is 24 hours and a week seven days. `None` if
/// it is not a length of time from one minute to five years.
pub fn suspend_seconds(word: &str) -> Option<u64> {
    let span: jiff::Span = word.parse().ok()?;
    let seconds = span
        .total((
            jiff::Unit::Second,
            jiff::SpanRelativeTo::days_are_24_hours(),
        ))
        .ok()?;
    let most = hermod_proto::MAX_SUSPEND_SECONDS as f64;
    (hermod_proto::MIN_SUSPEND_SECONDS as f64..=most)
        .contains(&seconds)
        .then_some(seconds as u64)
}

/// When a suspension of `seconds` that starts now ends, in this
/// device's own time: "19 December 14:00".
pub fn suspended_until(seconds: u64) -> String {
    let until = jiff::Timestamp::now()
        .as_second()
        .saturating_add(i64::try_from(seconds).unwrap_or(i64::MAX));
    crate::history::when_full(until)
}

/// The account a staff command names, in words: the name as typed, or
/// whoever a report is about for `#N`.
fn account_said(who: &str) -> String {
    match who.strip_prefix('#') {
        Some(number) => format!("whoever report {number} is about"),
        None => who.to_string(),
    }
}

/// `server warn NAME TEXT`, `server suspend NAME TIME [REASON]`, `server
/// unsuspend NAME`, `server restrict NAME [REASON]` and `server
/// unrestrict NAME`. `Err` is what to type after the command.
fn staff_account(word: &str, rest: &str) -> Result<Input, &'static str> {
    let (who, more) = match rest.split_once(char::is_whitespace) {
        Some((who, more)) => (who, more.trim()),
        None => (rest, ""),
    };
    let said = account_said(who);
    let act = |act| Command::StaffAccount {
        who: who.to_string(),
        act,
    };
    Ok(match word {
        "warn" if who.is_empty() || more.is_empty() => {
            return Err("the account's name and the warning");
        }
        "warn" => Input::Engine(act(AccountAct::Warn {
            text: more.to_string(),
        })),
        "suspend" => {
            let (time, reason) = match more.split_once(char::is_whitespace) {
                Some((time, reason)) => (time, reason.trim()),
                None => (more, ""),
            };
            if who.is_empty() || time.is_empty() {
                return Err(
                    "the account's name and how long, as in 7d, 12h or 30m, then the reason if you like",
                );
            }
            let Some(seconds) = suspend_seconds(time) else {
                return Ok(Input::Say(format!(
                    "{time} is not a length of time from one minute to five years: try 7d, 12h or 30m."
                )));
            };
            let told = if reason.is_empty() {
                "until when"
            } else {
                "until when and the reason"
            };
            Input::Confirm(
                act(AccountAct::Suspend {
                    seconds,
                    reason: reason.to_string(),
                }),
                format!(
                    "Suspend {said} until {}? They are logged out on every device at once, cannot log in until then, and are told {told}.",
                    suspended_until(seconds)
                ),
            )
        }
        _ if who.is_empty() => return Err("the account's name"),
        "unsuspend" => Input::Engine(act(AccountAct::Unsuspend)),
        "restrict" => Input::Confirm(
            act(AccountAct::Restrict {
                reason: more.to_string(),
            }),
            format!(
                "Keep {said} out of public channels? They are removed from the public channels they have open, and can open and create none until you let them back in. Contacts and private channels are not touched."
            ),
        ),
        _ => Input::Engine(act(AccountAct::Unrestrict)),
    })
}

/// What a staff member is asked before an account is made local to the
/// server.
pub fn local_account_question(name: &str) -> String {
    format!(
        "Make {name} local to this server? Other servers get the answer for an account that does not exist. The account can reach no other server, and leaves the channels that other servers can reach. Its contacts on other servers stay in its list and cannot be reached. The person cannot change this back."
    )
}

fn admin(request: AdminRequest) -> Input {
    Input::Engine(Command::Send(ClientMessage::Admin(request)))
}

fn status(rest: &str) -> Input {
    let (word, message) = match rest.split_once(char::is_whitespace) {
        Some((w, m)) => (w, m.trim()),
        None => (rest, ""),
    };
    let Some(availability) = crate::settings::availability(word) else {
        return Input::Say(
            "Type status followed by available, away, busy or invisible, and a message if you like."
                .into(),
        );
    };
    Input::Engine(Command::SetStatus(Status {
        availability,
        message: message.to_string(),
    }))
}

/// `on`, `off` or `default`, for reading a conversation's messages aloud.
fn read_aloud(word: &str) -> Option<Option<bool>> {
    match word {
        "on" | "yes" => Some(Some(true)),
        "off" | "no" => Some(Some(false)),
        "default" | "app" | "auto" => Some(None),
        _ => None,
    }
}

/// Who can hear a conversation, one a line, as `channel hear` shows it.
pub fn audience_lines(
    conversation: &Target,
    hearers: &[crate::engine::Hearer],
    online: u32,
    strangers: &[String],
    (disconnected, elsewhere): (&[String], &[String]),
) -> String {
    let name = crate::engine::target_name(conversation);
    let mut lines = vec![format!(
        "{name}: {}.",
        crate::engine::describe_audience(hearers.len() as u32, online)
    )];
    lines.extend(
        hearers
            .iter()
            .map(|h| format!("  {}.", crate::engine::printable(&h.line()))),
    );
    if !strangers.is_empty() {
        lines.push(format!(
            "Besides you and {name}, this conversation has {}: nothing is sent or played until they are taken out.",
            strangers.join(", ")
        ));
    }
    if let Some(line) = disconnected_line(disconnected) {
        lines.push(line);
    }
    if let Some(line) = elsewhere_line(elsewhere) {
        lines.push(line);
    }
    lines.join("\n")
}

/// The members of a channel who disconnected it, in a sentence: they
/// are members, and hear nothing said there until they connect again.
/// `None` when there are none.
pub fn disconnected_line(disconnected: &[String]) -> Option<String> {
    match disconnected {
        [] => None,
        [one] => Some(format!(
            "{} disconnected this channel, and does not hear what is said in it now.",
            crate::engine::printable(one)
        )),
        many => Some(format!(
            "These members disconnected this channel, and do not hear what is said in it now: {}.",
            many.iter()
                .map(|name| crate::engine::printable(name))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The members of a channel who are in it now and listen to another
/// channel, in a sentence: what is said is kept for them as a missed
/// voice message. `None` when there are none.
pub fn elsewhere_line(elsewhere: &[String]) -> Option<String> {
    match elsewhere {
        [] => None,
        [one] => Some(format!(
            "{} listens to another channel now. What is said here is kept for them as a missed voice message.",
            crate::engine::printable(one)
        )),
        many => Some(format!(
            "These members listen to other channels now. What is said here is kept for them as missed voice messages: {}.",
            many.iter()
                .map(|name| crate::engine::printable(name))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// `listen`: how the account listens to its channels.
fn listening(rest: &str) -> Input {
    use crate::engine::{ListenAct, ListenMode};
    let (sub, args) = split_word(rest);
    let act = match (sub.as_str(), args.to_lowercase().as_str()) {
        ("" | "show" | "status", "") => ListenAct::Show,
        ("all", "") => ListenAct::Mode(ListenMode::All),
        ("one", "") => ListenAct::Mode(ListenMode::One),
        ("scan", "") => ListenAct::Mode(ListenMode::Scan),
        ("talkback" | "talk-back", "on") => ListenAct::TalkBack(true),
        ("talkback" | "talk-back", "off") => ListenAct::TalkBack(false),
        ("talkback" | "talk-back", _) => {
            return Input::Say("Type listen talkback followed by on or off.".into());
        }
        _ => {
            return Input::Say(
                "Type listen followed by all, one or scan, or by talkback on or talkback off. listen alone says how you listen."
                    .into(),
            );
        }
    };
    Input::Engine(Command::Listen(act))
}

/// `scan`: the scan list, the priority channel, the hold time and how a
/// change of channel is announced.
fn scanning(rest: &str, ctx: &Context) -> Input {
    use crate::engine::{ListenAct, ListenMode, SwitchAnnounce};
    let (sub, args) = split_word(rest);
    let named = |args: &str| channel(args, ctx);
    let act = match sub.as_str() {
        "" | "list" | "show" => ListenAct::Show,
        "on" if args.is_empty() => ListenAct::Mode(ListenMode::Scan),
        "off" if args.is_empty() => ListenAct::Mode(ListenMode::All),
        "add" => match named(args) {
            Ok(channel) => ListenAct::ScanAdd(channel),
            Err(e) => return Input::Say(e),
        },
        "remove" | "rm" => match named(args) {
            Ok(channel) => ListenAct::ScanRemove(channel),
            Err(e) => return Input::Say(e),
        },
        "priority" if matches!(args.to_lowercase().as_str(), "off" | "none") => {
            ListenAct::Priority(None)
        }
        "priority" => match named(args) {
            Ok(channel) => ListenAct::Priority(Some(channel)),
            Err(e) => return Input::Say(e),
        },
        "hold" => match args.parse::<u8>() {
            Ok(seconds) => ListenAct::Hold(seconds),
            Err(_) => {
                return Input::Say("Type scan hold followed by the seconds, 0 to 30.".into());
            }
        },
        "announce" => match args.to_lowercase().as_str() {
            "speech" | "name" => ListenAct::Announce(SwitchAnnounce::Speech),
            "sound" => ListenAct::Announce(SwitchAnnounce::Sound),
            "off" | "none" => ListenAct::Announce(SwitchAnnounce::Off),
            _ => {
                return Input::Say("Type scan announce followed by speech, sound or off.".into());
            }
        },
        _ => {
            return Input::Say(
                "Type scan followed by add, remove, priority, hold or announce. scan alone says how you listen; scan on and scan off start and stop scanning."
                    .into(),
            );
        }
    };
    Input::Engine(Command::Listen(act))
}

/// `msg TEXT` for the chosen conversation, or `msg NAME: TEXT`. The name
/// must be a conversation's whole name, or a contact's without its server,
/// so a message that starts "re:" does not go to someone called Rebecca.
fn message(rest: &str, ctx: &Context) -> Input {
    let named = rest.split_once(':').and_then(|(name, text)| {
        let item = ctx.items.iter().find(|i| {
            let whole = i.name();
            let local = match hermod_proto::split_channel(whole) {
                Some((local, _)) => local,
                None => hermod_proto::split_address(whole).0,
            };
            [whole, local]
                .iter()
                .any(|n| n.eq_ignore_ascii_case(name.trim()))
        })?;
        Some((Ok(item.target()), text.trim()))
    });
    let (to, text) = named.unwrap_or_else(|| (chosen("", ctx), rest));
    if text.is_empty() {
        return Input::Say("Type msg followed by the message.".into());
    }
    match to {
        Ok(to) => Input::Engine(Command::SendMessage {
            to,
            text: text.to_string(),
            reply_to: None,
        }),
        Err(e) => Input::Say(e),
    }
}

/// How long the server keeps history: `off`, or days of messages and
/// hours of voice.
fn retention(args: &[&str]) -> Result<Retention, String> {
    match args {
        [off] if off.eq_ignore_ascii_case("off") => Ok(Retention::NONE),
        [word] if keep_word(word).is_some() => {
            Ok(keep_word(word).map(|c| c.keep).unwrap_or_default())
        }
        [days, hours] => match (days.parse::<u32>(), hours.parse::<u32>()) {
            (Ok(text_days), Ok(voice_hours)) => Ok(Retention {
                text_days,
                voice_hours,
                ..Retention::ANY
            }),
            _ => Err("Give whole numbers: days of messages, then hours of voice.".into()),
        },
        _ => Err(
            "Give none, day, week, month or all, or days of messages and hours of voice.".into(),
        ),
    }
}

/// A choice of [`crate::engine::KEEP_CHOICES`] by its word, as in `week`.
fn keep_word(word: &str) -> Option<crate::engine::KeepChoice> {
    crate::engine::KEEP_CHOICES
        .into_iter()
        .find(|c| c.word.eq_ignore_ascii_case(word))
}

/// `keep [NAME] WORD`, `keep [NAME] DAYS HOURS` or `keep [NAME] off`: a
/// conversation's Keep on the server for.
fn keep(rest: &str, ctx: &Context) -> Input {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let named = words.len() > 1
        && words[0].parse::<u32>().is_err()
        && !words[0].eq_ignore_ascii_case("off")
        && keep_word(words[0]).is_none();
    let (target, args) = if named {
        (chosen(words[0], ctx), &words[1..])
    } else {
        (chosen("", ctx), &words[..])
    };
    match (target, retention(args)) {
        (Ok(target), Ok(r)) => Input::Engine(Command::SetRetention(target, r)),
        (Err(e), _) | (_, Err(e)) => Input::Say(e),
    }
}

/// `channel SUBCOMMAND [ARGS] [in CHANNEL]`: everything to do with
/// channels. Subcommands act on the chosen channel, or on the one named
/// after a closing `in`.
fn channel_command(rest: &str, ctx: &Context) -> Input {
    let (sub, args) = match rest.split_once(char::is_whitespace) {
        Some((w, r)) => (w.to_lowercase(), r.trim()),
        None => (rest.to_lowercase(), ""),
    };
    let need = |what: &str| Input::Say(format!("Type channel {sub} followed by {what}."));
    match sub.as_str() {
        "" => Input::Say(
            "Type channel followed by create, join, limits, who, hear, info, share, invite, invites, mute, voice or read; staff have more. help lists them."
                .into(),
        ),
        "create" | "new" => {
            // `public` (or `private`) and `open` come first, in any order:
            // private unless public is asked for, and open to other
            // servers or not.
            let (mut public, mut private, mut open, mut name) = (false, false, false, args);
            while let Some((first, rest)) = name.split_once(char::is_whitespace) {
                match first.to_lowercase().as_str() {
                    "public" if !public && !private => public = true,
                    "private" if !private && !public => private = true,
                    "open" if !open => open = true,
                    _ => break,
                }
                name = rest.trim();
            }
            let invite_only = !public;
            if name.is_empty()
                || name.eq_ignore_ascii_case("private")
                || name.eq_ignore_ascii_case("public")
                || name.eq_ignore_ascii_case("open")
            {
                need("the channel's name")
            } else if open {
                Input::Engine(Command::NewChannel(crate::engine::NewChannel {
                    name: name.to_string(),
                    invite_only,
                    open: true,
                    ..Default::default()
                }))
            } else if invite_only {
                Input::Engine(Command::CreatePrivateChannel(name.to_string()))
            } else {
                Input::Engine(Command::CreateChannel(name.to_string()))
            }
        }
        "limits" => Input::Engine(Command::ChannelLimits),
        // Every channel at once.
        "connect" | "disconnect" if args.eq_ignore_ascii_case("all") => {
            Input::Engine(Command::SetAllConnected(sub == "connect"))
        }
        // A server's public list: this account's own, or another's.
        "browse" | "public-list" => match args {
            "" => Input::Engine(Command::PublicChannels(None)),
            domain if !domain.contains(char::is_whitespace) => {
                Input::Engine(Command::PublicChannels(Some(domain.to_string())))
            }
            _ => need("nothing for your server's public list, or another server's domain"),
        },
        "ask" if args.is_empty() => {
            need("the name of a private channel on the public list, as channel browse shows it")
        }
        "ask" => Input::Engine(Command::AskToJoin(args.to_string())),
        // The app says what the channel is and asks before joining.
        "join" | "add" if crate::links::looks_like_link(args) => {
            Input::Engine(Command::AskJoinLink(args.to_string()))
        }
        "join" | "add" if !args.is_empty() => Input::Engine(Command::AddChannel(args.to_string())),
        "join" | "add" => need("the channel's name, or a link to it"),
        "invitations" | "invites" | "inv" => Input::Invitations(args.to_string()),
        // The engine says what leaving means, and the terminal asks
        // ([`leaving`]).
        "erase-copy"=>match args.parse(){
            Ok(n)=>Input::Confirm(Command::EraseCopy(n),"Erase this closed copy and its local history?".into()),
            Err(_)=>need("the number shown with the closed copy"),
        },
        "leave" => match channel(args, ctx) {
            Ok(name) => Input::Engine(Command::Leaving(name)),
            Err(e) => Input::Say(e),
        },
        "report" => report_channel(args, ctx),
        // Free text: for the chosen channel only.
        "nickname" | "nick" => {
            let channel = match channel("", ctx) {
                Ok(c) => c,
                Err(e) => return Input::Say(e),
            };
            if args.is_empty() {
                return need("your own name for the channel, or off");
            }
            let nickname = (!args.eq_ignore_ascii_case("off")).then(|| args.to_string());
            Input::Engine(Command::SetNickname { channel, nickname })
        }
        // Keys use the full address shown by channel hear. Offer
        // numbers must never be interpreted as account names, and
        // a channel name can itself include a server address.
        "words" | "verify" | "unverify" | "accept"
            if sub != "accept" || args.split_whitespace().next().is_some_and(|word|word.contains('@')) => {
            if args.is_empty() || args.contains(char::is_whitespace) {
                return need("the member's address, as channel hear shows it");
            }
            let who = args.to_string();
            Input::Engine(match sub.as_str() {
                "words" => Command::SafetyWords(who),
                "verify" => Command::SetVerified(who, true),
                "unverify" => Command::SetVerified(who, false),
                _ => Command::AcceptKeys(who),
            })
        }
        "welcome" => {
            let channel = match channel("", ctx) {
                Ok(c) => c,
                Err(e) => return Input::Say(e),
            };
            let what = if args.eq_ignore_ascii_case("off") {
                Moderate::Welcome(String::new())
            } else if !args.is_empty() {
                Moderate::Welcome(args.to_string())
            } else {
                return need("the message, or off");
            };
            Input::Engine(Command::Moderate { channel, what })
        }
        _ => {
            let (args, named) = in_channel(args, ctx);
            // A bare name works too where nothing else follows.
            let (args, named) = match (named, sub.as_str()) {
                (
                    None,
                    "who" | "hear" | "info" | "show" | "rules" | "share" | "link" | "open" | "mute" | "unmute" | "delete" | "connect"
                    | "disconnect",
                ) if !args.is_empty() && !(sub == "link" && is_link_word(args)) => {
                    ("", Some(args))
                }
                (named, _) => (args, named),
            };
            let channel = match channel(named.unwrap_or(""), ctx) {
                Ok(c) => c,
                Err(e) => return Input::Say(e),
            };
            match sub.as_str() {
                "who" => Input::Engine(Command::Who(channel)),
                "connect" | "disconnect" => Input::Engine(Command::SetConnected(
                    Target::Channel(channel),
                    sub == "connect",
                )),
                "hear" => Input::Engine(Command::WhoCanHear(Target::Channel(channel))),
                "mute" | "unmute" => {
                    Input::Engine(Command::SetMuted(Target::Channel(channel), sub == "mute"))
                }
                "pin" | "unpin" => match pinning(sub == "pin", args) {
                    (pin, "") => Input::Engine(pin.command(Target::Channel(channel))),
                    _ => need("nothing, here, or here account"),
                },
                "voice" => match voice_muted(args) {
                    Some(muted) => {
                        Input::Engine(Command::SetVoiceMuted(Target::Channel(channel), muted))
                    }
                    None => need("on or off"),
                },
                "volume" => match split_word(args) {
                    (here, level) if here.eq_ignore_ascii_case("here") => {
                        match local_volume(level) {
                            Some(level) => Input::Engine(Command::SetLocalVolume(
                                Target::Channel(channel),
                                level,
                            )),
                            None => need(LOCAL_VOLUME_NEEDED),
                        }
                    }
                    _ => match volume(args) {
                        Some(level) => {
                            Input::Engine(Command::SetVolume(Target::Channel(channel), level))
                        }
                        None => need(VOLUME_NEEDED),
                    },
                },
                "read" => match read_aloud(&args.to_lowercase()) {
                    Some(read) => {
                        Input::Engine(Command::SetReadAloud(Target::Channel(channel), read))
                    }
                    None => need("on, off or default"),
                },
                "share" | "link" => channel_link(channel, args),
                "reports" => channel_reports(channel, args),
                "requests" => channel_requests(channel, args),
                "listed" => channel_listed(channel, args),
                "successor" if args.is_empty()=>need("a member's name or clear"),
                "successor" => Input::Engine(Command::Ownership{channel,what:if args=="clear"{
                    crate::engine::Ownership::Clear
                }else{crate::engine::Ownership::Successor(args.to_string())}}),
                "accept"|"decline"|"withdraw"=>match args.parse::<usize>(){
                    Ok(n) if n>0=>Input::Engine(Command::Ownership{channel,what:match sub.as_str(){
                        "accept"=>crate::engine::Ownership::Accept(n),
                        "withdraw"=>crate::engine::Ownership::Withdraw(n),
                        _=>crate::engine::Ownership::Decline(n),
                    }}),
                    _=>need("the offer number"),
                },
                "hand-over" | "handover" if args.is_empty() => {
                    need("the name of someone in the channel, to make its Owner")
                }
                "hand-over" | "handover" => Input::Engine(Command::HandOver {
                    channel,
                    to: args.to_string(),
                }),
                "invite" if args.is_empty() => need("a contact's name"),
                "invite" => Input::Engine(Command::InviteToChannel {
                    channel,
                    who: args.to_string(),
                }),
                _ => match moderate(&sub, args) {
                    Ok(what) => match confirm_moderation(&channel, &what, ctx) {
                        Some(question) => {
                            Input::Confirm(Command::Moderate { channel, what }, question)
                        }
                        None => Input::Engine(Command::Moderate { channel, what }),
                    },
                    Err(e) => Input::Say(e),
                },
            }
        }
    }
}

/// `contact report [NAME]`: tell the server's admins about someone,
/// a contact or anyone by full address. Without a name, the selected
/// contact.
fn report_person(args: &str, ctx: &Context) -> Input {
    let (named, options) = match report_options(args) {
        Ok(read) => read,
        Err(problem) => return Input::Say(problem),
    };
    let who = match (named.as_str(), ctx.current) {
        ("", Some(Target::Contact(name))) => name.clone(),
        ("", _) => {
            return Input::Say(format!(
                "Type contact report and their name or address. No item of a conversation goes with it: to show what they said, use history report. {REPORT_OPTIONS}"
            ));
        }
        (name, _) => name.to_string(),
    };
    Input::Engine(Command::ReportReview(review(
        ReportWho::Person(who),
        None,
        options,
    )))
}

/// `channel report [in CHANNEL]`: tell the server's admins about a
/// channel, with its welcome message if this device has it.
fn report_channel(args: &str, ctx: &Context) -> Input {
    let (named, options) = match report_options(args) {
        Ok(read) => read,
        Err(problem) => return Input::Say(problem),
    };
    let named = named
        .strip_prefix("in ")
        .or_else(|| named.strip_prefix("In "))
        .unwrap_or(&named);
    let name = match channel(named, ctx) {
        Ok(name) => name,
        Err(e) => return Input::Say(e),
    };
    let welcome = !options.omit_welcome;
    let mut request = review(
        ReportWho::Channel(name.clone()),
        Some(Target::Channel(name)),
        options,
    );
    request.welcome = welcome;
    Input::Engine(Command::ReportReview(request))
}

/// Whether what follows `channel link` starts with one of its own
/// words, and so is not a channel's name.
fn is_link_word(args: &str) -> bool {
    matches!(
        split_word(args).0.as_str(),
        "create" | "new" | "list" | "revoke" | "revoke-all"
    )
}

/// What `channel link create` takes.
const CONTACT_LINK_CREATE: &str = "Type contact link create, then any of these: expires and a time such as 45m, 1h, 7d or 2w, at most 366 days, or never; uses and a number from 1 to 100000, or unlimited; label and a note, which comes last. Without them a link lasts 7 days and lets 1 person send you a contact request.";

/// What a contact link is told that was asked to make someone a guest
/// or a listener.
const CONTACT_LINK_NO_PASS: &str =
    "A contact link makes nobody a guest or a Listener: those are for invite links to channels.";

/// `contact link`: a link that lets its holder send this account a
/// contact request. `contact link create` takes its limits, `contact
/// link list` lists the open ones, `contact link revoke N` and `contact
/// link revoke all` end them.
fn contact_link(args: &str) -> Input {
    use crate::engine::ContactLinkAct;
    let act = |act| Input::Engine(Command::ContactLink(act));
    let (word, rest) = split_word(args);
    match word.as_str() {
        "" => act(ContactLinkAct::Create(crate::engine::contact_link_terms())),
        "create" | "new" => {
            match link_terms_from(rest, crate::engine::contact_link_terms(), CONTACT_LINK_CREATE)
            {
                Ok(terms) if terms.guest.is_some() || terms.listener => {
                    Input::Say(CONTACT_LINK_NO_PASS.into())
                }
                Ok(terms) => act(ContactLinkAct::Create(terms)),
                Err(problem) => Input::Say(problem),
            }
        }
        "list" if rest.is_empty() => act(ContactLinkAct::List),
        "revoke" if matches!(rest, "all" | "everything") => Input::Confirm(
            Command::ContactLink(ContactLinkAct::RevokeAll),
            "Revoke every contact link? Nobody new can send you a contact request with them afterward. Your contacts stay.".into(),
        ),
        "revoke" => match rest.parse::<u64>() {
            Ok(link) => act(ContactLinkAct::Revoke(link)),
            Err(_) => Input::Say(
                "Type contact link revoke and the link's number, which contact link list shows, or contact link revoke all."
                    .into(),
            ),
        },
        _ => Input::Say(
            "Type contact link for a link, contact link create for one with its own limits, contact link list for the open links, contact link revoke and a number, or contact link revoke all."
                .into(),
        ),
    }
}

const LINK_CREATE: &str = "Type channel link create, then any of these: expires and a time such as 45m, 1h, 7d or 2w, at most 366 days, or never; uses and a number from 1 to 100000, or unlimited; guest and 1h, 1d, 7d or any time up to 30d, for a guest pass; listen-only, for a link that makes whoever joins a Listener; label and a note, which comes last. Without them a link lasts 7 days, lets 25 people in, and makes them members.";

/// `channel link`: a link to the channel with the usual limits.
/// `channel link create` takes the limits, `channel link list` lists
/// the open links, `channel link revoke N` revokes one, and `channel
/// link revoke-all` revokes them all.
fn channel_link(channel: String, args: &str) -> Input {
    let (word, rest) = split_word(args);
    match word.as_str() {
        "" => Input::Engine(Command::ChannelLink(channel)),
        "create" | "new" => match link_terms(rest) {
            Ok(terms) => Input::Engine(Command::CreateChannelLink { channel, terms }),
            Err(problem) => Input::Say(problem),
        },
        "list" if rest.is_empty() => Input::Engine(Command::ChannelLinks(channel)),
        "revoke" => match rest.parse::<u64>() {
            Ok(link) => Input::Engine(Command::RevokeChannelLink { channel, link }),
            Err(_) => Input::Say(
                "Type channel link revoke and the link's number, which channel link list shows."
                    .into(),
            ),
        },
        "revoke-all" if rest.is_empty() => {
            let question = format!(
                "Revoke every invite link to {channel}? Nobody can join with them afterward. The channel's key does not change, nobody is banned, and its members stay."
            );
            Input::Confirm(Command::RevokeChannelLinks(channel), question)
        }
        _ => Input::Say(
            "Type channel link for a link, channel link create for one with its own limits, channel link list for the open links, channel link revoke and a number to revoke one, or channel link revoke-all."
                .into(),
        ),
    }
}

/// The limits of a new invite link, as typed after `channel link
/// create`.
fn link_terms(args: &str) -> Result<crate::engine::LinkTerms, String> {
    link_terms_from(args, crate::engine::LinkTerms::default(), LINK_CREATE)
}

/// The limits typed in `args`, on top of `terms`; `help` is said when
/// they do not read.
fn link_terms_from(
    args: &str,
    mut terms: crate::engine::LinkTerms,
    help: &str,
) -> Result<crate::engine::LinkTerms, String> {
    let mut rest = args.trim();
    while !rest.is_empty() {
        let (word, after) = split_word(rest);
        if word == "label" {
            if after.is_empty() {
                return Err(help.into());
            }
            terms.label = Some(after.to_string());
            break;
        }
        // Whoever joins only listens: a word by itself.
        if matches!(word.as_str(), "listen-only" | "listener") {
            terms.listener = true;
            rest = after;
            continue;
        }
        let (value, after) = split_word(after);
        match word.as_str() {
            // A guest pass, and how long the guest stays.
            "guest" => {
                terms.guest = match value.as_str() {
                    "off" | "no" | "none" => None,
                    value => Some(link_lasts(value).ok().flatten().ok_or(help)?),
                }
            }
            "expires" | "lasts" => {
                terms.expires_in = link_lasts(&value).map_err(|_| help.to_string())?;
            }
            "uses" => {
                terms.uses = match value.as_str() {
                    "unlimited" | "any" => None,
                    n => Some(n.parse::<u32>().ok().ok_or(help)?),
                }
            }
            _ => return Err(help.into()),
        }
        rest = after;
    }
    // What a link can be is checked in one place, for every app and
    // server. A label is checked when the link is made, and said then.
    match terms.ticket_terms() {
        Ok(_) | Err(hermod_proto::BadTicketTerms::Label) => Ok(terms),
        Err(_) => Err(help.into()),
    }
}

/// How long a link lasts, in seconds: `45m`, `1h`, `7d`, `2w`, or
/// `never`. Read by jiff, as the other lengths of time are; a day is 24
/// hours and a week seven days.
fn link_lasts(value: &str) -> Result<Option<u32>, String> {
    if matches!(value, "never" | "none") {
        return Ok(None);
    }
    value
        .parse::<jiff::Span>()
        .ok()
        .and_then(|span| {
            span.total((
                jiff::Unit::Second,
                jiff::SpanRelativeTo::days_are_24_hours(),
            ))
            .ok()
        })
        .filter(|seconds| (1.0..=f64::from(hermod_proto::MOST_TICKET_SECONDS)).contains(seconds))
        .map(|seconds| Some(seconds as u32))
        .ok_or_else(|| LINK_CREATE.to_string())
}

/// `channel requests`, for the admins of a private channel on the
/// public list: who waits to join. `channel requests let-in NAME` lets
/// someone in, `channel requests decline NAME` declines, and `channel
/// requests on` or `off` says whether the channel takes requests.
fn channel_requests(channel: String, args: &str) -> Input {
    let (word, rest) = split_word(args);
    let answer = |let_in| {
        if rest.is_empty() {
            return Input::Say(format!(
                "Type channel requests {word} and the address of someone who asked, as channel requests shows it."
            ));
        }
        Input::Engine(Command::AnswerJoinRequest {
            channel: channel.clone(),
            who: rest.to_string(),
            let_in,
        })
    };
    match word.as_str() {
        "" | "list" if rest.is_empty() => Input::Engine(Command::JoinRequests(channel)),
        "on" | "off" if rest.is_empty() => Input::Engine(Command::Moderate {
            channel,
            what: Moderate::JoinRequests(word == "on"),
        }),
        "let-in" | "letin" | "accept" => answer(true),
        "decline" => answer(false),
        _ => Input::Say(
            "Type channel requests for who waits to join, channel requests let-in and an address to let someone in, channel requests decline and an address to decline, or channel requests on or off to say whether the channel takes requests. Each can end with in and the channel's name."
                .into(),
        ),
    }
}

/// `channel listed on [DESCRIPTION]` puts a private channel on its
/// server's public list, after asking, and `channel listed off` takes
/// it off.
fn channel_listed(channel: String, args: &str) -> Input {
    let (word, rest) = split_word(args);
    match word.as_str() {
        "on" => {
            let question = format!(
                "{} Put it on the list?",
                crate::engine::listing_notice(&channel)
            );
            let description = (!rest.is_empty()).then(|| rest.to_string());
            Input::Confirm(
                Command::Moderate {
                    channel,
                    what: Moderate::List { description },
                },
                question,
            )
        }
        "off" if rest.is_empty() => Input::Engine(Command::Moderate {
            channel,
            what: Moderate::Unlist,
        }),
        _ => Input::Say(
            "Type channel listed on, with a short description after it if you like, to put the channel on the public list, or channel listed off to take it off."
                .into(),
        ),
    }
}

/// `channel reports`, for a channel's staff: the reports members sent
/// them, which this device keeps. `channel reports N` reads one,
/// `channel reports delete N` deletes one, and `channel reports on` or
/// `off` says whether the channel takes them.
fn channel_reports(channel: String, args: &str) -> Input {
    use crate::engine::ChannelReportAct;
    let (word, rest) = split_word(args);
    let reports = |act| Command::ChannelReports {
        channel: channel.clone(),
        act,
    };
    match (word.as_str(), rest.parse::<i64>()) {
        ("" | "list", _) if rest.is_empty() => Input::Engine(reports(ChannelReportAct::List)),
        ("on" | "off", _) if rest.is_empty() => Input::Engine(Command::Moderate {
            channel,
            what: Moderate::Reports(word == "on"),
        }),
        ("delete", Ok(n)) if n > 0 => Input::Confirm(
            reports(ChannelReportAct::Delete(n)),
            format!(
                "Delete report {n} about {channel} from this device? Whoever sent it is not told, and the other Admins keep their copies."
            ),
        ),
        (number, _) if rest.is_empty() && number.parse::<i64>().is_ok_and(|n| n > 0) => {
            Input::Engine(reports(ChannelReportAct::Show(
                number.parse().unwrap_or_default(),
            )))
        }
        _ => Input::Say(
            "Type channel reports for the reports sent to the channel's Admins, channel reports and a number to read one, channel reports delete and a number to delete one from this device, or channel reports on or off to say whether the channel takes them. Each can end with in and the channel's name."
                .into(),
        ),
    }
}

/// One line for each report an [`crate::engine::Event::ChannelReports`]
/// holds, and how to read one.
pub fn channel_report_lines(
    channel: &str,
    reports: &[crate::engine::ChannelReportShown],
) -> Vec<String> {
    if reports.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = reports.iter().map(|r| r.line.clone()).collect();
    lines.push(format!(
        "Type channel reports and a report's number, then in {channel}, to read it."
    ));
    lines
}

/// `account reports` and `account reports withdraw N`, and the drafts:
/// `account reports drafts`, `account reports draft N` and `account
/// reports draft delete N`.
fn sent_reports(args: &str) -> Input {
    use crate::engine::ReportDraftAct;
    let (word, rest) = split_word(args);
    if word == "drafts" && rest.is_empty() {
        return Input::Engine(Command::ReportDrafts(ReportDraftAct::List));
    }
    if word == "draft" {
        let (first, second) = split_word(rest);
        let number = |text: &str| text.parse::<i64>().ok().filter(|n| *n > 0);
        return match (first.as_str(), number(&first), number(second)) {
            // The engine gives the report back in words, and the app
            // asks before it goes.
            (_, Some(n), _) if second.is_empty() => {
                Input::Engine(Command::ReportDrafts(ReportDraftAct::Review(n)))
            }
            ("delete", _, Some(n)) => Input::Confirm(
                Command::ReportDrafts(ReportDraftAct::Delete(n)),
                format!("Delete draft {n} from this device? The report in it is not sent."),
            ),
            _ => Input::Say(
                "Type account reports drafts for the reports that were not sent, account reports draft and a number from that list to read one and send it, or account reports draft delete and its number."
                    .into(),
            ),
        };
    }
    match (word.as_str(), rest.parse::<usize>()) {
        ("", _) | ("list", _) => Input::Engine(Command::SentReports),
        ("withdraw", Ok(n)) if n > 0 => Input::Confirm(
            Command::WithdrawReport(n),
            format!(
                "Take back report {n}? What it held is deleted from your server, and its Admins no longer see it."
            ),
        ),
        _ => Input::Say(
"Type account reports for the reports you sent, account reports withdraw and a report's number from that list to take it back, or account reports drafts for the reports that were not sent."
                .into(),
        ),
    }
}

/// `server report N`, `server resolve N OUTCOME`, `server delete-report
/// N` and `server forward N`, for server staff.
fn staff_report(sub: &str, args: &str) -> Input {
    let (which, rest) = split_word(args);
    let Some(number) = which.parse::<u32>().ok().filter(|n| *n > 0) else {
        return Input::Say(format!(
            "Type server {sub} followed by the report's number from server reports."
        ));
    };
    let staff = |act| Command::StaffReport { number, act };
    match sub {
        "report" => Input::Engine(staff(ReportAct::Show)),
        "case-suspend" => Input::Confirm(
            staff(ReportAct::Channel(ServerChannelAction::Suspend(
                rest.into(),
            ))),
            format!(
                "Suspend the channel in report {number} for everyone until staff lift the suspension?"
            ),
        ),
        "case-delete" => Input::Confirm(
            staff(ReportAct::Channel(ServerChannelAction::Close)),
            format!(
                "Permanently delete the channel in report {number}, including its settings and stored history for everyone?"
            ),
        ),
        "case-lift" => Input::Engine(staff(ReportAct::Channel(ServerChannelAction::Unsuspend))),
        "forward" => Input::Engine(staff(ReportAct::Forward)),
        "delete-report" => Input::Confirm(
            staff(ReportAct::Delete),
            format!(
                "Delete report {number}? It and what it holds are deleted. Its reporter is not told."
            ),
        ),
        _ => match hermod_proto::ReportOutcome::named(rest) {
            Some(outcome) => Input::Engine(staff(ReportAct::Resolve(outcome))),
            None => Input::Say(format!(
                "Type server resolve {number} followed by acted (you acted on it), no-action (you looked and did nothing) or false (it was false, which counts against its reporter). The reporter is told that it was looked at, never which."
            )),
        },
    }
}

/// What is asked before a channel on its own server only is opened to
/// other servers. `domain` is that server's.
pub fn open_question(channel: &str, domain: &str) -> String {
    format!(
        "Opening {channel} to other servers moves it to {}. Old links stop working.",
        hermod_proto::channel_address(channel, domain)
    )
}

/// What is asked before someone is kicked from a private channel
/// with a change of its key, in every app.
pub fn kick_key_question(who: &str, channel: &str) -> String {
    format!(
        "Kick {who} from {channel} and change the channel's key? {who} is removed and needs a new invite link to come back. The device of every member changes to the new key, which takes a moment, and the invite links made before stop working. Use this when you do not trust the server that hosts the channel to keep {who} out."
    )
}

/// Whether the channel `name` in the list is private.
fn is_private(name: &str, ctx: &Context) -> bool {
    matches!(find(name, ctx.items), Ok(Item::Channel(c)) if c.private)
}

/// The question to ask before a moderation command that is hard to undo,
/// if it is one.
fn confirm_moderation(channel: &str, what: &Moderate, ctx: &Context) -> Option<String> {
    // Opening a channel that is open already asks nothing: the app says
    // that it is.
    if matches!(what, Moderate::OpenToServers) {
        return match find(channel, ctx.items) {
            Ok(Item::Channel(c)) if c.local => {
                c.on.as_deref().map(|domain| open_question(&c.name, domain))
            }
            _ => None,
        };
    }
    Some(match what {
        Moderate::Ban(who) => {
            // A whole server is an at sign and its domain.
            let who = match who.trim().strip_prefix('@') {
                Some(server) => format!("everyone on {server}"),
                None => who.clone(),
            };
            if is_private(channel, ctx) {
                format!(
                    "Ban {who} from {channel}? They are removed and cannot rejoin, and the channel gets a new key."
                )
            } else {
                format!("Ban {who} from {channel}? They are removed and cannot rejoin.")
            }
        }
        Moderate::Close => format!(
            "Delete {channel} for everyone? Its history and settings are deleted on the server, and this cannot be undone."
        ),
        Moderate::KickRekey(who) => kick_key_question(who, channel),
        Moderate::RemoveServer(server) => format!(
            "Take {server} off {channel}'s list of servers? People on it are removed and cannot rejoin."
        ),
        _ => return None,
    })
}

/// Splits a closing `in CHANNEL` off `args`, if it names a channel in the
/// list. `in` is matched in any case on `args` itself, so the split falls
/// where it was found whatever other letters change size when lowered.
fn in_channel<'a>(args: &'a str, ctx: &Context) -> (&'a str, Option<&'a str>) {
    let is_in = |at: usize, word: &str| {
        args.get(at..at + word.len())
            .is_some_and(|w| w.eq_ignore_ascii_case(word))
    };
    let at = if is_in(0, "in ") {
        Some(0)
    } else {
        args.char_indices()
            .map(|(i, _)| i)
            .rfind(|&i| is_in(i, " in "))
            .map(|at| at + 1)
    };
    match at {
        Some(at) => {
            let name = args[at + 3..].trim();
            if matches!(find(name, ctx.items), Ok(Item::Channel(_))) {
                (args[..at].trim(), Some(name))
            } else {
                (args, None)
            }
        }
        None => (args, None),
    }
}

const STAFF_NEEDED: &str =
    "Type channel staff followed by the person's address and owner, admin, moderator or none.";

/// Someone put on a channel's staff at `level`, or (`None`) off it.
fn who_level(what: &str, arg: &str, level: Option<Level>) -> Result<Moderate, String> {
    if arg.is_empty() {
        Err(format!(
            "Type channel {what} followed by the person's address."
        ))
    } else {
        Ok(Moderate::Staff(arg.to_string(), level))
    }
}

/// What `channel listener` takes.
const LISTENER_NEEDED: &str = "Type channel listener followed by the person's address to make them a Listener, who hears and reads and cannot talk, write or react. Add off to make them a full member again, as in channel listener sam@example.org off.";

/// A channel staff subcommand, with what follows it.
fn moderate(what: &str, arg: &str) -> Result<Moderate, String> {
    let args: Vec<&str> = arg.split_whitespace().collect();
    let who = |make: fn(String) -> Moderate| {
        if arg.is_empty() {
            Err(format!(
                "Type channel {what} followed by the person's address."
            ))
        } else {
            Ok(make(arg.to_string()))
        }
    };
    match what {
        "info" | "show" | "rules" => Ok(Moderate::Show),
        "open" if !arg.is_empty() => Err(format!(
            "Type channel {what}, or channel {what} followed by the channel's name."
        )),
        "open" => Ok(Moderate::OpenToServers),
        "limit" => arg.parse::<u32>().map(Moderate::TalkLimit).map_err(|_| {
            "Type channel limit followed by the talk time limit in seconds, or 0 for the server's."
                .into()
        }),
        "kick" => who(Moderate::Kick),
        "kick-and-change-key" | "kick-key" => who(Moderate::KickRekey),
        "ban" => who(Moderate::Ban),
        "unban" => who(Moderate::Unban),
        "keep-guest" => who(Moderate::KeepGuest),
        // channel listener NAME, and channel listener NAME off for a
        // full member again.
        "listener" => match arg.rsplit_once(char::is_whitespace) {
            _ if arg.is_empty() => Err(LISTENER_NEEDED.into()),
            Some((name, word)) if matches!(word.to_lowercase().as_str(), "off" | "no") => {
                match name.trim() {
                    "" => Err(LISTENER_NEEDED.into()),
                    name => Ok(Moderate::Listener(name.to_string(), false)),
                }
            }
            Some((name, word)) if matches!(word.to_lowercase().as_str(), "on" | "yes") => {
                match name.trim() {
                    "" => Err(LISTENER_NEEDED.into()),
                    name => Ok(Moderate::Listener(name.to_string(), true)),
                }
            }
            _ => Ok(Moderate::Listener(arg.to_string(), true)),
        },
        "servers" if arg.is_empty() => Ok(Moderate::Show),
        "allow-server" | "remove-server" if args.len() != 1 => Err(format!(
            "Type channel {what} followed by the server's domain, like example.org."
        )),
        "allow-server" => Ok(Moderate::AllowServer(arg.to_string())),
        "remove-server" => Ok(Moderate::RemoveServer(arg.to_string())),
        "any-server" if arg.is_empty() => Ok(Moderate::AnyServer),
        "member-invites" => match arg.to_lowercase().as_str() {
            "on" => Ok(Moderate::MemberInvites(true)),
            "off" => Ok(Moderate::MemberInvites(false)),
            _ => Err("Type channel member-invites on or off.".into()),
        },
        "servers" | "any-server" => Err(format!(
            "Type channel {what}, or channel {what} followed by in and the channel's name."
        )),
        "delete" if !arg.is_empty() => Err(format!(
            "Type channel {what}, or channel {what} followed by the channel's name."
        )),
        "delete" => Ok(Moderate::Close),
        // Short for channel staff NAME admin, and so on.
        "owner" | "admin" | "moderator" | "mod" => {
            let level = Level::named(if what == "mod" { "moderator" } else { what });
            who_level(what, arg, level)
        }
        "unadmin" | "unstaff" => who_level(what, arg, None),
        "staff" => match arg.rsplit_once(char::is_whitespace) {
            Some((name, level)) => match level.to_lowercase().as_str() {
                "none" | "off" | "member" => who_level(what, name.trim(), None),
                word => match Level::named(word) {
                    Some(level) => who_level(what, name.trim(), Some(level)),
                    None => Err(STAFF_NEEDED.into()),
                },
            },
            None => Err(STAFF_NEEDED.into()),
        },
        "keep" => retention(&args).map(Moderate::History),
        // channel set history-for-newcomers day, or without set.
        "set" => match arg.split_once(char::is_whitespace) {
            Some((setting, value)) if !matches!(setting, "set") => {
                moderate(&setting.to_lowercase(), value.trim())
            }
            _ => Err(
                "Type channel set followed by history-for-newcomers or guest-history and its value."
                    .into(),
            ),
        },
        "history-for-newcomers" | "newcomers" => {
            use hermod_proto::moderation::NewcomerHistory as N;
            match arg.to_lowercase().as_str() {
                "none" | "off" => Ok(Moderate::NewcomerHistory(N::None)),
                "hour" => Ok(Moderate::NewcomerHistory(N::Hour)),
                "day" => Ok(Moderate::NewcomerHistory(N::Day)),
                "week" => Ok(Moderate::NewcomerHistory(N::Week)),
                "all" => Ok(Moderate::NewcomerHistory(N::All)),
                _ => Err(
                    "Type channel set history-for-newcomers followed by none, hour, day, week or all."
                        .into(),
                ),
            }
        }
        "guest-history" => match arg.to_lowercase().as_str() {
            "on" => Ok(Moderate::GuestHistory(true)),
            "off" => Ok(Moderate::GuestHistory(false)),
            _ => Err("Type channel set guest-history on or off.".into()),
        },
        "quality" => channel_quality(arg),
        other => Err(format!(
            "No channel command {other}. Type help for the list."
        )),
    }
}

/// `channel quality LOWEST HIGHEST`, `channel quality ONLY`, or `channel
/// quality any`.
fn channel_quality(arg: &str) -> Result<Moderate, String> {
    use hermod_proto::moderation::{QualityRange, VoiceQuality};
    let wrong = || {
        "Type channel quality followed by the lowest and highest quality allowed, from minimal, ultra-low, very-low, low, medium, standard, high and uhq, or one of them alone, or any.".to_string()
    };
    let words: Vec<&str> = arg.split_whitespace().filter(|w| *w != "to").collect();
    let quality = |w: &str| VoiceQuality::named(w).ok_or_else(wrong);
    match words.as_slice() {
        ["any"] => Ok(Moderate::Quality(None)),
        [only] => {
            let q = quality(only)?;
            Ok(Moderate::Quality(Some(QualityRange {
                lowest: q,
                highest: q,
            })))
        }
        [a, b] => {
            let (a, b) = (quality(a)?, quality(b)?);
            Ok(Moderate::Quality(Some(QualityRange {
                lowest: a.min(b),
                highest: a.max(b),
            })))
        }
        _ => Err(wrong()),
    }
}

/// The conversation `name` names, or the chosen one if it is empty.
/// `read all`, `read [NAME]`, `unread [NAME]` and `undo`: marking what
/// waits as read and heard on every device, or a conversation as unread.
fn marking(word: &str, rest: &str, ctx: &Context) -> Input {
    match word {
        "undo" if rest.is_empty() => Input::Engine(Command::UndoMark),
        "undo" => Input::Say("undo takes nothing after it.".into()),
        "read" if rest.eq_ignore_ascii_case("all") => Input::Engine(Command::MarkRead(None)),
        "read" => match chosen(rest, ctx) {
            Ok(target) => Input::Engine(Command::MarkRead(Some(target))),
            Err(e) => Input::Say(e),
        },
        _ => match chosen(rest, ctx) {
            Ok(conversation) => Input::Engine(Command::MarkUnread {
                conversation,
                id: None,
            }),
            Err(e) => Input::Say(e),
        },
    }
}

fn chosen(name: &str, ctx: &Context) -> Result<Target, String> {
    if name.is_empty() {
        return ctx
            .current
            .cloned()
            .ok_or_else(|| "Choose a conversation first, with go, or name one.".to_string());
    }
    find(name, ctx.items).map(Item::target)
}

fn channel(name: &str, ctx: &Context) -> Result<String, String> {
    match chosen(name, ctx)? {
        Target::Channel(name) => Ok(name),
        Target::Contact(name) => Err(format!("{name} is a contact, not a channel.")),
    }
}

fn contact(name: &str, ctx: &Context) -> Result<String, String> {
    match chosen(name, ctx)? {
        Target::Contact(name) => Ok(name),
        Target::Channel(name) => Err(format!("{name} is a channel, not a contact.")),
    }
}

/// A conversation by its number in the list, its name, or the start of
/// its name if only one starts that way.
pub fn find<'a>(name: &str, items: &'a [Item]) -> Result<&'a Item, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Name a conversation, or give its number from list.".into());
    }
    if let Ok(n) = name.parse::<usize>() {
        return n
            .checked_sub(1)
            .and_then(|i| items.get(i))
            .ok_or_else(|| format!("There is no number {n}; list has {}.", items.len()));
    }
    if let Some(item) = items.iter().find(|i| i.name().eq_ignore_ascii_case(name)) {
        return Ok(item);
    }
    // A channel goes by the nickname this account gave it too.
    let nickname = |i: &Item| match i {
        Item::Channel(c) => c.nickname.as_deref().map(str::to_lowercase),
        Item::Contact(_) => None,
    };
    if let Some(item) = items
        .iter()
        .find(|i| nickname(i).is_some_and(|n| n == name.to_lowercase()))
    {
        return Ok(item);
    }
    // A channel may be typed with its # or & in front, and one on
    // another server may be found by the start of its name without it.
    let sign = hermod_proto::CHANNEL_SIGN;
    let unsigned = |text: &str| {
        text.strip_prefix(sign)
            .or_else(|| text.strip_prefix(hermod_proto::LOCAL_CHANNEL_SIGN))
            .unwrap_or(text)
            .to_lowercase()
    };
    let channels = || {
        items
            .iter()
            .filter(|i| matches!(i.target(), Target::Channel(_)))
    };
    let typed = unsigned(name);
    if let Some(item) = channels().find(|i| unsigned(i.name()) == typed) {
        // Without the sign, `General@example.org` reads as a person.
        if name.starts_with(sign)
            || name.starts_with(hermod_proto::LOCAL_CHANNEL_SIGN)
            || !name.contains('@')
        {
            return Ok(item);
        }
        return Err(format!(
            "A channel's address starts with #. If you mean the channel, type #{name}."
        ));
    }
    let lower = name.to_lowercase();
    let starts: Vec<&Item> = items
        .iter()
        .filter(|i| {
            i.name().to_lowercase().starts_with(&lower)
                || nickname(i).is_some_and(|n| n.starts_with(&lower))
                || (matches!(i.target(), Target::Channel(_))
                    && !name.contains('@')
                    && unsigned(i.name()).starts_with(&typed))
        })
        .collect();
    match starts.as_slice() {
        [one] => Ok(one),
        [] => Err(format!(
            "No conversation called {name}. Type list to see them."
        )),
        many => Err(format!(
            "{name} could be {}. Type more of the name.",
            or_list(many.iter().map(|i| i.name()))
        )),
    }
}

pub(crate) fn or_list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.collect();
    match names.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The invitations command: lists them, answers one, or sets joining at
/// once. Gives the command to send, or what to say.
pub fn invitations(
    arg: &str,
    waiting: &[InvitationInfo],
    auto_join: bool,
) -> Result<Command, String> {
    let words: Vec<&str> = arg.split_whitespace().collect();
    let pick = |n: Option<&&str>| -> Result<String, String> {
        n.and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| waiting.get(n))
            .map(|i| i.id.clone())
            .ok_or_else(|| "Give the invite's number from channel invites.".to_string())
    };
    match words.first().map(|w| w.to_lowercase()).as_deref() {
        None | Some("list") => {
            let mut lines: Vec<String> = waiting
                .iter()
                .enumerate()
                .map(|(n, i)| {
                    let verified = if i.contact && i.verified {
                        " They are verified."
                    } else {
                        ""
                    };
                    format!("{}: {}{verified}", n + 1, invitation_text(i))
                })
                .collect();
            if lines.is_empty() {
                lines.push("No channel invites waiting.".into());
            }
            lines.push(if auto_join {
                "Invites from verified contacts join automatically.".into()
            } else {
                "Invites wait for you to join or decline them.".into()
            });
            Err(lines.join("\n"))
        }
        Some("join" | "accept") => Ok(Command::AcceptInvitation(pick(words.get(1))?)),
        Some("decline" | "reject") => Ok(Command::DeclineInvitation(pick(words.get(1))?)),
        Some("auto") => match words.get(1).map(|w| w.to_lowercase()).as_deref() {
            Some("on") => Ok(Command::SetAutoJoin(true)),
            Some("off") => Ok(Command::SetAutoJoin(false)),
            _ => Err("Type channel invites auto on, or channel invites auto off.".into()),
        },
        _ => Err("Type channel invites, then join N, decline N, or auto on or off.".into()),
    }
}

/// The requests command: contact requests and channel invites in one
/// list, numbered through; accepts, declines or blocks the one numbered.
/// `block N` blocks the person; `block N server` everyone on their
/// server.
pub fn requests(
    arg: &str,
    contacts: &[ContactRequestInfo],
    invites: &[InvitationInfo],
) -> Result<Command, String> {
    enum Waiting<'a> {
        Contact(&'a ContactRequestInfo),
        Invite(&'a InvitationInfo),
    }
    let words: Vec<&str> = arg.split_whitespace().collect();
    let pick = |n: Option<&&str>| -> Result<Waiting, String> {
        let n = n
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1));
        n.and_then(|n| {
            contacts.get(n).map(Waiting::Contact).or_else(|| {
                invites
                    .get(n.checked_sub(contacts.len())?)
                    .map(Waiting::Invite)
            })
        })
        .ok_or_else(|| "Give the request's number from requests.".to_string())
    };
    match words.first().map(|w| w.to_lowercase()).as_deref() {
        None | Some("list") => {
            let mut lines: Vec<String> = contacts
                .iter()
                .map(|r| format!("{} wants to add you as a contact.", r.who()))
                .chain(invites.iter().map(invitation_text))
                .enumerate()
                .map(|(n, line)| format!("{}: {line}", n + 1))
                .collect();
            if lines.is_empty() {
                lines.push("No requests waiting.".into());
            } else {
                lines.push(
                    "Answer with requests accept N, requests decline N, or requests block N. requests block N server blocks everyone on their server. Declining and blocking do not tell them.".into(),
                );
            }
            Err(lines.join("\n"))
        }
        Some("accept" | "add" | "join" | "yes") => Ok(match pick(words.get(1))? {
            Waiting::Contact(r) => Command::AddContact(r.address.clone()),
            Waiting::Invite(i) => Command::AcceptInvitation(i.id.clone()),
        }),
        Some("decline" | "reject" | "no") => Ok(match pick(words.get(1))? {
            Waiting::Contact(r) => Command::DeclineContact(r.address.clone()),
            Waiting::Invite(i) => Command::DeclineInvitation(i.id.clone()),
        }),
        Some("block") => {
            let address = match pick(words.get(1))? {
                Waiting::Contact(r) => r.address.clone(),
                Waiting::Invite(i) => i.address.clone(),
            };
            match words.get(2).map(|w| w.to_lowercase()).as_deref() {
                None => Ok(Command::Block(BlockTarget::Person(address))),
                Some("server" | "everyone" | "domain") => crate::engine::domain_of(&address)
                    .map(|domain| Command::Block(BlockTarget::Domain(domain)))
                    .ok_or_else(|| "That request does not say which server it is from.".into()),
                Some(_) => Err("Type requests block N, or requests block N server.".into()),
            }
        }
        _ => Err("Type requests, then accept N, decline N or block N.".into()),
    }
}

/// block, unblock and blocked: an address names a person, @ and a domain
/// everyone on that server.
fn blocking(word: &str, rest: &str) -> Input {
    let rest = rest.trim();
    if word == "blocked" || rest.is_empty() && word == "block" {
        return Input::Engine(Command::ListBlocked);
    }
    if rest.is_empty() {
        return Input::Say(
            "Type unblock followed by an address, or by @ and a server's domain.".into(),
        );
    }
    let who = match rest.strip_prefix('@') {
        Some(domain) => BlockTarget::Domain(domain.trim().to_string()),
        None => BlockTarget::Person(rest.to_string()),
    };
    Input::Engine(if word == "block" {
        Command::Block(who)
    } else {
        Command::Unblock(who)
    })
}

/// voice on hears a conversation's voices; voice off mutes them.
/// What `pin` or `unpin` asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pin {
    /// On every device of the account.
    Account(bool),
    /// On this device only; `None` follows the account's again.
    Here(Option<bool>),
}

impl Pin {
    fn command(self, target: Target) -> Command {
        match self {
            Pin::Account(on) => Command::SetPinned(target, on),
            Pin::Here(on) => Command::SetLocalPinned(target, on),
        }
    }
}

/// Reads what follows `pin` or `unpin`: nothing for the account, `here`
/// for this device, `here account` to follow the account again; and what
/// is left, a name.
fn pinning(pin: bool, rest: &str) -> (Pin, &str) {
    let (word, after) = split_word(rest);
    if word != "here" {
        return (Pin::Account(pin), rest);
    }
    let (next, name) = split_word(after);
    if matches!(next.as_str(), "account" | "same") {
        (Pin::Here(None), name)
    } else {
        (Pin::Here(Some(pin)), after)
    }
}

/// Words for a list row's pin: ", pinned", ", pinned here", or
/// ", not pinned here" where the account's is pinned.
pub fn pin_words(pinned: bool, local: Option<bool>) -> &'static str {
    match (local, pinned) {
        (Some(true), _) => ", pinned here",
        (Some(false), true) => ", not pinned here",
        (None, true) => ", pinned",
        _ => "",
    }
}

fn voice_muted(word: &str) -> Option<bool> {
    match word.trim().to_lowercase().as_str() {
        "on" | "heard" | "unmute" => Some(false),
        "off" | "muted" | "mute" => Some(true),
        _ => None,
    }
}

/// The audio group: `audio` says what is in use, `audio devices` lists
/// the microphones and speakers, `audio microphone N` and `audio speakers
/// N` choose one (by number, name or default), `audio deafen` turns
/// deafening on or off (or `on` and `off` for one way). `deafened` is how
/// it stands now.
pub fn audio(arg: &str, deafened: bool) -> Result<Command, String> {
    let (word, rest) = split_word(arg);
    let chosen = crate::audio_settings::get();
    let pick = |all: Vec<String>, what: &str| -> Result<Option<String>, String> {
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(format!(
                "Give the {what}'s number from audio devices, or default."
            ));
        }
        if rest.eq_ignore_ascii_case("default") {
            return Ok(None);
        }
        if let Some(name) = rest
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| all.get(n))
        {
            return Ok(Some(name.clone()));
        }
        let lower = rest.to_lowercase();
        all.iter()
            .find(|d| d.to_lowercase().contains(&lower))
            .map(|d| Some(d.clone()))
            .ok_or_else(|| {
                format!("There is no {what} called {rest}. Type audio devices to list them.")
            })
    };
    let shown = |d: &Option<String>| d.clone().unwrap_or_else(|| "the default".into());
    match word.as_str() {
        "" | "show" => Err(format!(
            "Microphone: {}. Speakers: {}. {}",
            shown(&chosen.microphone),
            shown(&chosen.speakers),
            if deafened {
                "Deafened: nobody's voice plays."
            } else {
                "Not deafened."
            }
        )),
        "devices" | "list" => {
            let list = |all: Vec<String>| {
                if all.is_empty() {
                    "  none found".to_string()
                } else {
                    all.iter()
                        .enumerate()
                        .map(|(n, d)| format!("  {}: {d}", n + 1))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            };
            Err(format!(
                "Microphones:\n{}\nSpeakers:\n{}\nIn use: microphone {}, speakers {}.",
                list(crate::audio::input_devices()),
                list(crate::audio::output_devices()),
                shown(&chosen.microphone),
                shown(&chosen.speakers),
            ))
        }
        "microphone" | "mic" | "input" => Ok(Command::UseDevices {
            microphone: pick(crate::audio::input_devices(), "microphone")?,
            speakers: chosen.speakers,
        }),
        "speakers" | "speaker" | "output" => Ok(Command::UseDevices {
            microphone: chosen.microphone,
            speakers: pick(crate::audio::output_devices(), "speakers")?,
        }),
        "deafen" | "deaf" => match rest.trim().to_lowercase().as_str() {
            "" => Ok(Command::SetDeafened(!deafened)),
            "on" => Ok(Command::SetDeafened(true)),
            "off" => Ok(Command::SetDeafened(false)),
            _ => Err("Type audio deafen, or audio deafen on or off.".into()),
        },
        "undeafen" => Ok(Command::SetDeafened(false)),
        "voice-activity" => {
            match rest.trim().to_lowercase().as_str() {
                "" => Ok(Command::SetVox(!crate::audio_settings::get().vox)),
                "on" => Ok(Command::SetVox(true)),
                "off" => Ok(Command::SetVox(false)),
                _ => Err(
                    "Type audio voice-activity, or audio voice-activity on or off.".into(),
                ),
            }
        }
        _ => Err(
            "Type audio, audio devices, audio microphone N, audio speakers N, audio deafen or audio voice-activity."
                .into(),
        ),
    }
}

const VOLUME_NEEDED: &str =
    "a volume in percent, 0 to 200, or default; or here and a volume for this computer only";
const LOCAL_VOLUME_NEEDED: &str =
    "a volume for this computer in percent, 0 to 200, or account to follow your account's";

/// This computer's own volume as typed: a volume, or account (or same)
/// to follow the account's again.
fn local_volume(word: &str) -> Option<Option<u16>> {
    match word.trim().to_lowercase().as_str() {
        "account" | "same" | "off" => Some(None),
        _ => volume(word).map(Some),
    }
}

/// A volume as typed: 150, 150%, or default (100).
fn volume(word: &str) -> Option<u16> {
    let word = word.trim().to_lowercase();
    if matches!(word.as_str(), "default" | "normal" | "reset") {
        return Some(100);
    }
    word.trim_end_matches('%')
        .parse::<u16>()
        .ok()
        .filter(|v| *v <= hermod_proto::MAX_VOLUME)
}

/// The contact requests command: lists those who added you, or accepts
/// (adds back) or declines the one numbered.
pub fn contact_requests(arg: &str, waiting: &[ContactRequestInfo]) -> Result<Command, String> {
    let words: Vec<&str> = arg.split_whitespace().collect();
    let pick = |n: Option<&&str>| -> Result<String, String> {
        n.and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| waiting.get(n))
            .map(|r| r.address.clone())
            .ok_or_else(|| "Give the request's number from contact requests.".to_string())
    };
    match words.first().map(|w| w.to_lowercase()).as_deref() {
        None | Some("list") => {
            let mut lines: Vec<String> = waiting
                .iter()
                .enumerate()
                .map(|(n, r)| format!("{}: {} wants to add you as a contact.", n + 1, r.who()))
                .collect();
            if lines.is_empty() {
                lines.push("No contact requests waiting.".into());
            } else {
                lines.push(
                    "Accept with contact requests accept N, or decline with contact requests decline N. Declining does not tell them.".into(),
                );
            }
            Err(lines.join("\n"))
        }
        Some("accept" | "add" | "yes") => Ok(Command::AddContact(pick(words.get(1))?)),
        Some("decline" | "reject" | "no") => Ok(Command::DeclineContact(pick(words.get(1))?)),
        _ => Err("Type contact requests, then accept N or decline N.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hermod_proto::Availability;

    #[test]
    fn sort_sets_the_account_order_or_this_devices() {
        use crate::settings::Ask;
        let items: Vec<Item> = Vec::new();
        let ctx = Context {
            items: &items,
            current: None,
        };
        let ask = |line: &str| match parse(line, &ctx) {
            Input::Settings(ask) => ask,
            _ => panic!("{line}"),
        };
        assert_eq!(ask("sort"), Ask::Get("sort".into()));
        assert_eq!(ask("sort name"), Ask::Set("sort".into(), "name".into()));
        assert_eq!(ask("sort here"), Ask::Get("sort-here".into()));
        assert_eq!(
            ask("sort here recent"),
            Ask::Set("sort-here".into(), "recent".into())
        );
        assert_eq!(
            ask("sort here account"),
            Ask::Set("sort-here".into(), "account".into())
        );
        assert_eq!(
            ask("sort unread on"),
            Ask::Set("unread-first".into(), "on".into())
        );
        assert_eq!(ask("sort unread"), Ask::Get("unread-first".into()));
        assert!(matches!(
            parse("list unread", &ctx),
            Input::List { unread_only: true }
        ));
        assert!(matches!(
            parse("list", &ctx),
            Input::List { unread_only: false }
        ));
    }

    #[test]
    fn voices_are_muted_and_audio_is_chosen() {
        let current = Target::Channel("Lobby".into());
        let muted = |line| match run(line, Some(&current)) {
            Input::Engine(Command::SetVoiceMuted(t, m)) => Some((t, m)),
            _ => None,
        };
        assert_eq!(muted("channel voice off"), Some((current.clone(), true)));
        assert_eq!(muted("channel voice on"), Some((current.clone(), false)));
        assert_eq!(
            muted("contact voice off Sam"),
            Some((Target::Contact("Sam@example.org".into()), true))
        );
        assert!(matches!(run("audio deafen", None), Input::Audio(a) if a == "deafen"));
        assert_eq!(audio("deafen", false), Ok(Command::SetDeafened(true)));
        assert_eq!(audio("deafen", true), Ok(Command::SetDeafened(false)));
        assert_eq!(audio("deafen off", false), Ok(Command::SetDeafened(false)));
        assert_eq!(audio("voice-activity on", false), Ok(Command::SetVox(true)));
        assert_eq!(
            audio("voice-activity off", false),
            Ok(Command::SetVox(false))
        );
        assert!(audio("vox on", false).is_err());
        assert!(audio("microphone", false).is_err());
        assert!(audio("loud", false).is_err());
    }

    #[test]
    fn conversations_are_marked_read_and_unread() {
        let current = Target::Channel("Lobby".into());
        let sam = Target::Contact("Sam@example.org".into());
        let got = |line| match run(line, Some(&current)) {
            Input::Engine(c) => Some(c),
            _ => None,
        };
        assert_eq!(got("read all"), Some(Command::MarkRead(None)));
        assert_eq!(got("read"), Some(Command::MarkRead(Some(current.clone()))));
        assert_eq!(got("read Sam"), Some(Command::MarkRead(Some(sam.clone()))));
        assert_eq!(
            got("unread Sam"),
            Some(Command::MarkUnread {
                conversation: sam,
                id: None
            })
        );
        assert_eq!(got("undo"), Some(Command::UndoMark));
        assert!(matches!(run("undo it", None), Input::Say(_)));
        assert!(matches!(run("read", None), Input::Say(_)));
    }

    #[test]
    fn conversations_are_pinned_on_the_account_or_here() {
        let current = Target::Channel("Lobby".into());
        let sam = Target::Contact("Sam@example.org".into());
        let got = |line| match run(line, Some(&current)) {
            Input::Engine(c) => Some(c),
            _ => None,
        };
        assert_eq!(
            got("channel pin"),
            Some(Command::SetPinned(current.clone(), true))
        );
        assert_eq!(
            got("channel unpin"),
            Some(Command::SetPinned(current.clone(), false))
        );
        assert_eq!(
            got("channel pin here"),
            Some(Command::SetLocalPinned(current.clone(), Some(true)))
        );
        assert_eq!(
            got("channel unpin here"),
            Some(Command::SetLocalPinned(current.clone(), Some(false)))
        );
        assert_eq!(
            got("channel pin here account"),
            Some(Command::SetLocalPinned(current.clone(), None))
        );
        assert_eq!(
            got("contact pin Sam"),
            Some(Command::SetPinned(sam.clone(), true))
        );
        assert_eq!(
            got("contact unpin here Sam"),
            Some(Command::SetLocalPinned(sam.clone(), Some(false)))
        );
        assert_eq!(
            got("contact pin here account Sam"),
            Some(Command::SetLocalPinned(sam, None))
        );
        assert_eq!(pin_words(true, None), ", pinned");
        assert_eq!(pin_words(true, Some(false)), ", not pinned here");
        assert_eq!(pin_words(false, Some(true)), ", pinned here");
        assert_eq!(pin_words(false, None), "");
    }

    #[test]
    fn volumes_are_set_for_contacts_and_channels() {
        let current = Target::Channel("Lobby".into());
        let set = |line| match run(line, Some(&current)) {
            Input::Engine(Command::SetVolume(t, v)) => Some((t, v)),
            _ => None,
        };
        assert_eq!(set("channel volume 50"), Some((current.clone(), 50)));
        assert_eq!(set("channel volume 150%"), Some((current.clone(), 150)));
        assert_eq!(set("channel volume default"), Some((current.clone(), 100)));
        assert_eq!(set("channel volume 250"), None);
        assert_eq!(
            set("contact volume 120 Sam"),
            Some((Target::Contact("Sam@example.org".into()), 120))
        );
        let here = |line| match run(line, Some(&current)) {
            Input::Engine(Command::SetLocalVolume(t, v)) => Some((t, v)),
            _ => None,
        };
        assert_eq!(
            here("channel volume here 60"),
            Some((current.clone(), Some(60)))
        );
        assert_eq!(
            here("channel volume here account"),
            Some((current.clone(), None))
        );
        assert_eq!(here("channel volume here loud"), None);
        assert_eq!(
            here("contact volume here 150% Sam"),
            Some((Target::Contact("Sam@example.org".into()), Some(150)))
        );
        assert_eq!(
            here("contact volume here same Sam"),
            Some((Target::Contact("Sam@example.org".into()), None))
        );
    }

    #[test]
    fn contact_requests_are_listed_and_answered() {
        let waiting = vec![
            ContactRequestInfo {
                name: "kim".into(),
                address: "kim@example.org".into(),
                display_name: None,
                since: 1,
            },
            ContactRequestInfo {
                name: "lee@example.net".into(),
                address: "lee@example.net".into(),
                display_name: Some("Lee Park".into()),
                since: 2,
            },
        ];
        let list = contact_requests("", &waiting).unwrap_err();
        assert!(list.contains("1: kim@example.org wants to add you as a contact."));
        assert!(list.contains("2: Lee Park (lee@example.net) wants"));
        assert_eq!(
            contact_requests("accept 2", &waiting),
            Ok(Command::AddContact("lee@example.net".into()))
        );
        assert_eq!(
            contact_requests("decline 1", &waiting),
            Ok(Command::DeclineContact("kim@example.org".into()))
        );
        assert!(contact_requests("accept 3", &waiting).is_err());
        assert_eq!(
            contact_requests("", &[]).unwrap_err(),
            "No contact requests waiting."
        );
        assert!(matches!(
            run("contact requests accept 1", None),
            Input::ContactRequests(a) if a == "accept 1"
        ));
    }

    #[test]
    fn requests_list_contact_requests_and_invites_together() {
        let contacts = vec![ContactRequestInfo {
            name: "kim@example.net".into(),
            address: "kim@example.net".into(),
            display_name: None,
            since: 1,
        }];
        let invite = |from: &str, address: &str, contact| InvitationInfo {
            id: format!("id of {from}"),
            from: from.into(),
            address: address.into(),
            channel: "Lobby".into(),
            private: false,
            contact,
            verified: false,
            maker: None,
            on: String::new(),
        };
        let invites = vec![
            invite("Lee (example.net)", "lee@example.net", false),
            invite("Sam", "sam@example.org", true),
        ];
        let list = requests("", &contacts, &invites).unwrap_err();
        let lines: Vec<&str> = list.lines().collect();
        assert_eq!(
            lines[..3],
            [
                "1: kim@example.net wants to add you as a contact.",
                "2: Invitation from lee@example.net, who is not a contact, to Lobby.",
                "3: Sam invites you to Lobby.",
            ]
        );
        assert!(lines[3].contains("requests block N server"));
        assert_eq!(requests("", &[], &[]).unwrap_err(), "No requests waiting.");
        // One numbering runs through both.
        assert_eq!(
            requests("accept 1", &contacts, &invites),
            Ok(Command::AddContact("kim@example.net".into()))
        );
        assert_eq!(
            requests("accept 3", &contacts, &invites),
            Ok(Command::AcceptInvitation("id of Sam".into()))
        );
        assert_eq!(
            requests("decline 2", &contacts, &invites),
            Ok(Command::DeclineInvitation("id of Lee (example.net)".into()))
        );
        assert_eq!(
            requests("decline 1", &contacts, &invites),
            Ok(Command::DeclineContact("kim@example.net".into()))
        );
        // Blocking: the person, or everyone on their server.
        assert_eq!(
            requests("block 2", &contacts, &invites),
            Ok(Command::Block(BlockTarget::Person(
                "lee@example.net".into()
            )))
        );
        assert_eq!(
            requests("block 1 server", &contacts, &invites),
            Ok(Command::Block(BlockTarget::Domain("example.net".into())))
        );
        assert!(requests("block 4", &contacts, &invites).is_err());
        assert!(requests("block 1 nearly", &contacts, &invites).is_err());
        assert!(matches!(
            run("requests accept 1", None),
            Input::Requests(a) if a == "accept 1"
        ));
    }

    #[test]
    fn blocking_names_a_person_or_a_server() {
        let command = |line| match run(line, None) {
            Input::Engine(command) => Some(command),
            _ => None,
        };
        assert_eq!(
            command("block Kim@Example.net"),
            Some(Command::Block(BlockTarget::Person(
                "Kim@Example.net".into()
            )))
        );
        assert_eq!(
            command("contact block @example.net"),
            Some(Command::Block(BlockTarget::Domain("example.net".into())))
        );
        assert_eq!(
            command("unblock @example.net"),
            Some(Command::Unblock(BlockTarget::Domain("example.net".into())))
        );
        assert_eq!(
            command("unblock kim@example.net"),
            Some(Command::Unblock(BlockTarget::Person(
                "kim@example.net".into()
            )))
        );
        // On their own, block and blocked list; unblock says what to type.
        assert_eq!(command("blocked"), Some(Command::ListBlocked));
        assert_eq!(command("block"), Some(Command::ListBlocked));
        assert!(matches!(run("unblock", None), Input::Say(text) if text.contains("@")));
    }

    #[test]
    fn help_shows_staff_commands_only_to_those_who_may_use_them() {
        let heads = |text: &str| -> Vec<String> {
            text.lines()
                .filter_map(|l| l.split_once(':').map(|(h, _)| h.to_string()))
                .filter(|h| h.starts_with("Channel ") || h.starts_with("Server "))
                .collect()
        };
        let plain = help(None, None);
        assert!(plain.contains("Talking:") && plain.contains("Other:"));
        assert!(plain.contains("history report N reports whoever sent item N"));
        assert!(heads(&plain).is_empty(), "{:?}", heads(&plain));
        assert_eq!(
            heads(&help(None, Some(Level::Moderator))),
            ["Channel staff"]
        );
        assert_eq!(
            heads(&help(None, Some(Level::Admin))),
            ["Channel staff", "Channel Admins"]
        );
        assert_eq!(
            heads(&help(None, Some(Level::Owner))),
            ["Channel staff", "Channel Admins", "Channel Owners"]
        );
        assert_eq!(
            heads(&help(Some(ServerRole::Moderator), None)),
            ["Server Moderators"]
        );
        assert_eq!(
            heads(&help(Some(ServerRole::Admin), None)),
            ["Server Moderators", "Server Admins"]
        );
        let owner = help(Some(ServerRole::Owner), Some(Level::Owner));
        assert_eq!(heads(&owner).len(), 6);
        assert!(owner.contains("server staff NAME"));
        // The level that counts is the highest on any channel.
        let mut items = items();
        assert_eq!(highest_level(&items), None);
        for (i, level) in [Level::Moderator, Level::Admin].into_iter().enumerate() {
            items.push(Item::Channel(ChannelInfo {
                name: format!("Staffed{i}"),
                level: Some(level),
                ..Default::default()
            }));
        }
        assert_eq!(highest_level(&items), Some(Level::Admin));
    }

    #[test]
    fn reports_name_someone_and_what_happened() {
        use hermod_proto::ReportCategory;
        let lobby = Target::Channel("Lobby".into());
        let request = |line: &str, current: Option<&Target>| match run(line, current) {
            Input::Engine(Command::ReportReview(request)) => request,
            other => panic!("{line}: {other:?}"),
        };
        // A person, by address or as the selected contact. Nothing is
        // sent yet: the report is read first.
        let r = request("contact report sam@example.org", None);
        assert_eq!(r.about, ReportWho::Person("sam@example.org".into()));
        assert_eq!(r.conversation, None);
        assert_eq!(r.category, None);
        // It stays on this server unless the reporter says otherwise.
        assert_eq!(r.forward, ReportForward::No);
        assert!(r.note.is_empty() && r.items.is_empty() && !r.forward_note && !r.welcome);
        let kim = Target::Contact("Kim".into());
        assert_eq!(
            request("contact report", Some(&kim)).about,
            ReportWho::Person("Kim".into())
        );
        // What happened, where it may go, and the note, which comes last
        // and is kept as typed.
        let r = request(
            "contact report sam@example.net as Spam pass-on with-note note Buy now,  as  named",
            None,
        );
        assert_eq!(r.category, Some(ReportCategory::Spam));
        assert_eq!(r.forward, ReportForward::Allowed);
        assert!(r.forward_note);
        assert_eq!(r.note, "Buy now,  as  named");
        assert_eq!(
            request("contact report Sam pass-on", None).forward,
            ReportForward::Allowed
        );
        // A name or a note that may go with it says it may be passed
        // on, in whatever order the words come.
        for line in [
            "contact report Sam named",
            "contact report Sam named pass-on",
            "contact report Sam pass-on named",
        ] {
            assert_eq!(
                request(line, None).forward,
                ReportForward::WithName,
                "{line}"
            );
        }
        let r = request("contact report Sam with-note", None);
        assert_eq!(r.forward, ReportForward::Allowed);
        assert!(r.forward_note);
        // A channel: the selected one, or one named.
        let r = request("channel report as hate", Some(&lobby));
        assert_eq!(r.about, ReportWho::Channel("Lobby".into()));
        assert_eq!(r.conversation, Some(lobby.clone()));
        assert!(r.welcome);
        assert_eq!(r.category, Some(ReportCategory::Hate));
        assert_eq!(
            request("ch report in Lobby note loud", None).about,
            ReportWho::Channel("Lobby".into())
        );
        // Items of the history shown.
        match run("history report 2 last 5 as harassment no-recordings", None) {
            Input::ReportItems { items, options } => {
                assert!(matches!(
                    items.as_slice(),
                    [Pick::Number(2), Pick::Last, Pick::Number(5)]
                ));
                assert_eq!(
                    options,
                    ReportOptions {
                        category: Some(ReportCategory::Harassment),
                        audio: false,
                        ..ReportOptions::default()
                    }
                );
            }
            other => panic!("{other:?}"),
        }
        // Nobody named, no item, or a word that is no part of a report.
        for line in [
            "contact report",
            "contact report Sam as loud",
            "contact report Sam pass-on spam",
            "channel report as",
            "history report",
            "history report two",
            "history report 2 threats",
            "history report as spam",
        ] {
            assert!(matches!(run(line, Some(&lobby)), Input::Say(_)), "{line}");
        }
        // The reports this account sent.
        assert!(matches!(
            run("account reports", None),
            Input::Engine(Command::SentReports)
        ));
        assert!(matches!(
            run("account reports withdraw 2", None),
            Input::Confirm(Command::WithdrawReport(2), _)
        ));
        assert!(matches!(
            run("account reports withdraw", None),
            Input::Say(_)
        ));
        // The reports that were not sent.
        use crate::engine::ReportDraftAct;
        assert!(matches!(
            run("account reports drafts", None),
            Input::Engine(Command::ReportDrafts(ReportDraftAct::List))
        ));
        assert!(matches!(
            run("account reports draft 4", None),
            Input::Engine(Command::ReportDrafts(ReportDraftAct::Review(4)))
        ));
        assert!(matches!(
            run("account reports draft delete 4", None),
            Input::Confirm(Command::ReportDrafts(ReportDraftAct::Delete(4)), q)
                if q.contains("is not sent")
        ));
        for wrong in [
            "account reports draft",
            "account reports draft 0",
            "account reports draft -1",
            "account reports draft delete",
            "account reports draft delete x",
            "account reports draft 4 5",
            "account reports drafts 4",
        ] {
            assert!(matches!(run(wrong, None), Input::Say(_)), "{wrong}");
        }
        assert_eq!(
            report_draft_lines(&[]),
            ["No report drafts on this device."]
        );
        // Blocking goes with a report only when it is asked for.
        assert!(report_options("kim block").unwrap().1.block);
        assert!(!report_options("kim note block").unwrap().1.block);

        use crate::history::{HistoryItem, ItemKind};
        let item = |id: i64, from: &str, own: bool| HistoryItem {
            id,
            room: "r".into(),
            seq: 3,
            uid: format!("u{id}"),
            at: 1000 + id,
            from: from.into(),
            name: "Sam".into(),
            own,
            kind: ItemKind::Text {
                text: "you will regret it".into(),
            },
            reply: None,
            reactions: Vec::new(),
            unsent: None,
            spoken: None,
            seen: false,
        };
        let sam_at = "sam@example.org";
        let theirs = item(7, sam_at, false);
        let shown = vec![
            item(1, sam_at, false),
            item(2, "kim@example.org", true),
            item(3, sam_at, false),
            item(4, "ana@example.org", false),
            item(5, sam_at, false),
            item(6, "", false),
        ];
        let picked = |numbers: &[usize], options: ReportOptions| {
            let found = numbers
                .iter()
                .map(|n| Pick::Number(*n).of(&shown))
                .collect();
            report_items(Some(lobby.clone()), &shown, found, options)
        };
        let items = |command: Result<Command, String>| match command {
            Ok(Command::ReportReview(r)) => {
                assert_eq!(r.about, ReportWho::Person(sam_at.into()));
                assert_eq!(r.conversation, Some(lobby.clone()));
                r.items
            }
            other => panic!("{other:?}"),
        };
        let pick = |item, audio| ReportPick { item, audio };
        // One item brings its sender's earlier ones, and nobody else's.
        assert_eq!(
            items(picked(&[5], ReportOptions::default())),
            [pick(1, true), pick(3, true), pick(5, true)]
        );
        // Several go exactly as named, in the order they were said, with
        // other people's if the reporter names them.
        let quiet = ReportOptions {
            audio: false,
            ..ReportOptions::default()
        };
        assert_eq!(
            items(picked(&[5, 4, 2], quiet)),
            [pick(2, false), pick(4, false), pick(5, false)]
        );
        // Not one's own, not the app's notes, not an item that is not
        // shown, and not without a conversation.
        assert!(picked(&[2], ReportOptions::default()).is_err());
        assert!(picked(&[6], ReportOptions::default()).is_err());
        assert!(picked(&[5, 9], ReportOptions::default()).is_err());
        assert!(
            report_items(
                None,
                &shown,
                vec![Pick::Number(5).of(&shown)],
                ReportOptions::default()
            )
            .is_err()
        );
        // What a terminal shows before a report goes.
        assert_eq!(
            review_lines("To: the Admins of example.org\nNo items."),
            [
                "This will be sent:",
                "To: the Admins of example.org",
                "No items.",
                REPORT_ASK
            ]
        );

        // Deleting: from this device anything; for everyone one's own, or
        // anyone's in a channel for its staff, asked about first.
        assert!(matches!(
            run("history delete 2", None),
            Input::DeleteItem {
                item: Pick::Number(2),
                everywhere: false
            }
        ));
        assert!(matches!(
            run("history delete last everyone", None),
            Input::DeleteItem {
                item: Pick::Last,
                everywhere: true
            }
        ));
        for line in ["history delete", "history delete 2 later"] {
            assert!(matches!(run(line, None), Input::Say(_)), "{line}");
        }
        let sam = Target::Contact("Sam".into());
        assert!(matches!(
            delete_item(Some(sam.clone()), Ok(&theirs), false, false),
            Input::Engine(Command::DeleteItem {
                id: 7,
                everywhere: false,
                ..
            })
        ));
        assert!(matches!(
            delete_item(Some(sam), Ok(&theirs), true, true),
            Input::Say(_)
        ));
        assert!(matches!(
            delete_item(Some(lobby.clone()), Ok(&theirs), true, false),
            Input::Say(_)
        ));
        assert!(matches!(
            delete_item(Some(lobby.clone()), Ok(&theirs), true, true),
            Input::Confirm(
                Command::DeleteItem {
                    everywhere: true,
                    ..
                },
                _
            )
        ));
        assert!(matches!(
            delete_item(Some(lobby.clone()), Ok(&item(7, sam_at, true)), true, false),
            Input::Confirm(
                Command::DeleteItem {
                    everywhere: true,
                    ..
                },
                _
            )
        ));
        assert!(matches!(
            delete_item(None, Ok(&theirs), false, false),
            Input::Say(_)
        ));
    }

    #[test]
    fn staff_commands_reach_the_engine() {
        let lobby = Target::Channel("Lobby".into());
        let server = |line: &str| match run(line, None) {
            Input::Engine(Command::Send(ClientMessage::Admin(r))) => Some(r),
            _ => None,
        };
        assert_eq!(
            server("server staff Sam moderator"),
            Some(AdminRequest::SetRole {
                name: "Sam".into(),
                role: Some(ServerRole::Moderator)
            })
        );
        // An account is made local to the server after a question, and
        // let out again without one.
        match run("server local Sam", None) {
            Input::Confirm(Command::Send(ClientMessage::Admin(request)), question) => {
                assert_eq!(
                    request,
                    AdminRequest::SetLocalAccount {
                        name: "Sam".into(),
                        local: true
                    }
                );
                assert!(
                    question.starts_with("Make Sam local to this server?"),
                    "{question}"
                );
                assert!(
                    question.ends_with("The person cannot change this back."),
                    "{question}"
                );
            }
            _ => panic!("server local should ask first"),
        }
        assert_eq!(
            server("server federated Sam"),
            Some(AdminRequest::SetLocalAccount {
                name: "Sam".into(),
                local: false
            })
        );
        for line in ["server local", "server federated"] {
            match run(line, None) {
                Input::Say(said) => {
                    assert_eq!(said, format!("Type {line} followed by the account's name."))
                }
                _ => panic!("{line} should say what is missing"),
            }
        }
        assert_eq!(
            server("server staff Sam none"),
            Some(AdminRequest::SetRole {
                name: "Sam".into(),
                role: None
            })
        );
        assert_eq!(
            server("server staff Sam owner").map(|r| r.needs()),
            Some(ServerRole::Owner)
        );
        assert_eq!(
            server("server channels"),
            Some(AdminRequest::PublicChannels)
        );
        // Warnings, suspensions and keeping someone out of public
        // channels: by name, or for whoever a report is about.
        let account = |line: &str| match run(line, None) {
            Input::Engine(Command::StaffAccount { who, act }) => Some((who, act, false)),
            Input::Confirm(Command::StaffAccount { who, act }, _) => Some((who, act, true)),
            _ => None,
        };
        assert_eq!(
            account("server warn Sam Stop shouting, please."),
            Some((
                "Sam".into(),
                AccountAct::Warn {
                    text: "Stop shouting, please.".into()
                },
                false
            ))
        );
        assert_eq!(
            account("server suspend sam@example.org 7d Spam in Lobby."),
            Some((
                "sam@example.org".into(),
                AccountAct::Suspend {
                    seconds: 7 * 86_400,
                    reason: "Spam in Lobby.".into()
                },
                true
            ))
        );
        assert_eq!(
            account("server suspend #2 12h"),
            Some((
                "#2".into(),
                AccountAct::Suspend {
                    seconds: 12 * 3600,
                    reason: String::new()
                },
                true
            ))
        );
        assert_eq!(
            account("server unsuspend Sam"),
            Some(("Sam".into(), AccountAct::Unsuspend, false))
        );
        assert_eq!(
            account("server restrict sam@example.net  Spam."),
            Some((
                "sam@example.net".into(),
                AccountAct::Restrict {
                    reason: "Spam.".into()
                },
                true
            ))
        );
        assert_eq!(
            account("server unrestrict Sam"),
            Some(("Sam".into(), AccountAct::Unrestrict, false))
        );
        // What is asked before the ones that are felt at once.
        match run("server suspend #2 12h", None) {
            Input::Confirm(_, question) => {
                assert!(
                    question.starts_with("Suspend whoever report 2 is about until "),
                    "{question}"
                );
                assert!(question.ends_with("are told until when."), "{question}");
            }
            _ => panic!("suspending asks first"),
        }
        match run("server suspend Sam 1w Spam.", None) {
            Input::Confirm(_, question) => {
                assert!(question.ends_with("are told until when and the reason."));
            }
            _ => panic!("suspending asks first"),
        }
        // What is missing, or not a length of time, is said.
        for (line, says) in [
            (
                "server warn",
                "Type server warn followed by the account's name and the warning.",
            ),
            (
                "server warn Sam",
                "Type server warn followed by the account's name and the warning.",
            ),
            (
                "server suspend Sam",
                "Type server suspend followed by the account's name and how long, as in 7d, 12h or 30m, then the reason if you like.",
            ),
            (
                "server suspend Sam soon",
                "soon is not a length of time from one minute to five years: try 7d, 12h or 30m.",
            ),
            (
                "server suspend Sam 10s",
                "10s is not a length of time from one minute to five years: try 7d, 12h or 30m.",
            ),
            (
                "server suspend Sam 9000d",
                "9000d is not a length of time from one minute to five years: try 7d, 12h or 30m.",
            ),
            (
                "server unsuspend",
                "Type server unsuspend followed by the account's name.",
            ),
            (
                "server restrict",
                "Type server restrict followed by the account's name.",
            ),
            (
                "server unrestrict",
                "Type server unrestrict followed by the account's name.",
            ),
        ] {
            match run(line, None) {
                Input::Say(said) => assert_eq!(said, says, "{line}"),
                _ => panic!("{line} should say what is missing"),
            }
        }
        assert_eq!(suspend_seconds("30m"), Some(1800));
        assert_eq!(suspend_seconds("2w"), Some(14 * 86_400));
        assert_eq!(suspend_seconds("1d12h"), Some(36 * 3600));
        for bad in ["", "7", "-1d", "1mo", "1y", "59s"] {
            assert_eq!(suspend_seconds(bad), None, "{bad:?}");
        }
        // Reports go by the number this device gave them.
        let staff = |line: &str| match run(line, None) {
            Input::Engine(Command::StaffReport { number, act }) => Some((number, act)),
            Input::Confirm(Command::StaffReport { number, act }, _) => Some((number, act)),
            _ => None,
        };
        assert_eq!(staff("server report 4"), Some((4, ReportAct::Show)));
        assert_eq!(staff("server forward 4"), Some((4, ReportAct::Forward)));
        assert_eq!(
            staff("server delete-report 4"),
            Some((4, ReportAct::Delete))
        );
        assert!(matches!(
            run("server delete-report 4", None),
            Input::Confirm(..)
        ));
        assert_eq!(
            staff("server resolve 4 no-action"),
            Some((4, ReportAct::Resolve(hermod_proto::ReportOutcome::NoAction)))
        );
        assert_eq!(
            staff("server resolve 4 False"),
            Some((4, ReportAct::Resolve(hermod_proto::ReportOutcome::False)))
        );
        for line in [
            "server resolve 4",
            "server resolve 4 done",
            "server report",
            "server forward x",
        ] {
            assert_eq!(staff(line), None, "{line}");
            assert!(matches!(run(line, None), Input::Say(_)), "{line}");
        }
        for (command, want) in [("server block Help", true), ("server unblock Help", false)] {
            assert!(
                matches!(run(command,None),Input::Engine(Command::ChannelNameBlock{name,blocked}) if name=="Help" && blocked==want)
            );
        }
        assert!(matches!(run("server reports", None), Input::AdminShow));
        assert!(matches!(run("server about", None), Input::AboutServer(a) if a.is_empty()));
        assert!(
            matches!(run("server about example.net", None), Input::AboutServer(a) if a == "example.net")
        );
        assert!(matches!(
            run("server delete Lobby", None),
            Input::Confirm(Command::ServerChannel(ServerChannelAction::Close, c), q)
                if c == "Lobby" && q.starts_with("Delete Lobby")
        ));
        // Words that are gone are not taken.
        for line in ["server close Lobby", "server turn 90s"] {
            assert!(matches!(run(line, None), Input::Say(_)), "{line}");
        }
        for line in [
            "server channel-remove Sam from Lobby",
            "server channel-allow Sam in Lobby",
            "server channel-remove kim@example.net from Lobby",
            "server channel-allow kim@example.net in Lobby",
        ] {
            assert!(matches!(run(line, None), Input::Say(_)), "{line}");
        }
        assert!(
            matches!(run("server case-delete 4",None),Input::Confirm(Command::StaffReport {number:4,act:ReportAct::Channel(ServerChannelAction::Close)},q) if q.contains("stored history"))
        );
        assert!(matches!(
            run("server channel-suspend Lobby", None),
            Input::Confirm(Command::ServerChannel(ServerChannelAction::Suspend(why), c), q)
                if why.is_empty() && c == "Lobby" && q.starts_with("Suspend Lobby for everyone?")
        ));
        assert!(matches!(
            run("server channel-suspend Book Club Because spam in it", None),
            Input::Confirm(Command::ServerChannel(ServerChannelAction::Suspend(why), c), _)
                if why == "spam in it" && c == "Book Club"
        ));
        assert!(matches!(
            run("server channel-unsuspend Lobby", None),
            Input::Engine(Command::ServerChannel(ServerChannelAction::Unsuspend, c)) if c == "Lobby"
        ));
        // A name whose lower case has another length in bytes is cut
        // where it was typed (the Turkish dotted capital I is two bytes,
        // and three in lower case).
        assert!(matches!(
            run("server channel-suspend \u{130}\u{130}\u{130} Kul\u{fc}b\u{fc} because spam", None),
            Input::Confirm(Command::ServerChannel(ServerChannelAction::Suspend(why), c), _)
                if why == "spam" && c == "\u{130}\u{130}\u{130} Kul\u{fc}b\u{fc}"
        ));
        for line in ["server channel-suspend", "server channel-unsuspend"] {
            assert!(
                matches!(run(line, None), Input::Say(said) if said.contains("the channel's name")),
                "{line}"
            );
        }
        assert!(matches!(run("server dismiss x", None), Input::Say(_)));
        // A channel's own staff.
        assert!(matches!(
            run("channel mod Sam", Some(&lobby)),
            Input::Engine(Command::Moderate { what: Moderate::Staff(n, Some(Level::Moderator)), .. }) if n == "Sam"
        ));
        assert!(matches!(
            run("channel staff Sam none", Some(&lobby)),
            Input::Engine(Command::Moderate { what: Moderate::Staff(n, None), .. }) if n == "Sam"
        ));
        for line in ["channel delete", "channel delete Lobby"] {
            assert!(
                matches!(
                    run(line, Some(&lobby)),
                    Input::Confirm(Command::Moderate { channel, what: Moderate::Close }, _) if channel == "Lobby"
                ),
                "{line}"
            );
        }
        assert_eq!(Moderate::Kick("Sam".into()).needs(), Level::Moderator);
        assert_eq!(Moderate::Staff("Sam".into(), None).needs(), Level::Admin);
        assert_eq!(Moderate::Close.needs(), Level::Owner);
    }

    #[test]
    fn admin_state_shows_what_the_role_sees() {
        let settings: hermod_proto::ServerSettings = serde_json::from_value(serde_json::json!({
            "signups": "approval",
            "talk_seconds": 90,
            "voice_quality": "high",
            "voice_packet_ms": 10,
            "history": {"text_days": 7, "text_count": 500, "voice_hours": 24, "voice_count": 100},
            "invites": {"members": false, "days": 7, "per_member": 0},
            "announcement_days": 7,
            "refresh_hours": 24,
            "idle_days": 90,
            "channels": {"public": "everyone", "private": "staff", "private_per_account": 25, "private_members": 100, "public_members": 1000, "auto_join": ["Lobby"]}
        }))
        .unwrap();
        let lines = settings_lines(&settings);
        for line in [
            "Keys of conversations where something was said are refreshed every 24 hours.",
            "A device away for 90 days is taken out of the conversations it is in.",
        ] {
            assert!(lines.iter().any(|l| l == line), "{lines:?}");
        }
        use hermod_proto::{ReportAbout, ReportedItem, ReportedKind};
        let person = |address: &str| ReportAbout::Person {
            address: address.into(),
        };
        let said = |from: &str, text: &str| ReportedItem {
            seq: Some(7),
            from: from.into(),
            at: 0,
            kind: ReportedKind::Text { text: text.into() },
        };
        let report = hermod_proto::Report {
            id: "019b0f5e-7c3a-7abc-8def-0123456789ab".into(),
            from: "kim@example.org".into(),
            about: person("sam@example.org"),
            category: hermod_proto::ReportCategory::Spam,
            note: "Every day.".into(),
            items: vec![
                said("sam@example.org", "buy now"),
                ReportedItem {
                    seq: None,
                    from: "sam@example.org".into(),
                    at: 0,
                    kind: ReportedKind::Voice {
                        millis: 7_100,
                        audio: None,
                        kept_audio: 2_000,
                    },
                },
            ],
            room: Some("r".into()),
            channel: Some("Lobby".into()),
            at: 0,
            state: hermod_proto::ReportState::Open,
            outcome: None,
            forward: false,
            forward_with_name: false,
            forward_note: false,
            hub: None,
            forwarded_by: None,
            passed_to: None,
        };
        let event = Event::Admin {
            pending: vec![hermod_proto::PendingSignup {
                verified_at: None,
                name: "ana".into(),
                note: String::new(),
                requested_at: 0,
            }],
            accounts: Vec::new(),
            bots: Vec::new(),
            settings,
            reports: vec![report.summary()],
            report_numbers: vec![4],
            more_reports: 2,
            blocked_names: vec!["Help".into()],
            domain: "example.org".into(),
        };
        let mut seen = std::collections::HashSet::new();
        // A moderator hears of the report once, not of the sign-up.
        let news = admin_lines(false, &mut seen, Some(ServerRole::Moderator), &event);
        assert_eq!(
            news,
            ["New report 4 about sam@example.org. Type server report 4 to read it."]
        );
        assert!(admin_lines(false, &mut seen, Some(ServerRole::Moderator), &event).is_empty());
        let shown = admin_lines(true, &mut seen, Some(ServerRole::Moderator), &event);
        assert!(shown.contains(&"3 reports waiting. What a report holds is what its reporter copied, not proof of what was said.".to_string()), "{shown:?}");
        assert!(
            shown.iter().any(|l| l.starts_with("Report 4, ")
                && l.ends_with(": Spam. About sam@example.org. No permission to pass it on.")),
            "{shown:?}"
        );
        assert!(
            shown
                .iter()
                .any(|l| l.starts_with("2 more did not fit here."))
        );
        assert!(shown.iter().any(|l| l.contains("server resolve")));
        assert!(!shown.iter().any(|l| l.contains("server forward")));
        // The list holds none of what was said: reading one in full
        // does, with what a recording is and where it is kept.
        assert!(!shown.iter().any(|l| l.contains("buy now")));
        assert!(
            shown
                .iter()
                .all(|l| !l.contains("kim@example.org") && !l.contains("in Lobby"))
        );
        let full = report_in_full(&report.detail("example.org", None), 4);
        assert!(full[0].starts_with("Report 4, ") && full[0].ends_with(", from kim@example.org"));
        assert_eq!(
            full[1..3],
            ["About: sam@example.org", "What happened: Spam"]
        );
        assert!(full[3].starts_with("2 items, as the reporter copied them"));
        assert!(full[4].starts_with("sam@example.org, ") && full[4].ends_with(": buy now"));
        assert!(full[5].ends_with(", voice, 8 seconds, recording kept on the server, 2 kilobytes"));
        assert_eq!(full[6], "The reporter's note: Every day.");
        assert!(full[7].contains("staff web page"));

        // Reports that concern another server say where they may go and
        // where they came from.
        let base = hermod_proto::Report {
            id: "019b0f5e-7c3a-7abc-8def-0123456789ac".into(),
            about: person("sam@example.net"),
            room: None,
            channel: None,
            note: String::new(),
            items: vec![said("sam@example.net", "buy now")],
            ..report.clone()
        };
        let line =
            |r: &hermod_proto::Report| report_in_full(&r.detail("example.org", None), 5).join(" ");
        assert!(!line(&base).contains("allows passing"));
        let allowed = hermod_proto::Report {
            forward: true,
            ..base.clone()
        };
        assert!(
            line(&allowed)
                .ends_with("the reporter allows passing it on, without their name or their note.")
        );
        assert!(
            report_lines(&[allowed.summary()], &[5], 0)
                .last()
                .unwrap()
                .starts_with("Type server forward")
        );
        let named = hermod_proto::Report {
            forward_with_name: true,
            ..allowed.clone()
        };
        assert!(line(&named).ends_with(
            "the reporter allows passing it on, with their name and without their note."
        ));
        let noted = hermod_proto::Report {
            forward_note: true,
            ..named.clone()
        };
        assert!(
            line(&noted)
                .ends_with("the reporter allows passing it on, with their name and their note.")
        );
        let passed = hermod_proto::Report {
            passed_to: Some("example.net".into()),
            ..allowed.clone()
        };
        assert!(line(&passed).ends_with("Passed on to example.net."));
        // In a conversation another server hosts, about someone here.
        let hosted = hermod_proto::Report {
            about: person("ana@example.org"),
            room: Some("r".into()),
            hub: Some("example.net".into()),
            ..allowed.clone()
        };
        assert!(line(&hosted).contains("About: ana@example.org"));
        assert!(line(&hosted).ends_with("allows passing it on, without their name or their note."));
        assert!(!line(&hosted).contains("In: a conversation"));
        let channel = hermod_proto::Report {
            about: ReportAbout::Channel {
                address: "#Lobby@example.org".into(),
            },
            ..base.clone()
        };
        assert!(line(&channel).contains("About: the channel #Lobby@example.org "));
        let private = hermod_proto::Report {
            about: ReportAbout::PrivateChannel { room: "r".into() },
            ..base.clone()
        };
        assert!(line(&private).contains("About: a private channel "));
        // From another server: nobody is named unless they chose, and
        // several about one person in a day count as one.
        let from_there = hermod_proto::Report {
            from: String::new(),
            about: person("sam@example.org"),
            forwarded_by: Some("example.net".into()),
            ..base.clone()
        };
        let again = hermod_proto::Report {
            id: "019b0f5e-7c3a-7abc-8def-0123456789ad".into(),
            from: "ana@example.net".into(),
            ..from_there.clone()
        };
        let all = all_report_lines(&[from_there.summary(), again.summary()], &[5, 6]);
        assert!(all[1].starts_with("Report 6, "));
        assert!(all.iter().all(|l| !l.contains("example.net")));
        assert!(line(&from_there).ends_with("Passed on by example.net."));
        assert!(line(&again).contains("from ana@example.net"));
        assert!(
            report_in_full(&from_there.detail("example.org", None), 5)[0]
                .ends_with(", from someone on example.net, who is not named")
        );

        // The other server a report concerns.
        use crate::engine::report_server;
        let own = "kim@example.org";
        assert_eq!(report_server(own, "Sam", None), None);
        assert_eq!(report_server(own, "sam@Example.ORG", None), None);
        assert_eq!(
            report_server(own, "sam@Example.NET", None).as_deref(),
            Some("example.net")
        );
        let there = Target::Channel("#General@example.net".into());
        assert_eq!(
            report_server(own, "Sam", Some(&there)).as_deref(),
            Some("example.net")
        );
        assert_eq!(
            report_server(own, "Sam", Some(&Target::Channel("Lobby".into()))),
            None
        );
        assert!(
            !shown
                .iter()
                .any(|l| l.contains("Blocked") || l.contains("Waiting"))
        );
        // An admin sees the rest: sign-ups, settings and blocked names.
        let mut seen = std::collections::HashSet::new();
        let news = admin_lines(false, &mut seen, Some(ServerRole::Admin), &event);
        assert_eq!(news.len(), 2, "{news:?}");
        let shown = admin_lines(true, &mut seen, Some(ServerRole::Admin), &event);
        assert!(shown.contains(&"Blocked channel names: Help.".to_string()));
        assert!(shown.contains(&"Waiting: ana.".to_string()));
        assert!(shown.contains(&"Channels: public ones created by server Admins and Owners, private ones listed by everyone, private ones created by staff; private channels per account: 25; members per public channel: 1000; members per private channel: 100; everyone joins Lobby.".to_string()), "{shown:?}");
        assert!(admin_lines(true, &mut seen, None, &Event::Say("x".into())).is_empty());
        assert_eq!(report_lines(&[], &[], 0), ["No reports are waiting."]);
    }

    #[test]
    fn server_channels_read_as_a_line_each() {
        let lobby = hermod_proto::ServerChannel {
            reference: hermod_proto::PublicChannelRef([1; 16]),
            revision: 1,
            name: "Lobby".into(),
            created_at: 0,
            owners: vec!["kim@example.org".into()],
            members: 12,
            members_most: Some(40),
            online: 3,
            suspensions: vec![hermod_proto::Suspension {
                hold: hermod_proto::binding::Id::fresh(),
                inherited: false,
                until: None,
            }],
            joins_locked: false,
            delisted: false,
        };
        let lines = server_channel_lines(&[lobby]);
        assert_eq!(lines[0], "1 channel on the server:");
        assert_eq!(
            lines[1],
            "Lobby: Owners kim@example.org; 12 members of at most 40, 3 online now, suspension 1."
        );
        assert!(!lines.join(" ").contains("channel-remove"));
        assert_eq!(
            server_channel_lines(&[]),
            ["The server has no public channels."]
        );
    }

    #[test]
    fn channel_rows_say_the_staff_level() {
        let row = |level| {
            Item::Channel(ChannelInfo {
                name: "Lobby".into(),
                level,
                ..Default::default()
            })
            .label()
        };
        assert!(row(Some(Level::Admin)).starts_with("Lobby, public: channel, you are an Admin, "));
        assert!(row(Some(Level::Owner)).contains("you are an Owner"));
        assert!(!row(None).contains("you are"));
    }

    fn items() -> Vec<Item> {
        vec![
            Item::Channel(ChannelInfo {
                name: "Lobby".into(),
                online: 2,
                can_hear: 3,
                ..Default::default()
            }),
            Item::Channel(ChannelInfo {
                name: "Lab".into(),
                private: true,
                muted: true,
                ..Default::default()
            }),
            Item::Contact(ContactInfo {
                name: "Echo".into(),
                online: true,
                mutual: true,
                ..Default::default()
            }),
            Item::Contact(ContactInfo {
                name: "Sam@example.org".into(),
                display_name: Some("Sam Jones".into()),
                online: true,
                mutual: true,
                status: Status {
                    availability: Availability::Away,
                    message: "walking".into(),
                },
                verified: true,
                can_hear: true,
                ..Default::default()
            }),
        ]
    }

    fn run(line: &str, current: Option<&Target>) -> Input {
        let items = items();
        parse(
            line,
            &Context {
                items: &items,
                current,
            },
        )
    }

    #[test]
    fn history_reply_and_original_pick_items_of_the_history_shown() {
        use crate::history::{HistoryItem, ItemKind, Original, Reply};
        let lobby = Target::Channel("Lobby".into());
        assert!(matches!(
            run("history reply 2 on my way", Some(&lobby)),
            Input::Reply { item: Pick::Number(2), text } if text == "on my way"
        ));
        assert!(matches!(
            run("hist reply last yes", None),
            Input::Reply { item: Pick::Last, text } if text == "yes"
        ));
        assert!(matches!(
            run("history original 3", None),
            Input::Original(Pick::Number(3))
        ));
        assert!(matches!(
            run("history react 2 👍", None),
            Input::React { item: Pick::Number(2), emoji } if emoji == "👍"
        ));
        assert!(matches!(run("history react 2", None), Input::Say(_)));
        // A voice message of the history shown is played by its number.
        assert!(matches!(
            run("history play 2", None),
            Input::PlayItem(Pick::Number(2))
        ));
        for line in [
            "history play",
            "history play last",
            "history play 0",
            "history play 2 3",
        ] {
            assert!(
                matches!(run(line, None), Input::Say(e) if e.starts_with("Type history play")),
                "{line}"
            );
        }
        let shown = |voice: bool| crate::history::HistoryItem {
            id: 9,
            room: "r".into(),
            seq: 1,
            uid: "u".into(),
            at: 0,
            from: "kim@example.org".into(),
            name: "Kim".into(),
            own: false,
            kind: if voice {
                crate::history::ItemKind::Voice {
                    millis: 8000,
                    heard: true,
                    downloaded: false,
                }
            } else {
                crate::history::ItemKind::Text { text: "hi".into() }
            },
            reply: None,
            reactions: Vec::new(),
            unsent: None,
            spoken: None,
            seen: false,
        };
        let lobby_shown = Some(Target::Channel("Lobby".into()));
        assert!(matches!(
            play_item(lobby_shown.clone(), Ok(&shown(true))),
            Ok(Command::PlayItem { conversation: Target::Channel(c), id: 9 }) if c == "Lobby"
        ));
        assert_eq!(
            play_item(lobby_shown.clone(), Ok(&shown(false))).unwrap_err(),
            "That item is a message, not a voice message."
        );
        assert!(play_item(None, Ok(&shown(true))).is_err());
        assert_eq!(
            play_item(
                lobby_shown,
                Err("The history shown has items 1 to 3.".into())
            )
            .unwrap_err(),
            "The history shown has items 1 to 3."
        );
        assert!(matches!(
            run("history emoji thumbs up", None),
            Input::Say(text) if text.contains("👍 thumbs up (:+1:") || text.contains("👍 thumbs up (:thumbsup:")
        ));
        // No number, no text, or a number that is none: told how.
        for line in [
            "history reply",
            "history reply 2",
            "history reply 0 hello",
            "history reply two hello",
            "history original",
            "history original 2 extra",
        ] {
            assert!(matches!(run(line, None), Input::Say(_)), "{line}");
        }
        // history NAME still shows a conversation.
        assert!(matches!(
            run("history Lobby", None),
            Input::Engine(Command::History(t)) if t == lobby
        ));

        let item = |id: i64, own: bool, text: &str, reply: Option<Reply>| HistoryItem {
            id,
            room: "r".into(),
            seq: 0,
            uid: format!("uid-{id}"),
            at: 0,
            from: "sam@example.org".into(),
            name: if own { "You".into() } else { "Sam".into() },
            own,
            kind: ItemKind::Text { text: text.into() },
            reply,
            reactions: Vec::new(),
            unsent: None,
            spoken: None,
            seen: false,
        };
        let answers = |original| {
            Some(Reply {
                uid: "uid-7".into(),
                original,
            })
        };
        let shown = vec![
            item(7, false, "where are you", None),
            item(
                8,
                true,
                "on my way",
                answers(Original::Known {
                    id: 7,
                    from: "sam@example.org".into(),
                    name: "Sam".into(),
                    own: false,
                    excerpt: "where are you".into(),
                }),
            ),
            item(9, true, "hello", answers(Original::Deleted)),
            item(10, true, "again", answers(Original::Unknown)),
        ];
        assert_eq!(Pick::Number(2).of(&shown).unwrap().id, 8);
        assert_eq!(Pick::Last.of(&shown).unwrap().id, 7);
        assert!(Pick::Number(5).of(&shown).is_err());
        assert!(Pick::Number(1).of(&[]).is_err());
        assert!(Pick::Last.of(&shown[1..]).is_err());
        let lines = history_lines(&shown);
        assert!(lines[0].starts_with("1. Sam, "));
        assert!(lines[1].starts_with("2. You, "));
        assert!(lines[1].ends_with(", replying to Sam, \"where are you\": on my way"));
        assert!(original_line(&shown[1], &shown).starts_with("It answers 1. Sam, "));
        // The original is kept but not in the list shown.
        assert_eq!(
            original_line(&shown[1], &shown[1..]),
            "It answers a message from Sam that is not in the history shown: \"where are you\""
        );
        assert_eq!(
            original_line(&shown[2], &shown),
            "The message it answers was deleted."
        );
        assert_eq!(
            original_line(&shown[3], &shown),
            "The message it answers is not on this computer."
        );
        assert_eq!(
            original_line(&shown[0], &shown),
            "That item does not answer another."
        );
    }

    #[test]
    fn messages_go_to_the_chosen_or_named_conversation() {
        let current = Target::Channel("Lobby".into());
        match run("msg on my way: soon", Some(&current)) {
            Input::Engine(Command::SendMessage { to, text, .. }) => {
                assert_eq!(to, current);
                assert_eq!(text, "on my way: soon");
            }
            other => panic!("{other:?}"),
        }
        match run("msg sam: hello", Some(&current)) {
            Input::Engine(Command::SendMessage { to, text, .. }) => {
                assert_eq!(to, Target::Contact("Sam@example.org".into()));
                assert_eq!(text, "hello");
            }
            other => panic!("{other:?}"),
        }
        // Not a shortened name: that is part of the message.
        match run("msg s: hi", Some(&current)) {
            Input::Engine(Command::SendMessage { to, text, .. }) => {
                assert_eq!(to, current);
                assert_eq!(text, "s: hi");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(run("msg", Some(&current)), Input::Say(_)));
    }

    #[test]
    fn keeping_history_and_playing_missed_turns() {
        let current = Target::Contact("Sam@example.org".into());
        match run("history keep 7 24", Some(&current)) {
            Input::Engine(Command::SetRetention(to, r)) => {
                assert_eq!(to, current);
                assert_eq!((r.text_days, r.voice_hours), (7, 24));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            run("history keep lobby off", Some(&current)),
            Input::Engine(Command::SetRetention(Target::Channel(_), Retention::NONE))
        ));
        // The choices' words, as in every app's Keep on the server for.
        let week = crate::engine::KEEP_CHOICES[2].keep;
        assert!(matches!(
            run("contact keep week", Some(&current)),
            Input::Engine(Command::SetRetention(to, r)) if to == current && r == week
        ));
        assert!(matches!(
            run("contact keep Sam@example.org none", None),
            Input::Engine(Command::SetRetention(Target::Contact(_), Retention::NONE))
        ));
        assert!(matches!(
            run("account keep", None),
            Input::Settings(crate::settings::Ask::Get(name)) if name == "keep-on-server"
        ));
        assert!(matches!(
            run("account keep month", None),
            Input::Settings(crate::settings::Ask::Set(name, value))
                if name == "keep-on-server" && value == "month"
        ));
        assert!(matches!(
            run("channel keep 1 2 in lobby", None),
            Input::Engine(Command::Moderate {
                what: Moderate::History(_),
                ..
            })
        ));
        assert!(matches!(
            run("play again", None),
            Input::Engine(Command::PlayAgain)
        ));
        assert!(matches!(
            run("play", Some(&current)),
            Input::Engine(Command::PlayMissed(_))
        ));
        assert!(matches!(
            run("history clear all", None),
            Input::Confirm(Command::ClearHistory(None), _)
        ));
    }

    #[test]
    fn empty_line_and_talk_toggle() {
        assert!(matches!(run("", None), Input::Toggle));
        assert!(matches!(run("  talk ", None), Input::Toggle));
        assert!(matches!(run("stop", None), Input::Stop));
    }

    #[test]
    fn talk_subcommands() {
        assert!(matches!(run("talk on", None), Input::Engine(Command::Talk)));
        assert!(matches!(run("talk off", None), Input::Stop));
        assert!(matches!(
            run("talk toggle", None),
            Input::Engine(Command::TalkToggle)
        ));
        assert!(matches!(
            run("talk reply", None),
            Input::Engine(Command::TalkReply)
        ));
        assert!(matches!(run("talk status", None), Input::TalkStatus));
        assert!(matches!(
            run("talk mode reply", None),
            Input::Engine(Command::SetTalkMode(TalkMode::LastHeard))
        ));
        assert!(matches!(
            run("talk mode selected", None),
            Input::Engine(Command::SetTalkMode(TalkMode::Selected))
        ));
        assert!(matches!(run("talk mode sideways", None), Input::Say(_)));
        assert!(
            matches!(run("talk lobby", None), Input::TalkTo(Target::Channel(n)) if n == "Lobby")
        );
        assert!(
            matches!(run("talk to lobby", None), Input::TalkTo(Target::Channel(n)) if n == "Lobby")
        );
    }

    #[test]
    fn talk_status_lines() {
        let mut t = TalkState::default();
        t.event(&Event::TalkTargets {
            mode: TalkMode::LastHeard,
            selected: Some(Target::Channel("Lobby".into())),
            last_heard: Some(Target::Contact("kim@example.org".into())),
            held: None,
        });
        t.event(&Event::Talking {
            on: true,
            to: Some(Target::Channel("Lobby".into())),
            scripted: false,
        });
        assert_eq!(
            t.describe(true),
            "connected: yes\ntalking: Lobby\nmode: reply\nselected: Lobby\nlast heard: kim@example.org"
        );
        t.event(&Event::Reconnecting);
        assert!(t.describe(false).contains("talking: no"));
    }

    #[test]
    fn conversations_by_number_name_or_prefix() {
        let items = items();
        assert_eq!(find("1", &items).unwrap().name(), "Lobby");
        assert_eq!(find("lobby", &items).unwrap().name(), "Lobby");
        assert_eq!(find("sa", &items).unwrap().name(), "Sam@example.org");
        assert_eq!(find("Lab", &items).unwrap().name(), "Lab");
        let e = find("l", &items).unwrap_err();
        assert!(e.contains("Lobby or Lab"), "{e}");
        assert!(find("9", &items).is_err());
        assert!(find("0", &items).is_err());
        assert!(find("zed", &items).is_err());
        assert!(matches!(run("go ech", None), Input::Go(Target::Contact(n)) if n == "Echo"));
    }

    #[test]
    fn a_channel_is_found_with_its_sign_and_a_person_without() {
        let mut items = items();
        items.push(Item::Channel(ChannelInfo {
            name: "#General@example.net".into(),
            ..Default::default()
        }));
        let found = |typed: &str| find(typed, &items).map(|i| i.name().to_string());
        // One on this server, with the sign or without.
        assert_eq!(found("#lobby").as_deref(), Ok("Lobby"));
        assert_eq!(found("Lobby").as_deref(), Ok("Lobby"));
        // One on another server: its whole address, or the start of its
        // name.
        for typed in ["#general@example.net", "#gen", "gen", "General"] {
            assert_eq!(
                found(typed).as_deref(),
                Ok("#General@example.net"),
                "{typed}"
            );
        }
        // Without the sign that is how a person is written.
        assert_eq!(
            found("General@example.net").unwrap_err(),
            "A channel's address starts with #. If you mean the channel, type #General@example.net."
        );
        // A person is found as before, and is no channel.
        assert_eq!(found("sam@example.org").as_deref(), Ok("Sam@example.org"));
        assert!(found("#sam@example.org").is_err());
        // The engine reads what is typed for a channel to join or make.
        assert!(matches!(
            run("channel join #General@example.net", None),
            Input::Engine(Command::AddChannel(n)) if n == "#General@example.net"
        ));
    }

    #[test]
    fn removing_a_contact_asks_first() {
        let current = Target::Contact("Sam@example.org".into());
        assert!(matches!(
            run("contact remove", Some(&current)),
            Input::Confirm(Command::Remove(_), _)
        ));
        // The engine says what leaving a channel means, to ask.
        assert!(matches!(
            run("channel leave lobby", None),
            Input::Engine(Command::Leaving(n)) if n == "Lobby"
        ));
        assert!(matches!(
            run("channel hand-over Sam in lab", None),
            Input::Engine(Command::HandOver { channel, to }) if channel == "Lab" && to == "Sam"
        ));
        use crate::engine::Ownership;
        for (verb, choice) in [
            ("accept", Ownership::Accept(2)),
            ("decline", Ownership::Decline(2)),
            ("withdraw", Ownership::Withdraw(2)),
            ("successor", Ownership::Successor("2".into())),
        ] {
            assert!(matches!(run(&format!("channel {verb} 2 in lab"),None),
                Input::Engine(Command::Ownership{channel,what}) if channel=="Lab" && what==choice));
        }
        assert!(matches!(
            run("channel accept 0 in lab", None),
            Input::Say(_)
        ));
        assert!(matches!(
            run("channel successor in lab", None),
            Input::Say(_)
        ));
        assert!(matches!(run("channel accept 2@example.org",None),
            Input::Engine(Command::AcceptKeys(who)) if who=="2@example.org"));
        assert!(matches!(run("contact remove", None), Input::Say(_)));
    }

    #[test]
    fn status_with_a_message() {
        match run("status away out for lunch", None) {
            Input::Engine(Command::SetStatus(s)) => {
                assert_eq!(s.availability, Availability::Away);
                assert_eq!(s.message, "out for lunch");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            run("back", None),
            Input::Engine(Command::SetStatus(s)) if s == Status::default()
        ));
        assert!(matches!(run("status sleepy", None), Input::Say(_)));
    }

    #[test]
    fn moderation_on_the_chosen_or_named_channel() {
        let lobby = Target::Channel("Lobby".into());
        assert!(matches!(
            run("channel ban kim@example.net", Some(&lobby)),
            Input::Confirm(Command::Moderate { channel, what: Moderate::Ban(a) }, _)
                if channel == "Lobby" && a == "kim@example.net"
        ));
        // Letters that grow when lowered before "in" do not shift the split.
        assert!(matches!(
            run("channel ban \u{130}\u{130}\u{130}\u{130} in lab", Some(&lobby)),
            Input::Confirm(Command::Moderate { channel, what: Moderate::Ban(a) }, q)
                if channel == "Lab" && a == "\u{130}\u{130}\u{130}\u{130}" && q.contains("new key")
        ));
        // Kicking with a change of key is asked about first, in plain
        // words, and needs an admin.
        assert!(matches!(
            run("channel kick-and-change-key sam in lab", Some(&lobby)),
            Input::Confirm(Command::Moderate { channel, what: Moderate::KickRekey(a) }, q)
                if channel == "Lab" && a == "sam"
                    && q.starts_with("Kick sam from Lab and change the channel's key?")
                    && q.contains("The device of every member changes to the new key")
        ));
        assert!(matches!(
            run("channel kick-key sam", Some(&lobby)),
            Input::Confirm(Command::Moderate { channel, what: Moderate::KickRekey(a) }, _)
                if channel == "Lobby" && a == "sam"
        ));
        assert_eq!(Moderate::KickRekey("Sam".into()).needs(), Level::Admin);
        assert!(matches!(
            run("channel kick \u{130}\u{130}\u{130}\u{130} IN Lab", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::Kick(a) })
                if channel == "Lab" && a == "\u{130}\u{130}\u{130}\u{130}"
        ));
        assert!(matches!(
            run("ch limit 30 in lab", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::TalkLimit(30) })
                if channel == "Lab"
        ));
        // Which servers a channel takes people from.
        assert!(matches!(
            run("channel allow-server example.net", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::AllowServer(s) })
                if channel == "Lobby" && s == "example.net"
        ));
        assert!(matches!(
            run("channel remove-server example.net in lab", Some(&lobby)),
            Input::Confirm(Command::Moderate { channel, what: Moderate::RemoveServer(s) }, q)
                if channel == "Lab" && s == "example.net" && q.contains("cannot rejoin")
        ));
        assert!(matches!(
            run("channel any-server", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::AnyServer })
                if channel == "Lobby"
        ));
        assert!(matches!(
            run("channel servers in lab", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::Show })
                if channel == "Lab"
        ));
        for wrong in [
            "channel allow-server",
            "channel remove-server a.example b.example",
        ] {
            assert!(
                matches!(run(wrong, Some(&lobby)), Input::Say(e) if e.contains("server's domain")),
                "{wrong}"
            );
        }
        assert!(matches!(run("channel info", None), Input::Say(_)));
        let sam = Target::Contact("Sam@example.org".into());
        assert!(
            matches!(run("channel info", Some(&sam)), Input::Say(e) if e.contains("not a channel"))
        );
        // A welcome is free text: "in" stays in it.
        assert!(matches!(
            run("channel welcome Join in Lab", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::Welcome(t) })
                if channel == "Lobby" && t == "Join in Lab"
        ));
        // The reports sent to a channel's staff.
        use crate::engine::ChannelReportAct;
        assert!(matches!(
            run("channel reports", Some(&lobby)),
            Input::Engine(Command::ChannelReports { channel, act: ChannelReportAct::List })
                if channel == "Lobby"
        ));
        assert!(matches!(
            run("channel reports 3 in lab", Some(&lobby)),
            Input::Engine(Command::ChannelReports { channel, act: ChannelReportAct::Show(3) })
                if channel == "Lab"
        ));
        assert!(matches!(
            run("channel reports delete 3", Some(&lobby)),
            Input::Confirm(
                Command::ChannelReports { channel, act: ChannelReportAct::Delete(3) },
                q,
            ) if channel == "Lobby" && q.contains("from this device")
        ));
        assert!(matches!(
            run("channel reports off in Lab", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::Reports(false) })
                if channel == "Lab"
        ));
        assert!(matches!(
            run("channel reports on", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::Reports(true) })
                if channel == "Lobby"
        ));
        for wrong in [
            "channel reports 0",
            "channel reports delete",
            "channel reports delete x",
            "channel reports 3 4",
            "channel reports maybe",
        ] {
            assert!(
                matches!(run(wrong, Some(&lobby)), Input::Say(e) if e.starts_with("Type channel reports")),
                "{wrong}"
            );
        }
        // A report about someone in a channel can go to its staff too.
        let (named, options) = report_options("2 admins as spam").unwrap();
        assert_eq!(named, "2");
        assert!(options.channel_staff && !options.channel_staff_named);
        let (_, options) = report_options("2 admins-named note admins").unwrap();
        assert!(options.channel_staff && options.channel_staff_named);
        assert_eq!(options.note, "admins");
        assert!(!report_options("2").unwrap().1.channel_staff);
        // A bare name says which channel; anything else is not taken.
    }

    #[test]
    fn channel_subcommands() {
        let lobby = Target::Channel("Lobby".into());
        assert!(matches!(
            run("channel create private Book club", None),
            Input::Engine(Command::CreatePrivateChannel(n)) if n == "Book club"
        ));
        // Private unless public is asked for.
        assert!(matches!(
            run("ch create Book club", None),
            Input::Engine(Command::CreatePrivateChannel(n)) if n == "Book club"
        ));
        assert!(matches!(
            run("channel create public Book club", None),
            Input::Engine(Command::CreateChannel(n)) if n == "Book club"
        ));
        assert!(matches!(run("channel create public", None), Input::Say(_)));
        for typed in ["channel limits", "ch limits"] {
            assert!(matches!(
                run(typed, None),
                Input::Engine(Command::ChannelLimits)
            ));
        }
        let pool = |allowed, used, most| hermod_proto::ChannelPool {
            allowed,
            used,
            most,
        };
        assert_eq!(
            channel_limit_lines(&pool(false, 0, 0), &pool(true, 2, 25)),
            [
                "Private channels: 2 of 25 used.",
                "Public channels: you cannot create them on this server."
            ]
        );
        assert_eq!(
            channel_limit_lines(&pool(true, 3, 0), &pool(true, 25, 25)),
            [
                "Private channels: 25 of 25 used. That is the most this server allows one account. Deleting one frees a slot.",
                "Public channels: 3 used, with no limit."
            ]
        );
        assert!(matches!(
            run("channel join hermod://channel/example.org/Lab", None),
            Input::Engine(Command::AskJoinLink(_))
        ));
        assert!(matches!(
            run("channel join Lab", None),
            Input::Engine(Command::AddChannel(n)) if n == "Lab"
        ));
        assert!(matches!(
            run("channel who lab", Some(&lobby)),
            Input::Engine(Command::Who(n)) if n == "Lab"
        ));
        assert!(matches!(
            run("channel share", Some(&lobby)),
            Input::Engine(Command::ChannelLink(n)) if n == "Lobby"
        ));
        // Invite links: the usual limits, or the ones typed.
        use crate::engine::LinkTerms;
        assert!(matches!(
            run("channel link lab", Some(&lobby)),
            Input::Engine(Command::ChannelLink(n)) if n == "Lab"
        ));
        assert!(matches!(
            run("channel link create", Some(&lobby)),
            Input::Engine(Command::CreateChannelLink { channel, terms })
                if channel == "Lobby" && terms == LinkTerms::default()
        ));
        assert!(matches!(
            run("channel link create expires 1h uses 5 label Choir friends in Lab", Some(&lobby)),
            Input::Engine(Command::CreateChannelLink { channel, terms })
                if channel == "Lab" && terms == LinkTerms {
                    expires_in: Some(3600),
                    uses: Some(5),
                    label: Some("Choir friends".into()),
                    guest: None,
                    listener: false,
                }
        ));
        assert!(matches!(
            run("channel link create uses unlimited expires never", Some(&lobby)),
            Input::Engine(Command::CreateChannelLink { terms, .. })
                if terms == LinkTerms {
                    expires_in: None,
                    uses: None,
                    ..LinkTerms::default()
                }
        ));
        // A guest pass, and a link that makes whoever joins a listener.
        assert!(matches!(
            run("channel link create guest 1d uses 1 in Lab", Some(&lobby)),
            Input::Engine(Command::CreateChannelLink { channel, terms })
                if channel == "Lab" && terms == LinkTerms {
                    guest: Some(86_400),
                    uses: Some(1),
                    ..LinkTerms::default()
                }
        ));
        assert!(matches!(
            run("channel link create listen-only guest 30d label Open day", Some(&lobby)),
            Input::Engine(Command::CreateChannelLink { terms, .. })
                if terms == LinkTerms {
                    guest: Some(30 * 86_400),
                    listener: true,
                    label: Some("Open day".into()),
                    ..LinkTerms::default()
                }
        ));
        assert!(matches!(
            run("channel link create guest 1h guest off", Some(&lobby)),
            Input::Engine(Command::CreateChannelLink { terms, .. })
                if terms == LinkTerms::default()
        ));
        for bad in [
            "channel link create guest 31d",
            "channel link create guest never",
            "channel link create guest",
            "channel link create guest 0h",
            "channel link create expires soon",
            "channel link create uses 0",
            "channel link create uses 100001",
            "channel link create expires 400d",
            // Not a length of time, whatever its last character is: a
            // letter that takes more than one byte is typed input like
            // any other.
            "channel link create expires 7\u{434}",
            "channel link create expires \u{434}",
            "channel link create expires 7",
            "channel link create expires -1h",
            "channel link create label",
            "channel link create forever",
        ] {
            assert!(
                matches!(run(bad, Some(&lobby)), Input::Say(m) if m.starts_with("Type channel link create")),
                "{bad}"
            );
        }
        assert!(matches!(
            run("channel link list", Some(&lobby)),
            Input::Engine(Command::ChannelLinks(n)) if n == "Lobby"
        ));
        assert!(matches!(
            run("channel link revoke 12 in Lab", Some(&lobby)),
            Input::Engine(Command::RevokeChannelLink { channel, link: 12 }) if channel == "Lab"
        ));
        assert!(matches!(
            run("channel link revoke twelve", Some(&lobby)),
            Input::Say(m) if m.contains("the link's number")
        ));
        // Contact links: seven days and one person, or the limits typed.
        use crate::engine::ContactLinkAct;
        for typed in ["contact link", "contact link create"] {
            assert!(
                matches!(
                    run(typed, Some(&lobby)),
                    Input::Engine(Command::ContactLink(ContactLinkAct::Create(terms)))
                        if terms == LinkTerms {
                            expires_in: Some(7 * 86_400),
                            uses: Some(1),
                            ..LinkTerms::default()
                        }
                ),
                "{typed}"
            );
        }
        assert!(matches!(
            run("contact link create expires never uses 5 label Choir friends", Some(&lobby)),
            Input::Engine(Command::ContactLink(ContactLinkAct::Create(terms)))
                if terms == LinkTerms {
                    expires_in: None,
                    uses: Some(5),
                    label: Some("Choir friends".into()),
                    guest: None,
                    listener: false,
                }
        ));
        // A contact link is no guest pass, and makes nobody a listener.
        for bad in [
            "contact link create guest 1d",
            "contact link create listen-only",
        ] {
            assert!(
                matches!(run(bad, Some(&lobby)), Input::Say(m) if m.starts_with("A contact link makes nobody")),
                "{bad}"
            );
        }
        // Listeners and guests, for a channel's admins.
        assert!(matches!(
            run("channel listener Sam in Lab", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::Listener(who, true) })
                if channel == "Lab" && who == "Sam"
        ));
        assert!(matches!(
            run("channel listener sam@example.net off", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::Listener(who, false) })
                if channel == "Lobby" && who == "sam@example.net"
        ));
        assert!(matches!(
            run("channel listener", Some(&lobby)),
            Input::Say(m) if m.starts_with("Type channel listener")
        ));
        assert!(matches!(
            run("channel keep-guest Sam", Some(&lobby)),
            Input::Engine(Command::Moderate { channel, what: Moderate::KeepGuest(who) })
                if channel == "Lobby" && who == "Sam"
        ));
        assert_eq!(Moderate::Listener("Sam".into(), true).needs(), Level::Admin);
        assert_eq!(Moderate::KeepGuest("Sam".into()).needs(), Level::Admin);
        for bad in [
            "contact link create expires soon",
            "contact link create uses 0",
            "contact link create label",
        ] {
            assert!(
                matches!(run(bad, Some(&lobby)), Input::Say(m) if m.starts_with("Type contact link create")),
                "{bad}"
            );
        }
        assert!(matches!(
            run("contact link list", Some(&lobby)),
            Input::Engine(Command::ContactLink(ContactLinkAct::List))
        ));
        assert!(matches!(
            run("contact link revoke 12", Some(&lobby)),
            Input::Engine(Command::ContactLink(ContactLinkAct::Revoke(12)))
        ));
        assert!(matches!(
            run("contact link revoke all", Some(&lobby)),
            Input::Confirm(Command::ContactLink(ContactLinkAct::RevokeAll), question)
                if question.starts_with("Revoke every contact link?")
        ));
        assert!(matches!(
            run("contact link revoke twelve", Some(&lobby)),
            Input::Say(m) if m.contains("the link's number")
        ));
        assert!(matches!(
            run("contact link mine", Some(&lobby)),
            Input::Say(m) if m.starts_with("Type contact link for a link")
        ));
        assert!(matches!(
            run("channel link revoke-all", Some(&lobby)),
            Input::Confirm(Command::RevokeChannelLinks(n), question)
                if n == "Lobby" && question.starts_with("Revoke every invite link to Lobby?")
        ));
        assert!(matches!(
            run("channel member-invites off", Some(&lobby)),
            Input::Engine(Command::Moderate {
                what: Moderate::MemberInvites(false),
                ..
            })
        ));
        assert!(matches!(
            run("channel member-invites", Some(&lobby)),
            Input::Say(m) if m == "Type channel member-invites on or off."
        ));
        use hermod_proto::moderation::NewcomerHistory;
        for (typed, chosen) in [
            (
                "channel set history-for-newcomers week",
                NewcomerHistory::Week,
            ),
            (
                "channel set history-for-newcomers None",
                NewcomerHistory::None,
            ),
            ("channel newcomers all in Lab", NewcomerHistory::All),
        ] {
            assert!(
                matches!(
                    run(typed, Some(&lobby)),
                    Input::Engine(Command::Moderate { what: Moderate::NewcomerHistory(n), .. })
                        if n == chosen
                ),
                "{typed}"
            );
        }
        assert!(matches!(
            run("channel set history-for-newcomers month", Some(&lobby)),
            Input::Say(m) if m.starts_with("Type channel set history-for-newcomers followed by")
        ));
        assert!(matches!(
            run("channel set guest-history on", Some(&lobby)),
            Input::Engine(Command::Moderate {
                what: Moderate::GuestHistory(true),
                ..
            })
        ));
        assert!(matches!(
            run("channel set", Some(&lobby)),
            Input::Say(m) if m.starts_with("Type channel set followed by")
        ));
        assert!(matches!(
            run("channel invite Sam in Lab", Some(&lobby)),
            Input::Engine(Command::InviteToChannel { channel, who })
                if channel == "Lab" && who == "Sam"
        ));
        assert!(matches!(
            run("channel invitations join 1", None),
            Input::Invitations(a) if a == "join 1"
        ));
    }

    #[test]
    fn keys_and_devices() {
        assert!(matches!(
            run("account link 1234 5678", None),
            Input::Engine(Command::LinkDevice(c)) if c == "12345678"
        ));
        assert!(matches!(
            run("account recover  one two\tthree", None),
            Input::Engine(Command::Recover(w)) if w.expose() == "one two three"
        ));
        assert!(matches!(
            run("account startover", None),
            Input::Confirm(Command::StartOver, _)
        ));
        assert!(
            matches!(run("contact words sam", None), Input::Engine(Command::SafetyWords(n)) if n == "Sam@example.org")
        );
        assert!(matches!(run("contact verify lobby", None), Input::Say(_)));
    }

    #[test]
    fn numbered_questions_tell_terminal_users_how_to_reply() {
        for (event, command) in [
            (
                Event::AccountReview {
                    number: 41,
                    question: "Delete?".into(),
                },
                "account confirm 41",
            ),
            (
                Event::StaffClosure {
                    number: 18,
                    question: "Close?".into(),
                },
                "server confirm-closure 18",
            ),
            (
                Event::EraseCopy {
                    number: 53,
                    question: "Erase?".into(),
                },
                "channel erase-copy 53",
            ),
            (
                Event::OwnershipOffered {
                    channel: "Den".into(),
                    number: 2,
                    text: "Take over?".into(),
                },
                "channel accept 2 in Den",
            ),
        ] {
            let lines = event_lines(&event, false);
            assert_eq!(lines.len(), 1);
            assert!(lines[0].contains(command));
        }
    }

    #[test]
    fn account_and_invitation_commands() {
        let ctx = Context {
            items: &[],
            current: None,
        };
        let parse = |line: &str| parse(line, &ctx);
        assert!(matches!(parse("account password"), Input::ChangePassword));
        assert!(matches!(
            parse("history mine"),
            Input::Settings(crate::settings::Ask::Get(name)) if name == "keep-on-server"
        ));
        assert!(matches!(
            parse("hist mine week"),
            Input::Settings(crate::settings::Ask::Set(name, value))
                if name == "keep-on-server" && value == "week"
        ));
        assert!(matches!(parse("account paste"), Input::PasteLink));
        assert!(matches!(
            parse("account devices"),
            Input::Engine(Command::Send(ClientMessage::ListDevices))
        ));
        assert!(matches!(
            parse("account forget-device 2"),
            Input::ForgetDevice(2)
        ));
        assert!(matches!(parse("account forget-device x"), Input::Say(_)));
        assert!(matches!(
            parse("account logout-device 3"),
            Input::ForgetDevice(3)
        ));
        let security = |line: &str| match parse(line) {
            Input::Engine(Command::Send(ClientMessage::Security { request })) => Some(request),
            Input::Confirm(Command::Send(ClientMessage::Security { request }), _) => Some(request),
            _ => None,
        };
        assert_eq!(security("account security"), Some(SecurityRequest::Status));
        assert_eq!(
            security("account totp on"),
            Some(SecurityRequest::TotpStart)
        );
        assert_eq!(
            security("account totp confirm 123 456"),
            Some(SecurityRequest::TotpConfirm {
                code: "123456".into()
            })
        );
        assert_eq!(
            security("account totp off abcd-efgh"),
            Some(SecurityRequest::TotpOff {
                code: "abcd-efgh".into()
            })
        );
        assert!(matches!(parse("account totp off"), Input::Say(_)));
        assert_eq!(
            security("account backup-codes 123456"),
            Some(SecurityRequest::NewBackupCodes {
                code: "123456".into()
            })
        );
        assert_eq!(
            security("account passkey remove 3"),
            Some(SecurityRequest::RemovePasskey { id: 3 })
        );
        assert!(matches!(parse("account passkey remove x"), Input::Say(_)));
        assert_eq!(
            security("account approve bcdf-ghjk"),
            Some(SecurityRequest::ApproveBrowser {
                code: "bcdf-ghjk".into()
            })
        );
        assert!(matches!(
            parse("account code 123 456"),
            Input::Engine(Command::SecondFactor(c)) if c.expose() == "123456"
        ));
        assert!(matches!(parse("account code"), Input::Say(_)));
        let invite = |line: &str| match parse(line) {
            Input::Engine(Command::Send(ClientMessage::Invite { request })) => Some(request),
            _ => None,
        };
        assert_eq!(
            invite("server invite create"),
            Some(InviteRequest::Create {
                uses: None,
                days: None
            })
        );
        assert_eq!(
            invite("server invite create 5 30"),
            Some(InviteRequest::Create {
                uses: Some(5),
                days: Some(30)
            })
        );
        assert_eq!(invite("server invite list"), Some(InviteRequest::List));
        assert_eq!(invite("server invites"), Some(InviteRequest::List));
        assert_eq!(
            invite("server invite revoke 3"),
            Some(InviteRequest::Revoke { id: 3 })
        );
        assert_eq!(invite("server invite revoke"), None);
        assert_eq!(invite("server invite create lots"), None);

        let devices = [
            DeviceInfo {
                id: 7,
                name: "Phone".into(),
                created_at: 0,
                last_seen: None,
                this_device: false,
                key_device: None,
            },
            DeviceInfo {
                id: 3,
                name: "Laptop".into(),
                created_at: 0,
                last_seen: Some(5),
                this_device: true,
                key_device: None,
            },
        ];
        let (command, question) = forget_device(1, &devices).unwrap();
        assert!(matches!(
            command,
            Command::Send(ClientMessage::ForgetDevice { device: Some(7) })
        ));
        assert!(question.contains("Phone"));
        assert!(
            forget_device(2, &devices)
                .unwrap_err()
                .contains("account logout")
        );
        assert!(forget_device(3, &devices).is_err());
        let lines = device_lines(&devices);
        assert!(lines.starts_with("1: Phone, logged in"), "{lines}");
        assert!(lines.contains("2: Laptop (this device)"), "{lines}");
    }

    #[test]
    fn admin_requests() {
        assert!(matches!(
            run("server signups approval", None),
            Input::Engine(Command::Send(ClientMessage::Admin(
                AdminRequest::SetSettings { change }
            ))) if change.signups == Some(SignupMode::Approval)
        ));
        let set = |line| match run(line, None) {
            Input::Engine(Command::Send(ClientMessage::Admin(AdminRequest::SetSettings {
                change,
            }))) => Some(change),
            _ => None,
        };
        assert_eq!(
            set("server set name Hilltop Radio")
                .unwrap()
                .name
                .as_deref(),
            Some("Hilltop Radio")
        );
        assert_eq!(
            set("server set name off").unwrap().name.as_deref(),
            Some("")
        );
        assert_eq!(
            set("server set description A server for the Kim family")
                .unwrap()
                .description
                .as_deref(),
            Some("A server for the Kim family")
        );
        assert_eq!(
            set("server set accent #1D4ED8").unwrap().accent.as_deref(),
            Some("#1D4ED8")
        );
        assert_eq!(
            set("server set accent-dark off")
                .unwrap()
                .accent_dark
                .as_deref(),
            Some("")
        );
        assert_eq!(
            set("server set talk-limit 10m").unwrap().talk_seconds,
            Some(600)
        );
        assert_eq!(
            set("server set voice-quality Very low")
                .unwrap()
                .voice_quality,
            Some(hermod_proto::moderation::VoiceQuality::VeryLow)
        );
        assert_eq!(
            set("server set quality medium").unwrap().voice_quality,
            Some(hermod_proto::moderation::VoiceQuality::Medium)
        );
        assert_eq!(set("server set voice-quality best"), None);
        assert_eq!(
            set("server set voice-packets 20").unwrap().voice_packet_ms,
            Some(hermod_proto::moderation::PacketLength::Ms20)
        );
        assert_eq!(
            set("server set packets 10 ms").unwrap().voice_packet_ms,
            Some(hermod_proto::moderation::PacketLength::Ms10)
        );
        assert_eq!(
            set("server set voice-packets 40").unwrap().voice_packet_ms,
            Some(hermod_proto::moderation::PacketLength::Ms40)
        );
        assert_eq!(set("server set voice-packets 60"), None);
        assert_eq!(set("server set voice-packets 15"), None);
        assert_eq!(
            set("server set voice-hours 48").unwrap().voice_hours,
            Some(48)
        );
        assert_eq!(
            set("server set member-invites off").unwrap().members_invite,
            Some(false)
        );
        let keys = set("server set refresh-hours 12").unwrap();
        assert_eq!(keys.refresh_hours, Some(12));
        assert_eq!(set("server set idle-days 60").unwrap().idle_days, Some(60));
        // Who may make a kind of channel: the admins value keeps the
        // moderators out.
        assert_eq!(
            set("server set public-channels admins")
                .unwrap()
                .public_channels,
            Some(hermod_proto::ChannelMakers::Admins)
        );
        assert_eq!(
            set("server set private-channels Admins")
                .unwrap()
                .private_channels,
            Some(hermod_proto::ChannelMakers::Admins)
        );
        assert_eq!(set("server set public-channels owners"), None);
        assert_eq!(set("server set colour blue"), None);
        assert_eq!(set("server set text-days lots"), None);
        assert!(matches!(
            run("server approve ana", None),
            Input::Engine(Command::Send(ClientMessage::Admin(AdminRequest::Approve { name }))) if name == "ana"
        ));
        assert!(matches!(run("server approve", None), Input::Say(_)));
    }

    #[test]
    fn planning_a_restart() {
        let plan = |line| match run(line, None) {
            Input::Engine(Command::Send(ClientMessage::Admin(AdminRequest::PlanRestart {
                seconds,
                reason,
            }))) => Some((seconds, reason)),
            _ => None,
        };
        assert_eq!(plan("server restart 5m"), Some((300, None)));
        assert_eq!(
            plan("server restart 1h30m Updating the server."),
            Some((5_400, Some("Updating the server.".into())))
        );
        assert_eq!(plan("server restart 10"), Some((600, None)), "minutes");
        assert!(matches!(
            run("server restart off", None),
            Input::Engine(Command::Send(ClientMessage::Admin(
                AdminRequest::CancelRestart
            )))
        ));
        assert!(matches!(run("server restart soon", None), Input::Say(_)));
        for (typed, want) in [
            ("server talk-limit 90s", 90),
            ("server talk-limit 2m", 120),
            ("server talk-limit 45", 45),
            ("server set talk-limit 2m", 120),
            ("server set talk-limit 30", 30),
        ] {
            assert!(
                matches!(
                    run(typed, None),
                    Input::Engine(Command::Send(ClientMessage::Admin(AdminRequest::SetSettings { change }))) if change.talk_seconds == Some(want)
                ),
                "{typed}"
            );
        }
        assert!(matches!(
            run("server make-admin Sam", None),
            Input::Engine(Command::Send(ClientMessage::Admin(AdminRequest::SetRole { name, role: Some(ServerRole::Admin) }))) if name == "Sam"
        ));
        assert!(matches!(
            run("server remove-admin Sam", None),
            Input::Engine(Command::Send(ClientMessage::Admin(AdminRequest::SetRole {
                role: None,
                ..
            })))
        ));
        assert!(matches!(run("server restart", None), Input::Say(_)));
        assert!(matches!(
            run("server pair", None),
            Input::Engine(Command::PairTicket { minutes: None })
        ));
        assert!(matches!(
            run("server pair 60", None),
            Input::Engine(Command::PairTicket { minutes: Some(60) })
        ));
        assert!(matches!(run("server pair soon", None), Input::Say(_)));
        // The ticket on a line of its own, then what to do with it.
        let made = Event::PairTicket {
            ticket: "hermod-pair:example.org#AAECAwQFBgcICQoLDA0ODw".into(),
            about: "It pairs one server with example.org, once.".into(),
        };
        let lines = event_lines(&made, false);
        assert_eq!(
            lines,
            [
                "Pairing ticket: hermod-pair:example.org#AAECAwQFBgcICQoLDA0ODw",
                "It pairs one server with example.org, once."
            ]
        );
    }

    #[test]
    fn a_password_change_and_keep_my_history_for_are_said() {
        assert_eq!(
            event_lines(&Event::PasswordChanged, false),
            ["Password changed. Your other devices are logged out."]
        );
        let week = crate::engine::KEEP_CHOICES[2].keep;
        let keep = |changed| Event::Keep {
            keep: week,
            most: Retention::ANY,
            changed,
        };
        // Said when it changed, not at each login.
        assert!(event_lines(&keep(false), false).is_empty());
        assert_eq!(
            event_lines(&keep(true), false),
            ["Keep on the server for is now: A week of messages, a day of voice."]
        );
    }

    #[test]
    fn labels_omit_only_our_own_domain_and_keep_the_target() {
        let item = items().remove(3);
        let target = item.target();
        assert!(
            item.label_for("kim@EXAMPLE.ORG")
                .starts_with("Sam Jones (Sam): contact,")
        );
        assert!(
            item.label_for("kim@example.net")
                .starts_with("Sam Jones (Sam@example.org): contact,")
        );
        assert_eq!(item.label_for(""), item.label());
        assert_eq!(item.target(), target);
        assert_eq!(
            crate::engine::person_for("@example.org", "sam@example.org"),
            "@example.org"
        );
    }

    #[test]
    fn labels_read_like_the_desktop_app() {
        let items = items();
        assert_eq!(
            items[0].label(),
            "Lobby, public: channel, 3 can hear, 2 online"
        );
        assert_eq!(
            items[1].label(),
            "Lab, private: channel, nobody else can hear, nobody online, notifications muted"
        );
        assert_eq!(
            items[2].label(),
            "Echo: test contact, plays back what you say"
        );
        assert!(
            items[3]
                .label()
                .starts_with("Sam Jones (Sam@example.org): contact, online, away")
        );
        assert!(items[3].label().ends_with(", verified"));
        // A contact on another server, for an account that is local to
        // its own: said before whether they are there.
        let out_of_reach = Item::Contact(ContactInfo {
            name: "kim@example.net".into(),
            online: true,
            mutual: true,
            local_account: true,
            ..Default::default()
        });
        assert!(
            out_of_reach.label().starts_with(
                "kim@example.net: contact, not reachable: your account is local to this server"
            ),
            "{}",
            out_of_reach.label()
        );
    }

    /// A channel member is verified by address, from the channel group:
    /// they need not be a contact.
    #[test]
    fn a_channel_member_is_verified_by_address() {
        assert!(matches!(
            run("channel words sam@example.org", None),
            Input::Engine(Command::SafetyWords(a)) if a == "sam@example.org"
        ));
        assert!(matches!(
            run("ch verify sam@example.org", None),
            Input::Engine(Command::SetVerified(a, true)) if a == "sam@example.org"
        ));
        assert!(matches!(
            run("channel unverify sam@example.org", None),
            Input::Engine(Command::SetVerified(a, false)) if a == "sam@example.org"
        ));
        assert!(matches!(
            run("channel accept sam@example.org", None),
            Input::Engine(Command::AcceptKeys(a)) if a == "sam@example.org"
        ));
        assert!(matches!(run("channel words", None), Input::Say(_)));
    }

    #[test]
    fn who_can_hear_mute_read_aloud_and_settings() {
        let lobby = Target::Channel("Lobby".into());
        let sam = Target::Contact("Sam@example.org".into());
        assert!(matches!(
            run("channel hear", Some(&lobby)),
            Input::Engine(Command::WhoCanHear(t)) if t == lobby
        ));
        assert!(matches!(
            run("ch hear Lobby", None),
            Input::Engine(Command::WhoCanHear(t)) if t == lobby
        ));
        assert!(matches!(
            run("contact hear sam", None),
            Input::Engine(Command::WhoCanHear(t)) if t == sam
        ));
        assert!(matches!(
            run("channel mute in Lobby", None),
            Input::Engine(Command::SetMuted(t, true)) if t == lobby
        ));
        assert!(matches!(
            run("contact unmute", Some(&sam)),
            Input::Engine(Command::SetMuted(t, false)) if t == sam
        ));
        assert!(matches!(
            run("channel read off in Lobby", None),
            Input::Engine(Command::SetReadAloud(t, Some(false))) if t == lobby
        ));
        assert!(matches!(
            run("contact read default sam", None),
            Input::Engine(Command::SetReadAloud(t, None)) if t == sam
        ));
        assert!(matches!(
            run("contact read loudly", Some(&sam)),
            Input::Say(_)
        ));
        assert!(matches!(
            run("status invisible", None),
            Input::Engine(Command::SetStatus(s)) if s.availability == Availability::Invisible
        ));
        assert!(matches!(
            run("settings set say-listeners off", None),
            Input::Settings(crate::settings::Ask::Set(n, v)) if n == "say-listeners" && v == "off"
        ));
        assert!(matches!(
            run("settings", None),
            Input::Settings(crate::settings::Ask::List)
        ));
    }

    #[test]
    fn the_public_list_and_requests_to_join() {
        use crate::engine::Moderate;
        let den = Target::Channel("Lab".into());
        assert!(matches!(
            run("channel browse", None),
            Input::Engine(Command::PublicChannels(None))
        ));
        assert!(matches!(
            run("channel browse example.net", None),
            Input::Engine(Command::PublicChannels(Some(d))) if d == "example.net"
        ));
        assert!(matches!(
            run("channel browse two words", None),
            Input::Say(_)
        ));
        assert!(matches!(
            run("channel ask #General@example.net", None),
            Input::Engine(Command::AskToJoin(c)) if c == "#General@example.net"
        ));
        assert!(matches!(
            run("channel ask", None),
            Input::Say(m) if m.contains("channel browse")
        ));
        assert!(matches!(
            run("channel requests", Some(&den)),
            Input::Engine(Command::JoinRequests(c)) if c == "Lab"
        ));
        assert!(matches!(
            run("channel requests in Lab", None),
            Input::Engine(Command::JoinRequests(c)) if c == "Lab"
        ));
        assert!(matches!(
            run("channel requests let-in kim@example.net", Some(&den)),
            Input::Engine(Command::AnswerJoinRequest { channel, who, let_in: true })
                if channel == "Lab" && who == "kim@example.net"
        ));
        assert!(matches!(
            run("channel requests decline kim@example.net in Lab", None),
            Input::Engine(Command::AnswerJoinRequest { channel, who, let_in: false })
                if channel == "Lab" && who == "kim@example.net"
        ));
        assert!(matches!(
            run("channel requests decline", Some(&den)),
            Input::Say(m) if m.contains("the address of someone who asked")
        ));
        assert!(matches!(
            run("channel requests off", Some(&den)),
            Input::Engine(Command::Moderate { channel, what: Moderate::JoinRequests(false) })
                if channel == "Lab"
        ));
        assert!(matches!(
            run("channel requests on", Some(&den)),
            Input::Engine(Command::Moderate {
                what: Moderate::JoinRequests(true),
                ..
            })
        ));
        assert!(matches!(
            run("channel requests maybe", Some(&den)),
            Input::Say(_)
        ));
        // Listing asks first, and says what it shows to whom.
        let Input::Confirm(command, question) = run("channel listed on For the choir", Some(&den))
        else {
            panic!("listing does not ask first");
        };
        assert_eq!(
            question,
            "Listing Lab shows its name and description to the server and to everyone on its public list. Put it on the list?"
        );
        assert!(matches!(
            command,
            Command::Moderate { channel, what: Moderate::List { description: Some(d) } }
                if channel == "Lab" && d == "For the choir"
        ));
        assert!(matches!(
            run("channel listed on", Some(&den)),
            Input::Confirm(
                Command::Moderate {
                    what: Moderate::List { description: None },
                    ..
                },
                _
            )
        ));
        assert!(matches!(
            run("channel listed off", Some(&den)),
            Input::Engine(Command::Moderate {
                what: Moderate::Unlist,
                ..
            })
        ));
        assert!(matches!(run("channel listed", Some(&den)), Input::Say(_)));
        // An admin's row says how many wait.
        let mut items = items();
        if let Item::Channel(c) = &mut items[1] {
            c.level = Some(hermod_proto::moderation::Level::Admin);
            c.asking = 2;
        }
        assert!(
            items[1]
                .label()
                .starts_with("Lab, private: channel, you are an Admin, 2 requests to join, "),
            "{}",
            items[1].label()
        );
    }

    #[test]
    fn channels_are_made_local_or_open_and_opened_later() {
        use crate::engine::NewChannel;
        // New channels are on their server only unless open is typed,
        // and private unless public is.
        assert!(matches!(
            run("channel create Yard", None),
            Input::Engine(Command::CreatePrivateChannel(n)) if n == "Yard"
        ));
        assert!(matches!(
            run("channel create open Yard", None),
            Input::Engine(Command::NewChannel(NewChannel { name, invite_only: true, open: true, .. }))
                if name == "Yard"
        ));
        for typed in [
            "channel create public open Yard",
            "channel create open PUBLIC Yard",
        ] {
            assert!(
                matches!(
                    run(typed, None),
                    Input::Engine(Command::NewChannel(NewChannel { name, invite_only: false, open: true, .. }))
                        if name == "Yard"
                ),
                "{typed}"
            );
        }
        // Public and private together: the second is the name's start.
        assert!(matches!(
            run("channel create public private Yard", None),
            Input::Engine(Command::CreateChannel(n)) if n == "private Yard"
        ));
        for typed in [
            "channel create private open Book club",
            "channel create OPEN Private Book club",
        ] {
            assert!(
                matches!(
                    run(typed, None),
                    Input::Engine(Command::NewChannel(NewChannel { name, invite_only: true, open: true, .. }))
                        if name == "Book club"
                ),
                "{typed}"
            );
        }
        // A word is taken once: the next is the name.
        assert!(matches!(
            run("channel create open open", None),
            Input::Say(e) if e.contains("the channel's name")
        ));
        assert!(matches!(
            run("channel create open open house", None),
            Input::Engine(Command::NewChannel(NewChannel { name, open: true, .. })) if name == "open house"
        ));
        assert!(matches!(
            run("channel create private", None),
            Input::Say(e) if e.contains("the channel's name")
        ));
        // The signs go to the engine as typed.
        assert!(matches!(
            run("channel create &Yard", None),
            Input::Engine(Command::CreatePrivateChannel(n)) if n == "&Yard"
        ));
        assert!(matches!(
            run("channel join #Yard", None),
            Input::Engine(Command::AddChannel(n)) if n == "#Yard"
        ));

        // Opening one asks first, with where it moves.
        let items = vec![
            Item::Channel(ChannelInfo {
                name: "General".into(),
                local: true,
                on: Some("example.org".into()),
                ..Default::default()
            }),
            Item::Channel(ChannelInfo {
                name: "Wide".into(),
                on: Some("example.org".into()),
                ..Default::default()
            }),
        ];
        let general = Target::Channel("General".into());
        let ask = |line: &str| {
            parse(
                line,
                &Context {
                    items: &items,
                    current: Some(&general),
                },
            )
        };
        for typed in ["channel open", "channel open general", "ch open in General"] {
            match ask(typed) {
                Input::Confirm(
                    Command::Moderate {
                        channel,
                        what: Moderate::OpenToServers,
                    },
                    question,
                ) => {
                    assert_eq!(channel, "General", "{typed}");
                    assert_eq!(
                        question,
                        "Opening General to other servers moves it to #General@example.org. Old links stop working."
                    );
                }
                other => panic!("{typed}: {other:?}"),
            }
        }
        // One that is open already is not asked about: the app says so.
        assert!(matches!(
            ask("channel open Wide"),
            Input::Engine(Command::Moderate { channel, what: Moderate::OpenToServers }) if channel == "Wide"
        ));
        assert!(matches!(ask("channel open nothing here"), Input::Say(_)));

        // Neither sign is said or shown in the list.
        assert!(
            items[0]
                .label()
                .starts_with("General, public, this server only: channel, ")
        );
        assert!(
            items[1]
                .label()
                .starts_with("Wide on example.org, public: channel, ")
        );
        let far = Item::Channel(ChannelInfo {
            name: "#Lobby@example.net".into(),
            on: Some("example.net".into()),
            ..Default::default()
        });
        assert!(
            far.label()
                .starts_with("Lobby on example.net, public: channel, "),
            "{}",
            far.label()
        );
    }

    /// A channel is connected and disconnected by name or as the one
    /// selected, its row says when it is disconnected, and members who
    /// disconnected a channel are named apart from those who can hear.
    #[test]
    fn channels_are_connected_and_disconnected() {
        let lobby = Target::Channel("Lobby".into());
        assert!(matches!(
            run("channel disconnect", Some(&lobby)),
            Input::Engine(Command::SetConnected(t, false)) if t == lobby
        ));
        assert!(matches!(
            run("ch connect Lobby", None),
            Input::Engine(Command::SetConnected(t, true)) if t == lobby
        ));
        assert!(matches!(run("channel disconnect", None), Input::Say(_)));
        let row = Item::Channel(ChannelInfo {
            name: "Lobby".into(),
            local: true,
            on: Some("example.org".into()),
            disconnected: true,
            can_hear: 3,
            online: 2,
            ..Default::default()
        });
        assert_eq!(
            row.label(),
            "Lobby, public, this server only: channel, disconnected"
        );
        assert_eq!(disconnected_line(&[]), None);
        assert_eq!(
            disconnected_line(&["Sam".into()]).as_deref(),
            Some("Sam disconnected this channel, and does not hear what is said in it now.")
        );
        assert_eq!(
            disconnected_line(&["Ana".into(), "Sam".into()]).as_deref(),
            Some(
                "These members disconnected this channel, and do not hear what is said in it now: Ana, Sam."
            )
        );
        let lines = audience_lines(&lobby, &[], 0, &[], (&["Sam".into()], &[]));
        assert!(lines.ends_with("in it now."), "{lines}");
    }

    /// The listening modes, the scan list and connecting every channel
    /// at once are typed as commands, and where the push-to-talk key
    /// talks puts a held channel first.
    #[test]
    fn listening_and_scanning_are_typed() {
        use crate::engine::{ListenAct, ListenMode, SwitchAnnounce, listening_lines};
        let lobby = Target::Channel("Lobby".into());
        let act = |line: &str, current: Option<&Target>| match run(line, current) {
            Input::Engine(Command::Listen(act)) => Some(act),
            _ => None,
        };
        assert_eq!(act("listen", None), Some(ListenAct::Show));
        assert_eq!(
            act("listen all", None),
            Some(ListenAct::Mode(ListenMode::All))
        );
        assert_eq!(
            act("listen one", None),
            Some(ListenAct::Mode(ListenMode::One))
        );
        assert_eq!(
            act("listen scan", None),
            Some(ListenAct::Mode(ListenMode::Scan))
        );
        assert_eq!(
            act("scan on", None),
            Some(ListenAct::Mode(ListenMode::Scan))
        );
        assert_eq!(
            act("scan off", None),
            Some(ListenAct::Mode(ListenMode::All))
        );
        assert_eq!(
            act("listen talkback on", None),
            Some(ListenAct::TalkBack(true))
        );
        assert_eq!(
            act("listen talkback off", None),
            Some(ListenAct::TalkBack(false))
        );
        assert_eq!(act("listen loudly", None), None);
        assert_eq!(act("scan", None), Some(ListenAct::Show));
        assert_eq!(
            act("scan add", Some(&lobby)),
            Some(ListenAct::ScanAdd("Lobby".into()))
        );
        assert_eq!(
            act("scan remove lobby", None),
            Some(ListenAct::ScanRemove("Lobby".into()))
        );
        assert_eq!(
            act("scan priority Lobby", None),
            Some(ListenAct::Priority(Some("Lobby".into())))
        );
        assert_eq!(
            act("scan priority off", None),
            Some(ListenAct::Priority(None))
        );
        assert_eq!(act("scan hold 12", None), Some(ListenAct::Hold(12)));
        assert_eq!(act("scan hold long", None), None);
        assert_eq!(
            act("scan announce sound", None),
            Some(ListenAct::Announce(SwitchAnnounce::Sound))
        );
        assert_eq!(
            act("scan announce off", None),
            Some(ListenAct::Announce(SwitchAnnounce::Off))
        );
        assert_eq!(act("scan announce loudly", None), None);
        // A contact is not scanned.
        assert!(matches!(run("scan add sam", None), Input::Say(_)));
        assert!(matches!(
            run("channel disconnect all", None),
            Input::Engine(Command::SetAllConnected(false))
        ));
        assert!(matches!(
            run("ch connect all", None),
            Input::Engine(Command::SetAllConnected(true))
        ));

        // A held channel comes first, then reply mode, then the choice.
        let den = Target::Channel("Den".into());
        let sam = Target::Contact("Sam@example.org".into());
        let mut talk = TalkState::default();
        assert_eq!(talk.key_target(Some(&lobby)), Some(lobby.clone()));
        talk.event(&Event::TalkTargets {
            mode: TalkMode::LastHeard,
            selected: Some(lobby.clone()),
            last_heard: Some(sam.clone()),
            held: None,
        });
        assert_eq!(talk.key_target(Some(&lobby)), Some(sam.clone()));
        talk.event(&Event::TalkTargets {
            mode: TalkMode::LastHeard,
            selected: Some(lobby.clone()),
            last_heard: Some(sam),
            held: Some(den.clone()),
        });
        assert_eq!(talk.key_target(Some(&lobby)), Some(den));
        assert!(talk.describe(true).ends_with("\nheld: Den"));

        assert_eq!(elsewhere_line(&[]), None);
        assert_eq!(
            elsewhere_line(&["Sam".into()]).as_deref(),
            Some(
                "Sam listens to another channel now. What is said here is kept for them as a missed voice message."
            )
        );
        let lines = listening_lines(
            ListenMode::Scan,
            &["Den".into(), "Lobby".into()],
            Some("Den"),
            1,
            true,
            SwitchAnnounce::Sound,
        );
        assert_eq!(
            lines,
            [
                "Scanning: the channels of the scan list are heard, one voice at a time.",
                "Scan list: Den, Lobby.",
                "Priority channel: Den.",
                "Hold time: 1 second.",
                "Talk back to the last channel heard: on.",
                "A change of channel plays a sound.",
            ]
        );
    }

    /// A channel is always said and shown with its kind, so that two of
    /// one name are not taken for each other, and with the nickname the
    /// account gave it first.
    #[test]
    fn a_channel_is_said_with_its_kind_its_maker_and_its_nickname() {
        use crate::engine::{channel_about, invitation_text};
        let channel = |name: &str| ChannelInfo {
            name: name.into(),
            on: Some("example.org".into()),
            ..Default::default()
        };
        let public_here = ChannelInfo {
            local: true,
            ..channel("test")
        };
        let private_here = ChannelInfo {
            local: true,
            private: true,
            maker: Some("kim@example.org".into()),
            maker_name: Some("Kim".into()),
            ..channel("test")
        };
        let private_open = ChannelInfo {
            private: true,
            maker: Some("sam@example.net".into()),
            maker_name: Some("Sam (example.net)".into()),
            on: Some("example.net".into()),
            ..channel("#test@example.net")
        };
        for (c, said) in [
            (&public_here, "test, public, this server only"),
            (&channel("test"), "test on example.org, public"),
            (
                &private_here,
                "test, private, made by Kim, this server only",
            ),
            (
                &private_open,
                "test on example.net, private, made by Sam (example.net)",
            ),
            // Its own, and one whose maker is not known yet.
            (
                &ChannelInfo {
                    maker_name: Some("you".into()),
                    ..private_here.clone()
                },
                "test, private, made by you, this server only",
            ),
            (
                &ChannelInfo {
                    maker: None,
                    maker_name: None,
                    ..private_here.clone()
                },
                "test, private, this server only",
            ),
            // The address, where the app has no name for the maker.
            (
                &ChannelInfo {
                    maker_name: None,
                    ..private_here.clone()
                },
                "test, private, made by kim@example.org, this server only",
            ),
            // A nickname comes first, with the rest after it.
            (
                &ChannelInfo {
                    nickname: Some("Friends".into()),
                    ..private_here.clone()
                },
                "Friends (test, private, made by Kim, this server only)",
            ),
            (
                &ChannelInfo {
                    nickname: Some("  ".into()),
                    ..public_here.clone()
                },
                "test, public, this server only",
            ),
        ] {
            assert_eq!(channel_spoken(c), said);
            // No sign is said or shown.
            assert!(!said.contains('#') && !said.contains('&'));
        }
        // The row starts with it.
        let friends = Item::Channel(ChannelInfo {
            nickname: Some("Friends".into()),
            ..private_here.clone()
        });
        assert!(
            friends
                .label()
                .starts_with("Friends (test, private, made by Kim, this server only): channel, "),
            "{}",
            friends.label()
        );

        // Two channels of one name are told apart, and each is found by
        // its nickname, in any letter case and by its start.
        let items = vec![
            friends,
            Item::Channel(private_open.clone()),
            Item::Channel(ChannelInfo {
                nickname: Some("Work".into()),
                ..channel("Lobby")
            }),
        ];
        let named = |typed: &str| find(typed, &items).map(|i| i.name().to_string());
        assert_eq!(named("friends"), Ok("test".into()));
        assert_eq!(named("FRI"), Ok("test".into()));
        assert_eq!(named("work"), Ok("Lobby".into()));
        assert_eq!(named("&test"), Ok("test".into()));
        assert_eq!(named("#test@example.net"), Ok("#test@example.net".into()));

        // The nickname command is for the selected channel.
        let test = Target::Channel("test".into());
        let typed = |line: &str| {
            parse(
                line,
                &Context {
                    items: &items,
                    current: Some(&test),
                },
            )
        };
        assert!(matches!(
            typed("channel nickname Old friends"),
            Input::Engine(Command::SetNickname { channel, nickname: Some(n) })
                if channel == "test" && n == "Old friends"
        ));
        assert!(matches!(
            typed("ch nick OFF"),
            Input::Engine(Command::SetNickname { channel, nickname: None }) if channel == "test"
        ));
        assert!(matches!(typed("channel nickname"), Input::Say(e) if e.contains("or off")));

        // What a channel is, before it is joined.
        assert_eq!(
            channel_about(false, Some("kim@example.org"), "example.org"),
            "One of example.org's public channels."
        );
        assert_eq!(
            channel_about(true, Some("kim@example.org"), "example.org"),
            "A private channel made by kim@example.org. It is not one of example.org's own channels."
        );
        assert_eq!(
            channel_about(true, None, "example.org"),
            "A private channel. It is not one of example.org's own channels."
        );
        let link = |text: &str| {
            crate::engine::link_question(&text.parse::<hermod_proto::ChannelLink>().unwrap())
        };
        assert_eq!(
            link("hermod://channel/example.org/test"),
            "Join test? One of example.org's public channels."
        );
        assert_eq!(
            link("hermod://local-channel/example.org/test"),
            "Join test? One of example.org's public channels."
        );
        let invitation = crate::engine::InvitationInfo {
            id: String::new(),
            from: "Kim".into(),
            address: "kim@example.org".into(),
            channel: "test".into(),
            private: true,
            contact: true,
            verified: false,
            maker: Some("ana@example.org".into()),
            on: "example.org".into(),
        };
        assert_eq!(
            invitation_text(&invitation),
            "Kim invites you to test. A private channel made by ana@example.org. It is not one of example.org's own channels."
        );
        assert_eq!(
            invitation_text(&crate::engine::InvitationInfo {
                private: false,
                contact: false,
                channel: "#test@example.net".into(),
                on: "example.net".into(),
                ..invitation
            }),
            "Invitation from kim@example.org, who is not a contact, to test on example.net. One of example.net's public channels."
        );
    }

    #[test]
    fn unknown_words_point_to_help() {
        assert!(matches!(run("frobnicate", None), Input::Say(e) if e.contains("help")));
    }
}

#[cfg(test)]
mod mail_tests {
    use super::*;
    use hermod_proto::email::{Event, Kind, Pending, Request, Status};

    #[test]
    fn cancellation_is_local_and_bound_to_the_last_notice() {
        let mut rows = Vec::new();
        let closure = Pending {
            kind: Kind::Closure,
            id: "first".into(),
            applies_at: Some(1200),
        };
        let text = mail_update(
            &Event::Notice {
                pending: closure.clone(),
            },
            &mut rows,
        );
        assert!(text.contains("stop deletion") && !text.contains("approve"));
        assert!(MailInput::Approve.answer(String::new(), &rows).is_err());
        let next = Pending {
            id: "second".into(),
            ..closure
        };
        mail_update(&Event::Notice { pending: next }, &mut rows);
        let stop = MailInput::StopClosure.answer(String::new(), &rows).unwrap();
        assert!(!crate::control::allowed(&stop));
        assert!(
            matches!(stop,Command::Email(Request::Stop{kind:Kind::Closure,id}) if id=="second")
        );
        mail_update(
            &Event::Status {
                status: Status::default(),
            },
            &mut rows,
        );
        assert!(MailInput::StopClosure.answer(String::new(), &rows).is_err());
        assert!(!crate::control::allowed(&Command::EmailAnswer("".into())));
    }
}
