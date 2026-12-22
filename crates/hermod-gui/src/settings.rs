//! The Account and Settings dialogs, laid out as a screen reader user
//! expects: a tab for each category, then OK, Cancel and Apply. Account
//! holds what goes to every device of the account through its sealed
//! vault; Settings holds this computer's.
//!
//! Also the smaller dialogs about people: who can hear a conversation, a
//! conversation's own mute, voice, volume and read-aloud switches, and
//! warnings.

pub(crate) mod lazy;
pub(crate) mod mail;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

type Apply = Box<dyn Fn() -> bool>;

use hermod_core::audio::Tone;
use hermod_core::audio_settings::{
    AudioSettings, Duplex, NoiseSuppression, PacketsChoice, QualityChoice, VoxSensitivity,
    WhenTooSlow, WhileTalking,
};
use hermod_core::engine::{self, Command, Hearer, InvitesFrom};
use hermod_core::history::Limits;
use hermod_core::logs;
use hermod_core::sound_styles::{self, SoundStyle};
use hermod_core::sounds;
use hermod_proto::{Availability, MAX_DISPLAY_NAME, MAX_STATUS_MESSAGE, Retention, Status, Target};
use wxdragon::prelude::*;

use crate::{App, GAP, Item, Shared, action, with_app};

/// The width of a page, in device-independent pixels.
const PAGE_WIDTH: i32 = 420;

/// What a status choice says invisible does not hide, in one sentence.
pub(crate) const INVISIBLE_HIDES: &str = "Invisible shows you as offline to your contacts, but the server still knows you are connected, and the members of your conversations still see that you are in them and count you among those who can hear.";

/// The availabilities in the order the status choice lists them.
const AVAILABILITIES: [Availability; 4] = [
    Availability::Available,
    Availability::Away,
    Availability::Busy,
    Availability::Invisible,
];

/// A dialog of pages: a tab for each category, Ctrl+Tab and
/// Ctrl+Shift+Tab to move between them.
struct Paged {
    // Cross-links return to this parent instead of opening another copy.
    parent: Option<Notebook>,
    dialog: Dialog,
    tabs: Notebook,
    pages: Vec<(ScrolledWindow, BoxSizer)>,
    outer: BoxSizer,
    queries: Rc<lazy::Queries>,
}

#[derive(Clone)]
struct OpenPage {
    dialog: Dialog,
    tabs: Notebook,
    apply: Rc<dyn Fn() -> bool>,
}

thread_local! {
    static OPEN: RefCell<Vec<OpenPage>> = const { RefCell::new(Vec::new()) };
}

fn destination(id: i32) -> Option<(usize, &'static str)> {
    match id {
        crate::ID_ACCOUNT_KEEP => Some((account_page::HISTORY, "History on the server")),
        crate::ID_ACCOUNT_LISTENING => Some((account_page::LISTENING, "Listening")),
        crate::ID_SETTINGS_OUTPUT => Some((2, "Output")),
        _ => None,
    }
}

impl Paged {
    fn new(frame: &Frame, title: &str, names: &[&str]) -> Paged {
        // Pages can scroll when large text needs more than the work area.
        let parent = OPEN.with(|o| o.borrow().last().cloned());
        let owner: &dyn WxWidget = match &parent {
            Some(p) => &p.dialog,
            None => frame,
        };
        let dialog = Dialog::builder(owner, title)
            .with_style(DialogStyle::DefaultDialogStyle | DialogStyle::ResizeBorder)
            .build();
        let gap = dialog.from_dip_int(GAP);
        let outer = BoxSizer::builder(Orientation::Vertical).build();
        let tabs = Notebook::builder(&dialog).build();
        let mut pages = Vec::new();
        for name in names {
            let panel = ScrolledWindow::builder(&tabs)
                .with_style(ScrolledWindowStyle::VScroll | ScrolledWindowStyle::HScroll)
                .build();
            let step = panel.from_dip_int(12);
            panel.set_scroll_rate(step, step);
            let sizer = BoxSizer::builder(Orientation::Vertical).build();
            // The panel owns its sizer even if this tab is never visited.
            panel.set_sizer(sizer, true);
            tabs.add_page(&panel, name, pages.is_empty(), None);
            pages.push((panel, sizer));
        }
        outer.add(&tabs, 1, SizerFlag::Expand | SizerFlag::All, gap);
        Paged {
            parent: parent.map(|p| p.tabs),
            dialog,
            tabs,
            pages,
            outer,
            queries: Rc::default(),
        }
    }

    fn page(&self, i: usize) -> (&ScrolledWindow, &BoxSizer) {
        let (p, s) = &self.pages[i];
        (p, s)
    }

    /// A line of text on a page.
    fn text(&self, i: usize, label: &str) -> StaticText {
        let (panel, sizer) = self.page(i);
        let text = StaticText::builder(panel)
            .with_label(&crate::keys::text(label))
            .build();
        text.wrap(panel.from_dip_int(PAGE_WIDTH));
        sizer.add(
            &text,
            0,
            SizerFlag::Expand | SizerFlag::All,
            panel.from_dip_int(GAP),
        );
        text
    }

    /// A labelled text box on a page.
    fn field(&self, i: usize, label: &str, value: &str) -> TextCtrl {
        let (panel, sizer) = self.page(i);
        let field = crate::labelled(
            panel,
            sizer,
            label,
            |p| {
                TextCtrl::builder(p)
                    .with_size(p.from_dip(Size::new(PAGE_WIDTH, -1)))
                    .build()
            },
            0,
        );
        field.set_value(value);
        crate::editing::ordinary(field);
        field
    }

    /// A labelled choice on a page.
    fn choice(&self, i: usize, label: &str, choices: &[&str], selected: usize) -> Choice {
        let (panel, sizer) = self.page(i);
        crate::labelled(
            panel,
            sizer,
            label,
            |p| {
                Choice::builder(p)
                    .with_choices(choices.iter().map(|c| c.to_string()).collect())
                    .with_selection(Some(selected as u32))
                    .build()
            },
            0,
        )
    }

    /// A labelled number on a page.
    fn number(&self, i: usize, label: &str, value: u32, max: i32) -> SpinCtrl {
        let (panel, sizer) = self.page(i);
        crate::labelled(
            panel,
            sizer,
            label,
            |p| {
                SpinCtrl::builder(p)
                    .with_range(1, max)
                    .with_initial_value(value.min(max as u32) as i32)
                    .build()
            },
            0,
        )
    }

    /// A check box on a page.
    fn check(&self, i: usize, label: &str, on: bool) -> CheckBox {
        let (panel, sizer) = self.page(i);
        let check = CheckBox::builder(panel)
            .with_label(&crate::keys::text(label))
            .build();
        check.set_value(on);
        sizer.add(&check, 0, SizerFlag::All, panel.from_dip_int(GAP));
        check
    }

    /// A button on a page that runs a menu command, such as one opening
    /// its own dialog.
    fn command(&self, i: usize, label: &str, app: &Shared, id: i32) -> Button {
        let (panel, sizer) = self.page(i);
        let back = self.parent.zip(destination(id));
        let caption = match back {
            Some((_, (_, name))) => format!("Apply and return to {name}"),
            None => crate::keys::text(label).into_owned(),
        };
        let b = Button::builder(panel).with_label(&caption).build();
        sizer.add(&b, 0, SizerFlag::All, panel.from_dip_int(GAP));
        let app = app.clone();
        b.on_click(move |_| {
            if let Some((tabs, (page, _))) = back {
                let current = OPEN.with(|o| o.borrow().last().cloned());
                if let Some(window) = current
                    && (window.apply)()
                {
                    window.dialog.end_modal(ID_OK);
                    tabs.set_selection(page);
                    tabs.set_focus();
                }
            } else {
                action(&app, id);
            }
        });
        b
    }

    /// Validate and apply visited pages in tab order, regardless of
    /// which page opened first.
    fn run_lazy(
        self,
        start: usize,
        build: impl Fn(&Self, usize) -> Apply + 'static,
        finish: impl Fn() -> bool + 'static,
    ) {
        let pages = Rc::new(lazy::Pages::new(self.pages.len()));
        let paged = Rc::new(self);
        let visit = {
            let pages = pages.clone();
            let paged = paged.clone();
            move |i| {
                pages.visit(i, || {
                    let started = Instant::now();
                    let apply = build(&paged, i);
                    paged.page(i).0.layout();
                    tracing::debug!(
                        page = i,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Settings controls ready"
                    );
                    apply
                })
            }
        };
        visit(start);
        paged.tabs.on_page_changing(move |event| {
            if let Some(index) = event.get_selection().and_then(|n| usize::try_from(n).ok()) {
                visit(index);
            }
            event.base.skip(true);
        });
        paged.show(start, move || {
            pages.visited().all(|apply| apply()) && finish()
        });
    }

    fn show(&self, start: usize, apply: impl Fn() -> bool + 'static) {
        let gap = self.dialog.from_dip_int(GAP);
        let buttons = BoxSizer::builder(Orientation::Horizontal).build();
        let ok = Button::builder(&self.dialog)
            .with_id(ID_OK)
            .with_label("OK")
            .build();
        let cancel = Button::builder(&self.dialog)
            .with_id(ID_CANCEL)
            .with_label("Cancel")
            .build();
        let apply_button = Button::builder(&self.dialog)
            .with_id(ID_APPLY)
            .with_label("Appl&y")
            .build();
        for b in [&ok, &cancel, &apply_button] {
            buttons.add(b, 0, SizerFlag::All, gap / 2);
        }
        self.outer
            .add_sizer(&buttons, 0, SizerFlag::AlignRight | SizerFlag::All, gap / 2);
        ok.set_default();
        // Keep the same viewport when a taller page is first built.
        self.dialog.set_sizer(self.outer, true);
        let mut size = self.dialog.from_dip(Size::new(620, 580));
        if let Some(display) = wxdragon::display::Display::from_window(&self.dialog) {
            let area = display.client_area();
            size.width = size.width.min(area.width);
            size.height = size.height.min(area.height);
        }
        self.dialog.set_size(size);
        self.dialog.layout();
        self.dialog.centre();
        let tabs = self.tabs;
        self.dialog.on_char_hook(move |event| {
            if let WindowEventData::Keyboard(key) = &event
                && key.control_down()
                && !key.alt_down()
                && !key.shift_down()
                && let Some(code) = key.get_key_code()
                && let Some(page) = tab_shortcut(code, tabs.get_page_count())
            {
                tabs.set_selection(page);
                tabs.set_focus();
                return;
            }
            event.skip(true);
        });
        let apply = std::rc::Rc::new(apply);
        {
            let (apply, dialog) = (apply.clone(), self.dialog);
            ok.on_click(move |_| {
                if apply() {
                    dialog.end_modal(ID_OK);
                }
            });
        }
        {
            let apply = apply.clone();
            apply_button.on_click(move |_| {
                apply();
            });
        }
        if start > 0 {
            self.tabs.set_selection(start);
        }
        OPEN.with(|o| {
            o.borrow_mut().push(OpenPage {
                dialog: self.dialog,
                tabs: self.tabs,
                apply,
            })
        });
        self.tabs.set_focus();
        self.dialog.show_modal();
        OPEN.with(|o| o.borrow_mut().pop());
        self.queries.close();
        self.dialog.destroy();
    }
}

