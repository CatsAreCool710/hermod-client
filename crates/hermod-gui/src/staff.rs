//! Staff tools: a channel's settings, as far as one's level on its staff
//! allows, and the server's tools for its moderators, admins and owners:
//! reports, channels, blocked channel names and staff. Also reporting
//! someone, which anyone may.

use std::collections::HashSet;

use hermod_core::commands::{self, Item};
use hermod_core::engine::{
    self, AccountAct, Command, Moderate, ReportAct, ReportForward, ReportPick, ReportRequest,
    ReportWho, ServerChannelAction, StaffMember,
};
use hermod_core::history::{HistoryItem, ItemKind};
use hermod_proto::moderation::Level;
use hermod_proto::{
    AccountInfo, AdminRequest, CaseDetail, CaseSummary, ClientMessage, ReportCategory,
    ReportOutcome, ReportState, ServerChannel, ServerRole, Target,
};
use wxdragon::prelude::*;

use crate::account::{button, button_row, cancel_button, finish, tell, text};
use crate::{App, Shared, ask, ask_with, choose, confirm, with_app};

fn matches(rows: &[String], filter: &str) -> Vec<usize> {
    let filter = filter.trim().to_lowercase();
    rows.iter()
        .enumerate()
        .filter_map(|(i, row)| row.to_lowercase().contains(&filter).then_some(i))
        .collect()
}

pub(crate) fn accounts_dialog(app: &Shared, frame: &Frame, accounts: Vec<AccountInfo>, me: String) {
    use std::rc::Rc;
    let dialog = Dialog::builder(frame, "Accounts").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let filter = crate::account::field(&dialog, &sizer, "Filter &accounts", TextCtrlStyle::empty());
    let list = labelled_list(&dialog, &sizer, "Accounts on this &server", 200);
    let detail = text(&dialog, &sizer, "");
    let actions = labelled_list(&dialog, &sizer, "&Actions for the selected account", 130);
    let row = button_row(&dialog, &sizer);
    let act = button(&dialog, &row, "&Use selected action");
    act.set_default();
    cancel_button(&dialog, &row, "Close");
    let rows: Vec<_> = accounts.iter().map(account_row).collect();
    let accounts = Rc::new(accounts);
    let shown = Rc::new(std::cell::RefCell::new(Vec::<usize>::new()));
    let pick = {
        let accounts = accounts.clone();
        let shown = shown.clone();
        let role = app.borrow().role;
        move || {
            let i = *shown.borrow().get(list.get_selection()? as usize)?;
            let account = &accounts[i];
            let choices = if account.role == Some(ServerRole::Owner)
                || account.name.eq_ignore_ascii_case(&me)
            {
                vec![]
            } else {
                account_choices(Some(account), role)
            };
            Some((account.name.clone(), choices))
        }
    };
    let update = {
        let pick = pick.clone();
        move || {
            let (name, choices) = pick().unwrap_or_default();
            detail.set_label(&if name.is_empty() {
                "No match".into()
            } else {
                format!("Actions for {name}")
            });
            act.enable(!choices.is_empty());
            actions.clear();
            if choices.is_empty() {
                actions.append("No actions available");
            }
            for choice in choices {
                actions.append(choice.label());
            }
            actions.set_selection(0, true);
        }
    };
    let redraw = {
        let update = update.clone();
        move || {
            let indices = matches(&rows, &filter.get_value());
            let labels = indices.iter().map(|&i| rows[i].clone()).collect::<Vec<_>>();
            *shown.borrow_mut() = indices;
            fill(&list, &labels, "No matching accounts");
            update();
        }
    };
    redraw();
    filter.on_text_changed(move |_| redraw());
    crate::editing::ordinary(filter);
    list.on_selection_changed(move |_| update());
    let app = app.clone();
    act.on_click(move |_| {
        let Some((name, choices)) = pick() else {
            return;
        };
        let Some(action) = actions
            .get_selection()
            .and_then(|i| choices.get(i as usize))
            .copied()
        else {
            return;
        };
        // A refreshed role or restriction must not turn the selected action into another.
        let allowed = {
            let a = app.borrow();
            a.admin
                .as_ref()
                .and_then(|admin| admin.accounts.iter().find(|p| p.name == name))
                .is_some_and(|p| {
                    p.role != Some(ServerRole::Owner)
                        && account_choices(Some(p), a.role).contains(&action)
                })
        };
        if !allowed {
            detail.set_label("This account changed. Reopen Accounts for its latest actions.");
            return;
        }
        act_on_account(&app, &dialog, &name, &name, action);
    });
    finish(&dialog, sizer);
    filter.set_focus();
    dialog.show_modal();
    dialog.destroy();
}

pub(crate) fn review_signups(
    app: &Shared,
    frame: &Frame,
    pending: Vec<hermod_proto::PendingSignup>,
    rows: Vec<String>,
) {
    use std::rc::Rc;
    let dialog = Dialog::builder(frame, "Sign-up requests").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let list = labelled_list(&dialog, &sizer, "&Sign-ups waiting for approval", 250);
    fill(&list, &rows, "No sign-ups are waiting.");
    let state = text(&dialog, &sizer, "Select a request.");
    let row = button_row(&dialog, &sizer);
    let pending = Rc::new(pending);
    let sent = Rc::new(std::cell::RefCell::new(HashSet::new()));
    for (label, approve) in [("&Approve", true), ("&Reject...", false)] {
        let (app, pending, sent) = (app.clone(), pending.clone(), sent.clone());
        button(&dialog, &row, label).on_click(move |_| {
            let Some(index) = list.get_selection().map(|i| i as usize) else {
                return;
            };
            let Some(request) = pending.get(index) else {
                return;
            };
            let name = request.name.clone();
            if sent.borrow().contains(&name) {
                state.set_label("Already sent. Reopen Sign-up requests for the latest list.");
                return;
            }
            if !app.borrow().admin.as_ref().is_some_and(|a| {
                a.pending.iter().any(|p| {
                    p.name == name && p.note == request.note && p.verified_at == request.verified_at
                })
            }) {
                state.set_label("This request changed. Reopen Sign-up requests.");
                return;
            }
            if !approve
                && !confirm(
                    &dialog,
                    &format!("Reject {name}? Their request is deleted."),
                    "Reject",
                )
            {
                return;
            }
            sent.borrow_mut().insert(name.clone());
            state.set_label(&format!(
                "Decision sent for {name}. Check Activity for the result."
            ));
            app.borrow().send_msg(ClientMessage::Admin(if approve {
                AdminRequest::Approve { name }
            } else {
                AdminRequest::Reject { name }
            }));
            if let Some(next) = (index + 1..pending.len())
                .chain(0..index)
                .find(|i| !sent.borrow().contains(&pending[*i].name))
            {
                list.set_selection(next as u32, true);
            }
            list.set_focus();
        });
    }
    cancel_button(&dialog, &row, "Close");
    finish(&dialog, sizer);
    list.set_focus();
    dialog.show_modal();
    dialog.destroy();
}

#[cfg(test)]
#[test]
fn account_filter_keeps_original_row_indices() {
    let names = ["Ana".into(), "Sam".into(), "Kim".into()];
    assert_eq!(matches(&names, " kIM "), vec![2]);
    assert_eq!(matches(&names, "a"), vec![0, 1]);
    assert!(matches(&names, "no match").is_empty());
}

#[derive(Clone, Copy)]
pub(crate) enum Identity {
    Name,
    Address,
}

impl Identity {
    fn label(self, address: &str, account: &str) -> String {
        match self {
            Self::Name => engine::person_for(address, account).to_owned(),
            Self::Address => address.to_owned(),
        }
    }
}

struct People {
    identity: Identity,
    channel: String,
    list: ListBox,
    names: Vec<String>,
}

thread_local! {
    static PEOPLE:std::cell::RefCell<Option<People>>= const {std::cell::RefCell::new(None)};
}

fn unique_names(names: impl IntoIterator<Item = String>, me: &str) -> Vec<String> {
    let mut names: Vec<_> = names
        .into_iter()
        .filter(|n| !n.eq_ignore_ascii_case(me) && !hermod_proto::is_echo(n))
        .collect();
    names.sort_by_cached_key(|s| s.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// A picker consumes only the audience requested for this channel.
pub(crate) fn offer_members(
    target: &Target,
    hearers: &[engine::Hearer],
    away: &[String],
    elsewhere: &[String],
    me: &str,
) -> bool {
    PEOPLE.with(|current| {
        let mut current = current.borrow_mut();
        let Some(view) = current.as_mut() else {
            return false;
        };
        if target != &Target::Channel(view.channel.clone()) {
            return false;
        }
        let people = hearers
            .iter()
            .map(|p| p.address.clone())
            .chain(away.iter().cloned())
            .chain(elsewhere.iter().cloned());
        view.names = unique_names(people, me);
        let labels: Vec<_> = view
            .names
            .iter()
            .map(|name| view.identity.label(name, me))
            .collect();
        fill(&view.list, &labels, "No other members listed");
        true
    })
}

/// A typed address (including a whole domain for Ban) is still available
/// for someone who has already left or is outside the contact list.
pub(crate) fn pick_person(
    app: &Shared,
    parent: &dyn WxWidget,
    channel: Option<&str>,
    question: &str,
    title: &str,
    identity: Identity,
) -> Option<String> {
    let dialog = Dialog::builder(parent, title).build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    text(&dialog, &sizer, question);
    let list = labelled_list(
        &dialog,
        &sizer,
        if channel.is_some() {
            "&Members"
        } else {
            "&Contacts"
        },
        200,
    );
    let other = crate::account::ordinary_field(
        &dialog,
        &sizer,
        "&Name, like kim, or kim@example.org for another server",
        TextCtrlStyle::empty(),
    );
    let status = text(&dialog, &sizer, "");
    let row = button_row(&dialog, &sizer);
    let ok = button(&dialog, &row, title);
    ok.set_default();
    cancel_button(&dialog, &row, "Cancel");
    let names = if channel.is_some() {
        Vec::new()
    } else {
        let a = app.borrow();
        unique_names(
            a.all_items[crate::CONTACTS]
                .iter()
                .filter_map(|item| match item {
                    Item::Contact(c) => Some(c.address.clone()),
                    _ => None,
                }),
            &a.address,
        )
    };
    let account = app.borrow().address.clone();
    let labels: Vec<_> = names
        .iter()
        .map(|name| identity.label(name, &account))
        .collect();
    fill(
        &list,
        &labels,
        if channel.is_some() {
            "Reading members..."
        } else {
            "No contacts"
        },
    );
    PEOPLE.with(|current| {
        current.replace(Some(People {
            identity,
            channel: channel.unwrap_or_default().into(),
            list,
            names,
        }))
    });
    if let Some(channel) = channel {
        app.borrow()
            .send(Command::WhoCanHear(Target::Channel(channel.to_string())));
    }
    let answer = std::rc::Rc::new(std::cell::RefCell::new(None));
    let result = answer.clone();
    ok.on_click(move |_| {
        let typed = other.get_value();
        let chosen = if typed.trim().is_empty() {
            PEOPLE.with(|current| {
                current
                    .borrow()
                    .as_ref()?
                    .names
                    .get(list.get_selection()? as usize)
                    .cloned()
            })
        } else {
            let typed = typed.trim();
            Some(match engine::domain_of(&account) {
                Some(home) if !typed.starts_with('@') => full_address(typed, &home),
                _ => typed.to_string(),
            })
        };
        if let Some(name) = chosen {
            result.replace(Some(name));
            dialog.end_modal(ID_OK);
        } else {
            status.set_label("Select a person or type a name.");
            other.set_focus();
        }
    });
    finish(&dialog, sizer);
    list.set_focus();
    dialog.show_modal();
    PEOPLE.with(|current| current.replace(None));
    dialog.destroy();
    answer.take()
}

#[cfg(test)]
#[test]
fn picker_shows_the_full_identity_for_reports_and_key_changes() {
    let me = "sam@example.org";
    assert_eq!(Identity::Name.label("Kim@example.org", me), "Kim");
    assert_eq!(
        Identity::Address.label("Kim@example.org", me),
        "Kim@example.org"
    );
    assert_eq!(
        Identity::Name.label("Kim@example.net", me),
        "Kim@example.net"
    );
}

#[cfg(test)]
#[test]
fn picker_lists_each_other_person_once() {
    assert_eq!(
        unique_names(
            ["Kim@example.org", "Sam@example.org", "kim@example.org"].map(String::from),
            "sam@example.org"
        ),
        ["Kim@example.org"]
    );
}

/// How wide the staff tools' lists are, in DIPs.
const LIST_WIDTH: i32 = 520;

// ---------------------------------------------------------------------
// Words, without windows.

/// What `level` lets someone do in `channel`, in words.
pub(crate) fn level_words(channel: &str, level: Level) -> String {
    match level {
        Level::Moderator => format!(
            "You are a Moderator of {channel}: you can kick people, delete messages and interrupt whoever is talking. Its Admins and Owners do the rest."
        ),
        Level::Admin => format!(
            "You are an Admin of {channel}: you can also ban people, change its settings and choose its Moderators. Only its Owners choose Admins and Owners or delete it."
        ),
        Level::Owner => format!(
            "You are an Owner of {channel}: you can do everything, including choosing its Admins and Owners and deleting it."
        ),
    }
}

/// Private ownership changes by handover. A public co-owner must be local
/// and accept the resulting offer. Names still have to resolve to a verified
/// local member in the engine.
fn levels_to_give(mine: Level, public_home: Option<&str>, who: &str) -> Vec<Option<Level>> {
    let local = public_home
        .is_some_and(|home| hermod_proto::is_own_domain(hermod_proto::split_address(who).1, home));
    match mine {
        Level::Owner if local => vec![
            Some(Level::Owner),
            Some(Level::Admin),
            Some(Level::Moderator),
            None,
        ],
        Level::Owner => vec![Some(Level::Admin), Some(Level::Moderator), None],
        Level::Admin => vec![Some(Level::Moderator), None],
        Level::Moderator => Vec::new(),
    }
}

/// Whether someone at `mine` may change the level of someone at `theirs`.
pub(crate) fn may_change(mine: Level, theirs: Level, private: bool) -> bool {
    (mine == Level::Owner && !(private && theirs == Level::Owner))
        || (mine == Level::Admin && theirs == Level::Moderator)
}

/// A level as a choice reads.
fn level_choice(level: Option<Level>) -> &'static str {
    match level {
        Some(Level::Owner) => "Offer ownership to a member on this server. They have to accept.",
        Some(Level::Admin) => "Admin: bans, settings and Moderators",
        Some(Level::Moderator) => "Moderator: kicks people, deletes messages",
        None => "Not on the staff",
    }
}

/// A row of a channel's staff: "Kim (kim@example.org): Owner".
pub(crate) fn staff_row(m: &StaffMember) -> String {
    if m.name == m.address {
        format!("{}: {}", m.address, commands::level_word(m.level))
    } else {
        format!(
            "{} ({}): {}",
            m.name,
            m.address,
            commands::level_word(m.level)
        )
    }
}

/// The server roles an owner gives from the app, `None` taking the role:
/// owners are made on the server itself.
pub(crate) const ROLES_TO_GIVE: [Option<ServerRole>; 3] =
    [Some(ServerRole::Moderator), Some(ServerRole::Admin), None];

/// A server role as a choice reads.
fn role_choice(role: Option<ServerRole>) -> &'static str {
    match role {
        Some(ServerRole::Moderator) => {
            "Moderator: reports, public channels and reported private channels"
        }
        Some(ServerRole::Admin) => {
            "Admin: that, and accounts, sign-ups, bots, announcements and blocked channel names"
        }
        Some(ServerRole::Owner) => "Owner",
        None => "None: not on the server's staff",
    }
}

