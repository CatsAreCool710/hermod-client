//! A device that stays away from a channel for longer than the server
//! allows is taken out of its encrypted group, by a member's device that
//! saw it idle that long itself. Its own program, because it moves the
//! clock of every device in it.

#![cfg(debug_assertions)]

mod common;

use std::time::Duration;

use common::*;
use hermod_core::engine::{self, Command, Event};
use hermod_proto::Target;
use hermod_proto::due::DueRefusal;

/// The server's limit by default, and a day more.
const AWAY: i64 = 91 * 86_400;

/// Asks `client` who can hear `channel` until `ok` says the answer is
/// right, for a minute and a half at most: the server looks for rooms
/// due fresh keys every 30 seconds.
async fn hearers_until(
    client: &mut Client,
    channel: &Target,
    ok: impl Fn(&[engine::Hearer]) -> bool,
) -> Vec<engine::Hearer> {
    let mut hearers = Vec::new();
    for _ in 0..450 {
        client.send(Command::WhoCanHear(channel.clone()));
        if let Event::Audience { hearers: now, .. } =
            client.wait(|e| matches!(e, Event::Audience { .. })).await
        {
            hearers = now;
        }
        if ok(&hearers) {
            return hearers;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("{hearers:?}");
}

/// Sam goes away for longer than the server allows. Bo comes into the
/// channel after that: his device has seen Sam's keys only since, so it
/// takes nobody out when the server asks. Kim's device, back too, saw
/// Sam unchanged all that time, and takes him out when it is asked next. Bo's device does
/// not count that against Kim.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_device_is_removed_only_by_devices_that_saw_it_idle() {
    let mut server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    // Something is said, so the server asks for fresh keys in time.
    for _ in 0..100 {
        kim.send(Command::SendMessage {
            to: lobby.clone(),
            text: "hello".into(),
            reply_to: None,
        });
        let got = kim
            .wait(|e| {
                matches!(e, Event::Item { item, .. } if item.own)
                    || matches!(e, Event::Say(t) if t.ends_with("Try again in a moment."))
            })
            .await;
        if matches!(got, Event::Item { .. }) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    close(&mut sam).await;
    close(&mut kim).await;
    drop(kim);

    // Three months on, for the server and for every device here.
    hermod_e2ee::move_test_clock(AWAY);
    server.start_again_with_clock(AWAY).await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    let sam_there =
        |hearers: &[engine::Hearer]| hearers.iter().any(|h| h.address == "sam@example.org");
    hearers_until(&mut bo, &lobby, sam_there).await;
    // Kim's device comes back, after Bo's: the server asks Bo's first.
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;
    // Bo's device is asked to take out idle devices, and finds none.
    for _ in 0..450 {
        if hub
            .refused_by("Bo")
            .iter()
            .any(|(_, why)| *why == DueRefusal::NotYet)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(
        hub.refused_by("Bo")
            .iter()
            .any(|(_, why)| *why == DueRefusal::NotYet),
        "{:?}",
        hub.refused_by("Bo")
    );
    // Then Kim's is, and takes Sam out.
    hearers_until(&mut bo, &lobby, |hearers| !sam_there(hearers)).await;
    hearers_until(&mut kim, &lobby, |hearers| !sam_there(hearers)).await;
    assert!(
        !bo.earlier()
            .iter()
            .any(|said| said.contains("though nothing says")),
        "{:?}",
        bo.earlier()
    );
}
