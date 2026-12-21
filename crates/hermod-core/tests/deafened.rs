//! Missed voice messages that play by themselves, with the settings a
//! device keeps for the whole app: Deafen and voice activity. Those are
//! one set for the process, so these tests have a program of their own
//! and run one at a time, and no other test starts deafened because of
//! them.

mod common;

use common::*;
use std::time::Duration;

use hermod_core::engine::{Command, Event};
use hermod_core::history::ItemKind;
use hermod_proto::Target;

/// One test at a time, each starting not deafened and with voice
/// activity off.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn alone() -> tokio::sync::MutexGuard<'static, ()> {
    let guard = ONE_AT_A_TIME.lock().await;
    hermod_core::audio_settings::in_memory_only();
    hermod_core::audio_settings::update(|s| {
        s.deafened = false;
        s.vox = false;
    })
    .unwrap();
    guard
}

/// How many voice messages Sam's device still holds as not heard.
async fn not_heard(sam: &mut Client, from: &Target) -> usize {
    sam.send(Command::History(from.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    items
        .iter()
        .filter(|i| matches!(i.kind, ItemKind::Voice { heard: false, .. }))
        .count()
}

/// Kim and Sam as contacts, with Sam's setting on, and Sam's keys kept
/// in a file so that he can come back.
async fn kim_and_sam(server: &str, store: &std::path::Path) -> (Client, Client) {
    let mut kim = Client::logged_in(server, "Kim").await;
    let mut sam = Client::with_keys(server, "Sam", store).await;
    befriend(&mut kim, &mut sam).await;
    sam.send(Command::SetPlayMissed(true));
    sam.wait(|e| *e == Event::PlayMissed(true)).await;
    (kim, sam)
}

fn missed(of: &Target, n: u32) -> impl Fn(&Event) -> bool + use<> {
    let of = of.clone();
    move |e: &Event| matches!(e, Event::Missed(counts) if *counts == vec![(of.clone(), n)])
}

/// A device that is deafened plays no missed voice message by itself:
/// they wait until it hears again and its person asks for them.
#[tokio::test(flavor = "multi_thread")]
async fn a_deafened_device_plays_no_missed_voice_message_by_itself() {
    let _alone = alone().await;
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let (mut kim, mut sam) = kim_and_sam(&server, &store).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());

    sam.send(Command::SetDeafened(true));
    sam.wait(|e| *e == Event::Deafened(true)).await;
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    // Deafen is this device's, and holds when the app starts again.
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait(missed(&to_kim, 1)).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
    // Hearing again starts no run: he did not just come back. Asked
    // for, it plays.
    sam.send(Command::SetDeafened(false));
    sam.wait(|e| *e == Event::Deafened(false)).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
    assert_eq!(not_heard(&mut sam, &to_kim).await, 1);
    sam.send(Command::PlayMissed(to_kim.clone()));
    sam.wait(|e| plays_from(e, "kim")).await;
    sam.wait(|e| *e == Event::Missed(Vec::new())).await;
}

/// Deafening a device while a run plays ends the run. What it did not
/// play to the end stays missed.
#[tokio::test(flavor = "multi_thread")]
async fn deafening_ends_the_run_of_missed_voice_messages() {
    let _alone = alone().await;
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let (mut kim, mut sam) = kim_and_sam(&server, &store).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());

    close(&mut sam).await;
    leave_long_voice(&mut kim, &to_sam).await;
    leave_voice(&mut kim, &to_sam).await;
    // Both server acknowledgments must have been observed before reconnect.
    kim.send(Command::History(to_sam.clone()));
    let Event::History { items, .. } = kim
        .wait(|e| {
            assert!(
                !matches!(e, Event::Item { conversation, item, .. }
            if conversation == &to_sam && item.own && item.seq > 0
                && matches!(item.kind, ItemKind::Voice { .. })),
                "left a stored turn unconfirmed"
            );
            matches!(e, Event::History { .. })
        })
        .await
    else {
        unreachable!()
    };
    let turns: Vec<_> = items
        .iter()
        .filter(|item| item.own && matches!(item.kind, ItemKind::Voice { .. }))
        .map(|item| item.seq)
        .collect();
    assert_eq!(turns.len(), 2);
    assert!(turns[0] > 0 && turns[1] > turns[0]);
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait(missed(&to_kim, 2)).await;
    sam.wait(|e| plays_from(e, "kim")).await;
    wait_frames_past(&sam, 0).await;
    sam.send(Command::SetDeafened(true));
    sam.wait(|e| *e == Event::Deafened(true)).await;
    // The first turn has a long tail. Count frames already handed to the
    // speaker separately, and identify the second by its server sequence.
    let at_deafen = frames_played(&sam);
    sam.send(Command::History(to_kim.clone()));
    let Event::History { items, .. } = sam
        .wait(|e| {
            assert!(!plays_from(e, "kim"), "a second turn started");
            matches!(e, Event::History { .. })
        })
        .await
    else {
        unreachable!()
    };
    let missed: Vec<_> = items
        .iter()
        .filter(|i| matches!(i.kind, ItemKind::Voice { heard: false, .. }))
        .map(|i| i.seq)
        .collect();
    assert_eq!(missed, turns, "the interrupted turn and its successor");
    assert_eq!(frames_played(&sam), at_deafen);
    assert_eq!(
        sam.played()
            .iter()
            .filter(|s| s.starts_with("start"))
            .count(),
        1
    );
    sam.send(Command::SetDeafened(false));
    sam.wait(|e| *e == Event::Deafened(false)).await;
}

/// With voice activity on, speaking is talking: it ends the run as the
/// push-to-talk key does.
#[tokio::test(flavor = "multi_thread")]
async fn speaking_with_voice_activity_on_ends_the_run_of_missed_voice_messages() {
    let _alone = alone().await;
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let (mut kim, mut sam) = kim_and_sam(&server, &store).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());

    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.send(Command::Select(Some(to_kim.clone())));
    sam.send(Command::SetVox(true));
    sam.wait(|e| matches!(e, Event::Vox(true))).await;
    sam.wait(missed(&to_kim, 2)).await;
    sam.wait_say("Downloading the voice message.").await;
    sam.send(Command::VoiceHeard(true));
    sam.wait(|e| {
        assert!(!plays_from(e, "kim"), "it played on: {e:?}");
        *e == talking(true, &to_kim)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    sam.send(Command::VoiceHeard(false));
    sam.wait(|e| {
        assert!(!plays_from(e, "kim"), "it played on: {e:?}");
        *e == talking(false, &to_kim)
    })
    .await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
    assert_eq!(not_heard(&mut sam, &to_kim).await, 2);
    sam.send(Command::SetVox(false));
    sam.wait(|e| matches!(e, Event::Vox(false))).await;
}
