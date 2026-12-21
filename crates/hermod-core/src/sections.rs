//! The sections of an app's sidebar: which conversations and requests go
//! in each, which are shown for an account, and how each entry reads.
//!
//! All of it is plain data in and out, so an app's widgets only show
//! what this says.

use std::collections::HashMap;

use hermod_proto::{ChannelInfo, ContactInfo, ServerRole, Target};

use crate::commands::{Item, channel_spoken};
use crate::engine::{ContactRequestInfo, InvitationInfo, invitation_text};

/// A section of the sidebar, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Section {
    Contacts,
    /// Invite-only channels, on this server or another.
    Private,
    /// Public channels that other servers can reach: `#General`.
    Public,
    /// Public channels of this server only: `&General`.
    Local,
    /// What waits for this account's answer.
    Requests,
    /// Reports to the server's admins: for its staff only.
    Reports,
}

impl Section {
    pub const ALL: [Section; 6] = [
        Section::Contacts,
        Section::Private,
        Section::Public,
        Section::Local,
        Section::Requests,
        Section::Reports,
    ];

    /// Its place among all six, which is also the digit of its key less
    /// one: Ctrl+1 is Contacts.
    pub const fn index(self) -> usize {
        self as usize
    }

    pub fn at(index: usize) -> Option<Section> {
        Section::ALL.get(index).copied()
    }

    pub fn title(self) -> &'static str {
        match self {
            Section::Contacts => "Contacts",
            Section::Private => "Private channels",
            Section::Public => "Public channels",
            Section::Local => "Local channels",
            Section::Requests => "Requests",
            Section::Reports => "Reports",
        }
    }

    /// Whether its rows are conversations, which can be talked to.
    pub fn holds_conversations(self) -> bool {
        !matches!(self, Section::Requests | Section::Reports)
    }

    /// The section a channel is listed in.
    pub fn of_channel(channel: &ChannelInfo) -> Section {
        if channel.private {
            Section::Private
        } else if channel.local {
            Section::Local
        } else {
            Section::Public
        }
    }

    /// The section a row of the conversation lists is in.
    pub fn of(item: &Item) -> Section {
        match item {
            Item::Contact(_) => Section::Contacts,
            Item::Channel(c) => Section::of_channel(c),
        }
    }

    /// What its list says while it has no rows.
    pub fn empty_words(self) -> &'static str {
        match self {
            Section::Contacts => "No contacts yet.",
            Section::Private => "No private channels yet.",
            Section::Public => "No public channels yet.",
            Section::Local => "No local channels yet.",
            Section::Requests => "No requests waiting.",
            Section::Reports => "No reports waiting.",
        }
    }
}

/// One thing that waits for this account's answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Someone added the account and waits to be added back.
    Contact(ContactRequestInfo),
    /// An invitation to a channel.
    Invitation(InvitationInfo),
    /// People who asked to join a channel this account helps run.
    Join { channel: ChannelInfo },
}

impl Request {
    pub fn label(&self) -> String {
        self.label_for("")
    }

    pub fn label_for(&self, account: &str) -> String {
        match self {
            Request::Contact(r) => format!("{}: wants to add you as a contact", r.who_for(account)),
            Request::Invitation(i) => invitation_text(i),
            Request::Join { channel } => {
                let spoken = channel_spoken(channel);
                match channel.asking {
                    1 => format!("{spoken}: 1 request to join"),
                    n => format!("{spoken}: {n} requests to join"),
                }
            }
        }
    }

    /// How many answers it waits for.
    pub fn count(&self) -> u32 {
        match self {
            Request::Join { channel } => channel.asking,
            _ => 1,
        }
    }
}

/// The rows of the Requests section: contact requests, then channel
/// invitations, then the channels where people ask to join. The last
/// are told only to a channel's admins and owners, so nobody else has
/// such rows.
pub fn requests(
    contact_requests: &[ContactRequestInfo],
    invitations: &[InvitationInfo],
    channels: &[ChannelInfo],
) -> Vec<Request> {
    let mut rows: Vec<Request> = contact_requests
        .iter()
        .cloned()
        .map(Request::Contact)
        .collect();
    rows.extend(invitations.iter().cloned().map(Request::Invitation));
    rows.extend(
        channels
            .iter()
            .filter(|c| c.asking > 0)
            .cloned()
            .map(|channel| Request::Join { channel }),
    );
    rows
}

