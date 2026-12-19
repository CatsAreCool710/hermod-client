//! Keys and menus as this system names them. On Windows and Linux the
//! text stays as written. On macOS, Control in the app's shortcuts is
//! Command and Alt is Option, as wxWidgets maps them, and the few
//! shortcuts macOS keeps for itself move:
//!
//! - Command+Tab and Command+Shift+Tab switch apps: sections use
//!   Control+Tab and Control+Shift+Tab, as tabs do in Mac apps.
//! - Command+Shift+3 and 4 take screenshots: status uses Command+Option
//!   with 1 to 4.
//! - Command+M minimizes and Command+W closes the window: the message
//!   field is Command+Option+E and Who is online Command+Option+O.
//!
//! Settings and Quit are in the Hermod menu there, and the notification
//! area is the menu bar.

use std::borrow::Cow;

/// Shortcuts that move on macOS, in wxWidgets' terms (where `Ctrl` is
/// Command and `RawCtrl` the Control key) and as they are said. Longer
/// ones first, so `Ctrl+Shift+Tab` is not taken for `Ctrl+Shift+T`.
const MOVED: &[(&str, &str, &str)] = &[
    ("Ctrl+Shift+Tab", "RawCtrl+Shift+Tab", "Control+Shift+Tab"),
    ("Ctrl+Tab", "RawCtrl+Tab", "Control+Tab"),
    ("Ctrl+Shift+1", "Ctrl+Alt+1", "Command+Option+1"),
    ("Ctrl+Shift+2", "Ctrl+Alt+2", "Command+Option+2"),
    ("Ctrl+Shift+3", "Ctrl+Alt+3", "Command+Option+3"),
    ("Ctrl+Shift+4", "Ctrl+Alt+4", "Command+Option+4"),
    ("Ctrl+M", "Ctrl+Alt+E", "Command+Option+E"),
    ("Ctrl+W", "Ctrl+Alt+O", "Command+Option+O"),
];

const MENU: usize = 0;
const SAID: usize = 1;

/// Words for menus and places that are elsewhere on macOS.
const PLACES: &[(&str, &str)] = &[
    ("File, Settings", "Hermod, Settings"),
    ("File, Quit", "Hermod, Quit Hermod"),
    ("Help, About Hermod", "Hermod, About Hermod"),
    ("the Applications key or Shift+F10", "VO+Shift+M"),
    ("the notification area", "the menu bar"),
    ("The notification area", "The menu bar"),
    ("through the screen reader", "through VoiceOver"),
];

/// A menu item's label, its shortcut as this system has it.
pub fn accel(label: &str) -> Cow<'_, str> {
    if cfg!(target_os = "macos") {
        Cow::Owned(mac_accel(label))
    } else {
        Cow::Borrowed(label)
    }
}

/// Text that names keys or menus, as this system has them.
pub fn text(text: &str) -> Cow<'_, str> {
    if cfg!(target_os = "macos")
        && (text.contains("Ctrl") || text.contains("Alt+") || has_place(text))
    {
        Cow::Owned(mac_text(text))
    } else {
        Cow::Borrowed(text)
    }
}

fn has_place(text: &str) -> bool {
    PLACES.iter().any(|(from, _)| text.contains(from))
}

/// Whether `rest`, what follows a key's name, ends the name there: not a
/// letter or digit that would make it another key.
fn ends(rest: &str) -> bool {
    !rest.starts_with(|c: char| c.is_ascii_alphanumeric())
}

/// Replaces each moved shortcut with its form for menus (`MENU`) or
/// for text (`SAID`).
fn moved(text: &str, form: usize) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    'outer: while !rest.is_empty() {
        for entry in MOVED {
            if let Some(after) = rest.strip_prefix(entry.0)
                && ends(after)
            {
                out.push_str([entry.1, entry.2][form]);
                rest = after;
                continue 'outer;
            }
        }
        let c = rest.chars().next().unwrap_or_default();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn mac_accel(label: &str) -> String {
    match label.split_once('\t') {
        Some((name, keys)) => format!("{name}\t{}", moved(keys, MENU)),
        None => label.to_string(),
    }
}

fn mac_text(text: &str) -> String {
    let mut out = moved(text, SAID);
    for (from, to) in PLACES {
        out = out.replace(from, to);
    }
    out.replace("Ctrl+", "Command+").replace("Alt+", "Option+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_macos_keeps_move() {
        assert_eq!(
            mac_accel("&Next section\tCtrl+Tab"),
            "&Next section\tRawCtrl+Tab"
        );
        assert_eq!(
            mac_accel("&Previous section\tCtrl+Shift+Tab"),
            "&Previous section\tRawCtrl+Shift+Tab"
        );
        assert_eq!(mac_accel("&Busy\tCtrl+Shift+3"), "&Busy\tCtrl+Alt+3");
        assert_eq!(
            mac_accel("Write a &message\tCtrl+M"),
            "Write a &message\tCtrl+Alt+E"
        );
        assert_eq!(
            mac_accel("&Who is online\tCtrl+W"),
            "&Who is online\tCtrl+Alt+O"
        );
        // Others stay, as wxWidgets makes Ctrl Command by itself.
        assert_eq!(mac_accel("&Talk\tCtrl+T"), "&Talk\tCtrl+T");
        assert_eq!(mac_accel("&Mute\tCtrl+Shift+M"), "&Mute\tCtrl+Shift+M");
        assert_eq!(mac_accel("&Pin\tCtrl+Shift+T"), "&Pin\tCtrl+Shift+T");
        assert_eq!(
            mac_accel("&Who can hear\tCtrl+Shift+W"),
            "&Who can hear\tCtrl+Shift+W"
        );
    }

    #[test]
    fn text_names_mac_keys_and_menus() {
        assert_eq!(
            mac_text("Ctrl+Tab and Ctrl+Shift+Tab go to the next and the previous section."),
            "Control+Tab and Control+Shift+Tab go to the next and the previous section."
        );
        assert_eq!(
            mac_text("Ctrl+M goes to it. Ctrl+Shift+M sets a status message."),
            "Command+Option+E goes to it. Command+Shift+M sets a status message."
        );
        assert_eq!(
            mac_text("Choose another in File, Settings, Talking."),
            "Choose another in Hermod, Settings, Talking."
        );
        assert_eq!(
            mac_text("Ctrl+W announces who is online. Ctrl+Shift+W lists who can hear."),
            "Command+Option+O announces who is online. Command+Shift+W lists who can hear."
        );
        assert_eq!(mac_text("Ctrl+Shift+12"), "Command+Shift+12");
    }

    #[test]
    fn other_systems_keep_the_text() {
        if !cfg!(target_os = "macos") {
            assert!(matches!(accel("&Next section\tCtrl+Tab"), Cow::Borrowed(_)));
            assert!(matches!(text("Ctrl+M goes to it."), Cow::Borrowed(_)));
        }
    }
}
