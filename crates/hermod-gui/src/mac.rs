//! What the desktop app does only on macOS: the app's own events
//! (clicking Hermod in the Dock, a `hermod://` link, the system quitting
//! Hermod), announcements through VoiceOver, and the microphone
//! permission.

use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;

use objc2::MainThreadMarker;
use objc2::runtime::{AnyObject, Bool};
use objc2_app_kit::{
    NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
    NSAccessibilityNotificationUserInfoKey, NSAccessibilityPostNotificationWithUserInfo,
    NSAccessibilityPriorityKey, NSAccessibilityPriorityLevel, NSApplication, NSWorkspace,
};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use wxdragon::prelude::*;

/// The app bundle's identifier, as in its Info.plist.
pub const BUNDLE_ID: &str = "fail.terrible.dev.hermod";

/// The Control key in a key event's system flags
/// (`NSEventModifierFlagControl`): wxWidgets reports Command as Control.
pub const CONTROL_KEY_FLAG: u32 = 1 << 18;

/// Listens for the app's events from macOS. Links and "show the window"
/// go to the running app through `links`, as from a second copy.
pub fn app_events(app: &wxdragon::app::App, links: Sender<String>) {
    {
        let links = links.clone();
        // Clicking Hermod in the Dock, or opening it again, while it runs.
        app.on_reopen_app(move || {
            let _ = links.send(crate::IPC_SHOW.to_string());
            crate::wake_pump();
        });
    }
    // A `hermod://` link, which the bundle's Info.plist claims.
    app.on_open_url(move |url| {
        let _ = links.send(url);
        crate::wake_pump();
    });
    // Quit in the Dock, or logging out of macOS: the window closes for
    // real, so the session ends as with Hermod, Quit Hermod.
    app.on_should_terminate(|| {
        crate::SYSTEM_QUIT.store(true, Ordering::Relaxed);
        let frame = crate::APP
            .with(|a| a.borrow().upgrade())
            .and_then(|app| app.try_borrow().ok().map(|a| a.w.frame));
        if let Some(frame) = frame {
            frame.close(true);
        }
        true
    });
}

/// Whether VoiceOver is on.
pub fn voiceover_running() -> bool {
    NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
}

/// Has VoiceOver say `text`, at high priority, so it is not dropped for
/// what it reads next. False if this is not the main thread.
pub fn announce(text: &str) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let message = NSString::from_str(text);
    let priority = NSNumber::new_isize(NSAccessibilityPriorityLevel::High.0);
    // SAFETY: AppKit's constant strings, there for the app's lifetime.
    let (key_text, key_priority, notification) = unsafe {
        (
            NSAccessibilityAnnouncementKey,
            NSAccessibilityPriorityKey,
            NSAccessibilityAnnouncementRequestedNotification,
        )
    };
    let keys: [&NSAccessibilityNotificationUserInfoKey; 2] = [key_text, key_priority];
    let values: [&AnyObject; 2] = [&message, &priority];
    let info = NSDictionary::from_slices(&keys, &values);
    // SAFETY: the application is an accessibility element, and the
    // announcement's user info holds a string and a priority number, as
    // AppKit documents.
    unsafe { NSAccessibilityPostNotificationWithUserInfo(&app, notification, Some(&info)) };
    true
}

/// Where to allow the microphone.
pub const MICROPHONE_SETTINGS: &str = "System Settings > Privacy & Security > Microphone";

/// Why a turn cannot start for want of the microphone, if it cannot.
/// The first time, macOS asks the person, and the turn waits for them.
pub fn microphone_blocked() -> Option<String> {
    // SAFETY: AVFoundation's constant, there for the app's lifetime.
    let audio = unsafe { AVMediaTypeAudio }?;
    // SAFETY: a media type AVFoundation defines.
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) };
    match status {
        AVAuthorizationStatus::Authorized => None,
        AVAuthorizationStatus::NotDetermined => {
            let done = block2::RcBlock::new(|granted: Bool| {
                let granted = granted.as_bool();
                crate::account::soon(move |app| {
                    crate::with_app(app, move |a| {
                        a.say(&if granted {
                            "Hermod may use the microphone now. Talk again.".to_string()
                        } else {
                            format!("Hermod may not use the microphone. Allow it in {MICROPHONE_SETTINGS}.")
                        })
                    })
                });
            });
            // SAFETY: as above; macOS calls the block once, on a thread
            // of its own, and it only queues work for the UI thread.
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &done) };
            Some(
                "macOS asks whether Hermod may use the microphone. Allow it, then talk again."
                    .to_string(),
            )
        }
        _ => Some(format!(
            "Hermod may not use the microphone. Allow it in {MICROPHONE_SETTINGS}, then talk again. macOS may ask again after Hermod is updated."
        )),
    }
}
