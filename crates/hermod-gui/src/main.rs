//! Hermod desktop client.
//!
//! Built with wxWidgets (through wxDragon), so every control is the
//! platform's own: Win32 on Windows, GTK on Linux, Cocoa on macOS. Screen
//! readers know these controls already. Events are also spoken through the
//! screen reader when one is running.

// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::sync::mpsc;
use std::time::Instant;

use hermod_core::commands::{self, Item};
use hermod_core::control;
use hermod_core::engine::{
    self, Command, ContactRequestInfo, Event, Handle, InvitationInfo, InvitesFrom, LeaveInfo,
    LeaveKind, Login, LoginLink, Moderate, Secret, describe_status,
};
use hermod_core::history::{HistoryItem, ItemKind, Placed};
use hermod_core::links;
use hermod_core::logs;
use hermod_core::sections::{self, Pane, Request, Section, Shown};
use hermod_core::sounds;
mod account;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod autostart;
mod compose;
mod editing;
mod global_key;
mod invite_links;
mod keys;
mod listening;
#[cfg(target_os = "macos")]
mod mac;
mod new_channel;
mod newcomers;
mod notifications;
#[cfg(target_os = "linux")]
mod portal_key;
mod public_list;
mod scripting;
mod server_settings;
mod settings;
mod speech;
mod staff;
mod talk_key;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod tray;

use hermod_proto::moderation::{Level, NewcomerHistory, QualityRange, VoiceQuality};
use hermod_proto::{
    AccountInfo, AdminRequest, Availability, BlockTarget, ChannelInfo, ClientMessage, ContactInfo,
    PendingBot, PendingSignup, Retention, ServerRole, Status, Target, is_echo,
};
use scripting::ControlChange;
use speech::Speech;
use wxdragon::ipc::{IPCClient, IPCConnection, IPCFormat, IPCServer};
use wxdragon::prelude::*;
use wxdragon::widgets::SimpleBook;

const ID_TALK: i32 = 1001;
const ID_ECHO: i32 = 1002;
const ID_NEW_CHANNEL: i32 = 1003;
const ID_ADD_CHANNEL: i32 = 1004;
const ID_ADD_CONTACT: i32 = 1005;
const ID_REMOVE: i32 = 1006;
const ID_WHO: i32 = 1007;
const ID_LOG_OUT: i32 = 1008;
// Quit, Settings and About have wxWidgets' standard ids on macOS, which
// put them in the Hermod menu with Command+Q and Command+comma.
#[cfg(not(target_os = "macos"))]
const ID_QUIT: i32 = 1009;
#[cfg(target_os = "macos")]
const ID_QUIT: i32 = 5006; // wxID_EXIT
const ID_REPEAT: i32 = 1399;
const ID_SPEAK: i32 = 1010;
const ID_KEYS: i32 = 1011;
const ID_CLEAR: i32 = 1012;
const ID_ACCOUNT_PAGE: i32 = 1013;
const ID_AVAILABLE: i32 = 1014;
const ID_AWAY: i32 = 1015;
const ID_BUSY: i32 = 1016;
const ID_STATUS_MESSAGE: i32 = 1017;
const ID_ADMIN_SIGNUPS: i32 = 1018;
const ID_ADMIN_SETTINGS: i32 = 1019;
const ID_ADMIN_ACCOUNTS: i32 = 1020;
const ID_ADMIN_PAGE: i32 = 1021;
const ID_VERIFY: i32 = 1022;
const ID_LINK_DEVICE: i32 = 1023;
const ID_START_OVER: i32 = 1024;
const ID_CHANGE_KEYS: i32 = 1029;
const ID_RECOVERY: i32 = 1030;
const ID_SOLO: i32 = 1031;
const ID_CH_INFO: i32 = 1032;
const ID_CH_LIMIT: i32 = 1033;
const ID_CH_KICK: i32 = 1034;
const ID_CH_BAN: i32 = 1035;
const ID_CH_UNBAN: i32 = 1036;
const ID_TALK_KEY: i32 = 1040;
const ID_MESSAGE: i32 = 1042;
const ID_NUDGE: i32 = 1043;
const ID_PLAY_MISSED: i32 = 1044;
const ID_PLAY_AGAIN: i32 = 1045;
const ID_STOP_PLAYING: i32 = 1046;
const ID_READ_UNREAD: i32 = 1047;
/// Opens Account, History on the server: Keep on the server for.
const ID_ACCOUNT_KEEP: i32 = 1048;
/// Opens Account at Listening: Play missed voice messages lives there.
const ID_ACCOUNT_LISTENING: i32 = 1157;
/// Sort and show: the menu of how the lists are sorted and what they show.
const ID_SORT_SHOW: i32 = 1158;
/// Sort and show's orders, one for each of [`hermod_proto::SortOrder::ALL`].
const ID_SORT_ORDER: i32 = 1160;
const ID_SHOW_ALL: i32 = 1165;
const ID_SHOW_ONLINE: i32 = 1166;
const ID_SORT_HERE_ONLY: i32 = 1167;
/// Opens Settings at Output, where this computer's voice downloads are.
const ID_SETTINGS_OUTPUT: i32 = 1168;
const ID_SHOW_UNREAD: i32 = 1169;
const ID_UNREAD_FIRST: i32 = 1170;
/// Ctrl+U: Show unread only in the section shown, or everyone again.
const ID_TOGGLE_UNREAD: i32 = 1171;
const ID_CLEAR_HISTORY: i32 = 1049;
const ID_CLEAR_ALL_HISTORY: i32 = 1050;
const ID_CH_KEEP: i32 = 1052;
const ID_CH_WELCOME: i32 = 1053;
const ID_ADMIN_ANNOUNCE: i32 = 1054;
const ID_ADMIN_MOTD: i32 = 1055;
const ID_H_PLAY: i32 = 1056;
const ID_H_REPLY: i32 = 1057;
const ID_H_COPY: i32 = 1058;
const ID_H_HEARD: i32 = 1059;
const ID_H_DELETE: i32 = 1060;
const ID_H_DELETE_ALL: i32 = 1061;
const ID_CH_INVITE: i32 = 1062;
const ID_CH_LINK: i32 = 1063;
const ID_INVITATIONS: i32 = 1066;
const ID_CHANGE_PASSWORD: i32 = 1069;
const ID_SERVER_INVITE: i32 = 1071;
const ID_PASTE_LINK: i32 = 1072;
const ID_LOG_FOLDER: i32 = 1028;
const ID_ACCOUNT: i32 = 1074;
#[cfg(not(target_os = "macos"))]
const ID_SETTINGS: i32 = 1075;
#[cfg(target_os = "macos")]
const ID_SETTINGS: i32 = 5022; // wxID_PREFERENCES
const ID_INVISIBLE: i32 = 1076;
const ID_WHO_HEARS: i32 = 1077;
const ID_CONVERSATION_SWITCHES: i32 = 1078;
const ID_MUTE: i32 = 1079;
const ID_H_ORIGINAL: i32 = 1080;
const ID_MOTD: i32 = 1081;
const ID_REPORT: i32 = 1082;
#[cfg(not(target_os = "macos"))]
const ID_ABOUT: i32 = 1083;
#[cfg(target_os = "macos")]
const ID_ABOUT: i32 = 5014; // wxID_ABOUT
const ID_ABOUT_SERVER: i32 = 1180;
const ID_GLOBAL_KEY: i32 = 1084;
const ID_REPLY: i32 = 1086;
const ID_REPLY_MODE: i32 = 1087;
const ID_ADMIN_RESTART: i32 = 1088;
const ID_DEAFEN: i32 = 1089;
const ID_MUTE_VOICE: i32 = 1090;
const ID_PIN: i32 = 1091;
const ID_ADMIN_BOTS: i32 = 1092;
const ID_H_REACT: i32 = 1093;
const ID_AWAY_WHEN_IDLE: i32 = 1094;
const ID_ADMIN_ADMINS: i32 = 1096;
const ID_PHONE_LOGIN: i32 = 1097;
const ID_CH_QUALITY: i32 = 1098;
const ID_VOX: i32 = 1099;
const ID_CH_SETTINGS: i32 = 1100;
const ID_CH_CLOSE: i32 = 1101;
const ID_REPORT_PERSON: i32 = 1102;
const ID_H_REPORT: i32 = 1103;
const ID_ADMIN_REPORTS: i32 = 1104;
const ID_ADMIN_CHANNELS: i32 = 1105;
const ID_ADMIN_BLOCKED: i32 = 1106;
const ID_BLOCKED: i32 = 1107;
const ID_CH_ALLOW_SERVER: i32 = 1108;
const ID_CH_REMOVE_SERVER: i32 = 1109;
const ID_CH_ANY_SERVER: i32 = 1110;
const ID_REPORT_CHANNEL: i32 = 1111;
const ID_SENT_REPORTS: i32 = 1112;
const ID_CH_REPORTS: i32 = 1113;
const ID_CH_TAKE_REPORTS: i32 = 1114;
const ID_REPORT_DRAFTS: i32 = 1115;
const ID_CH_LINKS: i32 = 1116;
const ID_CH_MEMBER_INVITES: i32 = 1117;
const ID_PUBLIC_CHANNELS: i32 = 1118;
const ID_CH_JOIN_REQUESTS: i32 = 1119;
const ID_CH_LIST: i32 = 1120;
const ID_CH_UNLIST: i32 = 1121;
const ID_CH_ASK_TO_JOIN: i32 = 1122;
const ID_CH_OPEN_SERVERS: i32 = 1123;
const ID_CH_NICKNAME: i32 = 1124;
const ID_CH_CONNECT: i32 = 1125;
const ID_LISTEN_ALL: i32 = 1126;
const ID_LISTEN_ONE: i32 = 1127;
const ID_LISTEN_SCAN: i32 = 1128;
const ID_TALK_BACK: i32 = 1129;
const ID_SCAN_LIST: i32 = 1130;
const ID_CONNECT_ALL: i32 = 1131;
const ID_DISCONNECT_ALL: i32 = 1132;
/// Go to a section: this and the five after it, in the sections' order.
const ID_SECTION: i32 = 1133;
/// Conversations, Sections: whether each section shows, by its index;
/// Contacts (index 0) always does and has none.
const ID_SECTION_ON: i32 = 1181;
/// The keys a section's choice is kept under on this computer.
const SECTION_OFF_KEYS: [&str; 6] = [
    "section_off_contacts",
    "section_off_private",
    "section_off_public",
    "section_off_local",
    "section_off_requests",
    "section_off_reports",
];
const ID_SECTION_NEXT: i32 = 1139;
const ID_SECTION_PREVIOUS: i32 = 1140;
const ID_PANE_NEXT: i32 = 1141;
const ID_PANE_PREVIOUS: i32 = 1142;
const ID_REQUEST_ANSWER: i32 = 1143;
const ID_CONTACT_LINK: i32 = 1144;
const ID_CONTACT_LINKS: i32 = 1145;
const ID_CH_LISTENER: i32 = 1146;
const ID_CH_UNLISTENER: i32 = 1147;
const ID_CH_KEEP_GUEST: i32 = 1148;
const ID_ADMIN_PAIR: i32 = 1149;
const ID_CH_KICK_KEY: i32 = 1150;
const ID_CH_NEWCOMERS: i32 = 1151;
const ID_NEW_PRIVATE: i32 = 1152;
const ID_NEW_PUBLIC: i32 = 1153;
const ID_NEW_LOCAL: i32 = 1154;
const ID_SEND_MESSAGE: i32 = 1155;
const ID_MESSAGE_EMOJI: i32 = 1156;
// Numbered past Sort and show's, which came from another branch.
const ID_MARK_ALL: i32 = 1172;
const ID_MARK_READ: i32 = 1173;
const ID_MARK_UNREAD: i32 = 1174;
const ID_UNDO_MARK: i32 = 1175;
const ID_H_UNREAD: i32 = 1176;
const ID_REVIEW_DELETION: i32 = 1177;
const ID_ADMIN_EMAIL: i32 = 1179;

/// How often the computer is asked how long it has been idle.
const IDLE_CHECK_MS: i32 = 15_000;

/// The reactions offered first, with what each means.
const REACTIONS: [(&str, &str); 8] = [
    ("👍", "thumbs up"),
    ("❤️", "heart"),
    ("😂", "laughing"),
    ("😮", "surprised"),
    ("😢", "sad"),
    ("🙏", "thank you"),
    ("👎", "thumbs down"),
    ("✅", "done"),
];

/// The space between controls, in device-independent pixels.
const GAP: i32 = 8;

/// The width of the login form's fields, in device-independent pixels.
const LOGIN_WIDTH: i32 = 380;

/// wxWidgets' default status bar style (`wxSTB_DEFAULT_STYLE`): a size
/// grip, tooltips for cut-off text, and an ellipsis where it is cut.
const STATUS_BAR_STYLE: i64 = 0x0001_0130;

/// Topic for messages from a second copy of the app, such as a login link
/// opened while this one runs.
const IPC_TOPIC: &str = "hermod";
const IPC_SHOW: &str = "show";
/// Asks the running copy to close, as File, Quit does: `hermod --quit`,
/// which the installer runs before it replaces the program.
const IPC_QUIT: &str = "quit";
const QUIT_ARGUMENT: &str = "--quit";

/// The keys help, after the line about the push-to-talk key.
const KEYS_HELP: &str = "Ctrl+T starts talking, and Ctrl+T again stops, from anywhere in the window. Ctrl+R talks to whoever talked last. Ctrl+Shift+O hears only the selected contact (solo), and again hears everyone.\n\
Ctrl+E selects Echo, the test contact that plays back what you say.\n\
Each section has its own menu, after Conversations, with its own keys. Ctrl+N makes something new in the section shown: on Contacts it adds a contact, and on Private channels it creates a private channel; on Public channels and Local channels it creates one of those, if the server lets you. Ctrl+F on Public channels and Local channels finds channels to join, and Ctrl+B on Requests lists the people and servers you blocked. Ctrl+Shift+N creates a channel of any kind you may, from anywhere. Ctrl+Shift+A joins an existing channel. Ctrl+K adds a contact. Ctrl+Shift+I invites a contact to the selected channel. Ctrl+Shift+J shows contact requests and invites waiting.\n\
Ctrl+D leaves the selected channel or removes the selected contact. Ctrl+I gives the selected channel's information. Ctrl+W announces who is online in the selected channel. Ctrl+Shift+W lists who can hear the selected conversation, from its encryption, and whether each is verified. Ctrl+Shift+U mutes or unmutes its notifications (messages and nudges); Ctrl+Shift+E marks everything waiting, in every conversation, as read and heard on all your devices, and Ctrl+Shift+Z undoes that within 10 seconds; Conversations, Mute voice mutes its voice. Ctrl+Shift+T pins it to the top of the list. Ctrl+Shift+G opens its Conversation settings: its pin, notifications, voice, volume and history, for your account and on this computer. Ctrl+J opens Sort and show: how the lists are sorted, on every device or this one, unread first, and whether the section shown shows everyone, only those with anything unread or missed, or only who is online. Ctrl+U shows unread only in the section shown, and again shows everyone. Ctrl+Shift+D deafens you: you hear no one until you press it again. Ctrl+Shift+H turns voice activity on or off: talking starts when you speak and stops when you go quiet. The Applications key or Shift+F10 on the conversation list opens its menu. Your conversations are in the sections of the sidebar: Contacts, Private channels, Public channels and Local channels. Requests holds what waits for your answer, and Reports is for the server's staff. Ctrl+1 to Ctrl+6 go to a section. Ctrl+Tab and Ctrl+Shift+Tab go to the next and the previous section. F6 and Shift+F6 move between the sections, the list of the section shown and the history. In the sections, the arrow keys choose a section and the focus stays there; Enter or Tab goes into its list. Each section keeps its own selected row, and the selected row of the conversation section shown last is the one you talk to.\n\
Ctrl+Shift+V shows the safety words to compare with the selected contact, to verify them.\n\
The message field is under the history, while a conversation is selected: type and press Enter to send. Ctrl+M goes to it. Replying to a message in the history puts its reply in the field; Escape there makes it a message again. Ctrl+G nudges the selected contact, or the selected channel for its staff.\n\
Ctrl+P plays the missed voice messages of the selected conversation; Ctrl+Shift+P plays the last one again; Ctrl+Shift+X stops playing. Ctrl+Shift+R reads the newest unread message.\n\
The history list beside the conversations shows what this computer saved of the selected one. Enter plays a voice message or replies to a message, Escape stops playing, and the Applications key or Shift+F10 opens its menu. A reply says which message it answers, and reads as \"replying to\" with the start of that message; Ctrl+O on a reply goes to the message it answers. With a mouse, double-click an item for what Enter does, and right-click a list for its menu.\n\
Ctrl+Shift+L links a new device to your account, with the code it shows.\n\
Ctrl+Shift+K opens the Hermod link on the clipboard: a channel link joins the channel, a login link logs in after asking, and an invite link is for creating a new account.\n\
Ctrl+Shift+1, Ctrl+Shift+2, Ctrl+Shift+3 and Ctrl+Shift+4 set your status to Available, Away, Busy or Invisible. Ctrl+Shift+M sets a status message.\n\
Ctrl+comma opens Settings, for this computer. File, Account holds your display name, status and security.\n\
Ctrl+Shift+S turns spoken announcements on or off. Ctrl+L logs out. Ctrl+Q quits.\n\
Talking stops by itself when the window loses focus, such as when you switch to another window or a dialog opens.\n\
The activity log below the buttons holds everything that was announced.";

type Job = Box<dyn FnOnce(&mut App)>;

