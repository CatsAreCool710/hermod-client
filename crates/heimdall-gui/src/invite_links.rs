//! The dialogs for invite links to an invite-only channel: what a new
//! link allows, and the open links with a way to revoke them.

use heimdall_core::engine::{
    Command, ContactLinkAct, LINK_LASTS, LINK_USES, LinkTerms, contact_link_terms,
};
use heimdall_proto::TicketInfo;
use wxdragon::prelude::*;

use crate::account::{button, button_row, cancel_button, field, finish};
use crate::new_channel::choice;

/// What a choice dialog offers, with the one a new link starts on.
fn offered<T: Copy + PartialEq>(all: &[(T, &'static str)], usual: T) -> (Vec<&'static str>, u32) {
    let labels = all.iter().map(|(_, label)| *label).collect();
    let at = all
        .iter()
        .position(|(value, _)| *value == usual)
        .unwrap_or(0);
    (labels, at as u32)
}

/// Asks how long a new invite link to `channel` lasts, how many people
/// it lets in, and for a label. None if the person cancels.
pub fn ask_terms(parent: &Frame, channel: &str) -> Option<LinkTerms> {
    terms_dialog(
        parent,
        &format!("Invite link to {channel}"),
        LinkTerms::default(),
        "The link lets &in",
        "La&bel, shown in the list of invite links (optional; the server can read it)",
    )
}

/// Asks how long a new contact link lasts, how many people it lets send
/// a contact request, and for a label. None if the person cancels.
pub fn ask_contact_terms(parent: &Frame) -> Option<LinkTerms> {
    terms_dialog(
        parent,
        "Share a contact link",
        contact_link_terms(),
        "The link lets this many send you a contact &request",
        "La&bel, shown in the list of contact links (optional; the server can read it)",
    )
}

/// The dialog both kinds of link ask their terms with: `lets` and
/// `note` label the number of people and the label.
fn terms_dialog(
    parent: &Frame,
    title: &str,
    usual: LinkTerms,
    lets: &str,
    note: &str,
) -> Option<LinkTerms> {
    let dialog = Dialog::builder(parent, title).build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let (labels, at) = offered(&LINK_LASTS, usual.expires_in);
    let lasts = choice(&dialog, &sizer, "The link &lasts", &labels);
    lasts.set_selection(at);
    let (labels, at) = offered(&LINK_USES, usual.uses);
    let uses = choice(&dialog, &sizer, lets, &labels);
    uses.set_selection(at);
    let label = field(&dialog, &sizer, note, TextCtrlStyle::empty());
    let row = button_row(&dialog, &sizer);
    let copy = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label("&Copy link")
        .build();
    row.add(&copy, 0, SizerFlag::All, gap / 2);
    copy.set_default();
    cancel_button(&dialog, &row, "Cancel");
    finish(&dialog, sizer);
    lasts.set_focus();
    let terms = (dialog.show_modal() == ID_OK).then(|| {
        let at = |c: &Choice| c.get_selection().map_or(0, |i| i as usize);
        let label = label.get_value().trim().to_string();
        LinkTerms {
            expires_in: LINK_LASTS.get(at(&lasts)).and_then(|(s, _)| *s),
            uses: LINK_USES.get(at(&uses)).and_then(|(n, _)| *n),
            label: (!label.is_empty()).then_some(label),
        }
    });
    dialog.destroy();
    terms
}

/// What the person chose in the list of invite links.
const REVOKE_ONE: i32 = 1;
const REVOKE_ALL: i32 = 2;

/// Shows the open invite links to `channel`, as the engine listed them:
/// `lines` has a heading, then one line for each of `links`. The person
/// can revoke the selected link, or all of them.
pub fn show(app: &crate::Shared, channel: &str, links: &[TicketInfo], lines: &[String]) {
    show_links(app, Some(channel), links, lines);
}

/// Shows the account's open contact links, as the engine listed them.
/// The person can revoke the selected link, or all of them.
pub fn show_contact(app: &crate::Shared, links: &[TicketInfo], lines: &[String]) {
    show_links(app, None, links, lines);
}

/// The list both kinds of link are shown in: a channel's invite links,
/// or the account's contact links when there is no channel.
fn show_links(app: &crate::Shared, channel: Option<&str>, links: &[TicketInfo], lines: &[String]) {
    let frame = app.borrow().w.frame;
    let Some((heading, rows)) = lines.split_first() else {
        return;
    };
    if links.is_empty() || rows.len() != links.len() {
        app.borrow_mut().say(heading);
        return;
    }
    let title = match channel {
        Some(channel) => format!("Invite links to {channel}"),
        None => "Contact links".to_string(),
    };
    let dialog = Dialog::builder(&frame, &title).build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let text = StaticText::builder(&dialog).with_label(heading).build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let list = ListBox::builder(&dialog).build();
    for row in rows {
        list.append(row);
    }
    list.set_selection(0, true);
    sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, gap);
    let row = button_row(&dialog, &sizer);
    let one = button(&dialog, &row, "&Revoke");
    let all = button(&dialog, &row, "Revoke &all");
    cancel_button(&dialog, &row, "Close");
    for (pressed, code) in [(&one, REVOKE_ONE), (&all, REVOKE_ALL)] {
        pressed.on_click(move |_| dialog.end_modal(code));
    }
    finish(&dialog, sizer);
    list.set_focus();
    let chosen = dialog.show_modal();
    let selected = list.get_selection().and_then(|i| links.get(i as usize));
    dialog.destroy();
    let Some(channel) = channel else {
        match (chosen, selected) {
            (REVOKE_ONE, Some(link)) => {
                let question = format!(
                    "Revoke contact link {}? Nobody new can send you a contact request with it afterwards. Your contacts stay.",
                    link.id
                );
                if crate::confirm(&frame, &question, "Revoke contact link") {
                    app.borrow()
                        .send(Command::ContactLink(ContactLinkAct::Revoke(link.id)));
                }
            }
            (REVOKE_ONE, None) => app.borrow_mut().say("Select a link first."),
            (REVOKE_ALL, _) => {
                let question = "Revoke every contact link? Nobody new can send you a contact request with them afterwards. Your contacts stay.";
                if crate::confirm(&frame, question, "Revoke all contact links") {
                    app.borrow()
                        .send(Command::ContactLink(ContactLinkAct::RevokeAll));
                }
            }
            _ => {}
        }
        return;
    };
    match (chosen, selected) {
        (REVOKE_ONE, Some(link)) => {
            let question = format!(
                "Revoke link {} to {channel}? Nobody can join with it afterwards. Those who joined with it stay.",
                link.id
            );
            if crate::confirm(&frame, &question, "Revoke invite link") {
                app.borrow().send(Command::RevokeChannelLink {
                    channel: channel.to_string(),
                    link: link.id,
                });
            }
        }
        (REVOKE_ONE, None) => app.borrow_mut().say("Select a link first."),
        (REVOKE_ALL, _) => {
            let question = format!(
                "Revoke every invite link to {channel}? Nobody can join with them afterwards. The channel's key does not change, nobody is banned, and its members stay."
            );
            if crate::confirm(&frame, &question, "Revoke all invite links") {
                app.borrow()
                    .send(Command::RevokeChannelLinks(channel.to_string()));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_link_starts_on_seven_days_and_twenty_five_people() {
        let (labels, at) = offered(&LINK_LASTS, LinkTerms::default().expires_in);
        assert_eq!(labels, ["1 hour", "1 day", "7 days", "Does not end"]);
        assert_eq!(labels[at as usize], "7 days");
        let (labels, at) = offered(&LINK_USES, LinkTerms::default().uses);
        assert_eq!(
            labels,
            ["1 person", "5 people", "25 people", "Any number of people"]
        );
        assert_eq!(labels[at as usize], "25 people");
        // A contact link starts on seven days and one person.
        let (labels, at) = offered(&LINK_LASTS, contact_link_terms().expires_in);
        assert_eq!(labels[at as usize], "7 days");
        let (labels, at) = offered(&LINK_USES, contact_link_terms().uses);
        assert_eq!(labels[at as usize], "1 person");
    }
}