fn tab_shortcut(code: i32, count: usize) -> Option<usize> {
    let index = usize::try_from(code.checked_sub(i32::from(b'1'))?).ok()?;
    (index < count.min(9)).then_some(index)
}

/// The Account dialog's pages, in order.
pub(crate) mod account_page {
    pub(crate) const PROFILE: usize = 0;
    pub(crate) const SECURITY: usize = 1;
    pub(crate) const DEVICES: usize = 2;
    pub(crate) const LISTENING: usize = 3;
    pub(crate) const INVITES: usize = 4;
    pub(crate) const HISTORY: usize = 5;
    pub(crate) const PRIVACY: usize = 6;
    pub(crate) const REPORTS: usize = 7;
    pub(crate) const DELETE: usize = 8;
}

/// A **Keep on the server for** choice's labels and what each sets: the
/// choices within `most`, what the server keeps at most, and the setting
/// as it is now if it is none of them (`None`: left as it is); and which
/// is `now`.
pub(crate) fn keep_offer(
    now: Retention,
    most: Retention,
) -> (Vec<String>, Vec<Option<Retention>>, usize) {
    let choices = engine::keep_choices(most);
    let mut labels: Vec<String> = choices.iter().map(|c| c.label.to_string()).collect();
    let mut values: Vec<Option<Retention>> = choices.iter().map(|c| Some(c.keep)).collect();
    let at = match choices.iter().position(|c| c.keep == now) {
        Some(i) => i,
        None => {
            // Set otherwise, such as by an older choice: shown as it is.
            labels.push(engine::keep_label(&now));
            values.push(None);
            labels.len() - 1
        }
    };
    (labels, values, at)
}

/// File, Account: what the account shows of you and what it does on every
/// device, and its security.
pub(crate) fn account_dialog(app: &Shared) {
    account_dialog_at(app, account_page::PROFILE);
}

thread_local! {
    static ACCOUNT: Cell<Option<Dialog>> = const { Cell::new(None) };
}

pub(crate) fn end_account() {
    mail::close();
    if let Some(dialog) = ACCOUNT.take() {
        dialog.end_modal(ID_CANCEL);
    }
}

const ACCOUNT_NAMES: [&str; 9] = [
    "Profile",
    "Sign-in and security",
    "Devices and keys",
    "Listening",
    "Contacts and invites",
    "History on the server",
    "Privacy and blocking",
    "Reports",
    "Delete account",
];

pub(crate) fn account_dialog_at(app: &Shared, start: usize) {
    if !app.borrow().logged_in() {
        app.borrow_mut().say("Log in first.");
        return;
    }
    let paged = Paged::new(&app.borrow().w.frame, "Account", &ACCOUNT_NAMES);
    ACCOUNT.set(Some(paged.dialog));
    let window = app.clone();
    paged.run_lazy(
        start,
        move |paged, i| account_controls(paged, i, &window),
        || true,
    );
    ACCOUNT.set(None);
    mail::close();
    crate::account::close_controls(app);
}

fn account_controls(paged: &Paged, page: usize, app: &Shared) -> Apply {
    let (panel, sizer) = paged.pages[page];
    match page {
        account_page::PROFILE => return profile_page(paged, app),
        account_page::SECURITY => {
            mail::security(app, panel, sizer);
            paged.command(
                account_page::SECURITY,
                "Change pass&word...",
                app,
                crate::ID_CHANGE_PASSWORD,
            );
            if app.borrow().web {
                paged.command(
                    account_page::SECURITY,
                    "Open my acco&unt page",
                    app,
                    crate::ID_ACCOUNT_PAGE,
                );
            }

            crate::account::security_controls(app, panel, sizer);
        }
        account_page::DEVICES => {
            crate::account::devices_controls(app, panel, sizer);
            paged.command(
                account_page::DEVICES,
                "&Link a device...",
                app,
                crate::ID_LINK_DEVICE,
            );
            paged.command(
                account_page::DEVICES,
                "Create a new &recovery key...",
                app,
                crate::ID_RECOVERY,
            );
            paged.command(
                account_page::DEVICES,
                "C&hange keys and unlink other devices...",
                app,
                crate::ID_CHANGE_KEYS,
            );
            // Only for a device not linked yet: a linked one changes its keys
            // above instead, keeping the lists.
            if app.borrow().unlinked {
                paged.command(
                    account_page::DEVICES,
                    "&Start over with new keys...",
                    app,
                    crate::ID_START_OVER,
                );
            }
        }
        account_page::LISTENING => return listening_page(paged, app),
        account_page::INVITES => return contacts_page(paged, app),
        account_page::HISTORY => return retention_page(paged, app),
        account_page::PRIVACY => return privacy_page(paged, app),
        account_page::REPORTS => {
            paged.text(
                page,
                "Reports you sent are kept by your server. Unsent drafts stay on this device.",
            );
            for (label, open) in [
                (
                    "Reports you &sent...",
                    crate::staff::sent_reports_dialog as fn(&Shared),
                ),
                ("Report &drafts...", crate::staff::report_drafts_dialog),
            ] {
                let app = app.clone();
                crate::account::button(&panel, &crate::account::button_row(&panel, &sizer), label)
                    .on_click(move |_| open(&app));
            }
        }
        account_page::DELETE => {
            paged.text(page, "Review what happens to your channels before deleting this account. A pending deletion requested on the web can be canceled here.");
            paged.command(
                page,
                "Review &deleting my account...",
                app,
                crate::ID_REVIEW_DELETION,
            );
            mail::deletion(app, panel, sizer);
        }
        _ => unreachable!(),
    }
    Box::new(|| true)
}

fn profile_problem(name: &str, message: &str) -> Option<(bool, String)> {
    for (is_name, label, length, limit) in [
        (true, "Display name", name.chars().count(), MAX_DISPLAY_NAME),
        (
            false,
            "Status message",
            message.chars().count(),
            MAX_STATUS_MESSAGE,
        ),
    ] {
        if length > limit {
            return Some((
                is_name,
                format!("{label} has {length} characters. The limit is {limit}."),
            ));
        }
    }
    None
}

fn profile_page(paged: &Paged, app: &Shared) -> Apply {
    let (name, status) = {
        let a = app.borrow();
        (a.display_name.clone(), a.status.clone())
    };
    paged.text(account_page::PROFILE,
        "Your display name and status message are encrypted with your profile key, which only your contacts and the members of your conversations have: the server sees only your address.",
    );
    let display = paged.field(account_page::PROFILE, "&Display name", &name);
    let name_error = paged.text(account_page::PROFILE, "");
    let status_names: Vec<&str> = AVAILABILITIES
        .iter()
        .map(|a| availability_name(*a))
        .collect();
    let at = AVAILABILITIES
        .iter()
        .position(|a| *a == status.availability)
        .unwrap_or(0);
    let availability = paged.choice(account_page::PROFILE, "&Status", &status_names, at);
    paged.text(account_page::PROFILE, INVISIBLE_HIDES);
    let message = paged.field(account_page::PROFILE, "Status &message", &status.message);

    let status_error = paged.text(account_page::PROFILE, "");
    let tabs = paged.tabs;
    let panel = paged.pages[account_page::PROFILE].0;
    let changed_name = changes(move || display.get_value().trim().to_owned());
    let changed_words = changes(move || message.get_value().trim().to_owned());
    let changed_status = changes(move || availability.get_selection());
    let app = app.clone();
    Box::new(move || {
        // Apply walks the pages in tab order. Profile is the only free-text
        // draft, so no other page can send a command before this validates.
        name_error.set_label("");
        status_error.set_label("");
        if let Some((is_name, error)) =
            profile_problem(display.get_value().trim(), message.get_value().trim())
        {
            tabs.set_selection(account_page::PROFILE);
            let (field, label) = if is_name {
                (display, name_error)
            } else {
                (message, status_error)
            };
            label.set_label(&error);
            panel.layout();
            field.set_focus();
            crate::account::tell(&app, error, true);
            return false;
        }
        let mut a = app.borrow_mut();
        if let Some(name) = changed_name() {
            a.display_name.clone_from(&name);
            a.send(Command::SetDisplayName(name));
        }
        let wanted = Status {
            availability: changed_status()
                .flatten()
                .and_then(|i| AVAILABILITIES.get(i as usize).copied())
                .unwrap_or(a.status.availability),
            message: changed_words().unwrap_or_else(|| a.status.message.clone()),
        };
        if wanted != a.status {
            a.send(Command::SetStatus(wanted));
        }
        true
    })
}

fn listening_page(paged: &Paged, app: &Shared) -> Apply {
    let play_missed_now = app.borrow().play_missed;
    let play_missed = paged.check(
        account_page::LISTENING,
        "Play &missed voice messages from contacts when you come back",
        play_missed_now,
    );
    paged.text(
        account_page::LISTENING,
        "When Hermod connects, the voice messages from contacts that you missed play one after another, oldest first. Talking or Stop playing ends that, and the rest stay missed. Voice messages in channels never play by themselves.",
    );

    paged.command(
        account_page::LISTENING,
        "Download missed voice messages &ahead on this device...",
        app,
        crate::ID_SETTINGS_OUTPUT,
    );
    let (now, channels) = {
        let a = app.borrow();
        let channels = a
            .all_items
            .iter()
            .flatten()
            .filter_map(|i| match i {
                Item::Channel(c) => {
                    Some((c.name.clone(), hermod_core::commands::channel_spoken(c)))
                }
                _ => None,
            })
            .collect();
        (a.listening.clone(), channels)
    };
    let back = paged.check(
        account_page::LISTENING,
        "&Talk back to the last channel heard",
        now.talk_back,
    );
    let (panel, sizer) = paged.pages[account_page::LISTENING];
    let scan = changes(crate::listening::controls(panel, sizer, &now, channels));
    let play = changes(move || play_missed.get_value());
    let back = changes(move || back.get_value());
    let app = app.clone();
    Box::new(move || {
        let a = app.borrow();
        if let Some(on) = play() {
            a.send(Command::SetPlayMissed(on));
        }
        if let Some(on) = back() {
            a.send(Command::Listen(engine::ListenAct::TalkBack(on)));
        }
        if let Some(act) = scan() {
            a.send(Command::Listen(act));
        }
        true
    })
}

fn contacts_page(paged: &Paged, app: &Shared) -> Apply {
    let (auto_join, invites_from) = {
        let a = app.borrow();
        (a.auto_join, a.invites_from)
    };
    let auto = paged.check(
        account_page::INVITES,
        "&Auto-join channels when a verified contact invites you",
        auto_join,
    );
    paged.text(account_page::INVITES,
        "Otherwise each invite waits in Conversations, Invites and requests, for you to join or decline it.",
    );
    paged.command(
        account_page::INVITES,
        "Invites &waiting...",
        app,
        crate::ID_INVITATIONS,
    );
    let from_labels: Vec<&str> = InvitesFrom::ALL.iter().map(|from| from.label()).collect();
    let from_at = InvitesFrom::ALL
        .iter()
        .position(|from| *from == invites_from)
        .unwrap_or(0);
    let from = paged.choice(
        account_page::INVITES,
        "&Take contact requests and channel invites from",
        &from_labels,
        from_at,
    );
    paged.text(account_page::INVITES,
        "Requests and invites from anyone else are dropped, and their senders are not told. With My contacts, no contact request reaches you.",
    );
    paged.text(account_page::INVITES,
        "A contact link lets whoever holds it send you a contact request, whatever you take requests from.",
    );
    paged.command(
        account_page::INVITES,
        "S&hare a contact link...",
        app,
        crate::ID_CONTACT_LINK,
    );
    paged.command(
        account_page::INVITES,
        "Contact lin&ks...",
        app,
        crate::ID_CONTACT_LINKS,
    );

    let auto = changes(move || auto.get_value());
    let from = changes(move || from.get_selection());
    let app = app.clone();
    Box::new(move || {
        let mut a = app.borrow_mut();
        if let Some(on) = auto() {
            a.send(Command::SetAutoJoin(on));
        }
        if let Some(value) = from()
            .flatten()
            .and_then(|i| InvitesFrom::ALL.get(i as usize).copied())
        {
            a.invites_from = value;
            a.send(Command::SetInvitesFrom(value));
        }
        true
    })
}

