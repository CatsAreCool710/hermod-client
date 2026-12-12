//! The New channel dialog: its name, who can join, and how it starts.

use heimdall_core::engine::{Moderate, NewChannel};
use wxdragon::prelude::*;

use crate::account::{button_row, cancel_button, field, finish};

/// Longest turn choices, in seconds; 0 follows the server's limit.
const TURNS: [(&str, u32); 6] = [
    ("The server's limit", 0),
    ("15 seconds", 15),
    ("30 seconds", 30),
    ("1 minute", 60),
    ("2 minutes", 120),
    ("5 minutes", 300),
];

/// The two answers to "Who can join", each with how many channels of
/// that kind the account has created and can have, when the server said:
/// a screen reader reads it with the answer.
fn kinds(limits: Option<&crate::ChannelLimits>) -> [String; 2] {
    let public = "Anyone on the server: they find it by its name";
    let private = "Only people with an invite: the server does not know its name";
    match limits {
        Some(l) => [
            format!(
                "{public}. {}",
                heimdall_core::commands::channel_pool_line("Public", &l.public)
            ),
            format!(
                "{private}. {}",
                heimdall_core::commands::channel_pool_line("Private", &l.private)
            ),
        ],
        None => [public.to_string(), private.to_string()],
    }
}

/// A label, then its choice, so screen readers pair them.
pub(crate) fn choice(dialog: &Dialog, sizer: &BoxSizer, label: &str, choices: &[&str]) -> Choice {
    let gap = dialog.from_dip_int(crate::GAP);
    let text = StaticText::builder(dialog).with_label(label).build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let control = Choice::builder(dialog)
        .with_choices(choices.iter().map(|c| c.to_string()).collect())
        .with_selection(Some(0))
        .build();
    sizer.add(&control, 0, SizerFlag::Expand | SizerFlag::All, gap);
    control
}

/// Asks how the new channel is to be. `contacts` are those it can invite
/// straight away, and `limits` what the server last said of the
/// account's channels. `None` if cancelled.
pub fn ask(
    parent: &Frame,
    contacts: &[String],
    limits: Option<&crate::ChannelLimits>,
) -> Option<NewChannel> {
    let dialog = Dialog::builder(parent, "New channel").build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let name = field(&dialog, &sizer, "&Name", TextCtrlStyle::empty());
    let kinds = kinds(limits);
    let who = choice(
        &dialog,
        &sizer,
        "&Who can join",
        &[kinds[0].as_str(), kinds[1].as_str()],
    );
    // Where only the staff make public channels, the kind this account
    // can make comes first.
    if limits.is_some_and(|l| !l.public.allowed && l.private.allowed) {
        who.set_selection(1);
    }
    // New channels are on this server only.
    let reach = choice(
        &dialog,
        &sizer,
        "&Open to",
        &["This server only", "People on other servers too"],
    );
    let turns: Vec<&str> = TURNS.iter().map(|(l, _)| *l).collect();
    let turn = choice(&dialog, &sizer, "&Talk time limit", &turns);
    let presets = crate::retention_presets();
    let mut kept: Vec<&str> = vec!["The server's default"];
    kept.extend(presets.iter().map(|(l, _)| *l));
    let history = choice(
        &dialog,
        &sizer,
        "&History kept on the server for offline members",
        &kept,
    );
    let welcome = field(
        &dialog,
        &sizer,
        "Welcome &message for people who join, if any",
        TextCtrlStyle::empty(),
    );
    let invite = (!contacts.is_empty()).then(|| {
        let text = StaticText::builder(&dialog)
            .with_label("&Invite these contacts")
            .build();
        sizer.add(
            &text,
            0,
            SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
            gap,
        );
        let list = CheckListBox::builder(&dialog).build();
        for c in contacts {
            list.append(c);
        }
        sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, gap);
        list
    });
    let row = button_row(&dialog, &sizer);
    let create = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label("&Create")
        .build();
    row.add(&create, 0, SizerFlag::All, gap / 2);
    create.set_default();
    cancel_button(&dialog, &row, "Cancel");
    finish(&dialog, sizer);
    name.set_focus();
    let made = loop {
        if dialog.show_modal() != ID_OK {
            break None;
        }
        let chosen = name.get_value().trim().to_string();
        if chosen.is_empty() {
            MessageDialog::builder(&dialog, "Give the channel a name.", "New channel")
                .with_style(MessageDialogStyle::OK)
                .build()
                .show_modal();
            name.set_focus();
            continue;
        }
        let mut rules = Vec::new();
        let at = |c: &Choice| c.get_selection().map_or(0, |i| i as usize);
        if let Some((_, seconds)) = TURNS.get(at(&turn)).filter(|(_, s)| *s != 0) {
            rules.push(Moderate::TalkLimit(*seconds));
        }
        if let Some((_, r)) = at(&history).checked_sub(1).and_then(|i| presets.get(i)) {
            rules.push(Moderate::History(*r));
        }
        let text = welcome.get_value().trim().to_string();
        if !text.is_empty() {
            rules.push(Moderate::Welcome(text));
        }
        let invite = invite
            .as_ref()
            .map(|list| {
                (0..list.get_count())
                    .filter(|&i| list.is_checked(i))
                    .filter_map(|i| list.get_string(i as usize))
                    .collect()
            })
            .unwrap_or_default();
        break Some(NewChannel {
            name: chosen,
            invite_only: at(&who) == 1,
            rules,
            invite,
            open: at(&reach) == 1,
            anyway: false,
        });
    };
    dialog.destroy();
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use heimdall_proto::ChannelPool;

    #[test]
    fn each_kind_says_how_many_channels_are_used() {
        assert_eq!(
            kinds(None),
            [
                "Anyone on the server: they find it by its name",
                "Only people with an invite: the server does not know its name"
            ]
        );
        let limits = crate::ChannelLimits {
            public: ChannelPool {
                allowed: false,
                used: 0,
                most: 0,
            },
            private: ChannelPool {
                allowed: true,
                used: 2,
                most: 25,
            },
        };
        assert_eq!(
            kinds(Some(&limits)),
            [
                "Anyone on the server: they find it by its name. Public channels: you cannot create them on this server.",
                "Only people with an invite: the server does not know its name. Private channels: 2 of 25 used."
            ]
        );
    }
}
