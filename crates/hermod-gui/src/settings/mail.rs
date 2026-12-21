//! The address and code live only in controls owned by this open form.
use super::*;
use crate::account::{button, button_row, field, text};
use hermod_proto::email::{Event, Kind, Request};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Step {
    #[default]
    Address,
    Sending,
    Code,
    Verifying,
}

impl Step {
    fn reply(self, event: &Event) -> Self {
        match (self, event) {
            (_, Event::Changed { .. }) | (Self::Verifying, Event::Status { .. }) => Self::Address,
            (Self::Sending, Event::ChangeCode) | (Self::Verifying, Event::Problem { .. }) => {
                Self::Code
            }
            (Self::Sending, Event::Problem { .. }) => Self::Address,
            _ => self,
        }
    }
}

#[derive(Clone, Copy)]
struct Fields {
    panel: ScrolledWindow,
    status: StaticText,
    address: TextCtrl,
    code: TextCtrl,
    send: Button,
    verify: Button,
    remove: Button,
    feedback: StaticText,
    step: Step,
}

thread_local! {
    static FORM: Cell<Option<Fields>> = const { Cell::new(None) };
    static DELETE: Cell<Option<Button>> = const { Cell::new(None) };
    static PENDING: RefCell<Vec<hermod_proto::email::Pending>> = const { RefCell::new(Vec::new()) };
}

fn set_step(step: Step, clear: bool, message: &str) {
    let Some(mut f) = FORM.get() else { return };
    f.step = step;
    FORM.set(Some(f));
    f.code.change_value("");
    if clear {
        f.address.change_value("");
    }
    f.address.set_editable(step == Step::Address);
    f.send.set_label(if step == Step::Code {
        "Send again"
    } else {
        "Send code"
    });
    f.send.enable(matches!(step, Step::Address | Step::Code));
    f.code.enable(step == Step::Code);
    f.verify.enable(step == Step::Code);
    f.feedback.set_label(message);
    f.feedback.wrap(f.panel.from_dip_int(PAGE_WIDTH));
    f.panel.layout();
}

pub(super) fn security(app: &Shared, panel: ScrolledWindow, sizer: BoxSizer) {
    text(&panel, &sizer, "Email");
    let status = text(&panel, &sizer, "Checking email verification...");
    text(
        &panel,
        &sizer,
        "Hermod does not save your email address. Enter a new one to change it. Your current address stays in effect until you verify the new one.",
    );
    let address = field(&panel, &sizer, "New &email address", TextCtrlStyle::empty());
    let row = button_row(&panel, &sizer);
    let send = button(&panel, &row, "Send code");
    let remove = button(&panel, &row, "Remove email address...");
    remove.enable(false);
    let code = field(&panel, &sizer, "Six-digit code", TextCtrlStyle::Password);
    let feedback = text(&panel, &sizer, "");
    let row = button_row(&panel, &sizer);
    let verify = button(&panel, &row, "Verify");
    let cancel = button(&panel, &row, "Cancel email change");
    let requests = button(&panel, &row, "Pending requests...");
    FORM.set(Some(Fields {
        panel,
        status,
        address,
        code,
        send,
        verify,
        remove,
        feedback,
        step: Step::Address,
    }));
    set_step(Step::Address, true, "");
    {
        let app = app.clone();
        send.on_click(move |_| {
            let email = address.get_value().trim().to_owned();
            if email.is_empty() {
                set_step(Step::Address, false, "Enter a new email address.");
                address.set_focus();
                return;
            }
            set_step(Step::Sending, false, "Requesting a code...");
            app.borrow().send(Command::Email(Request::Change { email }));
        });
    }
    {
        let app = app.clone();
        verify.on_click(move |_| {
            let value = code.get_value().trim().to_owned();
            if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_digit()) {
                set_step(Step::Code, false, "Enter all six digits.");
                code.set_focus();
                return;
            }
            set_step(Step::Verifying, false, "Verifying...");
            app.borrow()
                .send(Command::Email(Request::VerifyChange { code: value }));
        });
    }
    cancel.on_click(move |_| {
        set_step(Step::Address, true, "Email change canceled.");
        address.set_focus();
    });
    {
        let app = app.clone();
        remove.on_click(move |_| {
            if crate::confirm(
                &panel,
                "Remove your verified address and cancel email recovery?",
                "Remove email address",
            ) {
                app.borrow().send(Command::Email(Request::Remove));
            }
        });
    }
    {
        let app = app.clone();
        requests.on_click(move |_| {
            let items = PENDING.with(|p| p.borrow().clone());
            if items.is_empty() {
                feedback.set_label("No pending requests.");
                panel.layout();
            } else {
                crate::account::review_requests(&app, &panel, items);
            }
        });
    }
    app.borrow().send(Command::Email(Request::Status));
}