/// An account as the server's lists show it: "Sam, Admin, bot".
pub(crate) fn account_row(a: &AccountInfo) -> String {
    let mut row = a.name.clone();
    if let Some(role) = a.role {
        row += ", ";
        row += commands::role_word(role);
    }
    if a.bot {
        row += ", bot";
    }
    if a.disabled {
        row += ", disabled";
    }
    if let Some(until) = a.suspended_until {
        row += &format!(
            ", suspended until {}",
            hermod_core::history::when_full(until)
        );
    }
    if a.restricted {
        row += ", kept out of public channels";
    }
    if a.local_locked {
        row += ", local to this server, set by the Admins";
    } else if a.local {
        row += ", local to this server";
    }
    row
}

/// What the staff can do to an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccountChoice {
    Warn,
    Suspend,
    Unsuspend,
    Restrict,
    Unrestrict,
    Disable,
    Enable,
    MakeLocal,
    MakeFederated,
    RemoveBot,
    CloseAccount,
}

impl AccountChoice {
    /// As the list of actions names it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            AccountChoice::Warn => "Warn...",
            AccountChoice::Suspend => "Suspend...",
            AccountChoice::Unsuspend => "End the suspension",
            AccountChoice::Restrict => "Keep out of public channels...",
            AccountChoice::Unrestrict => "Let back into public channels",
            AccountChoice::Disable => "Disable...",
            AccountChoice::CloseAccount => "Close account permanently...",
            AccountChoice::Enable => "Enable...",
            AccountChoice::MakeLocal => "Make local to this server...",
            AccountChoice::MakeFederated => "Let reach other servers again",
            AccountChoice::RemoveBot => "Remove the bot label...",
        }
    }
}

/// What a staff member with `role` is offered for an account: for one
/// the server listed, what fits how it stands now; for one it did not
/// (whoever a report is about), each way round. Suspending is for
/// admins, and disabling and making an account local to the server are
/// offered only from the list of accounts.
pub(crate) fn account_choices(
    account: Option<&AccountInfo>,
    role: Option<ServerRole>,
) -> Vec<AccountChoice> {
    use AccountChoice::*;
    let admin = role >= Some(ServerRole::Admin);
    let mut choices = vec![Warn];
    match account {
        Some(a) => {
            if admin {
                choices.push(if a.suspended_until.is_some() {
                    Unsuspend
                } else {
                    Suspend
                });
            }
            choices.push(if a.restricted { Unrestrict } else { Restrict });
            if admin {
                choices.push(if a.disabled { Enable } else { Disable });
                // One the person made local themself can be set by the
                // admins too, so that only they change it back.
                if !a.local_locked {
                    choices.push(MakeLocal);
                }
                if a.local {
                    choices.push(MakeFederated);
                }
                if a.bot {
                    choices.push(RemoveBot);
                }
                choices.push(CloseAccount);
            }
        }
        None => {
            if admin {
                choices.extend([Suspend, Unsuspend]);
            }
            choices.extend([Restrict, Unrestrict]);
        }
    }
    choices
}

/// The lengths a suspension is offered at, in seconds; the last choice
/// asks for another.
const SUSPEND_LENGTHS: [(&str, u64); 5] = [
    ("1 hour", 3600),
    ("1 day", 86_400),
    ("3 days", 3 * 86_400),
    ("7 days", 7 * 86_400),
    ("30 days", 30 * 86_400),
];

/// Asks what a warning, a suspension or keeping someone out of public
/// channels needs, and sends it. `who` is the account's name or
/// address, or `#N` for whoever report N is about; `said` is how the
/// questions name them.
pub(crate) fn act_on_account(
    app: &Shared,
    parent: &dyn WxWidget,
    who: &str,
    said: &str,
    choice: AccountChoice,
) {
    let send = |act| {
        app.borrow().send(Command::StaffAccount {
            who: who.to_string(),
            act,
        });
    };
    let admin = |request| app.borrow().send_msg(ClientMessage::Admin(request));
    let name = who.to_string();
    match choice {
        AccountChoice::Warn => {
            if let Some(text) = ask(
                parent,
                &format!(
                    "The warning for {said}. Their apps show it once, as from the server's Admins. Write it yourself: do not quote a report in it."
                ),
                "Warn",
            ) {
                send(AccountAct::Warn { text });
            }
        }
        AccountChoice::Suspend => {
            let mut lengths: Vec<String> =
                SUSPEND_LENGTHS.iter().map(|(l, _)| l.to_string()).collect();
            lengths.push("Another length...".into());
            let Some(chosen) = choose(
                parent,
                &format!("How long is {said} suspended?"),
                "Suspend",
                &lengths,
                3,
            ) else {
                return;
            };
            let seconds = match SUSPEND_LENGTHS.get(chosen) {
                Some((_, seconds)) => *seconds,
                None => {
                    let Some(typed) = ask(
                        parent,
                        "How long, from one minute to five years, as in 12h, 7d or 2w:",
                        "Suspend",
                    ) else {
                        return;
                    };
                    match commands::suspend_seconds(&typed) {
                        Some(seconds) => seconds,
                        None => {
                            tell(
                                app,
                                format!(
                                    "{typed} is not a length of time from one minute to five years: try 7d, 12h or 30m."
                                ),
                                false,
                            );
                            return;
                        }
                    }
                }
            };
            let Some(reason) = ask_with(
                parent,
                &format!("The reason, which {said} is told. Leave it empty for none."),
                "Suspend",
                "",
            ) else {
                return;
            };
            if confirm(
                parent,
                &format!(
                    "Suspend {said} until {}? They are logged out on every device at once and cannot log in until then.",
                    commands::suspended_until(seconds)
                ),
                "Suspend",
            ) {
                send(AccountAct::Suspend { seconds, reason });
            }
        }
        AccountChoice::Unsuspend => send(AccountAct::Unsuspend),
        AccountChoice::Restrict => {
            let Some(reason) = ask_with(
                parent,
                &format!(
                    "Why {said} is kept out of public channels, for the server's record. They are not told the reason. Leave it empty for none."
                ),
                "Keep out of public channels",
                "",
            ) else {
                return;
            };
            if confirm(
                parent,
                &format!(
                    "Keep {said} out of public channels? They are removed from the public channels they have open, and can open and create none until you let them back in. Contacts and private channels are not touched."
                ),
                "Keep out of public channels",
            ) {
                send(AccountAct::Restrict { reason });
            }
        }
        AccountChoice::Unrestrict => send(AccountAct::Unrestrict),
        AccountChoice::CloseAccount => app.borrow().send(Command::ReviewClosure(name)),
        AccountChoice::Disable => {
            if confirm(
                parent,
                &format!("Disable {said}? They are logged out on every device at once."),
                "Disable account",
            ) {
                admin(AdminRequest::Disable { name });
            }
        }
        AccountChoice::Enable => {
            if confirm(
                parent,
                &format!("Enable {said}, so they can log in again?"),
                "Enable account",
            ) {
                admin(AdminRequest::Enable { name });
            }
        }
        AccountChoice::MakeLocal => {
            if confirm(
                parent,
                &hermod_core::commands::local_account_question(said),
                "Make local to this server",
            ) {
                admin(AdminRequest::SetLocalAccount { name, local: true });
            }
        }
        AccountChoice::MakeFederated => {
            admin(AdminRequest::SetLocalAccount { name, local: false });
        }
        AccountChoice::RemoveBot => {
            if confirm(
                parent,
                &format!("{said} has the bot label. Remove it?"),
                "Bot label",
            ) {
                admin(AdminRequest::RejectBot { name });
            }
        }
    }
}

/// Lets a staff member choose what to do to an account, then does it.
/// `account` is the account as the server listed it, if it did.
pub(crate) fn account_actions(
    app: &Shared,
    parent: &dyn WxWidget,
    who: &str,
    said: &str,
    account: Option<&AccountInfo>,
) {
    let role = app.borrow().role;
    let choices = account_choices(account, role);
    let labels: Vec<String> = choices.iter().map(|c| c.label().to_string()).collect();
    if let Some(chosen) = choose(
        parent,
        &format!("What to do with {said}?"),
        "Account",
        &labels,
        0,
    ) {
        act_on_account(app, parent, who, said, choices[chosen]);
    }
}

/// What the app says of reports it had not seen: nothing when there are
/// none.
pub(crate) fn new_reports_words(new: usize) -> Option<String> {
    match new {
        0 => None,
        1 => Some("A new report is waiting for the server's Admins: see Admin, Reports.".into()),
        n => Some(format!(
            "{n} new reports are waiting for the server's Admins: see Admin, Reports."
        )),
    }
}

/// What to say of sign-ups (`people`) and bots asking to be let in that
/// were not told of before.
pub(crate) fn new_requests_words(people: &[String], bots: &[String]) -> Vec<String> {
    let mut said = Vec::new();
    match people {
        [] => {}
        [one] => said.push(format!(
            "{one} asks for an account: see Admin, Sign-up requests."
        )),
        many => said.push(format!(
            "{} people ask for an account: see Admin, Sign-up requests.",
            many.len()
        )),
    }
    match bots {
        [] => {}
        [one] => said.push(format!(
            "The bot {one} asks to be approved: see Admin, Bot requests."
        )),
        many => said.push(format!(
            "{} bots ask to be approved: see Admin, Bot requests.",
            many.len()
        )),
    }
    said
}

/// The names in a list of channel names, typed one a line or separated
/// by commas, each once.
pub(crate) fn channel_names(typed: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in typed.split([',', '\n', '\r']).map(str::trim) {
        if !name.is_empty()
            && !names
                .iter()
                .any(|n| hermod_proto::channel_key(n) == hermod_proto::channel_key(name))
        {
            names.push(name.to_string());
        }
    }
    names
}

// ---------------------------------------------------------------------
// Building the dialogs.

/// A label, then its list, made in that order so screen readers name the
/// list by the label.
fn labelled_list(dialog: &Dialog, sizer: &BoxSizer, label: &str, height: i32) -> ListBox {
    let border = dialog.from_dip_int(crate::GAP);
    let label = StaticText::builder(dialog).with_label(label).build();
    sizer.add(
        &label,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        border,
    );
    let list = ListBox::builder(dialog)
        .with_size(dialog.from_dip(Size::new(LIST_WIDTH, height)))
        .build();
    sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, border);
    list
}

/// Puts `rows` in `list`, or `empty` for none, keeping the selection on
/// the row it was on as far as it can.
fn fill(list: &ListBox, rows: &[String], empty: &str) {
    let (index, text) = (list.get_selection(), list.get_string_selection());
    list.clear();
    if rows.is_empty() {
        list.append(empty);
    }
    for row in rows {
        list.append(row);
    }
    list.set_selection(selection_kept(index, text.as_deref(), rows), true);
}

/// Which of `rows` is selected after a list is filled again: the row
/// that reads as the selected one did, wherever it is now. A list that
/// changes while it is open, because a report or a request came in or
/// went, would otherwise leave the selection on whatever row took the
/// old one's place, and the next button would act on that one. With no
/// such row, the selection stays at its place, or on the last row.
fn selection_kept(index: Option<u32>, text: Option<&str>, rows: &[String]) -> u32 {
    let last = rows.len().max(1) as u32 - 1;
    let at = index.unwrap_or(0).min(last);
    let Some(text) = text else {
        return at;
    };
    // The same text more than once: the one nearest to where it was.
    rows.iter()
        .enumerate()
        .filter(|(_, row)| row.as_str() == text)
        .map(|(i, _)| i as u32)
        .min_by_key(|i| i.abs_diff(at))
        .unwrap_or(at)
}

/// The row selected in `list`, if it is one of `rows` (not the line saying
/// there are none).
fn picked<'a, T>(list: &ListBox, rows: &'a [T]) -> Option<&'a T> {
    list.get_selection().and_then(|i| rows.get(i as usize))
}

// ---------------------------------------------------------------------
// Reporting.

/// Most items listed in a report that starts from an item: it and the
/// ones before it.
const LISTED_BEFORE: usize = 10;

/// Most items listed in a report about a person or a channel.
const LISTED_LATEST: usize = 10;

/// How wide a report's text boxes are, and how tall, in DIPs.
const REPORT_WIDTH: i32 = 480;
const NOTE_HEIGHT: i32 = 80;
const REVIEW_HEIGHT: i32 = 240;