fn retention_page(paged: &Paged, app: &Shared) -> Apply {
    // The account's, on every device: it offers no more than the
    // server keeps.
    let (keep_now, keep_most) = app.borrow().keep;
    let (keep_labels, keep_values, keep_at) = keep_offer(keep_now, keep_most);
    let keep_label_refs: Vec<&str> = keep_labels.iter().map(String::as_str).collect();
    let keep = paged.choice(
        account_page::HISTORY,
        "&Keep on the server for",
        &keep_label_refs,
        keep_at,
    );
    paged.text(account_page::HISTORY, engine::KEEP_HELP);
    paged.text(
        account_page::HISTORY,
        &format!(
            "The most your server keeps: {}.",
            engine::describe_retention(&keep_most)
        ),
    );

    let keep = changes(move || keep.get_selection());
    let app = app.clone();
    Box::new(move || {
        if let Some(wanted) = keep()
            .flatten()
            .and_then(|i| keep_values.get(i as usize).copied().flatten())
            && wanted != app.borrow().keep.0
        {
            app.borrow().send(Command::SetKeep(wanted));
        }
        true
    })
}

fn privacy_page(paged: &Paged, app: &Shared) -> Apply {
    let ((local, local_locked), local_domain) = {
        let a = app.borrow();
        (a.local_account, a.local_domain.clone())
    };
    // The account's, on every device.
    let receipts = paged.check(
        account_page::PRIVACY,
        "Read &receipts",
        app.borrow().read_receipts,
    );
    paged.text(
        account_page::PRIVACY,
        "With contacts only, on every device you use. When on, your contacts see when you read their messages or hear their voice messages, and you see theirs: your messages end with read, or heard. Both of you must turn it on. Your server sees when you read, in which conversation.",
    );
    paged.text(
        account_page::PRIVACY,
        "A local account is known to your server only. Other servers are told nothing about it, not even that it exists. It cannot add contacts on other servers or be in a channel that other servers can reach. Your contacts on other servers stay in your list and cannot be reached.",
    );
    let local_check = paged.check(account_page::PRIVACY, "&Local to this server", local);
    if local_locked {
        // Only the server's admins change it back.
        local_check.enable(false);
    }
    paged.text(
        account_page::PRIVACY,
        &local_words(&local_domain, local, local_locked),
    );

    paged.command(
        account_page::PRIVACY,
        "&Blocked people and servers...",
        app,
        crate::ID_BLOCKED,
    );

    let local_check = changes(move || local_check.get_value());
    let receipts = changes(move || receipts.get_value());
    let app = app.clone();
    Box::new(move || {
        let a = app.borrow();
        if let Some(on) = local_check()
            && !a.local_account.1
            && on != a.local_account.0
        {
            a.send(Command::SetLocalAccount { on, review: None });
        }
        if let Some(on) = receipts() {
            a.send(Command::SetReceipts(on));
        }
        true
    })
}

/// What the Privacy page says under **Local to this server**: how the
/// account stands, and who set it.
fn local_words(domain: &str, on: bool, locked: bool) -> String {
    if domain.is_empty() {
        // The server has not said otherwise: the account is not local.
        return "This account can reach other servers.".to_string();
    }
    engine::local_account_words(domain, on, locked)
}

/// How an availability reads in the status choice.
pub(crate) fn availability_name(a: Availability) -> &'static str {
    match a {
        Availability::Available => "Available",
        Availability::Away => "Away",
        Availability::Busy => "Busy, do not disturb",
        Availability::Invisible => "Invisible, shown offline to contacts",
    }
}

/// File, Settings: what this computer does.
pub(crate) fn settings_dialog(app: &Shared) {
    settings_dialog_at(app, 0);
}

/// Only a value edited since the last Apply belongs to this dialog.
/// In particular, an unrelated change in another window is left alone.
fn changes<T: PartialEq + Clone>(read: impl Fn() -> T) -> impl Fn() -> Option<T> {
    let baseline = RefCell::new(read());
    move || {
        let value = read();
        if value == *baseline.borrow() {
            None
        } else {
            baseline.replace(value.clone());
            Some(value)
        }
    }
}

const SETTINGS: [&str; 10] = [
    "Talking",
    "Input",
    "Output",
    "Sounds",
    "Speech",
    "Notifications",
    "History on this device",
    "Window",
    "Scripting",
    "Diagnostics",
];

/// File, Settings, opened on page `start`. No provider is required
/// for the user to focus, navigate, or cancel.
pub(crate) fn settings_dialog_at(app: &Shared, start: usize) {
    let opened = Instant::now();
    let paged = Paged::new(&app.borrow().w.frame, "Settings", &SETTINGS);
    let focused = Cell::new(false);
    paged.tabs.on_set_focus(move |event| {
        if !focused.replace(true) {
            tracing::debug!(
                elapsed_ms = opened.elapsed().as_millis() as u64,
                "Settings first focus"
            );
        }
        event.skip(true);
    });
    let painted = Cell::new(false);
    paged.dialog.on_paint(move |event| {
        if !painted.replace(true) {
            tracing::debug!(
                elapsed_ms = opened.elapsed().as_millis() as u64,
                "Settings first paint"
            );
        }
        event.skip(true);
    });
    let audio = Rc::new(AudioEdits::default());
    let pages = audio.clone();
    let settings = app.clone();
    let owner = app.clone();
    let previous = app.borrow_mut().voice_preview.take();
    paged.run_lazy(
        start,
        move |paged, i| build_page(paged, i, &owner, &pages),
        move || audio.apply(&settings),
    );
    let mut app = app.borrow_mut();
    app.voice_preview = previous;
    if let Some(preview) = previous {
        preview.show(app.voice_input);
    }
}

fn build_page(paged: &Paged, i: usize, app: &Shared, audio: &AudioEdits) -> Apply {
    match i {
        0 => talking_page(paged, app),
        1 => input_page(paged, i, app, audio),
        2 => output_page(paged, i, app, audio),
        3 => sounds_page(paged, i, app),
        4 => speech_page(paged, app),
        5 => notification_page(paged, app),
        6 => history_page(paged, app),
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        7 => window_page(paged, i, app),
        8 => scripting_page(paged, i, app),
        9 => diagnostics_page(paged, i, app),
        _ => unreachable!(),
    }
}

fn timing_value(ms: i32) -> String {
    match ms {
        0 => "Off (0 milliseconds)".into(),
        1 => "1 millisecond".into(),
        _ => format!("{ms} milliseconds"),
    }
}

fn talking_page(paged: &Paged, app: &Shared) -> Apply {
    let (talk_mode, lock_ms, release_ms, global, say_listeners, say_servers) = {
        let a = app.borrow();
        let audio = hermod_core::audio_settings::get();
        (
            a.talk_mode,
            i32::from(audio.talk_lock_ms),
            i32::from(audio.talk_release_ms),
            a.global_key_name(),
            a.say_listeners,
            a.say_servers,
        )
    };
    paged.command(0, "&Push-to-talk key...", app, crate::ID_TALK_KEY);
    let modes = [
        "Hold to talk",
        "Press to start talking, press again to stop",
    ];
    let mode = paged.choice(
        0,
        "Push-to-talk key &mode",
        &modes,
        usize::from(talk_mode == crate::talk_key::Mode::Toggle),
    );
    let (page, sizer) = paged.page(0);
    let timing = |label: &str, value: i32| {
        let slider = crate::labelled(
            page,
            sizer,
            label,
            |p| {
                Slider::builder(p)
                    .with_min_value(0)
                    .with_max_value(crate::talk_key::MAX_KEY_MS)
                    .with_value(value)
                    .build()
            },
            0,
        );
        // On Windows wx's numeric labels sit between the descriptive
        // label and the trackbar, so the reader gets e.g. "0" as its
        // name. Put the readout after the native millisecond slider.
        slider.set_name(&label.replace('&', ""));
        let readout = paged.text(0, &timing_value(value));
        let update = move || readout.set_label(&timing_value(slider.value()));
        slider.on_slider(move |_| update());
        slider.on_key_down(move |event| {
            if let WindowEventData::Keyboard(key) = &event
                && !key.control_down()
                && !key.alt_down()
                && !key.shift_down()
            {
                let step = match key.get_key_code() {
                    Some(WXK_RIGHT | WXK_UP) => 10,
                    Some(WXK_LEFT | WXK_DOWN) => -10,
                    Some(WXK_PAGEUP) => 100,
                    Some(WXK_PAGEDOWN) => -100,
                    _ => 0,
                };
                if step != 0 {
                    slider.set_value((slider.value() + step).clamp(0, crate::talk_key::MAX_KEY_MS));
                    // A programmatic change sends no slider event.
                    update();
                    return;
                }
            }
            event.skip(true);
        });
        slider
    };
    let lock = timing(
        "Push-to-talk &lock time in milliseconds (0 turns off locking)",
        lock_ms,
    );
    paged.text(0, "Locking is off by default. Set up to 1,000 milliseconds. With a lock time set, press the same key twice within that time to lock a live turn. Press once more to stop.");
    let release = timing(
        "Push-to-talk &release delay in milliseconds (0 stops immediately)",
        release_ms,
    );
    paged.text(0, "Off by default. Your microphone keeps sending for this long after you let go, up to 1,000 milliseconds. Try 150 if the ends of words are missing. The lock time and release delay overlap.");
    let enable = move || {
        let held = mode.get_selection() == Some(0);
        lock.enable(held);
        release.enable(held);
    };
    enable();
    mode.on_selection_changed(move |_| enable());
    let times = changes(move || (lock.value(), release.value()));
    paged.text(
        0,
        &match global {
            Some(name) => format!("Global push-to-talk key: {name}. It talks from any app, with Hermod in the background too."),
            None => "No global push-to-talk key: the push-to-talk key works only in Hermod's window.".to_string(),
        },
    );
    paged.command(0, "&Global push-to-talk key...", app, crate::ID_GLOBAL_KEY);
    let listeners = paged.check(
        0,
        "Announce &who can hear when I talk, as in To Testers, 4 can hear",
        say_listeners,
    );
    let servers = paged.check(
        0,
        "Always say which &server someone on another server is on, as in Kim from example.net",
        say_servers,
    );
    let reply_mode = paged.check(
        0,
        "Reply m&ode: the push-to-talk key talks to whoever talked last",
        app.borrow().reply_mode,
    );
    // Away when idle: this computer's, in audio.json.
    let away_now = hermod_core::audio_settings::get().away_minutes;
    let away_rows: Vec<String> = hermod_core::audio_settings::AWAY_MINUTES
        .iter()
        .map(|m| hermod_core::audio_settings::away_words(*m))
        .collect();
    let away_refs: Vec<&str> = away_rows.iter().map(String::as_str).collect();
    let away = paged.choice(
        0,
        "Away when &idle: show as away after not using this computer for",
        &away_refs,
        hermod_core::audio_settings::AWAY_MINUTES
            .iter()
            .position(|m| *m == away_now)
            .unwrap_or(2),
    );
    paged.text(
        0,
        "Only while your status is Available; your other devices in use still show you as Available.",
    );

    let listeners = changes(move || listeners.get_value());
    let servers = changes(move || servers.get_value());
    let reply_mode = changes(move || reply_mode.get_value());

    let mode = changes(move || mode.get_selection());
    let away = changes(move || away.get_selection());
    let app = app.clone();
    Box::new(move || {
        if let Some(minutes) = away().flatten().and_then(|n| {
            hermod_core::audio_settings::AWAY_MINUTES
                .get(n as usize)
                .copied()
        }) {
            if let Err(e) = hermod_core::audio_settings::update(|s| s.away_minutes = minutes) {
                app.borrow_mut().say(&format!("Could not save that: {e:#}"));
            }
            with_app(&app, App::check_idle);
        }
        let mut a = app.borrow_mut();
        if let Some(on) = reply_mode() {
            a.set_reply_mode(on);
        }
        if let Some((lock, release)) = times()
            && let Err(e) = hermod_core::audio_settings::update(|s| {
                s.talk_lock_ms = lock as u16;
                s.talk_release_ms = release as u16;
            })
        {
            a.say(&format!("Could not save that: {e:#}"));
        }
        if let Some(n) = mode().flatten() {
            a.set_talk_mode(if n == 1 {
                crate::talk_key::Mode::Toggle
            } else {
                crate::talk_key::Mode::Hold
            });
        }
        if let Some(on) = listeners() {
            a.set_say_listeners(on);
        }
        if let Some(on) = servers() {
            a.set_say_servers(on);
        }
        true
    })
}

