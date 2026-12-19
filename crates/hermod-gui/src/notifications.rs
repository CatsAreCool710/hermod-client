//! Desktop notifications: a message, a reaction to yours, a nudge, a
//! contact request or an invitation, while Hermod's window is not in
//! front. Windows shows them as toasts, Linux through the desktop's
//! notification service, macOS in its Notification Center through Apple's
//! UserNotifications framework (`mac-usernotifications`). They make no
//! sound: Hermod's own sounds play.
//!
//! macOS asks the person once whether Hermod may show them. Hermod asks
//! in context, as Apple recommends: the first time one would be shown,
//! or when the person turns notifications on in Settings, never at
//! launch. If they are not allowed, Hermod says where to allow them.

/// Who the notifications come from, as Windows knows the app.
#[cfg(windows)]
const APP_ID: &str = "Hermod.PushToTalk";

/// Tells Windows the app's name for its notifications, under the user's
/// own settings, so they say Hermod. The uninstaller takes it away.
pub fn register() {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let path = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
        match RegKey::predef(HKEY_CURRENT_USER).create_subkey(path) {
            Ok((key, _)) => {
                if let Err(e) = key.set_value("DisplayName", &"Hermod") {
                    tracing::debug!("could not name the app for notifications: {e}");
                }
            }
            Err(e) => tracing::debug!("could not register the app for notifications: {e}"),
        }
    }
}

/// Shows one, away from the UI thread: the desktop's service may be slow
/// to answer, or missing.
pub fn show(title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    // The desktop's service reads the body as markup: what others wrote
    // must not become a link, or a picture fetched from anywhere.
    #[cfg(target_os = "linux")]
    let body = quick_xml::escape::escape(body.as_str()).into_owned();
    #[cfg(target_os = "macos")]
    std::thread::spawn(move || mac::show(title, body));
    #[cfg(not(target_os = "macos"))]
    std::thread::spawn(move || {
        let mut n = notify_rust::Notification::new();
        n.summary(&title).body(&body).appname("Hermod");
        #[cfg(windows)]
        n.app_id(APP_ID);
        if let Err(e) = n.show() {
            tracing::debug!("a notification could not be shown: {e}");
        }
    });
}

/// The person turned notifications on in Settings: on macOS, asks for
/// permission now if it was never asked, and says how it stands.
pub fn turned_on() {
    #[cfg(target_os = "macos")]
    std::thread::spawn(|| mac::ask(true));
}

/// On macOS, a line for Settings > Notifications on whether macOS lets
/// Hermod show them. Elsewhere, `None`.
pub fn status() -> Option<String> {
    #[cfg(target_os = "macos")]
    return Some(mac::status_line());
    #[cfg(not(target_os = "macos"))]
    None
}

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use mac_usernotifications::{AuthorizationStatus, Notification, blocking};

    /// Where to allow them.
    const WHERE: &str = "System Settings > Notifications > Hermod";

    /// Why they were not shown was said already, this run: once is
    /// enough while messages keep coming.
    static SAID: AtomicBool = AtomicBool::new(false);

    /// Whether Hermod may show notifications now, asking first if macOS
    /// never asked. `Err` says why not, to say to the person.
    fn allowed() -> Result<(), String> {
        let status = blocking::get_notification_settings()
            .map(|s| s.authorization_status)
            .map_err(|e| failed(&e.to_string()))?;
        match status {
            AuthorizationStatus::Authorized
            | AuthorizationStatus::Provisional
            | AuthorizationStatus::Ephemeral => Ok(()),
            AuthorizationStatus::NotDetermined => match blocking::request_auth() {
                Ok(true) => Ok(()),
                // macOS reports a request it could not make, as for an
                // app it does not accept, as a refusal.
                Ok(false) => Err(denied()),
                Err(e) => Err(failed(&e.to_string())),
            },
            AuthorizationStatus::Denied | AuthorizationStatus::Unknown => Err(denied()),
        }
    }

    fn denied() -> String {
        format!("macOS does not let Hermod show notifications. Allow them in {WHERE}.")
    }

    fn failed(why: &str) -> String {
        tracing::warn!("notification permission: {why}");
        format!(
            "macOS would not say whether Hermod may show notifications, so none are shown. Allow them in {WHERE}; if Hermod is not listed there, macOS does not accept notifications from it."
        )
    }

    fn say(text: String) {
        crate::account::soon(move |app| crate::with_app(app, move |a| a.say(&text)));
    }

    /// Shows one, asking first if need be. Runs on a thread of its own.
    pub fn show(title: String, body: String) {
        if let Err(why) = allowed() {
            if !SAID.swap(true, Ordering::Relaxed) {
                say(why);
            }
            return;
        }
        let sent =
            mac_usernotifications::block_on(Notification::new().title(title).message(body).send());
        if let Err(e) = sent {
            tracing::debug!("a notification could not be shown: {e}");
        }
    }

    /// Asks now, if macOS never asked, and says how it stands when
    /// `tell`. Runs on a thread of its own.
    pub fn ask(tell: bool) {
        match allowed() {
            Ok(()) if tell => say("macOS lets Hermod show notifications.".to_string()),
            Ok(()) => {}
            Err(why) => {
                SAID.store(true, Ordering::Relaxed);
                say(why);
            }
        }
    }

    /// Whether macOS lets Hermod show them, without asking. Waits up to
    /// two seconds for macOS to answer.
    pub fn status_line() -> String {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(blocking::get_notification_settings());
        });
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(s)) => match s.authorization_status {
                AuthorizationStatus::Authorized
                | AuthorizationStatus::Provisional
                | AuthorizationStatus::Ephemeral => {
                    "macOS lets Hermod show notifications.".to_string()
                }
                AuthorizationStatus::NotDetermined => {
                    "macOS asks whether Hermod may show notifications the first time one would be shown, or when you turn them on here.".to_string()
                }
                _ => format!("macOS does not let Hermod show notifications. Allow them in {WHERE}."),
            },
            Ok(Err(e)) => {
                tracing::warn!("notification permission: {e}");
                format!("macOS did not say whether Hermod may show notifications. If none appear, allow them in {WHERE}.")
            }
            Err(_) => format!("macOS did not answer whether Hermod may show notifications. If none appear, allow them in {WHERE}."),
        }
    }
}