/// A report as the person is filling it in: what the Report dialog
/// shows, kept so that Back from the review brings it back as it was.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReportDraft {
    about: ReportWho,
    /// How whom or what it is about is called: "Kim", or "the channel
    /// Lobby".
    name: String,
    conversation: Option<Target>,
    /// The items offered, oldest first, each with whether it is ticked.
    /// Nothing that is not listed can be sent.
    listed: Vec<(HistoryItem, bool)>,
    category: ReportCategory,
    note: String,
    /// Recordings of the ticked voice messages go too.
    recordings: bool,
    welcome: bool,
    /// The other server it concerns, if any: only then is passing it on
    /// asked about.
    other: Option<String>,
    pass: bool,
    named: bool,
    pass_note: bool,
    /// The report also goes to the staff of the channel it happened
    /// in, and whether with the reporter's name. Asked about only for a
    /// report about a person with items from a channel.
    to_staff: bool,
    staff_named: bool,
    /// Whoever it is about is blocked too, once it is sent. Asked about
    /// only for a person.
    block: bool,
    /// Why the draft this was filled in from was not sent, if it was
    /// filled in from one.
    resumed: Option<String>,
}

/// Whether two reports name the same person or the same channel. `own`
/// is this account's server.
fn same_who(a: &ReportWho, b: &ReportWho, own: &str) -> bool {
    match (a, b) {
        (ReportWho::Person(a), ReportWho::Person(b)) => {
            hermod_proto::same_address(&full_address(a.trim(), own), &full_address(b.trim(), own))
        }
        (ReportWho::Channel(a), ReportWho::Channel(b)) => a.trim().eq_ignore_ascii_case(b.trim()),
        _ => false,
    }
}

/// A listed item as the Report dialog reads it: as in the history, and
/// for a voice message whether its recording is here to send.
pub(crate) fn report_line(item: &HistoryItem) -> String {
    match item.kind {
        ItemKind::Voice {
            downloaded: false, ..
        } => format!(
            "{}, recording not on this device: Play the recording downloads it",
            item.line()
        ),
        _ => item.line(),
    }
}

impl ReportDraft {
    /// A report about `about`, called `name`, with `listed` offered.
    /// `contact` says whether a person is one of this account's
    /// contacts: someone who is not is most often reported for spam.
    pub(crate) fn new(
        about: ReportWho,
        name: String,
        conversation: Option<Target>,
        listed: Vec<(HistoryItem, bool)>,
        contact: bool,
        other: Option<String>,
    ) -> Self {
        let category = match &about {
            ReportWho::Person(_) if !contact => ReportCategory::Spam,
            _ => ReportCategory::Harassment,
        };
        ReportDraft {
            welcome: matches!(about, ReportWho::Channel(_)),
            about,
            name,
            conversation,
            listed,
            category,
            note: String::new(),
            recordings: true,
            other,
            // What the apps start with: it stays on this server.
            pass: false,
            named: false,
            pass_note: false,
            to_staff: false,
            staff_named: false,
            block: false,
            resumed: None,
        }
    }

    /// Fills this in from the draft of a report about the same person
    /// or channel that was not sent: what happened, the note and the
    /// choices as they were, and the same items ticked where they are
    /// listed. What is listed stays as it is.
    pub(crate) fn resume(&mut self, kept: &engine::ReportDraftShown) {
        let was = &kept.request;
        if let Some(category) = was.category {
            self.category = category;
        }
        self.note = was.note.clone();
        if !was.items.is_empty() {
            self.recordings = was.items.iter().any(|pick| pick.audio);
            if was.conversation == self.conversation {
                for (item, ticked) in &mut self.listed {
                    *ticked = was.items.iter().any(|pick| pick.item == item.id);
                }
            }
        }
        self.pass = was.forward != ReportForward::No;
        self.named = was.forward == ReportForward::WithName;
        self.welcome = was.welcome;
        self.pass_note = was.forward_note;
        self.to_staff = was.channel_staff;
        self.staff_named = was.channel_staff_named;
        self.block = was.block;
        self.resumed = Some(kept.reason.clone());
    }

    /// The channel whose staff the report can also go to: the one its
    /// items are from, for a report about a person.
    pub(crate) fn staff_channel(&self) -> Option<&str> {
        match (&self.about, &self.conversation) {
            (ReportWho::Person(_), Some(Target::Channel(name))) => Some(name),
            _ => None,
        }
    }

    /// The dialog's title: "Report Kim to example.org's admins".
    pub(crate) fn title(&self, own: &str) -> String {
        format!("Report {} to {own}'s Admins", self.name)
    }

    /// What the dialog says before anything else.
    pub(crate) fn intro(&self) -> String {
        let mut said = match self.resumed.as_deref() {
            Some("") => "This is filled in from your draft, which your server has not answered. "
                .to_string(),
            Some(reason) => {
                format!("This is filled in from your draft, which was not sent: {reason} ")
            }
            None => String::new(),
        };
        said.push_str(&match &self.about {
            ReportWho::Person(_) => format!(
                "Only what you tick below is sent, with your note. {} is not told who reported.",
                self.name
            ),
            ReportWho::Channel(_) => "Only what you tick below is sent, with your note. The channel's staff are not told who reported.".to_string(),
        });
        if let (ReportWho::Person(_), Some(Target::Contact(_))) = (&self.about, &self.conversation)
        {
            said.push_str(&format!(
                " {} may be able to tell it was you, since only you two are in this conversation.",
                self.name
            ));
        }
        said.push_str(" Staff can't read or hear your conversations. If someone reports a message, staff see what that person chose to send them.");
        said.push_str(" What is sent is a copy in plain words and plain recordings: it is not proof of what was said.");
        said
    }

    /// Whether a voice message is listed, so that recordings are asked
    /// about.
    fn has_voice(&self) -> bool {
        self.listed
            .iter()
            .any(|(item, _)| matches!(item.kind, ItemKind::Voice { .. }))
    }

    /// The report as the engine is asked for it.
    pub(crate) fn request(&self) -> ReportRequest {
        let forward = match (self.other.is_some() && self.pass, self.named) {
            (false, _) => ReportForward::No,
            (true, false) => ReportForward::Allowed,
            (true, true) => ReportForward::WithName,
        };
        ReportRequest {
            category: Some(self.category),
            note: self.note.trim().to_string(),
            items: self
                .listed
                .iter()
                .filter(|(_, ticked)| *ticked)
                .map(|(item, _)| ReportPick {
                    item: item.id,
                    audio: self.recordings,
                })
                .collect(),
            welcome: self.welcome && matches!(self.about, ReportWho::Channel(_)),
            forward,
            forward_note: forward != ReportForward::No && self.pass_note,
            channel_staff: self.to_staff && self.staff_channel().is_some(),
            channel_staff_named: self.to_staff
                && self.staff_named
                && self.staff_channel().is_some(),
            block: self.block && matches!(self.about, ReportWho::Person(_)),
            ..ReportRequest::about(self.about.clone(), self.conversation.clone())
        }
    }
}

/// The latest items of `history` to list in a report about a person
/// (`from`, an address, or anyone for a channel), none ticked. The app's
/// own notes and the reporter's own items are left out.
pub(crate) fn latest_of(history: &[HistoryItem], from: Option<&str>) -> Vec<(HistoryItem, bool)> {
    let mut listed: Vec<(HistoryItem, bool)> = history
        .iter()
        .rev()
        .filter(|i| !i.own && !i.from.is_empty())
        .filter(|i| from.is_none_or(|from| hermod_proto::same_address(&i.from, from)))
        .take(LISTED_LATEST)
        .map(|i| (i.clone(), false))
        .collect();
    listed.reverse();
    listed
}

/// `who` as a full address: as typed if it names a server, else on
/// `own`, this account's server.
pub(crate) fn full_address(who: &str, own: &str) -> String {
    match hermod_proto::split_address(who) {
        (_, Some(_)) => who.to_string(),
        (name, None) => format!("{name}@{own}"),
    }
}

/// Whether `address` is one of this account's contacts in `items`, the
/// conversation lists. `own` is this account's server.
fn is_contact(items: &[Vec<Item>; 6], address: &str, own: &str) -> bool {
    items.iter().flatten().any(|i| {
        matches!(i, Item::Contact(c)
            if hermod_proto::same_address(&full_address(&c.name, own), address))
    })
}

/// Opens the Report dialog about `who` (a contact's name or an address),
/// with their latest items in `conversation` listed if its history is
/// the one shown.
pub(crate) fn report_person(app: &Shared, who: &str, conversation: Option<Target>) {
    let draft = {
        let a = app.borrow();
        let own = engine::domain_of(&a.address).unwrap_or_default();
        let address = full_address(who, &own);
        if hermod_proto::same_address(&address, &a.address) {
            None
        } else {
            let listed = if conversation.is_some() && a.history_of == conversation {
                latest_of(&a.history, Some(&address))
            } else {
                Vec::new()
            };
            let other = engine::report_server(&a.address, who, conversation.as_ref());
            Some(ReportDraft::new(
                ReportWho::Person(address.clone()),
                address.clone(),
                // Items come from a conversation; without any, the
                // report names none.
                conversation.filter(|_| !listed.is_empty()),
                listed,
                is_contact(&a.items, &address, &own),
                other,
            ))
        }
    };
    match draft {
        Some(draft) => report_dialog(app, resumed(app, draft)),
        None => app.borrow_mut().say("You cannot report yourself."),
    }
}

/// Opens the Report dialog about whoever sent `item` of `conversation`:
/// the item and the ones before it are listed, with it and a few earlier
/// ones of its sender ticked. What is ticked goes as plain words and
/// plain recordings, never as signed messages.
pub(crate) fn report_item(app: &Shared, item: &HistoryItem, conversation: Target) {
    if item.own {
        app.borrow_mut().say("That one is yours.");
        return;
    }
    if item.from.is_empty() {
        app.borrow_mut()
            .say("That one is a note from the app, not from a person.");
        return;
    }
    let draft = {
        let a = app.borrow();
        let own = engine::domain_of(&a.address).unwrap_or_default();
        let mut listed = if a.history_of.as_ref() == Some(&conversation) {
            engine::listed_for(&a.history, item.id, LISTED_BEFORE)
        } else {
            Vec::new()
        };
        if listed.is_empty() {
            listed.push((item.clone(), true));
        }
        let other = engine::report_server(&a.address, &item.from, Some(&conversation));
        ReportDraft::new(
            ReportWho::Person(item.from.clone()),
            full_address(&item.from, &own),
            Some(conversation),
            listed,
            is_contact(&a.items, &item.from, &own),
            other,
        )
    };
    // Reported from an item, its items are the ones meant: a draft
    // gives the note and the choices, not the ticks.
    let listed = draft.listed.clone();
    let mut draft = resumed(app, draft);
    draft.listed = listed;
    report_dialog(app, draft);
}

/// `draft` filled in from the draft this computer keeps of a report
/// about the same person or channel that was not sent, if there is one.
fn resumed(app: &Shared, mut draft: ReportDraft) -> ReportDraft {
    let a = app.borrow();
    let own = engine::domain_of(&a.address).unwrap_or_default();
    if let Some(kept) = a
        .report_drafts
        .iter()
        .rev()
        .find(|kept| same_who(&kept.request.about, &draft.about, &own))
    {
        draft.resume(kept);
    }
    draft
}

/// Reports someone from the selected conversation: the contact itself, or
/// someone in the channel, asked for.
pub(crate) fn report_from_selection(app: &Shared) {
    let (frame, selected) = {
        let a = app.borrow();
        (a.w.frame, a.selected().cloned())
    };
    match selected {
        Some(Item::Contact(c)) if !hermod_proto::is_echo(&c.name) => {
            report_person(app, &c.name, Some(Target::Contact(c.name.clone())));
        }
        Some(Item::Channel(c)) => {
            let Some(who) = pick_person(
                app,
                &frame,
                Some(&c.name),
                &format!("Who in {} to report?", c.name),
                "Report",
                Identity::Address,
            ) else {
                return;
            };
            report_person(app, &who, Some(Target::Channel(c.name)));
        }
        _ => app.borrow_mut().say("Select a contact or a channel first."),
    }
}

/// Opens the Report dialog about the selected channel, with its latest
/// items listed, none ticked. The reporter can include the welcome message
/// if this computer has it.
pub(crate) fn report_channel(app: &Shared) {
    let draft = {
        let a = app.borrow();
        match a.selected().cloned() {
            Some(Item::Channel(c)) => {
                let conversation = Target::Channel(c.name.clone());
                let listed = if a.history_of.as_ref() == Some(&conversation) {
                    latest_of(&a.history, None)
                } else {
                    Vec::new()
                };
                // The server the channel is on, if another.
                let other = engine::report_server(&a.address, &c.name, None);
                Some(ReportDraft::new(
                    ReportWho::Channel(c.name.clone()),
                    format!("the channel {}", c.name),
                    Some(conversation),
                    listed,
                    true,
                    other,
                ))
            }
            _ => None,
        }
    };
    match draft {
        Some(draft) => report_dialog(app, resumed(app, draft)),
        None => app.borrow_mut().say("Select a channel first."),
    }
}

/// A label, then a text box of several lines, made in that order so
/// screen readers name the box by the label.
fn text_box(
    dialog: &Dialog,
    sizer: &BoxSizer,
    label: &str,
    height: i32,
    style: TextCtrlStyle,
) -> TextCtrl {
    let border = dialog.from_dip_int(crate::GAP);
    let label = StaticText::builder(dialog).with_label(label).build();
    sizer.add(
        &label,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        border,
    );
    let control = TextCtrl::builder(dialog)
        .with_style(TextCtrlStyle::MultiLine | style)
        .with_size(dialog.from_dip(Size::new(REPORT_WIDTH, height)))
        .build();
    sizer.add(&control, 1, SizerFlag::Expand | SizerFlag::All, border);
    control
}

