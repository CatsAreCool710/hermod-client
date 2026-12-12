//! The New channel dialog: its kind first, then its name and how it
//! starts.

use heimdall_core::engine::{Moderate, NewChannel};
use heimdall_core::sections::Section;
use heimdall_proto::{PRIVATE_CHANNEL_MEMBERS, PUBLIC_CHANNEL_MEMBERS};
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

/// What a new channel can be, asked first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Invite-only.
    Private,
    /// Public, and open to other servers.
    Public,
    /// Public, on this server only.
    Local,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Private, Kind::Public, Kind::Local];

    /// The kind offered first: that of the section shown, or else one
    /// the account can create.
    pub(crate) fn first(section: Section, limits: Option<&crate::ChannelLimits>) -> Kind {
        match section {
            Section::Private => Kind::Private,
            Section::Public => Kind::Public,
            Section::Local => Kind::Local,
            // Where only the staff create public and local channels.
            _ if limits.is_some_and(|l| !l.public.allowed && l.private.allowed) => Kind::Private,
            _ => Kind::Local,
        }
    }
}

/// The three answers to "Kind of channel", in [`Kind::ALL`]'s order:
/// what each is, the most members one takes as a server starts, and how
/// many channels of that kind the account has created and can have, when
/// the server said. A screen reader reads it all with the answer. Public
/// and local channels are counted together.
fn kinds(limits: Option<&crate::ChannelLimits>) -> [String; 3] {
    let private = format!(
        "Private: only people with an invite can join, and the server does not know its name. Up to {PRIVATE_CHANNEL_MEMBERS} members, unless the server's owners set another number"
    );
    let public = format!(
        "Public: anyone finds it by its name and joins, people on other servers too. Only the server's staff create these, unless its owners let everyone. Up to {PUBLIC_CHANNEL_MEMBERS} members, unless the owners set another number"
    );
    let local = format!(
        "Local: anyone on this server finds it by its name and joins, and it stays on this server. Only the server's staff create these, unless its owners let everyone. Up to {PUBLIC_CHANNEL_MEMBERS} members, unless the owners set another number"
    );
    match limits {
        Some(l) => {
            let pool = heimdall_core::commands::channel_pool_line;
            [
                format!("{private}. {}", pool("Private", &l.private)),
                format!("{public}. {}", pool("Public", &l.public)),
                format!(
                    "{local}. Local channels count with the public ones. {}",
                    pool("Public", &l.public)
                ),
            ]
        }
        None => [private, public, local].map(|k| format!("{k}.")),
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

/// Asks how the new channel is to be, its kind first, with `first`
/// selected. `contacts` are those it can invite straight away, and
/// `limits` what the server last said of the account's channels. `None`
/// if cancelled.
pub fn ask(
    parent: &Frame,
    contacts: &[String],
    limits: Option<&crate::ChannelLimits>,
    first: Kind,
) -> Option<NewChannel> {
    let dialog = Dialog::builder(parent, "New channel").build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let kinds = kinds(limits);
    let who = choice(
        &dialog,
        &sizer,
        "&Kind of channel",
        &[kinds[0].as_str(), kinds[1].as_str(), kinds[2].as_str()],
    );
    let at = Kind::ALL.iter().position(|k| *k == first).unwrap_or(0);
    who.set_selection(at as u32);
    let name = field(&dialog, &sizer, "&Name", TextCtrlStyle::empty());
    // A private channel is on this server only unless this says
    // otherwise. A public one is open to other servers, and a local one
    // is not: the kind says so.
    let reach = choice(
        &dialog,
        &sizer,
        "A private channel takes &people from",
        &["This server only", "Other servers too"],
    );
    reach.enable(first == Kind::Private);
    who.on_selection_changed(move |_| {
        reach.enable(who.get_selection() == Some(0));
    });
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
    who.set_focus();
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
        let kind = Kind::ALL.get(at(&who)).copied().unwrap_or(Kind::Private);
        break Some(NewChannel {
            name: chosen,
            invite_only: kind == Kind::Private,
            rules,
            invite,
            open: match kind {
                Kind::Private => at(&reach) == 1,
                Kind::Public => true,
                Kind::Local => false,
            },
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
        let plain = kinds(None);
        assert!(plain[0].starts_with("Private: only people with an invite can join"));
        assert!(
            plain[0].ends_with("Up to 100 members, unless the server's owners set another number.")
        );
        assert!(plain[1].starts_with(
            "Public: anyone finds it by its name and joins, people on other servers too."
        ));
        assert!(plain[2].starts_with("Local: anyone on this server finds it by its name and joins, and it stays on this server."));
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
        let told = kinds(Some(&limits));
        assert!(told[0].ends_with("another number. Private channels: 2 of 25 used."));
        assert!(
            told[1].ends_with(
                "another number. Public channels: you cannot create them on this server."
            )
        );
        assert!(told[2].ends_with(
            "Local channels count with the public ones. Public channels: you cannot create them on this server."
        ));
    }

    /// The kind of the section shown comes first; from the other
    /// sections, one the account can create.
    #[test]
    fn the_section_shown_chooses_the_kind_offered_first() {
        let pool = |allowed| ChannelPool {
            allowed,
            used: 0,
            most: 0,
        };
        let staff_only = crate::ChannelLimits {
            public: pool(false),
            private: pool(true),
        };
        let open = crate::ChannelLimits {
            public: pool(true),
            private: pool(true),
        };
        assert_eq!(Kind::first(Section::Private, Some(&open)), Kind::Private);
        assert_eq!(
            Kind::first(Section::Public, Some(&staff_only)),
            Kind::Public
        );
        assert_eq!(Kind::first(Section::Local, None), Kind::Local);
        assert_eq!(
            Kind::first(Section::Contacts, Some(&staff_only)),
            Kind::Private
        );
        assert_eq!(Kind::first(Section::Requests, Some(&open)), Kind::Local);
        assert_eq!(Kind::first(Section::Contacts, None), Kind::Local);
    }
}
