//! The New channel dialog: its kind first, then its name and how it
//! starts.

use hermod_core::engine::{Moderate, NewChannel};
use hermod_proto::{PRIVATE_CHANNEL_MEMBERS, PUBLIC_CHANNEL_MEMBERS};
use wxdragon::prelude::*;

use crate::account::{button_row, cancel_button, finish, ordinary_field as field};

/// Shorter talk time limits a channel can set, in seconds. The first
/// choice, the server's own limit, comes before them.
const TURNS: [u32; 6] = [15, 30, 60, 120, 300, 600];

/// The talk time limit choices for a channel on a server whose limit is
/// `server` seconds (0 if it has not said): the server's own first, by
/// its length when known, then each shorter one. A longer one would be
/// cut to the server's, so none is offered.
fn turn_choices(server: u32) -> Vec<(String, u32)> {
    let first = if server == 0 {
        "The server's limit".to_string()
    } else {
        format!(
            "The server's limit ({})",
            hermod_proto::duration_words(server)
        )
    };
    std::iter::once((first, 0))
        .chain(
            TURNS
                .into_iter()
                .filter(|s| server == 0 || *s < server)
                .map(|s| (hermod_proto::duration_words(s), s)),
        )
        .collect()
}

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

    /// The kinds to offer: `only` that one, as from its own section, or
    /// else every kind the account may make, invite-only first. Public
    /// and local channels only when the server lets this account make
    /// them (`limits`, none until it says), and public ones not for a
    /// local account. Empty: nothing to offer.
    pub(crate) fn offered(
        only: Option<Kind>,
        limits: Option<&crate::ChannelLimits>,
        local_account: bool,
    ) -> Vec<Kind> {
        let public = limits.is_some_and(|l| l.public.allowed);
        let may = |kind: Kind| match kind {
            Kind::Private => true,
            Kind::Public => public && !local_account,
            Kind::Local => public,
        };
        Self::ALL
            .into_iter()
            .filter(|k| only.is_none_or(|o| o == *k) && may(*k))
            .collect()
    }

    /// The dialog's title when it makes this kind alone.
    fn title(self) -> &'static str {
        match self {
            Kind::Private => "New private channel",
            Kind::Public => "New public channel",
            Kind::Local => "New local channel",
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
        "Private: only people with an invite can join, and the server does not know its name. Up to {PRIVATE_CHANNEL_MEMBERS} members, unless the server's Owners set another number"
    );
    let public = format!(
        "Public: anyone finds it by its name and joins, people on other servers too. Only the server's staff create these, unless its Owners let everyone. Up to {PUBLIC_CHANNEL_MEMBERS} members, unless the Owners set another number"
    );
    let local = format!(
        "Local: anyone on this server finds it by its name and joins, and it stays on this server. Only the server's staff create these, unless its Owners let everyone. Up to {PUBLIC_CHANNEL_MEMBERS} members, unless the Owners set another number"
    );
    match limits {
        Some(l) => {
            let pool = hermod_core::commands::channel_pool_line;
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

/// Asks how the new channel is to be. With more than one kind
/// `offered`, its kind first, the first offered selected; with one, that
/// kind, and no choice of it. `contacts` are those it can invite
/// straight away, and `limits` what the server last said of the
/// account's channels. `None` if cancelled.
pub fn ask(
    parent: &Frame,
    contacts: &[String],
    limits: Option<&crate::ChannelLimits>,
    offered: &[Kind],
    most: hermod_proto::Retention,
    server_talk: u32,
) -> Option<NewChannel> {
    let first = *offered.first()?;
    let title = match offered {
        [only] => only.title(),
        _ => "New channel",
    };
    let dialog = Dialog::builder(parent, title).build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let kinds = kinds(limits);
    let said: Vec<&str> = offered
        .iter()
        .map(|k| kinds[Kind::ALL.iter().position(|a| a == k).unwrap_or(0)].as_str())
        .collect();
    let who = (offered.len() > 1).then(|| choice(&dialog, &sizer, "&Kind of channel", &said));
    if offered == [first] {
        // What the one kind is, read before the name.
        let about = StaticText::builder(&dialog).with_label(said[0]).build();
        sizer.add(&about, 0, SizerFlag::Expand | SizerFlag::All, gap);
    }
    let name = field(&dialog, &sizer, "&Name", TextCtrlStyle::empty());
    // A private channel is on this server only unless this says
    // otherwise. A public one is open to other servers, and a local one
    // is not: the kind says so.
    let reach = offered.contains(&Kind::Private).then(|| {
        choice(
            &dialog,
            &sizer,
            "A private channel takes &people from",
            &["This server only", "Other servers too"],
        )
    });
    let chosen_kind = {
        let offered = offered.to_vec();
        move |who: &Option<Choice>| match who {
            Some(c) => c
                .get_selection()
                .and_then(|i| offered.get(i as usize).copied())
                .unwrap_or(first),
            None => first,
        }
    };
    if let (Some(who), Some(reach)) = (who, reach) {
        let chosen_kind = chosen_kind.clone();
        reach.enable(first == Kind::Private);
        who.on_selection_changed(move |_| {
            reach.enable(chosen_kind(&Some(who)) == Kind::Private);
        });
    }
    let turn_choices = turn_choices(server_talk);
    let turns: Vec<&str> = turn_choices.iter().map(|(l, _)| l.as_str()).collect();
    let turn = choice(&dialog, &sizer, "&Talk time limit", &turns);
    // Only what the server keeps at most is offered.
    let presets = hermod_core::engine::keep_choices(most);
    let mut kept: Vec<&str> = vec!["The server's default"];
    kept.extend(presets.iter().map(|c| c.label));
    let history = choice(&dialog, &sizer, "Keep on t&he server for", &kept);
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
        crate::account::first_item_on_focus(&list);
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
    match who {
        Some(who) => who.set_focus(),
        None => name.set_focus(),
    }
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
        if let Some((_, seconds)) = turn_choices.get(at(&turn)).filter(|(_, s)| *s != 0) {
            rules.push(Moderate::TalkLimit(*seconds));
        }
        if let Some(c) = at(&history).checked_sub(1).and_then(|i| presets.get(i)) {
            rules.push(Moderate::History(c.keep));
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
        let kind = chosen_kind(&who);
        break Some(NewChannel {
            name: chosen,
            invite_only: kind == Kind::Private,
            rules,
            invite,
            open: match kind {
                Kind::Private => reach.as_ref().is_some_and(|r| at(r) == 1),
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
    /// A server set to one minute offers only shorter limits, and says
    /// how long its own is; one up to ten minutes offers up to it.
    #[test]
    fn talk_limits_stop_at_the_servers() {
        let labels = |server| -> Vec<String> {
            super::turn_choices(server)
                .into_iter()
                .map(|(l, _)| l)
                .collect()
        };
        assert_eq!(
            labels(60),
            ["The server's limit (1 minute)", "15 seconds", "30 seconds"]
        );
        assert_eq!(super::turn_choices(600).last().unwrap().1, 300);
        assert_eq!(super::turn_choices(601).last().unwrap().1, 600);
        assert_eq!(labels(0).len(), 7);
        assert_eq!(super::turn_choices(15).len(), 1);
    }

    use super::*;
    use hermod_proto::ChannelPool;

    #[test]
    fn each_kind_says_how_many_channels_are_used() {
        let plain = kinds(None);
        assert!(plain[0].starts_with("Private: only people with an invite can join"));
        assert!(
            plain[0].ends_with("Up to 100 members, unless the server's Owners set another number.")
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

    /// A channel section offers its own kind alone, and public and
    /// local channels only to those the server lets make them; from
    /// elsewhere, every kind the account may make.
    #[test]
    fn the_kinds_offered_are_those_the_account_may_make() {
        let limits = |public| crate::ChannelLimits {
            public: ChannelPool {
                allowed: public,
                used: 0,
                most: 0,
            },
            private: ChannelPool {
                allowed: true,
                used: 0,
                most: 25,
            },
        };
        let (staff, member) = (limits(true), limits(false));
        use Kind::*;
        let offered =
            |only, limits: Option<&crate::ChannelLimits>| Kind::offered(only, limits, false);
        assert_eq!(offered(Some(Private), Some(&staff)), [Private]);
        assert_eq!(offered(Some(Public), Some(&staff)), [Public]);
        assert_eq!(offered(Some(Local), Some(&staff)), [Local]);
        assert_eq!(offered(None, Some(&staff)), [Private, Public, Local]);
        assert_eq!(offered(Some(Private), Some(&member)), [Private]);
        assert!(offered(Some(Public), Some(&member)).is_empty());
        assert!(offered(Some(Local), Some(&member)).is_empty());
        assert_eq!(offered(None, Some(&member)), [Private]);
        // Not known yet: invite-only only.
        assert!(offered(Some(Public), None).is_empty());
        // A local account makes no channel open to other servers.
        assert_eq!(Kind::offered(None, Some(&staff), true), [Private, Local]);
    }
}