/// The Report dialog: what happened, what is sent, a note, and whether
/// another server's admins may get it. Review asks the engine for
/// the report in words; nothing is sent from here.
pub(crate) fn report_dialog(app: &Shared, mut draft: ReportDraft) {
    let (frame, own, staff_channel) = {
        let a = app.borrow();
        // Not offered for a channel whose rules say it takes none.
        let staff_channel = draft
            .staff_channel()
            .filter(|name| {
                !a.items
                    .iter()
                    .flatten()
                    .any(|i| matches!(i, Item::Channel(c) if c.name == *name && c.no_reports))
            })
            .map(str::to_string);
        (
            a.w.frame,
            engine::domain_of(&a.address).unwrap_or_default(),
            staff_channel,
        )
    };
    if staff_channel.is_none() {
        draft.to_staff = false;
    }
    let dialog = Dialog::builder(&frame, &draft.title(&own)).build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    text(&dialog, &sizer, &draft.intro());

    let label = StaticText::builder(&dialog)
        .with_label("&What happened")
        .build();
    sizer.add(
        &label,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let chosen = ReportCategory::ALL
        .iter()
        .position(|c| *c == draft.category)
        .unwrap_or(0);
    let what = Choice::builder(&dialog)
        .with_choices(
            ReportCategory::ALL
                .iter()
                .map(|c| c.label().to_string())
                .collect(),
        )
        .with_selection(Some(chosen as u32))
        .build();
    sizer.add(&what, 0, SizerFlag::Expand | SizerFlag::All, gap);

    let items = (!draft.listed.is_empty()).then(|| {
        let label = StaticText::builder(&dialog)
            .with_label("What will be &sent")
            .build();
        sizer.add(
            &label,
            0,
            SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
            gap,
        );
        let list = CheckListBox::builder(&dialog)
            .with_size(dialog.from_dip(Size::new(REPORT_WIDTH, 140)))
            .build();
        for (n, (item, ticked)) in draft.listed.iter().enumerate() {
            list.append(&report_line(item));
            list.check(n as u32, *ticked);
        }
        crate::account::first_item_on_focus(&list);
        sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, gap);
        list
    });
    // A voice message can be heard before it goes: the recording
    // played is the one the report copies. One that is not here is
    // downloaded first, and is then here to send.
    let playing = match (&items, &draft.conversation) {
        (Some(list), Some(conversation)) if draft.has_voice() => {
            let voices: Vec<Option<i64>> = draft
                .listed
                .iter()
                .map(|(item, _)| matches!(item.kind, ItemKind::Voice { .. }).then_some(item.id))
                .collect();
            let row = button_row(&dialog, &sizer);
            let play = button(&dialog, &row, "&Play the recording");
            let stop = button(&dialog, &row, "S&top playing");
            {
                let (app, list, conversation) = (app.clone(), *list, conversation.clone());
                play.on_click(move |_| {
                    let voice = list
                        .get_selection()
                        .and_then(|i| voices.get(i as usize).copied().flatten());
                    match voice {
                        Some(id) => app.borrow().send(Command::PlayItem {
                            conversation: conversation.clone(),
                            id,
                        }),
                        None => tell(&app, "Select a voice message in the list first.", false),
                    }
                });
            }
            {
                let app = app.clone();
                stop.on_click(move |_| app.borrow().send(Command::StopPlaying));
            }
            true
        }
        _ => false,
    };
    let welcome = matches!(draft.about, ReportWho::Channel(_)).then(|| {
        let b = CheckBox::builder(&dialog)
            .with_label("Include the channel's &welcome message if available")
            .build();
        b.set_value(draft.welcome);
        sizer.add(&b, 0, SizerFlag::All, gap);
        b
    });
    let recordings = draft.has_voice().then(|| {
        let b = CheckBox::builder(&dialog)
            .with_label("Include the &recordings of voice messages you tick")
            .build();
        b.set_value(draft.recordings);
        sizer.add(&b, 0, SizerFlag::All, gap);
        b
    });
    let note = text_box(
        &dialog,
        &sizer,
        "&Note for the Admins (optional)",
        NOTE_HEIGHT,
        TextCtrlStyle::empty(),
    );
    note.change_value(&draft.note);
    crate::editing::ordinary(note);
    let passing = draft.other.clone().map(|other| {
        let pass = CheckBox::builder(&dialog)
            .with_label(&format!("&Let {own} pass this on to {other}'s Admins"))
            .build();
        pass.set_value(draft.pass);
        sizer.add(&pass, 0, SizerFlag::All, gap);
        let named = CheckBox::builder(&dialog)
            .with_label("&Include my name if it is passed on")
            .build();
        named.set_value(draft.named);
        sizer.add(&named, 0, SizerFlag::All, gap);
        let pass_note = CheckBox::builder(&dialog)
            .with_label("Pass my n&ote on too")
            .build();
        pass_note.set_value(draft.pass_note);
        sizer.add(&pass_note, 0, SizerFlag::All, gap);
        (pass, named, pass_note)
    });
    let to_staff = staff_channel.as_ref().map(|channel| {
        let also = CheckBox::builder(&dialog)
            .with_label(&format!("&Also send to {channel}'s Admins"))
            .build();
        also.set_value(draft.to_staff);
        sizer.add(&also, 0, SizerFlag::All, gap);
        let named = CheckBox::builder(&dialog)
            .with_label(&format!("Include my name &for {channel}'s Admins"))
            .build();
        named.set_value(draft.staff_named);
        sizer.add(&named, 0, SizerFlag::All, gap);
        (also, named)
    });
    let block = matches!(draft.about, ReportWho::Person(_)).then(|| {
        let b = CheckBox::builder(&dialog)
            .with_label(&format!("&Block {} too", draft.name))
            .build();
        b.set_value(draft.block);
        sizer.add(&b, 0, SizerFlag::All, gap);
        b
    });
    let row = button_row(&dialog, &sizer);
    let review = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label("Re&view...")
        .build();
    row.add(&review, 0, SizerFlag::All, gap / 2);
    review.set_default();
    cancel_button(&dialog, &row, "Cancel");
    finish(&dialog, sizer);
    what.set_focus();
    let filled = loop {
        if dialog.show_modal() != ID_OK {
            break false;
        }
        if let Some(category) = what
            .get_selection()
            .and_then(|i| ReportCategory::ALL.get(i as usize))
        {
            draft.category = *category;
        }
        if let Some(list) = &items {
            for (n, (_, ticked)) in draft.listed.iter_mut().enumerate() {
                *ticked = list.is_checked(n as u32);
            }
        }
        if let Some(b) = &welcome {
            draft.welcome = b.get_value();
        }
        if let Some(b) = &recordings {
            draft.recordings = b.get_value();
        }
        draft.note = note.get_value();
        if let Some((pass, named, pass_note)) = &passing {
            draft.pass = pass.get_value();
            draft.named = named.get_value();
            draft.pass_note = pass_note.get_value();
        }
        if let Some((also, named)) = &to_staff {
            draft.to_staff = also.get_value();
            draft.staff_named = named.get_value();
        }
        if let Some(b) = &block {
            draft.block = b.get_value();
        }
        if draft.note.trim().chars().count() > hermod_proto::MAX_REPORT_NOTE {
            MessageDialog::builder(
                &dialog,
                "The note is too long: at most 1,000 characters.",
                "Report",
            )
            .with_style(MessageDialogStyle::OK)
            .build()
            .show_modal();
            note.set_focus();
            continue;
        }
        break true;
    };
    dialog.destroy();
    if playing {
        // Nothing plays on over what comes next.
        app.borrow().send(Command::StopPlaying);
    }
    if !filled {
        return;
    }
    // The engine makes the report and gives it back in words: the
    // review opens when it comes.
    let request = draft.request();
    let mut a = app.borrow_mut();
    a.report_draft = Some(draft);
    a.send(Command::ReportReview(request));
}

/// The report came back in words: shows it for reading, exactly as it
/// goes. Send sends it; Back returns to the Report dialog as it was.
pub(crate) fn review_dialog(app: &Shared, request: ReportRequest, report: String) {
    let (frame, draft, kept) = {
        let mut a = app.borrow_mut();
        (a.w.frame, a.report_draft.take(), a.draft_review.take())
    };
    // Only a report filled in here, or a draft chosen here, is shown:
    // not one another program working Hermod asked for.
    let draft = draft.filter(|d| d.request() == request);
    if draft.is_none() && kept.as_ref() != Some(&request) {
        return;
    }
    let dialog = Dialog::builder(&frame, "Review the report").build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let shown = text_box(
        &dialog,
        &sizer,
        "This is &exactly what is sent",
        REVIEW_HEIGHT,
        TextCtrlStyle::ReadOnly,
    );
    shown.change_value(&report);
    let row = button_row(&dialog, &sizer);
    let send = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label("&Send")
        .build();
    row.add(&send, 0, SizerFlag::All, gap / 2);
    send.set_default();
    // A draft from the list has no dialog to go back to.
    cancel_button(
        &dialog,
        &row,
        if draft.is_some() { "&Back" } else { "Cancel" },
    );
    finish(&dialog, sizer);
    shown.set_focus();
    let answer = dialog.show_modal();
    dialog.destroy();
    if answer == ID_OK {
        app.borrow().send(Command::Report(request));
    } else if let Some(draft) = draft {
        report_dialog(app, draft);
    }
}

/// File, Report drafts: the reports that were not sent, which this
/// computer keeps, to read one again and send it, or to delete it.
pub(crate) fn report_drafts_dialog(app: &Shared) {
    let frame = app.borrow().w.frame;
    let dialog = Dialog::builder(&frame, "Report drafts").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    text(
        &dialog,
        &sizer,
        "The reports that were not sent, oldest first. This computer keeps them; your server does not have them. Review and send shows one exactly as it goes, and nothing is sent until you choose Send there.",
    );
    let list = labelled_list(&dialog, &sizer, "&Drafts", 160);
    let row = button_row(&dialog, &sizer);
    let review = button(&dialog, &row, "&Review and send...");
    let delete = button(&dialog, &row, "D&elete...");
    cancel_button(&dialog, &row, "Close");
    finish(&dialog, sizer);
    {
        let mut a = app.borrow_mut();
        let rows: Vec<String> = a.report_drafts.iter().map(|d| d.line.clone()).collect();
        fill(&list, &rows, NO_DRAFTS);
        a.drafts_view = Some(ToolView { list });
        // The engine answers with the list as it stands.
        a.send(Command::ReportDrafts(engine::ReportDraftAct::List));
    }
    let selected = {
        let app = app.clone();
        move || {
            let a = app.borrow();
            list.get_selection()
                .and_then(|i| a.report_drafts.get(i as usize).cloned())
        }
    };
    {
        let (app, selected) = (app.clone(), selected.clone());
        review.on_click(move |_| {
            let Some(draft) = selected() else {
                tell(&app, "Select a draft first.", false);
                return;
            };
            {
                let mut a = app.borrow_mut();
                a.draft_review = Some(draft.request.clone());
                a.send(Command::ReportDrafts(engine::ReportDraftAct::Review(
                    draft.number,
                )));
            }
            // The review opens on the main window when the report comes.
            dialog.end_modal(ID_CANCEL);
        });
    }
    {
        let app = app.clone();
        delete.on_click(move |_| {
            let Some(draft) = selected() else {
                tell(&app, "Select a draft first.", false);
                return;
            };
            if confirm(
                &dialog,
                &format!(
                    "Delete draft {} from this computer? The report in it is not sent.",
                    draft.number
                ),
                "Delete",
            ) {
                // The engine answers with the list as it then stands.
                app.borrow()
                    .send(Command::ReportDrafts(engine::ReportDraftAct::Delete(
                        draft.number,
                    )));
            }
        });
    }
    list.set_focus();
    dialog.show_modal();
    app.borrow_mut().drafts_view = None;
    dialog.destroy();
}

/// What the Report drafts dialog's list says when there is none.
const NO_DRAFTS: &str = "No report drafts on this computer.";

/// File, Reports you sent: the reports this account's server still
/// holds, to take one back while the admins have not resolved it.
pub(crate) fn sent_reports_dialog(app: &Shared) {
    let frame = app.borrow().w.frame;
    let dialog = Dialog::builder(&frame, "Reports you sent").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    text(
        &dialog,
        &sizer,
        "The reports your server holds from you, newest first. One that reads received can be taken back: what it held is deleted from the server. One that reads looked at was resolved by the Admins; you are not told what they did.",
    );
    let list = labelled_list(&dialog, &sizer, "&Reports", 160);
    let row = button_row(&dialog, &sizer);
    let withdraw = button(&dialog, &row, "&Withdraw...");
    cancel_button(&dialog, &row, "Close");
    finish(&dialog, sizer);
    fill(&list, &[], "Loading...");
    {
        let mut a = app.borrow_mut();
        a.sent_reports.clear();
        a.sent_view = Some(ToolView { list });
        a.send(Command::SentReports);
    }
    {
        let app = app.clone();
        withdraw.on_click(move |_| {
            let picked = {
                let a = app.borrow();
                list.get_selection()
                    .map(|i| i as usize)
                    .and_then(|i| a.sent_reports.get(i).map(|r| (i, r.state)))
            };
            let Some((at, state)) = picked else {
                tell(&app, "Select a report first.", false);
                return;
            };
            if state != ReportState::Open {
                tell(
                    &app,
                    "Only a report the Admins have not resolved can be taken back.",
                    false,
                );
                return;
            }
            if confirm(
                &dialog,
                "Take this report back? What it held is deleted from your server, and its Admins no longer see it.",
                "Withdraw",
            ) {
                let a = app.borrow();
                a.send(Command::WithdrawReport(at + 1));
                // The list again, as it stands after that.
                a.send(Command::SentReports);
            }
        });
    }
    list.set_focus();
    dialog.show_modal();
    app.borrow_mut().sent_view = None;
    dialog.destroy();
}

