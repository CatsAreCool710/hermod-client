//! From the audit of December 2026 of `feat/channel-ownership` (O1): what
//! leaving a channel means is worked out from this device's own view of
//! the channel's encrypted group, which is empty while the device is not
//! in it. Such a device does not count the members, nor take itself for
//! the last.

mod common;

use common::*;
use std::time::Duration;

use hermod_core::engine::{self, Command, Event};
use hermod_proto::Target;

/// Waits up to `limit` for an event `want` takes: whether one came.
async fn within(client: &mut Client, limit: Duration, want: impl Fn(&Event) -> bool) -> bool {
    let until = tokio::time::Instant::now() + limit;
    loop {
        match tokio::time::timeout_at(until, client.events.recv()).await {
            Ok(Some(e)) if want(&e) => return true,
            Ok(Some(e @ Event::Lists { .. })) => client.lists = Some(e),
            Ok(Some(_)) => {}
            _ => return false,
        }
    }
}

async fn accept_invitation(client: &mut Client, channel: &str) {
    let event = client
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if waiting.iter().any(|i| i.channel == channel)))
        .await;
    let Event::Invitations { waiting, .. } = event else {
        unreachable!()
    };
    let id = waiting
        .iter()
        .find(|i| i.channel == channel)
        .unwrap()
        .id
        .clone();
    client.send(Command::AcceptInvitation(id));
}

/// Kim made the invite-only channel Den; Sam is in it. Kim logs in on a
/// second device, which cannot come into the group: its server hands it
/// an empty tree, as a server does for a group that grew past what it
/// keeps (the hub here only stands in for one). That device sees nobody
/// in the group.
///
/// It asks Kim to hand Den over, or delete it, saying it cannot tell who
/// is in it, and never deletes Den for Sam as if Kim were its last
/// member. Remove, as for a channel she is the last of, leaves nothing.
#[tokio::test(flavor = "multi_thread")]
async fn an_owner_whose_device_is_not_in_the_group_is_not_its_last_member() {
    let server = start_server().await;
    let rogue = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    ask_until_looked_up(
        &mut kim,
        || Command::InviteToChannel {
            channel: "Den".into(),
            who: "Sam".into(),
        },
        "Invited Sam to Den",
    )
    .await;
    accept_invitation(&mut sam, "Den").await;
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.wait_online("Den", 1).await;

    // Kim's second device.
    rogue.keeps_trees_from("Kim");
    let mut phone = Client::start(&rogue.addr, "Kim", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_up_to(LOGIN_WAIT, |e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    kim.wait(|e| *e == Event::LinkRequested).await;
    kim.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone
        .wait_say(
            "Could not set up encryption for Den: it has grown too large for anyone new to join.",
        )
        .await;
    phone.send(Command::Leaving("Den".into()));
    let Event::Leaving(info) = phone.wait(|e| matches!(e, Event::Leaving(_))).await else {
        unreachable!()
    };
    // What its user is then offered to do: leaving, as asked, deletes
    // the channel for everyone.
    let mut deleted = false;
    if info.kind == engine::LeaveKind::LastPrivate {
        phone.send(Command::Remove(den.clone()));
        let until = tokio::time::Instant::now() + Duration::from_secs(10);
        while let Ok(Some(e)) = tokio::time::timeout_at(until, sam.events.recv()).await {
            if matches!(&e, Event::Say(t) if t == "Den was deleted.") {
                deleted = true;
                break;
            }
        }
    }
    assert_eq!(
        info.kind,
        engine::LeaveKind::HandOver,
        "asked: {:?}; members seen: {:?}; Den deleted for Sam after leaving: {deleted}",
        info.question,
        info.members
    );
    assert!(info.members.is_empty(), "{:?}", info.members);
    assert!(
        info.question.contains("cannot tell who else is in it"),
        "{}",
        info.question
    );
    // Leaving straight away is not taken as deleting it either.
    phone.send(Command::Remove(den.clone()));
    let deleted = within(
        &mut sam,
        Duration::from_secs(5),
        |e| matches!(e, Event::Say(t) if t == "Den was deleted."),
    )
    .await;
    assert!(!deleted, "Den was deleted for Sam");
}

/// A member who is not an Owner, on a device that is not in the group, is
/// asked only whether to leave, and is not told the channel was deleted
/// with them: others may well be in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_whose_device_is_not_in_the_group_just_leaves() {
    let server = start_server().await;
    let rogue = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    ask_until_looked_up(
        &mut kim,
        || Command::InviteToChannel {
            channel: "Den".into(),
            who: "Sam".into(),
        },
        "Invited Sam to Den",
    )
    .await;
    accept_invitation(&mut sam, "Den").await;
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.wait_online("Den", 1).await;

    // Sam's second device cannot come into the group.
    rogue.keeps_trees_from("Sam");
    let mut tablet = Client::start(&rogue.addr, "Sam", PASSWORD);
    let Event::NeedsLink { code } = tablet
        .wait_up_to(LOGIN_WAIT, |e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    sam.wait(|e| *e == Event::LinkRequested).await;
    sam.send(Command::LinkDevice(code));
    tablet.wait(|e| *e == Event::Linked).await;
    tablet
        .wait_say(
            "Could not set up encryption for Den: it has grown too large for anyone new to join.",
        )
        .await;
    tablet.send(Command::Leaving("Den".into()));
    let Event::Leaving(info) = tablet.wait(|e| matches!(e, Event::Leaving(_))).await else {
        unreachable!()
    };
    assert_eq!(info.kind, engine::LeaveKind::Leave, "{}", info.question);
    tablet.send(Command::Remove(den.clone()));
    let said = tablet
        .wait(|e| matches!(e, Event::Say(t) if t.starts_with("Left Den")))
        .await;
    assert_eq!(
        said,
        Event::Say("Left Den. To rejoin, you need a new invite.".into())
    );
    let deleted = within(
        &mut kim,
        Duration::from_secs(5),
        |e| matches!(e, Event::Say(t) if t == "Den was deleted."),
    )
    .await;
    assert!(!deleted, "Den was deleted for Kim");
}