fn speech_page(paged: &Paged, app: &Shared) -> Apply {
    let (speak, read) = {
        let a = app.borrow();
        (a.speech.enabled, a.read_messages)
    };
    let speak = paged.check(
        4,
        "&Speak announcements through the screen reader (Ctrl+Shift+S)",
        speak,
    );
    let read = paged.check(4, "&Read messages aloud as they arrive", read);
    #[cfg(target_os = "macos")]
    let system_voice = paged.check(
        4,
        "With VoiceOver off, speak with the syst&em voice",
        app.borrow().speech.system_voice,
    );
    paged.text(
        4,
        "A conversation can have its own: select it, then Conversations, Conversation settings.",
    );
    let speak = changes(move || speak.get_value());
    let read = changes(move || read.get_value());

    #[cfg(target_os = "macos")]
    let system_voice = changes(move || system_voice.get_value());
    let app = app.clone();
    Box::new(move || {
        let mut a = app.borrow_mut();
        if let Some(on) = speak() {
            a.set_speak(on);
        }
        if let Some(on) = read() {
            a.set_read_messages(on);
        }
        #[cfg(target_os = "macos")]
        if let Some(on) = system_voice() {
            a.speech.system_voice = on;
            a.keep_bool("system_voice", on);
        }
        true
    })
}

fn notification_page(paged: &Paged, app: &Shared) -> Apply {
    let notify_now = app.borrow().notifications;
    let notify = paged.check(
        5,
        "Show desktop &notifications when Hermod is not in front",
        notify_now,
    );
    paged.text(
        5,
        "For messages, reactions to your messages, nudges, contact requests and invites. Never for conversations with notifications muted, or while your status is Busy.",
    );

    #[cfg(target_os = "macos")]
    {
        let status = paged.text(5, "Checking notification permission...");
        let panel = *paged.page(5).0;
        paged
            .queries
            .fetch(5, crate::notifications::status, move |line| {
                status.set_label(&line);
                status.wrap(panel.from_dip_int(PAGE_WIDTH));
                panel.layout();
                1
            });
    }
    let notify = changes(move || notify.get_value());
    let app = app.clone();
    Box::new(move || {
        if let Some(on) = notify() {
            app.borrow_mut().set_notifications(on);
        }
        true
    })
}

fn history_page(paged: &Paged, app: &Shared) -> Apply {
    let limits = app.borrow().history_limits;
    paged.text(
        6,
        "On this device only: how much it saves of your conversations. Older items go first when a limit is reached. There is no time limit: what the server keeps does not change what this device keeps.",
    );
    let texts = paged.number(
        6,
        "Most &messages per conversation",
        limits.texts,
        1_000_000,
    );
    let turns = paged.number(
        6,
        "Most &voice messages per conversation",
        limits.turns,
        100_000,
    );
    let megabytes = paged.number(
        6,
        "Most &space in all, in megabytes",
        (limits.total_bytes >> 20) as u32,
        100_000,
    );
    paged.command(6, "C&lear all history...", app, crate::ID_CLEAR_ALL_HISTORY);
    // The account's: kept in Account, History on the server, and only
    // opened from here.
    paged.command(
        6,
        "Change &history on the server for your account...",
        app,
        crate::ID_ACCOUNT_KEEP,
    );

    let texts = changes(move || texts.value().max(1) as u32);
    let turns = changes(move || turns.value().max(1) as u32);
    let bytes = changes(move || (megabytes.value().max(1) as u64) << 20);
    let app = app.clone();
    Box::new(move || {
        let mut a = app.borrow_mut();
        let limits = Limits {
            texts: texts().unwrap_or(a.history_limits.texts),
            turns: turns().unwrap_or(a.history_limits.turns),
            total_bytes: bytes().unwrap_or(a.history_limits.total_bytes),
        };
        if limits != a.history_limits {
            a.set_history_limits(limits);
        }
        true
    })
}

fn scripting_page(paged: &Paged, i: usize, app: &Shared) -> Apply {
    let control_socket = app.borrow().control_socket;
    let scripting = paged.check(
        i,
        "&Let scripts and other programs control Hermod",
        control_socket,
    );
    paged.text(
        i,
        "Scripts and other programs of yours can talk, send messages and follow events while you are logged in.",
    );

    let scripting = changes(move || scripting.get_value());
    let app = app.clone();
    Box::new(move || {
        if let Some(on) = scripting() {
            app.borrow_mut().set_control_socket(on);
        }
        true
    })
}