/// Reports about a channel, for its staff: the reports members sent to
/// the channel's admins, which this device keeps.
pub(crate) fn channel_reports_dialog(app: &Shared) {
    let (frame, selected) = {
        let a = app.borrow();
        (a.w.frame, a.selected().cloned())
    };
    let Some(Item::Channel(c)) = selected else {
        app.borrow_mut().say("Select a channel first.");
        return;
    };
    if c.level.is_none() {
        app.borrow_mut().say(&format!(
            "Only {}'s Admins read the reports sent to them.",
            c.name
        ));
        return;
    }
    let channel = c.name.clone();
    let dialog = Dialog::builder(&frame, &format!("Reports about {channel}")).build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    text(
        &dialog,
        &sizer,
        &format!(
            "What members sent to {channel}'s Admins, oldest first. Each is what its reporter copied: it is not signed, so it is not proof of what was said or of who sent it. They are kept on this device only. Act with what the channel gives you: kick, ban, or delete an item."
        ),
    );
    let list = labelled_list(&dialog, &sizer, "&Reports", 160);
    let row = button_row(&dialog, &sizer);
    let read = button(&dialog, &row, "R&ead...");
    let delete = button(&dialog, &row, "&Delete...");
    cancel_button(&dialog, &row, "Close");
    finish(&dialog, sizer);
    fill(&list, &[], "Loading...");
    {
        let mut a = app.borrow_mut();
        a.channel_reports.clear();
        a.channel_reports_view = Some((channel.clone(), ToolView { list }));
        a.send(Command::ChannelReports {
            channel: channel.clone(),
            act: engine::ChannelReportAct::List,
        });
    }
    let selected = {
        let app = app.clone();
        move || {
            let a = app.borrow();
            list.get_selection()
                .and_then(|i| a.channel_reports.get(i as usize).cloned())
        }
    };
    {
        let (app, selected) = (app.clone(), selected.clone());
        read.on_click(move |_| {
            let Some(report) = selected() else {
                tell(&app, "Select a report first.", false);
                return;
            };
            let shown = Dialog::builder(&dialog, &format!("Report {}", report.number)).build();
            let sizer = BoxSizer::builder(Orientation::Vertical).build();
            let field = text_box(
                &shown,
                &sizer,
                "The &report",
                REVIEW_HEIGHT,
                TextCtrlStyle::ReadOnly,
            );
            field.change_value(&report.text);
            let row = button_row(&shown, &sizer);
            cancel_button(&shown, &row, "Close");
            finish(&shown, sizer);
            field.set_focus();
            shown.show_modal();
            shown.destroy();
        });
    }
    {
        let (app, channel) = (app.clone(), channel.clone());
        delete.on_click(move |_| {
            let Some(report) = selected() else {
                tell(&app, "Select a report first.", false);
                return;
            };
            if confirm(
                &dialog,
                &format!(
                    "Delete report {} from this device? Whoever sent it is not told, and the other Admins keep their copies.",
                    report.number
                ),
                "Delete",
            ) {
                // The engine answers with the list as it then stands.
                app.borrow().send(Command::ChannelReports {
                    channel: channel.clone(),
                    act: engine::ChannelReportAct::Delete(report.number),
                });
            }
        });
    }
    list.set_focus();
    dialog.show_modal();
    app.borrow_mut().channel_reports_view = None;
    dialog.destroy();
}

// ---------------------------------------------------------------------
// Channel settings.

/// The Channel settings dialog, while it is open.
#[derive(Clone)]
pub(crate) struct ChannelView {
    pub(crate) dialog: Dialog,
    pub(crate) channel: String,
    mine: Level,
    private: bool,
    summary: TextCtrl,
    list: ListBox,
    staff: Vec<StaffMember>,
    /// Change level and Remove from staff, for admins and owners.
    change: Option<(Button, Button)>,
}

impl ChannelView {
    fn selected(&self) -> Option<&StaffMember> {
        picked(&self.list, &self.staff)
    }

    /// Only someone this level may change can be changed.
    fn update_buttons(&self) {
        if let Some((change, remove)) = &self.change {
            let ok = self
                .selected()
                .is_some_and(|m| may_change(self.mine, m.level, self.private));
            change.enable(ok);
            remove.enable(ok);
        }
    }
}

impl App {
    /// A channel's staff came: for the Channel settings dialog, if it is
    /// open on that channel.
    pub(crate) fn channel_staff_came(
        &mut self,
        channel: String,
        staff: Vec<StaffMember>,
        summary: String,
    ) {
        let Some(view) = &mut self.channel_view else {
            return;
        };
        if hermod_proto::channel_key(&view.channel) != hermod_proto::channel_key(&channel) {
            return;
        }
        view.summary.change_value(&summary);
        let rows: Vec<String> = staff.iter().map(staff_row).collect();
        fill(&view.list, &rows, "Nobody is on the staff.");
        view.staff = staff;
        view.update_buttons();
    }
}

/// Channel, Channel settings: what the selected channel's staff may do,
/// each only as far as this account's level allows. The rest is not
/// shown.
pub(crate) fn channel_settings_dialog(app: &Shared) {
    let (frame, selected) = {
        let a = app.borrow();
        (a.w.frame, a.selected().cloned())
    };
    let Some(Item::Channel(c)) = selected else {
        app.borrow_mut().say("Select a channel first.");
        return;
    };
    let Some(mine) = c.level else {
        return crate::settings::conversation_dialog(app);
    };
    let channel = c.name.clone();
    // Resizable, a tab for each subject: For you, then what the staff
    // may do, each only as far as this level allows.
    let dialog = Dialog::builder(&frame, &format!("Channel settings: {channel}"))
        .with_style(DialogStyle::DefaultDialogStyle | DialogStyle::ResizeBorder)
        .build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let border = dialog.from_dip_int(crate::GAP);
    text(&dialog, &sizer, &level_words(&channel, mine));
    let tabs = Notebook::builder(&dialog).build();
    sizer.add(&tabs, 1, SizerFlag::Expand | SizerFlag::All, border);
    let mut pages: Vec<(Panel, BoxSizer)> = Vec::new();
    let mut page = |name: &str| -> usize {
        let panel = Panel::builder(&tabs).build();
        let sizer = BoxSizer::builder(Orientation::Vertical).build();
        tabs.add_page(&panel, name, pages.is_empty(), None);
        pages.push((panel, sizer));
        pages.len() - 1
    };
    let for_you = page("For you");
    let members = page("Members and staff");
    let (rules, joining) = if mine >= Level::Admin {
        (Some(page("Rules")), Some(page("Joining and servers")))
    } else {
        (None, None)
    };
    let owner = (mine == Level::Owner).then(|| page("Owner"));
    let gap = border;
    let row_on = |i: usize| -> BoxSizer {
        let (_, sizer) = &pages[i];
        let row = BoxSizer::builder(Orientation::Horizontal).build();
        sizer.add_sizer(&row, 0, SizerFlag::All, gap / 2);
        row
    };
    let button_on = |i: usize, row: &BoxSizer, label: &str| -> Button {
        let b = Button::builder(&pages[i].0).with_label(label).build();
        row.add(&b, 0, SizerFlag::All, gap / 2);
        b
    };
    let (_, save) = crate::settings::personal_controls(
        app,
        &pages[for_you].0,
        &pages[for_you].1,
        Item::Channel(c.clone()),
    );
    let mut doors: Vec<(Button, i32)> = Vec::new();
    let row = row_on(for_you);
    doors.push((
        button_on(for_you, &row, "Nic&kname..."),
        crate::ID_CH_NICKNAME,
    ));

    // Members and staff.
    let (summary, list) = {
        let (panel, psizer) = &pages[members];
        let label = StaticText::builder(panel).with_label("&Summary").build();
        psizer.add(
            &label,
            0,
            SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
            gap,
        );
        let summary = TextCtrl::builder(panel)
            .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
            .with_size(panel.from_dip(Size::new(LIST_WIDTH, 90)))
            .build();
        psizer.add(&summary, 0, SizerFlag::Expand | SizerFlag::All, gap);
        let label = StaticText::builder(panel).with_label("S&taff").build();
        psizer.add(
            &label,
            0,
            SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
            gap,
        );
        let list = ListBox::builder(panel)
            .with_size(panel.from_dip(Size::new(LIST_WIDTH, 110)))
            .build();
        psizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, gap);
        (summary, list)
    };
    let mut change = None;
    let mut add = None;
    if mine >= Level::Admin {
        let row = row_on(members);
        add = Some(button_on(members, &row, "&Add to staff..."));
        change = Some((
            button_on(members, &row, "Change le&vel..."),
            button_on(members, &row, "&Remove from staff..."),
        ));
    }
    // Each action, as the Channel menu's commands had them.
    let mut actions: Vec<(Button, i32)> = Vec::new();
    let row = row_on(members);
    actions.push((
        button_on(members, &row, "&Kick someone..."),
        crate::ID_CH_KICK,
    ));
    if mine >= Level::Admin {
        // Only a private channel has a key to change.
        if c.private {
            actions.push((
                button_on(members, &row, "Kick and change ke&y..."),
                crate::ID_CH_KICK_KEY,
            ));
        }
        actions.push((
            button_on(members, &row, "&Ban someone..."),
            crate::ID_CH_BAN,
        ));
        actions.push((
            button_on(members, &row, "&Unban someone..."),
            crate::ID_CH_UNBAN,
        ));
        // Who only listens, and who stays past a guest pass.
        let row = row_on(members);
        actions.push((
            button_on(members, &row, "Make s&omeone a Listener..."),
            crate::ID_CH_LISTENER,
        ));
        actions.push((
            button_on(members, &row, "Make a &Listener a full member..."),
            crate::ID_CH_UNLISTENER,
        ));
        if c.private {
            actions.push((
                button_on(members, &row, "Make a &guest a member..."),
                crate::ID_CH_KEEP_GUEST,
            ));
        }
    }
    if let Some(rules) = rules {
        let row = row_on(rules);
        for (label, id) in [
            ("Talk time li&mit...", crate::ID_CH_LIMIT),
            ("Keep on t&he server for...", crate::ID_CH_KEEP),
            ("History for new&comers...", crate::ID_CH_NEWCOMERS),
        ] {
            actions.push((button_on(rules, &row, label), id));
        }
        let row = row_on(rules);
        for (label, id) in [
            ("Voice &quality...", crate::ID_CH_QUALITY),
            ("Edit &welcome message...", crate::ID_CH_WELCOME),
            ("R&eports to the Admins...", crate::ID_CH_TAKE_REPORTS),
        ] {
            actions.push((button_on(rules, &row, label), id));
        }
    }
    if let Some(joining) = joining {
        if c.private {
            let row = row_on(joining);
            actions.push((
                button_on(joining, &row, "Who &can invite..."),
                crate::ID_CH_MEMBER_INVITES,
            ));
            actions.push((
                button_on(joining, &row, "Requests to &join..."),
                crate::ID_CH_ASK_TO_JOIN,
            ));
        }
        // Which servers the channel takes people from.
        let row = row_on(joining);
        actions.push((
            button_on(joining, &row, "A&llow a server..."),
            crate::ID_CH_ALLOW_SERVER,
        ));
        actions.push((
            button_on(joining, &row, "Take a server o&ff the list..."),
            crate::ID_CH_REMOVE_SERVER,
        ));
        actions.push((
            button_on(joining, &row, "Allow a&ny server..."),
            crate::ID_CH_ANY_SERVER,
        ));
    }
    if let Some(owner) = owner {
        // One on this server only can be opened to other servers.
        if c.local {
            let row = row_on(owner);
            actions.push((
                button_on(owner, &row, "Open to other ser&vers..."),
                crate::ID_CH_OPEN_SERVERS,
            ));
        }
        // A private channel can be on the server's public list.
        let row = row_on(owner);
        if c.private && c.listed.is_some() {
            actions.push((
                button_on(owner, &row, "Public list descriptio&n..."),
                crate::ID_CH_LIST,
            ));
            actions.push((
                button_on(owner, &row, "Take &off the public list..."),
                crate::ID_CH_UNLIST,
            ));
        } else if c.private {
            actions.push((
                button_on(owner, &row, "Put &on the public list..."),
                crate::ID_CH_LIST,
            ));
        }
        let row = row_on(owner);
        actions.push((
            button_on(owner, &row, "&Delete channel..."),
            crate::ID_CH_CLOSE,
        ));
    }
    for (panel, psizer) in pages {
        panel.set_sizer_and_fit(psizer, true);
    }
    let row = button_row(&dialog, &sizer);
    let ok = button(&dialog, &row, "&Save personal settings");
    ok.on_click(move |_| dialog.end_modal(ID_OK));
    cancel_button(&dialog, &row, "Close without saving personal settings");
    finish(&dialog, sizer);

    let private = c.private;
    let public_home = c.on.clone().filter(|_| !private);
    let view = ChannelView {
        dialog,
        channel: channel.clone(),
        mine,
        private,
        summary,
        list,
        staff: Vec::new(),
        change,
    };
    view.update_buttons();
    app.borrow_mut().channel_view = Some(view);
    {
        let app = app.clone();
        list.on_selection_changed(move |_| {
            with_app(&app, |a| {
                if let Some(view) = &a.channel_view {
                    view.update_buttons();
                }
            });
        });
    }
    for (b, id) in actions {
        let app = app.clone();
        let channel = channel.clone();
        b.on_click(move |_| crate::moderate_command(&app, &dialog, &channel, id));
    }
    for (b, id) in doors {
        let app = app.clone();
        b.on_click(move |_| crate::action(&app, id));
    }
    if let Some(add) = add {
        let app = app.clone();
        let channel = channel.clone();
        let public_home = public_home.clone();
        add.on_click(move |_| {
            let Some(who) = pick_person(
                &app,
                &dialog,
                Some(&channel),
                &format!("Who to add to the staff of {channel}?"),
                "Add to staff",
                Identity::Name,
            ) else {
                return;
            };
            let levels: Vec<Option<Level>> = levels_to_give(mine, public_home.as_deref(), &who)
                .into_iter()
                .flatten()
                .map(Some)
                .collect();
            let rows: Vec<String> = levels.iter().map(|l| level_choice(*l).into()).collect();
            let Some(i) = choose(
                &dialog,
                &format!("What {who} can do in {channel}:"),
                "Add to staff",
                &rows,
                rows.len() - 1,
            ) else {
                return;
            };
            app.borrow().send(Command::Moderate {
                channel: channel.clone(),
                what: Moderate::Staff(who, levels[i]),
            });
        });
    }
    if let Some((change, remove)) = change {
        {
            let app = app.clone();
            let channel = channel.clone();
            change.on_click(move |_| {
                let member = app
                    .borrow()
                    .channel_view
                    .as_ref()
                    .and_then(|v| v.selected().cloned());
                let Some(member) = member.filter(|m| may_change(mine, m.level, private)) else {
                    tell(&app, "Select someone on the staff you can change.", false);
                    return;
                };
                let levels = levels_to_give(mine, public_home.as_deref(), &member.address);
                let rows: Vec<String> = levels.iter().map(|l| level_choice(*l).into()).collect();
                let now = levels
                    .iter()
                    .position(|l| *l == Some(member.level))
                    .unwrap_or(0);
                let Some(i) = choose(
                    &dialog,
                    &format!("What {} can do in {channel}:", member.name),
                    "Change level",
                    &rows,
                    now,
                ) else {
                    return;
                };
                if i != now {
                    app.borrow().send(Command::Moderate {
                        channel: channel.clone(),
                        what: Moderate::Staff(member.address, levels[i]),
                    });
                }
            });
        }
        let app = app.clone();
        let channel = channel.clone();
        remove.on_click(move |_| {
            let member = app
                .borrow()
                .channel_view
                .as_ref()
                .and_then(|v| v.selected().cloned());
            let Some(member) = member.filter(|m| may_change(mine, m.level, private)) else {
                tell(&app, "Select someone on the staff you can change.", false);
                return;
            };
            if confirm(
                &dialog,
                &format!(
                    "Remove {} from the staff of {channel}? They stay a member.",
                    member.name
                ),
                "Remove from staff",
            ) {
                app.borrow().send(Command::Moderate {
                    channel: channel.clone(),
                    what: Moderate::Staff(member.address, None),
                });
            }
        });
    }
    app.borrow().send(Command::ChannelStaff(channel));
    // The tabs first, so the dialog reads its subjects before anything
    // on them.
    tabs.set_focus();
    if dialog.show_modal() == ID_OK {
        save();
    }
    app.borrow_mut().channel_view = None;
    app.borrow_mut().welcome_request = None;
    dialog.destroy();
}

