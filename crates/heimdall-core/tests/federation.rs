//! Drives the client engine against two or three real servers that
//! federate: people on one add, block, turn away, write to and talk
//! with people on the others.

mod common;

use common::*;
use std::time::Duration;

use heimdall_core::engine::{Command, Event, InvitesFrom, Moderate};
use heimdall_core::history::ItemKind;
use heimdall_proto::{BlockTarget, Target};

const ORG: &str = "example.org.heimdall.test";
const NET: &str = "example.net.heimdall.test";
const EDU: &str = "example.edu.heimdall.test";

fn at(name: &str, domain: &str) -> String {
    format!("{name}@{domain}")
}

/// Waits until the contact requests waiting are from exactly `from`.
async fn wait_requests(client: &mut Client, from: &[String]) {
    client
        .wait(|e| {
            matches!(e, Event::ContactRequests { waiting }
                if waiting.iter().map(|r| r.address.clone()).collect::<Vec<_>>() == from)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn people_on_two_servers_add_each_other() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    // Another Kim, on Sam's server.
    let _near = Client::logged_in(&servers[0], "Kim").await;

    // Sam adds Kim by her whole address, however he spells it.
    sam.send(Command::AddContact(at("kim", NET).to_uppercase()));
    sam.wait_say(&format!(
        "Added Kim@{NET}. You can talk once they accept your contact request."
    ))
    .await;
    let (_, contacts) = sam
        .wait_lists(|_, contacts| contacts.iter().any(|c| c.name == at("Kim", NET)))
        .await;
    let listed = contacts.iter().find(|c| c.name == at("Kim", NET)).unwrap();
    assert_eq!(listed.address, at("Kim", NET));
    assert!(!listed.mutual);

    // Kim hears who asks, with where they are, and accepts.
    kim.wait_say(&format!("Sam@{ORG} wants to add you as a contact"))
        .await;
    wait_requests(&mut kim, &[at("Sam", ORG)]).await;
    kim.send(Command::AddContact(at("Sam", ORG)));
    kim.wait_say(&format!("Added Sam@{ORG}. You can talk to each other now."))
        .await;
    wait_requests(&mut kim, &[]).await;
    kim.wait_lists(|_, contacts| contacts.iter().any(|c| c.address == at("Sam", ORG)))
        .await;

    // Each sees the same safety words for the two accounts, by address.
    sam.send(Command::SafetyWords(at("kim", NET)));
    let Event::SafetyWords { words, .. } =
        sam.wait(|e| matches!(e, Event::SafetyWords { .. })).await
    else {
        unreachable!()
    };
    kim.send(Command::SafetyWords(at("sam", ORG)));
    let Event::SafetyWords { words: kims, .. } =
        kim.wait(|e| matches!(e, Event::SafetyWords { .. })).await
    else {
        unreachable!()
    };
    let plain = |rows: &[heimdall_core::engine::SafetyRow]| -> Vec<(String, Vec<String>)> {
        rows.iter()
            .map(|r| (r.address.clone(), r.words.clone()))
            .collect()
    };
    assert_eq!(plain(&words), plain(&kims));
    let mut addresses: Vec<&str> = words.iter().map(|r| r.address.as_str()).collect();
    addresses.sort();
    assert_eq!(addresses, [at("kim", NET), at("sam", ORG)]);

    // Kim on Sam's own server is someone else.
    sam.send(Command::AddContact("Kim".into()));
    sam.wait_say(&format!("Added Kim@{ORG}.")).await;
    let (_, contacts) = sam
        .wait_lists(|_, contacts| contacts.iter().any(|c| c.name == "Kim"))
        .await;
    assert!(contacts.iter().any(|c| c.name == at("Kim", NET)));

    // Nobody by that name there; and a server that does not answer.
    sam.send(Command::AddContact(at("nobody", NET)));
    sam.wait_say(&format!("There is no account called nobody@{NET}."))
        .await;
    sam.send(Command::AddContact(at("kim", UNREACHABLE)));
    sam.wait_say(&format!(
        "You can't add kim@{UNREACHABLE}: {UNREACHABLE} could not be reached. Try again later."
    ))
    .await;
    sam.send(Command::AddContact("kim@not a domain".into()));
    sam.wait_say("is not a server's domain").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn servers_that_do_not_talk_say_which_side_refuses() {
    let servers = start_federated(&[ORG, NET], |domain| {
        if domain == ORG {
            format!("block = [\"{NET}\"]")
        } else {
            String::new()
        }
    })
    .await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;

    sam.send(Command::AddContact(at("Kim", NET)));
    sam.wait_say(&format!(
        "You can't add kim@{NET}: your server does not talk to {NET}."
    ))
    .await;
    kim.send(Command::AddContact(at("Sam", ORG)));
    kim.wait_say(&format!(
        "You can't add sam@{ORG}: {ORG} does not talk to your server."
    ))
    .await;
    // Nothing was added on either side.
    for client in [&mut sam, &mut kim] {
        let (_, contacts) = client.wait_lists(|_, _| true).await;
        assert_eq!(contacts.len(), 1, "only Echo: {contacts:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn blocked_and_unwanted_senders_are_dropped_and_not_told() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let bo = Client::logged_in(&servers[0], "Bo").await;
    let mut root = Client::logged_in(&servers[0], "Root").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut near = Client::logged_in(&servers[1], "Sam").await;

    // Kim blocks Sam on the other server: he is told nothing of it.
    kim.send(Command::Block(BlockTarget::Person(at("SAM", ORG))));
    kim.wait_say(&format!("Blocked sam@{ORG}.")).await;
    kim.wait(|e| {
        matches!(e, Event::Blocked { people, domains }
            if *people == [at("sam", ORG)] && domains.is_empty())
    })
    .await;
    sam.send(Command::AddContact(at("Kim", NET)));
    sam.wait_say(&format!("Added Kim@{NET}.")).await;
    // Bo, who is not blocked, gets through; Sam's request never shows.
    bo.send(Command::AddContact(at("Kim", NET)));
    wait_requests(&mut kim, &[at("Bo", ORG)]).await;

    // Blocking the whole server drops what waits from it.
    kim.send(Command::Block(BlockTarget::Domain(ORG.to_uppercase())));
    kim.wait_say(&format!("Blocked everyone at {ORG}.")).await;
    wait_requests(&mut kim, &[]).await;
    kim.send(Command::ListBlocked);
    kim.wait_say(&format!("You block sam@{ORG}, everyone at {ORG}."))
        .await;
    // Her own server, and herself, cannot be blocked.
    kim.send(Command::Block(BlockTarget::Domain(NET.into())));
    kim.wait_say("You cannot block your own server.").await;
    kim.send(Command::Block(BlockTarget::Person("Kim".into())));
    kim.wait_say("That is you.").await;

    // Unblocked again, both ways.
    kim.send(Command::Unblock(BlockTarget::Domain(ORG.into())));
    kim.send(Command::Unblock(BlockTarget::Person(at("sam", ORG))));
    kim.wait(|e| {
        matches!(e, Event::Blocked { people, domains } if people.is_empty() && domains.is_empty())
    })
    .await;

    // Taking requests only from her own server: Root, on the other, is
    // dropped; Sam on hers gets through.
    kim.send(Command::SetInvitesFrom(InvitesFrom::Server));
    kim.wait(|e| {
        matches!(
            e,
            Event::Invitations {
                from: InvitesFrom::Server,
                ..
            }
        )
    })
    .await;
    root.send(Command::AddContact(at("Kim", NET)));
    root.wait_say(&format!("Added Kim@{NET}.")).await;
    near.send(Command::AddContact("Kim".into()));
    wait_requests(&mut kim, &[at("Sam", NET)]).await;

    // Only from contacts: no contact request reaches her at all, and
    // channel invites only from contacts, such as Sam on her server now.
    kim.send(Command::AddContact(at("Sam", NET)));
    wait_requests(&mut kim, &[]).await;
    near.wait_lists(|_, contacts| contacts.iter().any(|c| c.name == "Kim" && c.mutual))
        .await;
    kim.send(Command::SetInvitesFrom(InvitesFrom::Contacts));
    kim.wait_say("only from your contacts").await;
    let mut ana = Client::logged_in(&servers[1], "Bo").await;
    ana.send(Command::AddContact("Kim".into()));
    ana.wait_say(&format!("Added Kim@{NET}.")).await;
    near.send(Command::CreateChannel("Garden".into()));
    near.wait_say("Created Garden").await;
    near.send(Command::InviteToChannel {
        channel: "Garden".into(),
        who: "Kim".into(),
    });
    // Notes are looked at in the order they came: Bo's was dropped by
    // the time Sam's invite shows.
    kim.wait_say("Sam invites you to Garden.").await;
    kim.wait(|e| matches!(e, Event::Invitations { waiting, .. } if waiting.len() == 1))
        .await;

    // Anyone again: the next request shows, and it is the only one.
    kim.send(Command::SetInvitesFrom(InvitesFrom::Anyone));
    kim.wait_say("from anyone").await;
    sam.send(Command::Remove(heimdall_proto::Target::Contact(at(
        "Kim", NET,
    ))));
    sam.send(Command::AddContact(at("Kim", NET)));
    wait_requests(&mut kim, &[at("Sam", ORG)]).await;

    // An invite to a channel on the other server, from someone who is
    // not a contact, says so and names where the channel is.
    sam.send(Command::CreateChannel("Lobby".into()));
    sam.wait_say("Created Lobby").await;
    sam.send(Command::InviteToChannel {
        channel: "Lobby".into(),
        who: at("Kim", NET),
    });
    kim.wait_say(&format!(
        "Invitation from Sam@{ORG}, who is not a contact, to Lobby on {ORG}. Join, decline or block it in Invites and requests."
    ))
    .await;
    let Event::Invitations { waiting, .. } = kim
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if waiting.len() == 2))
        .await
    else {
        unreachable!()
    };
    let invite = waiting.iter().find(|i| !i.contact).unwrap();
    assert_eq!(invite.from, format!("Sam ({ORG})"));
    assert_eq!(invite.address, at("Sam", ORG));
    assert!(!invite.private);
    // Blocking him takes his request and his invite away together.
    kim.send(Command::Block(BlockTarget::Person(at("Sam", ORG))));
    wait_requests(&mut kim, &[]).await;
    kim.send(Command::AcceptInvitation(invite.id.clone()));
    kim.wait_say("That invite is no longer waiting.").await;
    // Unblocked, he invites her again, and she joins the channel where
    // it is.
    kim.send(Command::Unblock(BlockTarget::Person(at("Sam", ORG))));
    kim.wait(|e| matches!(e, Event::Blocked { people, .. } if people.is_empty()))
        .await;
    sam.send(Command::InviteToChannel {
        channel: "Lobby".into(),
        who: at("Kim", NET),
    });
    let Event::Invitations { waiting, .. } = kim
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if waiting.iter().any(|i| !i.contact)))
        .await
    else {
        unreachable!()
    };
    let invite = waiting.iter().find(|i| !i.contact).unwrap();
    kim.send(Command::AcceptInvitation(invite.id.clone()));
    kim.wait_say(&format!("Joined Lobby on {ORG}.")).await;
    kim.wait(|e| *e == Event::Secured(Target::Channel(at("Lobby", ORG))))
        .await;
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

/// The next message that comes live, with who it is from.
async fn next_message(client: &mut Client) -> (Target, String, String) {
    let got = client
        .wait(|e| {
            matches!(e, Event::Item { live: true, item, .. } if !item.own) && text_of(e).is_some()
        })
        .await;
    let text = text_of(&got).unwrap();
    let Event::Item {
        conversation, item, ..
    } = got
    else {
        unreachable!()
    };
    (conversation, item.from, text)
}

fn write(client: &Client, to: &Target, text: &str) {
    client.send(Command::SendMessage {
        to: to.clone(),
        text: text.into(),
        reply_to: None,
    });
}

/// The texts in a conversation's history on this device, oldest first.
async fn texts(client: &mut Client, of: &Target) -> Vec<String> {
    client.send(Command::History(of.clone()));
    let Event::History { items, .. } = client.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    items
        .iter()
        .filter_map(|i| match &i.kind {
            ItemKind::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Sam, on the first server, adds Kim, on the second, and she accepts:
/// the first server hosts their conversation. Returns how each names
/// the other.
async fn befriend_across(sam: &mut Client, kim: &mut Client) -> (Target, Target) {
    sam.send(Command::AddContact(at("Kim", NET)));
    kim.wait_say(&format!("Sam@{ORG} wants to add you as a contact"))
        .await;
    kim.send(Command::AddContact(at("Sam", ORG)));
    sam.wait_lists(|_, contacts| {
        contacts
            .iter()
            .any(|c| c.name == at("Kim", NET) && c.mutual && c.online)
    })
    .await;
    kim.wait_lists(|_, contacts| {
        contacts
            .iter()
            .any(|c| c.name == at("Sam", ORG) && c.mutual && c.online)
    })
    .await;
    (
        Target::Contact(at("Kim", NET)),
        Target::Contact(at("Sam", ORG)),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn people_on_two_servers_write_to_each_other_and_catch_up() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::with_keys(&servers[1], "Kim", &store).await;
    let (to_kim, to_sam) = befriend_across(&mut sam, &mut kim).await;

    // Each way, with who wrote it by their whole address.
    write(&sam, &to_kim, "on my way");
    assert_eq!(
        next_message(&mut kim).await,
        (to_sam.clone(), at("sam", ORG), "on my way".into())
    );
    write(&kim, &to_sam, "see you there");
    assert_eq!(
        next_message(&mut sam).await,
        (to_kim.clone(), at("kim", NET), "see you there".into())
    );
    // A nudge crosses too.
    kim.send(Command::Nudge(to_sam.clone()));
    sam.wait_say("nudged you").await;

    // Kim is away while Sam writes. Her own server keeps it for her, and
    // her device catches up from there.
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    write(&sam, &to_kim, "where are you");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut kim = Client::with_keys(&servers[1], "Kim", &store).await;
    kim.wait_say("1 new message in").await;
    assert_eq!(
        texts(&mut kim, &to_sam).await,
        ["on my way", "see you there", "where are you"]
    );

    // Sam deletes it for everyone: Kim's device drops it, and so did her
    // server.
    sam.send(Command::History(to_kim.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let mine = items
        .iter()
        .find(|i| i.own && i.seq > 0 && i.line().ends_with("where are you"))
        .expect("Sam's own, numbered by the server");
    sam.send(Command::DeleteItem {
        conversation: to_kim.clone(),
        id: mine.id,
        everywhere: true,
    });
    kim.wait(|e| matches!(e, Event::ItemRemoved { conversation, .. } if *conversation == to_sam))
        .await;
    assert_eq!(
        texts(&mut kim, &to_sam).await,
        ["on my way", "see you there"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_on_another_server() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[1], "Bo").await;
    sam.send(Command::CreateChannel("Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;

    // A channel is made on its maker's own server, and joined anywhere.
    kim.send(Command::CreateChannel(at("Den", ORG)));
    kim.wait_say("You can make channels on your own server only.")
        .await;
    kim.send(Command::AddChannel(at("nothing", ORG)));
    kim.wait_say(&format!("There is no channel called nothing@{ORG}."))
        .await;
    kim.send(Command::AddChannel(at("lobby", ORG)));
    kim.wait_say(&format!(
        "Added Lobby on {ORG}. Channels are public: your server and {ORG} can see who is in them."
    ))
    .await;
    let there = Target::Channel(at("Lobby", ORG));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    kim.wait_online(&at("Lobby", ORG), 1).await;
    sam.wait_online("Lobby", 1).await;
    // It reads with its server in the list.
    let (channels, _) = kim.wait_lists(|channels, _| !channels.is_empty()).await;
    let label = heimdall_core::commands::Item::Channel(channels[0].clone()).label();
    assert!(
        label.starts_with(&format!("Lobby on {ORG}: channel")),
        "{label}"
    );

    let here = Target::Channel("Lobby".into());
    write(&kim, &there, "hello from afar");
    assert_eq!(
        next_message(&mut sam).await,
        (here.clone(), at("kim", NET), "hello from afar".into())
    );
    write(&sam, &here, "welcome");
    assert_eq!(
        next_message(&mut kim).await,
        (there.clone(), at("sam", ORG), "welcome".into())
    );

    // A link to it names its server, whoever makes the link, and brings
    // someone else on the second server in.
    kim.send(Command::ChannelLink(at("Lobby", ORG)));
    let Event::ChannelLink { link, private, .. } =
        kim.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    assert!(!private);
    assert!(link.contains(ORG), "{link}");
    bo.send(Command::JoinLink(link));
    bo.wait_say(&format!("Joined Lobby on {ORG}.")).await;
    bo.wait(|e| *e == Event::Secured(there.clone())).await;
    bo.wait_online(&at("Lobby", ORG), 2).await;
    // One copy reaches the second server for both of its people.
    write(&sam, &here, "two of you now");
    for client in [&mut kim, &mut bo] {
        assert_eq!(
            next_message(client).await,
            (there.clone(), at("sam", ORG), "two of you now".into())
        );
    }

    // The channel's owner bans Kim by her address: its server shuts her
    // out, and the signed rules take the channel off her list.
    sam.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Ban(at("Kim", NET)),
    });
    kim.wait_say(&format!("You are not allowed in Lobby@{ORG}: banned"))
        .await;
    kim.wait_lists(|channels, _| channels.is_empty()).await;
    // Bo stays.
    write(&sam, &here, "still here");
    assert_eq!(next_message(&mut bo).await.2, "still here");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_hosts_a_conversation_goes_away_and_comes_back() {
    let mut servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut sam = Client::with_keys(&servers[0], "Sam", &store).await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let (to_kim, to_sam) = befriend_across(&mut sam, &mut kim).await;
    write(&sam, &to_kim, "before");
    assert_eq!(next_message(&mut kim).await.2, "before");

    // The first server hosts the conversation, and stops.
    servers[0].kill();
    kim.wait_say(&format!(
        "Can't reach {ORG}. Sam ({ORG}) will come back when it does."
    ))
    .await;
    assert!(kim.played().iter().any(|p| p == "tone ConnectionLost"));
    let (_, contacts) = kim
        .wait_lists(|_, contacts| contacts.iter().any(|c| c.unreachable))
        .await;
    let sam_there = contacts.iter().find(|c| c.unreachable).unwrap();
    let label = heimdall_core::commands::Item::Contact(sam_there.clone()).label();
    assert!(label.contains("contact, cannot be reached"), "{label}");
    // A message written meanwhile waits on the device, and reads so in
    // the history. Talking is refused, and the app says why.
    write(&kim, &to_sam, "anyone there");
    let waits = kim
        .wait(|e| text_of(e).as_deref() == Some("anyone there"))
        .await;
    let Event::Item { item, live, .. } = waits else {
        unreachable!()
    };
    assert!(!live);
    assert_eq!(item.unsent, Some(heimdall_core::history::Unsent::Waiting));
    assert!(
        item.line().contains(", waiting to send: anyone there"),
        "{}",
        item.line()
    );
    kim.wait_say(&format!(
        "Waiting to send to Sam ({ORG}): {ORG} is not answering."
    ))
    .await;
    kim.send(Command::TalkStart(to_sam.clone()));
    kim.wait_say(&format!(
        "Can't talk in Sam ({ORG}): {ORG} is not answering."
    ))
    .await;

    // It comes back: the conversation opens again by itself.
    servers[0].start_again().await;
    kim.wait_up_to(
        Duration::from_secs(90),
        |e| matches!(e, Event::Say(t) if *t == format!("Sam ({ORG}) is back.")),
    )
    .await;
    // What waited goes by itself, and no longer reads as waiting.
    let went = kim
        .wait(|e| text_of(e).as_deref() == Some("anyone there"))
        .await;
    assert!(matches!(went, Event::Item { item, .. } if item.unsent.is_none()));
    kim.wait_say(&format!("Sent your waiting message to Sam ({ORG})."))
        .await;
    assert!(kim.played().iter().any(|p| p == "tone MessageSent"));
    sam.send(Command::Quit);
    sam.wait(|e| matches!(e, Event::Closed(_))).await;
    let mut sam = Client::with_keys(&servers[0], "Sam", &store).await;
    sam.wait(|e| text_of(e).as_deref() == Some("anyone there"))
        .await;
    kim.wait_lists(|_, contacts| contacts.iter().any(|c| c.online && !c.unreachable))
        .await;
    sam.wait_lists(|_, contacts| contacts.iter().any(|c| c.online))
        .await;
    write(&kim, &to_sam, "there you are");
    assert_eq!(next_message(&mut sam).await.2, "there you are");
}

/// Whether `client` played the first frames of a turn.
fn heard_frames(client: &Client) -> bool {
    let played = client.played();
    ["frame 1", "frame 2", "frame 3"]
        .iter()
        .all(|frame| played.iter().any(|p| p == frame))
}

#[tokio::test(flavor = "multi_thread")]
async fn people_on_two_servers_talk_to_each_other() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let (to_kim, to_sam) = befriend_across(&mut sam, &mut kim).await;

    // Sam talks: Kim hears who, with where he is, and his voice.
    sam.send(Command::TalkStart(to_kim.clone()));
    sam.wait(|e| matches!(e, Event::Talking { on: true, .. }))
        .await;
    kim.wait_say(&format!("Sam from {ORG} talking to you."))
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    sam.send(Command::TalkStop);
    kim.wait_say("done").await;
    assert!(heard_frames(&kim), "{:?}", kim.played());
    // His server was said the first time. After that he is just Sam,
    // unless Kim asks to hear it always.
    for (always, said) in [
        (false, "Sam talking to you.".to_string()),
        (true, format!("Sam from {ORG} talking to you.")),
    ] {
        kim.send(Command::SayServers(always));
        sam.send(Command::TalkStart(to_kim.clone()));
        let heard = kim
            .wait(|e| matches!(e, Event::Say(t) if t.contains("talking to you")))
            .await;
        assert_eq!(heard, Event::Say(said));
        sam.send(Command::TalkStop);
        kim.wait_say("done").await;
    }

    // And back. Kim's conversation is on Sam's server: her floor is
    // given there.
    kim.send(Command::TalkStart(to_sam.clone()));
    kim.wait(|e| matches!(e, Event::Talking { on: true, .. }))
        .await;
    sam.wait_say(&format!("Kim from {NET} talking to you."))
        .await;
    // While she talks, he cannot.
    sam.send(Command::TalkStart(to_kim.clone()));
    sam.wait_say("is talking. Wait for them to finish.").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    sam.wait_say("done").await;
    assert!(heard_frames(&sam), "{:?}", sam.played());
}

#[tokio::test(flavor = "multi_thread")]
async fn people_on_three_servers_talk_in_a_channel() {
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    sam.send(Command::CreateChannel("Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(at("Lobby", ORG));
    for client in [&mut kim, &mut bo] {
        client.send(Command::AddChannel(at("Lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;
    kim.wait_online(&at("Lobby", ORG), 2).await;
    bo.wait_online(&at("Lobby", ORG), 2).await;

    // Kim, on the second server, talks: the channel's own server and
    // the third hear her.
    kim.send(Command::TalkStart(there.clone()));
    kim.wait(|e| matches!(e, Event::Talking { on: true, .. }))
        .await;
    sam.wait_say(&format!("Kim from {NET} talking in Lobby."))
        .await;
    bo.wait_say(&format!("Kim from {NET} talking in Lobby on {ORG}."))
        .await;
    // While she talks, nobody else can, wherever they are.
    bo.send(Command::TalkStart(there.clone()));
    bo.wait_say("is talking. Wait for them to finish.").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    sam.wait_say("done").await;
    bo.wait_say("done").await;
    assert!(heard_frames(&sam), "{:?}", sam.played());
    assert!(heard_frames(&bo), "{:?}", bo.played());

    // Sam, on the channel's server, talks: both other servers hear.
    sam.send(Command::TalkStart(here.clone()));
    kim.wait_say(&format!("Sam from {ORG} talking in Lobby on {ORG}."))
        .await;
    bo.wait_say(&format!("Sam from {ORG} talking in Lobby on {ORG}."))
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    sam.send(Command::TalkStop);
    kim.wait_say("done").await;
    bo.wait_say("done").await;
    assert!(heard_frames(&kim), "{:?}", kim.played());

    // Bo hears only Echo, so misses Kim's next voice message. His own
    // server kept it for him, and he plays it from there.
    bo.send(Command::Solo(Some(echo())));
    bo.wait_say("Solo: only Echo").await;
    let before = bo.played().len();
    kim.send(Command::TalkStart(there.clone()));
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    bo.wait(
        |e| matches!(e, Event::Missed(counts) if counts.iter().any(|(t, n)| *t == there && *n >= 1)),
    )
    .await;
    assert_eq!(bo.played().len(), before);
    bo.send(Command::Solo(None));
    bo.send(Command::PlayMissed(there.clone()));
    bo.wait_say("Downloading").await;
    bo.wait(|e| matches!(e, Event::Missed(counts) if counts.iter().all(|(t, _)| *t != there)))
        .await;
    assert!(bo.played().len() > before, "{:?}", bo.played());
}

/// Waits until `client`'s history of `of` has, or no longer has, `text`.
async fn wait_text(client: &mut Client, of: &Target, text: &str, there: bool) {
    for _ in 0..100 {
        if texts(client, of).await.iter().any(|t| t == text) == there {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{text:?} in the history: expected {there}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channels_staff_on_another_server() {
    use heimdall_proto::moderation::Level;
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    // Another Sam, on the third server.
    let mut other = Client::logged_in(&servers[2], "Sam").await;
    sam.send(Command::CreateChannel("Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(at("Lobby", ORG));
    for client in [&mut kim, &mut bo, &mut other] {
        client.send(Command::AddChannel(at("Lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 3).await;
    kim.wait_online(&at("Lobby", ORG), 3).await;
    let at_home = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };
    let from_afar = |what| Command::Moderate {
        channel: at("Lobby", ORG),
        what,
    };

    // The owner puts Kim, on another server, on the channel's staff.
    let staff = |level| Moderate::Staff(at("Kim", NET), Some(level));
    sam.send(at_home(staff(Level::Admin)));
    let said = sam
        .wait(|e| matches!(e, Event::Say(t) if t.contains("is now an admin") || t.contains("Looking up")))
        .await;
    if matches!(&said, Event::Say(t) if t.contains("Looking up")) {
        tokio::time::sleep(Duration::from_millis(500)).await;
        sam.send(at_home(staff(Level::Admin)));
        sam.wait_say("is now an admin").await;
    }
    kim.wait_say(&format!("You are now an admin of Lobby@{ORG}"))
        .await;

    // What she changes from there holds on every server.
    kim.send(from_afar(Moderate::TalkLimit(7)));
    sam.wait_say("is now 7 seconds").await;
    bo.wait_say("is now 7 seconds").await;
    kim.send(from_afar(Moderate::Welcome("Be kind.".into())));
    kim.wait_say("are now told: Be kind.").await;
    sam.wait_say("Be kind.").await;
    bo.wait_say("Be kind.").await;

    // She takes the floor from whoever has it.
    bo.send(Command::TalkStart(there.clone()));
    kim.wait_say(&format!("Bo from {EDU} talking in Lobby on {ORG}."))
        .await;
    kim.send(Command::TalkStart(there.clone()));
    bo.wait_say("channel staff interrupted you").await;
    sam.wait_say(&format!("Kim from {NET} talking in Lobby."))
        .await;
    kim.send(Command::TalkStop);
    sam.wait_say("done").await;

    // She deletes what someone else wrote, for everyone.
    write(&bo, &there, "oops");
    wait_text(&mut sam, &here, "oops", true).await;
    wait_text(&mut kim, &there, "oops", true).await;
    kim.send(Command::History(there.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let oops = items
        .iter()
        .find(|i| {
            !i.own && i.seq > 0 && matches!(&i.kind, ItemKind::Text { text } if text == "oops")
        })
        .expect("Bo's message, numbered by Kim's server");
    kim.send(Command::DeleteItem {
        conversation: there.clone(),
        id: oops.id,
        everywhere: true,
    });
    wait_text(&mut sam, &here, "oops", false).await;
    wait_text(&mut bo, &there, "oops", false).await;

    // She kicks someone, and bans a whole server.
    kim.send(from_afar(Moderate::Kick(at("Sam", EDU))));
    other
        .wait_say(&format!("You were kicked from Lobby@{ORG}."))
        .await;
    kim.send(from_afar(Moderate::Ban(format!("@{NET}"))));
    kim.wait_say("You cannot ban your own server.").await;
    kim.send(from_afar(Moderate::Ban(format!("@{EDU}"))));
    kim.wait_say(&format!("Banned everyone on {EDU} from Lobby@{ORG}."))
        .await;
    bo.wait_say(&format!("You are not allowed in Lobby@{ORG}: banned"))
        .await;
    bo.wait_lists(|channels, _| channels.is_empty()).await;
    kim.send(from_afar(Moderate::Show));
    kim.wait_say(&format!("Banned: everyone on {EDU}.")).await;

    // Made an owner, she makes the channel invite-only and public
    // again. It stays on the server that hosts it, and both follow.
    sam.send(at_home(staff(Level::Owner)));
    kim.wait_say(&format!("You are now an owner of Lobby@{ORG}"))
        .await;
    kim.send(from_afar(Moderate::MakePrivate));
    kim.wait_say(&format!("Lobby@{ORG} is invite-only now"))
        .await;
    sam.wait_say("Lobby is invite-only now").await;
    // The group starts afresh in the new room: once both are in it,
    // they read each other.
    kim.wait_online(&at("Lobby", ORG), 1).await;
    sam.wait_online("Lobby", 1).await;
    write(&kim, &there, "behind the door");
    assert_eq!(next_message(&mut sam).await.2, "behind the door");
    write(&sam, &here, "heard");
    assert_eq!(next_message(&mut kim).await.2, "heard");
    kim.send(from_afar(Moderate::MakePublic));
    kim.wait_say(&format!("Lobby@{ORG} is public now")).await;
    sam.wait_say("Lobby is public now").await;
    kim.wait_online(&at("Lobby", ORG), 1).await;
    sam.wait_online("Lobby", 1).await;
    write(&sam, &here, "open again");
    assert_eq!(next_message(&mut kim).await.2, "open again");

    // And deletes it for everyone.
    kim.send(from_afar(Moderate::Close));
    sam.wait_say("Lobby was deleted.").await;
    sam.wait_lists(|channels, _| channels.is_empty()).await;
    kim.wait_lists(|channels, _| channels.is_empty()).await;
}

/// The reports a server's staff see, once one of them asks.
#[tokio::test(flavor = "multi_thread")]
async fn a_channel_takes_people_only_from_the_servers_on_its_list() {
    use heimdall_proto::moderation::Level;
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    sam.send(Command::CreateChannel("Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(at("Lobby", ORG));
    for client in [&mut kim, &mut bo] {
        client.send(Command::AddChannel(at("Lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;
    let at_home = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };
    let from_afar = |what| Command::Moderate {
        channel: at("Lobby", ORG),
        what,
    };

    // With no list there is nothing to take off or delete, and a list
    // names domains.
    sam.send(at_home(Moderate::RemoveServer(NET.into())));
    sam.wait_say("Lobby has no list of servers: it takes people from any server. To keep one server out, ban it")
        .await;
    sam.send(at_home(Moderate::AnyServer));
    sam.wait_say("Lobby has no list of servers: it takes people from any server.")
        .await;
    sam.send(at_home(Moderate::AllowServer("not a domain".into())));
    sam.wait_say("not a domain is not a server's domain").await;

    // Kim, on another server, is an admin. The list the owner starts
    // names the channel's server and hers, so the third server's people
    // go, by the rules the staff signed.
    let staff = Moderate::Staff(at("Kim", NET), Some(Level::Admin));
    sam.send(at_home(staff.clone()));
    let said = sam
        .wait(|e| matches!(e, Event::Say(t) if t.contains("is now an admin") || t.contains("Looking up")))
        .await;
    if matches!(&said, Event::Say(t) if t.contains("Looking up")) {
        tokio::time::sleep(Duration::from_millis(500)).await;
        sam.send(at_home(staff));
        sam.wait_say("is now an admin").await;
    }
    kim.wait_say(&format!("You are now an admin of Lobby@{ORG}"))
        .await;
    sam.send(at_home(Moderate::AllowServer(format!(
        "@{}",
        ORG.to_uppercase()
    ))));
    sam.wait_say(&format!(
        "Lobby now takes people only from these servers: {ORG}, {NET}."
    ))
    .await;
    bo.wait_say(&format!(
        "You are not allowed in Lobby@{ORG}: banned, or your server is not allowed there."
    ))
    .await;
    bo.wait_lists(|channels, _| channels.is_empty()).await;
    sam.send(at_home(Moderate::AllowServer(NET.into())));
    sam.wait_say(&format!("{NET} is on Lobby's list of servers already."))
        .await;
    kim.send(from_afar(Moderate::Show));
    kim.wait_say(&format!(
        "Takes people only from these servers: {ORG}, {NET}."
    ))
    .await;
    // Nobody is invited who could not come in.
    sam.send(Command::InviteToChannel {
        channel: "Lobby".into(),
        who: at("Bo", EDU),
    });
    sam.wait_say("cannot join Lobby: they are banned there, or their server is not one the channel takes people from")
        .await;
    // Those on the list still read each other.
    write(&sam, &here, "two servers now");
    assert_eq!(next_message(&mut kim).await.2, "two servers now");

    // The channel's own server stays on the list, and nobody takes
    // their own server off it.
    kim.send(from_afar(Moderate::RemoveServer(ORG.into())));
    kim.wait_say(&format!(
        "Lobby@{ORG} is on {ORG}. A channel's own server stays on its list."
    ))
    .await;
    kim.send(from_afar(Moderate::RemoveServer(NET.into())));
    kim.wait_say("You cannot take your own server off the list.")
        .await;

    // An admin on another server lets the third server in, and its
    // people join again.
    kim.send(from_afar(Moderate::AllowServer(EDU.into())));
    kim.wait_say(&format!("Lobby@{ORG} takes people from {EDU} too."))
        .await;
    sam.wait(|e| matches!(e, Event::Lists { channels, .. } if channels.iter().any(|c| c.name == "Lobby")))
        .await;
    let mut tries = 0;
    loop {
        bo.send(Command::AddChannel(at("Lobby", ORG)));
        let got = bo
            .wait(|e| {
                *e == Event::Secured(there.clone())
                    || matches!(e, Event::Say(t) if t.contains("not allowed in") || t.contains("There is no channel"))
            })
            .await;
        if got == Event::Secured(there.clone()) {
            break;
        }
        tries += 1;
        assert!(tries < 20, "the third server is still left out");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // Taken off again, they go. So does an admin whose server the owner
    // takes off, and she is on the staff no more.
    sam.send(at_home(Moderate::RemoveServer(EDU.into())));
    sam.wait_say(&format!("Took {EDU} off Lobby's list of servers."))
        .await;
    bo.wait_say(&format!("You are not allowed in Lobby@{ORG}"))
        .await;
    sam.send(at_home(Moderate::RemoveServer(NET.into())));
    kim.wait_say(&format!("You are not allowed in Lobby@{ORG}"))
        .await;
    kim.wait_lists(|channels, _| channels.is_empty()).await;
    sam.send(at_home(Moderate::Show));
    let Event::Say(rules) = sam
        .wait(|e| matches!(e, Event::Say(t) if t.contains("Takes people only from")))
        .await
    else {
        unreachable!()
    };
    assert!(
        rules.contains(&format!("Takes people only from these servers: {ORG}.")),
        "{rules}"
    );
    assert!(!rules.contains("Admins:"), "{rules}");

    // With the list deleted, anyone joins again.
    sam.send(at_home(Moderate::AnyServer));
    sam.wait_say("Lobby takes people from any server again.")
        .await;
    let mut tries = 0;
    loop {
        kim.send(Command::AddChannel(at("Lobby", ORG)));
        let got = kim
            .wait(|e| {
                *e == Event::Secured(there.clone())
                    || matches!(e, Event::Say(t) if t.contains("not allowed in") || t.contains("There is no channel"))
            })
            .await;
        if got == Event::Secured(there.clone()) {
            break;
        }
        tries += 1;
        assert!(tries < 20, "the list still holds");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn reports_of(staff: &mut Client, count: usize) -> Vec<heimdall_proto::Report> {
    staff.send(Command::Send(heimdall_proto::ClientMessage::Admin(
        heimdall_proto::AdminRequest::State,
    )));
    let Event::Admin { reports, .. } = staff
        .wait(|e| matches!(e, Event::Admin { reports, .. } if reports.len() == count))
        .await
    else {
        unreachable!()
    };
    reports
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_is_passed_on_to_another_server_as_its_reporter_allows() {
    use heimdall_core::engine::ReportForward;
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut root = Client::logged_in(&servers[0], "Root").await;
    let mut their_root = Client::logged_in(&servers[1], "Root").await;
    befriend_across(&mut sam, &mut kim).await;
    let report = |who: &str, forward| Command::Report {
        who: who.to_string(),
        conversation: None,
        reason: "spam links".into(),
        quoted: Some("Kim, 14:02: buy now".into()),
        forward,
    };
    let reported = "Reported. The server's moderators will look at it.";

    // Someone on the reporter's own server: nothing to pass on, whatever
    // was asked.
    sam.send(report("Bo", ReportForward::WithName));
    sam.wait_say(reported).await;
    // Someone on another server: the reporter hears what may happen.
    sam.send(report(&at("Kim", NET), ReportForward::No));
    sam.wait_say(&format!("{reported} Not passed on to other servers."))
        .await;
    sam.send(report(&at("Kim", NET), ReportForward::Allowed));
    sam.wait_say(&format!(
        "{reported} They may pass it on to the moderators of {NET}, with what you wrote and without your name."
    ))
    .await;

    // The staff of the reporter's server see which may go where.
    let reports = reports_of(&mut root, 3).await;
    let lines = heimdall_core::commands::report_lines(&reports, ORG);
    assert!(!lines[1].contains("another server"), "{lines:?}");
    assert!(
        lines[2].ends_with(&format!(
            "{NET} is another server; the reporter does not allow passing it on."
        )),
        "{lines:?}"
    );
    assert!(
        lines[3].ends_with("the reporter allows passing it on, without their name."),
        "{lines:?}"
    );
    assert!(lines[5].starts_with("Type server forward"), "{lines:?}");
    let forward = |id| {
        Command::Send(heimdall_proto::ClientMessage::Admin(
            heimdall_proto::AdminRequest::ForwardReport { id },
        ))
    };
    root.send(forward(reports[0].id));
    root.wait_say(&format!(
        "Report {} is about nobody and no conversation on another server.",
        reports[0].id
    ))
    .await;
    root.send(forward(reports[1].id));
    root.wait_say(&format!(
        "The reporter did not allow report {} to be passed on to {NET}.",
        reports[1].id
    ))
    .await;
    root.send(forward(reports[2].id));
    root.wait_say(&format!(
        "Passed report {} on to {NET}, without the reporter's name.",
        reports[2].id
    ))
    .await;
    // Once, and it says so from then on.
    root.send(forward(reports[2].id));
    root.wait_say(&format!(
        "Report {} was already passed on to {NET}.",
        reports[2].id
    ))
    .await;
    let reports = reports_of(&mut root, 3).await;
    let lines = heimdall_core::commands::report_lines(&reports, ORG);
    assert!(
        lines[3].ends_with(&format!("Passed on to {NET}.")),
        "{lines:?}"
    );

    // The other server's staff get it without the reporter's name, and
    // do not pass it on again.
    their_root
        .wait_say(&format!("A new report is waiting, passed on by {ORG}."))
        .await;
    let theirs = reports_of(&mut their_root, 1).await;
    assert_eq!(theirs[0].from, "");
    assert_eq!(theirs[0].forwarded_by.as_deref(), Some(ORG));
    assert_eq!(theirs[0].quoted.as_deref(), Some("Kim, 14:02: buy now"));
    let lines = heimdall_core::commands::report_lines(&theirs, NET);
    assert!(
        lines[1].contains(&format!(
            ": someone on {ORG}, who is not named, reported kim@{NET}: spam links."
        )) && lines[1].ends_with(&format!("Passed on by {ORG}.")),
        "{lines:?}"
    );
    their_root.send(forward(theirs[0].id));
    their_root
        .wait_say(&format!(
            "Report {} was passed on to this server by {ORG}. It is not passed on again.",
            theirs[0].id
        ))
        .await;
}

/// How the sender of the next message that comes live is said aloud, and
/// how the message is announced.
async fn next_spoken(client: &mut Client) -> (Option<String>, String) {
    let got = client
        .wait(|e| {
            matches!(e, Event::Item { live: true, item, .. } if !item.own) && text_of(e).is_some()
        })
        .await;
    let Event::Item { item, .. } = got else {
        unreachable!()
    };
    let announced = item.announcement("Lobby").unwrap();
    (item.spoken, announced)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_is_said_the_first_time_and_when_names_clash() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    sam.send(Command::CreateChannel("Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    kim.send(Command::AddChannel(at("lobby", ORG)));
    let there = Target::Channel(at("Lobby", ORG));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    kim.wait_online(&at("Lobby", ORG), 1).await;
    sam.wait_online("Lobby", 1).await;

    // The first time Kim writes, Sam hears where she is. Lists always
    // show it; what is said drops it after that.
    write(&kim, &there, "one");
    assert_eq!(
        next_spoken(&mut sam).await,
        (
            Some(format!("Kim from {NET}")),
            format!("Kim from {NET} in Lobby: one")
        )
    );
    write(&kim, &there, "two");
    assert_eq!(
        next_spoken(&mut sam).await,
        (Some("Kim".into()), "Kim in Lobby: two".into())
    );
    kim.send(Command::Nudge(there.clone()));
    // Not on the channel's staff: her nudge is refused, and says nothing.
    // Sam, who is on his own server, never has one said.
    write(&sam, &Target::Channel("Lobby".into()), "hello");
    let Event::Item { item, .. } = kim
        .wait(|e| {
            matches!(e, Event::Item { live: true, item, .. } if !item.own) && text_of(e).is_some()
        })
        .await
    else {
        unreachable!()
    };
    assert_eq!(item.spoken, Some(format!("Sam from {ORG}")));
    assert_eq!(item.name, format!("Sam ({ORG})"));

    // Another Kim, on the channel's own server, joins: now the one from
    // afar is said with her server every time, and the one here is not.
    let mut near = Client::logged_in(&servers[0], "Kim").await;
    near.send(Command::AddChannel("lobby".into()));
    near.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    near.wait_online("Lobby", 2).await;
    sam.wait_online("Lobby", 2).await;
    for text in ["three", "four"] {
        write(&kim, &there, text);
        assert_eq!(
            next_spoken(&mut sam).await,
            (
                Some(format!("Kim from {NET}")),
                format!("Kim from {NET} in Lobby: {text}")
            )
        );
    }
    write(&near, &Target::Channel("Lobby".into()), "five");
    assert_eq!(
        next_spoken(&mut sam).await,
        (None, "Kim in Lobby: five".into())
    );
}
