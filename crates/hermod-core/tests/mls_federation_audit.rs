//! After a change to a room's encrypted group, the server that hosts
//! the room, the servers that follow it for their own people, and the
//! members' devices must not end up disagreeing about the group, and
//! stay that way (the audit of December 2026).
//!
//! Each test drives the engine against real servers that federate.

mod common;

use common::*;
use std::time::Duration;

use hermod_core::engine::{Command, Event, Moderate};
use hermod_core::history::ItemKind;
use hermod_proto::Target;

const ORG: &str = "example.org.hermod.test";
const NET: &str = "example.net.hermod.test";

/// A channel's address: `#Name@domain`.
fn chan(name: &str, domain: &str) -> String {
    hermod_proto::channel_address(name, domain)
}

fn at(name: &str, domain: &str) -> String {
    format!("{name}@{domain}")
}

fn write(client: &Client, to: &Target, text: &str) {
    client.send(Command::SendMessage {
        to: to.clone(),
        text: text.into(),
        reply_to: None,
    });
}

fn text_of(e: &Event) -> Option<String> {
    match e {
        Event::Item { item, .. } => match &item.kind {
            ItemKind::Text { text } => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// What a client did within `limit`, until `want` matched: whether it
/// did, and everything it said meanwhile (for the failure message).
async fn within(
    client: &mut Client,
    limit: Duration,
    want: impl Fn(&Event) -> bool,
) -> (bool, Vec<String>) {
    let until = tokio::time::Instant::now() + limit;
    let mut said = Vec::new();
    loop {
        match tokio::time::timeout_at(until, client.events.recv()).await {
            Ok(Some(e)) if want(&e) => return (true, said),
            Ok(Some(e @ Event::Lists { .. })) => client.lists = Some(e),
            Ok(Some(Event::Say(text))) => said.push(text),
            Ok(Some(_)) => {}
            _ => return (false, said),
        }
    }
}

/// A device on a follower sends a self-join while a member talks.
/// Its submission is lost just before the host restarts. The follower
/// stays up, so the device must discard that draft and open again
/// without waiting forever for a reply to the original submission.
#[tokio::test(flavor = "multi_thread")]
async fn a_join_lost_when_a_hub_restarts_is_not_waited_on_forever() {
    let mut servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let dir = tempfile::tempdir().unwrap();
    let sam_store = dir.path().join("sam.db");
    let kim_store = dir.path().join("kim.db");
    let mut sam = Client::with_keys(&servers[0], "Sam", &sam_store).await;
    let link = RogueHub::before(&servers[1]).await;
    let mut kim = Client::with_keys(&link.addr, "Kim", &kim_store).await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(here.clone())).await;

    // Sam talks, and goes on talking.
    sam.send(Command::TalkStart(here.clone()));
    sam.wait(|e| matches!(e, Event::Talking { on: true, .. }))
        .await;

    // A live talk is no longer a queue for self-joins. Lose the
    // actual submission and prove it was made before the outage.
    link.drops_changes_of(Some("Kim"));
    kim.send(Command::AddChannel(chan("lobby", ORG)));
    kim.wait_say(&format!("Added Lobby on {ORG}")).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while link.dropped() == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no self-join was dropped"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!kim.earlier().iter().any(|e| e.contains("Secured")));
    let (early, _) = within(&mut kim, Duration::from_secs(4), |e| {
        *e == Event::Secured(there.clone())
    })
    .await;
    assert!(!early, "Kim entered without an accepted self-join");

    // The hub stops and starts again. Sam's own app logs in again.
    servers[0].kill();
    link.drops_changes_of(None);
    tokio::time::sleep(Duration::from_secs(1)).await;
    servers[0].start_again().await;
    sam.send(Command::Quit);
    let _ = within(&mut sam, Duration::from_secs(30), |e| {
        matches!(e, Event::Closed(_))
    })
    .await;
    let mut sam = Client::with_keys(&servers[0], "Sam", &sam_store).await;
    sam.wait_up_to(Duration::from_secs(30), |e| {
        *e == Event::Secured(here.clone())
    })
    .await;

    // Kim's server dials the hub again and her device opens the channel
    // again by itself.
    let (back, said) = within(&mut kim, Duration::from_secs(60), |e| {
        *e == Event::Secured(there.clone())
    })
    .await;

    assert!(
        back,
        "Kim's device never came into the group in the 60 s after the hub was back; \
         it said meanwhile: {said:?}"
    );
    write(&sam, &here, "after the restart");
    kim.wait(|e| text_of(e).as_deref() == Some("after the restart"))
        .await;
}

/// The channel's owner bans someone on another server while that
/// server is down. When it comes back, the banned account's device is
/// refused, sees the ban in the rules the staff signed, and the channel
/// goes on for the rest.
#[tokio::test(flavor = "multi_thread")]
async fn a_ban_while_the_banned_accounts_server_is_down_holds_when_it_returns() {
    let mut servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let dir = tempfile::tempdir().unwrap();
    let kim_store = dir.path().join("kim.db");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut rae = Client::logged_in(&servers[0], "Rae").await;
    let mut kim = Client::with_keys(&servers[1], "Kim", &kim_store).await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(here.clone())).await;
    for (client, target, name) in [
        (&mut rae, &here, "lobby".to_string()),
        (&mut kim, &there, chan("lobby", ORG)),
    ] {
        client.send(Command::AddChannel(name));
        client.wait(|e| *e == Event::Secured(target.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;

    // Kim's server goes down; Sam bans her meanwhile.
    servers[1].kill();
    kim.send(Command::Quit);
    let _ = within(&mut kim, Duration::from_secs(30), |e| {
        matches!(e, Event::Closed(_))
    })
    .await;
    sam.wait_online("Lobby", 1).await;
    sam.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Ban(at("Kim", NET)),
    });
    // Everyone left in the group hears what Sam writes after it.
    tokio::time::sleep(Duration::from_secs(2)).await;
    write(&sam, &here, "after the ban");
    rae.wait(|e| text_of(e).as_deref() == Some("after the ban"))
        .await;

    // Her server and her device come back: she is refused, and Sam's
    // device does not count her as hearing.
    servers[1].start_again().await;
    let mut kim = Client::with_keys(&servers[1], "Kim", &kim_store).await;
    // Her device missed the rules that ban her. The hub refuses her with
    // the channel's signed state, which her device checks: the ban is
    // the staff's, not only the server's word, and the channel comes off
    // her list.
    let Event::Say(said) = kim
        .wait_up_to(Duration::from_secs(30), |e| {
            matches!(e, Event::Say(t) if t.to_lowercase().contains(&format!("not allowed in #lobby@{ORG}")))
        })
        .await
    else {
        unreachable!()
    };
    assert!(
        said.ends_with("It was taken off your channels."),
        "Kim's device did not take the ban as the staff's: {said}"
    );
    let (in_again, _) = within(&mut kim, Duration::from_secs(5), |e| {
        *e == Event::Secured(there.clone())
    })
    .await;
    assert!(!in_again, "Kim came into the group after her ban");
    sam.send(Command::WhoCanHear(here.clone()));
    let Event::Audience { hearers, .. } = sam.wait(|e| matches!(e, Event::Audience { .. })).await
    else {
        unreachable!()
    };
    assert!(
        hearers
            .iter()
            .all(|h| !h.address.to_lowercase().starts_with("kim@")),
        "{hearers:?}"
    );
}

/// A hub proposes the ban once. Both servers' members write while
/// the removal is pending and must converge on the accepted epoch.
/// Nobody is told the group split, and everyone reads everyone.
#[tokio::test(flavor = "multi_thread")]
async fn members_on_two_servers_follow_one_proposed_removal() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[1], "Bo").await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(here.clone())).await;
    for client in [&mut kim, &mut bo] {
        client.send(Command::AddChannel(chan("lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;
    kim.wait_online(&chan("Lobby", ORG), 2).await;

    sam.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Ban(at("Bo", NET)),
    });
    bo.wait_say(&format!("You are not allowed in #Lobby@{ORG}"))
        .await;

    // Messages written right away wait for the removal and then go.
    write(&sam, &here, "from sam");
    write(&kim, &there, "from kim");
    let (kim_read, kim_said) = within(&mut kim, Duration::from_secs(20), |e| {
        text_of(e).as_deref() == Some("from sam")
    })
    .await;
    let (sam_read, sam_said) = within(&mut sam, Duration::from_secs(20), |e| {
        text_of(e).as_deref() == Some("from kim")
    })
    .await;
    // Nobody hears that the group split, a while after either.
    let split = |said: &[String]| {
        said.iter()
            .any(|t| t.contains("do not see the same conversation"))
    };
    let (_, kim_later) = within(&mut kim, Duration::from_secs(8), |_| false).await;
    let (_, sam_later) = within(&mut sam, Duration::from_secs(1), |_| false).await;
    assert!(kim_read && sam_read, "kim: {kim_said:?}; sam: {sam_said:?}");
    assert!(
        !split(&kim_said) && !split(&kim_later) && !split(&sam_said) && !split(&sam_later),
        "kim: {kim_said:?} {kim_later:?}; sam: {sam_said:?} {sam_later:?}"
    );
}

/// A device writes before a change to the group reaches it: Rae joins
/// while the hub holds the change back from Sam's device. His message
/// is sealed in the epoch the group has just left, which the server
/// turns away, so that a member that change took out could not read it.
/// His device seals it again once the change reaches it, without a word:
/// everyone gets it, Rae too.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_sealed_before_a_change_reached_the_device_is_sealed_again() {
    let server = start_server().await;
    server.run(&["user", "make-admin", "Kim"], "");
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut rae = Client::logged_in(&hub.addr, "Rae").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;

    hub.holds_commits_to("Sam");
    rae.send(Command::AddChannel("lobby".into()));
    rae.wait(|e| *e == Event::Secured(lobby.clone())).await;
    let until = tokio::time::Instant::now() + Duration::from_secs(30);
    while hub.commits_held() == 0 {
        assert!(tokio::time::Instant::now() < until, "no change was held");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    write(&sam, &lobby, "welcome");
    // The server's refusal comes before the change does.
    tokio::time::sleep(Duration::from_secs(2)).await;
    hub.lets_commits_go();
    for client in [&mut kim, &mut rae] {
        client
            .wait_up_to(Duration::from_secs(30), |e| {
                text_of(e).as_deref() == Some("welcome")
            })
            .await;
    }
    let (said, _) = within(
        &mut sam,
        Duration::from_secs(2),
        |e| matches!(e, Event::Say(t) if t == hermod_proto::MESSAGE_EPOCH_LEFT),
    )
    .await;
    assert!(!said, "Sam's device passed on the server's refusal");
    assert!(
        !sam.earlier()
            .iter()
            .any(|e| e.contains("changed while you were sending")),
        "{:?}",
        sam.earlier()
    );
}

/// A change to a group that the server never answers, here a join the
/// hub drops, is given up on after a minute while nobody talks in the
/// room, and the device fetches the group again: it comes in without
/// connecting again.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_server_never_answers_is_given_up_on() {
    let server = start_server().await;
    server.run(&["user", "make-admin", "Sam"], "");
    let hub = RogueHub::before(&server).await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let lobby = Target::Channel("Lobby".into());
    sam.send(Command::CreateChannel("Lobby".into()));
    sam.wait(|e| *e == Event::Secured(lobby.clone())).await;

    hub.drops_changes_of(Some("Kim"));
    kim.send(Command::AddChannel("lobby".into()));
    let until = tokio::time::Instant::now() + Duration::from_secs(30);
    while hub.dropped() == 0 {
        assert!(
            tokio::time::Instant::now() < until,
            "Kim's device sent no change"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    hub.drops_changes_of(None);
    let (secured, said) = within(&mut kim, Duration::from_secs(90), |e| {
        *e == Event::Secured(lobby.clone())
    })
    .await;
    assert!(
        secured,
        "Kim's device still waits for an answer to its join; it said: {said:?}"
    );
    write(&sam, &lobby, "in at last");
    kim.wait(|e| text_of(e).as_deref() == Some("in at last"))
        .await;
}

/// Rae bans Bo while Kim talks. The pause ends that grant. After
/// Bo is removed, Kim presses again. The new grant lets her send
/// in the new epoch, while the change reaches Sam's device a
/// second late, as it can over federation, where audio and changes come
/// different ways. Sam's device keeps those frames and opens them once
/// the change is in: none is lost as audio it cannot decrypt.
#[tokio::test(flavor = "multi_thread")]
async fn audio_sealed_in_the_next_epoch_waits_for_the_change() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut rae = Client::logged_in(&hub.addr, "Rae").await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    let lobby = share_channel(&mut rae, &mut kim, "Lobby").await;
    for client in [&mut sam, &mut bo] {
        client.send(Command::AddChannel("lobby".into()));
        client.wait(|e| *e == Event::Secured(lobby.clone())).await;
    }
    for client in [&mut rae, &mut kim, &mut sam] {
        client.wait_online("Lobby", 3).await;
    }

    kim.send(Command::TalkStart(lobby.clone()));
    kim.wait(|e| *e == talking(true, &lobby)).await;
    sam.wait_say("Kim talking in Lobby").await;
    wait_frames_past(&sam, 0).await;
    hub.holds_commits_to("Sam");
    rae.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Ban("Bo".into()),
    });
    let until = tokio::time::Instant::now() + Duration::from_secs(20);
    while hub.commits_held() == 0 {
        assert!(
            tokio::time::Instant::now() < until,
            "Rae's device made no change"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The old permit stops. A delayed answer cannot start another
    // stream. Only a new press after the verified removal can do so.
    kim.wait_all(&[
        &|e| *e == talking(false, &lobby),
        &|e| matches!(e,Event::Say(t) if t.contains("Bo left Lobby")),
    ])
    .await;
    sam.wait_say(
        "Kim stopped: Sending is paused until the room's devices finish updating its keys.",
    )
    .await;
    kim.send(Command::TalkStop);
    let before = frames_played(&sam);
    kim.send(Command::TalkStart(lobby.clone()));
    kim.wait(|e| *e == talking(true, &lobby)).await;
    kim.say_longer(5);
    let until = tokio::time::Instant::now() + Duration::from_secs(5);
    while hub.frames_before_commit() < 5 {
        assert!(
            tokio::time::Instant::now() < until,
            "new audio did not reach the listener"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(frames_played(&sam), before, "played unverified audio");
    hub.lets_commits_go();
    sam.wait_say("Kim talking in Lobby").await;
    wait_frames_past(&sam, before + 4).await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    assert!(
        !sam.earlier()
            .iter()
            .any(|e| e.contains("Could not decrypt")),
        "{:?}",
        sam.earlier()
    );
    assert!(
        frames_played(&sam) >= before + 5,
        "Sam's device played {} of the 5 frames",
        frames_played(&sam) - before
    );
}

/// The server's group goes back, as when its owners restore a backup:
/// Kim's device was in a later epoch than the server has now. It does
/// not go back to the older group (its key store refuses), and says so,
/// once, instead of a failure to set up encryption.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_the_server_put_back_is_said_once() {
    let mut server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let kim_store = dir.path().join("kim.db");
    let lobby = Target::Channel("Lobby".into());
    let mut rae = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    share_channel(&mut rae, &mut kim, "Lobby").await;
    for client in [&mut rae, &mut kim] {
        client.send(Command::Quit);
        let _ = within(client, Duration::from_secs(30), |e| {
            matches!(e, Event::Closed(_))
        })
        .await;
    }
    server.kill();
    let before = server.database_copy();
    server.start_again().await;

    // Kim's device sees one more change: Bo joins.
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    kim.wait_online("Lobby", 1).await;
    for client in [&mut kim, &mut bo] {
        client.send(Command::Quit);
        let _ = within(client, Duration::from_secs(30), |e| {
            matches!(e, Event::Closed(_))
        })
        .await;
    }

    // The server goes back to before it.
    server.kill();
    server.restore_database(&before);
    server.start_again().await;
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    // Her device does not go back with it: its key store refuses an
    // epoch older than it has seen. It says why, once, and nothing else.
    let said = hermod_core::engine::group_went_back_text("Lobby", false);
    let (told, others) = within(
        &mut kim,
        Duration::from_secs(30),
        |e| matches!(e, Event::Say(t) if *t == said),
    )
    .await;
    assert!(told, "Kim's device said nothing of it: {others:?}");
    let (more, _) = within(&mut kim, Duration::from_secs(5), |e| {
        matches!(e, Event::Say(t) if *t == said || t.starts_with("Could not set up encryption"))
            || *e == Event::Secured(lobby.clone())
    })
    .await;
    assert!(!more, "it was said twice, or the device went back");
}
