use super::*;

#[test]
fn opening_talking_does_not_run_another_pages_providers() {
    // Guard the wx entry point as well as exercising the headless
    // model. These calls can wait on a driver, the OS, or a filesystem.
    let source = include_str!("../settings.rs");
    let entry = source
        .split_once("fn settings_dialog_at(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    for call in [
        "audio_page(",
        "sounds_page(",
        "input_devices(",
        "output_devices(",
        "notifications::status(",
        "autostart::is_on(",
        "sounds::packs(",
    ] {
        assert!(
            !entry.contains(call),
            "Blocking work on the path to first focus: {call}"
        );
    }
}

#[test]
fn a_selected_disconnected_device_remains_available() {
    let (names, choices) = device_names(vec!["Headset".into()], Some("Speakers"));
    assert_eq!(
        choices,
        [None, Some("Headset".into()), Some("Speakers".into())]
    );
    assert!(names[2].contains("not connected"));
}

#[test]
fn two_windows_and_an_unvisited_input_keep_newer_edits() {
    let outer = AudioEdits::default();
    let inner = AudioEdits::default();
    let original = AudioSettings::default();
    let volume = Rc::new(Cell::new(original.output_volume));
    let control = volume.clone();
    outer.track(move || control.get(), |s, v| s.output_volume = v);
    let inner_on = Rc::new(Cell::new(original.deafened));
    let button = inner_on.clone();
    inner.track(move || button.get(), |s, v| s.deafened = v);
    outer.track(move || original.deafened, |s, v| s.deafened = v);
    inner_on.set(!original.deafened);
    let mut current = inner.collect(original.clone());
    current.microphone = Some("Headset".into());
    volume.set(40);
    let mut saved = outer.collect(current);
    assert_ne!(saved.deafened, original.deafened);
    assert_eq!(saved.microphone.as_deref(), Some("Headset"));
    assert_eq!(saved.output_volume, 40);
    saved.output_volume = 70;
    assert_eq!(outer.collect(saved).output_volume, 70);
}

#[test]
fn tab_shortcuts_follow_the_visible_order_and_stop_at_the_last_page() {
    assert_eq!(
        SETTINGS[tab_shortcut(56, SETTINGS.len()).unwrap()],
        "Window"
    );
    assert_eq!(tab_shortcut(49, 9), Some(0));
    assert_eq!(tab_shortcut(57, 9), Some(8));
    assert_eq!(tab_shortcut(57, 8), None);
    assert_eq!(tab_shortcut(48, 10), None);
    assert_eq!(tab_shortcut(58, 10), None);
}

#[test]
fn account_shortcuts_start_with_profile_security_devices_and_listening() {
    use account_page::*;
    assert_eq!(
        [
            PROFILE, SECURITY, DEVICES, LISTENING, INVITES, HISTORY, PRIVACY
        ],
        [0, 1, 2, 3, 4, 5, 6]
    );
}

#[test]
fn invalid_profile_prevents_retention_and_remote_updates_survive() {
    let pages = lazy::Pages::<Apply>::new(ACCOUNT_NAMES.len());
    let sent = Rc::new(Cell::new(0));
    let observed = sent.clone();
    pages.visit(account_page::HISTORY, || {
        Box::new(move || {
            observed.set(1);
            true
        })
    });
    pages.visit(account_page::PROFILE, || {
        Box::new(|| profile_problem(&"a".repeat(MAX_DISPLAY_NAME + 1), "").is_none())
    });
    assert!(!pages.visited().all(|apply| apply()));
    assert_eq!(sent.get(), 0);
    let selected = Cell::new(1);
    let keep = changes(|| selected.get());
    let current = 2;
    assert_eq!(keep().unwrap_or(current), current);
    selected.set(3);
    assert_eq!(keep(), Some(3));
    assert_eq!(keep(), None);
}