fn diagnostics_page(paged: &Paged, i: usize, app: &Shared) -> Apply {
    let level_names = [
        "Off",
        "Normal",
        "Detailed, for bug reports",
        "Everything (trace), until Hermod next starts",
    ];
    let level_at = match logs::level() {
        logs::Level::Off => 0,
        logs::Level::Normal => 1,
        logs::Level::Detailed => 2,
        logs::Level::Everything => 3,
    };
    let level = paged.choice(i, "Diagnostic &log", &level_names, level_at);
    paged.text(
        i,
        "The log stays on this computer. A detailed log names your conversations, so share it only with someone you trust. Everything is for hunting one bug: it logs every step, grows fast, and goes back to Normal when Hermod next starts. To send the logs with a bug report, use Help, Save a diagnostic report.",
    );
    paged.command(i, "Open the log &folder", app, crate::ID_LOG_FOLDER);

    let level = changes(move || level.get_selection());
    let app = app.clone();
    Box::new(move || {
        if let Some(n) = level().flatten() {
            app.borrow_mut().set_log_level(match n {
                0 => logs::Level::Off,
                2 => logs::Level::Detailed,
                3 => logs::Level::Everything,
                _ => logs::Level::Normal,
            });
        }
        true
    })
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn window_page(paged: &Paged, i: usize, app: &Shared) -> Apply {
    let tray = app.borrow().tray_settings;
    #[cfg(any(windows, target_os = "linux"))]
    let tray_checks = {
        paged.text(
            i,
            "Hermod can keep running in the notification area, beside the clock, with its window hidden. Starting Hermod again, or choosing its icon there, brings the window back; File, Quit closes it.",
        );
        (
            paged.check(
                i,
                "&Closing the window (Alt+F4) puts Hermod in the notification area",
                tray.close,
            ),
            paged.check(
                i,
                "&Minimizing puts Hermod in the notification area",
                tray.minimize,
            ),
            paged.check(
                i,
                "&Start in the notification area when the login is saved",
                tray.start,
            ),
            paged.check(
                i,
                if cfg!(windows) {
                    "Start Hermod when I &log in to Windows"
                } else {
                    "Start Hermod when I &log in"
                },
                false,
            ),
        )
    };
    #[cfg(target_os = "macos")]
    let tray_checks = {
        paged.text(
            i,
            "Closing the window keeps Hermod running and logged in. Click Hermod in the Dock, or open Hermod again, to bring the window back; Hermod, Quit Hermod (Command+Q) closes it.",
        );
        (
            paged.check(i, "Show Hermod in the &menu bar", tray.menu_bar),
            paged.check(
                i,
                "&Start with the window hidden when the login is saved",
                tray.start,
            ),
            paged.check(i, "Start Hermod when I &log in", false),
        )
    };

    #[cfg(any(windows, target_os = "linux"))]
    let (close, minimize, start, login) = tray_checks;
    #[cfg(target_os = "macos")]
    let (menu_bar, start, login) = tray_checks;
    let start = changes(move || start.get_value());
    #[cfg(any(windows, target_os = "linux"))]
    let close = changes(move || close.get_value());
    #[cfg(any(windows, target_os = "linux"))]
    let minimize = changes(move || minimize.get_value());
    #[cfg(target_os = "macos")]
    let menu_bar = changes(move || menu_bar.get_value());

    let status = paged.text(i, "Checking the login setting...");
    login.enable(false);
    let previous = Rc::new(Cell::new(None));
    let loaded = previous.clone();
    paged
        .queries
        .fetch(i, crate::autostart::is_on, move |value| {
            loaded.set(Some(value));
            login.set_value(value);
            login.enable(true);
            status.set_label("");
            1
        });
    let app = app.clone();
    Box::new(move || {
        let mut a = app.borrow_mut();
        let mut next = a.tray_settings;
        next.start = start().unwrap_or(next.start);
        #[cfg(any(windows, target_os = "linux"))]
        {
            next.close = close().unwrap_or(next.close);
            next.minimize = minimize().unwrap_or(next.minimize);
        }
        #[cfg(target_os = "macos")]
        {
            next.menu_bar = menu_bar().unwrap_or(next.menu_bar);
        }
        if next != a.tray_settings {
            a.set_tray_settings(next);
        }
        let value = login.get_value();
        if previous.get().is_some_and(|was| was != value) {
            match crate::autostart::set(value) {
                Ok(()) => {
                    previous.set(Some(value));
                    a.say(if value {
                        "Hermod starts when you log in."
                    } else {
                        "Hermod no longer starts when you log in."
                    });
                }
                Err(e) => {
                    status.set_label("Could not change the login setting.");
                    a.say(&format!("Could not change starting at login: {e}"));
                    return false;
                }
            }
        }
        true
    })
}

/// The devices as a choice lists them: the system's default first, then
/// each by name, and the one chosen before if it is not here now.
fn device_names(all: Vec<String>, chosen: Option<&str>) -> (Vec<String>, Vec<Option<String>>) {
    let mut names = vec!["The system's default".to_string()];
    let mut values = vec![None];
    for d in all {
        names.push(d.clone());
        values.push(Some(d));
    }
    if let Some(chosen) = chosen
        && !values.iter().any(|v| v.as_deref() == Some(chosen))
    {
        names.push(format!("{chosen} (not connected)"));
        values.push(Some(chosen.to_string()));
    }
    (names, values)
}

/// Show the current device immediately. Read the selection again when
/// the list arrives, since the user may have already picked Default.
fn device(
    paged: &Paged,
    i: usize,
    label: &str,
    chosen: Option<String>,
    read: fn() -> Vec<String>,
) -> impl Fn() -> Option<String> + use<> {
    let mut names = vec!["The system's default"];
    names.extend(chosen.as_deref());
    let choice = paged.choice(i, label, &names, usize::from(chosen.is_some()));
    let values = Rc::new(RefCell::new(vec![None, chosen]));
    let selected = {
        let values = values.clone();
        move || {
            choice
                .get_selection()
                .and_then(|n| values.borrow().get(n as usize).cloned())
                .flatten()
        }
    };
    let status = paged.text(i, "Looking for audio devices...");
    let current = selected.clone();
    paged.queries.fetch(i, read, move |all| {
        let count = all.len();
        let wanted = current();
        let (labels, loaded) = device_names(all, wanted.as_deref());
        choice.clear();
        for label in labels {
            choice.append(&label);
        }
        choice.set_selection(loaded.iter().position(|v| *v == wanted).unwrap_or(0) as u32);
        *values.borrow_mut() = loaded;
        status.set_label(&format!("Audio devices found: {count}."));
        count
    });
    selected
}

/// A volume in steps of 10%, and the one set now if it is between them.
fn volume_choice(paged: &Paged, i: usize, label: &str, now: u16, most: u16) -> (Choice, Vec<u16>) {
    let mut steps: Vec<u16> = (0..=most).step_by(10).collect();
    if !steps.contains(&now) {
        steps.push(now);
        steps.sort_unstable();
    }
    let names: Vec<String> = steps
        .iter()
        .map(|v| {
            if *v == 100 {
                "100% (unchanged)".to_string()
            } else {
                format!("{v}%")
            }
        })
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let at = steps.iter().position(|v| *v == now).unwrap_or(0);
    (paged.choice(i, label, &names, at), steps)
}

/// The choices are this computer's preferences. This read-only field
/// follows both pending edits and changes from the conversation's host.
#[derive(Clone, Copy)]
pub(super) struct VoicePreview {
    quality: Choice,
    packets: Choice,
    words: TextCtrl,
    saved: (QualityChoice, PacketsChoice),
}

impl VoicePreview {
    fn quality(self) -> QualityChoice {
        self.quality
            .get_selection()
            .and_then(|n| QualityChoice::ALL.get(n as usize).copied())
            .unwrap_or(self.saved.0)
    }

    fn packets(self) -> PacketsChoice {
        self.packets
            .get_selection()
            .and_then(|n| PacketsChoice::ALL.get(n as usize).copied())
            .unwrap_or(self.saved.1)
    }

    fn show(self, input: Option<engine::VoiceInput>) -> String {
        let text = match input {
            Some(limits) => limits.describe(self.quality(), self.packets()),
            None => "Connect to see the voice settings for this conversation.".to_string(),
        };
        self.words.change_value(&text);
        text
    }
}

impl App {
    pub(super) fn show_voice_input(&mut self, input: Option<engine::VoiceInput>) {
        self.voice_input = input;
        if let Some(preview) = self.voice_preview {
            preview.show(input);
        }
    }
}

fn input_page(paged: &Paged, input: usize, app: &Shared, audio: &AudioEdits) -> Apply {
    let now = hermod_core::audio_settings::get();
    let microphone = device(
        paged,
        input,
        "&Microphone",
        now.microphone,
        hermod_core::audio::input_devices,
    );
    let (mic_volume, mic_volumes) = volume_choice(
        paged,
        input,
        "Microphone &volume",
        now.mic_volume,
        hermod_core::audio_settings::MAX_MIC_VOLUME,
    );
    let when_too_slow = paged.choice(
        input,
        "If this device is too slo&w for these effects",
        &WhenTooSlow::ALL.map(WhenTooSlow::describe),
        WhenTooSlow::ALL
            .iter()
            .position(|w| *w == now.when_too_slow)
            .unwrap_or(0),
    );
    let vox = paged.check(
        input,
        "Voice &activity: talk when I speak, with no key (Ctrl+Shift+H)",
        now.vox,
    );
    let vox_sensitivity = paged.choice(
        input,
        "Voice activity &sensitivity",
        &VoxSensitivity::ALL.map(VoxSensitivity::describe),
        VoxSensitivity::ALL
            .iter()
            .position(|s| *s == now.vox_sensitivity)
            .unwrap_or(1),
    );
    let hangs: Vec<String> = hermod_core::audio_settings::VOX_HANGS
        .iter()
        .map(|ms| hermod_core::audio_settings::vox_hang_words(*ms))
        .collect();
    let hangs: Vec<&str> = hangs.iter().map(String::as_str).collect();
    let vox_hang = paged.choice(
        input,
        "Stop &talking after silence of",
        &hangs,
        hermod_core::audio_settings::VOX_HANGS
            .iter()
            .position(|ms| *ms == now.vox_hang_ms)
            .unwrap_or(1),
    );
    let noise = paged.choice(
        input,
        "&Noise suppression: removes background noise from your microphone",
        &NoiseSuppression::ALL.map(NoiseSuppression::describe),
        NoiseSuppression::ALL
            .iter()
            .position(|n| *n == now.noise_suppression)
            .unwrap_or(0),
    );
    let echo = paged.check(
        input,
        "&Echo cancellation: stops your speakers being heard through your microphone",
        now.echo_cancellation,
    );
    let auto_gain = paged.check(
        input,
        "Automatic &gain: evens out how loud your voice is sent",
        now.auto_gain,
    );
    let quality = paged.choice(
        input,
        "Preferred voice &quality",
        &QualityChoice::ALL.map(QualityChoice::describe),
        QualityChoice::ALL
            .iter()
            .position(|q| *q == now.quality)
            .unwrap_or(0),
    );
    let packets = paged.choice(
        input,
        "Preferred voice &packets",
        &PacketsChoice::ALL.map(PacketsChoice::describe),
        PacketsChoice::ALL
            .iter()
            .position(|l| *l == now.packet_ms)
            .unwrap_or(0),
    );

    let (panel, sizer) = paged.page(input);
    let words = crate::labelled(
        panel,
        sizer,
        "Voice in this conversation",
        |p| {
            TextCtrl::builder(p)
                .with_style(TextCtrlStyle::ReadOnly | TextCtrlStyle::MultiLine)
                .with_size(p.from_dip(Size::new(PAGE_WIDTH, 86)))
                .build()
        },
        0,
    );
    crate::editing::ordinary(words);
    let preview = VoicePreview {
        quality,
        packets,
        words,
        saved: (now.quality, now.packet_ms),
    };
    preview.show(app.borrow().voice_input);
    app.borrow_mut().voice_preview = Some(preview);
    for choice in [quality, packets] {
        let app = app.clone();
        choice.on_selection_changed(move |_| {
            let mut app = app.borrow_mut();
            let text = preview.show(app.voice_input);
            app.say(&text);
        });
    }

    audio.track(microphone, |s, v| s.microphone = v);
    audio.track(
        move || {
            mic_volume
                .get_selection()
                .and_then(|n| mic_volumes.get(n as usize).copied())
                .unwrap_or(now.mic_volume)
        },
        |s, v| s.mic_volume = v,
    );
    audio.track(
        move || {
            when_too_slow
                .get_selection()
                .and_then(|n| WhenTooSlow::ALL.get(n as usize).copied())
                .unwrap_or(now.when_too_slow)
        },
        |s, v| s.when_too_slow = v,
    );
    audio.track(move || vox.get_value(), |s, v| s.vox = v);
    audio.track(
        move || {
            vox_sensitivity
                .get_selection()
                .and_then(|n| VoxSensitivity::ALL.get(n as usize).copied())
                .unwrap_or(now.vox_sensitivity)
        },
        |s, v| s.vox_sensitivity = v,
    );
    audio.track(
        move || {
            vox_hang
                .get_selection()
                .and_then(|n| {
                    hermod_core::audio_settings::VOX_HANGS
                        .get(n as usize)
                        .copied()
                })
                .unwrap_or(now.vox_hang_ms)
        },
        |s, v| s.vox_hang_ms = v,
    );
    audio.track(
        move || {
            noise
                .get_selection()
                .and_then(|n| NoiseSuppression::ALL.get(n as usize).copied())
                .unwrap_or(now.noise_suppression)
        },
        |s, v| s.noise_suppression = v,
    );
    audio.track(move || echo.get_value(), |s, v| s.echo_cancellation = v);
    audio.track(move || auto_gain.get_value(), |s, v| s.auto_gain = v);
    audio.track(move || preview.quality(), |s, v| s.quality = v);
    audio.track(move || preview.packets(), |s, v| s.packet_ms = v);

    Box::new(|| true)
}

fn output_page(paged: &Paged, output: usize, app: &Shared, audio: &AudioEdits) -> Apply {
    let now = hermod_core::audio_settings::get();
    let speakers = device(
        paged,
        output,
        "S&peakers",
        now.speakers,
        hermod_core::audio::output_devices,
    );
    let (output_volume, output_volumes) = volume_choice(
        paged,
        output,
        "V&olume of everything Hermod plays",
        now.output_volume,
        hermod_core::audio_settings::MAX_OUTPUT_VOLUME,
    );
    let deafen = paged.check(output, "&Deafen: hear no one (Ctrl+Shift+D)", now.deafened);
    let duplex = paged.choice(
        output,
        "Hear others while talking (d&uplex)",
        &Duplex::ALL.map(Duplex::describe),
        Duplex::ALL
            .iter()
            .position(|d| *d == now.duplex)
            .unwrap_or(0),
    );
    let while_talking = paged.choice(
        output,
        "Other conversations &while you talk",
        &WhileTalking::ALL.map(WhileTalking::describe),
        WhileTalking::ALL
            .iter()
            .position(|w| *w == now.while_talking)
            .unwrap_or(0),
    );
    let hear_yourself = paged.check(
        output,
        "&Hear yourself when you talk from another device of your account",
        now.hear_yourself,
    );
    let speeds: Vec<String> = hermod_core::audio_settings::REPLAY_SPEEDS
        .iter()
        .map(|s| hermod_core::audio_settings::replay_speed_words(*s))
        .collect();
    let speeds: Vec<&str> = speeds.iter().map(String::as_str).collect();
    let replay_speed = paged.choice(
        output,
        "&Speed of missed voice messages",
        &speeds,
        hermod_core::audio_settings::REPLAY_SPEEDS
            .iter()
            .position(|s| *s == now.replay_speed)
            .unwrap_or(0),
    );
    paged.text(
        output,
        "These apply to every Hermod app on this computer. A device that is not connected is remembered, and used again when it is back; the default plays meanwhile. Each conversation's own volume and voice mute are in Conversations, Conversation settings.",
    );
    // A door to the account's own, on every device.
    paged.command(
        2,
        "Play &missed voice messages, for your account...",
        app,
        crate::ID_ACCOUNT_LISTENING,
    );
    // This computer's, not the account's.
    let ahead = paged.check(
        2,
        "Download missed voice messages ahead, as Hermod &catches up",
        app.borrow().voice_ahead,
    );
    paged.text(
        2,
        "On this computer. Missed voice messages play at once, and your server does not learn which ones you play. Off: each is downloaded when you play it.",
    );

    audio.track(speakers, |s, v| s.speakers = v);
    audio.track(
        move || {
            output_volume
                .get_selection()
                .and_then(|n| output_volumes.get(n as usize).copied())
                .unwrap_or(now.output_volume)
        },
        |s, v| s.output_volume = v,
    );
    audio.track(move || deafen.get_value(), |s, v| s.deafened = v);
    audio.track(
        move || {
            duplex
                .get_selection()
                .and_then(|n| Duplex::ALL.get(n as usize).copied())
                .unwrap_or(now.duplex)
        },
        |s, v| s.duplex = v,
    );
    audio.track(
        move || {
            while_talking
                .get_selection()
                .and_then(|n| WhileTalking::ALL.get(n as usize).copied())
                .unwrap_or(now.while_talking)
        },
        |s, v| s.while_talking = v,
    );
    audio.track(
        move || hear_yourself.get_value(),
        |s, v| s.hear_yourself = v,
    );
    audio.track(
        move || {
            replay_speed
                .get_selection()
                .and_then(|n| {
                    hermod_core::audio_settings::REPLAY_SPEEDS
                        .get(n as usize)
                        .copied()
                })
                .unwrap_or(now.replay_speed)
        },
        |s, v| s.replay_speed = v,
    );

    let ahead = changes(move || ahead.get_value());
    let app = app.clone();
    Box::new(move || {
        if let Some(on) = ahead() {
            app.borrow_mut().set_voice_ahead(on);
        }
        true
    })
}

type ReadEdit = Box<dyn Fn(&mut AudioSettings)>;

/// The engine switches both devices together. Combine edits from the
/// pages visited into one update based on the current settings.
#[derive(Default)]
struct AudioEdits(RefCell<Vec<ReadEdit>>);

impl AudioEdits {
    fn track<T: PartialEq + Clone + 'static>(
        &self,
        read: impl Fn() -> T + 'static,
        put: fn(&mut AudioSettings, T),
    ) {
        let changed = changes(read);
        self.0.borrow_mut().push(Box::new(move |draft| {
            if let Some(value) = changed() {
                put(draft, value);
            }
        }));
    }

    fn collect(&self, mut next: AudioSettings) -> AudioSettings {
        for edit in self.0.borrow().iter() {
            edit(&mut next);
        }
        next
    }

    fn apply(&self, app: &Shared) -> bool {
        if self.0.borrow().is_empty() {
            return true;
        }
        let now = hermod_core::audio_settings::get();
        let mut next = self.collect(now.clone());
        let online = app.borrow().logged_in();
        if online {
            let a = app.borrow();
            if next.vox != now.vox {
                a.send(Command::SetVox(next.vox));
                next.vox = now.vox;
            }
            if next.deafened != now.deafened {
                a.send(Command::SetDeafened(next.deafened));
                next.deafened = now.deafened;
            }
            if next.microphone != now.microphone || next.speakers != now.speakers {
                a.send(Command::UseDevices {
                    microphone: std::mem::replace(&mut next.microphone, now.microphone.clone()),
                    speakers: std::mem::replace(&mut next.speakers, now.speakers.clone()),
                });
            }
        }
        if next != now {
            if let Err(e) = hermod_core::audio_settings::update(|s| {
                // Preserve other settings changed while this window was open.
                macro_rules! update {
                    ($($field:ident),*) => {$(if next.$field != now.$field { s.$field = next.$field.clone(); })*};
                }
                update!(
                    microphone,
                    speakers,
                    deafened,
                    vox,
                    noise_suppression,
                    echo_cancellation,
                    auto_gain,
                    while_talking,
                    duplex,
                    hear_yourself,
                    quality,
                    packet_ms,
                    replay_speed,
                    vox_sensitivity,
                    when_too_slow,
                    vox_hang_ms,
                    mic_volume,
                    output_volume
                );
            }) {
                app.borrow_mut()
                    .say(&format!("Could not save the audio settings: {e:#}."));
                return false;
            }
            if !online && (next.deafened != now.deafened || next.vox != now.vox) {
                let mut a = app.borrow_mut();
                a.deafened = next.deafened;
                a.refresh_menus();
                a.show_state();
            }
        }
        true
    }
}

