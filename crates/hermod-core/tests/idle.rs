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
use hermod_proto::proposed::Reason;

/// The server's limit by default, and a day more.
const AWAY: i64 = 91 * 86_400;

/// Model a server that ran normally between logins. An abrupt jump
/// in the clock across a crash blocks all time-based deletions for a
/// day. Only move its last trusted wall clock, never a leaf's age.
async fn later(server: &mut Server, offset: i64) {
    use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
    server.kill();
    let path = server.config.with_file_name("hermod.db");
    let mut db = SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(path))
        .await
        .unwrap();
    let changed = sqlx::query(
        "UPDATE settings SET value=CAST(unixepoch()+? AS TEXT) WHERE key='clock_last_trusted'",
    )
    .bind(offset)
    .execute(&mut db)
    .await
    .unwrap();
    assert_eq!(changed.rows_affected(), 1);
    db.close().await.unwrap();
    engine::move_test_clock(offset);
    server.clock_offset = offset;
    server.start_again().await;
}

async fn speak(kim: &mut Client, lobby: &Target) {
    kim.send(Command::SendMessage {
        to: lobby.clone(),
        text: "hello".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Item {item,..} if item.own && item.seq > 0 && matches!(&item.kind, hermod_core::history::ItemKind::Text {text} if text=="hello"))).await;
}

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
    server.run(&["user", "make-admin", "Kim"], "");
    let hub = RogueHub::before(&server).await;
    let mut bo_response = hub.removals_of("Bo");
    let mut kim_response = hub.removals_of("Kim");
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    // The observer records the join later than the host. Both still
    // observe more than 90 days without a renewal by Sam.
    engine::move_test_clock(2);
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    speak(&mut kim, &lobby).await;
    close(&mut sam).await;
    close(&mut kim).await;
    drop(kim);

    // Both original leaves age. Kim alone comes back after two days
    // and makes a real path update, so only Sam is idle at day 91.
    const VISIT: i64 = 2 * 86_400;
    later(&mut server, VISIT).await;
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;
    {
        use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
        let mut db = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(server.config.with_file_name("hermod.db"))
                .read_only(true),
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(90), async {
            loop {
                let renewed: i64 = sqlx::query_scalar("SELECT count(*) FROM group_admissions WHERE address='kim@example.org' AND idle_since > unixepoch() + 86400").fetch_one(&mut db).await.unwrap();
                if renewed == 1 {break;}
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }).await.expect("Kim's path was not renewed");
        db.close().await.unwrap();
    }
    speak(&mut kim, &lobby).await;
    close(&mut kim).await;
    drop(kim);

    later(&mut server, AWAY).await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    let sam_there =
        |hearers: &[engine::Hearer]| hearers.iter().any(|h| h.address == "sam@example.org");
    hearers_until(&mut bo, &lobby, sam_there).await;
    // Bo alone can be nominated. Connection order among simultaneous
    // candidates is unspecified.
    // A refusal of a refresh would say nothing about Bo's judgment.
    // Observe the device-signed answer to the actual removal nomination.
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(90), bo_response.recv())
            .await
            .unwrap(),
        Some(RemovalResponse::Refused(Reason::MissingProof)),
    );
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    // Kim must commit before the room can release its output hold.
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(90), kim_response.recv())
            .await
            .unwrap(),
        Some(RemovalResponse::Submitted),
    );
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;
    // Both devices must see Sam leave.
    bo.wait_say("This device lacks the evidence to check a removal in Lobby.")
        .await;
    hearers_until(&mut bo, &lobby, |hearers| !sam_there(hearers)).await;
    hearers_until(&mut kim, &lobby, |hearers| !sam_there(hearers)).await;
    assert!(!bo.saw("missing valid backing"));
    assert!(
        !bo.earlier()
            .iter()
            .any(|said| said.contains("though nothing says")),
        "{:?}",
        bo.earlier()
    );
}