thread_local! {
    /// Handles queued engine events and links on the UI thread.
    static PUMP: RefCell<Option<Box<dyn FnMut()>>> = RefCell::new(None);
    /// The app, for work put off until it is no longer borrowed.
    static APP: RefCell<Weak<RefCell<App>>> = const { RefCell::new(Weak::new()) };
    /// That work, in order.
    static LATER: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    /// Dialogs the pump has to show, in order, one at a time.
    static DIALOGS: RefCell<VecDeque<Box<dyn FnOnce()>>> = const { RefCell::new(VecDeque::new()) };
    /// One of them is up.
    static SHOWING: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` with the app now, or, if the app is borrowed (an event handler
/// called from inside another, such as losing focus when the app moves
/// it), as soon as it is free.
fn with_app(app: &Shared, f: impl FnOnce(&mut App) + 'static) {
    match app.try_borrow_mut() {
        Ok(mut a) => f(&mut a),
        Err(_) => later(f),
    }
}

/// Runs `f` with the app once it is no longer borrowed. `f` gets the app
/// borrowed: work that borrows it itself, such as [`action`] or a menu,
/// goes through [`account::soon`] instead.
fn later(f: impl FnOnce(&mut App) + 'static) {
    LATER.with(|l| l.borrow_mut().push(Box::new(f)));
    wxdragon::app::call_after(Box::new(run_later));
    wxdragon::app::wake_up_idle();
}

fn run_later() {
    let Some(app) = APP.with(|a| a.borrow().upgrade()) else {
        return;
    };
    let jobs = LATER.with(|l| std::mem::take(&mut *l.borrow_mut()));
    if jobs.is_empty() {
        return;
    }
    match app.try_borrow_mut() {
        Ok(mut a) => {
            for job in jobs {
                job(&mut a);
            }
        }
        Err(_) => {
            // Still busy: try again, ahead of anything queued meanwhile.
            LATER.with(|l| {
                let mut l = l.borrow_mut();
                let newer = std::mem::replace(&mut *l, jobs);
                l.extend(newer);
            });
            wxdragon::app::call_after(Box::new(run_later));
            wxdragon::app::wake_up_idle();
        }
    }
}

/// The text another copy of the app sent. Windows passes it as UTF-16
/// (wxIPC_UNICODETEXT), other systems as UTF-8; it may end in NULs.
fn ipc_text(data: &[u8], format: IPCFormat) -> String {
    let text = if format == IPCFormat::UnicodeText {
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(data).into_owned()
    };
    text.split('\0')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Runs the pump; queued from other threads with `call_after`.
///
/// The pump opens no dialog itself: it leaves them to [`show_soon`], so
/// engine events keep being handled while one is up (a modal dialog runs
/// its own event loop, which runs what `call_after` queued).
fn pump() {
    PUMP.with(|p| {
        if let Ok(mut p) = p.try_borrow_mut()
            && let Some(f) = p.as_mut()
        {
            f();
        }
    });
}

/// Shows a dialog once the pump is done, after any shown before it.
fn show_soon(dialog: impl FnOnce() + 'static) {
    DIALOGS.with(|d| d.borrow_mut().push_back(Box::new(dialog)));
    wxdragon::app::call_after(Box::new(show_dialogs));
    wxdragon::app::wake_up_idle();
}

/// Shows the dialogs waiting, one at a time. Called again while one is
/// up (from its event loop), it does nothing: the one running goes on to
/// the next once that dialog closes.
fn show_dialogs() {
    if SHOWING.replace(true) {
        return;
    }
    while let Some(dialog) = DIALOGS.with(|d| d.borrow_mut().pop_front()) {
        dialog();
    }
    SHOWING.set(false);
}

fn wake_pump() {
    wxdragon::app::call_after(Box::new(pump));
    wxdragon::app::wake_up_idle();
}

/// Where the window goes instead of closing or minimising.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TraySettings {
    /// Closing the window (Alt+F4) hides it there; File, Quit quits.
    pub close: bool,
    /// Minimising hides it there.
    pub minimize: bool,
    /// Starting with a saved login starts there.
    pub start: bool,
    /// On macOS: the menu bar item shows. (Closing the window there
    /// always keeps Hermod running, and it goes to the Dock.)
    pub menu_bar: bool,
}

/// The conversation tabs, in order.
/// The Contacts section's place among the lists, and the Requests
/// section's.
const CONTACTS: usize = Section::Contacts.index();
const REQUESTS: usize = Section::Requests.index();

/// What the server's staff see of it, as far as their role lets them.
#[derive(Default)]
struct AdminView {
    pending: Vec<PendingSignup>,
    accounts: Vec<AccountInfo>,
    bots: Vec<PendingBot>,
    /// The server's settings, once they have come.
    settings: Option<hermod_proto::ServerSettings>,
    /// Reports waiting for a moderator, oldest first.
    reports: Vec<hermod_proto::CaseSummary>,
    /// This computer's number for each of them, which stays its own
    /// while the app runs.
    report_numbers: Vec<u32>,
    /// Reports waiting that the server did not send: they did not fit.
    more_reports: u32,
    /// Public channel names nobody may make.
    blocked_names: Vec<String>,
}

#[derive(Clone)]
struct Widgets {
    frame: Frame,
    book: SimpleBook,
    server: TextCtrl,
    native_fields: Panel,
    username: TextCtrl,
    password: TextCtrl,
    remember: CheckBox,
    login_button: Button,
    login_status: StaticText,
    /// The login page, laid out again when its status line changes.
    login_page: Panel,
    /// The sidebar: a row for each section shown, with what waits there.
    sidebar: ListBox,
    /// Holds the sections' pages. A plain panel and not a book control:
    /// a book gives the focus to each page it shows, which threw the
    /// screen reader out of the sidebar on every arrow key.
    pages: Panel,
    /// A page for each section, all six, one shown at a time, by
    /// [`Section::index`].
    section_pages: [Panel; 6],
    /// Each section's list label; a conversation section's names the
    /// talk key.
    list_labels: [StaticText; 6],
    /// Each section's list, by [`Section::index`].
    lists: [ListBox; 6],
    /// What this computer kept of the selected conversation.
    history: ListBox,
    talk_button: Button,
    activity: TextCtrl,
    /// What is written to the selected conversation, under its history:
    /// Enter sends it.
    message: TextCtrl,
    message_label: StaticText,
    /// The buttons that act on the selected conversation, shown only
    /// while one is selected, as the message field is.
    conversation_buttons: Vec<Button>,
    /// The page the conversation controls are on, laid out again when
    /// they show or hide.
    main_page: Panel,
    /// The New channel buttons of the Public and Local sections, shown
    /// only to those the server lets make such channels.
    new_buttons: Vec<(Section, Button)>,
    /// Each conversation section's Sort and show button, named with its
    /// state.
    sort_buttons: Vec<(Section, Button)>,
}

/// How many channels of each kind the account created on its server
/// and still has, and how many it can have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelLimits {
    pub(crate) public: hermod_proto::ChannelPool,
    pub(crate) private: hermod_proto::ChannelPool,
}

struct App {
    /// Each section page's own buttons, by [`Section::index`]: kept
    /// here, as `Widgets` is `Copy`.
    page_buttons: [Vec<Button>; 6],
    w: Widgets,
    config: Config,
    speech: Speech,
    engine: Option<Handle>,
    /// Counts sessions: events carry the number of the one they are from.
    session: u64,
    events_tx: mpsc::Sender<(u64, Event)>,
    /// The rows of each conversation section, by [`Section::index`].
    /// Requests and Reports have none here.
    items: [Vec<Item>; 6],
    /// Each section's conversations before Sort and show's filter.
    all_items: [Vec<Item>; 6],
    /// What each section shows, on this computer until Hermod starts
    /// again: a view, not a setting.
    show: [Show; 6],
    /// Unread first, as it counts here.
    unread_first: bool,
    /// The rows of the Requests section.
    requests: Vec<Request>,
    /// The sections in the sidebar, in order.
    sections: Vec<Section>,
    /// The section shown.
    section: Section,
    /// The conversation section shown last: its selected row is the
    /// selected conversation, also while Requests or Reports is shown.
    conversations: Section,
    /// The sections turned off on this computer, by index.
    sections_off: [bool; 6],
    /// The home server's current talk limit in seconds. It is 0
    /// before one did. A new channel offers nothing longer.
    server_talk: u32,
    voice_input: Option<engine::VoiceInput>,
    voice_preview: Option<settings::VoicePreview>,
    /// Whether the account is local to its server, whether the server's
    /// admins set that, and the server's domain, as the engine last said.
    local_account: (bool, bool),
    local_domain: String,
    /// Missed voice messages from contacts play by themselves when the
    /// app connects again, as the engine last said.
    play_missed: bool,
    /// Read receipts in contact conversations, as the engine last said.
    read_receipts: bool,
    /// Keep on the server for, and the most the server keeps, as the server
    /// last said.
    keep: (Retention, Retention),
    /// Each conversation's Keep on the server for, as the engine last
    /// said, for its settings to show.
    retention: std::collections::HashMap<Target, Retention>,
    /// In a talk turn, as far as the UI knows: set at once on a press,
    /// before the engine answers.
    talking: bool,
    /// In a talk turn, as the engine last said.
    engine_talking: bool,
    /// The engine's turn was started by a script through the control
    /// socket.
    talk_scripted: bool,
    /// Who the turn talks to, for the status bar.
    talk_to: Option<String>,
    /// Solo mode is on.
    solo: bool,
    /// The talk key is down.
    key_held: bool,
    /// The key held to talk (a wxWidgets key code).
    talk_key: i32,
    /// Hold to talk, or press to start and stop.
    talk_mode: talk_key::Mode,
    /// The talk key's taps and lock.
    latch: talk_key::Latch,
    /// Ends a quick tap's turn if no second tap locks it.
    tap_timer: Timer<Frame>,
    /// Asks every so often whether the computer is idle.
    idle_timer: Timer<Frame>,
    /// What the engine was last told: idle long enough to show as away.
    idle: bool,
    /// Our address while logged in.
    address: String,
    /// The WebSocket we are connected to, for the account web page.
    server_url: String,
    /// Whether the server has its web pages (account and admin pages).
    web: bool,
    /// This device is not linked to the account yet: starting over with
    /// new keys is offered only then, as the engine takes it only then.
    unlinked: bool,
    admin: Option<AdminView>,
    /// The server's name as its owners set it, if they did.
    server_name: Option<String>,
    /// This account's place on the server's staff: the Admin menu offers
    /// what it may do.
    role: Option<ServerRole>,
    /// A login link for a phone was asked for from the File menu.
    phone_login_asked: bool,
    /// This account's level on the selected channel's staff: the Channel
    /// menu offers Channel settings.
    channel_level: Option<Level>,
    /// The staff tools' dialogs, while open.
    channel_view: Option<staff::ChannelView>,
    welcome_request: Option<(String, bool)>,
    reports_view: Option<staff::ReportView>,
    channels_view: Option<staff::ToolView>,
    blocked_view: Option<staff::ToolView>,
    /// Reports already told of, by id.
    reports_seen: std::collections::HashSet<String>,
    /// A report filled in here, while the engine makes it for reading:
    /// the review opens when it comes, and Back brings this back.
    report_draft: Option<staff::ReportDraft>,
    /// The reports that were not sent, which this computer keeps, as
    /// the engine last gave them, and the Report drafts dialog's list
    /// while it is open.
    report_drafts: Vec<hermod_core::engine::ReportDraftShown>,
    drafts_view: Option<staff::ToolView>,
    /// A draft chosen in the Report drafts dialog, while the engine
    /// makes its report for reading.
    draft_review: Option<hermod_core::engine::ReportRequest>,
    /// The Reports you sent dialog's list, while it is open, and the
    /// reports it shows.
    sent_view: Option<staff::ToolView>,
    sent_reports: Vec<hermod_proto::SentReport>,
    /// The Reports about a channel dialog's list, while it is open,
    /// the channel it is for and the reports it shows.
    channel_reports_view: Option<(String, staff::ToolView)>,
    channel_reports: Vec<hermod_core::engine::ChannelReportShown>,
    /// Sign-up and bot requests already told of, by name.
    requests_seen: std::collections::HashSet<String>,
    /// The server's channels, as staff last listed them.
    server_channels: Vec<hermod_proto::ServerChannel>,
    /// Invitations to channels waiting for an answer.
    invitations: Vec<InvitationInfo>,
    /// No voices play on this computer.
    deafened: bool,
    /// How the lists are ordered: the account's, and this computer's own.
    sort: hermod_proto::SortOrder,
    sort_here: Option<hermod_proto::SortOrder>,
    /// People who added us, waiting for an answer.
    contact_requests: Vec<ContactRequestInfo>,
    /// Invitations from verified contacts join at once.
    auto_join: bool,
    /// Whose contact requests and channel invites reach the account.
    invites_from: InvitesFrom,
    /// The people, by address, and the servers the account blocks.
    blocked: (Vec<String>, Vec<String>),
    status: Status,
    /// The login kept on this computer: device tokens handed over at
    /// login, saved once the address is known, and the saved login this
    /// session started with.
    tokens: links::Tokens,
    /// The connection is down and the engine is getting it back: talking
    /// is refused meanwhile, and the title and status bar say so.
    reconnecting: bool,
    /// Verified contacts whose keys changed, until accepted.
    keys_changed: Vec<String>,
    /// This session was started by a login link.
    link_login: bool,
    /// The conversation whose history the history list shows, and its
    /// items.
    history_of: Option<Target>,
    history: Vec<HistoryItem>,
    /// Messages not yet seen, and turns waiting to be played, per
    /// conversation.
    unread: std::collections::HashMap<Target, u32>,
    missed: std::collections::HashMap<Target, u32>,
    /// The newest message not read out, to read on request.
    last_unread: Option<String>,
    /// The conversation heard alone, while solo is on.
    solo_on: Option<Target>,
    /// Incoming messages are read out, unless a conversation says
    /// otherwise.
    read_messages: bool,
    /// Show desktop notifications while the window is not in front.
    notifications: bool,
    /// The window is the one in front.
    active: bool,
    /// Say who can hear as a turn starts.
    say_listeners: bool,
    /// Always say which server someone on another server is on.
    say_servers: bool,
    /// Download missed voice messages as the app catches up, not when
    /// played ([`Command::SetVoiceAhead`]). A computer's network is never
    /// metered, so it is on or off.
    voice_ahead: bool,
    /// Talking goes to the conversation last heard from.
    reply_mode: bool,
    /// How many channels of each kind the account has and can have, as
    /// its server last said. None until it says, and after logging out.
    channel_limits: Option<ChannelLimits>,
    /// The conversation last heard from, as the engine says.
    last_heard: Option<Target>,
    /// The channel the push-to-talk key talks to in place of the
    /// selected conversation, while the account scans or talks back.
    held: Option<Target>,
    /// How the account listens to its channels, as the engine says.
    listening: listening::Listening,
    /// How much this computer keeps of its history.
    history_limits: hermod_core::history::Limits,
    /// Our display name, as the engine last said.
    display_name: String,
    /// Scripts and other programs may control the app through the control
    /// socket (an option).
    control_socket: bool,
    /// The session's control socket: it keeps what scripts need to know
    /// from the session's start, and serves it while the option is on.
    /// The engine's event callback publishes to it; each session has its
    /// own.
    control: control::Hub,
    /// Said that another Hermod serves the control socket.
    control_busy_said: bool,
    /// The sign-up this session makes, until it is logged in.
    signup: Option<account::SignupForm>,
    /// A sign-up the server turned down, and why: the dialog opens again.
    signup_failed: Option<(account::SignupForm, String)>,
    /// A channel link to add once logged in.
    pending_link: Option<String>,
    /// Finding the server's login page for a browser login.
    browser_busy: bool,
    form_server: String,
    /// This session logged in through the browser without staying logged
    /// in: its login is given back when it ends.
    browser_temporary: bool,
    /// The Devices and Invite dialogs, while open.
    devices_view: Option<account::DevicesView>,
    invites_view: Option<account::InvitesView>,
    /// File, Quit (or another copy, or Setup, asking): closing the window
    /// then quits even when it would go to the notification area.
    quitting: bool,
    /// What the window does in the notification area (Windows only).
    tray_settings: TraySettings,
    /// The notification area icon, while there is one.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    tray: Option<TaskBarIcon>,
    /// The window is hidden in the notification area.
    hidden: bool,
    /// The system's global keys; `None` where there are none, as under
    /// Wayland.
    global: Option<global_hotkey::GlobalHotKeyManager>,
    /// The global talk key registered, if one is chosen.
    global_key: Option<(global_hotkey::hotkey::HotKey, global_key::Chosen)>,
    /// Under Wayland: the desktop's global shortcuts portal, and its words
    /// for the key once set; and whether the person just asked for it, so
    /// the outcome is said.
    #[cfg(target_os = "linux")]
    portal: Option<portal_key::PortalKey>,
    portal_name: Option<String>,
    #[cfg(target_os = "linux")]
    portal_asked: bool,
    /// The global talk key is down.
    global_held: bool,
    /// The turn on was started by the global talk key: it goes on with
    /// the window in the background.
    talk_global: bool,
    /// The conversation last told to the engine as chosen, for talking
    /// from scripts, key bindings and the terminal clients; `None` before
    /// this engine was told anything.
    told_selected: Option<Option<Target>>,
    /// The message the message field answers, chosen in the history.
    replying: Option<(Target, HistoryItem)>,
}

type Shared = Rc<RefCell<App>>;

/// macOS is quitting Hermod (Quit in the Dock, or logging out): closing
/// the window then quits rather than hiding it.
static SYSTEM_QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn window_title(address: &str, server_name: Option<&str>) -> String {
    let (user, domain) = hermod_proto::split_address(address);
    match server_name.filter(|s| !s.trim().is_empty()).or(domain) {
        Some(server) => format!("Hermod - {user} on {server}"),
        None => format!("Hermod - {user}"),
    }
}

impl App {
    fn say(&mut self, text: &str) {
        let text = keys::text(text);
        self.w.activity.append_text(&format!("{text}\n"));
        self.speech.say(&text);
    }

    /// Dialog feedback stays in Activity even with announcements off.
    fn answer(&mut self, text: &str, _moved: bool) {
        self.say(text);
    }

    /// Builds the menu bar for what this account may do now.
    fn refresh_menus(&mut self) {
        self.channel_level = self.selected_channel_level();
        build_menus(
            &self.w.frame,
            Menus {
                speak: self.speech.enabled,
                reply_mode: self.reply_mode,
                role: self.role,
                channel_level: self.channel_level,
                muted: self.selected_muted(),
                voice_muted: self.selected_voice_muted(),
                pinned: self.selected_pinned(),
                deafened: self.deafened,
                status: &self.status,
                listening: &self.listening,
                section: self.section,
                new_public: self.may_make(new_channel::Kind::Public),
                new_local: self.may_make(new_channel::Kind::Local),
            },
        );
    }

    /// This account may make a channel of that kind, as far as the server
    /// has said.
    fn may_make(&self, kind: new_channel::Kind) -> bool {
        !new_channel::Kind::offered(
            Some(kind),
            self.channel_limits.as_ref(),
            self.local_account.0,
        )
        .is_empty()
    }

    /// Shows what acts on a conversation only while one is selected: the
    /// message field and the buttons for it. The Public and Local
    /// sections' New channel buttons show only to those who may make
    /// such channels. The message field is named for where it goes.
    fn refresh_conversation_controls(&mut self) {
        let selected = self.selected().cloned().filter(|_| self.logged_in());
        let up = selected.is_some();
        if let (Some((to, _)), Some(item)) = (&self.replying, &selected)
            && *to != item.target()
        {
            self.replying = None;
        }
        let label = match (&self.replying, &selected) {
            (Some((_, item)), _) => format!(
                "&Write a reply to {}, \"{}\"",
                if item.own {
                    "yourself"
                } else {
                    item.name.as_str()
                },
                item.excerpt()
            ),
            (None, Some(item)) => format!("&Write to {}", item.name()),
            (None, None) => "&Write a message".to_string(),
        };
        if self.w.message_label.get_label() != label {
            self.w.message_label.set_label(&label);
        }
        fn show(w: &impl WxWidget, on: bool, changed: &mut bool) {
            if w.is_shown() != on {
                w.show(on);
                *changed = true;
            }
        }
        let mut changed = false;
        for b in &self.w.conversation_buttons {
            show(b, up, &mut changed);
        }
        show(&self.w.message, up, &mut changed);
        show(&self.w.message_label, up, &mut changed);
        for (section, b) in &self.w.new_buttons {
            let kind = match section {
                Section::Public => new_channel::Kind::Public,
                _ => new_channel::Kind::Local,
            };
            show(b, self.may_make(kind), &mut changed);
        }
        if changed {
            self.w.main_page.layout();
        }
    }

    /// The selected conversation is pinned here.
    fn selected_pinned(&self) -> bool {
        match self.selected() {
            Some(Item::Channel(c)) => c.is_pinned(),
            Some(Item::Contact(c)) => c.is_pinned(),
            None => false,
        }
    }

    /// The selected conversation's voices are muted.
    fn selected_voice_muted(&self) -> bool {
        match self.selected() {
            Some(Item::Channel(c)) => c.voice_muted,
            Some(Item::Contact(c)) => c.voice_muted,
            None => false,
        }
    }

    /// The selected conversation is muted.
    fn selected_muted(&self) -> bool {
        match self.selected() {
            Some(Item::Channel(c)) => c.muted,
            Some(Item::Contact(c)) => c.muted,
            None => false,
        }
    }

    /// The server says this account's place on its staff: the Admin menu
    /// offers what it may do now.
    fn role_changed(&mut self, role: Option<ServerRole>) {
        if role == self.role {
            return;
        }
        self.clear_staff_views();
        self.admin = role.map(|_| AdminView::default());
        self.role = role;
        self.refresh_menus();
        self.fill_reports();
        if role.is_some() {
            self.send_msg(ClientMessage::Admin(AdminRequest::State));
        }
    }

    /// This account is on the staff of the channel whose history is shown:
    /// it may delete anyone's message there for everyone.
    fn history_staff(&self) -> bool {
        matches!(&self.history_of, Some(Target::Channel(name))
            if self.all_items.iter().flatten().any(|i| matches!(i, Item::Channel(c) if &c.name == name && c.level.is_some())))
    }

    fn selected_channel_level(&self) -> Option<Level> {
        match self.selected() {
            Some(Item::Channel(c)) if self.logged_in() => c.level,
            _ => None,
        }
    }

    /// The selection moved, or the lists changed: the Channel menu offers
    /// admin commands only for a channel this device administers.
    fn selection_changed(&mut self) {
        if self.selected_channel_level() != self.channel_level {
            self.refresh_menus();
        }
        if let Some(bar) = self.w.frame.get_menu_bar() {
            bar.check_item(ID_MUTE, self.selected_muted());
            bar.check_item(ID_MUTE_VOICE, self.selected_voice_muted());
            bar.check_item(ID_PIN, self.selected_pinned());
        }
        if self.logged_in() {
            self.show_history_of_selection();
        }
        self.refresh_conversation_controls();
        self.tell_selected();
    }

    /// Tells the engine the conversation selected now, if it changed:
    /// where `hermod-cli talk` and other talk commands that name none go.
    fn tell_selected(&mut self) {
        if self.engine.is_none() {
            return;
        }
        let now = self.selected().map(Item::target);
        if self.told_selected.as_ref() != Some(&now) {
            self.told_selected = Some(now.clone());
            self.send(Command::Select(now));
        }
    }

    /// The window's title while logged in: the account, and the server's
    /// name if it has one.
    fn title(&self) -> String {
        window_title(&self.address, self.server_name.as_deref())
    }

    fn logged_in(&self) -> bool {
        self.engine.is_some() && !self.address.is_empty()
    }

    /// The conversation section whose selected row is the selected
    /// conversation: the one shown, or the one shown last while
    /// Requests or Reports is.
    fn tab(&self) -> usize {
        self.conversations.index()
    }

    /// That section's list.
    fn list(&self) -> ListBox {
        self.w.lists[self.tab()]
    }

    /// What the sidebar counts, and what decides the sections it shows.
    fn shown(&self) -> Shown {
        let mut shown = Shown::count(&self.items, &self.unread, &self.missed);
        shown.requests = self.requests.iter().map(Request::count).sum();
        shown.role = self.role;
        shown.reports = self
            .admin
            .as_ref()
            .map_or(0, |a| a.reports.len() as u32 + a.more_reports);
        shown.local_account = self.local_account.0;
        shown.off = self.sections_off;
        shown
    }

    /// The sidebar follows what waits: a row for each section shown,
    /// with its count. Rows change in place, so a screen reader is not
    /// thrown back to the top.
    fn refresh_sidebar(&mut self) {
        let shown = self.shown();
        let sections = shown.sections();
        let labels: Vec<String> = sections.iter().map(|s| shown.label(*s)).collect();
        set_rows(&self.w.sidebar, &labels);
        self.sections = sections;
        if !self.sections.contains(&self.section) {
            // The section shown went away: the first one takes its place.
            let first = self.sections.first().copied().unwrap_or(Section::Contacts);
            let gone = self.section;
            self.section = first;
            self.show_page(gone, first);
            if first.holds_conversations() {
                self.conversations = first;
            }
        }
        if let Some(row) = self.sections.iter().position(|s| *s == self.section)
            && self.w.sidebar.get_selection() != Some(row as u32)
        {
            self.w.sidebar.set_selection(row as u32, true);
        }
    }

    /// Shows a section: its page, and its row in the sidebar. Says why
    /// not if the section is not in the sidebar.
    fn show_section(&mut self, section: Section) -> bool {
        let Some(row) = self.sections.iter().position(|s| *s == section) else {
            let words = self.shown().hidden_words(section);
            self.say(&words);
            return false;
        };
        if self.w.sidebar.get_selection() != Some(row as u32) {
            self.w.sidebar.set_selection(row as u32, true);
        }
        if self.section != section {
            let from = self.section;
            self.section = section;
            self.show_page(from, section);
            // Each section has its own menu and keys.
            self.refresh_menus();
        }
        if section.holds_conversations() && self.conversations != section {
            self.conversations = section;
            self.selection_changed();
        }
        true
    }

    /// Shows one section's page and hides the others, leaving the focus
    /// where it is: arrowing through the sidebar stays in the sidebar, and
    /// Enter or Tab goes on to the page. Only when the focus was on the page
    /// going away does it move, to the new page's list, so it is never left
    /// on a hidden control.
    fn show_page(&self, from: Section, to: Section) {
        let had_focus = self.w.lists[from.index()].has_focus()
            || self.page_buttons[from.index()]
                .iter()
                .any(|b| b.has_focus());
        let page = &self.w.section_pages[to.index()];
        page.show(true);
        self.w.pages.layout();
        if had_focus {
            self.w.lists[to.index()].set_focus();
        }
        for (i, other) in self.w.section_pages.iter().enumerate() {
            if i != to.index() {
                other.show(false);
            }
        }
        self.w.pages.layout();
    }

    /// Another row of the sidebar was selected.
    fn sidebar_changed(&mut self) {
        let chosen = self
            .w
            .sidebar
            .get_selection()
            .and_then(|i| self.sections.get(i as usize).copied());
        if let Some(section) = chosen {
            self.show_section(section);
        }
    }

    /// The part of the window that has the focus, if it is one of the
    /// three F6 moves between.
    fn pane(&self) -> Option<Pane> {
        if self.w.sidebar.has_focus() {
            Some(Pane::Sidebar)
        } else if self.w.lists.iter().any(|l| l.has_focus()) {
            Some(Pane::List)
        } else if self.w.history.has_focus() || self.w.message.has_focus() {
            Some(Pane::Conversation)
        } else {
            None
        }
    }

    fn focus_pane(&mut self, pane: Pane) {
        match pane {
            Pane::Sidebar => self.w.sidebar.set_focus(),
            Pane::List => self.w.lists[self.section.index()].set_focus(),
            Pane::Conversation => self.w.history.set_focus(),
        }
    }

    /// The Requests section's rows: contact requests, channel invites,
    /// and the channels where people ask to join.
    fn fill_requests(&mut self) {
        let channels: Vec<ChannelInfo> = self
            .all_items
            .iter()
            .flatten()
            .filter_map(|i| match i {
                Item::Channel(c) => Some(c.clone()),
                Item::Contact(_) => None,
            })
            .collect();
        self.requests = sections::requests(&self.contact_requests, &self.invitations, &channels);
        let mut rows: Vec<String> = self
            .requests
            .iter()
            .map(|r| r.label_for(&self.address))
            .collect();
        if rows.is_empty() {
            rows.push(Section::Requests.empty_words().to_string());
        }
        set_rows(&self.w.lists[REQUESTS], &rows);
        self.refresh_sidebar();
    }

    /// The Reports section's rows: the reports that wait for the
    /// server's staff, as the Reports dialog lists them.
    fn fill_reports(&mut self) {
        let mut rows = match &self.admin {
            Some(admin) => {
                let mut rows = commands::all_report_lines(&admin.reports, &admin.report_numbers);
                if admin.more_reports > 0 {
                    rows.push(staff::more_reports_words(admin.more_reports));
                }
                rows
            }
            None => Vec::new(),
        };
        if rows.is_empty() {
            rows.push(Section::Reports.empty_words().to_string());
        }
        set_rows(&self.w.lists[Section::Reports.index()], &rows);
        self.refresh_sidebar();
    }

    fn selected(&self) -> Option<&Item> {
        self.list()
            .get_selection()
            .and_then(|i| self.items[self.tab()].get(i as usize))
    }

    /// Shows the section of that index, as going to it would.
    fn show_tab(&mut self, tab: usize) {
        if let Some(section) = Section::at(tab) {
            self.show_section(section);
        }
    }

    fn send(&self, command: Command) {
        if let Some(engine) = &self.engine {
            engine.send(command);
        }
    }

    fn send_msg(&self, msg: ClientMessage) {
        self.send(Command::Send(msg));
    }

    fn talk_start(&mut self) {
        if self.talking {
            return;
        }
        if self.engine.is_none() {
            self.say("Log in first.");
            return;
        }
        let Some(target) = self.talk_target() else {
            self.say("Pick a conversation first.");
            return;
        };
        self.talk_to_target(target);
    }

    /// Where the talk key talks: in reply mode, whoever talked last; else,
    /// or until someone talks, the selected conversation.
    fn talk_target(&self) -> Option<Target> {
        // A channel held while the account scans or talks back comes
        // first.
        let last = self.last_heard.clone().filter(|_| self.reply_mode);
        self.held
            .clone()
            .or(last)
            .or_else(|| self.selected().map(Item::target))
    }

    fn talk_mode_now(&self) -> engine::TalkMode {
        if self.reply_mode {
            engine::TalkMode::LastHeard
        } else {
            engine::TalkMode::Selected
        }
    }

    /// Reply: talk to whoever talked last.
    fn talk_reply(&mut self) {
        if self.talking {
            return;
        }
        if self.engine.is_none() {
            self.say("Log in first.");
            return;
        }
        match self.last_heard.clone() {
            Some(target) => self.talk_to_target(target),
            None => self.say(engine::NO_ONE_HEARD),
        }
    }

    pub(crate) fn set_reply_mode(&mut self, on: bool) {
        if self.reply_mode != on {
            self.reply_mode = on;
            self.keep_bool("reply_mode", on);
            self.send(Command::SetTalkMode(self.talk_mode_now()));
        }
        if let Some(bar) = self.w.frame.get_menu_bar() {
            bar.check_item(ID_REPLY_MODE, on);
        }
    }

    /// Selects a conversation a script chose, as if picked here: its
    /// section is shown. Says whether the lists have it.
    fn select_target(&mut self, target: &Target) -> bool {
        for section in Section::ALL {
            let tab = section.index();
            if let Some(i) = self.items[tab].iter().position(|i| i.target() == *target) {
                self.w.lists[tab].set_selection(i as u32, true);
                self.show_section(section);
                self.selection_changed();
                return true;
            }
        }
        false
    }

    fn talk_to_target(&mut self, target: Target) {
        #[cfg(target_os = "macos")]
        if let Some(why) = mac::microphone_blocked() {
            self.say(&why);
            return;
        }
        self.talking = true;
        self.talk_to = Some(engine::target_name(&target).to_string());
        self.send(Command::TalkStart(target));
    }

    /// Whether any turn is on: one this app asked for, or one the engine
    /// says is on, such as a script's.
    fn any_talking(&self) -> bool {
        self.talking || self.engine_talking
    }

    /// Stops whatever turn is on.
    fn talk_stop(&mut self) {
        self.latch.reset();
        self.end_key_turn();
    }

    /// Stop now and keep the pending stop receipt until the engine answers.
    fn end_key_turn(&mut self) {
        self.tap_timer.stop();
        self.talk_global = false;
        if self.any_talking() {
            self.talking = false;
            self.send(Command::TalkStop);
        }
    }

    /// Ends a turn the talk key started: the key was let go, or letting
    /// it go could no longer be seen.
    fn release_held(&mut self) {
        if self.key_held {
            self.key_held = false;
            self.latch_up();
        }
    }

    /// The talk key went down: start, stop or lock the turn.
    fn talk_key_down(&mut self) {
        self.key_held = true;
        self.latch_down(false);
    }

    /// A talk key, the app's or the global one, went down.
    fn latch_down(&mut self, global: bool) {
        let now = Instant::now();
        let target = self.talk_target();
        match self
            .latch
            .key_down(self.talk_mode, self.talking, now, global, target)
        {
            talk_key::Do::Start => {
                self.talk_start();
                if !self.talking {
                    self.latch.reset();
                }
                self.talk_global = global && self.talking;
            }
            talk_key::Do::Stop => self.talk_stop(),
            talk_key::Do::Resume => self.tap_timer.stop(),
            talk_key::Do::Lock => {
                self.tap_timer.stop();
                self.say_talk_lock(global);
            }
            _ => {}
        }
    }

    fn say_talk_lock(&mut self, global: bool) {
        let name = match (&self.global_key, global) {
            (Some((_, chosen)), true) => chosen.name.clone(),
            _ => talk_key_name(self.talk_key),
        };
        self.say(&format!("Talk lock on. Press {name} to stop."));
    }

    /// A talk key, the app's or the global one, was let go.
    fn latch_up(&mut self) {
        let (interval, release) = hermod_core::audio_settings::talk_intervals();
        match self.latch.up(
            self.talk_mode,
            self.engine_talking,
            Instant::now(),
            interval,
            release,
        ) {
            talk_key::Do::Stop => self.end_key_turn(),
            talk_key::Do::Wait => self.tap_over(),
            _ => {}
        }
    }

    /// The global talk key went down or up, wherever the focus is.
    fn global_key_event(&mut self, pressed: bool) {
        if pressed {
            if self.global_held {
                return;
            }
            if !self.logged_in() {
                self.say("Log in first; then the global push-to-talk key works.");
                return;
            }
            self.global_held = true;
            self.latch_down(true);
        } else if self.global_held {
            self.global_held = false;
            self.latch_up();
        }
    }

    /// Puts the notification area icon there while a setting asks for it
    /// or the window is hidden, and takes it away otherwise.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn tray_changed(&mut self) {
        // On macOS the Dock icon brings the window back: the menu bar
        // item is only there when asked for.
        let want = if cfg!(target_os = "macos") {
            self.tray_settings.menu_bar
        } else {
            self.hidden || self.tray_settings != TraySettings::default()
        };
        if want && self.tray.is_none() {
            self.tray = tray::make();
        } else if !want && let Some(icon) = self.tray.take() {
            icon.remove_icon();
            icon.destroy();
        }
    }

    /// Hides the window in the notification area, if there is one here.
    fn hide_to_tray(&mut self) {
        // On macOS the window hides, and Hermod stays in the Dock.
        #[cfg(target_os = "macos")]
        {
            self.stop_talking_because("the window closed.");
            self.hidden = true;
            self.w.frame.show(false);
            self.say("Hermod keeps running. Click Hermod in the Dock to bring the window back.");
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.stop_talking_because("Hermod went to the notification area.");
            self.hidden = true;
            self.tray_changed();
            if self.tray.is_none() {
                self.hidden = false;
                self.say(
                    "Hermod could not put its icon in the notification area, so the window stays.",
                );
                return;
            }
            self.w.frame.show(false);
            self.say("Hermod is in the notification area. Start Hermod again, or choose its icon there, to bring the window back.");
        }
    }

    fn set_tray_settings(&mut self, settings: TraySettings) {
        self.tray_settings = settings;
        self.config.write_bool("tray_close", settings.close);
        self.config.write_bool("tray_minimize", settings.minimize);
        self.config.write_bool("tray_start", settings.start);
        #[cfg(target_os = "macos")]
        self.config.write_bool("tray_menu_bar", settings.menu_bar);
        self.config.flush(false);
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        self.tray_changed();
    }

    /// Registers `chosen` as the global talk key, in place of any other,
    /// or none. Saved and said when `save`; on start, it is only said
    /// if it cannot be registered.
    fn set_global_key(&mut self, chosen: Option<global_key::Chosen>, save: bool) {
        self.global_held = false;
        let Some(manager) = &self.global else {
            if chosen.is_some() {
                self.say(global_key::UNAVAILABLE);
            }
            return;
        };
        if let Some((old, _)) = self.global_key.take() {
            let _ = manager.unregister(old);
        }
        let name = chosen.as_ref().map(|c| c.name.clone());
        if let Some(chosen) = chosen {
            let registered = chosen
                .hotkey
                .parse::<global_hotkey::hotkey::HotKey>()
                .map_err(|e| e.to_string())
                .and_then(|hotkey| {
                    manager
                        .register(hotkey)
                        .map(|()| hotkey)
                        .map_err(|e| e.to_string())
                });
            match registered {
                Ok(hotkey) => self.global_key = Some((hotkey, chosen)),
                Err(e) => {
                    tracing::warn!("global push-to-talk key {}: {e}", chosen.hotkey);
                    self.say(&format!(
                        "{} cannot be the global push-to-talk key: another app may be using it. Choose another in File, Settings, Talking.",
                        chosen.name
                    ));
                    return;
                }
            }
        }
        if save {
            let (hotkey, spoken) = self
                .global_key
                .as_ref()
                .map(|(_, c)| (c.hotkey.as_str(), c.name.as_str()))
                .unwrap_or(("", ""));
            self.config.write_string("global_talk_key", hotkey);
            self.config.write_string("global_talk_key_name", spoken);
            self.config.flush(false);
            self.say(&match name {
                Some(name) => {
                    format!(
                        "The global push-to-talk key is now {name}. Hold it to talk from any app."
                    )
                }
                None => "There is no global push-to-talk key now.".to_string(),
            });
        }
    }

    /// The global talk key's name, if there is one.
    pub(crate) fn global_key_name(&self) -> Option<String> {
        if let Some(name) = &self.portal_name {
            return Some(if name.is_empty() {
                "set in your desktop".to_string()
            } else {
                name.clone()
            });
        }
        self.global_key.as_ref().map(|(_, c)| c.name.clone())
    }

    /// Under Wayland, binds the global talk key through the desktop, which
    /// asks for the key the first time. `asked`: the person chose to, so
    /// what comes of it is said.
    #[cfg(target_os = "linux")]
    fn start_portal(&mut self, asked: bool) {
        self.portal_asked = asked;
        self.portal = Some(portal_key::start(|note| {
            account::soon(move |app| with_app(app, move |a| a.portal_note(note)));
        }));
    }

    #[cfg(target_os = "linux")]
    fn portal_note(&mut self, note: portal_key::Note) {
        match note {
            portal_key::Note::Bound(name) => {
                self.portal_name = Some(name);
                self.config.write_bool("portal_talk_key", true);
                self.config.flush(false);
                if std::mem::take(&mut self.portal_asked) {
                    let name = self.global_key_name().unwrap_or_default();
                    self.say(&format!(
                        "The global push-to-talk key is {name}. Hold it to talk from any app."
                    ));
                }
            }
            portal_key::Note::Pressed(pressed) => self.global_key_event(pressed),
            portal_key::Note::Failed(why) => {
                self.portal = None;
                self.portal_name = None;
                self.global_held = false;
                if std::mem::take(&mut self.portal_asked) {
                    self.say(&format!(
                        "Your desktop did not give Hermod a global key ({why}). Instead, bind keys in your desktop's keyboard settings to run hermod-cli talk on when pressed and hermod-cli talk off when let go."
                    ));
                }
            }
        }
    }

    /// Lets the global talk key go for a while, as when choosing another,
    /// so pressing it reaches the dialog. [`App::set_global_key`] takes
    /// it back.
    fn pause_global_key(&mut self) -> Option<global_key::Chosen> {
        let (hotkey, chosen) = self.global_key.take()?;
        if let Some(manager) = &self.global {
            let _ = manager.unregister(hotkey);
        }
        Some(chosen)
    }

    /// Tells the engine when this computer has been idle long enough to
    /// show as away, and when it is in use again. A computer that cannot
    /// say counts as in use.
    pub(crate) fn check_idle(&mut self) {
        let minutes = hermod_core::audio_settings::get().away_minutes;
        let idle = minutes > 0
            && system_idle_time::get_idle_time()
                .is_ok_and(|t| t.as_secs() >= u64::from(minutes) * 60);
        if idle != self.idle {
            self.idle = idle;
            self.send(Command::SetIdle(idle));
        }
    }

    /// A stale timer must not end a later hold or shorten its release delay.
    fn tap_over(&mut self) {
        let left = self.latch.wait_left(Instant::now());
        let ms = left.as_nanos().div_ceil(1_000_000) as i32;
        if ms > 0 && self.tap_timer.start(ms, true) {
            return;
        }
        if self.latch.wait_over() == talk_key::Do::Stop {
            self.talk_stop();
        }
    }

    fn set_talk_mode(&mut self, mode: talk_key::Mode) {
        self.talk_mode = mode;
        self.config.write_string("talk_mode", mode.saved());
        self.config.flush(false);
    }

    /// Ends any turn, held or started with Ctrl+T, and says why, so the
    /// microphone is never left on unnoticed. A turn a script started
    /// through the control socket is left to it: it was announced, and
    /// Ctrl+T still stops it.
    fn stop_talking_because(&mut self, why: &str) {
        self.key_held = false;
        // The global talk key's turn is meant for when Hermod is in the
        // background: the keyboard and focus leaving do not end it.
        if self.talk_global {
            return;
        }
        self.latch.reset();
        self.tap_timer.stop();
        if self.any_talking() && !self.talk_scripted {
            self.talk_stop();
            self.say(&format!("Stopped talking: {why}"));
        }
    }

    fn show_talking(&mut self) {
        self.w.talk_button.set_label(if self.talking {
            "Stop tal&king"
        } else {
            "Tal&k"
        });
        if !self.talking {
            self.talk_to = None;
        }
        self.show_state();
    }

    /// The status bar: whether and as whom we are logged in, with our
    /// status, then whether we are talking and to whom, and deafened. All of it is also
    /// announced as it changes; the bar shows it at a glance, and screen
    /// readers read it on request (NVDA+End).
    fn show_state(&self) {
        let connection = if self.engine.is_none() {
            "Not logged in".to_string()
        } else if self.address.is_empty() {
            "Connecting...".to_string()
        } else if self.reconnecting {
            format!("Not connected. Reconnecting as {}", self.address)
        } else {
            format!(
                "Logged in as {}, {}",
                self.address,
                describe_status(&self.status)
            )
        };
        self.w.frame.set_status_text(&connection, 0);
        let talking = match (&self.talk_to, self.talking) {
            (_, false) => String::new(),
            (Some(name), true) => format!("Talking to {name}"),
            (None, true) => "Talking".to_string(),
        };
        let talking = match (self.deafened, talking.is_empty()) {
            (false, _) => talking,
            (true, true) => "Deafened".to_string(),
            (true, false) => format!("{talking}; deafened"),
        };
        self.w.frame.set_status_text(&talking, 1);
    }

    /// The line under the login button, wrapped to the form's width so
    /// long reasons are not cut off.
    fn set_login_status(&self, text: &str) {
        let status = self.w.login_status;
        status.set_label(text);
        status.wrap(status.from_dip_int(LOGIN_WIDTH));
        self.w.login_page.layout();
    }

    fn status_line(&mut self, text: &str) {
        self.set_login_status(text);
        self.speech.say(text);
    }

    /// Logs in with what is typed on the login page.
    fn login(&mut self) {
        let server = self.form_server.clone();
        let username = self.w.username.get_value().trim().to_string();
        let password = self.w.password.get_value();
        if username.is_empty() || password.is_empty() {
            self.status_line("Fill in your address and password.");
            return;
        }
        if !username.contains('@') {
            self.status_line("Type your full address, such as name@example.org.");
            return;
        }
        self.config.write_string("server", &server);
        self.config.write_string("username", &username);
        let remember = self.w.remember.is_checked();
        self.config.write_bool("remember", remember);
        self.config.flush(false);
        self.tokens = links::Tokens::default();
        self.link_login = false;
        self.start(Login {
            server,
            username,
            secret: Secret::Password(password.into()),
            remember_as: remember.then(links::device_label),
            key_store: None,
            keep_trying: false,
        });
    }

    /// Logs in with the login saved for the last address, if there is one.
    fn login_saved(&mut self) -> bool {
        let username = self.w.username.get_value().trim().to_string();
        if username.is_empty() || !self.config.read_bool("remember", true) {
            return false;
        }
        let Some(token) = links::saved_token(&username) else {
            return false;
        };
        // Connect where this address last got in, so a server found by
        // discovery does not need finding again.
        let server = self.config.read_string("connected_server", "");
        let server_of = self.config.read_string("connected_address", "");
        let server = if server.is_empty() || !server_of.eq_ignore_ascii_case(&username) {
            self.config.read_string("server", "")
        } else {
            server
        };
        self.tokens = links::Tokens::new(Some(username.clone()), None, None);
        self.link_login = false;
        self.start(Login {
            server,
            username,
            secret: Secret::Token(token),
            remember_as: None,
            key_store: None,
            keep_trying: false,
        });
        true
    }

    /// Logs in with a link from the account web page, once the user has
    /// said yes to it. Nothing is saved unless the login works.
    fn login_link(&mut self, link: LoginLink) {
        self.w.username.set_value(&link.address);
        let remember = self.w.remember.is_checked();
        self.tokens = links::Tokens::default();
        self.link_login = true;
        self.say(&format!("Logging in as {} from a link.", link.address));
        self.start(Login {
            server: link.server,
            username: link.address,
            secret: Secret::Token(link.token),
            remember_as: remember.then(links::device_label),
            key_store: None,
            keep_trying: false,
        });
    }

    fn start(&mut self, mut login: Login) {
        // Encryption keys live per account, next to the app's settings.
        login.key_store = links::key_store(&login.username);
        self.w.login_button.enable(false);
        self.set_login_status("Connecting...");
        let tx = self.events_tx.clone();
        self.session += 1;
        let session = self.session;
        self.stop_control();
        self.control = control::Hub::new();
        let control = self.control.clone();
        let handle = engine::start(login, move |event| {
            // Scripts get every event, as it happens, from this thread;
            // the hub keeps the state for serving later too.
            control.publish(&event);
            let _ = tx.send((session, event));
            wake_pump();
        });
        // This computer's settings the engine uses.
        handle.send(Command::SayListeners(self.say_listeners));
        handle.send(Command::SayServers(self.say_servers));
        handle.send(self.voice_ahead_command());
        handle.send(Command::SetTalkMode(self.talk_mode_now()));
        handle.send(Command::HistoryLimits(self.history_limits));
        self.engine = Some(handle);
        self.show_state();
        self.update_control();
    }

    /// Serves the control socket, or stops, for whether an engine runs and
    /// the option is on.
    fn update_control(&mut self) {
        let serving = self.control.serving();
        match scripting::control_change(self.control_socket, self.engine.is_some(), serving) {
            Some(ControlChange::Serve) => {
                let Some(engine) = &self.engine else { return };
                let sender = engine.sender();
                match self.control.serve(move |command| sender.send(command)) {
                    Ok(()) => {
                        // Not where: the pipe name has the user's id in it.
                        tracing::info!("serving the control socket");
                    }
                    Err(e) => {
                        tracing::warn!("control socket: {e}");
                        if !self.control_busy_said {
                            self.control_busy_said = true;
                            self.say(&scripting::control_problem(&e));
                        }
                    }
                }
            }
            Some(ControlChange::Stop) => {
                // A turn a script started cannot be ended by it any more.
                if self.engine.is_some() && self.engine_talking && self.talk_scripted {
                    self.talk_stop();
                    self.say("Stopped the talking a script started, as scripts can no longer control Hermod.");
                }
                self.stop_control();
            }
            None => {}
        }
    }

    /// Stops serving the control socket. Connected scripts get the events
    /// so far, then the connection closes. That waits for them, so it is
    /// done off this thread, which runs the window.
    fn stop_control(&mut self) {
        self.control.stop_in_background();
    }

    /// Logs out for good on this computer: the saved login is revoked.
    fn log_out(&mut self) {
        if self.engine.is_none() {
            self.say("You are not logged in.");
            return;
        }
        if self.logged_in() && links::saved_token(&self.address).is_some() {
            self.send_msg(ClientMessage::ForgetDevice { device: None });
            links::forget_token(&self.address);
        }
        self.give_back_browser_login();
        // Dropping the engine closes the connection; its Closed event
        // returns to the login page.
        self.engine = None;
    }

    /// A browser login not to be remembered is given back as the session
    /// ends, so it does not stay usable on the server.
    fn give_back_browser_login(&mut self) {
        if std::mem::take(&mut self.browser_temporary) {
            self.send(Command::GiveBackLogin);
        }
    }

    /// Handles an engine event. Returns it back if it needs a dialog,
    /// which is shown once the app is no longer borrowed.
    fn handle(&mut self, event: Event) -> Option<Event> {
        // A new session starts with nothing chosen: told again with the
        // lists. A resumed one kept it.
        if matches!(event, Event::Connected { resumed: false, .. }) {
            self.told_selected = None;
            // A new session starts in use: told again at the next check.
            self.idle = false;
        }
        let kept = self.tokens.event(&event);
        if let Some(Err(e)) = &kept {
            self.say(&format!(
                "Could not save the login on this computer: {}",
                e.why
            ));
        }
        match event {
            Event::Listening {
                mode,
                scan,
                priority,
                hold,
                talk_back,
                announce,
            } => {
                self.listening = listening::Listening {
                    mode,
                    scan,
                    priority,
                    hold,
                    talk_back,
                    announce,
                };
                check_listening(&self.w.frame, &self.listening);
            }
            Event::TalkTargets {
                mode,
                selected,
                last_heard,
                held,
            } => {
                self.last_heard = last_heard;
                self.held = held;
                // A script may change these: the app follows.
                let reply = mode == engine::TalkMode::LastHeard;
                if reply != self.reply_mode {
                    self.set_reply_mode(reply);
                    self.say(if reply {
                        "Reply mode on: talking goes to whoever talked last."
                    } else {
                        "Reply mode off: talking goes to the selected conversation."
                    });
                }
                if self.told_selected.as_ref() != Some(&selected) {
                    self.told_selected = Some(selected.clone());
                    if let Some(target) = &selected {
                        self.select_target(target);
                    }
                }
            }
            // A new token while logged in comes with a changed password:
            // it replaces the saved one, if this computer stays logged in
            // (a session not remembered keeps nothing). The tokens keep it.
            Event::DeviceToken(_) => {}
            // Back after a lost connection: the session carried on, so
            // nothing is set up anew and the focus stays where it is. The
            // engine has said "Reconnected."
            Event::Connected {
                role,
                web,
                resumed: true,
                ..
            } => {
                self.reconnecting = false;
                self.web = web;
                self.role_changed(role);
                self.w.frame.set_title(&self.title());
                self.show_state();
            }
            Event::Reconnecting => {
                self.show_voice_input(None);
                self.role_changed(None);
                self.reconnecting = true;
                // Whatever turn was on ended with the connection.
                self.key_held = false;
                self.latch.reset();
                self.tap_timer.stop();
                self.engine_talking = false;
                self.talk_scripted = false;
                self.talking = false;
                self.show_talking();
                if self.logged_in() {
                    self.w
                        .frame
                        .set_title(&format!("{} (not connected, reconnecting)", self.title()));
                }
            }
            Event::Connected {
                address,
                server,
                role,
                web,
                ..
            } => {
                self.role = role;
                self.reports_seen.clear();
                self.requests_seen.clear();
                self.reconnecting = false;
                self.address = address;
                self.server_url = server;
                self.web = web;
                // A talk key chosen on the login page was let go there,
                // where nothing listens for it.
                self.key_held = false;
                let saved = matches!(kept, Some(Ok(())));
                // A link's login changes what this computer remembers only
                // when it is the one remembered from now on.
                if !self.link_login || saved {
                    self.config.write_string("username", &self.address);
                    self.config
                        .write_string("connected_server", &self.server_url);
                    self.config.write_string("connected_address", &self.address);
                    self.config.flush(false);
                }
                self.admin = role.map(|_| AdminView::default());
                self.status = Status::default();
                self.refresh_menus();
                self.w.frame.set_title(&self.title());
                self.w.password.set_value("");
                self.w.server.change_value(&self.address);
                self.w.username.change_value(&self.address);
                self.w.native_fields.show(false);
                self.set_login_status("");
                self.show_state();
                self.w.book.set_selection(1);
                self.list().set_focus();
                if self.signup.take().is_some() {
                    let text = format!(
                        "Your account {} is created, and you are logged in.",
                        self.address
                    );
                    self.say(&text);
                }
                if let Some(role) = role {
                    self.say(staff_greeting(role));
                }
                if let Some(link) = self.pending_link.take() {
                    self.send(Command::AskJoinLink(link));
                }
            }
            // A saved login that no longer works is forgotten by the
            // tokens, after a lost connection too; one turned down for now
            // (too many attempts, a server error) is kept.
            Event::LoginRefused(_) => {}
            Event::OwnStatus(status) => {
                self.status = status;
                self.show_state();
                check_status(&self.w.frame, &self.status);
                let text = format!("Your status: {}.", describe_status(&self.status));
                self.say(&text);
            }
            Event::OwnProfile { display_name } => self.display_name = display_name,
            // Set by programs that use the engine, not here.
            Event::OwnBot { .. } => {}
            Event::Audience {
                conversation,
                hearers,
                online,
                strangers,
                disconnected,
                elsewhere,
            } => account::soon(move |app| {
                if staff::offer_members(
                    &conversation,
                    &hearers,
                    &disconnected,
                    &elsewhere,
                    &app.borrow().address,
                ) {
                    return;
                }
                settings::audience_dialog(
                    app,
                    conversation,
                    hearers,
                    online,
                    strangers,
                    (disconnected, elsewhere),
                )
            }),
            Event::Warning(text) => account::soon(move |app| settings::warning_box(app, &text)),
            // For phones: the desktop does not use push.
            Event::PushKey(_) => {}
            Event::Notify { title, body } => {
                if self.notifications && !self.active {
                    notifications::show(&title, &body);
                }
            }
            Event::Admin {
                pending,
                accounts,
                bots,
                settings,
                reports,
                report_numbers,
                more_reports,
                blocked_names,
                ..
            } => {
                self.admin = Some(AdminView {
                    pending,
                    accounts,
                    bots,
                    settings: Some(settings),
                    reports,
                    report_numbers,
                    more_reports,
                    blocked_names,
                });
                self.admin_changed();
            }
            // Shown only for a report filled in here, not one a script
            // asked for.
            Event::ReportReview { request, text } => {
                if self.report_draft.is_some() || self.draft_review.as_ref() == Some(&request) {
                    account::soon(move |app| staff::review_dialog(app, request, text));
                }
            }
            Event::ReportDrafts { drafts, .. } => self.report_drafts_came(drafts),
            Event::SentReports { reports, lines } => self.sent_reports_came(reports, lines),
            // Kept for the New channel dialog.
            Event::ChannelLimits {
                public, private, ..
            } => {
                self.channel_limits = Some(ChannelLimits { public, private });
                self.refresh_sidebar();
                self.refresh_menus();
                self.refresh_conversation_controls();
            }
            Event::ChannelReports { channel, reports } => {
                self.channel_reports_came(&channel, reports)
            }
            Event::CaseDetail {
                reader: Some(_), ..
            } => {}
            Event::CaseDetail { number, detail, .. } => self.case_came(number, detail),
            Event::ServerChannels(channels) => self.server_channels_came(channels),
            Event::ChannelStaff {
                channel,
                staff,
                summary,
                welcome,
            } => {
                let requested = self.welcome_request.as_ref().is_some_and(|(name, _)| {
                    hermod_proto::channel_key(name) == hermod_proto::channel_key(&channel)
                });
                if requested {
                    self.channel_staff_came(channel.clone(), staff.clone(), summary.clone());
                    return Some(Event::ChannelStaff {
                        channel,
                        staff,
                        summary,
                        welcome,
                    });
                }
                self.channel_staff_came(channel, staff, summary);
            }
            Event::ServerTalkLimit(seconds) => self.server_talk = seconds,
            Event::VoiceInput(input) => self.show_voice_input(Some(input)),
            Event::ServerName(name) => {
                self.server_name = name;
                if self.logged_in() && !self.reconnecting {
                    self.w.frame.set_title(&self.title());
                }
            }
            Event::Lists { channels, contacts } => {
                self.set_lists(channels, contacts);
                self.selection_changed();
            }
            // The engine has said what changed.
            Event::AdminChanged { role } => self.role_changed(role),
            Event::Say(text) => self.say(&text),
            Event::Invitations {
                waiting,
                auto_join,
                from,
            } => {
                self.invitations = waiting;
                self.auto_join = auto_join;
                self.invites_from = from;
                self.fill_requests();
            }
            Event::Blocked { people, domains } => self.blocked = (people, domains),
            Event::ContactRequests { waiting } => {
                self.contact_requests = waiting;
                self.fill_requests();
            }
            Event::Deafened(on) => {
                self.deafened = on;
                if let Some(bar) = self.w.frame.get_menu_bar() {
                    bar.check_item(ID_DEAFEN, on);
                }
                self.show_state();
            }
            Event::Vox(on) => {
                if let Some(bar) = self.w.frame.get_menu_bar() {
                    bar.check_item(ID_VOX, on);
                }
            }
            Event::Sort {
                account,
                here,
                unread_first,
            } => {
                self.sort = account;
                self.sort_here = here;
                self.unread_first = unread_first;
                self.show_sort_state();
            }
            // Shown in File, Settings, Output; the engine says a change.
            Event::PlayMissed(on) => self.play_missed = on,
            Event::Receipts(on) => self.read_receipts = on,
            // Shown in File, Account, History on the server.
            Event::Keep {
                keep,
                most,
                changed,
            } => {
                self.keep = (keep, most);
                if changed {
                    self.say(&engine::keep_changed(&keep));
                }
            }
            // Shown in File, Account, Privacy; the engine says a change.
            Event::LocalAccount { on, locked, domain } => {
                self.local_account = (on, locked);
                self.local_domain = domain;
                self.refresh_sidebar();
                self.refresh_menus();
                self.refresh_conversation_controls();
            }
            Event::ChannelLink {
                channel,
                link,
                private,
                app_link,
                about,
            } => {
                if let Some(app_link) = app_link {
                    account::soon(move |app| {
                        let frame = app.borrow().w.frame;
                        let title = format!("Invite link to {channel}");
                        let question = format!(
                            "{about} Whoever runs your server could change the page and use this link to join. To keep it out of a web page, copy the app link and paste it into Hermod."
                        );
                        let Some(which) = choose(
                            &frame,
                            &question,
                            &title,
                            &["Copy web link".into(), "Copy app link".into()],
                            0,
                        ) else {
                            app.borrow_mut().say("Nothing copied. The link was made. You can revoke it under Invite links.");
                            return;
                        };
                        let (text, result) = if which == 0 {
                            (link, "Web link copied.")
                        } else {
                            (app_link, "App link copied. Paste it into Hermod.")
                        };
                        let copied = Clipboard::get().set_text(&text);
                        app.borrow_mut().say(if copied {
                            result
                        } else {
                            "Could not copy the link."
                        });
                    });
                    return None;
                }
                Clipboard::get().set_text(&link);
                self.say(&if private {
                    format!("Copied an invite link to {channel}. {about}")
                } else {
                    format!("Copied a link to {channel}.")
                });
            }
            Event::ContactLink { link, about } => {
                Clipboard::get().set_text(&link);
                self.say(&format!("Copied a contact link. {about}"));
            }
            // Copied, and not read out: the ticket is letters and
            // digits that mean nothing spoken.
            Event::PairTicket { ticket, about } => {
                Clipboard::get().set_text(&ticket);
                self.say(&format!("Copied a pairing ticket. {about}"));
            }
            // The list of invite links opens on the main window.
            event @ Event::ChannelLinks { .. } => return Some(event),
            // So does the list of contact links.
            event @ Event::ContactLinks { .. } => return Some(event),
            // So do a server's public list, and the requests to join a
            // channel when the person asked for them. A request that
            // comes by itself is said, and shows in the channel's row.
            event @ (Event::PublicChannels { .. } | Event::JoinRequests { asked: true, .. }) => {
                return Some(event);
            }
            // The engine asks before going on: joining a channel from a
            // link, or giving a private channel a public one's name.
            Event::Confirm { question, command } => {
                account::soon(move |app| {
                    let frame = app.borrow().w.frame;
                    if confirm(&frame, &question, "Hermod") {
                        app.borrow().send(*command);
                    } else {
                        app.borrow_mut().say("Nothing changed.");
                    }
                });
            }
            Event::OwnershipOffered {
                channel,
                number,
                text,
            } => account::soon(move |app| {
                use hermod_core::engine::Ownership;
                let frame = app.borrow().w.frame;
                let choices = [
                    "Decide later".to_string(),
                    "Accept".to_string(),
                    "Decline".to_string(),
                ];
                let what = match choose(&frame, &text, "Channel ownership", &choices, 0) {
                    Some(1) => Ownership::Accept(number),
                    Some(2) => Ownership::Decline(number),
                    _ => return,
                };
                app.borrow().send(Command::Ownership { channel, what });
            }),
            Event::StaffClosure { number, question } => account::soon(move |app| {
                let frame = app.borrow().w.frame;
                let cmd = if confirm(&frame, &question, "Permanently close this account") {
                    Command::ConfirmClosure(number)
                } else {
                    Command::CancelClosure(number)
                };
                app.borrow().send(cmd);
            }),
            Event::AccountReview { number, question } => account::soon(move |app| {
                let frame = app.borrow().w.frame;
                let command = if confirm(&frame, &question, "Review account changes") {
                    Command::ConfirmAccount(number)
                } else {
                    Command::CancelAccount
                };
                app.borrow().send(command);
            }),
            Event::EraseCopy { number, question } => account::soon(move |app| {
                let frame = app.borrow().w.frame;
                if confirm(&frame, &question, "Erase this copy") {
                    app.borrow().send(Command::EraseCopy(number));
                }
            }),
            Event::Leaving(info) => account::soon(move |app| leave_dialog(app, info)),
            Event::JoinRequests { .. } => {}
            Event::Talking { on, to, scripted } => {
                if !scripted && !self.latch.accepts_turn(on) {
                    if !self.talking {
                        self.show_talking();
                    }
                    return None;
                }
                // Follows the engine, so a turn a script starts or stops
                // shows here too, with where it talks.
                if let Some(news) =
                    scripting::talking_news(self.engine_talking, on, to.as_ref(), scripted)
                {
                    self.say(&news);
                }
                self.engine_talking = on;
                self.talk_scripted = on && scripted;
                self.talking = on;
                if let Some(to) = &to {
                    self.talk_to = Some(engine::target_name(to).to_string());
                }
                self.show_talking();
            }
            // Every conversation is encrypted; nothing worth saying aloud.
            Event::Secured(_) => {}
            // The engine has said what to do; the menus have the commands.
            event @ Event::NeedsLink { .. } => {
                self.unlinked = true;
                return Some(event);
            }
            event @ Event::RecoveryKey { .. } => return Some(event),
            Event::Linked => self.unlinked = false,
            Event::LinkRequested => {}
            Event::KeysChanged {
                contact, verified, ..
            } => {
                if verified && !self.keys_changed.contains(&contact) {
                    self.keys_changed.push(contact);
                }
            }
            event @ Event::SafetyWords { .. } => return Some(event),
            Event::Item {
                conversation,
                item,
                live,
            } => {
                if live && !item.own {
                    self.message_came(&conversation, &item);
                }
                self.history_item(&conversation, item);
            }
            Event::History {
                conversation,
                items,
            } => {
                if self.history_of.as_ref() == Some(&conversation) {
                    self.w.history.clear();
                    for item in &items {
                        self.w.history.append(&item.line());
                    }
                    self.history = items;
                    // The newest is where the list opens.
                    if !self.history.is_empty() {
                        self.w
                            .history
                            .set_selection(self.history.len() as u32 - 1, true);
                    }
                }
            }
            Event::ItemRemoved { conversation, id } => {
                if self.history_of.as_ref() == Some(&conversation)
                    && let Some(i) = self.history.iter().position(|i| i.id == id)
                {
                    self.history.remove(i);
                    self.w.history.delete(i as u32);
                }
            }
            Event::Missed(counts) => {
                self.missed = counts.into_iter().collect();
                self.relabel();
                self.refilter_unread();
            }
            Event::Unread(counts) => {
                self.unread = counts.into_iter().collect();
                self.relabel();
                self.refilter_unread();
            }
            Event::Nudged { .. }
            | Event::Announcement { .. }
            | Event::AdminWarning { .. }
            | Event::ChannelReportArrived { .. } => {
                // Flashes the taskbar button when the window is not in
                // front; the engine has said who and what.
                self.w.frame.request_user_attention(UserAttentionFlag::Info);
            }
            Event::Retention {
                conversation,
                retention,
                changed,
            } => {
                if changed {
                    let text = format!(
                        "The server now keeps {} of {}.",
                        engine::describe_retention(&retention),
                        engine::target_name(&conversation)
                    );
                    self.say(&text);
                }
                self.retention.insert(conversation, retention);
            }
            Event::Motd(_) => {}
            Event::SignupPending { address } => {
                // Closed follows, saying the account waits for an admin.
                self.signup = None;
                self.w.username.set_value(&address);
                self.config.write_string("username", &address);
                self.config.flush(false);
            }
            // The new login came as DeviceToken.
            Event::PasswordChanged => self.say(engine::PASSWORD_CHANGED),
            Event::EmailPrompt(prompt) => {
                account::soon(move |app| account::mail_prompt(app, prompt))
            }
            Event::Email(event) => account::soon(move |app| account::mail_event(app, event)),
            Event::SecondFactorNeeded { totp, problem } => {
                // A dialog, so not while this event is handled.
                account::soon(move |app| account::second_factor_dialog(app, totp, problem));
            }
            Event::Security(event) => account::soon(move |app| account::security_came(app, event)),
            Event::Devices(devices) => self.devices_came(devices),
            Event::InviteCreated {
                invite,
                code,
                link,
                scripted,
            } => self.invite_created(invite, code, link, scripted),
            // Shown only when asked for here, not when a script asked.
            Event::LoginLink { link, seconds } => {
                if std::mem::take(&mut self.phone_login_asked) {
                    account::soon(move |app| account::phone_login_dialog(app, link, seconds));
                }
            }
            Event::Invites(invites) => self.invites_came(invites),
            Event::Closed(reason) => {
                let failed_signup = self.signup.take();
                self.reset_session();
                if let Some(form) = failed_signup {
                    // The create-account dialog opens again, and says why.
                    self.set_login_status(&reason);
                    self.signup_failed = Some((form, reason));
                    return Some(Event::Closed(String::new()));
                }
                self.status_line(&reason);
                if self.w.native_fields.is_shown() {
                    self.w.password.set_focus();
                } else {
                    self.w.server.set_focus();
                }
            }
        }
        None
    }

    /// Ends the session, if there is one, and goes back to the login page.
    fn reset_session(&mut self) {
        self.speech.clear();
        settings::end_account();
        self.give_back_browser_login();
        self.engine = None;
        self.channel_limits = None;
        self.welcome_request = None;
        self.replying = None;
        self.w.message.clear();
        self.refresh_conversation_controls();
        self.reconnecting = false;
        self.w.frame.set_title("Hermod");
        self.update_control();
        self.latch.reset();
        self.tap_timer.stop();
        self.engine_talking = false;
        self.talk_scripted = false;
        self.address.clear();
        self.unlinked = false;
        self.clear_staff_views();
        self.admin = None;
        self.role = None;
        self.tokens.pending = None;
        self.talking = false;
        self.solo = false;
        self.key_held = false;
        self.link_login = false;
        self.keys_changed.clear();
        self.history_of = None;
        self.history.clear();
        self.w.history.clear();
        self.unread.clear();
        self.missed.clear();
        self.last_unread = None;
        self.solo_on = None;
        self.show_talking();
        self.all_items = Default::default();
        for (items, list) in self.items.iter_mut().zip(self.w.lists) {
            items.clear();
            list.clear();
        }
        self.requests.clear();
        self.server_talk = 0;
        self.show_voice_input(None);
        self.local_account = (false, false);
        self.play_missed = false;
        self.read_receipts = false;
        self.keep = (Retention::ANY, Retention::ANY);
        self.refresh_sidebar();
        self.status = Status::default();
        self.display_name.clear();
        self.refresh_menus();
        self.w.frame.set_title("Hermod");
        self.w.book.set_selection(0);
        self.w.login_button.enable(true);
    }

    /// A row's label, with what waits in the conversation.
    fn row_label(&self, item: &Item) -> String {
        let mut label = item.label_for(&self.address);
        let target = item.target();
        if let Some(n) = self.unread.get(&target).filter(|n| **n > 0) {
            label.push_str(&format!(", {n} unread"));
        }
        if let Some(n) = self.missed.get(&target).filter(|n| **n > 0) {
            label.push_str(&format!(", {n} missed"));
        }
        label
    }

    /// Updates the rows whose counts changed, and the sidebar's.
    fn relabel(&mut self) {
        for (items, list) in self.items.iter().zip(self.w.lists) {
            for (i, item) in items.iter().enumerate() {
                let label = self.row_label(item);
                if list.get_string(i as u32).as_deref() != Some(label.as_str()) {
                    list.set_string(i as u32, &label);
                }
            }
        }
        self.refresh_sidebar();
    }

    /// The history list shows the selected conversation.
    fn show_history_of_selection(&mut self) {
        let target = self.selected().map(Item::target);
        if target == self.history_of {
            return;
        }
        self.history_of = target.clone();
        self.history.clear();
        self.w.history.clear();
        self.tell_viewing();
        if let Some(target) = target {
            self.send(Command::History(target));
        }
    }

    /// Tells the engine which conversation is in front of the person:
    /// what is in it, and what comes to it, is read. None while the window
    /// is not.
    fn tell_viewing(&self) {
        let shown = self.history_of.clone().filter(|_| self.active);
        self.send(Command::Viewing(shown));
    }

    /// An item came or changed in a conversation's history.
    fn history_item(&mut self, conversation: &Target, item: HistoryItem) {
        if self.history_of.as_ref() != Some(conversation) {
            return;
        }
        let line = item.line();
        match hermod_core::history::place(&mut self.history, item) {
            Placed::Changed(i) => self.w.history.set_string(i as u32, &line),
            Placed::Added => self.w.history.append(&line),
            Placed::Outside => {}
        }
    }

    fn selected_history(&self) -> Option<HistoryItem> {
        let i = self.w.history.get_selection()? as usize;
        self.history.get(i).cloned()
    }

    /// Selects the message the selected history item answers, if the list
    /// has it; says what is known of it otherwise.
    fn go_to_original(&mut self) {
        let Some(item) = self.selected_history() else {
            self.say("Select an item in the history list first.");
            return;
        };
        match commands::original_at(&item, &self.history) {
            Some(at) => {
                // The selection moving is what a screen reader reads, and
                // what shows on screen.
                self.w.history.set_selection(at as u32, true);
                self.w.history.ensure_visible(at as i32);
                self.w.history.set_focus();
            }
            None => self.say(&commands::original_line(&item, &self.history)),
        }
    }

    /// A message came: read out, unless solo is on for another
    /// conversation or reading is off. Read out, it is read on every
    /// device; the engine counts what is not.
    fn message_came(&mut self, conversation: &Target, item: &HistoryItem) {
        let Some(line) = item.announcement(&engine::target_words(conversation)) else {
            return;
        };
        let quiet = self
            .solo_on
            .as_ref()
            .is_some_and(|solo| solo != conversation);
        if quiet || !self.speech.enabled || !self.reads_aloud(conversation) {
            self.w.activity.append_text(&format!("{line}\n"));
            self.last_unread = Some(line);
        } else {
            let line = keys::text(&line);
            self.w.activity.append_text(&format!("{line}\n"));
            // A late completion belongs only to this engine session.
            let sender = self.engine.as_ref().map(|e| e.sender());
            let conversation = conversation.clone();
            let id = item.id;
            self.speech.read_aloud(&line, move || {
                if let Some(sender) = sender {
                    sender.send(Command::ReadItem { conversation, id });
                }
            });
        }
    }

    fn set_lists(&mut self, channels: Vec<ChannelInfo>, contacts: Vec<ContactInfo>) {
        self.fill_lists(channels, contacts);
        self.tell_selected();
    }

    fn fill_lists(&mut self, channels: Vec<ChannelInfo>, contacts: Vec<ContactInfo>) {
        let keep = self.selected().map(Item::target);
        // Each conversation goes to its section.
        for (tab, items) in sections::split(channels, contacts).into_iter().enumerate() {
            if Section::at(tab).is_some_and(Section::holds_conversations) {
                self.fill(tab, items);
            }
        }
        // Who asks to join comes with the channels.
        self.fill_requests();
        let Some(keep) = keep else {
            return;
        };
        // A channel that changed its kind is in another section now: the
        // selection goes with it.
        if self.selected().map(Item::target).as_ref() != Some(&keep) && !self.select_target(&keep) {
            // What was selected is gone. Selecting another row instead
            // could send the next talk somewhere unexpected, such as a
            // whole channel, so nothing is selected.
            let list = self.list();
            if let Some(current) = list.get_selection() {
                list.set_selection(current, false);
            }
            self.say("The selected conversation is gone from your lists. Select another.");
        }
    }

    /// Sets one section's rows, keeping its selection where it can. A
    /// section with none says so in its list.
    fn fill(&mut self, tab: usize, items: Vec<Item>) {
        let list = self.w.lists[tab];
        let keep = list
            .get_selection()
            .and_then(|i| self.items[tab].get(i as usize))
            .map(Item::target);
        self.all_items[tab] = items.clone();
        // A filter keeps the selected conversation, so the row you are
        // on never goes from under you.
        let show = self.show[tab];
        let items: Vec<Item> = items
            .into_iter()
            .filter(|i| {
                let target = i.target();
                Some(&target) == keep.as_ref()
                    || match show {
                        Show::All => true,
                        Show::Online => item_online(i),
                        Show::Unread => {
                            self.unread.get(&target).is_some_and(|n| *n > 0)
                                || self.missed.get(&target).is_some_and(|n| *n > 0)
                        }
                    }
            })
            .collect();
        let mut labels: Vec<String> = items.iter().map(|i| self.row_label(i)).collect();
        if let Some(section) = Section::at(tab).filter(|_| labels.is_empty()) {
            labels.push(match show {
                Show::All => section.empty_words().to_string(),
                Show::Online => format!(
                    "Nobody is online in {}. Sort and show, Ctrl+J, shows everyone.",
                    section.title()
                ),
                Show::Unread => format!(
                    "Nothing unread or missed in {}. Ctrl+U shows everyone.",
                    section.title()
                ),
            });
        }
        self.items[tab] = items;
        set_rows(&list, &labels);
        let found = keep
            .as_ref()
            .and_then(|t| self.items[tab].iter().position(|i| i.target() == *t));
        match found {
            Some(index) => {
                if list.get_selection() != Some(index as u32) {
                    list.set_selection(index as u32, true);
                }
            }
            // First fill: start at the top.
            None if keep.is_none() && !self.items[tab].is_empty() => {
                list.set_selection(0, true);
            }
            None => {}
        }
    }

    /// What the section shown shows: everyone, those with anything
    /// unread or missed, or those online.
    fn set_show(&mut self, show: Show) {
        let tab = self.conversations.index();
        self.show[tab] = show;
        let items = self.all_items[tab].clone();
        self.fill(tab, items);
        self.show_sort_state();
        let title = self.conversations.title();
        let count = self.items[tab].len();
        let count = format!(
            "{count} {}",
            if count == 1 {
                "conversation"
            } else {
                "conversations"
            }
        );
        self.say(&match show {
            Show::All => format!("Showing all conversations in {title}."),
            Show::Online => format!("Showing online only in {title}. {count}."),
            Show::Unread => format!("Showing unread only in {title}. {count}."),
        });
    }

    /// Unread or missed counts changed: a section showing unread only
    /// follows them.
    fn refilter_unread(&mut self) {
        for tab in 0..self.show.len() {
            if self.show[tab] == Show::Unread {
                let items = self.all_items[tab].clone();
                self.fill(tab, items);
            }
        }
    }

    /// Sort and show's state in `section`, for its button.
    fn sort_show_words(&self, section: Section) -> String {
        let order = self.sort_here.unwrap_or(self.sort).describe();
        let mut words = format!("Sort and show: {order}");
        if self.sort_here.is_some() {
            words.push_str(", on this device only");
        }
        if self.unread_first {
            words.push_str(", unread first");
        }
        match self.show[section.index()] {
            Show::All => {}
            Show::Online => words.push_str(", online only"),
            Show::Unread => words.push_str(", unread only"),
        }
        words
    }

    /// Names each Sort and show button with what is in force.
    fn show_sort_state(&self) {
        for (section, b) in &self.w.sort_buttons {
            b.set_label(&self.sort_show_words(*section).replacen("Sort", "S&ort", 1));
        }
    }

    fn select_echo(&mut self) {
        if let Some(i) = self.items[CONTACTS]
            .iter()
            .position(|i| matches!(i, Item::Contact(c) if is_echo(&c.name)))
        {
            self.show_tab(CONTACTS);
            let list = self.w.lists[CONTACTS];
            list.set_selection(i as u32, true);
            self.selection_changed();
            list.set_focus();
        } else {
            self.say("Echo, the test contact, is not in your contacts. Adding a contact named echo brings it back.");
        }
    }

    fn set_availability(&self, availability: Availability) {
        let status = Status {
            availability,
            message: self.status.message.clone(),
        };
        self.send(Command::SetStatus(status));
    }

    // --- this computer's settings, from Settings or their shortcuts --------

    fn keep_bool(&mut self, key: &str, on: bool) {
        self.config.write_bool(key, on);
        self.config.flush(false);
    }

    fn set_speak(&mut self, on: bool) {
        self.speech.enabled = on;
        self.keep_bool("speak", on);
        if let Some(bar) = self.w.frame.get_menu_bar() {
            bar.check_item(ID_SPEAK, on);
        }
        // Say it even when turning speech off, so the change is heard.
        let text = if on {
            "Spoken announcements on."
        } else {
            "Spoken announcements off."
        };
        self.w.activity.append_text(&format!("{text}\n"));
        self.speech.enabled = true;
        self.speech.say(text);
        self.speech.enabled = on;
    }

    fn set_notifications(&mut self, on: bool) {
        self.notifications = on;
        self.keep_bool("notifications", on);
        if on {
            notifications::turned_on();
        }
    }

    fn set_read_messages(&mut self, on: bool) {
        self.read_messages = on;
        self.keep_bool("read_messages", on);
        self.say(if on {
            "Messages are read aloud."
        } else {
            "Messages are not read aloud; Ctrl+Shift+R reads the newest."
        });
    }

    /// This computer's settings for a diagnostic report: none that say
    /// who the person is or whom they talk to.
    fn report_settings(&self) -> Vec<(String, String)> {
        let on = |on: bool| if on { "on" } else { "off" }.to_string();
        vec![
            ("log".into(), logs::level().name().into()),
            ("speak".into(), on(self.speech.enabled)),
            ("read-messages".into(), on(self.read_messages)),
            ("say-listeners".into(), on(self.say_listeners)),
            ("say-servers".into(), on(self.say_servers)),
            ("voice-ahead".into(), on(self.voice_ahead)),
            (
                "sounds".into(),
                sounds::current().unwrap_or_else(|| "built-in".into()),
            ),
            (
                "history-messages".into(),
                self.history_limits.texts.to_string(),
            ),
            (
                "history-voice-messages".into(),
                self.history_limits.turns.to_string(),
            ),
            (
                "history-megabytes".into(),
                (self.history_limits.total_bytes >> 20).to_string(),
            ),
            ("control-socket".into(), on(self.control_socket)),
            ("talk-key".into(), self.talk_key.to_string()),
            (
                "remember-login".into(),
                on(self.config.read_bool("remember", true)),
            ),
            ("portable".into(), on(links::portable_dir().is_some())),
            (
                "connection".into(),
                if self.engine.is_none() {
                    "not logged in"
                } else if self.reconnecting {
                    "reconnecting"
                } else if self.address.is_empty() {
                    "connecting"
                } else {
                    "logged in"
                }
                .into(),
            ),
        ]
    }

    fn voice_ahead_command(&self) -> Command {
        Command::SetVoiceAhead {
            when: if self.voice_ahead {
                hermod_core::engine::VoiceAhead::Always
            } else {
                hermod_core::engine::VoiceAhead::Off
            },
            cap_mb: hermod_core::engine::MOBILE_CAP_MB,
        }
    }

    pub(crate) fn set_voice_ahead(&mut self, on: bool) {
        self.voice_ahead = on;
        self.keep_bool("voice_ahead", on);
        self.send(self.voice_ahead_command());
        self.say(if on {
            "Missed voice messages are downloaded as Hermod catches up."
        } else {
            "Missed voice messages are downloaded when you play them."
        });
    }

    /// Turns a section of the sidebar on or off on this computer, and
    /// says so. Contacts is always shown.
    fn set_section_on(&mut self, section: Section, on: bool) {
        if section == Section::Contacts {
            return;
        }
        let i = section.index();
        self.sections_off[i] = !on;
        self.keep_bool(SECTION_OFF_KEYS[i], !on);
        if let Some(bar) = self.w.frame.get_menu_bar() {
            bar.check_item(ID_SECTION_ON + i as i32, on);
        }
        self.refresh_sidebar();
        self.say(&format!(
            "{} {}.",
            section.title(),
            if on { "shown" } else { "turned off" }
        ));
    }

    fn set_say_servers(&mut self, on: bool) {
        self.say_servers = on;
        self.keep_bool("say_servers", on);
        self.send(Command::SayServers(on));
        self.say(if on {
            "The server of someone on another server is always said."
        } else {
            "The server of someone on another server is said the first time in each conversation."
        });
    }

    fn set_say_listeners(&mut self, on: bool) {
        self.say_listeners = on;
        self.keep_bool("say_listeners", on);
        self.send(Command::SayListeners(on));
        self.say(if on {
            "Who can hear is announced when you start talking."
        } else {
            "Who can hear is not announced when you start talking."
        });
    }

    fn set_history_limits(&mut self, limits: hermod_core::history::Limits) {
        self.history_limits = limits;
        self.config
            .write_long("history_messages", i64::from(limits.texts));
        self.config
            .write_long("history_turns", i64::from(limits.turns));
        self.config
            .write_long("history_megabytes", (limits.total_bytes >> 20) as i64);
        self.config.flush(false);
        self.send(Command::HistoryLimits(limits));
        self.say(&format!(
            "This computer keeps at most {} messages and {} voice messages per conversation, and {} megabytes in all.",
            limits.texts,
            limits.turns,
            limits.total_bytes >> 20
        ));
    }

    fn set_control_socket(&mut self, on: bool) {
        self.control_socket = on;
        self.keep_bool("control_socket", on);
        // Asked for again: say again if it cannot be served.
        self.control_busy_said = false;
        self.update_control();
        self.say(if on {
            "Scripts and other programs can control Hermod while you are logged in."
        } else {
            "Scripts and other programs cannot control Hermod."
        });
    }

    fn set_log_level(&mut self, level: logs::Level) {
        logs::set_level(level);
        self.config.write_string("log_level", level.name());
        self.config.flush(false);
        self.say(match level {
            logs::Level::Off => "Diagnostic log off.",
            logs::Level::Normal => "Diagnostic log normal.",
            logs::Level::Detailed => {
                "Detailed diagnostic log on. It names your conversations, so share it only with someone you trust."
            }
            logs::Level::Everything => {
                "Logging everything, until Hermod next starts. The log grows fast and names your conversations, so share it only with someone you trust."
            }
        });
    }

    /// Opens a page of the server's web site in the browser.
    fn open_web(&mut self, page: &str) {
        let Some(account) = engine::account_page(&self.server_url) else {
            self.say("Log in first.");
            return;
        };
        if !self.web {
            self.say("This server has no web pages. Manage your account from File, Account here: password, security, devices and invites; Admins use the Admin menu.");
            return;
        }
        let url = account.trim_end_matches("/account").to_string() + page;
        if let Err(e) = webbrowser::open(&url) {
            self.say(&format!("Could not open the browser: {e}"));
        }
    }
}

/// What the app says at login to someone on the server's staff.
fn staff_greeting(role: ServerRole) -> &'static str {
    match role {
        ServerRole::Owner => "You own this server: see the Admin menu.",
        ServerRole::Admin => "You are an Admin of this server: see the Admin menu.",
        ServerRole::Moderator => {
            "You are a Moderator of this server: see the Admin menu for reports and channels."
        }
    }
}

/// Asks for a line of text. Returns `None` if cancelled.
fn ask_with(parent: &dyn WxWidget, question: &str, title: &str, value: &str) -> Option<String> {
    prompt(parent, question, title, value, true)
}

// Link, code and recovery prompts use only the native control.
fn private_prompt(parent: &dyn WxWidget, question: &str, title: &str) -> Option<String> {
    prompt(parent, question, title, "", false).filter(|v| !v.is_empty())
}

fn prompt(
    parent: &dyn WxWidget,
    question: &str,
    title: &str,
    value: &str,
    undo: bool,
) -> Option<String> {
    let dialog = TextEntryDialog::builder(parent, question, title)
        .with_default_value(value)
        .build();
    if undo {
        editing::prompt(&dialog);
    }
    if dialog.show_modal() != ID_OK {
        return None;
    }
    dialog.get_value().map(|v| v.trim().to_string())
}

/// Asks for a line of text. Returns `None` if cancelled or empty.
fn ask(parent: &dyn WxWidget, question: &str, title: &str) -> Option<String> {
    ask_with(parent, question, title, "").filter(|v| !v.is_empty())
}

/// Blocks whoever sent a contact request or a channel invite: them
/// alone, or everyone on their server when that is not this account's
/// own.
fn block_sender(app: &Shared, frame: &Frame, address: &str) {
    let own = engine::domain_of(&app.borrow().address);
    let who = match engine::domain_of(address).filter(|domain| Some(domain) != own.as_ref()) {
        Some(domain) => {
            let choices = ["This person".to_string(), format!("Everyone at {domain}")];
            match choose(
                frame,
                &format!("Block {address}, or everyone on their server?"),
                "Block",
                &choices,
                0,
            ) {
                Some(0) => BlockTarget::Person(address.to_string()),
                Some(_) => BlockTarget::Domain(domain),
                None => return,
            }
        }
        None => BlockTarget::Person(address.to_string()),
    };
    app.borrow().send(Command::Block(who));
}

fn confirm(parent: &dyn WxWidget, question: &str, title: &str) -> bool {
    let dialog = MessageDialog::builder(parent, question, title)
        .with_style(
            MessageDialogStyle::YesNo
                | MessageDialogStyle::IconQuestion
                | MessageDialogStyle::NoDefault,
        )
        .build();
    dialog.show_modal() == ID_YES
}

/// Lets the user pick one of `choices`. Returns its index.
fn choose(
    parent: &dyn WxWidget,
    question: &str,
    title: &str,
    choices: &[String],
    selected: usize,
) -> Option<usize> {
    let refs: Vec<&str> = choices.iter().map(String::as_str).collect();
    let dialog = SingleChoiceDialog::builder(parent, question, title, &refs).build();
    dialog.set_selection(selected as i32);
    if dialog.show_modal() != ID_OK {
        return None;
    }
    usize::try_from(dialog.get_selection()).ok()
}

/// What deleting `channel` asks.
fn delete_question(channel: &str) -> String {
    format!(
        "Delete {channel} for everyone? Its history and settings are deleted on the server, and this cannot be undone."
    )
}

/// Asks what to do on leaving a channel, as the engine said leaving it
/// means: leave or not; delete it as its last member; or, as its only
/// Owner with others in it, make one of them the Owner, or delete it.
fn leave_dialog(app: &Shared, info: LeaveInfo) {
    let frame = app.borrow().w.frame;
    let channel = info.channel.clone();
    let leave = Command::Remove(Target::Channel(channel.clone()));
    let delete = |frame: &Frame| {
        confirm(frame, &delete_question(&channel), "Delete channel").then(|| Command::Moderate {
            channel: channel.clone(),
            what: Moderate::Close,
        })
    };
    let chosen = match info.kind {
        LeaveKind::Leave => confirm(&frame, &info.question, "Leave channel").then_some(leave),
        LeaveKind::LastPrivate => {
            confirm(&frame, &info.question, "Delete channel").then_some(leave)
        }
        LeaveKind::LastOwner => {
            let choices = ["Disconnect".to_string(), "Delete channel".to_string()];
            match choose(&frame, &info.question, "Leave channel", &choices, 0) {
                Some(0) => Some(Command::SetConnected(
                    Target::Channel(channel.clone()),
                    false,
                )),
                Some(_) => delete(&frame),
                None => None,
            }
        }
        // Nobody this device can see to hand it to: deleting is all.
        LeaveKind::HandOver if info.members.is_empty() => {
            if confirm(&frame, &info.question, "Delete channel") {
                delete(&frame)
            } else {
                None
            }
        }
        LeaveKind::HandOver => {
            let choices = [
                "Offer ownership and stay until they accept".to_string(),
                "Name a successor for when my account closes".to_string(),
                "Clear my choice of successor".to_string(),
                "Delete channel".to_string(),
            ];
            match choose(&frame, &info.question, "Leave channel", &choices, 0) {
                Some(action @ (0 | 1)) => {
                    let names: Vec<String> = info
                        .members
                        .iter()
                        .map(|m| {
                            if m.name == m.address {
                                m.name.clone()
                            } else {
                                format!("{} ({})", m.name, m.address)
                            }
                        })
                        .collect();
                    choose(
                        &frame,
                        &format!(
                            "Choose a member of {channel} on this server. They must accept first."
                        ),
                        if action == 0 {
                            "Offer ownership"
                        } else {
                            "Name a successor"
                        },
                        &names,
                        0,
                    )
                    .and_then(|i| info.members.get(i))
                    .map(|m| {
                        if action == 0 {
                            Command::HandOver {
                                channel: channel.clone(),
                                to: m.address.clone(),
                            }
                        } else {
                            Command::Ownership {
                                channel: channel.clone(),
                                what: hermod_core::engine::Ownership::Successor(m.address.clone()),
                            }
                        }
                    })
                }
                Some(2) => confirm(
                    &frame,
                    &format!("Clear your choice of successor for {channel}?"),
                    "Clear successor",
                )
                .then(|| Command::Ownership {
                    channel: channel.clone(),
                    what: hermod_core::engine::Ownership::Clear,
                }),
                Some(_) => delete(&frame),
                None => None,
            }
        }
    };
    match chosen {
        Some(command) => app.borrow().send(command),
        None => app.borrow_mut().say("Nothing changed."),
    }
}

/// Admin menu commands. Each shows dialogs, then sends one request; the
/// server answers with the new state and a line saying what happened.
fn admin_action(app: &Shared, id: i32) {
    let frame = app.borrow().w.frame;
    let Some((settings, pending, accounts, bots, me)) = app.borrow().admin.as_ref().map(|a| {
        let name = app
            .borrow()
            .address
            .split('@')
            .next()
            .unwrap_or_default()
            .to_string();
        (
            a.settings.clone(),
            a.pending.clone(),
            a.accounts.clone(),
            a.bots.clone(),
            name,
        )
    }) else {
        return;
    };
    match id {
        ID_ADMIN_SIGNUPS => {
            if pending.is_empty() {
                app.borrow_mut().say("No sign-ups are waiting.");
                return;
            }
            let rows: Vec<String> = pending
                .iter()
                .map(|p| {
                    let mut row = p.name.clone();
                    if p.verified_at.is_some() {
                        row.push_str(", email verified");
                    }
                    if !p.note.is_empty() {
                        row.push_str(": ");
                        row.push_str(&p.note);
                    }
                    row
                })
                .collect();
            staff::review_signups(app, &frame, pending, rows);
        }
        ID_ADMIN_BOTS => {
            if bots.is_empty() {
                app.borrow_mut().say("No bots are waiting for approval.");
                return;
            }
            let rows: Vec<String> = bots
                .iter()
                .map(|b| format!("{}: {}", b.name, b.about))
                .collect();
            let Some(i) = choose(
                &frame,
                "Accounts asking for the bot label, with what each says it does:",
                "Bot requests",
                &rows,
                0,
            ) else {
                return;
            };
            let name = bots[i].name.clone();
            let actions = [format!("Approve {name} as a bot"), format!("Reject {name}")];
            match choose(
                &frame,
                &format!(
                    "{name} says: {}\n\nWhat to do with this request?",
                    bots[i].about
                ),
                "Bot request",
                &actions,
                0,
            ) {
                Some(0) => app
                    .borrow()
                    .send_msg(ClientMessage::Admin(AdminRequest::ApproveBot { name })),
                Some(1) => app
                    .borrow()
                    .send_msg(ClientMessage::Admin(AdminRequest::RejectBot { name })),
                _ => {}
            }
        }
        ID_ADMIN_SETTINGS => {
            let Some(now) = settings else {
                app.borrow_mut()
                    .say("The server's settings have not come yet. Try again in a moment.");
                return;
            };
            if let Some(change) = server_settings::ask(&frame, &now) {
                app.borrow()
                    .send_msg(ClientMessage::Admin(AdminRequest::SetSettings { change }));
            }
        }
        ID_ADMIN_ACCOUNTS => staff::accounts_dialog(app, &frame, accounts, me),
        ID_ADMIN_ADMINS => staff::staff_dialog(app, &accounts, &me),
        ID_ADMIN_PAGE => app.borrow_mut().open_web("/admin"),
        _ => {}
    }
}

/// Menu commands and buttons. Dialogs are shown without holding the app
/// borrowed, so engine events can still be handled while one is open.
fn action(app: &Shared, id: i32) {
    let frame = app.borrow().w.frame;
    match id {
        ID_TALK => {
            let mut a = app.borrow_mut();
            // Stops whatever is on, even talking a script started.
            if a.any_talking() {
                a.talk_stop();
            } else {
                a.talk_start();
            }
        }
        ID_ECHO => app.borrow_mut().select_echo(),
        ID_REPLY => {
            let mut a = app.borrow_mut();
            if a.any_talking() {
                a.talk_stop();
            } else {
                a.talk_reply();
            }
        }
        ID_REPLY_MODE => {
            let mut a = app.borrow_mut();
            let on = !a.reply_mode;
            a.set_reply_mode(on);
            a.say(if on {
                "Reply mode on: talking goes to whoever talked last."
            } else {
                "Reply mode off: talking goes to the selected conversation."
            });
        }
        ID_NEW_CHANNEL | ID_NEW_PRIVATE | ID_NEW_PUBLIC | ID_NEW_LOCAL => {
            use new_channel::Kind;
            // From a channel section, a channel of its kind; from the
            // Conversations menu, any kind the account may make.
            let only = match id {
                ID_NEW_PRIVATE => Some(Kind::Private),
                ID_NEW_PUBLIC => Some(Kind::Public),
                ID_NEW_LOCAL => Some(Kind::Local),
                _ => None,
            };
            let (limits, local_account, most) = {
                let a = app.borrow();
                (a.channel_limits.clone(), a.local_account.0, a.keep.1)
            };
            let offered = Kind::offered(only, limits.as_ref(), local_account);
            if offered.is_empty() {
                app.borrow_mut()
                    .say("Only the server's staff can create channels like that here.");
                return;
            }
            let contacts: Vec<String> = app.borrow().all_items[CONTACTS]
                .iter()
                .filter_map(invitable)
                .collect();
            let server_talk = app.borrow().server_talk;
            if let Some(new) = new_channel::ask(
                &frame,
                &contacts,
                limits.as_ref(),
                &offered,
                most,
                server_talk,
            ) {
                app.borrow().send(Command::NewChannel(new));
            }
        }
        ID_CH_INVITE => {
            let selected = app.borrow().selected().cloned();
            let Some(Item::Channel(c)) = selected else {
                app.borrow_mut().say("Select a channel first.");
                return;
            };
            let question = format!("Who to invite to {}?", c.name);
            if let Some(who) = staff::pick_person(
                app,
                &frame,
                None,
                &question,
                "Invite",
                staff::Identity::Name,
            ) {
                app.borrow().send(Command::InviteToChannel {
                    channel: c.name,
                    who,
                });
            }
        }
        ID_ADD_CHANNEL => {
            let question = "Channel name, like General, or #General@example.org for another server. You can also paste a link.";
            if let Some(text) = private_prompt(&frame, question, "Join channel") {
                if account::pasted_link(&text) {
                    account::open_link(app, &text, false);
                } else if links::looks_like_link(&text) {
                    app.borrow().send(Command::AskJoinLink(text));
                } else {
                    app.borrow().send(Command::AddChannel(text));
                }
            }
        }
        id if (ID_SECTION_ON + 1..ID_SECTION_ON + 6).contains(&id) => {
            if let Some(section) = Section::at((id - ID_SECTION_ON) as usize) {
                let mut a = app.borrow_mut();
                let on = a.sections_off[section.index()];
                a.set_section_on(section, on);
            }
        }
        id if (ID_SECTION..ID_SECTION + 6).contains(&id) => {
            let mut a = app.borrow_mut();
            if !a.logged_in() {
                return;
            }
            if let Some(section) = Section::at((id - ID_SECTION) as usize)
                && a.show_section(section)
            {
                a.focus_pane(Pane::List);
            }
        }
        ID_SECTION_NEXT | ID_SECTION_PREVIOUS => {
            let mut a = app.borrow_mut();
            if !a.logged_in() {
                return;
            }
            let next = a.shown().step(a.section, id == ID_SECTION_NEXT);
            // From the sidebar the focus stays there, on the new row.
            let in_sidebar = a.w.sidebar.has_focus();
            if a.show_section(next) && !in_sidebar {
                a.focus_pane(Pane::List);
            }
        }
        ID_PANE_NEXT | ID_PANE_PREVIOUS => {
            let mut a = app.borrow_mut();
            if !a.logged_in() {
                return;
            }
            let forward = id == ID_PANE_NEXT;
            let next = match a.pane() {
                Some(pane) => pane.step(forward),
                None if forward => Pane::Sidebar,
                None => Pane::Conversation,
            };
            a.focus_pane(next);
        }
        ID_REQUEST_ANSWER => answer_request(app),
        ID_CONTACT_LINK | ID_CONTACT_LINKS => {
            use hermod_core::engine::ContactLinkAct;
            if !app.borrow().logged_in() {
                app.borrow_mut().say("Log in first.");
                return;
            }
            if id == ID_CONTACT_LINKS {
                app.borrow()
                    .send(Command::ContactLink(ContactLinkAct::List));
            } else if let Some(terms) = invite_links::ask_contact_terms(&frame) {
                app.borrow()
                    .send(Command::ContactLink(ContactLinkAct::Create(terms)));
            }
        }
        ID_INVITATIONS => {
            let (requests, waiting) = {
                let app = app.borrow();
                (app.contact_requests.clone(), app.invitations.clone())
            };
            if requests.is_empty() && waiting.is_empty() {
                app.borrow_mut()
                    .say("No invites or contact requests waiting.");
                return;
            }
            let mut labels: Vec<String> = requests
                .iter()
                .map(|r| {
                    format!(
                        "{}: wants to add you as a contact",
                        r.who_for(&app.borrow().address)
                    )
                })
                .collect();
            labels.extend(waiting.iter().map(engine::invitation_text));
            let Some(n) = choose(
                &frame,
                "Waiting for an answer:",
                "Invites and requests",
                &labels,
                0,
            ) else {
                return;
            };
            if let Some(request) = requests.get(n) {
                answer_contact_request(app, &frame, request);
            } else if let Some(invitation) = waiting.get(n - requests.len()) {
                answer_invitation(app, &frame, invitation);
            }
        }
        ID_BLOCKED => {
            if !app.borrow().logged_in() {
                app.borrow_mut().say("Log in first.");
                return;
            }
            let (people, domains) = app.borrow().blocked.clone();
            let mut labels = vec!["Block someone...".to_string()];
            labels.extend(engine::blocked_lines(&people, &domains));
            let Some(n) = choose(
                &frame,
                "Contact requests and channel invites from these do not reach you. What people on a blocked server say or write is not played, shown or kept. Choose one to unblock it:",
                "Blocked people and servers",
                &labels,
                0,
            ) else {
                return;
            };
            if n == 0 {
                let question = "Block whom? Type a name, like kim, or kim@example.net for another server. Use @example.net for everyone on that server. What they say or write in channels is then not played, shown or kept either. They are not told:";
                if let Some(text) = ask(&frame, question, "Block") {
                    let who = match text.trim().strip_prefix('@') {
                        Some(domain) => BlockTarget::Domain(domain.trim().to_string()),
                        None => BlockTarget::Person(text.trim().to_string()),
                    };
                    app.borrow().send(Command::Block(who));
                }
                return;
            }
            let who = match people.get(n - 1) {
                Some(address) => BlockTarget::Person(address.clone()),
                None => match domains.get(n - 1 - people.len()) {
                    Some(domain) => BlockTarget::Domain(domain.clone()),
                    None => return,
                },
            };
            if confirm(&frame, &format!("Unblock {}?", labels[n]), "Unblock") {
                app.borrow().send(Command::Unblock(who));
            }
        }
        ID_CH_LINK => {
            let selected = app.borrow().selected().cloned();
            match selected {
                // A private channel's link has an end and a number
                // of people it lets in, which the person chooses.
                Some(Item::Channel(c)) if c.private => {
                    if let Some(terms) = invite_links::ask_terms(&frame, &c.name) {
                        app.borrow().send(Command::CreateChannelLink {
                            channel: c.name,
                            terms,
                        });
                    }
                }
                Some(Item::Channel(c)) => app.borrow().send(Command::ChannelLink(c.name)),
                _ => app.borrow_mut().say("Select a channel first."),
            }
        }
        ID_CH_LINKS => {
            let selected = app.borrow().selected().cloned();
            match selected {
                Some(Item::Channel(c)) => app.borrow().send(Command::ChannelLinks(c.name)),
                _ => app.borrow_mut().say("Select a channel first."),
            }
        }
        ID_PUBLIC_CHANNELS => app.borrow().send(Command::PublicChannels(None)),
        ID_CH_JOIN_REQUESTS => {
            let selected = app.borrow().selected().cloned();
            match selected {
                Some(Item::Channel(c)) => app.borrow().send(Command::JoinRequests(c.name)),
                _ => app.borrow_mut().say("Select a channel first."),
            }
        }
        ID_ADD_CONTACT => {
            if let Some(name) = ask(
                &frame,
                "Name, like kim, or kim@example.org for another server",
                "Add contact",
            ) {
                if account::pasted_link(&name) {
                    account::open_link(app, &name, false);
                } else {
                    app.borrow().send(Command::AddContact(name));
                }
            }
        }
        ID_REMOVE => {
            let selected = app.borrow().selected().cloned();
            match selected {
                None => app.borrow_mut().say("Nothing is selected."),
                Some(item) => {
                    let name = item.name().to_string();
                    let (question, title) = match &item {
                        Item::Contact(c) if is_echo(&c.name) => (
                            format!(
                                "Remove {name}, the test contact? Adding a contact named echo brings it back."
                            ),
                            "Remove contact",
                        ),
                        // The engine says what leaving means for it,
                        // and the question is put then.
                        Item::Channel(c) => {
                            app.borrow().send(Command::Leaving(c.name.clone()));
                            return;
                        }
                        Item::Contact(_) => (
                            format!(
                                "Remove {name} from your contacts? Your conversation with them is closed for both of you."
                            ),
                            "Remove contact",
                        ),
                    };
                    if confirm(&frame, &question, title) {
                        app.borrow().send(Command::Remove(item.target()));
                    }
                }
            }
        }
        ID_WHO => {
            let selected = app.borrow().selected().cloned();
            match selected {
                Some(Item::Channel(c)) => app.borrow().send(Command::Who(c.name)),
                Some(Item::Contact(c)) => {
                    let text = Item::Contact(c).label_for(&app.borrow().address);
                    app.borrow_mut().say(&text);
                }
                None => app.borrow_mut().say("Nothing is selected."),
            }
        }
        ID_CLEAR => app.borrow().w.activity.clear(),
        ID_SOLO => {
            // Solo is for contacts: a channel is disconnected instead.
            let selected = app
                .borrow()
                .selected()
                .map(Item::target)
                .filter(|t| matches!(t, Target::Contact(_)));
            let mut a = app.borrow_mut();
            let target = if a.solo { None } else { selected };
            if !a.solo && target.is_none() {
                if let Some(bar) = frame.get_menu_bar() {
                    bar.check_item(ID_SOLO, false);
                }
                a.say(
                    "Solo is for contacts. Select a contact first. To stop hearing a channel, disconnect it or mute its voice.",
                );
                return;
            }
            a.solo = target.is_some();
            a.solo_on = target.clone();
            if let Some(bar) = frame.get_menu_bar() {
                bar.check_item(ID_SOLO, a.solo);
            }
            a.send(Command::Solo(target));
        }
        ID_LISTEN_ALL | ID_LISTEN_ONE | ID_LISTEN_SCAN => {
            use engine::{ListenAct, ListenMode};
            let mode = match id {
                ID_LISTEN_ONE => ListenMode::One,
                ID_LISTEN_SCAN => ListenMode::Scan,
                _ => ListenMode::All,
            };
            let a = app.borrow();
            // The engine's answer checks the item of the mode in use.
            check_listening(&a.w.frame, &a.listening);
            if a.listening.mode != mode {
                a.send(Command::Listen(ListenAct::Mode(mode)));
            }
        }
        ID_TALK_BACK => {
            let a = app.borrow();
            let on = !a.listening.talk_back;
            check_listening(&a.w.frame, &a.listening);
            a.send(Command::Listen(engine::ListenAct::TalkBack(on)));
        }
        ID_SCAN_LIST => settings::account_dialog_at(app, settings::account_page::LISTENING),
        ID_CONNECT_ALL => app.borrow().send(Command::SetAllConnected(true)),
        ID_DISCONNECT_ALL => {
            let connected = app
                .borrow()
                .all_items
                .iter()
                .flatten()
                .filter(|i| matches!(i, Item::Channel(c) if !c.disconnected))
                .count();
            if connected == 0 {
                app.borrow_mut().say("No channel is connected.");
                return;
            }
            let question = format!(
                "Disconnect {}? You stay a member of each. No voice, messages or notifications come from them on any of your devices until you connect them again.",
                match connected {
                    1 => "your 1 connected channel".to_string(),
                    n => format!("all {n} connected channels"),
                }
            );
            if confirm(&frame, &question, "Disconnect all channels") {
                app.borrow().send(Command::SetAllConnected(false));
            } else {
                app.borrow_mut().say("Nothing changed.");
            }
        }
        ID_CH_INFO | ID_CH_WELCOME => channel_command(app, id),
        ID_CH_CONNECT => {
            let selected = app.borrow().selected().cloned();
            let Some(Item::Channel(c)) = selected else {
                app.borrow_mut().say("Select a channel first.");
                return;
            };
            app.borrow().send(Command::SetConnected(
                Target::Channel(c.name),
                c.disconnected,
            ));
        }
        ID_CH_NICKNAME => {
            let selected = app.borrow().selected().cloned();
            let Some(Item::Channel(c)) = selected else {
                app.borrow_mut().say("Select a channel first.");
                return;
            };
            let question = format!(
                "Your own name for {}. It is said and shown before the channel's real name, and only your own devices know it. Leave it empty for none:",
                engine::channel_words(&c.name)
            );
            if let Some(text) = ask_with(
                &frame,
                &question,
                "Nickname",
                c.nickname.as_deref().unwrap_or_default(),
            ) {
                app.borrow().send(Command::SetNickname {
                    channel: c.name,
                    nickname: (!text.is_empty()).then_some(text),
                });
            }
        }
        ID_AVAILABLE => app.borrow().set_availability(Availability::Available),
        ID_AWAY => app.borrow().set_availability(Availability::Away),
        ID_BUSY => app.borrow().set_availability(Availability::Busy),
        // Kept in Settings, Talking; the Status menu opens it there.
        ID_AWAY_WHEN_IDLE => settings::settings_dialog_at(app, 0),
        ID_STATUS_MESSAGE => {
            let (current, logged_in) = {
                let a = app.borrow();
                (a.status.clone(), a.logged_in())
            };
            if !logged_in {
                return;
            }
            let question = "Status message, shown to your contacts. Leave it empty for none:";
            if let Some(message) = ask_with(&frame, question, "Status message", &current.message) {
                let status = Status {
                    availability: current.availability,
                    message,
                };
                app.borrow().send(Command::SetStatus(status));
            }
        }
        ID_ACCOUNT_PAGE => app.borrow_mut().open_web("/account"),
        ID_VERIFY => {
            let selected = app.borrow().selected().cloned();
            match selected {
                Some(Item::Contact(c)) if !is_echo(&c.name) => {
                    app.borrow().send(Command::SafetyWords(c.name))
                }
                _ => app.borrow_mut().say("Select a contact to verify."),
            }
        }
        ID_LINK_DEVICE => {
            if !app.borrow().logged_in() {
                return;
            }
            let question = "On the new device, log in to your account. It shows an 8-digit code. Type that code here:";
            if let Some(code) = private_prompt(&frame, question, "Link a device") {
                app.borrow().send(Command::LinkDevice(code));
            }
        }
        ID_START_OVER => {
            if !app.borrow().logged_in() {
                return;
            }
            let question = "Start over with new keys? Use this only if you have no other device to link this one with. \
Your other devices are unlinked, your contacts see that your keys changed, and your saved lists start empty.";
            if confirm(&frame, question, "Start over") {
                app.borrow().send(Command::StartOver);
            }
        }
        ID_RECOVERY => {
            if !app.borrow().logged_in() {
                return;
            }
            let question = "Create a new recovery key? Your current one stops working.";
            if confirm(&frame, question, "Recovery key") {
                app.borrow().send(Command::SetUpRecovery);
            }
        }
        ID_CHANGE_KEYS => {
            if !app.borrow().logged_in() {
                return;
            }
            let question = "Change your account's keys? Do this if a device was lost or stolen. Every other device and browser is logged out and has to be linked again. Your contacts see that your keys changed, and contacts who verified you will need to verify again. Your lists are kept.";
            if confirm(&frame, question, "Change keys") {
                app.borrow().send(Command::ChangeKeys);
            }
        }
        ID_LOG_OUT => {
            // Logging out of a computer that stays logged in deletes its
            // keys and history for the account: never on one key press.
            let wipes = {
                let a = app.borrow();
                a.logged_in() && links::saved_token(&a.address).is_some()
            };
            if !wipes
                || confirm(
                    &frame,
                    "Log out? This computer's encryption keys and history for the account are deleted too, so using the account here again needs another of your devices or your recovery key. To keep them, choose No and close the window instead.",
                    "Log out",
                )
            {
                app.borrow_mut().log_out();
            }
        }
        ID_CHANGE_PASSWORD => account::change_password_dialog(app),
        ID_PHONE_LOGIN => account::phone_login(app),
        ID_REVIEW_DELETION => app.borrow().send(Command::ReviewDeletion),
        ID_SERVER_INVITE => account::invite_dialog(app),
        ID_PASTE_LINK => account::paste_link(app),
        ID_QUIT => {
            app.borrow_mut().quitting = true;
            frame.close(false);
        }
        ID_GLOBAL_KEY => choose_global_key(app),
        ID_REPORT => save_report(app),
        ID_LOG_FOLDER => match logs::dir() {
            Some(dir) => {
                let _ = std::fs::create_dir_all(&dir);
                if !wxdragon::utils::launch_default_application(&dir.to_string_lossy()) {
                    app.borrow_mut()
                        .say(&format!("The logs are in {}.", dir.display()));
                }
            }
            None => app
                .borrow_mut()
                .say("There is no log folder on this computer."),
        },
        ID_REPEAT => app.borrow_mut().speech.repeat(),
        ID_SPEAK => {
            let mut a = app.borrow_mut();
            let on = !a.speech.enabled;
            a.set_speak(on);
        }
        ID_ACCOUNT => settings::account_dialog(app),
        ID_ACCOUNT_KEEP => {
            if app.borrow().logged_in() {
                settings::account_dialog_at(app, settings::account_page::HISTORY);
            } else {
                app.borrow_mut().say("Log in first.");
            }
        }
        ID_ACCOUNT_LISTENING => {
            if app.borrow().logged_in() {
                settings::account_dialog_at(app, settings::account_page::LISTENING);
            } else {
                app.borrow_mut().say("Log in first.");
            }
        }
        ID_SETTINGS => settings::settings_dialog(app),
        ID_CONVERSATION_SWITCHES => settings::conversation_dialog(app),
        ID_DEAFEN => {
            let deafened = app.borrow().deafened;
            app.borrow().send(Command::SetDeafened(!deafened));
        }
        ID_VOX => settings::set_vox(app, !hermod_core::audio_settings::get().vox),
        ID_PIN => {
            let selected = app.borrow().selected().cloned();
            let Some(item) = selected else {
                app.borrow_mut().say("Select a conversation first.");
                return;
            };
            let (pinned, local) = match &item {
                Item::Channel(c) => (c.is_pinned(), c.local_pinned),
                Item::Contact(c) => (c.is_pinned(), c.local_pinned),
            };
            // This computer's own pin changes if it has one; otherwise the
            // account's.
            let command = if local.is_some() {
                Command::SetLocalPinned(item.target(), Some(!pinned))
            } else {
                Command::SetPinned(item.target(), !pinned)
            };
            app.borrow().send(command);
        }
        ID_MUTE_VOICE => {
            let selected = app.borrow().selected().map(Item::target);
            let Some(target) = selected else {
                app.borrow_mut().say("Select a conversation first.");
                return;
            };
            let muted = app.borrow().selected_voice_muted();
            app.borrow().send(Command::SetVoiceMuted(target, !muted));
        }
        ID_WHO_HEARS | ID_MUTE => {
            let selected = app.borrow().selected().map(Item::target);
            let Some(target) = selected else {
                app.borrow_mut().say("Select a conversation first.");
                return;
            };
            if id == ID_WHO_HEARS {
                app.borrow().send(Command::WhoCanHear(target));
            } else {
                let muted = app.borrow().selected_muted();
                app.borrow().send(Command::SetMuted(target, !muted));
            }
        }
        ID_INVISIBLE => app.borrow().set_availability(Availability::Invisible),
        // The message field, under the history: Ctrl+M goes to it; a
        // reply in the history's menu goes to it to answer that message.
        ID_MESSAGE | ID_H_REPLY => {
            let mut a = app.borrow_mut();
            if a.selected().is_none() {
                a.say("Select a conversation first.");
                return;
            }
            if id == ID_H_REPLY
                && let (Some(to), Some(item)) = (a.history_of.clone(), a.selected_history())
            {
                a.replying = Some((to, item));
            }
            a.refresh_conversation_controls();
            a.w.message.set_focus();
        }
        ID_SEND_MESSAGE => {
            let mut a = app.borrow_mut();
            let text = a.w.message.get_value().trim().to_string();
            if text.is_empty() {
                a.say("Write the message first.");
                return;
            }
            let (to, reply_to) = match a.replying.take() {
                Some((to, item)) => (Some(to), Some(item.id)),
                None => (a.selected().map(Item::target), None),
            };
            let Some(to) = to else {
                a.say("Select a conversation first.");
                return;
            };
            a.w.message.clear();
            a.send(Command::SendMessage { to, text, reply_to });
            a.refresh_conversation_controls();
        }
        ID_MESSAGE_EMOJI => {
            if let Some(found) = compose::pick(&frame) {
                app.borrow().w.message.write_text(&found);
            }
            app.borrow().w.message.set_focus();
        }
        ID_H_ORIGINAL => app.borrow_mut().go_to_original(),
        ID_MOTD => {
            let mut a = app.borrow_mut();
            if a.logged_in() {
                a.send(Command::Motd);
            } else {
                a.say("Log in first.");
            }
        }
        ID_MARK_ALL => app.borrow().send(Command::MarkRead(None)),
        ID_UNDO_MARK => app.borrow().send(Command::UndoMark),
        ID_NUDGE | ID_PLAY_MISSED | ID_CLEAR_HISTORY | ID_MARK_READ | ID_MARK_UNREAD => {
            let selected = app.borrow().selected().map(Item::target);
            let Some(target) = selected else {
                app.borrow_mut().say("Select a conversation first.");
                return;
            };
            match id {
                ID_NUDGE => app.borrow().send(Command::Nudge(target)),
                ID_PLAY_MISSED => app.borrow().send(Command::PlayMissed(target)),
                ID_MARK_READ => app.borrow().send(Command::MarkRead(Some(target))),
                ID_MARK_UNREAD => app.borrow().send(Command::MarkUnread {
                    conversation: target,
                    id: None,
                }),
                _ => {
                    let question = format!(
                        "Delete the history of {} from this computer? What the server still keeps can be fetched again.",
                        engine::target_name(&target)
                    );
                    if confirm(&frame, &question, "Clear history") {
                        app.borrow().send(Command::ClearHistory(Some(target)));
                    }
                }
            }
        }
        ID_PLAY_AGAIN => app.borrow().send(Command::PlayAgain),
        ID_STOP_PLAYING => app.borrow().send(Command::StopPlaying),
        ID_READ_UNREAD => {
            let mut a = app.borrow_mut();
            match a.last_unread.take() {
                Some(line) => a.say(&line),
                None => a.say("No unread messages."),
            }
        }
        ID_CLEAR_ALL_HISTORY => {
            if confirm(
                &frame,
                "Delete the history of every conversation from this computer?",
                "Clear all history",
            ) {
                app.borrow().send(Command::ClearHistory(None));
            }
        }
        ID_H_PLAY | ID_H_COPY | ID_H_HEARD | ID_H_UNREAD | ID_H_REACT | ID_H_DELETE
        | ID_H_DELETE_ALL | ID_H_REPORT => history_command(app, &frame, id),
        ID_TALK_KEY => choose_talk_key(app),
        ID_ABOUT_SERVER => {
            let address = app.borrow().address.clone();
            if address.is_empty() {
                app.borrow_mut().say("Log in first.");
            } else {
                account::about_server_dialog(&frame, address);
            }
        }
        ID_ABOUT => {
            MessageDialog::builder(&frame, &about_text(), "About Hermod")
                .with_style(MessageDialogStyle::OK)
                .build()
                .show_modal();
        }
        ID_KEYS => {
            let help = format!(
                "Hold {}, to talk to the selected conversation, and let go to stop. File, Settings, Talking changes it, and sets a global push-to-talk key that works from any app.\n{KEYS_HELP}",
                talk_key_name(app.borrow().talk_key)
            );
            MessageDialog::builder(&frame, &keys::text(&help), "Keys")
                .with_style(MessageDialogStyle::OK)
                .build()
                .show_modal();
        }
        ID_ADMIN_SIGNUPS | ID_ADMIN_SETTINGS | ID_ADMIN_ACCOUNTS | ID_ADMIN_BOTS
        | ID_ADMIN_PAGE | ID_ADMIN_ADMINS => admin_action(app, id),
        ID_ADMIN_REPORTS => staff::reports_dialog(app),
        ID_ADMIN_CHANNELS => staff::channels_dialog(app),
        ID_ADMIN_BLOCKED => staff::blocked_dialog(app),
        ID_CH_SETTINGS => staff::channel_settings_dialog(app),
        ID_REPORT_PERSON => staff::report_from_selection(app),
        ID_REPORT_CHANNEL => staff::report_channel(app),
        ID_SENT_REPORTS | ID_REPORT_DRAFTS => {
            settings::account_dialog_at(app, settings::account_page::REPORTS)
        }
        ID_CH_REPORTS => staff::channel_reports_dialog(app),
        ID_ADMIN_ANNOUNCE => {
            if let Some(text) = ask(
                &frame,
                "Announcement to everyone on the server:",
                "Announcement",
            ) {
                app.borrow()
                    .send_msg(ClientMessage::Admin(AdminRequest::Announce { text }));
            }
        }
        ID_ADMIN_PAIR => {
            let question = "A pairing ticket lets one other server pair with this one: each \
                goes on the other's allow list. How many minutes should the ticket last, \
                from 1 to 1440?";
            let Some(typed) = ask_with(&frame, question, "Pair with another server", "30") else {
                return;
            };
            match typed.trim().parse::<u32>() {
                Ok(minutes) => app.borrow().send(Command::PairTicket {
                    minutes: Some(minutes),
                }),
                Err(_) => app.borrow_mut().say(&format!(
                    "{} is not a number of minutes. Nothing changed.",
                    typed.trim()
                )),
            }
        }
        ID_ADMIN_RESTART => {
            let question = "Restart the server in how long? For example 5m, 1h30m or 90s. \
                Type off to cancel a planned restart:";
            let Some(wait) = ask_with(&frame, question, "Schedule a restart", "5m") else {
                return;
            };
            let wait = wait.trim();
            let request = if matches!(wait.to_lowercase().as_str(), "off" | "cancel") {
                AdminRequest::CancelRestart
            } else if let Some(seconds) = commands::wait_seconds(wait) {
                let Some(reason) = ask_with(
                    &frame,
                    "Reason, shown to everyone (optional, not end-to-end encrypted):",
                    "Schedule a restart",
                    "",
                ) else {
                    return;
                };
                let reason = reason.trim();
                AdminRequest::PlanRestart {
                    seconds,
                    reason: (!reason.is_empty()).then(|| reason.to_string()),
                }
            } else {
                app.borrow_mut().say(&format!(
                    "{wait} is not a valid time: try 5m, 1h30m or 90s, or off."
                ));
                return;
            };
            app.borrow().send_msg(ClientMessage::Admin(request));
        }
        ID_ADMIN_EMAIL => account::request_mail_settings(app),
        ID_ADMIN_MOTD => {
            let question =
                "Message of the day, shown to everyone as they log in. Leave it empty for none:";
            if let Some(text) = ask_with(&frame, question, "Message of the day", "") {
                let motd = (!text.is_empty()).then_some(text);
                app.borrow()
                    .send_msg(ClientMessage::Admin(AdminRequest::SetMotd { motd }));
            }
        }
        ID_SETTINGS_OUTPUT => settings::settings_dialog_at(app, 2),
        ID_SORT_SHOW => sort_show_menu(app),
        ID_SHOW_ALL => app.borrow_mut().set_show(Show::All),
        ID_SHOW_ONLINE => app.borrow_mut().set_show(Show::Online),
        ID_SHOW_UNREAD => app.borrow_mut().set_show(Show::Unread),
        // Ctrl+U: unread only, or everyone again.
        ID_TOGGLE_UNREAD => {
            let mut a = app.borrow_mut();
            if !a.conversations.holds_conversations() {
                return;
            }
            let now = a.show[a.conversations.index()];
            a.set_show(if now == Show::Unread {
                Show::All
            } else {
                Show::Unread
            });
        }
        ID_UNREAD_FIRST => {
            let a = app.borrow();
            if !a.logged_in() {
                drop(a);
                app.borrow_mut().say("Log in first.");
                return;
            }
            a.send(Command::SetUnreadFirst(!a.unread_first));
        }
        // The device's own order starts from the account's; off follows
        // the account again. The engine says which.
        ID_SORT_HERE_ONLY => {
            let a = app.borrow();
            if !a.logged_in() {
                drop(a);
                app.borrow_mut().say("Log in first.");
                return;
            }
            a.send(Command::SetLocalSort(match a.sort_here {
                Some(_) => None,
                None => Some(a.sort),
            }));
        }
        id if (ID_SORT_ORDER..ID_SORT_ORDER + hermod_proto::SortOrder::ALL.len() as i32)
            .contains(&id) =>
        {
            let order = hermod_proto::SortOrder::ALL[(id - ID_SORT_ORDER) as usize];
            let a = app.borrow();
            if !a.logged_in() {
                drop(a);
                app.borrow_mut().say("Log in first.");
                return;
            }
            // The order that counts here changes: this device's own, if
            // it keeps one, or else the account's.
            a.send(if a.sort_here.is_some() {
                Command::SetLocalSort(Some(order))
            } else {
                Command::SetSort(order)
            });
        }
        _ => {}
    }
}

/// What a conversation section shows: a view, not a setting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    All,
    Unread,
    Online,
}

fn invitable(item: &Item) -> Option<String> {
    match item {
        Item::Contact(c) if !is_echo(&c.name) => Some(c.name.clone()),
        _ => None,
    }
}

/// Whether a conversation counts as online for Show online only: a
/// contact who is, or a channel with anyone else online in it.
fn item_online(item: &Item) -> bool {
    match item {
        Item::Contact(c) => c.online,
        Item::Channel(c) => c.online > 0,
    }
}

/// Sort and show's items, with what is in force checked: the orders,
/// then what the section shown shows, then whose order it is.
fn sort_show_items(app: &App) -> Menu {
    let order = app.sort_here.unwrap_or(app.sort);
    let mut menu = Menu::builder();
    let letters = [
        "In the order &added",
        "By &name",
        "&Online first, then by name",
        "Most &recent first",
    ];
    for (i, o) in hermod_proto::SortOrder::ALL.iter().enumerate() {
        let label = match o {
            hermod_proto::SortOrder::Added => letters[0],
            hermod_proto::SortOrder::Name => letters[1],
            hermod_proto::SortOrder::OnlineFirst => letters[2],
            hermod_proto::SortOrder::Recent => letters[3],
        };
        menu = menu.append_radio_item(
            ID_SORT_ORDER + i as i32,
            label,
            "Sort the lists this way; pinned ones stay first",
        );
    }
    let menu = menu
        .append_check_item(
            ID_UNREAD_FIRST,
            "&Unread first",
            "After the pinned ones, the conversations with anything unread or missed come first",
        )
        .append_separator()
        .append_radio_item(ID_SHOW_ALL, "Show &all", "Every conversation in this section")
        .append_radio_item(
            ID_SHOW_UNREAD,
            "Show unrea&d only\tCtrl+U",
            "Only the conversations with anything unread or missed, in this section, until Hermod starts again",
        )
        .append_radio_item(
            ID_SHOW_ONLINE,
            "Show onl&ine only",
            "Only the contacts online, and the channels with anyone online, in this section, until Hermod starts again",
        )
        .append_separator()
        .append_check_item(
            ID_SORT_HERE_ONLY,
            "Use this order on this &device only",
            "Off: the order goes to every device of your account",
        )
        .build();
    for (i, o) in hermod_proto::SortOrder::ALL.iter().enumerate() {
        menu.check_item(ID_SORT_ORDER + i as i32, *o == order);
    }
    let show = app.show[app.conversations.index()];
    menu.check_item(ID_UNREAD_FIRST, app.unread_first);
    menu.check_item(ID_SHOW_ALL, show == Show::All);
    menu.check_item(ID_SHOW_UNREAD, show == Show::Unread);
    menu.check_item(ID_SHOW_ONLINE, show == Show::Online);
    menu.check_item(ID_SORT_HERE_ONLY, app.sort_here.is_some());
    menu
}

/// Sort and show (Ctrl+J, its button, the list's menu): a menu at the
/// list of the section shown.
fn sort_show_menu(app: &Shared) {
    let (frame, mut menu) = {
        let a = app.borrow();
        if !a.conversations.holds_conversations() {
            return;
        }
        (a.w.frame, sort_show_items(&a))
    };
    frame.popup_menu(&mut menu, None);
}

/// A Channel menu command for the selected channel.
fn channel_command(app: &Shared, id: i32) {
    let selected = app.borrow().selected().cloned();
    let Some(Item::Channel(c)) = selected else {
        app.borrow_mut().say("Select a channel first.");
        return;
    };
    let frame = app.borrow().w.frame;
    moderate_command(app, &frame, &c.name, id);
}

fn can_edit_welcome(level: Option<Level>) -> bool {
    level >= Some(Level::Admin)
}

fn welcome_change(current: &str, answer: Option<String>) -> Option<Moderate> {
    answer.filter(|text| text != current).map(Moderate::Welcome)
}

fn edit_welcome(app: &Shared, session: u64, channel: &str, current: Option<String>) {
    let (frame, dialog) = {
        let mut a = app.borrow_mut();
        if a.session != session {
            return;
        }
        let Some((name, from_settings)) = a.welcome_request.as_ref() else {
            return;
        };
        if hermod_proto::channel_key(name) != hermod_proto::channel_key(channel) {
            return;
        }
        let from_settings = *from_settings;
        a.welcome_request = None;
        let parent = if from_settings {
            let Some(view) = a.channel_view.as_ref().filter(|v| {
                hermod_proto::channel_key(&v.channel) == hermod_proto::channel_key(channel)
            }) else {
                return;
            };
            Some(view.dialog)
        } else {
            if !matches!(a.selected(),Some(Item::Channel(c)) if hermod_proto::channel_key(&c.name)==hermod_proto::channel_key(channel) && can_edit_welcome(c.level))
            {
                return;
            }
            None
        };
        (a.w.frame, parent)
    };
    let Some(text) = current else {
        app.borrow_mut().say("The welcome message is not ready to edit. Check your channel role and connection, then try again.");
        return;
    };
    let parent: &dyn WxWidget = match &dialog {
        Some(d) => d,
        None => &frame,
    };
    let answer = ask_with(
        parent,
        &format!("What people joining {channel} are shown. Clear the text to remove the message."),
        "Edit welcome message",
        &text,
    );
    if let Some(what) = welcome_change(&text, answer)
        && app.borrow().session == session
    {
        app.borrow().send(Command::Moderate {
            channel: channel.into(),
            what,
        });
    }
}

/// A channel staff command for `channel`, asking over `parent` for what
/// it needs: from the Channel menu, or the Channel settings dialog.
fn moderate_command(app: &Shared, parent: &dyn WxWidget, channel: &str, id: i32) {
    let channel = channel.to_string();
    let frame = parent;
    let person = |question: &str, title: &str| {
        if id == ID_CH_UNBAN {
            ask(frame, question, title)
        } else {
            let identity = if id == ID_CH_KICK_KEY {
                staff::Identity::Address
            } else {
                staff::Identity::Name
            };
            staff::pick_person(app, frame, Some(&channel), question, title, identity)
        }
    };
    if id == ID_CH_NEWCOMERS {
        // Only what changed goes into the rules.
        let now = app
            .borrow()
            .all_items
            .iter()
            .flatten()
            .find_map(|i| match i {
                Item::Channel(c)
                    if hermod_proto::channel_key(&c.name)
                        == hermod_proto::channel_key(&channel) =>
                {
                    Some((c.newcomer_history, c.guest_history))
                }
                _ => None,
            });
        let (was, guests) = now.unwrap_or_default();
        let was = was.unwrap_or(NewcomerHistory::None);
        if let Some((chosen, guest)) = newcomers::ask(frame, &channel, was, guests) {
            if chosen != was {
                app.borrow().send(Command::Moderate {
                    channel: channel.clone(),
                    what: Moderate::NewcomerHistory(chosen),
                });
            }
            if guest != guests {
                app.borrow().send(Command::Moderate {
                    channel,
                    what: Moderate::GuestHistory(guest),
                });
            }
        }
        return;
    }
    let what = match id {
        ID_CH_INFO => Some(Moderate::Show),
        ID_CH_LIMIT => ask(
            frame,
            &format!("Talk time limit in {channel}, in seconds. 0 uses the server's limit."),
            "Talk time limit",
        )
        .and_then(|t| match t.trim().parse::<u32>() {
            Ok(n) => Some(Moderate::TalkLimit(n)),
            Err(_) => {
                app.borrow_mut().say("That is not a number of seconds.");
                None
            }
        }),
        ID_CH_KICK => person(
            &format!("Who to kick from {channel}? They can rejoin."),
            "Kick",
        )
        .map(Moderate::Kick),
        // Asked about before it is done: every member's device changes
        // keys.
        ID_CH_KICK_KEY => person(
            &format!(
                "Who to kick from {channel} with a change of its key?"
            ),
            "Kick and change key",
        )
        .filter(|who| {
            confirm(
                frame,
                &hermod_core::commands::kick_key_question(who.trim(), &channel),
                "Kick and change key",
            )
        })
        .map(Moderate::KickRekey),
        ID_CH_BAN => person(
            &format!(
                "Who to ban from {channel}? For everyone on a server, an at sign and its domain, like @example.org."
            ),
            "Ban",
        )
        .map(Moderate::Ban),
        ID_CH_UNBAN => {
            person(
                &format!(
                    "Who to unban from {channel}? Type a name, like kim, or kim@example.org for another server. Use @example.org for the whole server."
                ),
                "Unban",
            )
            .map(Moderate::Unban)
        }
        ID_CH_LISTENER => person(
            &format!(
                "Who to make a Listener in {channel}? They hear and read there, and cannot talk, write or react."
            ),
            "Make someone a Listener",
        )
        .map(|who| Moderate::Listener(who, true)),
        ID_CH_UNLISTENER => person(
            &format!(
                "Which Listener to make a full member of {channel} again? They can talk, write and react there."
            ),
            "Make a Listener a full member",
        )
        .map(|who| Moderate::Listener(who, false)),
        ID_CH_KEEP_GUEST => person(
            &format!(
                "Which guest to make a member of {channel}? Their guest pass no longer ends."
            ),
            "Make a guest a member",
        )
        .map(Moderate::KeepGuest),
        ID_CH_ALLOW_SERVER => ask(
            frame,
            &format!(
                "Which server may people in {channel} be on? Its domain, like example.org. If {channel} has no list of servers yet, this starts one, with the channel's own server, yours and its staff's: people on any other server are removed and cannot rejoin."
            ),
            "Allow a server",
        )
        .map(Moderate::AllowServer),
        ID_CH_REMOVE_SERVER => ask(
            frame,
            &format!(
                "Which server to take off {channel}'s list of servers? Its domain, like example.org. People on it are removed and cannot rejoin."
            ),
            "Take a server off the list",
        )
        .map(Moderate::RemoveServer),
        ID_CH_ANY_SERVER => confirm(
            frame,
            &format!(
                "Delete {channel}'s list of servers? People on any server can then join it."
            ),
            "Allow any server",
        )
        .then_some(Moderate::AnyServer),
        ID_CH_KEEP => {
            let (now, most) = {
                let a = app.borrow();
                let target = Target::Channel(channel.clone());
                (
                    a.retention.get(&target).copied().unwrap_or(Retention::ANY),
                    a.keep.1,
                )
            };
            retention_dialog(frame, &channel, now, most).map(Moderate::History)
        }
        ID_CH_QUALITY => {
            // Only the qualities the channel's server allows are offered.
            let most = app
                .borrow()
                .all_items
                .iter()
                .flatten()
                .find_map(|i| match i {
                    Item::Channel(c) if c.name == channel => c.most_quality,
                    _ => None,
                })
                .unwrap_or(VoiceQuality::Uhq);
            quality_dialog(frame, &channel, most).map(Moderate::Quality)
        }
        ID_CH_TAKE_REPORTS => choose(
            frame,
            &format!(
                "A member who reports someone in {channel} to their server can send the same words to {channel}'s Admins too. Whether {channel} takes these reports:"
            ),
            "Reports to the Admins",
            &[
                format!("Members can send reports to {channel}'s Admins"),
                format!("{channel} takes no reports to its Admins"),
            ],
            0,
        )
        .map(|chosen| Moderate::Reports(chosen == 0)),
        ID_CH_MEMBER_INVITES => choose(
            frame,
            &format!(
                "Who can invite people to {channel}, with an invite link or an invitation. Links that members made before keep working until they end or are revoked:"
            ),
            "Who can invite",
            &[
                format!("Any member of {channel}"),
                format!("Only {channel}'s Owners, Admins and Moderators"),
            ],
            0,
        )
        .map(|chosen| Moderate::MemberInvites(chosen == 0)),
        ID_CH_ASK_TO_JOIN => choose(
            frame,
            &format!(
                "Whether people who see {channel} on the public list can ask to join it. Its Admins and Owners see each request, and let the person in or decline:"
            ),
            "Requests to join",
            &[
                format!("People can ask to join {channel}"),
                format!("{channel} takes no requests to join"),
            ],
            0,
        )
        .map(|chosen| Moderate::JoinRequests(chosen == 0)),
        // Empty for no description; cancelling lists nothing.
        ID_CH_LIST => ask_with(
            frame,
            &format!(
                "{} A short description for the list, up to 200 characters. Leave it empty for none:",
                hermod_core::engine::listing_notice(&channel)
            ),
            "Put on the public list",
            "",
        )
        .map(|description| Moderate::List {
            description: Some(description).filter(|d| !d.trim().is_empty()),
        }),
        ID_CH_UNLIST => confirm(
            frame,
            &format!(
                "Take {channel} off the public list? Requests to join it that wait are dropped."
            ),
            "Take off the public list",
        )
        .then_some(Moderate::Unlist),
        ID_CH_WELCOME => {
            // Refresh the verified text for every edit, including a
            // second edit while the settings dialog is still open.
            let mut a=app.borrow_mut();
            let from_settings=a.channel_view.is_some();
            a.welcome_request=Some((channel.clone(),from_settings));
            a.send(Command::ChannelStaff(channel));
            return;
        }
        ID_CH_OPEN_SERVERS => {
            // The server it is on, which its new address names.
            let domain = app.borrow().all_items.iter().flatten().find_map(|i| match i {
                Item::Channel(c)
                    if hermod_proto::channel_key(&c.name)
                        == hermod_proto::channel_key(&channel) =>
                {
                    c.on.clone()
                }
                _ => None,
            });
            domain.and_then(|domain| {
                confirm(
                    frame,
                    &hermod_core::commands::open_question(&channel, &domain),
                    "Open to other servers",
                )
                .then_some(Moderate::OpenToServers)
            })
        }
        ID_CH_CLOSE => confirm(frame, &delete_question(&channel), "Delete channel")
            .then_some(Moderate::Close),
        _ => None,
    };
    if let Some(what) = what {
        app.borrow().send(Command::Moderate { channel, what });
    }
}

/// A channel's voice quality rule: any, or the lowest and then the
/// highest allowed, of those up to `most`, the highest its server
/// allows. `None` when cancelled.
fn quality_dialog(
    frame: &dyn WxWidget,
    name: &str,
    most: VoiceQuality,
) -> Option<Option<QualityRange>> {
    let words = |q: &VoiceQuality| hermod_core::audio_settings::quality_words(*q).to_string();
    let allowed: Vec<VoiceQuality> = VoiceQuality::ALL
        .into_iter()
        .filter(|q| *q <= most)
        .collect();
    let mut choices = vec![if most < VoiceQuality::Uhq {
        "Any quality the server allows: each member's own choice".to_string()
    } else {
        "Any quality: each member's own choice".to_string()
    }];
    choices.extend(allowed.iter().map(words));
    let lowest = choose(
        frame,
        &format!("Lowest voice quality members send in {name}. Their apps follow it."),
        "Voice quality",
        &choices,
        0,
    )?;
    let lowest = match lowest.checked_sub(1) {
        None => return Some(None),
        Some(i) => allowed[i],
    };
    let higher: Vec<VoiceQuality> = allowed.into_iter().filter(|q| *q >= lowest).collect();
    let names: Vec<String> = higher.iter().map(words).collect();
    let highest = choose(
        frame,
        &format!("Highest voice quality members send in {name}."),
        "Voice quality",
        &names,
        names.len() - 1,
    )?;
    Some(Some(QualityRange {
        lowest,
        highest: higher[highest],
    }))
}

/// Asks a channel's **Keep on the server for**, starting on what it is
/// `now`, offering only what the server keeps at most.
fn retention_dialog(
    frame: &dyn WxWidget,
    name: &str,
    now: Retention,
    most: Retention,
) -> Option<Retention> {
    let (labels, values, at) = settings::keep_offer(now, most);
    let question = format!(
        "How long the server keeps {name}'s messages and voice messages for members who are away. Each member's own Keep on the server for still applies."
    );
    let i = choose(frame, &question, "Keep on the server for", &labels, at)?;
    values.get(i).copied().flatten()
}

/// A command from the history list's menu, for its selected item.
fn history_command(app: &Shared, frame: &Frame, id: i32) {
    let (item, conversation) = {
        let a = app.borrow();
        (a.selected_history(), a.history_of.clone())
    };
    let (Some(item), Some(conversation)) = (item, conversation) else {
        app.borrow_mut()
            .say("Select an item in the history list first.");
        return;
    };
    match id {
        ID_H_PLAY => match item.kind {
            ItemKind::Voice { .. } => app.borrow().send(Command::PlayItem {
                conversation,
                id: item.id,
            }),
            ItemKind::Text { .. } => action(app, ID_H_REPLY),
        },
        ID_H_REACT => {
            let mine = |emoji: &str| item.reactions.iter().any(|r| r.own && r.emoji == emoji);
            let mut rows: Vec<String> = REACTIONS
                .iter()
                .map(|(emoji, meaning)| {
                    if mine(emoji) {
                        format!("{emoji} {meaning}, yours: remove it")
                    } else {
                        format!("{emoji} {meaning}")
                    }
                })
                .collect();
            rows.push("Find another emoji...".into());
            let Some(i) = choose(frame, "React with:", "React", &rows, 0) else {
                return;
            };
            let emoji = match REACTIONS.get(i) {
                Some((emoji, _)) => emoji.to_string(),
                None => match compose::pick(frame) {
                    Some(text) => text,
                    None => return,
                },
            };
            let on = !mine(&emoji);
            app.borrow().send(Command::React {
                conversation,
                id: item.id,
                emoji,
                on,
            });
        }
        ID_H_COPY => {
            let text = match &item.kind {
                ItemKind::Text { text } => text.clone(),
                ItemKind::Voice { .. } => item.line(),
            };
            Clipboard::get().set_text(&text);
            app.borrow_mut().say("Copied.");
        }
        ID_H_HEARD => {
            if let ItemKind::Voice { heard, .. } = item.kind {
                app.borrow().send(Command::MarkHeard {
                    conversation,
                    id: item.id,
                    heard: !heard,
                });
            }
        }
        ID_H_UNREAD => app.borrow().send(Command::MarkUnread {
            conversation,
            id: Some(item.id),
        }),
        ID_H_REPORT => staff::report_item(app, &item, conversation),
        ID_H_DELETE => app.borrow().send(Command::DeleteItem {
            conversation,
            id: item.id,
            everywhere: false,
        }),
        ID_H_DELETE_ALL
            if confirm(
                frame,
                "Delete this for everyone? The server deletes it, and others' devices stop showing it.",
                "Delete for everyone",
            ) =>
        {
            app.borrow().send(Command::DeleteItem {
                conversation,
                id: item.id,
                everywhere: true,
            });
        }
        _ => {}
    }
}

/// The selected conversation's menu.
fn conversation_menu(app: &Shared) {
    let (frame, item) = {
        let a = app.borrow();
        (a.w.frame, a.selected().cloned())
    };
    let Some(item) = item else {
        return;
    };
    let (muted, voice_muted, pinned) = match &item {
        Item::Channel(c) => (c.muted, c.voice_muted, c.is_pinned()),
        Item::Contact(c) => (c.muted, c.voice_muted, c.is_pinned()),
    };
    let mut menu = Menu::builder()
        .append_item(ID_TALK, "&Talk\tCtrl+T", "Talk to this conversation")
        .append_item(
            ID_MESSAGE,
            &keys::accel("Write a &message\tCtrl+M"),
            "Send a text message",
        )
        .append_item(
            ID_PLAY_MISSED,
            "&Play missed voice messages\tCtrl+P",
            "Play what you missed",
        )
        .append_item(
            ID_MARK_READ,
            "Mark as rea&d and heard",
            "Everything waiting here is read and heard, on all your devices",
        )
        .append_item(
            ID_MARK_UNREAD,
            "Mark as u&nread",
            "The newest message here waits to be read again, on all your devices",
        )
        .append_separator()
        .append_item(
            ID_WHO_HEARS,
            "Who can &hear\tCtrl+Shift+W",
            "Everyone who can hear this conversation, verified or not",
        )
        .append_item(
            ID_MUTE,
            if muted {
                "Unmut&e notifications\tCtrl+Shift+U"
            } else {
                "Mut&e notifications\tCtrl+Shift+U"
            },
            if matches!(item, Item::Contact(_)) {
                "Their messages and nudges make no sound and are not spoken"
            } else {
                "Its messages and nudges make no sound and are not spoken"
            },
        )
        .append_item(
            ID_MUTE_VOICE,
            if voice_muted {
                "Unmute v&oice"
            } else {
                "Mute v&oice"
            },
            if matches!(item, Item::Contact(_)) {
                "Their voice is not heard anywhere, channels included"
            } else {
                "Nobody in this channel is heard"
            },
        )
        .append_item(
            ID_PIN,
            if pinned {
                "U&npin\tCtrl+Shift+T"
            } else {
                "Pi&n to the top\tCtrl+Shift+T"
            },
            "Keep it at the top of the list",
        )
        .append_item(
            ID_SORT_SHOW,
            "Sort and sho&w...\tCtrl+J",
            "How the lists are sorted, and whether this section shows only who is online",
        )
        .append_item(
            ID_CONVERSATION_SWITCHES,
            "Conversation settin&gs...\tCtrl+Shift+G",
            "Pin, notifications, voice, volume and read aloud, on every device or only this one",
        );
    if let Item::Contact(c) = &item
        && !is_echo(&c.name)
    {
        menu = menu.append_item(
            ID_VERIFY,
            "&Verify...\tCtrl+Shift+V",
            "Compare safety words",
        );
    }
    if !matches!(&item, Item::Contact(c) if is_echo(&c.name)) {
        menu = menu.append_item(
            ID_REPORT_PERSON,
            if matches!(item, Item::Contact(_)) {
                "Report to the server'&s Admins..."
            } else {
                "Report someone to the server'&s Admins..."
            },
            "Show the server's Admins what someone did",
        );
    }
    if let Item::Channel(c) = &item {
        menu = menu.append_item(
            ID_CH_CONNECT,
            if c.disconnected {
                "Connect &again"
            } else {
                "&Disconnect"
            },
            if c.disconnected {
                "Open this channel again on all your devices; what was said meanwhile comes from its history"
            } else {
                "Nothing comes from this channel on any of your devices, and you stay a member"
            },
        );
    }
    if matches!(item, Item::Channel(_)) {
        menu = menu.append_item(
            ID_REPORT_CHANNEL,
            "Report this &channel to the server's Admins...",
            "Show the server's Admins what this channel is",
        );
    }
    if let Item::Channel(c) = &item
        && c.level.is_some()
    {
        menu = menu.append_item(
            ID_CH_REPORTS,
            &format!("Reports a&bout {}...", c.name),
            "The reports members sent to this channel's Admins",
        );
    }
    menu = menu.append_separator().append_item(
        ID_REMOVE,
        if matches!(item, Item::Channel(_)) {
            "&Leave channel...\tCtrl+D"
        } else {
            "&Remove contact...\tCtrl+D"
        },
        if matches!(item, Item::Channel(_)) {
            "Leave this channel"
        } else {
            "Remove this contact"
        },
    );
    let mut menu = menu.build();
    frame.popup_menu(&mut menu, None);
}

/// The history list's menu, for the item selected in it.
fn history_menu(app: &Shared) {
    let (frame, item, staff) = {
        let a = app.borrow();
        (a.w.frame, a.selected_history(), a.history_staff())
    };
    let Some(item) = item else {
        return;
    };
    let mut menu = Menu::builder();
    match &item.kind {
        ItemKind::Voice { heard, .. } => {
            menu = menu
                .append_item(ID_H_PLAY, "&Play\tEnter", "Play this voice message")
                .append_item(ID_STOP_PLAYING, "&Stop playing\tEscape", "Stop playing")
                .append_item(
                    ID_H_REPLY,
                    "Reply in te&xt",
                    "Write a message that answers this voice message",
                )
                .append_item(
                    ID_H_HEARD,
                    if *heard {
                        "Mark &unheard"
                    } else {
                        "Mark &heard"
                    },
                    "Whether it counts as missed",
                );
        }
        ItemKind::Text { .. } => {
            menu = menu
                .append_item(
                    ID_H_REPLY,
                    "&Reply\tEnter",
                    "Write a message that answers this one",
                )
                .append_item(ID_H_COPY, "&Copy text", "Copy the message");
        }
    }
    if !item.own && item.seq > 0 {
        menu = menu.append_item(
            ID_H_UNREAD,
            "Mark as u&nread from here",
            "This and what came after it wait again, on all your devices",
        );
    }
    if item.reply.is_some() {
        menu = menu.append_item(
            ID_H_ORIGINAL,
            "Go to the &original\tCtrl+O",
            "Select the message this one answers",
        );
    }
    menu = menu
        .append_item(
            ID_H_REACT,
            "Re&act...",
            "React with an emoji, or remove your reaction",
        )
        .append_item(ID_TALK, "Reply by &talking", "Talk to this conversation")
        .append_separator()
        .append_item(
            ID_H_DELETE,
            "&Delete from this computer",
            "Deletes it from this computer only",
        );
    if !item.own {
        // P plays a voice message; R replies to a message.
        let label = match item.kind {
            ItemKind::Voice { .. } => format!("&Report {}...", item.name),
            ItemKind::Text { .. } => format!("Re&port {}...", item.name),
        };
        menu = menu.append_item(
            ID_H_REPORT,
            &label,
            "Show this to your server's Admins: you choose what is sent, and read it first",
        );
    }
    if item.seq > 0 && (item.own || staff) {
        menu = menu.append_item(
            ID_H_DELETE_ALL,
            "Delete for &everyone...",
            "The server deletes it too",
        );
    }
    menu = menu.append_item(
        ID_CLEAR_HISTORY,
        "C&lear this conversation's history...",
        "Delete its history from this computer",
    );
    let mut menu = menu.build();
    frame.popup_menu(&mut menu, None);
}

/// This device has no account keys yet: link it, restore them with the
/// recovery key, or start over.
fn needs_link_dialog(app: &Shared, code: &str) {
    let frame = app.borrow().w.frame;
    let (a, b) = code.split_at(code.len() / 2);
    // A message box, so screen readers read all of it when it opens; text
    // spoken by the app could be cut off by the focus moving.
    let text = format!(
        "This device is not linked to your account yet, so it cannot join conversations. Echo works meanwhile.

To link it from a device where you already use Hermod, choose File, Link a device there, and type {a} {b}. Then choose Cancel here.

Or restore your account's keys with your recovery key, or start over with new keys."
    );
    let dialog = MessageDialog::builder(&frame, &text, "Link this device")
        .with_style(
            MessageDialogStyle::YesNo
                | MessageDialogStyle::Cancel
                | MessageDialogStyle::CancelDefault
                | MessageDialogStyle::IconInformation,
        )
        .build();
    dialog.set_yes_no_labels("&Restore with recovery key", "&Start over");
    match dialog.show_modal() {
        ID_YES => {
            let Some(key) = private_prompt(
                &frame,
                "Type your recovery key: the twelve words, in order, with spaces between them.",
                "Restore with recovery key",
            ) else {
                return;
            };
            app.borrow().send(Command::Recover(key.into()));
        }
        ID_NO => {
            let question = "Start over with new keys? Your other devices are unlinked, your contacts see that your keys changed, and your saved lists start empty. If you have your recovery key, restore with it instead.";
            if confirm(&frame, question, "Start over") {
                app.borrow().send(Command::StartOver);
            }
        }
        _ => {}
    }
}

/// Help, Save a diagnostic report: asks where, then writes the zip there.
/// Nothing is sent anywhere.
fn save_report(app: &Shared) {
    let frame = app.borrow().w.frame;
    let dialog = FileDialog::builder(&frame)
        .with_message("Save a diagnostic report")
        .with_default_file("hermod-report.zip")
        .with_wildcard("Zip files (*.zip)|*.zip")
        .with_style(FileDialogStyle::Save | FileDialogStyle::OverwritePrompt)
        .build();
    if dialog.show_modal() != ID_OK {
        return;
    }
    let Some(path) = dialog.get_path() else {
        return;
    };
    let settings = app.borrow().report_settings();
    let said = match hermod_core::report::write(std::path::Path::new(&path), "Hermod", &settings) {
        Ok(said) => said,
        Err(e) => format!("Could not save the diagnostic report: {e:#}."),
    };
    app.borrow_mut().say(&said);
}

/// Shown once at the start after a crash: says so, with a button that
/// opens the folder the crash report is in.
fn crash_dialog(app: &Shared) {
    let frame = app.borrow().w.frame;
    app.borrow_mut().say(hermod_core::crash::NOTICE);
    let dialog = Dialog::builder(&frame, "Hermod closed unexpectedly").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let gap = dialog.from_dip_int(GAP);
    let text = StaticText::builder(&dialog)
        .with_label(&format!(
            "{} It holds no keys, passwords, messages or addresses, and nothing was sent anywhere. If you report the problem, attach the newest file whose name starts with crash, or use Help, Save a diagnostic report.",
            hermod_core::crash::NOTICE
        ))
        .build();
    text.wrap(dialog.from_dip_int(420));
    sizer.add(&text, 0, SizerFlag::Expand | SizerFlag::All, gap);
    let row = BoxSizer::builder(Orientation::Horizontal).build();
    let open = Button::builder(&dialog)
        .with_label("&Open the log folder")
        .build();
    row.add(&open, 0, SizerFlag::All, gap / 2);
    let close = Button::builder(&dialog)
        .with_id(ID_CANCEL)
        .with_label("Close")
        .build();
    row.add(&close, 0, SizerFlag::All, gap / 2);
    sizer.add_sizer(&row, 0, SizerFlag::All, gap / 2);
    dialog.set_sizer_and_fit(sizer, true);
    dialog.centre();
    {
        let app = app.clone();
        open.on_click(move |_| action(&app, ID_LOG_FOLDER));
    }
    close.set_default();
    close.set_focus();
    dialog.show_modal();
    dialog.destroy();
}

/// Shows the safety words to compare with a contact, or a channel
/// member, and asks whether they match. A verified contact or member
/// whose keys changed gets the new keys accepted if they do.
fn safety_words_dialog(app: &Shared, contact: &str, words: &[hermod_core::engine::SafetyRow]) {
    let frame = app.borrow().w.frame;
    let changed = app.borrow().keys_changed.iter().any(|c| c == contact);
    let own = engine::domain_of(&app.borrow().address).unwrap_or_default();
    let address = staff::full_address(contact, &own);
    // Two rows, one for each account, the same and in the same order on
    // both sides.
    let rows: Vec<String> = words.iter().map(|row| row.line()).collect();
    app.borrow_mut().say(&format!(
        "Safety words with {address}, in two rows. {}.",
        rows.join(". ")
    ));
    let words = rows.join("\n\n");
    let question = if changed {
        format!(
            "{address}'s keys changed. Read both rows of words to {address}, in person or by phone, and have them read theirs. You both see the same two rows, in the same order:\n\n{words}\n\nDo they match? Yes accepts the new keys and marks {address} verified."
        )
    } else {
        format!(
            "Read both rows of words to {address}, in person or by phone, and have them read theirs. You both see the same two rows, in the same order:\n\n{words}\n\nDo they match? Yes marks {address} verified."
        )
    };
    let matched = confirm(&frame, &question, &format!("Verify {address}"));
    let a = app.borrow();
    if matched {
        if changed {
            a.send(Command::AcceptKeys(contact.to_string()));
        }
        a.send(Command::SetVerified(contact.to_string(), true));
        drop(a);
        app.borrow_mut().keys_changed.retain(|c| c != contact);
    } else {
        a.send(Command::SetVerified(contact.to_string(), false));
        drop(a);
        app.borrow_mut().say(&format!(
            "The words did not match, so {address} is not verified. If you expected them to match, someone may be listening in between."
        ));
    }
}

fn talk_key_name(code: i32) -> String {
    talk_key::check(code).unwrap_or_else(|_| "the push-to-talk key".into())
}

/// A conversation list's label: what is in it, and the talk key. The
/// screen reader reads it as the list's name.
fn list_label_text(tab: usize, code: i32) -> String {
    match Section::at(tab) {
        Some(Section::Requests) => "Requests that wait for your answer".to_string(),
        Some(Section::Reports) => "Reports that wait for the server's staff".to_string(),
        Some(section) => format!("{} (hold {} to talk)", section.title(), talk_key_name(code)),
        None => String::new(),
    }
}

/// Sets a list's rows in place where possible, so that a screen reader
/// is not thrown back to the top of the list on every update.
fn set_rows(list: &ListBox, labels: &[String]) {
    let count = list.get_count() as usize;
    for (i, label) in labels.iter().enumerate() {
        if i < count {
            if list.get_string(i as u32).as_deref() != Some(label.as_str()) {
                list.set_string(i as u32, label);
            }
        } else {
            list.append(label);
        }
    }
    for i in (labels.len()..count).rev() {
        list.delete(i as u32);
    }
}

/// The buttons under a section's list: what to do with its selected
/// row, and how to find or make a row for it.
fn buttons_of(section: Section) -> &'static [(&'static str, i32)] {
    match section {
        Section::Contacts => &[
            ("Add &contact...", ID_ADD_CONTACT),
            ("Share a contact &link...", ID_CONTACT_LINK),
            ("Re&move contact...", ID_REMOVE),
            ("S&ort and show...", ID_SORT_SHOW),
        ],
        Section::Private => &[
            ("New &private channel...", ID_NEW_PRIVATE),
            ("&Join channel...", ID_ADD_CHANNEL),
            ("In&vite someone...", ID_CH_INVITE),
            ("Who is o&nline", ID_WHO),
            ("Leave c&hannel...", ID_REMOVE),
            ("S&ort and show...", ID_SORT_SHOW),
        ],
        Section::Public => &[
            ("Fin&d public channels...", ID_PUBLIC_CHANNELS),
            ("&Join channel...", ID_ADD_CHANNEL),
            ("New &public channel...", ID_NEW_PUBLIC),
            ("Who is o&nline", ID_WHO),
            ("Leave c&hannel...", ID_REMOVE),
            ("S&ort and show...", ID_SORT_SHOW),
        ],
        Section::Local => &[
            ("Fin&d local channels...", ID_PUBLIC_CHANNELS),
            ("&Join channel...", ID_ADD_CHANNEL),
            ("New loca&l channel...", ID_NEW_LOCAL),
            ("Who is o&nline", ID_WHO),
            ("Leave c&hannel...", ID_REMOVE),
            ("S&ort and show...", ID_SORT_SHOW),
        ],
        Section::Requests => &[
            ("Answe&r...", ID_REQUEST_ANSWER),
            ("Blocke&d people and servers...", ID_BLOCKED),
        ],
        Section::Reports => &[("Open re&ports...", ID_ADMIN_REPORTS)],
    }
}

/// Asks what to do with a contact request, and does it.
fn answer_contact_request(app: &Shared, frame: &Frame, request: &ContactRequestInfo) {
    let answers = [
        "Accept".to_string(),
        "Decline".to_string(),
        "Block".to_string(),
    ];
    let question = format!(
        "Accept {}'s contact request? Declining and blocking do not tell them.",
        request.address
    );
    match choose(frame, &question, "Contact request", &answers, 0) {
        Some(0) => app
            .borrow()
            .send(Command::AddContact(request.address.clone())),
        Some(1) => app
            .borrow()
            .send(Command::DeclineContact(request.address.clone())),
        Some(_) => block_sender(app, frame, &request.address),
        None => {}
    }
}

/// Asks what to do with an invitation to a channel, and does it.
fn answer_invitation(app: &Shared, frame: &Frame, invitation: &InvitationInfo) {
    // Someone who is not a contact can be blocked from here.
    let mut answers = vec!["Join".to_string(), "Decline".to_string()];
    if !invitation.contact && !invitation.address.is_empty() {
        answers.push("Block".to_string());
    }
    let question = engine::invitation_text(invitation);
    match choose(frame, &question, "Invite", &answers, 0) {
        Some(0) => app
            .borrow()
            .send(Command::AcceptInvitation(invitation.id.clone())),
        Some(1) => app
            .borrow()
            .send(Command::DeclineInvitation(invitation.id.clone())),
        Some(_) => block_sender(app, frame, &invitation.address),
        None => {}
    }
}

/// Answers the row selected in the Requests section. Requests to join a
/// channel open that channel's own list of them.
fn answer_request(app: &Shared) {
    let frame = app.borrow().w.frame;
    let request = {
        let a = app.borrow();
        a.w.lists[REQUESTS]
            .get_selection()
            .and_then(|i| a.requests.get(i as usize).cloned())
    };
    match request {
        Some(Request::Contact(request)) => answer_contact_request(app, &frame, &request),
        Some(Request::Invitation(invitation)) => answer_invitation(app, &frame, &invitation),
        Some(Request::Join { channel }) => {
            app.borrow().send(Command::JoinRequests(channel.name));
        }
        None => app
            .borrow_mut()
            .say("Select a request in the Requests section first."),
    }
}

/// Asks for a new talk key: the next key pressed, unless it is one the
/// screen reader or moving around needs. Escape cancels.
/// Listens for the global talk key, and registers the one saved, if any.
fn start_global_keys(app: &Shared) {
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    // Under Wayland, the desktop's portal, if a key was set through it.
    #[cfg(target_os = "linux")]
    if portal_key::wayland() {
        let mut a = app.borrow_mut();
        if a.config.read_bool("portal_talk_key", false) {
            a.start_portal(false);
        }
        return;
    }
    match GlobalHotKeyManager::new() {
        Ok(manager) => {
            GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
                let pressed = event.state == HotKeyState::Pressed;
                account::soon(move |app| with_app(app, move |a| a.global_key_event(pressed)));
            }));
            app.borrow_mut().global = Some(manager);
        }
        Err(e) => tracing::info!("no global keys here: {e}"),
    }
    let mut a = app.borrow_mut();
    let hotkey = a.config.read_string("global_talk_key", "");
    let name = a.config.read_string("global_talk_key_name", "");
    if !hotkey.is_empty() {
        a.set_global_key(Some(global_key::Chosen { hotkey, name }), false);
    }
}

/// Settings, Talking, Global talk key: the next key pressed with Control,
/// Alt or Windows (or F13 to F24, Pause or Scroll Lock alone), or Clear
/// for none.
fn choose_global_key(app: &Shared) {
    #[cfg(target_os = "linux")]
    if portal_key::wayland() {
        return choose_portal_key(app);
    }
    let (frame, current) = {
        let mut a = app.borrow_mut();
        // Let go while choosing, so pressing it again reaches the dialog.
        (a.w.frame, a.pause_global_key())
    };
    let now = match &current {
        Some(c) => format!("The global push-to-talk key is {}.", c.name),
        None => "There is no global push-to-talk key.".to_string(),
    };
    let dialog = Dialog::builder(&frame, "Global push-to-talk key").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let prompt = StaticText::builder(&dialog)
        .with_label(&format!(
            "{now} It talks from any app, even with Hermod in the background. {}",
            if cfg!(target_os = "macos") {
                "Press the key you want to hold, with Command and Option, as in Command+Option+T; or F13 to F19 alone. Control+Option is VoiceOver's. Escape keeps it as it is."
            } else {
                "Press the key you want to hold, with Control, Alt or both, as in Control+Alt+T; or F13 to F24, Pause or Scroll Lock alone. Escape keeps it as it is."
            }
        ))
        .build();
    let prompt_width = dialog.from_dip_int(360);
    prompt.wrap(prompt_width);
    let border = dialog.from_dip_int(12);
    sizer.add(&prompt, 0, SizerFlag::Expand | SizerFlag::All, border);
    let row = BoxSizer::builder(Orientation::Horizontal).build();
    // No underlined letters: Alt with a letter is a key to choose here.
    let clear = Button::builder(&dialog).with_label("No global key").build();
    let cancel = Button::builder(&dialog)
        .with_id(ID_CANCEL)
        .with_label("Cancel")
        .build();
    row.add(&clear, 0, SizerFlag::All, border / 2);
    row.add(&cancel, 0, SizerFlag::All, border / 2);
    sizer.add_sizer(&row, 0, SizerFlag::AlignRight | SizerFlag::All, border / 2);
    dialog.set_sizer_and_fit(sizer, true);
    dialog.centre();

    // Some(None) is "no global key".
    let chosen = Rc::new(RefCell::new(None::<Option<global_key::Chosen>>));
    {
        let chosen = chosen.clone();
        clear.on_click(move |_| {
            *chosen.borrow_mut() = Some(None);
            dialog.end_modal(ID_OK);
        });
    }
    {
        let chosen = chosen.clone();
        let app = app.clone();
        dialog.on_char_hook(move |event| {
            let WindowEventData::Keyboard(key) = &event else {
                event.skip(true);
                return;
            };
            let Some(code) = key.get_key_code() else {
                event.skip(true);
                return;
            };
            #[cfg(not(target_os = "macos"))]
            let mods = global_key::Mods {
                ctrl: key.control_down(),
                alt: key.alt_down(),
                shift: key.shift_down(),
                win: false,
            };
            // wx calls Command Control on macOS; the real Control key is
            // only in the system's own flags.
            #[cfg(target_os = "macos")]
            let mods = global_key::Mods {
                ctrl: key
                    .get_raw_key_flags()
                    .is_some_and(|f| f & mac::CONTROL_KEY_FLAG != 0),
                alt: key.alt_down(),
                shift: key.shift_down(),
                win: key.control_down(),
            };
            let plain = !mods.ctrl && !mods.alt && !mods.win;
            // Keys that work the dialog, and modifiers on their way to a
            // combination, pass.
            if talk_key::is_modifier(code)
                || (plain
                    && matches!(
                        code,
                        WXK_ESCAPE | WXK_TAB | WXK_SPACE | WXK_RETURN | WXK_NUMPAD_ENTER
                    ))
                || (mods.alt && !mods.ctrl && code == WXK_F4)
            {
                event.skip(true);
                return;
            }
            match global_key::choose(code, mods) {
                Ok(c) => {
                    *chosen.borrow_mut() = Some(Some(c));
                    dialog.end_modal(ID_OK);
                }
                Err(reason) => {
                    prompt.set_label(&format!("{reason} Press another, or Escape."));
                    prompt.wrap(prompt_width);
                    dialog.fit();
                    with_app(&app, move |a| a.answer(reason, false));
                }
            }
        });
    }
    cancel.set_focus();
    dialog.show_modal();
    dialog.destroy();
    let picked = chosen.borrow_mut().take();
    let mut a = app.borrow_mut();
    match picked {
        Some(new) => a.set_global_key(new, true),
        // Cancelled: the one there was, back.
        None => a.set_global_key(current, false),
    }
}

/// Settings, Talking, Global talk key under Wayland: the desktop sets
/// the key, so this asks it to, or takes the key away.
#[cfg(target_os = "linux")]
fn choose_portal_key(app: &Shared) {
    let (frame, now) = {
        let a = app.borrow();
        (a.w.frame, a.global_key_name())
    };
    let now = match &now {
        Some(name) => format!("The global push-to-talk key is {name}."),
        None => "There is no global push-to-talk key.".to_string(),
    };
    let dialog = Dialog::builder(&frame, "Global push-to-talk key").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let prompt = StaticText::builder(&dialog)
        .with_label(&format!(
            "{now} It talks from any app, even with Hermod in the background. Under Wayland your desktop sets it: Set in the desktop asks it for the key, in a window of its own. If your desktop cannot, bind keys in its keyboard settings to run hermod-cli talk on when pressed and hermod-cli talk off when let go."
        ))
        .build();
    prompt.wrap(dialog.from_dip_int(360));
    let border = dialog.from_dip_int(12);
    sizer.add(&prompt, 0, SizerFlag::Expand | SizerFlag::All, border);
    let row = BoxSizer::builder(Orientation::Horizontal).build();
    let set = Button::builder(&dialog)
        .with_label("&Set in the desktop...")
        .build();
    let clear = Button::builder(&dialog)
        .with_label("&No global key")
        .build();
    let cancel = Button::builder(&dialog)
        .with_id(ID_CANCEL)
        .with_label("Cancel")
        .build();
    for b in [&set, &clear, &cancel] {
        row.add(b, 0, SizerFlag::All, border / 2);
    }
    sizer.add_sizer(&row, 0, SizerFlag::AlignRight | SizerFlag::All, border / 2);
    dialog.set_sizer_and_fit(sizer, true);
    dialog.centre();
    let picked = Rc::new(RefCell::new(None::<bool>));
    {
        let picked = picked.clone();
        set.on_click(move |_| {
            *picked.borrow_mut() = Some(true);
            dialog.end_modal(ID_OK);
        });
    }
    {
        let picked = picked.clone();
        clear.on_click(move |_| {
            *picked.borrow_mut() = Some(false);
            dialog.end_modal(ID_OK);
        });
    }
    set.set_focus();
    dialog.show_modal();
    dialog.destroy();
    let picked = picked.borrow_mut().take();
    let mut a = app.borrow_mut();
    match picked {
        Some(true) if a.portal.is_some() && a.portal_name.is_some() => {
            a.portal_asked = true;
            if let Some(portal) = &a.portal {
                portal.configure();
            }
        }
        Some(true) => a.start_portal(true),
        Some(false) => {
            a.portal = None;
            a.portal_name = None;
            a.global_held = false;
            a.config.write_bool("portal_talk_key", false);
            a.config.flush(false);
            a.say("There is no global push-to-talk key now.");
        }
        None => {}
    }
}

fn choose_talk_key(app: &Shared) {
    let (frame, current) = {
        let a = app.borrow();
        (a.w.frame, a.talk_key)
    };
    let dialog = Dialog::builder(&frame, "Push-to-talk key").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let prompt = StaticText::builder(&dialog)
        .with_label(&format!(
            "The push-to-talk key is {}. Press the key you want to hold to talk instead, or Escape to keep it.",
            talk_key_name(current)
        ))
        .build();
    // Wrapped, so a long reason makes the dialog taller, not wider than
    // the screen.
    let prompt_width = dialog.from_dip_int(360);
    prompt.wrap(prompt_width);
    let border = dialog.from_dip_int(12);
    sizer.add(&prompt, 0, SizerFlag::Expand | SizerFlag::All, border);
    let cancel = Button::builder(&dialog)
        .with_id(ID_CANCEL)
        .with_label("Cancel")
        .build();
    sizer.add(
        &cancel,
        0,
        SizerFlag::AlignRight | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom,
        border,
    );
    dialog.set_sizer_and_fit(sizer, true);
    dialog.centre();

    let chosen = Rc::new(std::cell::Cell::new(None));
    {
        let chosen = chosen.clone();
        let app = app.clone();
        dialog.on_char_hook(move |event| {
            let WindowEventData::Keyboard(key) = &event else {
                event.skip(true);
                return;
            };
            let Some(code) = key.get_key_code() else {
                event.skip(true);
                return;
            };
            let plain = !key.control_down() && !key.alt_down();
            // Keys that work the dialog: Escape, Tab, Alt+F4, and Space or
            // Enter on Cancel. A modifier alone, such as Control to quiet
            // the screen reader, is let through without a word.
            if code == WXK_ESCAPE
                || code == WXK_TAB
                || talk_key::is_modifier(code)
                || (key.alt_down() && code == WXK_F4)
                || (plain && matches!(code, WXK_SPACE | WXK_RETURN | WXK_NUMPAD_ENTER))
            {
                event.skip(true);
                return;
            }
            let result = talk_key::check(code).and_then(|name| {
                if key.control_down() || key.alt_down() {
                    Err("Control and Alt combinations cannot be the push-to-talk key. Press one key.")
                } else {
                    Ok(name)
                }
            });
            match result {
                Ok(_) => {
                    chosen.set(Some(code));
                    dialog.end_modal(ID_OK);
                }
                Err(reason) => {
                    prompt.set_label(&format!(
                        "{reason} Press another key, or Escape to keep it."
                    ));
                    prompt.wrap(prompt_width);
                    dialog.fit();
                    // Said even with announcements off: it answers a key press.
                    with_app(&app, move |a| {
                        let on = a.speech.enabled;
                        a.speech.enabled = true;
                        a.speech.say(reason);
                        a.speech.enabled = on;
                    });
                }
            }
        });
    }
    dialog.show_modal();
    dialog.destroy();

    let Some(code) = chosen.get() else {
        return;
    };
    let mut a = app.borrow_mut();
    a.talk_key = code;
    // The key is still down: its repeats must not start a turn. Its
    // release is only seen on the conversation page; Connected clears it
    // for a key chosen on the login page.
    a.key_held = a.logged_in();
    a.config.write_long("talk_key", code as i64);
    a.config.flush(false);
    for (tab, label) in a.w.list_labels.iter().enumerate() {
        label.set_label(&list_label_text(tab, code));
    }
    let name = talk_key_name(code);
    a.say(&format!("The push-to-talk key is now {name}."));
}

/// The history limits kept in the settings, or the usual ones.
fn saved_limits(config: &Config) -> hermod_core::history::Limits {
    let usual = hermod_core::history::Limits::default();
    let read = |key: &str, usual: u64| {
        u64::try_from(config.read_long(key, usual as i64))
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or(usual)
    };
    hermod_core::history::Limits {
        texts: read("history_messages", u64::from(usual.texts)) as u32,
        turns: read("history_turns", u64::from(usual.turns)) as u32,
        total_bytes: read("history_megabytes", usual.total_bytes >> 20) << 20,
    }
}

/// What the menu bar is built for: the options checked, and what this
/// account may do.
struct Menus<'a> {
    speak: bool,
    /// Talking goes to whoever talked last.
    reply_mode: bool,
    /// This account's place on the server's staff: the Admin menu, with
    /// what that role may do.
    role: Option<ServerRole>,
    /// This account's level on the selected channel's staff: Channel
    /// settings.
    channel_level: Option<Level>,
    /// The selected conversation is muted.
    muted: bool,
    /// The selected conversation's voices are muted.
    voice_muted: bool,
    /// The selected conversation is pinned here.
    pinned: bool,
    /// No voices play.
    deafened: bool,
    status: &'a Status,
    /// How the account listens to its channels.
    listening: &'a listening::Listening,
    /// The section shown: its own menu, with its keys.
    section: Section,
    /// This account may make public channels, and local ones.
    new_public: bool,
    new_local: bool,
}

/// The menu bar. Staff items are there only for what this account may do:
/// the Admin menu for the server's staff, with what their role allows,
/// and the Channel menu's Channel settings for the selected channel's
/// staff.
/// The section menu's title, with its mnemonic: none is that of
/// another menu, or of the window's own labels.
fn section_menu_title(section: Section) -> &'static str {
    match section {
        Section::Contacts => "C&ontacts",
        Section::Private => "&Private channels",
        Section::Public => "Pu&blic channels",
        Section::Local => "&Local channels",
        Section::Requests => "&Requests",
        Section::Reports => "R&eports",
    }
}

/// What the section shown offers in its own menu: its id, its label with
/// its key, and its help. Ctrl+N makes something new in each: a contact,
/// or a channel of the section's kind for those who may make one.
fn section_actions(
    section: Section,
    new_public: bool,
    new_local: bool,
) -> Vec<(i32, &'static str, &'static str)> {
    let join = (
        ID_ADD_CHANNEL,
        "&Join channel...\tCtrl+Shift+A",
        "Join an existing channel by name or link",
    );
    match section {
        Section::Contacts => vec![
            (
                ID_ADD_CONTACT,
                "&Add contact...\tCtrl+N",
                "Add a person to your contacts",
            ),
            (
                ID_CONTACT_LINK,
                "&Share a contact link...",
                "Make a link that lets its holder send you a contact request",
            ),
            (
                ID_CONTACT_LINKS,
                "Contact lin&ks...",
                "Your open contact links, to revoke",
            ),
        ],
        Section::Private => vec![
            (
                ID_NEW_PRIVATE,
                "&New private channel...\tCtrl+N",
                "Create a private channel, and invite contacts to it",
            ),
            join,
        ],
        Section::Public => [
            new_public.then_some((
                ID_NEW_PUBLIC,
                "&New public channel...\tCtrl+N",
                "Create a channel listed for anyone to find",
            )),
            Some((
                ID_PUBLIC_CHANNELS,
                "&Find public channels...\tCtrl+F",
                "The channels on your server's public list, or another server's, to join or ask to join",
            )),
            Some(join),
        ]
        .into_iter()
        .flatten()
        .collect(),
        Section::Local => [
            new_local.then_some((
                ID_NEW_LOCAL,
                "&New local channel...\tCtrl+N",
                "Create a channel listed for this server's people only",
            )),
            Some((
                ID_PUBLIC_CHANNELS,
                "&Find local channels...\tCtrl+F",
                "The channels on your server's list, to join or ask to join",
            )),
            Some(join),
        ]
        .into_iter()
        .flatten()
        .collect(),
        Section::Requests => vec![
            (
                ID_REQUEST_ANSWER,
                "&Answer...",
                "Answer the selected request",
            ),
            (
                ID_BLOCKED,
                "&Blocked people and servers...\tCtrl+B",
                "Whose contact requests and channel invites do not reach you",
            ),
        ],
        Section::Reports => vec![(
            ID_ADMIN_REPORTS,
            "&Open reports...",
            "The reports that wait for the server's staff",
        )],
    }
}

fn build_menus(frame: &Frame, menus: Menus<'_>) {
    let Menus {
        speak,
        reply_mode,
        role,
        channel_level,
        muted,
        voice_muted,
        pinned,
        deafened,
        status,
        listening,
        section,
        new_public,
        new_local,
    } = menus;
    let mut file = Menu::builder()
        .append_item(
            ID_ACCOUNT,
            "&Account...",
            "Your display name and status, invites, password, security and devices: on every device",
        )
        .append_item(
            ID_SETTINGS,
            "&Settings...\tCtrl+,",
            "Push-to-talk key, speech, sounds, history, scripting and the log: on this computer",
        )
        .append_check_item(
            ID_SPEAK,
            "Spea&k announcements through the screen reader\tCtrl+Shift+S",
            "Also in Settings, Speech: speak events through the screen reader",
        )
        .append_item(ID_REPEAT, "Repeat last announcement", "Say the last announcement again")
        .append_separator()
        .append_item(
            ID_PASTE_LINK,
            "&Paste a link\tCtrl+Shift+K",
            "Open the Hermod link on the clipboard: a channel, login or invite link",
        )
        .append_item(
            ID_PHONE_LOGIN,
            "Log in on a p&hone...",
            "A QR code your phone scans to log in to your account",
        )
        .append_item(
            ID_LINK_DEVICE,
            "Link a &device...\tCtrl+Shift+L",
            "Give a new device your account's keys, with the code it shows",
        )
        .append_item(
            ID_SENT_REPORTS,
            "Repor&ts you sent...",
            "The reports your server holds from you, to take one back",
        )
        .append_item(
            ID_REPORT_DRAFTS,
            "Report dra&fts...",
            "The reports that were not sent, which this computer keeps, to send or delete one",
        );
    // Admins have it in the Admin menu. Anyone else may try, as in the
    // terminal: the server says whether members can create invites.
    if role < Some(ServerRole::Admin) {
        file = file.append_item(
            ID_SERVER_INVITE,
            "&Invite someone to this server...",
            "A link that lets someone sign up, if the server lets members invite",
        );
    }
    let file = file
        .append_separator()
        .append_item(
            ID_LOG_OUT,
            "&Log out\tCtrl+L",
            "Log out, and stop staying logged in on this computer",
        )
        .append_item(ID_QUIT, "&Quit\tCtrl+Q", "Close Hermod")
        .build();
    let talk = Menu::builder()
        .append_item(
            ID_TALK,
            "&Talk or stop talking\tCtrl+T",
            "Talk to the selected conversation, or whoever talked last in reply mode",
        )
        .append_item(
            ID_REPLY,
            "&Reply: talk to whoever talked last\tCtrl+R",
            "Talk to the conversation you last heard",
        )
        .append_check_item(
            ID_REPLY_MODE,
            "Reply m&ode: the push-to-talk key talks to whoever talked last",
            "Talking goes to the conversation you last heard, or the selected one until someone talks",
        )
        .append_item(
            ID_ECHO,
            "Select &Echo test\tCtrl+E",
            "Select the Echo test contact",
        )
        .append_check_item(
            ID_SOLO,
            "&Solo: hear only the selected contact\tCtrl+Shift+O",
            "Hear only the selected contact; again to hear everyone",
        )
        .append_check_item(
            ID_DEAFEN,
            "&Deafen\tCtrl+Shift+D",
            "You hear no one until you turn it off; who is talking is still announced",
        )
        .append_check_item(
            ID_VOX,
            "&Voice activity\tCtrl+Shift+H",
            "Talk when you speak, with no key; stops when you go quiet",
        )
        .append_separator()
        .append_item(
            ID_MESSAGE,
            &keys::accel("Write a &message\tCtrl+M"),
            "Go to the message field under the history, to write to the selected conversation; Enter sends",
        )
        .append_item(
            ID_NUDGE,
            "&Nudge\tCtrl+G",
            "Get the selected contact's attention, or a channel's for its staff",
        )
        .append_item(
            ID_PLAY_MISSED,
            "&Play missed voice messages\tCtrl+P",
            "Play what you missed in the selected conversation",
        )
        .append_item(
            ID_PLAY_AGAIN,
            "Play &again\tCtrl+Shift+P",
            "Play the last voice message again",
        )
        .append_item(
            ID_STOP_PLAYING,
            "Stop pla&ying\tCtrl+Shift+X",
            "Stop playing a voice message",
        )
        .append_item(
            ID_READ_UNREAD,
            "Read the newest &unread message\tCtrl+Shift+R",
            "Read aloud the newest message not yet read",
        )
.build();
    // How the account listens to its channels.
    let listen = Menu::builder()
        .append_radio_item(
            ID_LISTEN_ALL,
            "&All channels",
            "Every connected channel is heard",
        )
        .append_radio_item(
            ID_LISTEN_ONE,
            "&One channel at a time",
            "Only the selected channel is heard live; the others stay connected, and their voice is kept as missed voice messages where the channel keeps voice messages",
        )
        .append_radio_item(
            ID_LISTEN_SCAN,
            "&Scan",
            "The channels of the scan list are heard, one voice at a time",
        )
        .append_separator()
        .append_item(
            ID_SCAN_LIST,
            "Scan &list...",
            "The channels heard while you scan, the priority channel, the hold time and how a change of channel is announced",
        )
        .append_check_item(
            ID_TALK_BACK,
            "Talk &back to the last channel heard",
            "While you listen to all channels, the push-to-talk key talks to the channel a voice came from for the hold time",
        )
        .append_separator()
        .append_item(
            ID_CONNECT_ALL,
            "&Connect all channels",
            "Connect every channel you disconnected",
        )
        .append_item(
            ID_DISCONNECT_ALL,
            "&Disconnect all channels...",
            "Disconnect every channel: you stay a member of each, and nothing comes from them",
        )
        .build();
    talk.append_separator();
    talk.append_submenu(
        listen,
        "&Listening",
        "How you listen to your channels: all of them, one at a time, or scanning",
    );
    let mut channel = Menu::builder().append_item(
        ID_CH_INFO,
        "Channel &info\tCtrl+I",
        "Staff, rules and bans of the selected channel",
    );
    channel = channel
        .append_item(
            ID_CH_CONNECT,
            "Co&nnect or disconnect",
            "Disconnect the selected channel on all your devices: you stay a member, nothing comes from it, and you do not count among those who can hear. Again to connect it",
        )
        .append_item(
            ID_CH_NICKNAME,
            "Nickna&me...",
            "Your own name for the selected channel, said and shown before its real one; only your own devices know it",
        )
        .append_item(
            ID_CH_INVITE,
            "Invite some&one...\tCtrl+Shift+I",
            "Invite a contact to the selected channel; they choose whether to join",
        )
        .append_item(
            ID_CH_LINK,
            "Copy invite &link...",
            "Copy a link to the selected channel, to share; for a private channel, choose how long it lasts and how many people it lets in",
        )
        .append_item(
            ID_CH_LINKS,
            "Invite lin&ks...",
            "The open invite links to the selected private channel, to revoke them",
        )
        .append_item(
            ID_CH_JOIN_REQUESTS,
            "Re&quests to join...",
            "Who asked to join the selected private channel, for its Admins and Owners to let in or decline",
        )
        .append_item(
            ID_REPORT_PERSON,
            "&Report someone...",
            "Show the server's Admins what someone in the selected channel did",
        )
        .append_item(
            ID_REPORT_CHANNEL,
            "Report this c&hannel...",
            "Show the server's Admins what the selected channel is",
        );
    channel = channel.append_separator().append_item(
        ID_CH_SETTINGS,
        "Channel &settings...",
        "Your personal settings and any staff actions you can take",
    );
    if channel_level.is_some() {
        channel = channel.append_item(
            ID_CH_REPORTS,
            "Re&ports about this channel...",
            "The reports members sent to the selected channel's Admins",
        );
    }
    if can_edit_welcome(channel_level) {
        channel = channel.append_item(
            ID_CH_WELCOME,
            "Edit &welcome message...",
            "Read, change or clear what people see when they join",
        );
    }
    let channel = channel.build();
    let lists = Menu::builder()
        .append_item(
            ID_NEW_CHANNEL,
            "&New channel...\tCtrl+Shift+N",
            "Create a channel of any kind you may",
        )
        .append_item(
            ID_ADD_CHANNEL,
            "&Join channel...\tCtrl+Shift+A",
            "Join an existing channel by name or link",
        )
        .append_item(
            ID_PUBLIC_CHANNELS,
            "&Find public channels...",
            "The channels on your server's public list, or another server's, to join or ask to join",
        )
        .append_item(
            ID_ADD_CONTACT,
            "Add &contact...\tCtrl+K",
            "Add a person to your contacts",
        )
        .append_item(
            ID_CONTACT_LINK,
            "Share a con&tact link...",
            "Make a link that lets its holder send you a contact request",
        )
        .append_item(
            ID_CONTACT_LINKS,
            "Contact lin&ks...",
            "Your open contact links, to revoke",
        )
        .append_item(
            ID_INVITATIONS,
            "Invites and re&quests...\tCtrl+Shift+J",
            "Answer contact requests and channel invites",
        )
        .append_item(
            ID_BLOCKED,
            "&Blocked people and servers...",
            "Whose contact requests and channel invites do not reach you",
        )
        .append_item(
            ID_REMOVE,
            "Leave or &remove...\tCtrl+D",
            "Leave the selected channel, or remove the selected contact",
        )
        .append_item(
            ID_VERIFY,
            "Verif&y contact...\tCtrl+Shift+V",
            "Compare safety words with the selected contact",
        )
        .append_item(
            ID_CLEAR_HISTORY,
            "Clear &history...",
            "Delete the selected conversation's history from this computer",
        )
        .append_separator()
        .append_item(
            ID_MARK_ALL,
            "Mark &all as read and heard\tCtrl+Shift+E",
            "Everything waiting in every conversation is read and heard, on all your devices",
        )
        .append_item(
            ID_MARK_READ,
            "Mark as rea&d and heard",
            "Everything waiting in the selected conversation is read and heard, on all your devices",
        )
        .append_item(
            ID_MARK_UNREAD,
            "Mark as &unread",
            "The newest message of the selected conversation waits to be read again, on all your devices",
        )
        .append_item(
            ID_UNDO_MARK,
            "Undo mark&ing\tCtrl+Shift+Z",
            "Within 10 seconds of marking as read and heard, what waited waits again",
        )
        .append_separator()
        .append_item(
            ID_WHO,
            &keys::accel("&Who is online\tCtrl+W"),
            "Who is online in the selected channel",
        )
        .append_item(
            ID_WHO_HEARS,
            "Who can h&ear\tCtrl+Shift+W",
            "Everyone who can hear the selected conversation, from its encryption, verified or not",
        )
        .append_check_item(
            ID_MUTE,
            "&Mute notifications\tCtrl+Shift+U",
            "The selected conversation's messages and nudges make no sound and are not spoken",
        )
        .append_check_item(
            ID_MUTE_VOICE,
            "Mute &voice",
            "Nobody in the selected conversation is heard: a contact anywhere, a channel's members in that channel",
        )
        .append_item(
            ID_SORT_SHOW,
            "S&ort and show...\tCtrl+J",
            "How the lists are sorted, on every device or this one, unread first, and what the section shown shows",
        )
        .append_item(
            ID_TOGGLE_UNREAD,
            "Show unread only, or everyone (&1)\tCtrl+U",
            "Only the conversations with anything unread or missed in the section shown, or all of them again",
        )
        .append_check_item(
            ID_PIN,
            "&Pin to the top\tCtrl+Shift+T",
            "Keep the selected conversation at the top of the list",
        )
        .append_item(
            ID_CONVERSATION_SWITCHES,
            "Conversation settin&gs...\tCtrl+Shift+G",
            "The selected conversation's pin, notifications, voice, volume and read aloud, on every device or only this one",
        )
        .append_item(ID_CLEAR, "C&lear activity log", "Empty the activity log")
        .build();
    // The sections of the sidebar, each with its key, and the keys that
    // move between them and between the parts of the window.
    let sections_menu = Section::ALL
        .into_iter()
        .fold(Menu::builder(), |menu, section| {
            menu.append_item(
                ID_SECTION + section.index() as i32,
                &format!(
                    "{}\tCtrl+{}",
                    [
                        "&Contacts",
                        "Pri&vate channels",
                        "P&ublic channels",
                        "&Local channels",
                        "&Requests",
                        "R&eports"
                    ][section.index()],
                    section.index() + 1
                ),
                &format!("Go to the {} section", section.title()),
            )
        })
        .append_separator();
    // Which sections show, each on to start with. Contacts always does.
    let sections_menu = Section::ALL
        .into_iter()
        .skip(1)
        .fold(sections_menu, |menu, section| {
            menu.append_check_item(
                ID_SECTION_ON + section.index() as i32,
                &format!("Show {} (&{})", section.title(),section.index()+1),
                &format!(
                    "Show the {} section in the sidebar on this computer",
                    section.title()
                ),
            )
        })
        .append_separator()
        .append_item(
            ID_SECTION_NEXT,
            &keys::accel("&Next section\tCtrl+Tab"),
            "Go to the next section of the sidebar",
        )
        .append_item(
            ID_SECTION_PREVIOUS,
            &keys::accel("&Previous section\tCtrl+Shift+Tab"),
            "Go to the previous section of the sidebar",
        )
        .append_separator()
        .append_item(
            ID_PANE_NEXT,
            "Next part of the &window\tF6",
            "Move from the sections to the list of the section shown, to the history, and round again",
        )
        .append_item(
            ID_PANE_PREVIOUS,
            "Previous part of the w&indow\tShift+F6",
            "Move the other way between the sections, the list and the history",
        )
        .build();
    lists.append_separator();
    lists.append_submenu(
        sections_menu,
        "&Sections",
        "The sections of the sidebar, and moving between the parts of the window",
    );
    let status_menu = Menu::builder()
        .append_check_item(
            ID_AVAILABLE,
            &keys::accel("&Available\tCtrl+Shift+1"),
            "Show your contacts you are available",
        )
        .append_check_item(
            ID_AWAY,
            &keys::accel("A&way\tCtrl+Shift+2"),
            "Show your contacts you are away",
        )
        .append_check_item(
            ID_BUSY,
            &keys::accel("&Busy, do not disturb\tCtrl+Shift+3"),
            "Show your contacts you are busy",
        )
        .append_check_item(
            ID_INVISIBLE,
            &keys::accel("&Invisible\tCtrl+Shift+4"),
            settings::INVISIBLE_HIDES,
        )
        .append_separator()
        .append_item(
            ID_AWAY_WHEN_IDLE,
            "Away when i&dle...",
            "Settings, Talking: show as away when nobody has used this computer for a while",
        )
        .append_item(
            ID_STATUS_MESSAGE,
            "Status &message...\tCtrl+Shift+M",
            "A short message for your contacts",
        )
        .build();
    let help = Menu::builder()
        .append_item(ID_KEYS, "&Keys\tF1", "List the keys")
        .append_item(
            ID_MOTD,
            "&Message of the day",
            "Announce the server's message of the day again",
        )
        .append_separator()
        .append_item(
            ID_REPORT,
            "Save a diagnostic &report...",
            "Save the version, settings and recent logs to a file you choose, to attach to a bug report. Nothing is sent anywhere",
        )
        .append_item(
            ID_LOG_FOLDER,
            "Open the log &folder",
            "The folder with the diagnostic log and crash reports",
        )
        .append_separator()
        .append_item(
            ID_ABOUT_SERVER,
            "About this &server...",
            "What your server says about itself: its name, description, sign-ups, languages, contact and pages",
        )
        .append_item(
            ID_ABOUT,
            "&About Hermod",
            "Which version and build of Hermod this is",
        )
        .build();
    let mut bar = MenuBar::builder()
        .append(file, "&File")
        .append(talk, "&Talk")
        .append(lists, "&Conversations")
        .append(
            section_actions(section, new_public, new_local)
                .into_iter()
                .fold(Menu::builder(), |menu, (id, label, help)| {
                    menu.append_item(id, label, help)
                })
                .build(),
            section_menu_title(section),
        )
        .append(channel, "Cha&nnel")
        .append(status_menu, "&Status");
    if let Some(role) = role {
        // Reports and channels for every role; then accounts and what
        // everyone is told for admins; then the server itself for owners;
        // then the web page.
        let mut admin_menu = Menu::builder()
            .append_item(
                ID_ADMIN_REPORTS,
                "&Reports...",
                "What people showed the server's Admins, to read and resolve",
            )
            .append_item(
                ID_ADMIN_CHANNELS,
                "&Channels...",
                "Public channels on this server",
            );
        if role >= ServerRole::Admin {
            admin_menu = admin_menu
                .append_separator()
                .append_item(
                    ID_ADMIN_SIGNUPS,
                    "Sign-&up requests...",
                    "Approve or reject sign-up requests",
                )
                .append_item(
                    ID_ADMIN_BOTS,
                    "&Bot requests...",
                    "Read what each bot does, and approve or reject it",
                )
                .append_item(
                    ID_ADMIN_ACCOUNTS,
                    "&Accounts...",
                    "Warn, suspend, disable or enable an account, or keep it out of public channels",
                )
                .append_item(
                    ID_SERVER_INVITE,
                    "&Invite someone to this server...",
                    "A link that lets someone sign up, even when sign-ups are closed",
                )
                .append_item(
                    ID_ADMIN_BLOCKED,
                    "B&locked channel names...",
                    "Public channel names nobody can create",
                )
                .append_separator()
                .append_item(
                    ID_ADMIN_ANNOUNCE,
                    "Send an a&nnouncement...",
                    "A message to everyone on the server",
                )
                .append_item(
                    ID_ADMIN_MOTD,
                    "&Message of the day...",
                    "Shown to everyone when they next log in, and again when it changes",
                );
        }
        if role == ServerRole::Owner {
            admin_menu = admin_menu
                .append_separator()
                .append_item(
                    ID_ADMIN_SETTINGS,
                    "&Server settings...",
                    "Server name, who can sign up, talk time limit, history, invites, announcements and channels",
                )
                .append_item(
                    ID_ADMIN_EMAIL,
                    "Server settings: &Email and rules...",
                    "Verification, password reset, deletion wait and server rules",
                )
                .append_item(
                    ID_ADMIN_ADMINS,
                    "S&taff...",
                    "Make accounts Moderators or Admins, or remove their role",
                )
                .append_item(
                    ID_ADMIN_RESTART,
                    "Sche&dule a restart...",
                    "Restart the server later, warning everyone now and as it gets closer",
                )
                .append_item(
                    ID_ADMIN_PAIR,
                    "Pair &with another server...",
                    "Make a ticket that puts this server and one other on each other's allow lists",
                );
        }
        let admin_menu = admin_menu
            .append_separator()
            .append_item(
                ID_ADMIN_PAGE,
                "Open the admin &page",
                "The admin page, in the browser",
            )
            .build();
        bar = bar.append(admin_menu, "A&dmin");
    }
    let bar = bar.append(help, "&Help").build();
    frame.set_menu_bar(bar);
    if let Some(bar) = frame.get_menu_bar() {
        bar.check_item(ID_SPEAK, speak);
        bar.check_item(ID_MUTE, muted);
        bar.check_item(ID_MUTE_VOICE, voice_muted);
        bar.check_item(ID_PIN, pinned);
        bar.check_item(ID_DEAFEN, deafened);
        bar.check_item(ID_VOX, hermod_core::audio_settings::get().vox);
        bar.check_item(ID_REPLY_MODE, reply_mode);
    }
    check_status(frame, status);
    check_listening(frame, listening);
}

/// Checks the Listening menu's items as the account listens.
fn check_listening(frame: &Frame, listening: &listening::Listening) {
    use engine::ListenMode;
    if let Some(bar) = frame.get_menu_bar() {
        bar.check_item(ID_LISTEN_ALL, listening.mode == ListenMode::All);
        bar.check_item(ID_LISTEN_ONE, listening.mode == ListenMode::One);
        bar.check_item(ID_LISTEN_SCAN, listening.mode == ListenMode::Scan);
        bar.check_item(ID_TALK_BACK, listening.talk_back);
    }
}

fn check_status(frame: &Frame, status: &Status) {
    if let Some(bar) = frame.get_menu_bar() {
        bar.check_item(ID_AVAILABLE, status.availability == Availability::Available);
        bar.check_item(ID_AWAY, status.availability == Availability::Away);
        bar.check_item(ID_BUSY, status.availability == Availability::Busy);
        bar.check_item(ID_INVISIBLE, status.availability == Availability::Invisible);
    }
}

/// Stops talking when the talk key is let go on `control`, or when focus
/// leaves it while the key is held (tabbing away, switching windows), so
/// the microphone is never left on.
///
/// These events can come from inside another handler that has the app
/// borrowed, as when it moves the focus; the stop then waits until the
/// app is free, but is never lost.
fn release_talk_on<W: WindowEvents>(control: &W, app: &Shared) {
    let up = app.clone();
    control.on_key_up(move |event| {
        if let WindowEventData::Keyboard(key) = &event
            && let Some(code) = key.get_key_code()
        {
            match up.try_borrow().map(|a| a.talk_key) {
                Ok(talk_key) if talk_key == code => {
                    with_app(&up, App::release_held);
                    return;
                }
                Ok(_) => {}
                Err(_) => later(move |a| {
                    if a.talk_key == code {
                        a.release_held();
                    }
                }),
            }
        }
        event.skip(true);
    });
    let lost = app.clone();
    control.on_kill_focus(move |event| {
        with_app(&lost, |a| {
            // Losing focus is a cancellation, not a deliberate release.
            let held = std::mem::take(&mut a.key_held);
            if !a.talk_global
                && (held || a.latch.waiting())
                && a.talk_mode == talk_key::Mode::Hold
                && !a.latch.locked()
            {
                a.talk_stop();
            }
        });
        event.skip(true);
    });
}

/// Adds a label and then its control, so screen readers pair them.
fn labelled<W: WxWidget, P: WxWidget>(
    panel: &P,
    sizer: &BoxSizer,
    label: &str,
    make: impl FnOnce(&P) -> W,
    grow: i32,
) -> W {
    let gap = panel.from_dip_int(GAP);
    let text = StaticText::builder(panel).with_label(label).build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let control = make(panel);
    sizer.add(&control, grow, SizerFlag::Expand | SizerFlag::All, gap);
    control
}

/// The app's settings: `settings.ini` in its data folder, with keys and
/// logs (beside the program for a portable copy).
fn settings() -> Config {
    let Some(dir) = links::data_dir() else {
        return Config::new("Hermod", None, None, None, ConfigStyle::empty());
    };
    let _ = links::create_private_dir(&dir);
    let file = dir.join("settings.ini");
    Config::new(
        "Hermod",
        None,
        Some(&file.to_string_lossy()),
        None,
        ConfigStyle::USE_LOCAL_FILE,
    )
}

/// The first argument that is a `hermod:` link, in any case: as when
/// the system opens one from the web or a mail, a login link, an
/// invitation, a contact link or a channel link.
fn link_in_args(mut args: impl Iterator<Item = String>) -> Option<String> {
    args.find(|a| {
        let text = a.trim_start().to_ascii_lowercase();
        text.starts_with(links::SCHEME) || (text.starts_with("https://") && text.contains("/open#"))
    })
}

/// Help, About Hermod: the version, and the build for bug reports.
fn about_text() -> String {
    format!(
        "Hermod {}\n\nPush-to-talk, end-to-end encrypted.\n\nBuild: {}\n\nA bug report should name this build; Help, Save a diagnostic report includes it.",
        hermod_core::VERSION,
        hermod_core::BUILD_INFO,
    )
}

/// What `hermod -V` or `hermod --version` prints, as the terminal
/// clients do: the version, or the build in full. `None` for anything else.
fn version_argument(mut args: impl Iterator<Item = String>) -> Option<String> {
    args.find_map(|a| match a.trim() {
        "-V" => Some(format!("hermod {}", hermod_core::VERSION)),
        "--version" => Some(format!("hermod {}", hermod_core::BUILD_INFO)),
        _ => None,
    })
}

/// Whether the app was started only to close the copy already running.
fn wants_quit(mut args: impl Iterator<Item = String>) -> bool {
    args.any(|a| a.trim().eq_ignore_ascii_case(QUIT_ARGUMENT))
}

/// What a copy of the app does as it starts.
#[derive(Debug, PartialEq, Eq)]
enum Start {
    /// Another copy runs: it is told this, a link or [`IPC_SHOW`] or
    /// [`IPC_QUIT`], and this copy ends.
    Tell(String),
    /// Asked to close the running copy, and none runs: this copy ends,
    /// and certainly starts none.
    End,
    /// No other copy runs, and this one was started with a link that
    /// must not stay on a command line
    /// ([`links::leaves_command_line`]): it starts a copy with nothing
    /// on its command line, gives it the link as a second copy does,
    /// and ends.
    HandOver(String),
    /// This copy is the app, with the link it was started with, if any.
    Run(Option<String>),
}

/// What this copy does, from its command line and whether another copy
/// runs already.
fn start_plan(args: &[String], another_runs: bool) -> Start {
    let quit = wants_quit(args.iter().cloned());
    let link = link_in_args(args.iter().cloned());
    match (another_runs, quit, link) {
        (true, true, _) => Start::Tell(IPC_QUIT.to_string()),
        (true, false, link) => Start::Tell(link.unwrap_or_else(|| IPC_SHOW.to_string())),
        (false, true, _) => Start::End,
        (false, false, Some(link)) if links::leaves_command_line(&link) => Start::HandOver(link),
        (false, false, link) => Start::Run(link),
    }
}

/// Stops a close that may be stopped, saying whether it was. Windows
/// shutting down cannot be.
fn veto_close(event: &WindowEventData) -> bool {
    let can = match event {
        WindowEventData::General(e) => e.can_veto(),
        WindowEventData::Session(e) => e.can_veto(),
        _ => false,
    };
    if can {
        match event {
            WindowEventData::General(e) => e.veto(),
            WindowEventData::Session(e) => e.veto(),
            _ => {}
        }
    }
    can
}

/// Brings the window back: from the notification area, minimised, or
/// behind other windows.
pub(crate) fn show_window(app: &Shared) {
    let frame = app.borrow().w.frame;
    if frame.is_iconized() {
        frame.iconize(false);
    }
    frame.show(true);
    frame.raise();
    #[cfg(target_os = "macos")]
    wxdragon::app::activate_app();
    with_app(app, |a| {
        if a.hidden {
            a.hidden = false;
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            a.tray_changed();
        }
    });
}

/// Handles a message from another copy of the app, or a link the app was
/// started with: any Hermod link, or a request to come to the front.
fn incoming(app: &Shared, text: &str) {
    let frame = app.borrow().w.frame;
    if text == IPC_QUIT {
        // As File, Quit: a talk turn ends with the session, and the
        // saved login is kept.
        app.borrow_mut().quitting = true;
        frame.close(false);
        return;
    }
    show_window(app);
    if text == IPC_SHOW || text.is_empty() {
        return;
    }
    account::open_link(app, text, true);
}

/// Logs in with a login link, once the user says yes knowing whose it is
/// and where it goes; ends any session first.
fn confirm_login_link(app: &Shared, link: LoginLink) {
    let frame = app.borrow().w.frame;
    let host = match links::link_server_host(&link.server, &link.address) {
        Ok(host) => host,
        Err(why) => {
            app.borrow_mut()
                .say(&format!("Did not use the login link. {why}"));
            return;
        }
    };
    let (busy, current, remember, saved_server) = {
        let a = app.borrow();
        let saved_server = a
            .config
            .read_string("connected_address", "")
            .eq_ignore_ascii_case(&link.address)
            .then(|| a.config.read_string("connected_server", ""))
            .and_then(|s| links::link_server_host(&s, &link.address).ok());
        (
            a.engine.is_some(),
            a.address.clone(),
            a.w.remember.is_checked(),
            saved_server,
        )
    };
    // Any web page can open a link: never log in from one, or switch
    // accounts, without the user saying yes, knowing where it goes.
    let mut question = format!(
        "Log in as {} on the server at {host}, from a login link?\n\n\
Say yes only if you just asked for this link on your own account page.",
        link.address
    );
    if busy {
        let who = if current.is_empty() {
            "the login in progress".to_string()
        } else {
            current
        };
        question += &format!("\n\nThis ends {who}.");
    }
    if remember && links::saved_token(&link.address).is_some() {
        question += &format!(
            "\n\nThis computer already stays logged in as {}{}. Logging in from the link replaces that.",
            link.address,
            match saved_server {
                Some(s) if s != host => format!(", on the server at {s}"),
                _ => String::new(),
            }
        );
    }
    if !confirm(&frame, &question, "Login link") {
        app.borrow_mut().say("Did not use the login link.");
        return;
    }
    let mut a = app.borrow_mut();
    // The old session's Closed event is dropped as stale, so clear up
    // after it here.
    if a.engine.is_some() {
        a.reset_session();
    }
    a.w.server.set_focus();
    a.login_link(link);
}

fn main() {
    // Printed for scripts and bug reports, without opening a window.
    if let Some(version) = version_argument(std::env::args().skip(1)) {
        println!("{version}");
        return;
    }
    SystemOptions::set_option_by_int("msw.no-manifest-check", 1);
    let _ = wxdragon::main(|_wx_app| {
        // One copy per user. A second copy (say, opened by a link)
        // hands its link to the first and quits.
        let mut checker = SingleInstanceChecker::new(&links::instance_name(), None);
        let args: Vec<String> = std::env::args().skip(1).collect();
        let another_runs = checker.as_ref().is_some_and(|c| c.is_another_running());
        // The link this copy runs with, if it runs.
        let started_with = match start_plan(&args, another_runs) {
            Start::Tell(message) => {
                if let Some(conn) =
                    IPCClient::new().make_connection("localhost", &links::ipc_service(), IPC_TOPIC)
                {
                    conn.execute_string(&message);
                }
                std::process::exit(0);
            }
            Start::End => std::process::exit(0),
            // A login link or an invitation works like a password, and
            // a contact link or a link to a private channel
            // carries a ticket. This copy would run on with it on its
            // command line, for any program listing processes to read.
            // It starts another with nothing on its command line, and
            // hands the link over as a second copy does: over DDE on
            // Windows, and elsewhere over a socket only this user can
            // reach. The link is on no command line after this copy
            // ends.
            Start::HandOver(link) => {
                if let Ok(exe) = std::env::current_exe() {
                    // Let go of, so the new copy is the first.
                    drop(checker.take());
                    if std::process::Command::new(exe).spawn().is_ok() {
                        for _ in 0..300 {
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            if let Some(conn) = IPCClient::new().make_connection(
                                "localhost",
                                &links::ipc_service(),
                                IPC_TOPIC,
                            ) {
                                conn.execute_string(&link);
                                break;
                            }
                        }
                        std::process::exit(0);
                    }
                    // No other copy could be started: this one runs,
                    // with the link, so that the link still works.
                    checker = SingleInstanceChecker::new(&links::instance_name(), None);
                }
                Some(link)
            }
            Start::Run(link) => link,
        };
        if let Some(checker) = checker {
            Box::leak(Box::new(checker));
        }
        // Make hermod:// links (logins, invitations, channels) open this
        // app. Harmless if it fails.
        let _ = links::register_scheme();
        notifications::register();

        let config = settings();
        // Logging everything is for one session: normal again now.
        let level = logs::Level::from_name(&config.read_string("log_level", "normal"));
        if level != level.at_start() {
            config.write_string("log_level", level.at_start().name());
            config.flush(false);
        }
        logs::init(level.at_start());
        hermod_core::crash::install("Hermod");
        // A crash report newer than the last one told of: said once the
        // window is up.
        let crashed = hermod_core::crash::unseen();
        let speak = config.read_bool("speak", Speech::screen_reader_running());
        let system_voice = cfg!(target_os = "macos") && config.read_bool("system_voice", false);
        let sound_problems = sounds::restore();
        let talk_key = talk_key::from_saved(config.read_long("talk_key", talk_key::DEFAULT as i64));

        let frame = Frame::builder().with_title("Hermod").build();
        // Sizes are in device-independent pixels, so the window keeps its
        // proportions at any display scaling.
        // Never bigger than the screen, as at 200% on a small display.
        let mut size = frame.from_dip(Size::new(880, 680));
        let mut min = frame.from_dip(Size::new(480, 520));
        if let Some(area) = Display::from_window(&frame).map(|d| d.client_area()) {
            size.width = size.width.min(area.width);
            size.height = size.height.min(area.height);
            min.width = min.width.min(area.width);
            min.height = min.height.min(area.height);
        }
        frame.set_size(size);
        frame.set_min_size(min);
        wxdragon::app::set_top_window(&frame);
        let status_bar = frame.create_status_bar(2, STATUS_BAR_STYLE, ID_ANY as i32, "status");
        status_bar.set_status_widths(&[-3, -2]);
        frame.set_status_text("Not logged in", 0);
        let read_messages = config.read_bool("read_messages", true);
        let notifications = config.read_bool("notifications", true);
        let say_listeners = config.read_bool("say_listeners", true);
        let say_servers = config.read_bool("say_servers", false);
        let sections_off: [bool; 6] =
            std::array::from_fn(|i| i > 0 && config.read_bool(SECTION_OFF_KEYS[i], false));
        let voice_ahead = config.read_bool("voice_ahead", true);
        let reply_mode = config.read_bool("reply_mode", false);
        let tray_settings = TraySettings {
            close: config.read_bool("tray_close", false),
            minimize: config.read_bool("tray_minimize", false),
            start: config.read_bool("tray_start", false),
            menu_bar: cfg!(target_os = "macos") && config.read_bool("tray_menu_bar", false),
        };
        let talk_mode = talk_key::Mode::from_saved(&config.read_string("talk_mode", ""));
        let tap_timer = Timer::new(&frame);
        let idle_timer = Timer::new(&frame);
        let history_limits = saved_limits(&config);
        let control_socket = config.read_bool("control_socket", true);
        build_menus(
            &frame,
            Menus {
                speak,
                reply_mode,
                role: None,
                channel_level: None,
                muted: false,
                voice_muted: false,
                pinned: false,
                deafened: hermod_core::audio_settings::get().deafened,
                status: &Status::default(),
                listening: &listening::Listening::default(),
                section: Section::Contacts,
                new_public: false,
                new_local: false,
            },
        );

        let book = SimpleBook::builder(&frame).build();
        let gap = frame.from_dip_int(GAP);

        // Login page: a form of comfortable width, centred. Controls are
        // made in reading order, each label just before its control, so
        // screen readers pair them and Tab follows the same order.
        let login_page = Panel::builder(&book).build();
        let ls = BoxSizer::builder(Orientation::Vertical).build();
        let heading = StaticText::builder(&login_page)
            .with_label("Log in to Hermod")
            .build();
        if let Some(mut font) = heading.get_font() {
            font.make_bold();
            font.set_point_size(font.get_point_size() * 3 / 2);
            heading.set_font(&font);
        }
        ls.add(&heading, 0, SizerFlag::All, gap);
        let field_width = frame.from_dip(Size::new(LOGIN_WIDTH, -1));
        let server = labelled(
            &login_page,
            &ls,
            "&Server, like example.org",
            |p| {
                TextCtrl::builder(p)
                    .with_size(field_width)
                    .with_style(TextCtrlStyle::ProcessEnter)
                    .build()
            },
            0,
        );
        editing::ordinary(server);
        server.change_value(&config.read_string("username", ""));
        let native_fields = Panel::builder(&login_page).build();
        let fields = BoxSizer::builder(Orientation::Vertical).build();
        let username = labelled(
            &native_fields,
            &fields,
            "&Address, like kim@example.org",
            |p| TextCtrl::builder(p).with_size(field_width).build(),
            0,
        );
        username.change_value(&config.read_string("username", ""));
        let password = labelled(
            &native_fields,
            &fields,
            "&Password",
            |p| {
                TextCtrl::builder(p)
                    .with_size(field_width)
                    .with_style(TextCtrlStyle::Password | TextCtrlStyle::ProcessEnter)
                    .build()
            },
            0,
        );
        let forgot = Button::builder(&native_fields)
            .with_label("F&orgot password...")
            .build();
        fields.add(&forgot, 0, SizerFlag::All, gap);
        native_fields.set_sizer(fields, true);
        ls.add(&native_fields, 0, SizerFlag::Expand, 0);
        native_fields.show(false);
        let remember = CheckBox::builder(&login_page)
            .with_label("Stay logged in on this compute&r")
            .build();
        remember.set_value(config.read_bool("remember", true));
        ls.add(&remember, 0, SizerFlag::All, gap);
        let login_button = Button::builder(&login_page).with_label("&Log in").build();
        login_button.set_default();
        ls.add(&login_button, 0, SizerFlag::All, gap);
        let signup_button = Button::builder(&login_page)
            .with_label("&Create an account")
            .build();
        ls.add(&signup_button, 0, SizerFlag::All, gap);
        let browser_button = Button::builder(&login_page)
            .with_label("Use a code on another &device...")
            .build();
        ls.add(&browser_button, 0, SizerFlag::All, gap);
        let login_status = StaticText::builder(&login_page).with_label("").build();
        ls.add(&login_status, 0, SizerFlag::Expand | SizerFlag::All, gap);
        // Centred across, and a little above the middle down.
        let across = BoxSizer::builder(Orientation::Horizontal).build();
        across.add_stretch_spacer(1);
        across.add_sizer(&ls, 0, SizerFlag::Expand | SizerFlag::All, gap);
        across.add_stretch_spacer(1);
        let down = BoxSizer::builder(Orientation::Vertical).build();
        down.add_stretch_spacer(1);
        down.add_sizer(&across, 0, SizerFlag::Expand, 0);
        down.add_stretch_spacer(2);
        login_page.set_sizer(down, true);

        // Conversation page: conversations beside the history of the one
        // selected, the buttons, then the activity log. Made in that order
        // too, so Tab goes list, history, buttons, log, as before.
        let main_page = Panel::builder(&book).build();
        let ms = BoxSizer::builder(Orientation::Vertical).build();
        let lists = BoxSizer::builder(Orientation::Horizontal).build();
        let left = BoxSizer::builder(Orientation::Horizontal).build();
        // The sidebar: a row for each section shown, with what waits
        // there. Its label is made just before it, so the screen reader
        // names the list with it.
        let side = BoxSizer::builder(Orientation::Vertical).build();
        let sidebar_label = StaticText::builder(&main_page)
            .with_label("Sect&ions")
            .build();
        side.add(
            &sidebar_label,
            0,
            SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
            gap,
        );
        let sidebar = ListBox::builder(&main_page).build();
        side.add(&sidebar, 1, SizerFlag::Expand | SizerFlag::All, gap);
        left.add_sizer(&side, 2, SizerFlag::Expand, 0);
        // A page for each section, one shown at a time: the sidebar, or
        // Ctrl+1 to Ctrl+6, chooses which. They share one panel, each
        // shown or hidden by `App::show_page`, which unlike a book control
        // leaves the focus where it is.
        let pages = Panel::builder(&main_page).build();
        let pages_sizer = BoxSizer::builder(Orientation::Vertical).build();
        let built = Section::ALL.map(|section| {
            let panel = Panel::builder(&pages).build();
            let sizer = BoxSizer::builder(Orientation::Vertical).build();
            // Made just before its list, so the screen reader names the
            // list with it.
            let label = StaticText::builder(&panel)
                .with_label(&list_label_text(section.index(), talk_key))
                .build();
            sizer.add(
                &label,
                0,
                SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
                gap / 2,
            );
            let list = ListBox::builder(&panel).build();
            sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::Top, gap / 2);
            // What each section's own buttons do, under its list. They
            // wrap onto another row when the window is narrow.
            let row = WrapSizer::builder(Orientation::Horizontal).build();
            let buttons: Vec<(Button, i32)> = buttons_of(section)
                .iter()
                .map(|&(label, id)| {
                    let b = Button::builder(&panel).with_label(label).build();
                    row.add(&b, 0, SizerFlag::All, gap / 2);
                    (b, id)
                })
                .collect();
            sizer.add_sizer(&row, 0, SizerFlag::Expand, 0);
            panel.set_sizer(sizer, true);
            pages_sizer.add(&panel, 1, SizerFlag::Expand, 0);
            panel.show(section == Section::Contacts);
            (panel, label, list, buttons, section)
        });
        pages.set_sizer(pages_sizer, true);
        let section_pages = built.each_ref().map(|page| page.0);
        let list_labels = built.each_ref().map(|page| page.1);
        let conversation_lists = built.each_ref().map(|page| page.2);
        let page_buttons = built
            .each_ref()
            .map(|page| page.3.iter().map(|(b, _)| *b).collect::<Vec<Button>>());
        let new_buttons: Vec<(Section, Button)> = built
            .iter()
            .flat_map(|page| page.3.iter().map(move |(b, id)| (page.4, *b, *id)))
            .filter(|(_, _, id)| matches!(*id, ID_NEW_PUBLIC | ID_NEW_LOCAL))
            .map(|(section, b, _)| (section, b))
            .collect();
        let sort_buttons: Vec<(Section, Button)> = built
            .iter()
            .flat_map(|page| page.3.iter().map(move |(b, id)| (page.4, *b, *id)))
            .filter(|(_, _, id)| *id == ID_SORT_SHOW)
            .map(|(section, b, _)| (section, b))
            .collect();
        let section_buttons: Vec<(Button, i32)> =
            built.into_iter().flat_map(|page| page.3).collect();
        left.add(&pages, 3, SizerFlag::Expand | SizerFlag::All, gap);
        let right = BoxSizer::builder(Orientation::Vertical).build();
        let history = labelled(
            &main_page,
            &right,
            "Histor&y of the selected conversation",
            |p| ListBox::builder(p).build(),
            1,
        );
        // What is written to the selected conversation, under its
        // history as in other chat apps: Enter sends it. Its label says
        // to whom, or which message it answers.
        let message_label = StaticText::builder(&main_page)
            .with_label("&Write a message")
            .build();
        right.add(
            &message_label,
            0,
            SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
            gap,
        );
        let message_row = BoxSizer::builder(Orientation::Horizontal).build();
        let message = TextCtrl::builder(&main_page)
            .with_style(TextCtrlStyle::ProcessEnter)
            .build();
        editing::ordinary(message);
        message_row.add(&message, 1, SizerFlag::Expand | SizerFlag::All, gap / 2);
        let message_button = |label: &str, id: i32| {
            let b = Button::builder(&main_page).with_label(label).build();
            message_row.add(&b, 0, SizerFlag::All, gap / 2);
            (b, id)
        };
        let emoji_button = message_button("&Emoji...", ID_MESSAGE_EMOJI);
        let send_button = message_button("&Send", ID_SEND_MESSAGE);
        right.add_sizer(
            &message_row,
            0,
            SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
            gap / 2,
        );
        // What to do in the selected conversation, under its history.
        // They wrap onto a second row when the window is narrow or the
        // text is large, instead of being cut off.
        let buttons = WrapSizer::builder(Orientation::Horizontal).build();
        let button = |label: &str, id: i32| {
            let b = Button::builder(&main_page).with_label(label).build();
            buttons.add(&b, 0, SizerFlag::All, gap / 2);
            (b, id)
        };
        let talk_button = button("Tal&k", ID_TALK);
        // Talk is the main thing to do here: bold, and set apart.
        if let Some(mut font) = talk_button.0.get_font() {
            font.make_bold();
            talk_button.0.set_font(&font);
        }
        buttons.add_spacer(gap);
        let mut others = vec![
            button("N&udge", ID_NUDGE),
            button("Conversation settin&gs...", ID_CONVERSATION_SWITCHES),
            emoji_button,
            send_button,
        ];
        others.extend(section_buttons);
        // Shown only while a conversation is selected: those that act on
        // it, here and under each section's list.
        let conversation_buttons: Vec<Button> = std::iter::once(talk_button)
            .chain(others.iter().cloned())
            .filter(|(_, id)| {
                matches!(
                    *id,
                    ID_TALK
                        | ID_NUDGE
                        | ID_CONVERSATION_SWITCHES
                        | ID_MESSAGE_EMOJI
                        | ID_SEND_MESSAGE
                        | ID_REMOVE
                        | ID_CH_INVITE
                        | ID_WHO
                )
            })
            .map(|(b, _)| b)
            .collect();
        right.add_sizer(
            &buttons,
            0,
            SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
            gap / 2,
        );
        lists.add_sizer(&left, 3, SizerFlag::Expand, 0);
        lists.add_sizer(&right, 3, SizerFlag::Expand, 0);
        ms.add_sizer(&lists, 3, SizerFlag::Expand | SizerFlag::Top, gap / 2);
        let activity = labelled(
            &main_page,
            &ms,
            "&Activity",
            |p| {
                TextCtrl::builder(p)
                    .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
                    .build()
            },
            1,
        );
        main_page.set_sizer(ms, true);

        book.add_page(&login_page, "Log in", true, None);
        book.add_page(&main_page, "Conversations", false, None);

        let (events_tx, events_rx) = mpsc::channel();
        let w = Widgets {
            frame,
            book,
            server,
            native_fields,
            username,
            password,
            remember,
            login_button,
            login_status,
            login_page,
            sidebar,
            pages,
            section_pages,
            list_labels,
            lists: conversation_lists,
            history,
            talk_button: talk_button.0,
            activity,
            message,
            message_label,
            conversation_buttons,
            main_page,
            new_buttons,
            sort_buttons,
        };
        let app: Shared = Rc::new(RefCell::new(App {
            w,
            page_buttons,
            config,
            speech: {
                let mut speech = Speech::new(speak);
                speech.system_voice = system_voice;
                speech
            },
            engine: None,
            session: 0,
            events_tx,
            items: Default::default(),
            all_items: Default::default(),
            show: [Show::All; 6],
            unread_first: false,
            requests: Vec::new(),
            sections: Vec::new(),
            section: Section::Contacts,
            conversations: Section::Contacts,
            sections_off,
            server_talk: 0,
            voice_input: None,
            voice_preview: None,
            local_account: (false, false),
            local_domain: String::new(),
            play_missed: false,
            read_receipts: false,
            keep: (Retention::ANY, Retention::ANY),
            retention: std::collections::HashMap::new(),
            talking: false,
            engine_talking: false,
            talk_scripted: false,
            talk_to: None,
            solo: false,
            key_held: false,
            talk_key,
            talk_mode,
            latch: talk_key::Latch::default(),
            tap_timer,
            idle_timer,
            idle: false,
            address: String::new(),
            server_url: String::new(),
            web: true,
            unlinked: false,
            admin: None,
            server_name: None,
            role: None,
            phone_login_asked: false,
            channel_level: None,
            channel_view: None,
            welcome_request: None,
            reports_view: None,
            channels_view: None,
            blocked_view: None,
            reports_seen: std::collections::HashSet::new(),
            report_draft: None,
            sent_view: None,
            sent_reports: Vec::new(),
            channel_reports_view: None,
            channel_reports: Vec::new(),
            report_drafts: Vec::new(),
            drafts_view: None,
            draft_review: None,
            requests_seen: std::collections::HashSet::new(),
            server_channels: Vec::new(),
            invitations: Vec::new(),
            deafened: hermod_core::audio_settings::get().deafened,
            sort: hermod_proto::SortOrder::default(),
            sort_here: None,
            contact_requests: Vec::new(),
            auto_join: false,
            invites_from: InvitesFrom::default(),
            blocked: (Vec::new(), Vec::new()),
            status: Status::default(),
            tokens: links::Tokens::default(),
            reconnecting: false,
            keys_changed: Vec::new(),
            link_login: false,
            history_of: None,
            history: Vec::new(),
            unread: std::collections::HashMap::new(),
            missed: std::collections::HashMap::new(),
            last_unread: None,
            solo_on: None,
            read_messages,
            notifications,
            active: true,
            say_listeners,
            say_servers,
            voice_ahead,
            reply_mode,
            channel_limits: None,
            last_heard: None,
            held: None,
            listening: listening::Listening::default(),
            history_limits,
            display_name: String::new(),
            control_socket,
            control: control::Hub::new(),
            control_busy_said: false,
            signup: None,
            signup_failed: None,
            pending_link: None,
            browser_busy: false,
            form_server: String::new(),
            browser_temporary: false,
            devices_view: None,
            invites_view: None,
            quitting: false,
            tray_settings,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            tray: None,
            hidden: false,
            global: None,
            global_key: None,
            global_held: false,
            talk_global: false,
            told_selected: None,
            replying: None,
            #[cfg(target_os = "linux")]
            portal: None,
            portal_name: None,
            #[cfg(target_os = "linux")]
            portal_asked: false,
        }));
        APP.with(|a| *a.borrow_mut() = Rc::downgrade(&app));
        {
            let a = app.borrow();
            if let Some(bar) = a.w.frame.get_menu_bar() {
                for (i, off) in a.sections_off.iter().enumerate().skip(1) {
                    bar.check_item(ID_SECTION_ON + i as i32, !off);
                }
            }
        }
        start_global_keys(&app);
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        app.borrow_mut().tray_changed();
        // Minimising goes to the notification area, with that setting on.
        {
            let app = app.clone();
            frame.on_size(move |event| {
                if frame.is_iconized() {
                    with_app(&app, |a| {
                        if a.tray_settings.minimize && !a.hidden {
                            a.hide_to_tray();
                        }
                    });
                }
                event.skip(true);
            });
        }
        {
            let app = app.clone();
            app.clone()
                .borrow()
                .tap_timer
                .on_tick(move |_| with_app(&app, App::tap_over));
        }
        {
            let app = app.clone();
            let a = app.clone();
            let a = a.borrow();
            a.idle_timer
                .on_tick(move |_| with_app(&app, App::check_idle));
            a.idle_timer.start(IDLE_CHECK_MS, false);
        }
        for problem in sound_problems {
            app.borrow_mut().say(&problem);
        }

        // Engine events and links from other copies, on the UI thread.
        let (links_tx, links_rx) = mpsc::channel::<String>();
        {
            let app = app.clone();
            PUMP.with(|p| {
                *p.borrow_mut() = Some(Box::new(move || {
                    while let Ok((session, event)) = events_rx.try_recv() {
                        if session != app.borrow().session {
                            continue;
                        }
                        let dialog = app.borrow_mut().handle(event);
                        let app = app.clone();
                        match dialog {
                            Some(Event::ChannelStaff {
                                channel, welcome, ..
                            }) => {
                                let session = app.borrow().session;
                                show_soon(move || edit_welcome(&app, session, &channel, welcome));
                            }
                            Some(Event::SafetyWords { contact, words, .. }) => {
                                show_soon(move || safety_words_dialog(&app, &contact, &words))
                            }
                            Some(Event::NeedsLink { code }) => {
                                show_soon(move || needs_link_dialog(&app, &code))
                            }
                            Some(Event::RecoveryKey { words }) => {
                                show_soon(move || account::recovery_key_dialog(&app, &words))
                            }
                            Some(Event::Closed(_)) => {
                                show_soon(move || account::signup_again(&app))
                            }
                            Some(Event::ChannelLinks {
                                channel,
                                links,
                                lines,
                            }) => show_soon(move || {
                                invite_links::show(&app, &channel, &links, &lines)
                            }),
                            Some(Event::ContactLinks { links, lines }) => {
                                show_soon(move || invite_links::show_contact(&app, &links, &lines))
                            }
                            Some(Event::PublicChannels {
                                domain,
                                channels,
                                more,
                                ..
                            }) => show_soon(move || {
                                public_list::show(&app, domain.as_deref(), &channels, more)
                            }),
                            Some(Event::JoinRequests {
                                channel,
                                waiting,
                                lines,
                                ..
                            }) => show_soon(move || {
                                public_list::requests(&app, &channel, &waiting, &lines)
                            }),
                            _ => {}
                        }
                    }
                    while let Ok(text) = links_rx.try_recv() {
                        if text == IPC_QUIT || text == IPC_SHOW {
                            incoming(&app, &text);
                        } else {
                            // A link may ask a question first.
                            let app = app.clone();
                            show_soon(move || incoming(&app, &text));
                        }
                    }
                }))
            });
        }

        // A link the app was started with goes through the pump too, so
        // its question is asked once the window is up.
        let start_link = links_tx.clone();

        // Listen for other copies of the app.
        let service = links::ipc_service();
        if !cfg!(windows) {
            // A socket left over from a crash would block the new one.
            let _ = std::fs::remove_file(&service);
        }
        let ipc = IPCServer::new(move |topic| {
            if topic != IPC_TOPIC {
                return None;
            }
            let tx = links_tx.clone();
            Some(
                IPCConnection::builder()
                    .on_execute(move |_topic, data, format| {
                        let _ = tx.send(ipc_text(data, format));
                        wake_pump();
                        true
                    })
                    .build(),
            )
        });
        if ipc.create(&service) {
            Box::leak(Box::new(ipc));
        }
        #[cfg(target_os = "macos")]
        mac::app_events(&_wx_app, start_link.clone());

        // The Channel menu follows the selection: admin commands only for
        // a channel this device administers.
        for (tab, list) in conversation_lists.into_iter().enumerate() {
            if Section::at(tab).is_some_and(Section::holds_conversations) {
                let changed = app.clone();
                list.on_selection_changed(move |_| {
                    if let Ok(mut a) = changed.try_borrow_mut() {
                        a.selection_changed();
                    }
                });
                list.on_mouse_right_up(|_| account::soon(conversation_menu));
            } else {
                // A request is answered, and the reports are opened, with
                // Enter or a double-click.
                let id = if tab == REQUESTS {
                    ID_REQUEST_ANSWER
                } else {
                    ID_ADMIN_REPORTS
                };
                list.on_item_double_clicked(move |_| {
                    account::soon(move |app| action(app, id));
                });
            }
            release_talk_on(&list, &app);
        }
        // Another row of the sidebar is another section: its page is
        // shown, and for a conversation section the history and menus
        // follow its selected conversation.
        {
            let app = app.clone();
            sidebar.on_selection_changed(move |_| {
                if let Ok(mut a) = app.try_borrow_mut() {
                    a.sidebar_changed();
                }
            });
        }
        release_talk_on(&sidebar, &app);
        release_talk_on(&pages, &app);
        // The sidebar starts with the sections every account has.
        app.borrow_mut().refresh_sidebar();

        // The mouse does what the keys do: a double-click in the history
        // list is Enter, and a right-click on either list opens the menu
        // of what is selected in it (the list box cannot say which row
        // is under the pointer, so the click itself selects nothing).
        history.on_item_double_clicked(|_| account::soon(|app| action(app, ID_H_PLAY)));
        history.on_mouse_right_up(|_| account::soon(history_menu));

        // Logging in.
        let on_login = {
            let app = app.clone();
            move || {
                if native_fields.is_shown() {
                    app.borrow_mut().login()
                } else {
                    account::browser_login(&app, false, false)
                }
            }
        };
        {
            let go = on_login.clone();
            login_button.on_click(move |_| go());
        }
        {
            let go = on_login.clone();
            server.on_text_enter(move |_| go());
        }
        password.on_text_enter(move |_| on_login());
        {
            let app = app.clone();
            browser_button.on_click(move |_| account::browser_login(&app, false, true));
        }
        {
            let app = app.clone();
            forgot.on_click(move |_| {
                let mut a = app.borrow_mut();
                if a.engine.is_some() {
                    return;
                }
                let username = a.w.username.get_value().trim().to_owned();
                if !username.contains('@') {
                    a.status_line("Enter your Hermod address first.");
                    a.w.username.set_focus();
                    return;
                }
                let server = a.form_server.clone();
                a.start(Login {
                    server,
                    username,
                    secret: Secret::Reset,
                    remember_as: None,
                    key_store: None,
                    keep_trying: false,
                });
            });
        }
        {
            let app = app.clone();
            signup_button.on_click(move |_| {
                account::browser_login(&app, true, false);
            });
        }
        server.on_text_changed(move |_| {
            let text = server.get_value();
            password.change_value("");
            native_fields.show(false);
            login_page.layout();
            if account::pasted_link(&text) {
                server.change_value("");
                account::soon(move |app| account::open_link(app, &text, false));
            }
        });
        // A link pasted where the address goes is opened, not kept in the
        // box: a login link asks to log in, an invitation opens Create an
        // account, a channel link is added once logged in.
        username.on_text_changed(move |_| {
            let text = username.get_value();
            if account::pasted_link(&text) {
                username.change_value("");
                account::soon(move |app| account::open_link(app, &text, false));
            }
        });

        // Menus and buttons.
        {
            let app = app.clone();
            frame.on_menu(move |event| action(&app, event.get_id()));
        }
        for (b, id) in std::iter::once(talk_button).chain(others.iter().cloned()) {
            let app = app.clone();
            b.on_click(move |_| action(&app, id));
        }
        {
            let app = app.clone();
            message.on_text_enter(move |_| action(&app, ID_SEND_MESSAGE));
        }
        // Nothing is selected yet: no message field, no buttons for it.
        app.borrow_mut().refresh_conversation_controls();

        // Hold the talk key (backtick unless changed) anywhere on the
        // conversation page to talk. Key presses reach the frame's char
        // hook first, whatever has focus.
        {
            let app = app.clone();
            frame.on_char_hook(move |event| {
                let WindowEventData::Keyboard(key) = &event else {
                    event.skip(true);
                    return;
                };
                let code = key.get_key_code();
                let Ok(mut a) = app.try_borrow_mut() else {
                    event.skip(true);
                    return;
                };
                // Alt and F10 hand the keyboard to the menu bar, which
                // keeps the talk key's release from us.
                if (a.key_held || a.latch.waiting())
                    && matches!(code, Some(WXK_ALT | WXK_MENU | WXK_F10))
                {
                    a.stop_talking_because("the menu bar took the keyboard.");
                }
                // A talk key that types a character types it in the
                // message field.
                let typing = a.w.message.has_focus() && code.is_some_and(talk_key::edits_text);
                if code == Some(a.talk_key)
                    && !key.control_down()
                    && !key.alt_down()
                    && a.logged_in()
                    && !typing
                {
                    if !a.key_held {
                        a.talk_key_down();
                    }
                    return; // swallow key repeat while held
                }
                // Ctrl+Tab and F6, where the menu's own keys did not
                // take them first.
                if a.logged_in() && !key.alt_down() {
                    let id = match code {
                        Some(WXK_TAB) if key.control_down() => Some(if key.shift_down() {
                            ID_SECTION_PREVIOUS
                        } else {
                            ID_SECTION_NEXT
                        }),
                        Some(WXK_F6) if !key.control_down() => Some(if key.shift_down() {
                            ID_PANE_PREVIOUS
                        } else {
                            ID_PANE_NEXT
                        }),
                        _ => None,
                    };
                    if let Some(id) = id {
                        drop(a);
                        account::soon(move |app| action(app, id));
                        return;
                    }
                }
                // Enter on a section of the sidebar goes into its list;
                // the arrow keys only choose the section.
                if matches!(code, Some(WXK_RETURN | WXK_NUMPAD_ENTER)) && a.w.sidebar.has_focus() {
                    a.focus_pane(Pane::List);
                    return;
                }
                // Enter answers the selected request, or opens the
                // reports.
                if code == Some(WXK_RETURN)
                    && !a.section.holds_conversations()
                    && a.w.lists[a.section.index()].has_focus()
                {
                    let id = if a.section == Section::Requests {
                        ID_REQUEST_ANSWER
                    } else {
                        ID_ADMIN_REPORTS
                    };
                    drop(a);
                    account::soon(move |app| action(app, id));
                    return;
                }
                // The conversation list's menu: the Applications key or
                // Shift+F10.
                if a.section.holds_conversations()
                    && a.w.lists[a.section.index()].has_focus()
                    && (code == Some(WXK_WINDOWS_MENU)
                        || (code == Some(WXK_F10) && key.shift_down()))
                {
                    drop(a);
                    account::soon(conversation_menu);
                    return;
                }
                // Escape in the message field: no longer a reply.
                if code == Some(WXK_ESCAPE) && a.w.message.has_focus() && a.replying.is_some() {
                    a.replying = None;
                    a.refresh_conversation_controls();
                    a.say("Not a reply any more.");
                    return;
                }
                // The history list's own keys: Enter plays or replies,
                // Escape stops, the Applications key or Shift+F10 opens
                // its menu.
                if a.w.history.has_focus() {
                    let menu_key = code == Some(WXK_WINDOWS_MENU)
                        || (code == Some(WXK_F10) && key.shift_down());
                    if menu_key || code == Some(WXK_RETURN) {
                        drop(a);
                        account::soon(move |app| {
                            if menu_key {
                                history_menu(app)
                            } else {
                                action(app, ID_H_PLAY)
                            }
                        });
                        return;
                    }
                    if code == Some(WXK_ESCAPE) {
                        a.send(Command::StopPlaying);
                        return;
                    }
                    // Control+O: to the message a reply answers.
                    if code == Some('O' as i32)
                        && key.control_down()
                        && !key.shift_down()
                        && !key.alt_down()
                    {
                        a.go_to_original();
                        return;
                    }
                }
                drop(a);
                event.skip(true);
            });
        }
        // The microphone never stays on behind the user's back: switching
        // to another window, minimising, or a dialog opening ends any
        // turn, Ctrl+T's too. Opening a menu ends a held one, since the
        // menu keeps the key's release from us.
        {
            let app = app.clone();
            frame.on_activate(move |event| {
                if let WindowEventData::Activate(data) = &event {
                    let active = data.is_active();
                    with_app(&app, move |a| {
                        let changed = a.active != active;
                        a.active = active;
                        if changed {
                            a.tell_viewing();
                        }
                        if !active {
                            a.stop_talking_because("the window lost focus.");
                        }
                    });
                }
                event.skip(true);
            });
        }
        {
            let app = app.clone();
            frame.on_menu_opened(move |event| {
                with_app(&app, |a| {
                    if a.key_held || a.latch.waiting() {
                        a.stop_talking_because("the menu opened.");
                    }
                });
                event.skip(true);
            });
        }
        // Key releases only go to the focused control, so every control on
        // the page listens for them.
        release_talk_on(&history, &app);
        release_talk_on(&message, &app);
        release_talk_on(&activity, &app);
        release_talk_on(&main_page, &app);
        release_talk_on(&book, &app);
        release_talk_on(&frame, &app);
        for (b, _) in std::iter::once(talk_button).chain(others.iter().cloned()) {
            release_talk_on(&b, &app);
        }

        {
            let app = app.clone();
            frame.on_close(move |event| {
                // Closing keeps a saved login; only Log out forgets it.
                {
                    let mut a = app.borrow_mut();
                    // Alt+F4 or the close button, with that setting on:
                    // to the notification area instead. File, Quit, and
                    // Windows shutting down, still quit.
                    // On macOS closing the window always keeps Hermod
                    // running; Quit, and the system logging out, quit.
                    let keep_running = if cfg!(target_os = "macos") {
                        !SYSTEM_QUIT.load(std::sync::atomic::Ordering::Relaxed)
                    } else {
                        cfg!(any(windows, target_os = "linux")) && a.tray_settings.close
                    };
                    if keep_running && !a.quitting && veto_close(&event) {
                        // Vetoed.
                        a.hide_to_tray();
                        return;
                    }
                    a.give_back_browser_login();
                    a.engine = None;
                    a.global = None;
                    // The icon would keep the app running.
                    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                    if let Some(icon) = a.tray.take() {
                        icon.remove_icon();
                        icon.destroy();
                    }
                }
                PUMP.with(|p| {
                    if let Ok(mut p) = p.try_borrow_mut() {
                        p.take();
                    }
                });
                event.skip(true);
            });
        }

        let fs = BoxSizer::builder(Orientation::Vertical).build();
        fs.add(&book, 1, SizerFlag::Expand, 0);
        frame.set_sizer(fs, true);
        frame.centre();
        frame.show(true);

        // Log in by itself where possible: a link we were opened with,
        // once the user says yes to it, or the login saved last time.
        let link = started_with;
        if link.is_some() || !app.borrow_mut().login_saved() {
            server.set_focus();
        } else if app.borrow().tray_settings.start {
            // Logging in by itself, with nothing to ask: out of the way.
            app.borrow_mut().hide_to_tray();
        }
        if let Some(link) = link {
            let _ = start_link.send(link);
            wake_pump();
        }
        if crashed.is_some() {
            // Once the window is up and the pump runs.
            account::soon(crash_dialog);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_names_the_server_once() {
        assert_eq!(
            window_title("kim@example.org", Some("Example Server")),
            "Hermod - kim on Example Server"
        );
        for name in [None, Some("   ")] {
            assert_eq!(
                window_title("kim@example.org", name),
                "Hermod - kim on example.org"
            );
        }
    }

    #[test]
    fn only_channel_admins_and_owners_can_edit_the_welcome() {
        assert!(!can_edit_welcome(None));
        assert!(!can_edit_welcome(Some(Level::Moderator)));
        assert!(can_edit_welcome(Some(Level::Admin)));
        assert!(can_edit_welcome(Some(Level::Owner)));
        assert!(welcome_change("Hi", None).is_none());
        assert!(welcome_change("Hi", Some("Hi".into())).is_none());
        assert!(
            matches!(welcome_change("Hi",Some("Hello".into())),Some(Moderate::Welcome(s)) if s=="Hello")
        );
        assert!(
            matches!(welcome_change("Hi",Some(String::new())),Some(Moderate::Welcome(s)) if s.is_empty())
        );
    }

    /// The keys of the section shown's own menu.
    fn section_keys(section: Section, new_public: bool, new_local: bool) -> Vec<&'static str> {
        section_actions(section, new_public, new_local)
            .into_iter()
            .filter_map(|(_, label, _)| label.split_once('\t').map(|(_, key)| key))
            .collect()
    }

    /// Ctrl+N makes something new in each section that has something to
    /// make, and only for those who may: no public or local channel for
    /// those the server does not let make them. The section keys are
    /// free in the rest of the menu bar, which uses no Ctrl+N, Ctrl+F or
    /// Ctrl+B.
    #[test]
    fn each_section_has_its_own_keys() {
        for section in [Section::Contacts, Section::Private] {
            assert!(section_keys(section, false, false).contains(&"Ctrl+N"));
        }
        for section in [Section::Public, Section::Local] {
            assert!(section_keys(section, true, true).contains(&"Ctrl+N"));
            assert!(!section_keys(section, false, false).contains(&"Ctrl+N"));
            assert!(section_keys(section, false, false).contains(&"Ctrl+F"));
        }
        let ids = |section| -> Vec<i32> {
            section_actions(section, false, false)
                .into_iter()
                .map(|(id, _, _)| id)
                .collect()
        };
        assert!(!ids(Section::Public).contains(&ID_NEW_PUBLIC));
        assert!(!ids(Section::Local).contains(&ID_NEW_LOCAL));
        assert_eq!(section_keys(Section::Requests, false, false), ["Ctrl+B"]);
        for section in Section::ALL {
            let keys = section_keys(section, true, true);
            for key in &keys {
                assert_eq!(keys.iter().filter(|k| *k == key).count(), 1, "{key}");
                assert!(
                    ["Ctrl+N", "Ctrl+F", "Ctrl+B", "Ctrl+Shift+A"].contains(key),
                    "{key} in {section:?}"
                );
            }
        }
        // Each menu title's letter is its own.
        let letters: Vec<char> = Section::ALL
            .into_iter()
            .map(|s| {
                let title = section_menu_title(s);
                let at = title.find('&').unwrap();
                title[at + 1..].chars().next().unwrap().to_ascii_lowercase()
            })
            .collect();
        for letter in &letters {
            // File, Talk, Conversations, Channel, Status, Admin, Help.
            assert!(!"ftcnsdh".contains(*letter), "{letter}");
        }
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn ipc_text_from_windows_is_utf16() {
        let link = "hermod://login?address=kim%40example.org&token=abc";
        let mut data = utf16(link);
        data.extend([0, 0]);
        assert_eq!(ipc_text(&data, IPCFormat::UnicodeText), link);
        assert_eq!(ipc_text(&utf16("show"), IPCFormat::UnicodeText), "show");
        assert_eq!(
            ipc_text(&utf16("Bjørn ✓"), IPCFormat::UnicodeText),
            "Bjørn ✓"
        );
        // An odd last byte is dropped, not a panic.
        assert_eq!(ipc_text(&[b's', 0, b'h'], IPCFormat::UnicodeText), "s");
    }

    #[test]
    fn the_installer_can_ask_the_running_copy_to_close() {
        let version = |list: &[&str]| version_argument(list.iter().map(|a| a.to_string()));
        assert_eq!(
            version(&["-V"]),
            Some(format!("hermod {}", hermod_core::VERSION))
        );
        assert!(version(&["--version"]).unwrap().contains(", commit "));
        assert_eq!(version(&["hermod://x"]), None);
        let args = |list: &[&str]| wants_quit(list.iter().map(|a| a.to_string()));
        assert!(args(&["--quit"]));
        assert!(args(&["--QUIT "]));
        assert!(!args(&[]));
        assert!(!args(&["hermod://channel/hermod.test/quit"]));
    }

    #[test]
    fn every_kind_of_link_is_taken_from_the_command_line() {
        let args = |list: &[&str]| link_in_args(list.iter().map(|a| a.to_string()));
        for link in [
            "hermod://login?address=kim%40hermod.test&token=abc",
            "hermod://invite?domain=hermod.test&code=abcdefghijklmnop",
            "hermod://channel/hermod.test/Book%20club",
            "HERMOD://channel/hermod.test/x",
        ] {
            assert_eq!(args(&["--flag", link]).as_deref(), Some(link));
        }
        assert_eq!(args(&[]), None);
        assert_eq!(args(&["--flag", "https://example.org"]), None);
    }

    /// A copy started with a link that carries a ticket, or that works
    /// like a password, never runs on as the app: the running copy is
    /// told, or a copy with an empty command line is started and told.
    #[test]
    fn a_link_with_a_ticket_does_not_stay_on_the_apps_command_line() {
        let plan = |list: &[&str], another_runs| {
            let args: Vec<String> = list.iter().map(|a| a.to_string()).collect();
            start_plan(&args, another_runs)
        };
        let public = "hermod://channel/hermod.test/Book%20club";
        let invite_only =
            "hermod://channel/hermod.test/Den#AAECAwQFBgcICQoLDA0ODw.AAAAAAAAAAAAAAAAAAAAAA";
        let local = "hermod://local-channel/hermod.test/Den#AAECAwQFBgcICQoLDA0ODw";
        let contact = "hermod://contact/hermod.test/kim#AAECAwQFBgcICQoLDA0ODw";
        let login = "hermod://login?address=kim%40hermod.test&token=abc";
        let invite = "hermod://invite?domain=hermod.test&code=abcdefghijklmnop";
        // Another copy runs: it gets whatever this one was started with.
        for link in [public, invite_only, local, contact, login, invite] {
            assert_eq!(plan(&[link], true), Start::Tell(link.to_string()));
        }
        assert_eq!(plan(&[], true), Start::Tell(IPC_SHOW.to_string()));
        assert_eq!(plan(&["--quit"], true), Start::Tell(IPC_QUIT.to_string()));
        assert_eq!(
            plan(&["--quit", contact], true),
            Start::Tell(IPC_QUIT.to_string())
        );
        // No copy runs. A link with a ticket, a key or a login in it is
        // handed to a copy started without it.
        for link in [
            invite_only,
            local,
            contact,
            login,
            invite,
            "https://example.org/open#invite?domain=example.org&code=abcdefghijklmnop",
            "https://example.org/open#channel/example.net/Den?k=short",
            "https://example.org/open#contact/example.net/kim?t=short",
        ] {
            assert_eq!(plan(&[link], false), Start::HandOver(link.to_string()));
            assert_eq!(
                plan(&["--flag", &link.to_uppercase()], false),
                Start::HandOver(link.to_uppercase())
            );
        }
        // A link to a public channel carries nothing to keep, and
        // nothing at all is the usual start.
        assert_eq!(plan(&[public], false), Start::Run(Some(public.to_string())));
        assert_eq!(plan(&[], false), Start::Run(None));
        // Asked to close the running copy when none runs: nothing
        // starts, with a link or without.
        assert_eq!(plan(&["--quit"], false), Start::End);
        assert_eq!(plan(&["--quit", contact], false), Start::End);
    }

    #[test]
    fn ipc_text_elsewhere_is_utf8() {
        assert_eq!(ipc_text(b"show\0", IPCFormat::Utf8Text), "show");
        assert_eq!(ipc_text(b" show \0\0junk", IPCFormat::Text), "show");
        assert_eq!(ipc_text("Bjørn".as_bytes(), IPCFormat::Utf8Text), "Bjørn");
        assert_eq!(ipc_text(&[], IPCFormat::UnicodeText), "");
    }
}

#[cfg(test)]
#[test]
fn review_section_keys_are_present_and_distinct_from_main_buttons() {
    for section in Section::ALL {
        let mut used =
            std::collections::HashSet::from(['a', 'i', 'y', 'w', 'e', 's', 'k', 'u', 'g']);
        for (label, _) in buttons_of(section) {
            let access = label
                .split_once('&')
                .and_then(|(_, after)| after.chars().next())
                .unwrap_or_else(|| panic!("no access key on {label}"));
            assert!(
                used.insert(access.to_ascii_lowercase()),
                "duplicate access key on {label}"
            );
        }
    }
}