/// The rows of each conversation section, in the order the lists came
/// in: indexed by [`Section::index`]. Requests and Reports stay empty.
pub fn split(channels: Vec<ChannelInfo>, contacts: Vec<ContactInfo>) -> [Vec<Item>; 6] {
    let mut rows: [Vec<Item>; 6] = Default::default();
    for channel in channels {
        rows[Section::of_channel(&channel).index()].push(Item::Channel(channel));
    }
    rows[Section::Contacts.index()] = contacts.into_iter().map(Item::Contact).collect();
    rows
}

/// What decides which sections are shown, and what each entry counts.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    /// How many rows each conversation section has.
    pub rows: [usize; 6],
    /// Unread messages and missed voice messages in each section.
    pub unread: [u32; 6],
    pub missed: [u32; 6],
    /// How many answers the Requests section waits for.
    pub requests: u32,
    /// The account's place on the server's staff.
    pub role: Option<ServerRole>,
    /// Reports that wait for the server's staff.
    pub reports: u32,
    /// The account is local to its server: it can be in no channel that
    /// other servers can reach.
    pub local_account: bool,
    /// The sections the person turned off on this device. Contacts
    /// cannot be: it is always shown.
    pub off: [bool; 6],
}

impl Shown {
    /// Counts the rows and what waits in them.
    pub fn count(
        rows: &[Vec<Item>; 6],
        unread: &HashMap<Target, u32>,
        missed: &HashMap<Target, u32>,
    ) -> Shown {
        let mut shown = Shown::default();
        for (i, items) in rows.iter().enumerate() {
            shown.rows[i] = items.len();
            for item in items {
                let target = item.target();
                shown.unread[i] += unread.get(&target).copied().unwrap_or(0);
                shown.missed[i] += missed.get(&target).copied().unwrap_or(0);
            }
        }
        shown
    }

    /// Whether a section is in the sidebar. Every one is, to start with,
    /// except what is always empty for the account: Reports for all but
    /// the server's staff, and Public channels for an account that is
    /// local to its server and has none left. The person can turn any
    /// but Contacts off ([`Shown::off`]).
    pub fn shows(&self, section: Section) -> bool {
        if section != Section::Contacts && self.off[section.index()] {
            return false;
        }
        match section {
            Section::Reports => self.role.is_some(),
            Section::Public => self.rows[section.index()] > 0 || !self.local_account,
            _ => true,
        }
    }

    /// What is said when a section's key is pressed while it is not
    /// shown: why, and how to show it when the person turned it off.
    pub fn hidden_words(&self, section: Section) -> String {
        if section != Section::Contacts && self.off[section.index()] {
            return format!(
                "{} is turned off. Turn it on in Conversations, Sections.",
                section.title()
            );
        }
        match section {
            Section::Reports => "Reports is for the server's staff.".into(),
            Section::Public => {
                "Public channels is not shown: your account is local to its server.".into()
            }
            _ => format!("{} is not shown.", section.title()),
        }
    }

    /// The sections of the sidebar, in order.
    pub fn sections(&self) -> Vec<Section> {
        Section::ALL
            .into_iter()
            .filter(|s| self.shows(*s))
            .collect()
    }

    /// How a section's entry reads: its name and what waits there, as in
    /// "Private channels, 3 unread" and "Requests, 2".
    pub fn label(&self, section: Section) -> String {
        let mut label = section.title().to_string();
        match section {
            Section::Requests if self.requests > 0 => {
                label.push_str(&format!(", {}", self.requests));
            }
            Section::Reports if self.reports > 0 => {
                label.push_str(&format!(", {}", self.reports));
            }
            Section::Requests | Section::Reports => {}
            _ => {
                let i = section.index();
                if self.unread[i] > 0 {
                    label.push_str(&format!(", {} unread", self.unread[i]));
                }
                if self.missed[i] > 0 {
                    label.push_str(&format!(", {} missed", self.missed[i]));
                }
            }
        }
        label
    }

    /// The section after `from`, or before it, among those shown, going
    /// round at the ends. From a section that is not shown it is the
    /// first one.
    pub fn step(&self, from: Section, forward: bool) -> Section {
        let sections = self.sections();
        let Some(at) = sections.iter().position(|s| *s == from) else {
            return sections.first().copied().unwrap_or(Section::Contacts);
        };
        let n = sections.len();
        sections[if forward { at + 1 } else { at + n - 1 } % n]
    }
}

/// The parts of the main window that F6 moves between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    /// The list of sections.
    Sidebar,
    /// The rows of the section shown.
    List,
    /// The selected conversation's history.
    Conversation,
}