// ---------------------------------------------------------------------
// The server's tools.

/// A server tool's list while its dialog is open: reports, channels or
/// blocked names.
#[derive(Clone)]
pub(crate) struct ToolView {
    list: ListBox,
}

pub(crate) struct ReportView {
    list: ListBox,
    field: TextCtrl,
    detail: Option<Box<CaseDetail>>,
}

impl App {
    pub(crate) fn clear_staff_views(&mut self) {
        self.server_channels.clear();
        self.reports_seen.clear();
        for view in [&self.channels_view, &self.blocked_view]
            .into_iter()
            .flatten()
        {
            view.list.clear();
        }
        if let Some(view) = &mut self.reports_view {
            view.list.clear();
            view.field.change_value("");
            view.detail = None;
        }
    }

    pub(crate) fn case_came(&mut self, number: u32, detail: Box<CaseDetail>) {
        if self.role.is_some()
            && let Some(view) = &mut self.reports_view
        {
            view.field
                .change_value(&commands::report_in_full(&detail, number).join(
                    "
",
                ));
            view.field.set_focus();
            view.detail = Some(detail);
        }
    }

    /// The admin state changed: open tools show it, and reports not seen
    /// before are told of.
    pub(crate) fn admin_changed(&mut self) {
        let Some(admin) = &self.admin else {
            return;
        };
        let ids: Vec<String> = admin.reports.iter().map(|r| r.id.clone()).collect();
        let new = told(&mut self.reports_seen, &ids);
        if let Some(view) = &mut self.reports_view {
            if view
                .detail
                .as_ref()
                .is_some_and(|r| !admin.reports.contains(&r.summary))
            {
                view.field.change_value("");
                view.detail = None;
            }
            let mut rows = commands::all_report_lines(&admin.reports, &admin.report_numbers);
            if admin.more_reports > 0 {
                rows.push(more_reports_words(admin.more_reports));
            }
            fill(&view.list, &rows, "No reports are waiting.");
        }
        if let Some(view) = &self.blocked_view {
            fill(
                &view.list,
                &admin.blocked_names,
                "No channel names are blocked.",
            );
        }
        let mut said = Vec::new();
        if let Some(words) = new_reports_words(new)
            && self.reports_view.is_none()
        {
            said.push(words);
        }
        // Sign-ups and bots wait for admins and owners.
        if self.role >= Some(ServerRole::Admin) {
            let people: Vec<String> = admin
                .pending
                .iter()
                .map(|p| p.name.clone())
                .filter(|n| self.requests_seen.insert(n.clone()))
                .collect();
            let bots: Vec<String> = admin
                .bots
                .iter()
                .map(|b| b.name.clone())
                .filter(|n| self.requests_seen.insert(format!("bot {n}")))
                .collect();
            said.extend(new_requests_words(&people, &bots));
        }
        for said in said {
            self.say(&said);
        }
        self.fill_reports();
    }

    /// The reports this account sent came: for the Reports you sent
    /// dialog, if it is open.
    pub(crate) fn sent_reports_came(
        &mut self,
        reports: Vec<hermod_proto::SentReport>,
        lines: Vec<String>,
    ) {
        if let Some(view) = &self.sent_view {
            fill(&view.list, &lines, "Your server holds no report from you.");
        }
        self.sent_reports = reports;
    }

    /// The reports that were not sent came: kept for the Report dialog
    /// to fill in from, and for the Report drafts dialog, if it is open.
    pub(crate) fn report_drafts_came(&mut self, drafts: Vec<engine::ReportDraftShown>) {
        if let Some(view) = &self.drafts_view {
            let rows: Vec<String> = drafts.iter().map(|d| d.line.clone()).collect();
            fill(&view.list, &rows, NO_DRAFTS);
        }
        self.report_drafts = drafts;
    }

    /// The reports kept for a channel's staff came: for the Reports
    /// about a channel dialog, if it is open for that channel.
    pub(crate) fn channel_reports_came(
        &mut self,
        channel: &str,
        reports: Vec<engine::ChannelReportShown>,
    ) {
        let Some((open, view)) = &self.channel_reports_view else {
            return;
        };
        if !open.eq_ignore_ascii_case(channel) {
            return;
        }
        let rows: Vec<String> = reports.iter().map(|r| r.line.clone()).collect();
        fill(
            &view.list,
            &rows,
            &format!("No reports about {channel} on this device."),
        );
        self.channel_reports = reports;
    }

    /// The server's channels came: for the Channels dialog, if it is open.
    pub(crate) fn server_channels_came(&mut self, channels: Vec<ServerChannel>) {
        let rows: Vec<String> = channels.iter().map(commands::server_channel_line).collect();
        if let Some(view) = &self.channels_view {
            fill(&view.list, &rows, "The server has no public channels.");
        }
        self.server_channels = channels;
    }
}

/// The row of the Reports dialog for reports the server did not send.
pub(crate) fn more_reports_words(more: u32) -> String {
    format!("{more} more did not fit here. Read them on the staff web page.")
}

/// What a moderator may make of a report, as the Resolve dialog lists
/// it.
const OUTCOMES: [(ReportOutcome, &str); 3] = [
    (ReportOutcome::Acted, "Acted on it"),
    (ReportOutcome::NoAction, "Looked at it, and did nothing"),
    (
        ReportOutcome::False,
        "It was false: this counts against its reporter",
    ),
];

/// What the Reports dialog asks before a report is passed on, or why it
/// it cannot be passed on after an authorized read.
pub(crate) fn pass_on_question(report: &CaseDetail, number: u32) -> Result<String, String> {
    if let Some(by) = &report.forwarded_by {
        return Err(format!(
            "This report was passed on by {by}. It is not passed on again."
        ));
    }
    if let Some(to) = &report.passed_to {
        return Err(format!("This report was already passed on to {to}."));
    }
    if !report.summary.forward {
        return Err("The reporter does not allow passing this report on.".into());
    }
    let Some(other) = &report.destination else {
        return Err("This report is about nobody and no conversation on another server.".into());
    };
    let with = |on: bool| if on { "with" } else { "without" };
    Ok(format!(
        "Pass report {number} on to the Admins of {other}, {} the reporter's name and {} their note? They get the items the reporter chose, with nobody named but the person reported. This cannot be taken back.",
        with(report.forward_with_name),
        with(report.forward_note)
    ))
}

/// Admin, Reports: what people showed the server's admins, to read,
/// resolve, pass on or delete.
pub(crate) fn reports_dialog(app: &Shared) {
    let frame = app.borrow().w.frame;
    let dialog = Dialog::builder(&frame, "Reports").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    text(
        &dialog,
        &sizer,
        "What people showed the server's Admins, oldest first. What a report holds is what its reporter copied out, not proof of what was said: messages are end-to-end encrypted, so the server never saw them. Open a report on the staff web page to download a recording.",
    );
    let list = labelled_list(&dialog, &sizer, "&Reports", 140);
    let field = text_box(
        &dialog,
        &sizer,
        "Report de&tails",
        REVIEW_HEIGHT,
        TextCtrlStyle::ReadOnly,
    );
    let controls = button_row(&dialog, &sizer);
    let suspend = button(&dialog, &controls, "S&uspend reported channel...");
    let lift = button(&dialog, &controls, "&Lift suspension...");
    let remove_channel = button(&dialog, &controls, "Delete reported &channel...");
    let row = button_row(&dialog, &sizer);
    let read = button(&dialog, &row, "R&ead...");
    let resolve = button(&dialog, &row, "Re&solve...");
    let pass_on = button(&dialog, &row, "&Pass on...");
    let act = button(&dialog, &row, "&Act on the account...");
    let delete = button(&dialog, &row, "&Delete...");
    cancel_button(&dialog, &row, "Done");
    finish(&dialog, sizer);
    app.borrow_mut().reports_view = Some(ReportView {
        list,
        field,
        detail: None,
    });
    app.borrow_mut().admin_changed();
    let selected = {
        let app = app.clone();
        move || -> Option<(CaseSummary, u32)> {
            let a = app.borrow();
            let admin = a.admin.as_ref()?;
            let at = list.get_selection()? as usize;
            Some((
                admin.reports.get(at)?.clone(),
                *admin.report_numbers.get(at)?,
            ))
        }
    };
    let reviewed = {
        let app = app.clone();
        let selected = selected.clone();
        move || {
            let (report, number) = selected()?;
            let a = app.borrow();
            let detail = a.reports_view.as_ref()?.detail.as_ref()?;
            (detail.summary == report).then(|| (detail.clone(), number))
        }
    };
    {
        let (app, selected) = (app.clone(), selected.clone());
        read.on_click(move |_| {
            let Some((_, number)) = selected() else {
                tell(&app, "Select a report first.", false);
                return;
            };
            if let Some(v) = &mut app.borrow_mut().reports_view {
                v.field.change_value("");
                v.detail = None;
            }
            app.borrow().send(Command::StaffReport {
                number,
                act: ReportAct::Show,
            });
        });
    }
    for (control, action) in [
        (suspend, ServerChannelAction::Suspend(String::new())),
        (lift, ServerChannelAction::Unsuspend),
        (remove_channel, ServerChannelAction::Close),
    ] {
        let (app, reviewed) = (app.clone(), reviewed.clone());
        control.on_click(move |_| {
            let Some((detail,number)) = reviewed().filter(|(d,_)| d.revision.is_some()) else {
                tell(&app,"Read a report with a verified channel first.",false);
                return;
            };
            let change = match &action {
                ServerChannelAction::Suspend(_) => {
                    let Some(reason) = ask_with(&dialog,&format!("Suspend the channel in report {number} for everyone until lifted? Give a reason safe for its members."),"Suspend channel","") else { return };
                    ServerChannelAction::Suspend(reason)
                }
                ServerChannelAction::Close => {
                    if !confirm(&dialog,&format!("Permanently delete the channel in report {number}, its settings and stored history for everyone?"),"Delete channel") {return}
                    ServerChannelAction::Close
                }
                ServerChannelAction::Unsuspend => {
                    let Some(action)=suspension_choice(&app,&dialog,&detail.suspensions) else{return};
                    action
                }
                ServerChannelAction::Lift(_) | ServerChannelAction::Delist(_) | ServerChannelAction::LockJoins(_) => return,
            };
            app.borrow().send(Command::StaffReport {number,act:ReportAct::Channel(change)});
        });
    }
    {
        let (app, selected) = (app.clone(), selected.clone());
        resolve.on_click(move |_| {
            let Some((report, number)) = selected() else {
                tell(&app, "Select a report first.", false);
                return;
            };
            let choices: Vec<String> = OUTCOMES.iter().map(|(_, l)| l.to_string()).collect();
            let Some(chosen) = choose(
                &dialog,
                &format!(
                    "What was made of report {number}? Its reporter is told that it was looked at, never which of these."
                ),
                "Resolve",
                &choices,
                0,
            ) else {
                return;
            };
            app.borrow()
                .send_msg(ClientMessage::Admin(AdminRequest::ResolveReport {
                    id: report.id,
                    outcome: OUTCOMES[chosen].0,
                }));
        });
    }
    {
        let app = app.clone();
        pass_on.on_click(move |_| {
            let Some((report, number)) = reviewed() else {
                tell(&app, "Read the selected report first.", false);
                return;
            };
            match pass_on_question(&report, number) {
                Err(why) => tell(&app, why, false),
                Ok(question) => {
                    if confirm(&dialog, &question, "Pass on") {
                        app.borrow().send(Command::StaffReport {
                            number,
                            act: ReportAct::Forward,
                        });
                    }
                }
            }
        });
    }
    {
        let (app, selected) = (app.clone(), selected.clone());
        act.on_click(move |_| {
            let Some((report, number)) = selected() else {
                tell(&app, "Select a report first.", false);
                return;
            };
            // The server's record then names this report with what was
            // done. The report itself stays open until it is resolved.
            match &report.about {
                hermod_proto::CaseSubject::Person { address } => {
                    account_actions(&app, &dialog, &format!("#{number}"), address, None);
                }
                _ => tell(
                    &app,
                    format!("Report {number} is about a channel, not a person."),
                    false,
                ),
            }
        });
    }
    {
        let app = app.clone();
        delete.on_click(move |_| {
            let Some((report, number)) = selected() else {
                tell(&app, "Select a report first.", false);
                return;
            };
            if confirm(
                &dialog,
                &format!(
                    "Delete report {number}, about {}? It and what it holds are deleted. Its reporter is not told.",
                    commands::about_words(&report.about)
                ),
                "Delete",
            ) {
                app.borrow()
                    .send_msg(ClientMessage::Admin(AdminRequest::DeleteReport {
                        id: report.id,
                    }));
            }
        });
    }
    app.borrow()
        .send_msg(ClientMessage::Admin(AdminRequest::State));
    list.set_focus();
    dialog.show_modal();
    app.borrow_mut().reports_view = None;
    dialog.destroy();
}

fn suspension_choice(
    app: &Shared,
    dialog: &Dialog,
    holds: &[hermod_proto::Suspension],
) -> Option<ServerChannelAction> {
    if holds.is_empty() {
        tell(app, "There are no active suspensions.", false);
        return None;
    }
    let options = holds
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let source = if h.inherited {
                " from the Owner’s account"
            } else {
                ""
            };
            format!("Suspension {}{}", i + 1, source)
        })
        .collect::<Vec<_>>();
    let index = choose(
        dialog,
        "Which suspension do you want to lift? Any others will stay in effect.",
        "Lift suspension",
        &options,
        0,
    )?;
    Some(ServerChannelAction::Lift(index + 1))
}

