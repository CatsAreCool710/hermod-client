//! GTK 3 has no native text undo. Keep one keyboard edit in the focused
//! field. Opt in only ordinary text fields, never credentials or links.
use wxdragon::prelude::*;

/// wxTextEntryDialog contains the same native text control as the main window.
pub fn prompt(dialog: &TextEntryDialog) {
    if cfg!(any(target_os = "linux", test))
        && let Some(field) = dialog
            .find_window_by_name("text")
            .and_then(|w| w.as_widget::<TextCtrl>())
    {
        ordinary(field);
    }
}

#[cfg(not(any(target_os = "linux", test)))]
pub fn ordinary(_: TextCtrl) {}

#[cfg(any(target_os = "linux", test))]
pub use gtk::ordinary;

#[cfg(any(target_os = "linux", test))]
mod gtk {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use zeroize::Zeroizing;

    struct Edit {
        text: Zeroizing<String>,
        selection: (i64, i64),
    }

    #[derive(Default)]
    struct Undo {
        before: Option<Edit>,
        last: Option<Edit>,
    }

    impl Undo {
        fn start(&mut self, value: String, selection: (i64, i64)) {
            let text = Zeroizing::new(value);
            // A pasted link may also be embedded in an ordinary message.
            if hermod_core::links::leaves_command_line(&text) {
                *self = Self::default();
                return;
            }
            self.before = Some(Edit { text, selection });
        }

        fn changed(&mut self) {
            // A programmatic change (including Send) invalidates the last edit.
            self.last = self.before.take();
        }
    }

    pub fn ordinary(field: TextCtrl) {
        if field.is_password_mode() || !field.is_editable() {
            return;
        }
        let history = Rc::new(RefCell::new(Undo::default()));
        let down = history.clone();
        field.on_key_down(move |event| {
            if let WindowEventData::Keyboard(key) = &event
                && field.is_editable()
            {
                let code = key.get_key_code().unwrap_or_default();
                let control = key.control_down() && !key.alt_down();
                if control && !key.shift_down() && code == i32::from(b'Z') {
                    let last = down.borrow_mut().last.take();
                    if let Some(edit) = last {
                        field.set_value(&edit.text);
                        field.set_selection(edit.selection.0, edit.selection.1);
                    }
                    return;
                }
                let edits = matches!(code, WXK_BACK | WXK_DELETE | WXK_NUMPAD_DELETE)
                    || (control && (code == i32::from(b'X') || code == i32::from(b'V')))
                    || (key.shift_down() && code == WXK_INSERT)
                    || (field.is_multiline() && matches!(code, WXK_RETURN | WXK_NUMPAD_ENTER))
                    || (!control && key.get_unicode_key().is_some_and(|ch| ch >= 32));
                if edits {
                    down.borrow_mut()
                        .start(field.get_value(), field.get_selection());
                }
            }
            event.skip(true);
        });
        let changed = history.clone();
        field.on_text_changed(move |event| {
            changed.borrow_mut().changed();
            event.skip(true);
        });
        let up = history.clone();
        field.on_key_up(move |event| {
            up.borrow_mut().before = None;
            event.skip(true);
        });
        field.on_kill_focus(move |event| {
            *history.borrow_mut() = Undo::default();
            event.skip(true);
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn undo_keeps_one_edit_and_its_selection_until_send() {
            let mut undo = Undo::default();
            undo.start("Kim".into(), (0, 3));
            undo.changed();
            undo.start("Sam".into(), (1, 2));
            undo.changed();
            let last = undo.last.as_ref().unwrap();
            assert_eq!(last.text.as_str(), "Sam");
            assert_eq!(last.selection, (1, 2));
            undo.changed();
            assert!(undo.last.is_none());
        }

        #[test]
        fn links_do_not_go_into_undo() {
            let mut undo = Undo::default();
            undo.start("Kim".into(), (0, 0));
            undo.changed();
            undo.start(
                "See hermod://login?address=kim%40example.org&token=sample".into(),
                (0, 0),
            );
            assert!(undo.before.is_none() && undo.last.is_none());
        }
    }
}
