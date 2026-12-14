//! The dialogs for a server's public list of channels, and for the
//! requests to join an invite-only channel that is on it.

use heimdall_core::engine::{Command, JoinRequestInfo, listed_line};
use heimdall_proto::ListedChannel;
use wxdragon::prelude::*;

use crate::account::{button, button_row, cancel_button, finish};

/// What the person chose in the list of public channels.
const JOIN: i32 = 1;
const ASK: i32 = 2;
const OTHER_SERVER: i32 = 3;

/// What choosing **Join** or **Ask to join** on a channel of a public
/// list does.
#[derive(Debug, PartialEq, Eq)]
enum Chosen {
    /// Join the public channel at this address.
    Join(String),
    /// Ask to join the invite-only channel at this address.
    Ask(String),
    /// Nothing, and why.
    Say(String),
}

/// The address of `name` on the list of `domain`, another server's, or
/// of this account's own server.
fn address(name: &str, domain: Option<&str>) -> String {
    match domain {
        Some(domain) => heimdall_proto::channel_address(name, domain),
        None => name.to_string(),
    }
}

fn chosen(ask: bool, channel: Option<&ListedChannel>, domain: Option<&str>) -> Chosen {
    let Some(channel) = channel else {
        return Chosen::Say("Select a channel first.".into());
    };
    let name = &channel.name;
    match (ask, channel.invite_only, channel.requests) {
        (false, false, _) => Chosen::Join(address(name, domain)),
        (false, true, true) => Chosen::Say(format!(
            "{name} is invite only. Choose Ask to join, and its Admins can let you in."
        )),
        (_, true, false) => Chosen::Say(format!(
            "{name} is invite only and takes no requests to join. You need an invitation or an invite link from a member."
        )),
        (true, false, _) => Chosen::Say(format!("{name} is a public channel: choose Join.")),
        (true, true, true) => Chosen::Ask(address(name, domain)),
    }
}

/// Shows a server's public list: this account's own server's, or that
/// of `domain`. The person can join a public channel, ask to join an
/// invite-only one, or look at another server's list.
pub fn show(app: &crate::Shared, domain: Option<&str>, channels: &[ListedChannel], more: bool) {
    let frame = app.borrow().w.frame;
    let (title, label) = match domain {
        Some(domain) => (
            format!("Public channels on {domain}"),
            format!("&Channels on the public list of {domain}"),
        ),
        None => (
            "Public channels".to_string(),
            "&Channels on your server's public list".to_string(),
        ),
    };
    let dialog = Dialog::builder(&frame, &title).build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let text = StaticText::builder(&dialog).with_label(&label).build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let list = ListBox::builder(&dialog).build();
    for channel in channels {
        list.append(&listed_line(channel));
    }
    if !channels.is_empty() {
        list.set_selection(0, true);
    }
    sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, gap);
    let note = match (channels.is_empty(), more) {
        (true, _) => "There are no channels on this list.",
        (false, true) => {
            "The server has more channels than fit in one list. Join a channel by its name to find it."
        }
        (false, false) => "",
    };
    if !note.is_empty() {
        crate::account::text(&dialog, &sizer, note);
    }
    let row = button_row(&dialog, &sizer);
    let join = button(&dialog, &row, "&Join");
    let ask = button(&dialog, &row, "&Ask to join");
    let other = button(&dialog, &row, "Another &server...");
    cancel_button(&dialog, &row, "Close");
    for (pressed, code) in [(&join, JOIN), (&ask, ASK), (&other, OTHER_SERVER)] {
        pressed.on_click(move |_| dialog.end_modal(code));
    }
    finish(&dialog, sizer);
    list.set_focus();
    let pressed = dialog.show_modal();
    let selected = list.get_selection().and_then(|i| channels.get(i as usize));
    dialog.destroy();
    match pressed {
        JOIN | ASK => match chosen(pressed == ASK, selected, domain) {
            Chosen::Join(channel) => app.borrow().send(Command::AddChannel(channel)),
            Chosen::Ask(channel) => {
                let question = format!(
                    "Ask to join {}? Its Admins see your address and that you asked. If one of them lets you in, you get an invitation.",
                    heimdall_core::engine::channel_words(&channel)
                );
                if crate::confirm(&frame, &question, "Ask to join") {
                    app.borrow().send(Command::AskToJoin(channel));
                }
            }
            Chosen::Say(text) => app.borrow_mut().say(&text),
        },
        OTHER_SERVER => {
            let question = "Which server's public list? Its domain, like example.org:";
            if let Some(domain) = crate::ask(&frame, question, "Another server") {
                app.borrow().send(Command::PublicChannels(Some(domain)));
            }
        }
        _ => {}
    }
}