/// Manage public channels on this server.
pub(crate) fn channels_dialog(app: &Shared) {
    let frame = app.borrow().w.frame;
    let dialog = Dialog::builder(&frame, "Channels on this server").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    text(
        &dialog,
        &sizer,
        "Public channels, their Owners, membership and online counts, and suspensions. Open Reports to review a private case. What is said in them stays end-to-end encrypted.",
    );
    let list = labelled_list(&dialog, &sizer, "&Channels", 180);
    let row = button_row(&dialog, &sizer);
    let close = button(&dialog, &row, "&Delete channel...");
    let suspend = button(&dialog, &row, "&Suspend channel...");
    let lift = button(&dialog, &row, "&Lift suspension...");
    let listing = button(&dialog, &row, "Change &listing...");
    let joins = button(&dialog, &row, "Change &joins...");
    let refresh = button(&dialog, &row, "R&efresh");
    cancel_button(&dialog, &row, "Done");
    finish(&dialog, sizer);
    fill(&list, &[], "Loading...");
    app.borrow_mut().server_channels.clear();
    app.borrow_mut().channels_view = Some(ToolView { list });

    let ask_channels = |app: &Shared| {
        app.borrow()
            .send_msg(ClientMessage::Admin(AdminRequest::PublicChannels));
    };
    let selected = move |app: &Shared| -> Option<ServerChannel> {
        let found = picked(&list, &app.borrow().server_channels).cloned();
        if found.is_none() {
            tell(app, "Select a channel first.", false);
        }
        found
    };
    let shown = |c: &ServerChannel| c.name.clone();
    let command = |c: &ServerChannel, action| Command::ListedChannel {
        action,
        reference: c.reference,
        revision: c.revision,
    };
    {
        let app = app.clone();
        close.on_click(move |_| {
            let Some(c) = selected(&app) else {
                return;
            };
            if confirm(
                &dialog,
                &format!(
                    "Delete {} for everyone? Its history and settings are deleted on the server, and this cannot be undone.",
                    shown(&c)
                ),
                "Delete channel",
            ) {
                app.borrow()
                    .send(command(&c,ServerChannelAction::Close));
                ask_channels(&app);
            }
        });
    }
    {
        let app = app.clone();
        suspend.on_click(move |_| {
            let Some(c) = selected(&app) else {
                return;
            };
            // Cancel suspends nothing; an empty reason is fine.
            let Some(reason) = ask_with(
                &dialog,
                &format!(
                    "Suspend {} for everyone? Everyone in it is put out, and nobody can open it until you lift the suspension. Nothing in it is deleted. A reason for the record, if you like:",
                    shown(&c)
                ),
                "Suspend channel",
                "",
            ) else {
                return;
            };
            app.borrow().send(command(&c,ServerChannelAction::Suspend(reason)));
            ask_channels(&app);
        });
    }
    {
        let app = app.clone();
        lift.on_click(move |_| {
            let Some(c) = selected(&app) else {
                return;
            };
            let Some(action) = suspension_choice(&app, &dialog, &c.suspensions) else {
                return;
            };
            app.borrow().send(command(&c, action));
            ask_channels(&app);
        });
    }
    for (control, directory) in [(listing, true), (joins, false)] {
        let app = app.clone();
        control.on_click(move |_| {
            let Some(c) = selected(&app) else { return };
            let (change, question) = if directory {
                (
                    ServerChannelAction::Delist(!c.delisted),
                    if c.delisted {
                        "List this channel again"
                    } else {
                        "Hide this channel from the directory"
                    },
                )
            } else {
                (
                    ServerChannelAction::LockJoins(!c.joins_locked),
                    if c.joins_locked {
                        "Allow new members again"
                    } else {
                        "Stop new members from joining"
                    },
                )
            };
            if !confirm(
                &dialog,
                &format!("{question} for {}?", shown(&c)),
                "Change channel access",
            ) {
                return;
            }
            app.borrow().send(command(&c, change));
            ask_channels(&app);
        });
    }
    {
        let app = app.clone();
        refresh.on_click(move |_| ask_channels(&app));
    }
    ask_channels(app);
    list.set_focus();
    dialog.show_modal();
    app.borrow_mut().channels_view = None;
    app.borrow_mut().server_channels.clear();
    dialog.destroy();
}

/// Admin, Blocked channel names: public channel names nobody may make.
pub(crate) fn blocked_dialog(app: &Shared) {
    let frame = app.borrow().w.frame;
    let dialog = Dialog::builder(&frame, "Blocked channel names").build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    text(
        &dialog,
        &sizer,
        "Nobody can create a public channel with one of these names. A channel that already has one stays until it is deleted.",
    );
    let list = labelled_list(&dialog, &sizer, "&Blocked names", 140);
    let row = button_row(&dialog, &sizer);
    let add = button(&dialog, &row, "&Add...");
    let remove = button(&dialog, &row, "&Remove");
    cancel_button(&dialog, &row, "Done");
    finish(&dialog, sizer);
    app.borrow_mut().blocked_view = Some(ToolView { list });
    app.borrow_mut().admin_changed();
    {
        let app = app.clone();
        add.on_click(move |_| {
            if let Some(name) = ask(&dialog, "Channel name to block:", "Block a name") {
                app.borrow().send(Command::ChannelNameBlock {
                    name,
                    blocked: true,
                });
            }
        });
    }
    {
        let app = app.clone();
        remove.on_click(move |_| {
            let name = {
                let a = app.borrow();
                a.admin
                    .as_ref()
                    .and_then(|s| picked(&list, &s.blocked_names).cloned())
            };
            match name {
                Some(name) => app.borrow().send(Command::ChannelNameBlock {
                    name,
                    blocked: false,
                }),
                None => tell(&app, "Select a name first.", false),
            }
        });
    }
    list.set_focus();
    dialog.show_modal();
    app.borrow_mut().blocked_view = None;
    dialog.destroy();
}

/// Admin, Staff: an owner chooses an account's role on the server's
/// staff. Owners are made on the server itself, so they are not listed.
pub(crate) fn staff_dialog(app: &Shared, accounts: &[AccountInfo], me: &str) {
    let frame = app.borrow().w.frame;
    let others: Vec<&AccountInfo> = accounts
        .iter()
        .filter(|a| a.role != Some(ServerRole::Owner) && !a.bot && !a.name.eq_ignore_ascii_case(me))
        .collect();
    if others.is_empty() {
        app.borrow_mut()
            .say("There are no other accounts to put on the staff.");
        return;
    }
    let rows: Vec<String> = others.iter().map(|a| account_row(a)).collect();
    let Some(i) = choose(
        &frame,
        "The server's staff: Moderators handle reports and channels; Admins also handle accounts and announcements. Owners are made on the server itself. Choose an account:",
        "Staff",
        &rows,
        0,
    ) else {
        return;
    };
    let account = others[i];
    let choices: Vec<String> = ROLES_TO_GIVE
        .iter()
        .map(|r| role_choice(*r).to_string())
        .collect();
    let now = ROLES_TO_GIVE
        .iter()
        .position(|r| *r == account.role)
        .unwrap_or(ROLES_TO_GIVE.len() - 1);
    let Some(chosen) = choose(
        &frame,
        &format!("{}'s role on the server's staff:", account.name),
        "Staff",
        &choices,
        now,
    ) else {
        return;
    };
    if chosen != now {
        app.borrow()
            .send_msg(ClientMessage::Admin(AdminRequest::SetRole {
                name: account.name.clone(),
                role: ROLES_TO_GIVE[chosen],
            }));
    }
}

/// What a channel's name reads as in the Server settings dialog's box of
/// channels everyone joins: one a line.
pub(crate) fn channel_names_text(names: &[String]) -> String {
    names.join("\n")
}

