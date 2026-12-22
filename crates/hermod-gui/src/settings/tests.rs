use super::*;

#[test]
fn talk_timing_shows_off_and_the_exact_number_of_milliseconds() {
    assert_eq!(timing_value(0), "Off (0 milliseconds)");
    assert_eq!(timing_value(1), "1 millisecond");
    assert_eq!(timing_value(150), "150 milliseconds");
    assert_eq!(
        timing_value(crate::talk_key::MAX_KEY_MS),
        "1000 milliseconds"
    );
}

#[test]
fn talk_sliders_keep_their_names_next_to_the_native_controls() {
    // wxMSW inserts numeric STATIC windows before the trackbar for
    // each built-in label style. Windows takes the last as its name.
    let page = include_str!("../settings.rs")
        .split_once("fn talking_page(")
        .unwrap()
        .1
        .split_once("let enable =")
        .unwrap()
        .0;
    assert!(page.contains("crate::labelled("));
    assert!(page.contains("Push-to-talk &lock time in milliseconds"));
    assert!(page.contains("Push-to-talk &release delay in milliseconds"));
    for style in ["Labels", "ValueLabel", "MinMaxLabels"] {
        assert!(!page.contains(&format!("SliderStyle::{style}")), "{style}");
    }
    assert!(page.contains("slider.set_name("));
    assert!(page.contains("slider.on_slider("));
}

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
fn input_keeps_the_full_preferences_separate_from_the_readout() {
    let page = include_str!("../settings.rs")
        .split_once("fn input_page(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    assert!(page.contains("Preferred voice &quality"));
    assert!(page.contains("&QualityChoice::ALL.map(QualityChoice::describe)"));
    assert!(page.contains("&PacketsChoice::ALL.map(PacketsChoice::describe)"));
    assert!(page.contains("Voice in this conversation"));
    assert!(page.contains("TextCtrlStyle::ReadOnly"));

    let edits = AudioEdits::default();
    let choice = Rc::new(Cell::new(QualityChoice::High));
    let control = choice.clone();
    edits.track(move || control.get(), |s, v| s.quality = v);
    choice.set(QualityChoice::Uhq);
    let saved = edits.collect(AudioSettings::default());
    assert_eq!(saved.quality, QualityChoice::Uhq);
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

#[test]
fn settings_sources_do_not_follow_a_visible_filter() {
    let main = include_str!("../main.rs");
    let invite = main
        .split_once("let contacts: Vec<String> = app.borrow().")
        .unwrap()
        .1;
    assert!(invite.starts_with("all_items[CONTACTS]"));
    let spoken = include_str!("../settings.rs")
        .split_once("fn reads_aloud(")
        .unwrap()
        .1;
    assert!(
        spoken
            .split_once(".flatten()")
            .unwrap()
            .0
            .contains(".all_items")
    );
    assert!(main.contains("self.all_items = Default::default();"));
}

#[test]
fn settings_sources_scope_server_replies_to_each_opening() {
    let source = include_str!("../account.rs");
    assert!(!source.contains("static ABOUT_SERVER:"));
    let dialog = source
        .split_once("fn about_server_dialog(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    assert!(dialog.contains("domain_of(") && dialog.contains("queries.close()"));
}

#[test]
fn settings_sources_do_not_save_sounds_from_control_events() {
    let gui = include_str!("../settings.rs")
        .split_once("fn sounds_page(")
        .unwrap()
        .1;
    let body = gui.split_once("\n}").unwrap().0;
    for immediate in [
        "sounds::set_on(",
        "sounds::choose(",
        "sounds::set_volume(",
        "sound_styles::choose(",
        "sounds::set_file(",
        "sounds::write_default_pack(",
    ] {
        assert!(!body.contains(immediate), "{immediate} runs before Apply");
    }
}

#[test]
fn settings_sources_include_an_offline_contact_without_unread_items() {
    let make = |name: &str, online| {
        Item::Contact(hermod_proto::ContactInfo {
            name: name.into(),
            online,
            read_aloud: Some(true),
            ..Default::default()
        })
    };
    let contacts = [make("Kim", true), make("Sam", false), make("echo", false)];
    let target = contacts[1].target();
    for show in [crate::Show::Online, crate::Show::Unread] {
        let visible = contacts.iter().filter(|i| match show {
            crate::Show::Online => crate::item_online(i),
            crate::Show::Unread => i.name() == "Kim",
            crate::Show::All => true,
        });
        assert!(!should_speak(
            visible.clone().find(|i| i.target() == target),
            false
        ));
        assert_eq!(
            visible.filter_map(crate::invitable).collect::<Vec<_>>(),
            ["Kim"]
        );
        assert!(should_speak(
            contacts.iter().find(|i| i.target() == target),
            false
        ));
        assert_eq!(
            contacts
                .iter()
                .filter_map(crate::invitable)
                .collect::<Vec<_>>(),
            ["Kim", "Sam"]
        );
    }
}

#[test]
fn feedback_survives_with_speech_off_without_a_focus_replay() {
    let main = include_str!("../main.rs");
    let answer = main
        .split_once("fn answer(")
        .unwrap()
        .1
        .split_once("\n    }")
        .unwrap()
        .0;
    assert!(answer.contains("self.say("));
    assert!(!answer.contains("enabled = true"));
    assert!(!include_str!("../speech.rs").contains("focus_moved"));
    assert!(main.contains("Repeat last announcement"));
}

#[test]
fn feedback_is_attached_to_the_password_field() {
    let change = include_str!("../account.rs")
        .split_once("fn change_password_dialog(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    assert!(change.contains("set_name("));
    assert!(change.contains("set_label("));
    assert!(!change.contains("tell(&app"));
}

#[test]
fn shared_wording_distinguishes_a_private_channel_from_the_public_directory() {
    let text = include_str!("../../../hermod-core/src/commands.rs");
    assert!(text.contains("channel create NAME creates a private channel"));
    assert!(!text.contains("an invite-only channel"));
    let menu = include_str!("../main.rs");
    assert!(menu.contains("Find public channels") && menu.contains("Join channel"));
}