fn closure_id(items: &[hermod_proto::email::Pending]) -> Option<String> {
    items
        .iter()
        .find(|p| p.kind == Kind::Closure)
        .map(|p| p.id.clone())
}

fn show_pending() {
    if let Some(button) = DELETE.get() {
        button.show(PENDING.with(|p| closure_id(&p.borrow()).is_some()));
        if let Some(parent) = button.get_parent() {
            parent.layout();
        }
    }
}

pub(super) fn deletion(app: &Shared, panel: ScrolledWindow, sizer: BoxSizer) {
    let cancel = button(
        &panel,
        &button_row(&panel, &sizer),
        "Cancel account deletion",
    );
    DELETE.set(Some(cancel));
    show_pending();
    let app = app.clone();
    app.borrow().send(Command::Email(Request::Status));
    cancel.on_click(move |_| {
        if let Some(id) = PENDING.with(|p| closure_id(&p.borrow())) {
            app.borrow().send(Command::Email(Request::Stop {
                kind: Kind::Closure,
                id,
            }));
        }
    });
}

/// Return true when the inline form handled the response.
pub(crate) fn receive(event: &Event) -> bool {
    if FORM.get().is_none() && DELETE.get().is_none() {
        return false;
    }
    match event {
        Event::Status { status } => {
            PENDING.with(|p| p.replace(status.pending.clone()));
            show_pending();
            if let Some(f) = FORM.get() {
                f.status.set_label(&engine::email::describe(event));
                f.status.wrap(f.panel.from_dip_int(PAGE_WIDTH));
                f.remove.enable(status.verified_at.is_some());
                f.panel.layout();
            }
        }
        Event::Notice { pending } => {
            PENDING.with(|p| {
                let mut p = p.borrow_mut();
                p.retain(|old| old.kind != pending.kind);
                p.push(pending.clone());
            });
            show_pending();
            return false;
        }
        _ => {}
    }
    let Some(f) = FORM.get() else {
        return matches!(event, Event::Status { .. });
    };
    let next = f.step.reply(event);
    match event {
        Event::ChangeCode if f.step == Step::Sending => {
            set_step(
                next,
                false,
                "Enter the six-digit code sent to this address.",
            );
            if f.panel.is_shown() {
                f.code.set_focus();
            }
        }
        Event::Changed { verified_at } => {
            let verified = verified_at
                .map(|at| format!("Email verified on {}.", hermod_core::history::when_full(at)))
                .unwrap_or_else(|| "No verified email address.".into());
            f.status.set_label(&verified);
            f.remove.enable(verified_at.is_some());
            set_step(next, true, &engine::email::describe(event));
        }
        Event::Status { .. } if f.step == Step::Verifying => {
            set_step(next, true, "Email verified.")
        }
        Event::Problem { .. } if f.step != next => {
            set_step(next, false, &engine::email::describe(event));
            if f.panel.is_shown() {
                if next == Step::Code {
                    f.code.set_focus();
                } else {
                    f.address.set_focus();
                }
            }
        }
        Event::Status { .. } | Event::ChangeCode => {}
        _ => return false,
    }
    true
}

pub(crate) fn close() {
    if let Some(f) = FORM.take() {
        f.address.change_value("");
        f.code.change_value("");
    }
    DELETE.set(None);
    PENDING.with(|p| p.borrow_mut().clear());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resend_and_verify_stay_in_the_same_form_but_cancel_ignores_late_codes() {
        assert_eq!(Step::Sending.reply(&Event::ChangeCode), Step::Code);
        assert_eq!(
            Step::Code.reply(&Event::Status {
                status: Default::default()
            }),
            Step::Code
        );
        assert_eq!(
            Step::Verifying.reply(&Event::Problem {
                message: String::new()
            }),
            Step::Code
        );
        assert_eq!(
            Step::Verifying.reply(&Event::Changed {
                verified_at: Some(1)
            }),
            Step::Address
        );
        assert_eq!(Step::Address.reply(&Event::ChangeCode), Step::Address);
    }

    #[test]
    fn only_a_pending_closure_offers_cancel() {
        let mut item = hermod_proto::email::Pending {
            kind: Kind::Reset,
            id: "one".to_string(),
            applies_at: None,
        };
        assert!(closure_id(&[]).is_none());
        assert!(closure_id(std::slice::from_ref(&item)).is_none());
        item.kind = Kind::Closure;
        assert_eq!(closure_id(&[item]).as_deref(), Some("one"));
    }
}