/// How many of the reports `ids` were not told of before; they are now.
fn told(seen: &mut HashSet<String>, ids: &[String]) -> usize {
    ids.iter().filter(|id| seen.insert((*id).clone())).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_gives_only_what_it_may() {
        let local = |mine| levels_to_give(mine, Some("example.org"), "kim@example.org");
        assert_eq!(local(Level::Moderator), Vec::new());
        assert_eq!(local(Level::Admin), [Some(Level::Moderator), None]);
        assert_eq!(local(Level::Owner).len(), 4);
        for (home, who) in [
            (None, "kim@example.org"),
            (Some("example.org"), "kim@example.net"),
        ] {
            assert_eq!(
                levels_to_give(Level::Owner, home, who),
                [Some(Level::Admin), Some(Level::Moderator), None]
            );
        }
        assert!(may_change(Level::Admin, Level::Moderator, true));
        assert!(!may_change(Level::Admin, Level::Admin, false));
        assert!(!may_change(Level::Admin, Level::Owner, false));
        assert!(!may_change(Level::Moderator, Level::Moderator, false));
        assert!(may_change(Level::Owner, Level::Owner, false));
        assert!(!may_change(Level::Owner, Level::Owner, true));
        for level in Level::ALL {
            assert!(
                level_words("Lobby", level)
                    .to_lowercase()
                    .contains(level.name())
            );
        }
    }

    #[test]
    fn rows_read_with_the_important_part_first() {
        let kim = StaffMember {
            address: "kim@example.org".into(),
            name: "Kim".into(),
            level: Level::Owner,
        };
        assert_eq!(staff_row(&kim), "Kim (kim@example.org): Owner");
        let sam = StaffMember {
            name: "sam@example.org".into(),
            address: "sam@example.org".into(),
            level: Level::Moderator,
        };
        assert_eq!(staff_row(&sam), "sam@example.org: Moderator");
        let account = AccountInfo {
            name: "ana".into(),
            role: Some(ServerRole::Admin),
            disabled: true,
            bot: false,
            suspended_until: None,
            restricted: false,
            local: false,
            local_locked: false,
        };
        assert_eq!(account_row(&account), "ana, Admin, disabled");
        let kept_out = AccountInfo {
            name: "sam".into(),
            role: None,
            disabled: false,
            bot: false,
            suspended_until: None,
            restricted: true,
            local: false,
            local_locked: false,
        };
        assert_eq!(account_row(&kept_out), "sam, kept out of public channels");
        // Local to the server, and who set it.
        let local = AccountInfo {
            restricted: false,
            local: true,
            ..kept_out.clone()
        };
        assert_eq!(account_row(&local), "sam, local to this server");
        let locked = AccountInfo {
            local_locked: true,
            ..local.clone()
        };
        assert_eq!(
            account_row(&locked),
            "sam, local to this server, set by the Admins"
        );
        let suspended = AccountInfo {
            suspended_until: Some(4_102_444_800),
            restricted: false,
            ..kept_out.clone()
        };
        assert!(account_row(&suspended).starts_with("sam, suspended until "));

        // What each role is offered for an account, by how it stands.
        use AccountChoice::*;
        let moderator = Some(ServerRole::Moderator);
        let admin = Some(ServerRole::Admin);
        assert_eq!(
            account_choices(Some(&kept_out), moderator),
            [Warn, Unrestrict]
        );
        assert_eq!(
            account_choices(Some(&kept_out), admin),
            [Warn, Suspend, Unrestrict, Disable, MakeLocal, CloseAccount]
        );
        assert_eq!(
            account_choices(Some(&suspended), admin),
            [Warn, Unsuspend, Restrict, Disable, MakeLocal, CloseAccount]
        );
        assert_eq!(
            account_choices(Some(&account), admin),
            [Warn, Suspend, Restrict, Enable, MakeLocal, CloseAccount]
        );
        let bot = AccountInfo {
            bot: true,
            ..suspended.clone()
        };
        assert_eq!(
            account_choices(Some(&bot), Some(ServerRole::Owner)),
            [
                Warn,
                Unsuspend,
                Restrict,
                Disable,
                MakeLocal,
                RemoveBot,
                CloseAccount
            ]
        );
        // Local by the person's own choice: the admins can set it or
        // end it. Set by the admins: they can end it.
        assert_eq!(
            account_choices(Some(&local), admin),
            [
                Warn,
                Suspend,
                Restrict,
                Disable,
                MakeLocal,
                MakeFederated,
                CloseAccount
            ]
        );
        assert_eq!(
            account_choices(Some(&locked), admin),
            [
                Warn,
                Suspend,
                Restrict,
                Disable,
                MakeFederated,
                CloseAccount
            ]
        );
        assert_eq!(account_choices(Some(&locked), moderator), [Warn, Restrict]);
        // Whoever a report is about is not in a list: each way round.
        assert_eq!(
            account_choices(None, moderator),
            [Warn, Restrict, Unrestrict]
        );
        assert_eq!(
            account_choices(None, admin),
            [Warn, Suspend, Unsuspend, Restrict, Unrestrict]
        );
        for choice in [
            Warn,
            Suspend,
            Unsuspend,
            Restrict,
            Unrestrict,
            Disable,
            Enable,
            RemoveBot,
            CloseAccount,
        ] {
            assert!(!choice.label().is_empty());
        }
        // Owners are made on the server: never offered.
        assert!(!ROLES_TO_GIVE.contains(&Some(ServerRole::Owner)));
    }

    #[test]
    fn a_list_filled_again_keeps_the_selection_on_its_row() {
        let rows = |texts: &[&str]| texts.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        // A row went from above it, or one came in above it: the
        // selection follows the row.
        assert_eq!(
            selection_kept(Some(1), Some("Report 2"), &rows(&["Report 2", "Report 3"])),
            0
        );
        assert_eq!(
            selection_kept(
                Some(0),
                Some("Report 2"),
                &rows(&["Report 1", "Report 2", "Report 3"])
            ),
            1
        );
        // The row itself went: the selection stays at its place, and
        // on the last row when that place is past the end.
        assert_eq!(
            selection_kept(Some(1), Some("Report 2"), &rows(&["Report 1", "Report 3"])),
            1
        );
        assert_eq!(
            selection_kept(Some(2), Some("Report 3"), &rows(&["Report 1"])),
            0
        );
        // Two rows that read the same: the one nearest to where it was.
        assert_eq!(
            selection_kept(Some(2), Some("Kim"), &rows(&["Kim", "Sam", "Bo", "Kim"])),
            3
        );
        // Nothing was selected, or nothing is listed.
        assert_eq!(selection_kept(None, None, &rows(&["Report 1"])), 0);
        assert_eq!(selection_kept(Some(4), Some("None."), &[]), 0);
    }

    #[test]
    fn new_reports_are_told_once() {
        let mut seen = HashSet::new();
        let ids = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| id.to_string()).collect() };
        assert_eq!(told(&mut seen, &ids(&["a", "b"])), 2);
        assert_eq!(told(&mut seen, &ids(&["a", "b", "c"])), 1);
        assert_eq!(new_reports_words(0), None);
        assert!(new_requests_words(&[], &[]).is_empty());
        let sam = ["Sam".to_string()];
        assert_eq!(
            new_requests_words(&sam, &[]),
            ["Sam asks for an account: see Admin, Sign-up requests."]
        );
        let two = ["Sam".to_string(), "Kim".to_string()];
        let said = new_requests_words(&two, &sam);
        assert!(said[0].starts_with("2 people ask"));
        assert!(said[1].starts_with("The bot Sam asks"));
        assert!(new_reports_words(1).unwrap().starts_with("A new report"));
        assert!(new_reports_words(3).unwrap().starts_with("3 new reports"));
    }

    #[test]
    fn channel_names_are_one_a_line_or_separated_by_commas() {
        assert_eq!(
            channel_names(" Lobby, News\nlobby\n\n Help "),
            ["Lobby", "News", "Help"]
        );
        assert!(channel_names("  ").is_empty());
        assert_eq!(
            channel_names(&channel_names_text(&["A".into(), "B".into()])),
            ["A", "B"]
        );
    }

    #[test]
    fn a_report_is_filled_in_from_the_draft_about_the_same_person() {
        let lobby = Target::Channel("Lobby".into());
        let fresh = || {
            ReportDraft::new(
                ReportWho::Person("kim".into()),
                "Kim".into(),
                Some(lobby.clone()),
                vec![
                    (said(1, "kim@example.org", false, false), true),
                    (said(2, "kim@example.org", false, true), false),
                    (said(3, "kim@example.org", false, false), true),
                ],
                false,
                Some("example.net".into()),
            )
        };
        let kept = |request: ReportRequest, reason: &str| engine::ReportDraftShown {
            number: 4,
            at: 0,
            line: String::new(),
            reason: reason.into(),
            request,
        };
        let was = ReportRequest {
            category: Some(ReportCategory::Hate),
            note: "every day".into(),
            items: vec![ReportPick {
                item: 2,
                audio: false,
            }],
            forward: ReportForward::WithName,
            forward_note: true,
            channel_staff: true,
            channel_staff_named: true,
            block: true,
            ..ReportRequest::about(
                ReportWho::Person("Kim@example.org".into()),
                Some(lobby.clone()),
            )
        };
        let mut draft = fresh();
        assert!(!draft.request().block);
        draft.resume(&kept(was.clone(), "Try again later."));
        assert_eq!(draft.category, ReportCategory::Hate);
        assert_eq!(draft.note, "every day");
        // The items it had are the ones ticked, and nothing else.
        let ticked: Vec<bool> = draft.listed.iter().map(|(_, t)| *t).collect();
        assert_eq!(ticked, [false, true, false]);
        assert!(!draft.recordings);
        assert!(draft.pass && draft.named && draft.pass_note);
        assert!(draft.to_staff && draft.staff_named && draft.block);
        assert!(
            draft
                .intro()
                .starts_with("This is filled in from your draft, which was not sent: Try again later. Only what you tick"),
            "{}",
            draft.intro()
        );
        // What it asks for is what the draft asked for.
        let request = draft.request();
        assert_eq!(
            (
                request.category,
                request.note.as_str(),
                request.items.clone()
            ),
            (was.category, "every day", was.items.clone())
        );
        assert!(request.block && request.channel_staff && request.channel_staff_named);
        assert_eq!(request.forward, ReportForward::WithName);

        // A draft from another conversation, or with no items, leaves
        // the ticks as they are. One the server never answered says so.
        let mut elsewhere = fresh();
        elsewhere.resume(&kept(
            ReportRequest {
                conversation: Some(Target::Contact("Kim".into())),
                ..was.clone()
            },
            "",
        ));
        let ticked: Vec<bool> = elsewhere.listed.iter().map(|(_, t)| *t).collect();
        assert_eq!(ticked, [true, false, true]);
        assert!(elsewhere.intro().starts_with(
            "This is filled in from your draft, which your server has not answered. "
        ),);
        let mut bare = fresh();
        bare.resume(&kept(
            ReportRequest::about(ReportWho::Person("kim".into()), None),
            "x",
        ));
        assert!(bare.recordings && !bare.pass && !bare.named && !bare.block);

        // The same person, however they are named; never a channel of
        // that name, and never someone on another server.
        let who = |name: &str| ReportWho::Person(name.into());
        assert!(same_who(
            &who("kim"),
            &who(" Kim@Example.org"),
            "example.org"
        ));
        assert!(!same_who(
            &who("kim"),
            &who("kim@example.net"),
            "example.org"
        ));
        assert!(!same_who(
            &who("kim"),
            &ReportWho::Channel("kim".into()),
            "example.org"
        ));
        assert!(same_who(
            &ReportWho::Channel("Lobby".into()),
            &ReportWho::Channel("lobby ".into()),
            "example.org"
        ));

        // A channel is never blocked, whatever the draft says.
        let mut channel = ReportDraft::new(
            ReportWho::Channel("Lobby".into()),
            "the channel Lobby".into(),
            Some(lobby),
            Vec::new(),
            true,
            None,
        );
        channel.block = true;
        assert!(!channel.request().block);

        // A voice message whose recording is not here says so, and how
        // to get it.
        let mut voice = said(2, "kim@example.org", false, true);
        assert_eq!(report_line(&voice), voice.line());
        if let ItemKind::Voice { downloaded, .. } = &mut voice.kind {
            *downloaded = false;
        }
        assert_eq!(
            report_line(&voice),
            format!(
                "{}, recording not on this device: Play the recording downloads it",
                voice.line()
            )
        );
    }

    fn said(id: i64, from: &str, own: bool, voice: bool) -> HistoryItem {
        HistoryItem {
            id,
            room: "r".into(),
            seq: 1,
            uid: format!("u{id}"),
            at: 1000 + id,
            from: from.into(),
            name: "Kim".into(),
            own,
            kind: if voice {
                ItemKind::Voice {
                    millis: 8000,
                    heard: true,
                    downloaded: true,
                }
            } else {
                ItemKind::Text {
                    text: "get lost".into(),
                }
            },
            reply: None,
            reactions: Vec::new(),
            unsent: None,
            spoken: None,
            seen: false,
        }
    }

    #[test]
    fn a_report_sends_only_what_is_ticked() {
        let kim = "kim@example.net";
        let with_kim = Target::Contact("Kim@example.net".into());
        let history = vec![
            said(1, kim, false, false),
            said(2, "sam@example.org", true, false),
            said(3, "", false, false),
            said(4, "Kim@Example.net", false, true),
            said(5, "ana@example.org", false, false),
        ];
        // About a person: their own items, none ticked; not the
        // reporter's, the app's notes, or anyone else's.
        let listed = latest_of(&history, Some(kim));
        assert_eq!(
            listed.iter().map(|(i, t)| (i.id, *t)).collect::<Vec<_>>(),
            [(1, false), (4, false)]
        );
        // About a channel: everyone's but the reporter's.
        let all: Vec<i64> = latest_of(&history, None)
            .iter()
            .map(|(i, _)| i.id)
            .collect();
        assert_eq!(all, [1, 4, 5]);

        let mut draft = ReportDraft::new(
            ReportWho::Person(kim.into()),
            "Kim".into(),
            Some(with_kim.clone()),
            listed,
            true,
            Some("example.net".into()),
        );
        assert_eq!(
            draft.title("example.org"),
            "Report Kim to example.org's Admins"
        );
        // In a conversation of two, the person may tell who reported.
        assert!(draft.intro().starts_with(
            "Only what you tick below is sent, with your note. Kim is not told who reported. Kim may be able to tell it was you, since only you two are in this conversation."
        ));
        assert!(draft.intro().ends_with("it is not proof of what was said."));
        assert!(draft.has_voice());
        // As it opens: a contact, so harassment; nothing ticked, so no
        // item goes; and it stays on this server.
        let request = draft.request();
        assert_eq!(request.category, Some(ReportCategory::Harassment));
        assert!(request.items.is_empty() && !request.welcome && !request.forward_note);
        assert_eq!(request.forward, ReportForward::No);
        assert_eq!(request.conversation, Some(with_kim));
        // A name or a note counts only once it may be passed on.
        draft.named = true;
        draft.pass_note = true;
        let request = draft.request();
        assert_eq!(request.forward, ReportForward::No);
        assert!(!request.forward_note);
        draft.named = false;
        draft.pass_note = false;
        // It may be passed on, without the name or the note.
        draft.pass = true;
        assert_eq!(draft.request().forward, ReportForward::Allowed);
        // Ticked, without recordings, named, and with the note.
        draft.listed[1].1 = true;
        draft.recordings = false;
        draft.named = true;
        draft.pass_note = true;
        draft.note = "  Every day.\n".into();
        let request = draft.request();
        assert_eq!(
            request.items,
            [ReportPick {
                item: 4,
                audio: false
            }]
        );
        assert_eq!(request.forward, ReportForward::WithName);
        assert!(request.forward_note);
        assert_eq!(request.note, "Every day.");
        // Kept on this server: neither the name nor the note goes.
        draft.pass = false;
        let request = draft.request();
        assert_eq!(request.forward, ReportForward::No);
        assert!(!request.forward_note);

        // Someone who is no contact is most often reported for spam,
        // and nothing on another server means nothing to pass on.
        let stranger = ReportDraft::new(
            ReportWho::Person("bo".into()),
            "bo".into(),
            None,
            Vec::new(),
            false,
            None,
        );
        assert_eq!(stranger.request().category, Some(ReportCategory::Spam));
        assert_eq!(stranger.request().forward, ReportForward::No);
        assert!(!stranger.intro().contains("may be able to tell"));
        // A copy for a channel's staff is offered only for a person
        // with items from a channel, and goes only if ticked.
        assert_eq!(stranger.staff_channel(), None);
        let mut ticked = stranger.clone();
        ticked.to_staff = true;
        ticked.staff_named = true;
        assert!(!ticked.request().channel_staff && !ticked.request().channel_staff_named);
        let mut in_channel = ReportDraft::new(
            ReportWho::Person("bo".into()),
            "bo".into(),
            Some(Target::Channel("Lobby".into())),
            Vec::new(),
            false,
            None,
        );
        assert_eq!(in_channel.staff_channel(), Some("Lobby"));
        assert!(!in_channel.request().channel_staff);
        in_channel.staff_named = true;
        assert!(!in_channel.request().channel_staff_named);
        in_channel.to_staff = true;
        assert!(in_channel.request().channel_staff && in_channel.request().channel_staff_named);
        // A channel: its welcome message goes with it.
        let mut channel = ReportDraft::new(
            ReportWho::Channel("Lobby".into()),
            "the channel Lobby".into(),
            Some(Target::Channel("Lobby".into())),
            Vec::new(),
            true,
            None,
        );
        assert_eq!(
            channel.title("example.org"),
            "Report the channel Lobby to example.org's Admins"
        );
        assert!(channel.request().welcome);
        channel.welcome = false;
        assert!(!channel.request().welcome);
        assert!(channel.intro().contains("Staff can't read or hear your conversations. If someone reports a message, staff see what that person chose to send them."));
        assert!(
            channel
                .intro()
                .contains("The channel's staff are not told who reported.")
        );

        assert_eq!(full_address("Kim", "example.org"), "Kim@example.org");
        assert_eq!(full_address(kim, "example.org"), kim);
    }

    #[test]
    fn a_report_is_passed_on_only_as_its_reporter_allowed() {
        use hermod_proto::Report;
        let report = Report {
            id: "019b0f5e-7c3a-7abc-8def-0123456789ab".into(),
            from: "sam@example.org".into(),
            about: hermod_proto::ReportAbout::Person {
                address: "kim@example.net".into(),
            },
            category: ReportCategory::Spam,
            note: String::new(),
            items: Vec::new(),
            room: None,
            channel: None,
            at: 0,
            state: ReportState::Open,
            outcome: None,
            forward: true,
            forward_with_name: false,
            forward_note: true,
            hub: None,
            forwarded_by: None,
            passed_to: None,
        };
        let own = "example.org";
        assert_eq!(
            pass_on_question(&report.detail(own, None), 3).unwrap(),
            "Pass report 3 on to the Admins of example.net, without the reporter's name and with their note? They get the items the reporter chose, with nobody named but the person reported. This cannot be taken back."
        );
        let kept = Report {
            forward: false,
            ..report.clone()
        };
        assert_eq!(
            pass_on_question(&kept.detail(own, None), 3).unwrap_err(),
            "The reporter does not allow passing this report on."
        );
        let passed = Report {
            passed_to: Some("example.net".into()),
            ..report.clone()
        };
        assert!(
            pass_on_question(&passed.detail(own, None), 3)
                .unwrap_err()
                .contains("already passed on")
        );
        let from_there = Report {
            forwarded_by: Some("example.net".into()),
            ..report.clone()
        };
        assert!(
            pass_on_question(&from_there.detail(own, None), 3)
                .unwrap_err()
                .contains("not passed on again")
        );
        let here = Report {
            about: hermod_proto::ReportAbout::Person {
                address: "bo@example.org".into(),
            },
            ..report
        };
        assert!(
            pass_on_question(&here.detail(own, None), 3)
                .unwrap_err()
                .contains("nobody and no conversation on another server")
        );
        assert_eq!(
            more_reports_words(2),
            "2 more did not fit here. Read them on the staff web page."
        );
    }
}

#[cfg(test)]
mod review_tests {
    #[test]
    fn review_people_and_accounts_without_an_address_prompt() {
        let main = include_str!("main.rs");
        assert!(main.contains("staff::pick_person("));
        let code = include_str!("staff.rs")
            .split_once("mod review_tests")
            .unwrap()
            .0;
        assert!(code.contains("Command::WhoCanHear"));
        assert!(code.contains("Filter &accounts"));
        assert!(code.contains("personal_controls("));
        assert!(main.contains("staff::review_signups("));
    }
}
