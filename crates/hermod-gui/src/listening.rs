//! The Scan list dialog: the channels heard while scanning, the priority
//! channel, the hold time and how a change of channel is announced.

use hermod_core::engine::{ListenAct, ListenMode, SwitchAnnounce};
use wxdragon::prelude::*;

use crate::account::{button_row, cancel_button, finish};

/// How the account listens, as the engine last said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listening {
    pub mode: ListenMode,
    /// The scan list, as the lists name the channels.
    pub scan: Vec<String>,
    pub priority: Option<String>,
    pub hold: u8,
    pub talk_back: bool,
    pub announce: SwitchAnnounce,
}

impl Default for Listening {
    fn default() -> Listening {
        Listening {
            mode: ListenMode::All,
            scan: Vec::new(),
            priority: None,
            hold: hermod_core::engine::listen::DEFAULT_HOLD,
            talk_back: false,
            announce: SwitchAnnounce::Speech,
        }
    }
}

/// The ways a change of channel is announced, in the order the dialog
/// lists them.
const ANNOUNCE: [(SwitchAnnounce, &str); 3] = [
    (SwitchAnnounce::Speech, "Say the channel's name"),
    (SwitchAnnounce::Sound, "Play a sound"),
    (SwitchAnnounce::Off, "Do nothing"),
];

/// Asks for the scan list and its settings, starting from `now`.
/// `channels` are the account's channels: the name the engine knows each
/// by, and how it is said. `None` if cancelled.
pub(crate) fn ask(
    parent: &Frame,
    now: &Listening,
    channels: &[(String, String)],
) -> Option<ListenAct> {
    let dialog = Dialog::builder(parent, "Scan list").build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();

    let text = StaticText::builder(&dialog)
        .with_label("&Channels heard while you scan")
        .build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let list = CheckListBox::builder(&dialog).build();
    for (i, (name, shown)) in channels.iter().enumerate() {
        list.append(shown);
        list.check(i as u32, now.scan.contains(name));
    }
    crate::account::first_item_on_focus(&list);
    sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, gap);

    let mut priorities = vec!["None".to_string()];
    priorities.extend(channels.iter().map(|(_, shown)| shown.clone()));
    let chosen = now
        .priority
        .as_ref()
        .and_then(|p| channels.iter().position(|(name, _)| name == p))
        .map_or(0, |i| i + 1);
    let text = StaticText::builder(&dialog)
        .with_label("&Priority channel: its voice cuts in on another channel's")
        .build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let priority = Choice::builder(&dialog)
        .with_choices(priorities)
        .with_selection(Some(chosen as u32))
        .build();
    sizer.add(&priority, 0, SizerFlag::Expand | SizerFlag::All, gap);

    let text = StaticText::builder(&dialog)
        .with_label(
            "&Hold time in seconds: how long the push-to-talk key stays on a channel after a voice ends there",
        )
        .build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let most = i32::from(hermod_core::engine::listen::MOST_HOLD);
    let hold = SpinCtrl::builder(&dialog)
        .with_range(0, most)
        .with_initial_value(i32::from(now.hold).clamp(0, most))
        .build();
    sizer.add(&hold, 0, SizerFlag::Expand | SizerFlag::All, gap);

    let text = StaticText::builder(&dialog)
        .with_label("&When the push-to-talk key moves to another channel")
        .build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let announce = Choice::builder(&dialog)
        .with_choices(
            ANNOUNCE
                .iter()
                .map(|(_, label)| label.to_string())
                .collect(),
        )
        .with_selection(
            ANNOUNCE
                .iter()
                .position(|(how, _)| *how == now.announce)
                .map(|i| i as u32),
        )
        .build();
    sizer.add(&announce, 0, SizerFlag::Expand | SizerFlag::All, gap);

    let row = button_row(&dialog, &sizer);
    let save = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label("&Save")
        .build();
    row.add(&save, 0, SizerFlag::All, gap / 2);
    save.set_default();
    cancel_button(&dialog, &row, "Cancel");
    finish(&dialog, sizer);
    list.set_focus();

    let answer = (dialog.show_modal() == ID_OK).then(|| {
        let at = |c: &Choice| c.get_selection().map_or(0, |i| i as usize);
        ListenAct::Scan {
            channels: channels
                .iter()
                .enumerate()
                .filter(|(i, _)| list.is_checked(*i as u32))
                .map(|(_, (name, _))| name.clone())
                .collect(),
            priority: at(&priority)
                .checked_sub(1)
                .and_then(|i| channels.get(i))
                .map(|(name, _)| name.clone()),
            hold: u8::try_from(hold.value().clamp(0, most)).unwrap_or_default(),
            announce: ANNOUNCE
                .get(at(&announce))
                .map_or(SwitchAnnounce::Speech, |(how, _)| *how),
        }
    });
    dialog.destroy();
    answer
}