impl Pane {
    /// The pane F6 goes to from this one; Shift+F6 goes the other way.
    pub fn step(self, forward: bool) -> Pane {
        match (self, forward) {
            (Pane::Sidebar, true) | (Pane::Conversation, false) => Pane::List,
            (Pane::List, true) | (Pane::Sidebar, false) => Pane::Conversation,
            (Pane::Conversation, true) | (Pane::List, false) => Pane::Sidebar,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Pane::Sidebar => "Sections",
            Pane::List => "List",
            Pane::Conversation => "History",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(name: &str, private: bool, local: bool) -> ChannelInfo {
        ChannelInfo {
            name: name.into(),
            private,
            local,
            ..ChannelInfo::default()
        }
    }

    fn contact(name: &str) -> ContactInfo {
        ContactInfo {
            name: name.into(),
            ..ContactInfo::default()
        }
    }

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(Item::name).collect()
    }

    /// An invite-only channel is private wherever it lives; a public one
    /// is local when it is on this server only, and public otherwise.
    #[test]
    fn each_conversation_has_one_section() {
        let rows = split(
            vec![
                channel("Den", true, false),
                channel("&Lobby", false, true),
                channel("#General@example.net", false, false),
                channel("Cellar", true, true),
                channel("#Town", false, false),
            ],
            vec![contact("Sam"), contact("echo")],
        );
        assert_eq!(names(&rows[Section::Contacts.index()]), ["Sam", "echo"]);
        assert_eq!(names(&rows[Section::Private.index()]), ["Den", "Cellar"]);
        assert_eq!(
            names(&rows[Section::Public.index()]),
            ["#General@example.net", "#Town"]
        );
        assert_eq!(names(&rows[Section::Local.index()]), ["&Lobby"]);
        assert!(rows[Section::Requests.index()].is_empty());
        assert!(rows[Section::Reports.index()].is_empty());
        // Every row is in the section it says it is in, and in no other.
        for (i, items) in rows.iter().enumerate() {
            for item in items {
                assert_eq!(Section::of(item).index(), i);
            }
        }
        for section in Section::ALL {
            assert_eq!(Section::at(section.index()), Some(section));
            assert_eq!(
                section.holds_conversations(),
                !matches!(section, Section::Requests | Section::Reports)
            );
        }
        assert_eq!(Section::at(6), None);
    }

    #[test]
    fn entries_read_their_name_and_a_count() {
        let rows = split(
            vec![
                channel("Den", true, false),
                channel("Cellar", true, false),
                channel("&Lobby", false, true),
            ],
            vec![contact("Sam")],
        );
        let unread = HashMap::from([
            (Target::Channel("Den".into()), 2),
            (Target::Channel("Cellar".into()), 1),
            (Target::Contact("Sam".into()), 4),
            // Not in any list: counted nowhere.
            (Target::Channel("Gone".into()), 9),
        ]);
        let missed = HashMap::from([
            (Target::Channel("Den".into()), 1),
            (Target::Channel("&Lobby".into()), 5),
        ]);
        let mut shown = Shown::count(&rows, &unread, &missed);
        assert_eq!(
            shown.label(Section::Private),
            "Private channels, 3 unread, 1 missed"
        );
        assert_eq!(shown.label(Section::Contacts), "Contacts, 4 unread");
        assert_eq!(shown.label(Section::Local), "Local channels, 5 missed");
        assert_eq!(shown.label(Section::Public), "Public channels");
        assert_eq!(shown.label(Section::Requests), "Requests");
        assert_eq!(shown.label(Section::Reports), "Reports");
        shown.requests = 2;
        shown.reports = 7;
        assert_eq!(shown.label(Section::Requests), "Requests, 2");
        assert_eq!(shown.label(Section::Reports), "Reports, 7");
    }

    /// Every section shows to start with, Local channels included, and
    /// the person can turn any but Contacts off.
    #[test]
    fn sections_show_until_turned_off() {
        let mut shown = Shown {
            role: Some(ServerRole::Moderator),
            ..Shown::default()
        };
        assert_eq!(shown.sections(), Section::ALL);
        shown.off[Section::Local.index()] = true;
        shown.off[Section::Contacts.index()] = true;
        assert!(!shown.shows(Section::Local));
        assert!(shown.shows(Section::Contacts));
        assert_eq!(
            shown.hidden_words(Section::Local),
            "Local channels is turned off. Turn it on in Conversations, Sections."
        );
        shown.off[Section::Reports.index()] = true;
        assert!(!shown.shows(Section::Reports));
    }

    #[test]
    fn sections_that_stay_empty_are_hidden() {
        let none = Shown::default();
        assert_eq!(
            none.sections(),
            [
                Section::Contacts,
                Section::Private,
                Section::Public,
                Section::Local,
                Section::Requests
            ]
        );
        assert!(!none.shows(Section::Reports));
        assert_eq!(
            none.hidden_words(Section::Reports),
            "Reports is for the server's staff."
        );

        // An account that is local to its server joins no public channel
        // that other servers can reach: the section goes once it is
        // empty, and stays while a channel is still listed in it.
        let local = Shown {
            local_account: true,
            ..Shown::default()
        };
        assert_eq!(
            local.sections(),
            [
                Section::Contacts,
                Section::Private,
                Section::Local,
                Section::Requests
            ]
        );
        let rows = split(vec![channel("Lobby", false, false)], vec![]);
        let mut left = Shown::count(&rows, &HashMap::new(), &HashMap::new());
        left.local_account = true;
        assert!(left.shows(Section::Public));

        // Reports is for the server's staff, whatever waits.
        for role in [ServerRole::Moderator, ServerRole::Admin, ServerRole::Owner] {
            let staff = Shown {
                role: Some(role),
                ..Shown::default()
            };
            assert!(staff.shows(Section::Reports));
            assert_eq!(staff.sections().last(), Some(&Section::Reports));
        }
        let waiting = Shown {
            reports: 3,
            ..Shown::default()
        };
        assert!(!waiting.shows(Section::Reports));
    }

    #[test]
    fn the_keys_go_round_the_sections_shown() {
        let mut shown = Shown::default();
        shown.off[Section::Local.index()] = true;
        assert_eq!(shown.step(Section::Contacts, true), Section::Private);
        // Local channels is turned off, so it is passed over.
        assert_eq!(shown.step(Section::Public, true), Section::Requests);
        assert_eq!(shown.step(Section::Requests, true), Section::Contacts);
        assert_eq!(shown.step(Section::Contacts, false), Section::Requests);
        assert_eq!(shown.step(Section::Requests, false), Section::Public);
        // From a section that went away, the first one.
        assert_eq!(shown.step(Section::Reports, true), Section::Contacts);
        assert_eq!(shown.step(Section::Local, false), Section::Contacts);

        assert_eq!(Pane::Sidebar.step(true), Pane::List);
        assert_eq!(Pane::List.step(true), Pane::Conversation);
        assert_eq!(Pane::Conversation.step(true), Pane::Sidebar);
        for pane in [Pane::Sidebar, Pane::List, Pane::Conversation] {
            assert_eq!(pane.step(true).step(false), pane);
        }
    }

    #[test]
    fn requests_hold_what_waits_for_an_answer() {
        let asked = ContactRequestInfo {
            name: "Kim".into(),
            address: "kim@example.net".into(),
            display_name: Some("Kim Ticket".into()),
            since: 1,
        };
        let invitation = InvitationInfo {
            id: "1".into(),
            channel: "Den".into(),
            from: "Sam".into(),
            address: "sam@example.org".into(),
            private: true,
            contact: true,
            verified: false,
            maker: None,
            on: String::new(),
        };
        let quiet = channel("Den", true, false);
        let one = ChannelInfo {
            asking: 1,
            ..channel("Cellar", true, false)
        };
        let three = ChannelInfo {
            asking: 3,
            ..channel("Attic", true, false)
        };
        let rows = requests(
            std::slice::from_ref(&asked),
            std::slice::from_ref(&invitation),
            &[quiet, one.clone(), three.clone()],
        );
        assert_eq!(
            rows,
            [
                Request::Contact(asked),
                Request::Invitation(invitation.clone()),
                Request::Join { channel: one },
                Request::Join { channel: three },
            ]
        );
        let labels: Vec<String> = rows.iter().map(Request::label).collect();
        assert_eq!(
            labels,
            [
                "Kim Ticket (kim@example.net): wants to add you as a contact".to_string(),
                invitation_text(&invitation),
                "Cellar, private: 1 request to join".to_string(),
                "Attic, private: 3 requests to join".to_string(),
            ]
        );
        // The entry counts every answer that waits.
        assert_eq!(rows.iter().map(Request::count).sum::<u32>(), 6);
        assert!(requests(&[], &[], &[channel("Den", true, false)]).is_empty());
    }
}