/// Turns hands-free on or off: through the engine when logged in, which
/// says so; otherwise kept for when you are.
pub(crate) fn set_vox(app: &Shared, on: bool) {
    let online = app.borrow().logged_in();
    if online {
        app.borrow().send(Command::SetVox(on));
    } else {
        let _ = hermod_core::audio_settings::update(|s| s.vox = on);
        app.borrow_mut().refresh_menus();
    }
}

/// Settings, Sounds: the pack in use, and each sound, to play, turn on or
/// off, or give a file of your own. The preview owns the unsaved choices.
fn sounds_page(paged: &Paged, i: usize, app: &Shared) -> Apply {
    let draft = Rc::new(RefCell::new(sounds::Draft::default()));
    let index = {
        let draft = draft.clone();
        move |packs: &[String]| {
            draft
                .borrow()
                .selected()
                .and_then(|n| packs.iter().position(|p| p == n))
                .map_or(0, |n| n as u32 + 1)
        }
    };
    let (panel, sizer) = paged.page(i);
    let (panel, sizer) = (*panel, sizer);
    let frame = app.borrow().w.frame;
    let gap = panel.from_dip_int(GAP);
    let packs_now: Vec<_> = sounds::current().into_iter().collect();
    let pack_names = |packs: &[String]| {
        let mut names = vec!["Built-in sounds".to_string()];
        names.extend(packs.iter().cloned());
        names
    };
    // The style of the built-in sounds, each with what it sounds like.
    let style_names: Vec<String> = SoundStyle::ALL
        .iter()
        .map(|s| format!("{}: {}", s.label(), s.describe()))
        .collect();
    let style_names: Vec<&str> = style_names.iter().map(String::as_str).collect();
    let style_now = sound_styles::current();
    let style = paged.choice(
        i,
        "Built-in sound s&tyle",
        &style_names,
        SoundStyle::ALL
            .iter()
            .position(|s| *s == style_now)
            .unwrap_or(0),
    );
    let names = pack_names(&packs_now);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let pack = paged.choice(i, "Sound &pack", &names, index(&packs_now) as usize);
    let loading = paged.text(i, "Looking for sound packs...");
    // Steps of 10%, and the volume set now if it is between them.
    let volume_now = hermod_core::audio_settings::get().sounds_volume;
    let mut volumes: Vec<u16> = (0..=hermod_core::audio_settings::MAX_SOUNDS_VOLUME)
        .step_by(10)
        .collect();
    if !volumes.contains(&volume_now) {
        volumes.push(volume_now);
        volumes.sort_unstable();
    }
    let volume_names: Vec<String> = volumes
        .iter()
        .map(|v| {
            if *v == hermod_core::audio_settings::DEFAULT_SOUNDS_VOLUME {
                format!("{v}% (the default)")
            } else {
                format!("{v}%")
            }
        })
        .collect();
    let volume_names: Vec<&str> = volume_names.iter().map(String::as_str).collect();
    let volume = paged.choice(
        i,
        "Sound vol&ume (not voices)",
        &volume_names,
        volumes.iter().position(|v| *v == volume_now).unwrap_or(0),
    );
    let list = crate::labelled(
        &panel,
        sizer,
        "&Sounds (checked ones play)",
        |p| {
            CheckListBox::builder(p)
                .with_size(p.from_dip(Size::new(PAGE_WIDTH, 220)))
                .build()
        },
        1,
    );
    let packs = std::rc::Rc::new(std::cell::RefCell::new(packs_now));
    let loaded = packs.clone();
    let selected_pack = index.clone();
    // A selection loads a pack through this page's worker slot. Keep
    // the opening enumeration alive until all choices are available.
    pack.enable(false);
    paged.queries.fetch(i, sounds::packs, move |mut names| {
        let count = names.len();
        // The user may have created a pack during the scan.
        for name in loaded.borrow().iter() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        pack.clear();
        for name in pack_names(&names) {
            pack.append(&name);
        }
        pack.set_selection(selected_pack(&names));
        *loaded.borrow_mut() = names;
        pack.enable(true);
        loading.set_label(&format!("Sound packs found: {count}."));
        count
    });
    let refresh = {
        let draft = draft.clone();
        Rc::new(move || {
            let at = list.get_selection();
            list.clear();
            for (n, row) in draft.borrow().rows().iter().enumerate() {
                list.append(&format!(
                    "{} ({})",
                    row.tone.describe(),
                    if row.own {
                        "the pack's own"
                    } else {
                        "built in"
                    }
                ));
                list.check(n as u32, row.on);
            }
            if let Some(at) = at {
                list.set_selection(at, true);
            } else if list.get_count() > 0 {
                list.set_selection(0, true);
            }
        })
    };
    refresh();
    let selected = move || {
        list.get_selection()
            .and_then(|n| Tone::ALL.get(n as usize).copied())
    };
    let say = {
        let app = app.clone();
        move |text: String| app.borrow_mut().say(&text)
    };

    let preview = {
        let draft = draft.clone();
        move |tone| draft.borrow().preview(vec![tone])
    };
    {
        let draft = draft.clone();
        style.on_selection_changed(move |_| {
            if let Some(chosen) = style
                .get_selection()
                .and_then(|n| SoundStyle::ALL.get(n as usize).copied())
            {
                draft.borrow_mut().style = chosen;
                draft.borrow().preview(vec![Tone::Granted]);
            }
        });
    }
    let busy = Rc::new(Cell::new(false));
    {
        let (draft, say, refresh, packs, index) = (
            draft.clone(),
            say.clone(),
            refresh.clone(),
            packs.clone(),
            index.clone(),
        );
        let queries = paged.queries.clone();
        let busy = busy.clone();
        pack.on_selection_changed(move |_| {
            if busy.replace(true) {
                return;
            }
            let name = pack
                .get_selection()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| packs.borrow().get(n as usize).cloned());
            let mut edit = std::mem::take(&mut *draft.borrow_mut());
            loading.set_label("Loading sound pack...");
            panel.enable(false);
            let (draft, refresh, packs, index, busy, say) = (
                draft.clone(),
                refresh.clone(),
                packs.clone(),
                index.clone(),
                busy.clone(),
                say.clone(),
            );
            queries.fetch(
                i,
                move || {
                    let result = edit.select(name);
                    (edit, result)
                },
                move |(edit, result)| {
                    let count = edit.rows().len();
                    *draft.borrow_mut() = edit;
                    busy.set(false);
                    panel.enable(true);
                    pack.set_selection(index(&packs.borrow()));
                    refresh();
                    let text = match result {
                        Ok(warnings) if warnings.is_empty() => {
                            "Sound pack ready for preview.".to_string()
                        }
                        Ok(warnings) => warnings.join("\n"),
                        Err(e) => format!("Could not load that pack: {e:#}."),
                    };
                    loading.set_label(&text);
                    say(text);
                    count
                },
            );
        });
    }
    let levels = volumes.clone();
    {
        let draft = draft.clone();
        volume.on_selection_changed(move |_| {
            if let Some(v) = volume
                .get_selection()
                .and_then(|n| volumes.get(n as usize).copied())
            {
                draft.borrow_mut().volume = v;
                draft.borrow().preview(vec![Tone::Granted]);
            }
        });
    }
    {
        let draft = draft.clone();
        list.on_toggled(move |e| {
            if let Some(n) = e.get_selection()
                && let Some(tone) = Tone::ALL.get(n as usize).copied()
            {
                draft.borrow_mut().set_on(tone, list.is_checked(n));
            }
        });
    }
    let double = preview.clone();
    list.on_double_clicked(move |_| {
        if let Some(tone) = selected() {
            double(tone);
        }
    });
    let enter = preview.clone();
    // Enter on the list plays the selected sound, as Play does, instead
    // of pressing the dialog's OK. The dialog sees keys before the list.
    paged.dialog.on_char_hook(move |event| {
        if let WindowEventData::Keyboard(key) = &event
            && matches!(key.get_key_code(), Some(WXK_RETURN | WXK_NUMPAD_ENTER))
            && !key.control_down()
            && !key.alt_down()
            && !key.shift_down()
            && list.has_focus()
            && let Some(tone) = selected()
        {
            enter(tone);
            return;
        }
        event.skip(true);
    });

    let row = BoxSizer::builder(Orientation::Horizontal).build();
    let button = |label: &str| {
        let b = Button::builder(&panel).with_label(label).build();
        row.add(&b, 0, SizerFlag::All, gap / 2);
        b
    };
    let play = button("P&lay");
    let change = button("&Change...");
    let built_in = button("Use &built-in");
    let play_all = button("Play &all");
    sizer.add_sizer(&row, 0, SizerFlag::All, gap / 2);
    let row2 = BoxSizer::builder(Orientation::Horizontal).build();
    let new_pack = Button::builder(&panel).with_label("&New pack...").build();
    let folder = Button::builder(&panel)
        .with_label("Open the packs &folder")
        .build();
    row2.add(&new_pack, 0, SizerFlag::All, gap / 2);
    row2.add(&folder, 0, SizerFlag::All, gap / 2);
    sizer.add_sizer(&row2, 0, SizerFlag::All, gap / 2);
    paged.text(
        i,
        "Apply or OK saves changes, including new files. Cancel discards previews. Space turns a sound on or off. Enter or Play plays it, even when off. Change gives it a WAV, OGG, FLAC or MP3 file of yours, up to three seconds; it goes into the pack in use, so the built-in sounds need a pack of your own first, which Change offers to create.",
    );

    let play_one = preview.clone();
    play.on_click(move |_| {
        if let Some(tone) = selected() {
            play_one(tone);
        }
    });
    let all = draft.clone();
    play_all.on_click(move |_| all.borrow().preview(Tone::ALL.to_vec()));

    let make_pack = {
        let draft = draft.clone();
        let (say, refresh, packs, index) =
            (say.clone(), refresh.clone(), packs.clone(), index.clone());
        move |why: &str| -> Option<String> {
            let name = crate::ask_with(&frame, why, "New sound pack", "My sounds")
                .filter(|n| !n.trim().is_empty())?;
            let name = name.trim().to_string();
            if let Err(e) = draft.borrow_mut().create(name.clone()) {
                say(format!("Could not start a new sound pack: {e:#}."));
                return None;
            }
            if !packs.borrow().contains(&name) {
                packs.borrow_mut().push(name.clone());
                pack.append(&name);
            }
            pack.set_selection(index(&packs.borrow()));
            refresh();
            Some(name)
        }
    };
    {
        let (say, make_pack) = (say.clone(), make_pack.clone());
        new_pack.on_click(move |_| {
            if let Some(name) = make_pack(
                "A name for the new sound pack. It starts as a copy of the built-in sounds, for you to change one by one.",
            ) {
                say(format!("{name} will be created when you apply changes."));
            }
        });
    }
    {
        let (say, refresh) = (say.clone(), refresh.clone());
        let draft = draft.clone();
        change.on_click(move |_| {
            let Some(tone) = selected() else {
                return;
            };
            let built_in=draft.borrow().selected().is_none(); if built_in
                && make_pack(
                    "The built-in sounds cannot change, so your sound goes into a pack of your own: a copy of the built-in sounds. A name for it:",
                )
                .is_none()
            {
                return;
            }
            let dialog = FileDialog::builder(&panel)
                .with_message(&format!("A sound for: {}", tone.describe()))
                .with_wildcard(
                    "Sound files (*.wav, *.ogg, *.flac, *.mp3)|*.wav;*.ogg;*.flac;*.mp3|All files|*.*",
                )
                .with_style(FileDialogStyle::Open | FileDialogStyle::FileMustExist)
                .build();
            if dialog.show_modal() != ID_OK {
                return;
            }
            let Some(path) = dialog.get_path() else {
                return;
            };
            let result = draft.borrow_mut().change(tone, Some(path.into()));
            match result {
                Ok(()) => {
                    refresh();
                    preview(tone);
                    say(format!("{} will play your sound.", tone.describe()));
                }
                Err(e) => say(format!("Could not use it: {e:#}.")),
            }
        });
    }
    {
        let (say, refresh, draft) = (say.clone(), refresh.clone(), draft.clone());
        built_in.on_click(move |_| {
            let Some(tone) = selected() else {
                return;
            };
            let result = draft.borrow_mut().change(tone, None);
            match result {
                Ok(()) => {
                    refresh();
                    say(format!("{}: built in again.", tone.describe()));
                }
                Err(e) => say(format!("Could not change it: {e:#}.")),
            }
        });
    }
    let folder_say = say.clone();
    folder.on_click(move |_| {
        if let Some(dir) = sounds::sounds_dir() {
            let _ = hermod_core::links::create_private_dir(&dir);
            if !wxdragon::utils::launch_default_application(&dir.to_string_lossy()) {
                folder_say(format!("Sound packs are in {}.", dir.display()));
            }
        }
    });
    Box::new(move || {
        if busy.get() {
            say("The sound pack is still loading. Wait for the preview or cancel.".into());
            return false;
        }
        let result = draft.borrow_mut().apply();
        if let Err(error) = result {
            let current = sounds::Draft::default();
            style.set_selection(
                SoundStyle::ALL
                    .iter()
                    .position(|s| *s == current.style)
                    .unwrap_or_default() as u32,
            );
            volume.set_selection(
                levels
                    .iter()
                    .position(|v| *v == current.volume)
                    .unwrap_or_default() as u32,
            );
            *draft.borrow_mut() = current;
            pack.set_selection(index(&packs.borrow()));
            refresh();
            let message =
                format!("Could not save all sound changes. Showing the sounds in use. {error:#}");
            loading.set_label(&message);
            say(message);
            return false;
        }
        true
    })
}