/// What the person chose in the list of requests to join.
const LET_IN: i32 = 1;
const DECLINE: i32 = 2;

/// Shows who waits to join `channel`, as the engine listed them: one of
/// `lines` for each of `waiting`. One of the channel's admins lets the
/// selected person in, or declines.
pub fn requests(app: &crate::Shared, channel: &str, waiting: &[JoinRequestInfo], lines: &[String]) {
    let frame = app.borrow().w.frame;
    if waiting.is_empty() || lines.len() != waiting.len() {
        if let Some(line) = lines.first() {
            app.borrow_mut().say(line);
        }
        return;
    }
    let dialog = Dialog::builder(&frame, &format!("Requests to join {channel}")).build();
    let gap = dialog.from_dip_int(crate::GAP);
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let text = StaticText::builder(&dialog)
        .with_label(&format!("&Requests to join {channel}"))
        .build();
    sizer.add(
        &text,
        0,
        SizerFlag::Left | SizerFlag::Right | SizerFlag::Top,
        gap,
    );
    let list = ListBox::builder(&dialog).build();
    for line in lines {
        list.append(line);
    }
    list.set_selection(0, true);
    sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, gap);
    let row = button_row(&dialog, &sizer);
    let let_in = button(&dialog, &row, "&Let in");
    let decline = button(&dialog, &row, "&Decline");
    cancel_button(&dialog, &row, "Close");
    for (pressed, code) in [(&let_in, LET_IN), (&decline, DECLINE)] {
        pressed.on_click(move |_| dialog.end_modal(code));
    }
    finish(&dialog, sizer);
    list.set_focus();
    let pressed = dialog.show_modal();
    let selected = list.get_selection().and_then(|i| waiting.get(i as usize));
    dialog.destroy();
    let answer = |let_in| Command::AnswerJoinRequest {
        channel: channel.to_string(),
        who: selected.map(|s| s.address.clone()).unwrap_or_default(),
        let_in,
    };
    match (pressed, selected) {
        (LET_IN | DECLINE, None) => app.borrow_mut().say("Select a request first."),
        (LET_IN, Some(_)) => app.borrow().send(answer(true)),
        (DECLINE, Some(request)) => {
            let question = format!(
                "Decline {}'s request to join {channel}? They are told only that it was declined.",
                request.name
            );
            if crate::confirm(&frame, &question, "Decline request") {
                app.borrow().send(answer(false));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(invite_only: bool, requests: bool) -> ListedChannel {
        ListedChannel {
            local: true,
            name: "General".into(),
            description: None,
            invite_only,
            requests,
        }
    }

    #[test]
    fn join_is_for_public_channels_and_ask_for_invite_only_ones() {
        let public = listed(false, false);
        let open = listed(true, true);
        let closed = listed(true, false);
        assert_eq!(
            chosen(false, Some(&public), None),
            Chosen::Join("General".into())
        );
        assert_eq!(
            chosen(false, Some(&public), Some("example.net")),
            Chosen::Join("#General@example.net".into())
        );
        assert_eq!(
            chosen(true, Some(&open), Some("example.net")),
            Chosen::Ask("#General@example.net".into())
        );
        assert_eq!(
            chosen(true, Some(&open), None),
            Chosen::Ask("General".into())
        );
        // The other button says which one to use, and a channel that
        // takes no requests says what is needed.
        assert!(matches!(
            chosen(false, Some(&open), None),
            Chosen::Say(text) if text.contains("Choose Ask to join")
        ));
        assert!(matches!(
            chosen(true, Some(&public), None),
            Chosen::Say(text) if text.contains("choose Join")
        ));
        for ask in [false, true] {
            assert!(matches!(
                chosen(ask, Some(&closed), None),
                Chosen::Say(text) if text.contains("takes no requests to join")
            ));
            assert_eq!(
                chosen(ask, None, None),
                Chosen::Say("Select a channel first.".into())
            );
        }
    }
}
