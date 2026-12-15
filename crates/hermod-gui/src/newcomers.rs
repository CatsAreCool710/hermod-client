//! Channel, Channel settings, History for newcomers: how far back people
//! who join the channel can read and hear, and whether guests can too.

use hermod_proto::moderation::NewcomerHistory;
use wxdragon::prelude::*;

use crate::account::{button_row, cancel_button, finish};

/// The choices, in order, as the list says them.
pub const CHOICES: [(NewcomerHistory, &str); 5] = [
    (NewcomerHistory::None, "Nothing from before they join"),
    (NewcomerHistory::Hour, "The last hour"),
    (NewcomerHistory::Day, "The last day"),
    (NewcomerHistory::Week, "The last week"),
    (NewcomerHistory::All, "All the history the channel keeps"),
];

/// Asks how far back people who join `channel` can read and hear, from
/// `now` and `guests`; what was chosen, or `None` if cancelled.
pub fn ask(
    parent: &dyn WxWidget,
    channel: &str,
    now: NewcomerHistory,
    guests: bool,
) -> Option<(NewcomerHistory, bool)> {
    let dialog = Dialog::builder(parent, &format!("History for newcomers to {channel}")).build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let label = StaticText::builder(&dialog)
        .with_label("&How far back people who join can read and hear")
        .build();
    sizer.add(
        &label,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let choice = Choice::builder(&dialog)
        .with_choices(CHOICES.iter().map(|(_, l)| l.to_string()).collect())
        .with_selection(
            CHOICES
                .iter()
                .position(|(n, _)| *n == now)
                .map(|i| i as u32),
        )
        .build();
    sizer.add(&choice, 0, SizerFlag::Expand | SizerFlag::All, gap);
    let guest = CheckBox::builder(&dialog)
        .with_label("&Guests get it too")
        .build();
    guest.set_value(guests);
    sizer.add(&guest, 0, SizerFlag::All, gap);
    let row = button_row(&dialog, &sizer);
    let save = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label("Save")
        .build();
    row.add(&save, 0, SizerFlag::All, gap / 2);
    save.set_default();
    cancel_button(&dialog, &row, "Cancel");
    finish(&dialog, sizer);
    choice.set_focus();
    let chosen = (dialog.show_modal() == ID_OK).then(|| {
        let at = choice.get_selection().map_or(0, |i| i as usize);
        (CHOICES[at.min(CHOICES.len() - 1)].0, guest.get_value())
    });
    dialog.destroy();
    chosen
}