/// A group of controls with a name, which screen readers say on
/// entering it: a box on `parent`, its controls made on the box.
fn group(parent: &impl WxWidget, sizer: &BoxSizer, label: &str) -> (StaticBox, StaticBoxSizer) {
    let gap = parent.from_dip_int(GAP);
    let boxed = StaticBoxSizerBuilder::new_with_label(Orientation::Vertical, parent, label).build();
    sizer.add_sizer(&boxed, 0, SizerFlag::Expand | SizerFlag::All, gap / 2);
    let parent_box = boxed
        .get_static_box()
        .expect("a static box sizer made with a label has its box");
    (parent_box, boxed)
}

/// A label and a choice in a group, the label first for screen readers.
fn grouped_choice(
    parent: &StaticBox,
    sizer: &StaticBoxSizer,
    label: &str,
    choices: Vec<String>,
    at: usize,
) -> Choice {
    let gap = parent.from_dip_int(GAP);
    let text = StaticText::builder(parent).with_label(label).build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let choice = Choice::builder(parent)
        .with_choices(choices)
        .with_selection(Some(at as u32))
        .build();
    sizer.add(&choice, 0, SizerFlag::Expand | SizerFlag::All, gap);
    choice
}

/// A check box in a group.
fn grouped_check(parent: &StaticBox, sizer: &StaticBoxSizer, label: &str, on: bool) -> CheckBox {
    let check = CheckBox::builder(parent).with_label(label).build();
    check.set_value(on);
    sizer.add(&check, 0, SizerFlag::All, parent.from_dip_int(GAP));
    check
}

/// A line of text in a group.
fn grouped_text(parent: &StaticBox, sizer: &StaticBoxSizer, label: &str) {
    let text = StaticText::builder(parent).with_label(label).build();
    text.wrap(parent.from_dip_int(PAGE_WIDTH));
    sizer.add(
        &text,
        0,
        SizerFlag::Expand | SizerFlag::All,
        parent.from_dip_int(GAP),
    );
}

/// Conversations, Conversation settings: everything of the selected
/// conversation's own, in groups. Where this device can have its own,
/// it is under the account's: Your account, then On this device.
pub(crate) fn conversation_dialog(app: &Shared) {
    let (frame, item) = {
        let a = app.borrow();
        (a.w.frame, a.selected().cloned())
    };
    let Some(item) = item else {
        app.borrow_mut().say("Select a conversation first.");
        return;
    };
    let target = item.target();
    let name = engine::target_name(&target).to_string();
    let title = match &item {
        Item::Channel(_) => format!("Channel settings: {name}, For you"),
        Item::Contact(_) => format!("{name}: conversation settings"),
    };
    let dialog = Dialog::builder(&frame, &title)
        .with_style(DialogStyle::DefaultDialogStyle | DialogStyle::ResizeBorder)
        .build();
    let gap = dialog.from_dip_int(GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();

    let (pin, save) = personal_controls(app, &dialog, &sizer, item);
    let row = BoxSizer::builder(Orientation::Horizontal).build();
    let ok = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label("OK")
        .build();
    let cancel = Button::builder(&dialog)
        .with_id(ID_CANCEL)
        .with_label("Cancel")
        .build();
    row.add(&ok, 0, SizerFlag::All, gap / 2);
    row.add(&cancel, 0, SizerFlag::All, gap / 2);
    sizer.add_sizer(&row, 0, SizerFlag::AlignRight | SizerFlag::All, gap / 2);
    ok.set_default();
    dialog.set_sizer_and_fit(sizer, true);
    dialog.centre();
    pin.set_focus();
    if dialog.show_modal() == ID_OK {
        save();
    }
    dialog.destroy();
}

/// The same switches in a conversation window or the channel's For you tab.
pub(crate) fn personal_controls<T: WxWidget>(
    app: &Shared,
    dialog: &T,
    sizer: &BoxSizer,
    item: Item,
) -> (CheckBox, impl FnOnce() + use<T>) {
    let global = app.borrow().read_messages;
    let gap = dialog.from_dip_int(GAP);
    let (muted, voice_muted, read_aloud, volume, local_volume, pinned, local_pinned) = match &item {
        Item::Channel(c) => (
            c.muted,
            c.voice_muted,
            c.read_aloud,
            c.volume.unwrap_or(100),
            c.local_volume,
            c.pinned,
            c.local_pinned,
        ),
        Item::Contact(c) => (
            c.muted,
            c.voice_muted,
            c.read_aloud,
            c.volume.unwrap_or(100),
            c.local_volume,
            c.pinned,
            c.local_pinned,
        ),
    };
    // A contact is a person: "their", not "its".
    let (its, voices) = match &item {
        Item::Channel(_) => (
            "its",
            "Everyone in it, as well as each contact's own volume",
        ),
        Item::Contact(_) => ("their", "Their voice, here and in channels"),
    };
    let target = item.target();
    // On the list: the account's pin, and this device's.
    let (list_box, list) = group(dialog, sizer, "On the list");
    let pin = grouped_check(&list_box, &list, "&Pinned to the top, your account", pinned);
    let pin_here = grouped_choice(
        &list_box,
        &list,
        "Pi&nned to the top, on this device",
        vec![
            format!(
                "Same as your account ({})",
                if pinned { "pinned" } else { "not pinned" }
            ),
            "Pinned on this device".into(),
            "Not pinned on this device".into(),
        ],
        match local_pinned {
            None => 0,
            Some(true) => 1,
            Some(false) => 2,
        },
    );

    // Notifications.
    let (notify_box, notify) = group(dialog, sizer, "Notifications");
    let mute = grouped_check(
        &notify_box,
        &notify,
        &format!("&Mute notifications: {its} messages and nudges make no sound and are not spoken"),
        muted,
    );
    let read = grouped_choice(
        &notify_box,
        &notify,
        &format!("&Read {its} messages aloud"),
        vec![
            format!(
                "Use the default (now {})",
                if global {
                    "read aloud"
                } else {
                    "not read aloud"
                }
            ),
            "Always read aloud".into(),
            "Never read aloud".into(),
        ],
        match read_aloud {
            None => 0,
            Some(true) => 1,
            Some(false) => 2,
        },
    );

    // Voice: mute, and the volume of the account and of this device.
    let (voice_box, voice_group) = group(dialog, sizer, "Voice");
    let voice = grouped_check(
        &voice_box,
        &voice_group,
        match &item {
            Item::Contact(_) => "Mute v&oice: heard nowhere, channels included",
            Item::Channel(_) => "Mute v&oice: nobody in it is heard",
        },
        voice_muted,
    );
    grouped_text(
        &voice_box,
        &voice_group,
        &format!("Volume: {voices}, in percent; 100 is unchanged."),
    );
    let volume_label = StaticText::builder(&voice_box)
        .with_label("&Volume, your account")
        .build();
    voice_group.add(
        &volume_label,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let volume_slider = Slider::builder(&voice_box)
        .with_min_value(0)
        .with_max_value(i32::from(hermod_proto::MAX_VOLUME))
        .with_value(i32::from(volume))
        .build();
    voice_group.add(&volume_slider, 0, SizerFlag::Expand | SizerFlag::All, gap);
    let own_volume = grouped_choice(
        &voice_box,
        &voice_group,
        "Volume on this &device",
        vec![
            "Same as your account".into(),
            "Its own volume on this device".into(),
        ],
        usize::from(local_volume.is_some()),
    );
    let here_label = StaticText::builder(&voice_box)
        .with_label("Volume on this device, in perc&ent")
        .build();
    voice_group.add(
        &here_label,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let here_slider = Slider::builder(&voice_box)
        .with_min_value(0)
        .with_max_value(i32::from(hermod_proto::MAX_VOLUME))
        .with_value(i32::from(local_volume.unwrap_or(volume)))
        .build();
    voice_group.add(&here_slider, 0, SizerFlag::Expand | SizerFlag::All, gap);
    here_slider.enable(local_volume.is_some());
    {
        own_volume.on_selection_changed(move |_| {
            here_slider.enable(own_volume.get_selection() == Some(1));
        });
    }

    // History: Keep on the server for, a contact's own, or a channel's,
    // which its Admins set and everyone sees.
    let (history_box, history) = group(dialog, sizer, "History");
    let (keep_now, keep_most) = {
        let a = app.borrow();
        let now = a.retention.get(&target).copied().unwrap_or(Retention::ANY);
        (now, a.keep.1)
    };
    let may_keep = match &item {
        Item::Contact(_) => true,
        Item::Channel(c) => c.level >= Some(hermod_proto::moderation::Level::Admin),
    };
    let keep = if may_keep {
        let (labels, values, at) = keep_offer(keep_now, keep_most);
        let choice = grouped_choice(
            &history_box,
            &history,
            "&Keep on the server for",
            labels,
            at,
        );
        Some((choice, values))
    } else {
        // Read only: a read-only box, which the tab order reaches.
        let label = StaticText::builder(&history_box)
            .with_label("&Keep on the server for, set by the channel's Admins")
            .build();
        history.add(
            &label,
            0,
            SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
            gap,
        );
        let shown = TextCtrl::builder(&history_box)
            .with_style(crate::account::copyable_style())
            .build();
        shown.set_value(&engine::keep_label(&keep_now));
        history.add(&shown, 0, SizerFlag::Expand | SizerFlag::All, gap);
        None
    };
    grouped_text(&history_box, &history, engine::CONVERSATION_KEEP_HELP);
    let clear = Button::builder(&history_box)
        .with_label("C&lear this conversation's history on this device...")
        .build();
    history.add(&clear, 0, SizerFlag::All, gap);
    {
        let app = app.clone();
        clear.on_click(move |_| action(&app, crate::ID_CLEAR_HISTORY));
    }

    let app = app.clone();
    (pin, move || {
        let a = app.borrow();
        if pin.get_value() != pinned {
            a.send(Command::SetPinned(target.clone(), pin.get_value()));
        }
        let pin_wanted = match pin_here.get_selection() {
            Some(1) => Some(true),
            Some(2) => Some(false),
            _ => None,
        };
        if pin_wanted != local_pinned {
            a.send(Command::SetLocalPinned(target.clone(), pin_wanted));
        }
        if mute.get_value() != muted {
            a.send(Command::SetMuted(target.clone(), mute.get_value()));
        }
        if voice.get_value() != voice_muted {
            a.send(Command::SetVoiceMuted(target.clone(), voice.get_value()));
        }
        let wanted = match read.get_selection() {
            Some(1) => Some(true),
            Some(2) => Some(false),
            _ => None,
        };
        if wanted != read_aloud {
            a.send(Command::SetReadAloud(target.clone(), wanted));
        }
        if let Some(wanted) = keep
            .as_ref()
            .and_then(|(c, values)| c.get_selection().and_then(|i| values.get(i as usize)))
            .copied()
            .flatten()
            .filter(|k| *k != keep_now)
        {
            a.send(Command::SetRetention(target.clone(), wanted));
        }
        let percent = |s: &Slider| u16::try_from(s.value().max(0)).unwrap_or(100);
        let account = percent(&volume_slider);
        if account != volume {
            a.send(Command::SetVolume(target.clone(), account));
        }
        let here = (own_volume.get_selection() == Some(1)).then(|| percent(&here_slider));
        if here != local_volume {
            a.send(Command::SetLocalVolume(target, here));
        }
    })
}

/// Who can hear a conversation: a list to read at leisure.
pub(crate) fn audience_dialog(
    app: &Shared,
    conversation: Target,
    hearers: Vec<Hearer>,
    online: u32,
    strangers: Vec<String>,
    (disconnected, elsewhere): (Vec<String>, Vec<String>),
) {
    let frame = app.borrow().w.frame;
    let name = engine::target_name(&conversation).to_string();
    let dialog = Dialog::builder(&frame, &format!("Who can hear {name}")).build();
    let gap = dialog.from_dip_int(GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let summary = format!(
        "{}. Counted from the conversation's encryption on this computer: everyone listed gets the keys to what is said there, online or not.",
        hermod_core::engine::describe_audience(hearers.len() as u32, online)
    );
    let text = StaticText::builder(&dialog).with_label(&summary).build();
    text.wrap(dialog.from_dip_int(PAGE_WIDTH));
    sizer.add(&text, 0, SizerFlag::Expand | SizerFlag::All, gap);
    if !strangers.is_empty() {
        let warn = StaticText::builder(&dialog)
            .with_label(&format!(
                "Besides you and {name}, this conversation has {}. Nothing is sent or played until they are removed.",
                strangers.join(", ")
            ))
            .build();
        warn.wrap(dialog.from_dip_int(PAGE_WIDTH));
        sizer.add(&warn, 0, SizerFlag::Expand | SizerFlag::All, gap);
    }
    // Members who disconnected the channel are not in the list.
    if let Some(line) = hermod_core::commands::disconnected_line(&disconnected) {
        let away = StaticText::builder(&dialog).with_label(&line).build();
        away.wrap(dialog.from_dip_int(PAGE_WIDTH));
        sizer.add(&away, 0, SizerFlag::Expand | SizerFlag::All, gap);
    }
    // Nor are members who listen to another channel now.
    if let Some(line) = hermod_core::commands::elsewhere_line(&elsewhere) {
        let quiet = StaticText::builder(&dialog).with_label(&line).build();
        quiet.wrap(dialog.from_dip_int(PAGE_WIDTH));
        sizer.add(&quiet, 0, SizerFlag::Expand | SizerFlag::All, gap);
    }
    let label = StaticText::builder(&dialog)
        .with_label("&People who can hear")
        .build();
    sizer.add(
        &label,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let mut rows: Vec<String> = hearers
        .iter()
        .map(|h| engine::printable(&h.line()))
        .collect();
    if rows.is_empty() {
        rows.push("Nobody else.".into());
    }
    let list = ListBox::builder(&dialog)
        .with_choices(rows)
        .with_size(dialog.from_dip(Size::new(PAGE_WIDTH, 200)))
        .build();
    list.set_selection(0, true);
    sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, gap);
    let row = BoxSizer::builder(Orientation::Horizontal).build();
    // Safety words with whoever is selected, contact or not.
    let verify = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label("&Verify...")
        .build();
    verify.enable(!hearers.is_empty());
    row.add(&verify, 0, SizerFlag::All, gap / 2);
    let close = Button::builder(&dialog)
        .with_id(ID_CANCEL)
        .with_label("Close")
        .build();
    row.add(&close, 0, SizerFlag::All, gap / 2);
    sizer.add_sizer(&row, 0, SizerFlag::AlignRight | SizerFlag::All, gap / 2);
    dialog.set_sizer_and_fit(sizer, true);
    dialog.centre();
    verify.on_click(move |_| dialog.end_modal(ID_OK));
    list.set_focus();
    let chosen = list.get_selection();
    let answer = dialog.show_modal();
    let chosen = list.get_selection().or(chosen);
    dialog.destroy();
    if answer == ID_OK
        && let Some(h) = chosen.and_then(|i| hearers.get(i as usize))
    {
        app.borrow().send(Command::SafetyWords(h.address.clone()));
    }
}

/// Something to stop for: a message box, read by the screen reader.
pub(crate) fn warning_box(app: &Shared, text: &str) {
    let frame = app.borrow().w.frame;
    app.borrow()
        .w
        .activity
        .append_text(&format!("Warning: {text}\n"));
    MessageDialog::builder(&frame, text, "Hermod: warning")
        .with_style(MessageDialogStyle::OK | MessageDialogStyle::IconWarning)
        .build()
        .show_modal();
}

impl App {
    /// Whether a live message in `conversation` is read out: its own
    /// switch if it has one, else the app's; never when muted.
    pub(crate) fn reads_aloud(&self, conversation: &Target) -> bool {
        let found = self
            .all_items
            .iter()
            .flatten()
            .find(|i| &i.target() == conversation);
        should_speak(found, self.read_messages)
    }
}

fn should_speak(found: Option<&Item>, default: bool) -> bool {
    let (muted, own) = match found {
        Some(Item::Channel(c)) => (c.muted, c.read_aloud),
        Some(Item::Contact(c)) => (c.muted, c.read_aloud),
        None => (false, None),
    };
    !muted && own.unwrap_or(default)
}
