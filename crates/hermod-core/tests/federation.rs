//! Drives the client engine against two or three real servers that
//! federate: people on one add, block, turn away, write to and talk
//! with people on the others.

mod common;

use common::*;
use std::time::Duration;

use hermod_core::engine::{
    Command, Event, InvitesFrom, Moderate, ReportAct, ReportRequest, ReportWho,
};
use hermod_core::history::ItemKind;
use hermod_proto::{BlockTarget, Target};

const ORG: &str = "example.org.hermod.test";
const NET: &str = "example.net.hermod.test";
const EDU: &str = "example.edu.hermod.test";

/// A channel's address: `#Name@domain`.
fn chan(name: &str, domain: &str) -> String {
    hermod_proto::channel_address(name, domain)
}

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
    // A whole address may have @ in front.
    kim.send(Command::AddContact(format!("@Sam@{ORG}")));
    kim.wait_say(&format!(
        "Added Sam@{ORG}. Waiting for contact confirmation."
    ))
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
    let plain = |rows: &[hermod_core::engine::SafetyRow]| -> Vec<(String, Vec<String>)> {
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
    sam.wait_say("Added Kim. You can talk once they accept your contact request.")
        .await;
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
        "You cannot add kim@{UNREACHABLE}: {UNREACHABLE} could not be reached. Try again later."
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
        "You cannot add kim@{NET}: your server does not talk to {NET}."
    ))
    .await;
    kim.send(Command::AddContact(at("Sam", ORG)));
    kim.wait_say(&format!(
        "You cannot add sam@{ORG}: {ORG} does not talk to your server."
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
    servers[0].run(&["user", "make-admin", "Sam"], "");
    servers[1].run(&["user", "make-admin", "Sam"], "");
    // "Added" is local. Do not change the recipient's policy while
    // an earlier delivery is still in transit. A blocked request must
    // receive exactly the same answer as a request that gets through.
    let hub = RogueHub::before(&servers[0]).await;
    let delivery = |sender: &str| {
        hub.hold_next(sender, |e| {
            matches!(e, hermod_proto::RoomEvent::Delivered { .. })
        })
    };
    let delivered =
        |sender: &'static str, reply: tokio::sync::oneshot::Receiver<hermod_proto::RoomEvent>| {
            let hub = &hub;
            async move {
                let event = tokio::time::timeout(WAIT, reply)
                    .await
                    .expect("no response to the contact delivery")
                    .unwrap();
                assert!(
                    matches!(&event,hermod_proto::RoomEvent::Delivered{to} if to.eq_ignore_ascii_case(&at("Kim",NET)))
                );
                hub.tell(sender, event);
            }
        };
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let bo = Client::logged_in(&servers[0], "Bo").await;
    let mut root = Client::logged_in(&hub.addr, "Rae").await;
    let local = RogueHub::before(&servers[1]).await;
    let mut kim = Client::logged_in(&local.addr, "Kim").await;
    let mut near = Client::logged_in(&servers[1], "Sam").await;

    // Kim blocks Sam on the other server: he is told nothing of it.
    kim.send(Command::Block(BlockTarget::Person(at("SAM", ORG))));
    kim.wait_say(&format!("Blocked sam@{ORG}.")).await;
    kim.wait(|e| {
        matches!(e, Event::Blocked { people, domains }
            if *people == [at("sam", ORG)] && domains.is_empty())
    })
    .await;
    let reply = delivery("Sam");
    sam.send(Command::AddContact(at("Kim", NET)));
    sam.wait_say(&format!("Added Kim@{NET}.")).await;
    delivered("Sam", reply).await;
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

    // Taking requests only from her own server: Rae, on the other, is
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
    let reply = delivery("Rae");
    root.send(Command::AddContact(at("Kim", NET)));
    root.wait_say(&format!("Added Kim@{NET}.")).await;
    delivered("Rae", reply).await;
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
    // "Added" precedes delivery. A request still in flight when Kim
    // chooses Anyone is correctly accepted, so observe her processing
    // this particular note while Contacts is still in effect.
    let mut local_bo = Client::logged_in(&servers[1], "Bo").await;
    let processed = local.next_inbox_ack("Kim");
    local_bo.send(Command::AddContact("Kim".into()));
    local_bo
        .wait_say("Added Kim. You can talk once they accept your contact request.")
        .await;
    tokio::time::timeout(WAIT, processed)
        .await
        .expect("Kim did not acknowledge Bo's request")
        .unwrap();
    near.send(Command::CreateChannel("#Garden".into()));
    near.wait_say("Created Garden").await;
    near.send(Command::InviteToChannel {
        channel: "Garden".into(),
        who: "Kim".into(),
    });
    // The only invitation that got through is from her contact.
    kim.wait_say("Sam invites you to Garden.").await;
    kim.wait(|e| matches!(e, Event::Invitations { waiting, .. } if waiting.len() == 1))
        .await;

    // Anyone again: the next request shows, and it is the only one.
    kim.send(Command::SetInvitesFrom(InvitesFrom::Anyone));
    kim.wait_say("from anyone").await;
    sam.send(Command::Remove(hermod_proto::Target::Contact(at(
        "Kim", NET,
    ))));
    let reply = delivery("Sam");
    sam.send(Command::AddContact(at("Kim", NET)));
    sam.wait_say("Removed Kim").await;
    sam.wait_say(&format!("Added Kim@{NET}.")).await;
    delivered("Sam", reply).await;
    wait_requests(&mut kim, &[at("Sam", ORG)]).await;

    // An invite to a channel on the other server, from someone who is
    // not a contact, says so and names where the channel is.
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait_say("Created Lobby").await;
    sam.send(Command::InviteToChannel {
        channel: "Lobby".into(),
        who: at("Kim", NET),
    });
    kim.wait_say(&format!(
        "Invitation from Sam@{ORG}, who is not a contact, to Lobby on {ORG}. One of {ORG}'s public channels. Join, decline or block it in Invites and requests."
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
    kim.wait(|e| *e == Event::Secured(Target::Channel(chan("Lobby", ORG))))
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

/// A reply says what it answers and a reaction lands on its message
/// on both servers, each of which numbers the items itself.
#[tokio::test(flavor = "multi_thread")]
async fn replies_and_reactions_cross_servers() {
    use hermod_core::history::Original;
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let (to_kim, to_sam) = befriend_across(&mut sam, &mut kim).await;
    let live = |text: &'static str| {
        move |e: &Event| {
            matches!(e, Event::Item { live: true, item, .. } if !item.own)
                && text_of(e).as_deref() == Some(text)
        }
    };

    // Kim answers what Sam wrote, by the item on her own device.
    write(&sam, &to_kim, "where are you");
    let Event::Item { item: asked, .. } = kim.wait(live("where are you")).await else {
        unreachable!()
    };
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "on my way".into(),
        reply_to: Some(asked.id),
    });
    // Sam hears which of his messages it answers.
    let Event::Item { item: answer, .. } = sam.wait(live("on my way")).await else {
        unreachable!()
    };
    let Some(Original::Known {
        own: true,
        from,
        excerpt,
        ..
    }) = answer.reply.as_ref().map(|r| r.original.clone())
    else {
        panic!("{answer:?}")
    };
    assert_eq!(from, at("sam", ORG));
    assert_eq!(excerpt, "where are you");

    // Sam reacts to her answer. Kim hears it, and it is on her message
    // and no other.
    sam.send(Command::React {
        conversation: to_kim.clone(),
        id: answer.id,
        emoji: ":thumbsup:".into(),
        on: true,
    });
    kim.wait_say("reacted 👍 to your message: on my way").await;
    let Event::Item { item: mine, .. } = kim
        .wait(|e| matches!(e, Event::Item { item, .. } if !item.reactions.is_empty()))
        .await
    else {
        unreachable!()
    };
    assert!(
        mine.own && mine.line().contains("on my way"),
        "{}",
        mine.line()
    );
    assert_eq!(mine.reactions[0].from, at("sam", ORG));
    kim.send(Command::History(to_sam.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(items.iter().filter(|i| !i.reactions.is_empty()).count(), 1);

    // Taken back: gone on Kim's side too.
    sam.send(Command::React {
        conversation: to_kim,
        id: answer.id,
        emoji: "👍".into(),
        on: false,
    });
    kim.wait(
        |e| matches!(e, Event::Item { item, .. } if item.id == mine.id && item.reactions.is_empty()),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn input_follows_the_selected_host_without_replacing_the_preference() {
    use hermod_core::audio_settings::{PacketsChoice, QualityChoice};
    use hermod_core::engine::VoiceInput;
    use hermod_proto::moderation::{PacketLength, QualityRange, VoiceQuality};
    use hermod_proto::{AdminRequest, ClientMessage, SettingsChange};

    async fn next_input(client: &mut Client) -> VoiceInput {
        let Event::VoiceInput(input) = client.wait(|e| matches!(e, Event::VoiceInput(_))).await
        else {
            unreachable!()
        };
        input
    }

    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut kim = Client::start(&servers[1], "Kim", PASSWORD);
    let preferred = |input: VoiceInput| input.describe(QualityChoice::Uhq, PacketsChoice::Auto);
    let home = preferred(next_input(&mut kim).await);
    assert!(home.starts_with("Sends at High here in 10 ms packets."));
    kim.wait_logged_in().await;

    // Even without any rooms, an ordinary member learns of live changes.
    let root = Client::logged_in(&servers[1], "Rae").await;
    root.send(Command::Send(ClientMessage::Admin(
        AdminRequest::SetSettings {
            change: SettingsChange {
                voice_quality: Some(VoiceQuality::Uhq),
                voice_packet_ms: Some(PacketLength::Ms20),
                ..Default::default()
            },
        },
    )));
    let updated = preferred(next_input(&mut kim).await);
    assert!(updated.starts_with("Sends at UHQ here in 20 ms packets."));

    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let there = Target::Channel(chan("Lobby", ORG));
    kim.send(Command::AddChannel(chan("Lobby", ORG)));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    kim.send(Command::Select(Some(there)));
    assert_eq!(preferred(next_input(&mut kim).await), home);

    sam.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Quality(Some(QualityRange {
            lowest: VoiceQuality::Medium,
            highest: VoiceQuality::Standard,
        })),
    });
    let channel = next_input(&mut kim).await;
    assert!(preferred(channel).starts_with("Sends at Standard here"));
    let low = channel.describe(QualityChoice::Low, PacketsChoice::Auto);
    assert!(low.starts_with("Sends at Medium here in 40 ms packets."));
    assert!(low.contains("requires at least Medium"));

    kim.send(Command::Select(None));
    assert_eq!(preferred(next_input(&mut kim).await), updated);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_on_another_server() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[1], "Bo").await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;

    // A channel is made on its maker's own server, and joined anywhere.
    kim.send(Command::CreateChannel(chan("Den", ORG)));
    kim.wait_say("You can make channels on your own server only.")
        .await;
    kim.send(Command::AddChannel(chan("nothing", ORG)));
    kim.wait_say(&format!("There is no channel called #nothing@{ORG}."))
        .await;
    // Without its # that is how a person is written, and a person is
    // no channel. Neither is asked of any server.
    kim.send(Command::AddChannel(at("lobby", ORG)));
    kim.wait_say(&format!(
        "A channel's address starts with #. If you mean the channel, type #lobby@{ORG}."
    ))
    .await;
    kim.send(Command::AddChannel(format!("@sam@{ORG}")));
    kim.wait_say(&format!(
        "@sam@{ORG} is not a channel. A channel's address looks like #General@example.org."
    ))
    .await;
    kim.send(Command::AddContact(chan("Lobby", ORG)));
    kim.wait_say(&format!(
        "#Lobby@{ORG} is a channel, not a person. A person's address looks like kim@example.org."
    ))
    .await;
    kim.send(Command::AddChannel(chan("lobby", ORG)));
    kim.wait_say(&format!(
        "Added Lobby on {ORG}. Channels are public: your server and {ORG} can see who is in them."
    ))
    .await;
    let there = Target::Channel(chan("Lobby", ORG));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    kim.wait_online(&chan("Lobby", ORG), 1).await;
    sam.wait_online("Lobby", 1).await;
    // It reads with its server in the list.
    let (channels, _) = kim.wait_lists(|channels, _| !channels.is_empty()).await;
    let label = hermod_core::commands::Item::Channel(channels[0].clone()).label();
    assert!(
        label.starts_with(&format!("Lobby on {ORG}, public: channel")),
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
    kim.send(Command::ChannelLink(chan("Lobby", ORG)));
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
    bo.wait_online(&chan("Lobby", ORG), 2).await;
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
    kim.wait_say(&format!("You are not allowed in #Lobby@{ORG}: banned"))
        .await;
    kim.wait_lists(|channels, _| channels.is_empty()).await;
    // Bo stays.
    write(&sam, &here, "still here");
    assert_eq!(next_message(&mut bo).await.2, "still here");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_is_kept_out_of_public_channels_across_servers() {
    use hermod_core::engine::AccountAct;
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut org_staff = Client::logged_in(&servers[0], "Rae").await;
    let mut net_staff = Client::logged_in(&servers[1], "Rae").await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&servers[1], "Kim", &store).await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let there = Target::Channel(chan("Lobby", ORG));
    kim.send(Command::AddChannel(chan("lobby", ORG)));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    kim.wait_online(&chan("Lobby", ORG), 1).await;
    sam.wait_online("Lobby", 1).await;
    let staff = |who: &str, act: AccountAct| Command::StaffAccount {
        who: who.into(),
        act,
    };
    let keep_out = || AccountAct::Restrict {
        reason: String::new(),
    };

    // Kim's own server keeps her out of public channels: out of the one
    // another server hosts too, and it is her own server's staff she
    // is told of. The channel stays in her list.
    net_staff.send(staff("Kim", keep_out()));
    net_staff
        .wait_say("Kim is kept out of public channels")
        .await;
    kim.wait_say(&format!(
        "An Admin of {NET} keeps your account out of public channels."
    ))
    .await;
    sam.wait_online("Lobby", 0).await;
    assert!(
        matches!(&kim.lists, Some(Event::Lists { channels, .. }) if channels.len() == 1),
        "{:?}",
        kim.lists
    );
    net_staff.send(staff("Kim", AccountAct::Unrestrict));
    net_staff
        .wait_say("Kim can open public channels again.")
        .await;
    // Let back in, the channel opens at her next login.
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    let mut kim = Client::with_keys(&servers[1], "Kim", &store).await;
    kim.wait_online(&chan("Lobby", ORG), 1).await;
    sam.wait_online("Lobby", 1).await;

    // The staff of the server that hosts the channel keep her out of
    // its public channels: she is told whose staff, and that it holds
    // there.
    let kim_address = at("kim", NET);
    org_staff.send(staff(&kim_address, keep_out()));
    org_staff
        .wait_say(&format!(
            "{kim_address} is kept out of the public channels of {ORG}"
        ))
        .await;
    kim.wait_say(&format!(
        "An Admin of {ORG} keeps your account out of public channels there."
    ))
    .await;
    sam.wait_online("Lobby", 0).await;
    // Warnings and suspensions are for a server's own accounts.
    org_staff.send(staff(
        &kim_address,
        AccountAct::Warn {
            text: "Stop.".into(),
        },
    ));
    org_staff
        .wait_say(&format!(
            "{kim_address} is on another server. Only an account of {ORG} can be warned or suspended here."
        ))
        .await;
    org_staff.send(staff(&kim_address, AccountAct::Unrestrict));
    org_staff
        .wait_say(&format!(
            "{kim_address} can open the public channels of {ORG} again."
        ))
        .await;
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
        "Cannot reach {ORG}. Sam ({ORG}) will come back when it does."
    ))
    .await;
    assert!(kim.played().iter().any(|p| p == "tone ConnectionLost"));
    let (_, contacts) = kim
        .wait_lists(|_, contacts| contacts.iter().any(|c| c.unreachable))
        .await;
    let sam_there = contacts.iter().find(|c| c.unreachable).unwrap();
    let label = hermod_core::commands::Item::Contact(sam_there.clone()).label();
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
    assert_eq!(item.unsent, Some(hermod_core::history::Unsent::Waiting));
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
        "Cannot talk in Sam ({ORG}): {ORG} is not answering."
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

/// Waits until `client` has played every frame of a talk, for five
/// seconds at most. "done" is said when the talk's end arrives, which
/// is on the stream, while its sound comes as datagrams and plays from
/// the device's jitter buffer: on a busy machine the last of it plays
/// a little after. Sound that never comes still fails.
async fn wait_heard_frames(client: &Client) {
    for _ in 0..50 {
        if heard_frames(client) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the talk was not heard: {:?}", client.played());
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
    wait_heard_frames(&kim).await;
    // His server was said the first time. After that he is just Sam,
    // unless Kim asks to hear it always.
    for (always, said) in [
        (false, "Sam talking to you.".to_string()),
        (true, format!("Sam from {ORG} talking to you.")),
    ] {
        kim.send(Command::SayServers(always));
        // Her app takes commands in order: once it answers the next, the
        // setting holds, before Sam's talk can reach it.
        kim.send(Command::WhoCanHear(to_sam.clone()));
        kim.wait(|e| matches!(e, Event::Audience { .. })).await;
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
    wait_heard_frames(&sam).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn people_on_three_servers_talk_in_a_channel() {
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    for client in [&mut kim, &mut bo] {
        client.send(Command::AddChannel(chan("Lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;
    kim.wait_online(&chan("Lobby", ORG), 2).await;
    bo.wait_online(&chan("Lobby", ORG), 2).await;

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
    wait_heard_frames(&sam).await;
    wait_heard_frames(&bo).await;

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
    wait_heard_frames(&kim).await;

    // Bo hears only Echo, so misses Kim's next voice message. His own
    // server kept it for him, and he plays it from there. Only voice is
    // counted: the end of Sam's talk, its stream's end and its tone, may
    // still be playing out of Bo's jitter buffer on a busy machine.
    bo.send(Command::Solo(Some(echo())));
    bo.wait_say("Solo: only Echo").await;
    let before = frames_played(&bo);
    kim.send(Command::TalkStart(there.clone()));
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    bo.wait(
        |e| matches!(e, Event::Missed(counts) if counts.iter().any(|(t, n)| *t == there && *n >= 1)),
    )
    .await;
    assert_eq!(frames_played(&bo), before, "{:?}", bo.played());
    bo.send(Command::Solo(None));
    bo.send(Command::PlayMissed(there.clone()));
    bo.wait_say("Downloading").await;
    bo.wait(|e| matches!(e, Event::Missed(counts) if counts.iter().all(|(t, _)| *t != there)))
        .await;
    wait_frames_past(&bo, before).await;
}

/// Blocking a whole server is kept on the account's devices, so it
/// holds in a channel that a third server hosts, where neither the
/// account's own server nor the blocked one decides anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_server_is_not_heard_in_a_channel_hosted_elsewhere() {
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    for client in [&mut kim, &mut bo] {
        client.send(Command::AddChannel(chan("Lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;
    kim.wait_online(&chan("Lobby", ORG), 2).await;
    bo.wait_online(&chan("Lobby", ORG), 2).await;

    // Bo, on the third server, blocks the second. The channel is on the
    // first.
    bo.send(Command::Block(BlockTarget::Domain(NET.to_uppercase())));
    bo.wait_say(&format!(
        "Blocked everyone at {NET}. Their contact requests and channel invites no longer reach you, and what they say or write in any channel or conversation is not played, shown or kept on your devices. They are not told. In a channel you share, they still hear you."
    ))
    .await;
    bo.wait(|e| matches!(e, Event::Blocked { people, domains } if people.is_empty() && *domains == [NET]))
        .await;
    bo.send(Command::ListBlocked);
    bo.wait_say(&format!("You block everyone at {NET}.")).await;

    // Kim talks, writes and reacts. Sam, on the channel's server, gets
    // all of it.
    let before = bo.played().len();
    kim.send(Command::TalkStart(there.clone()));
    kim.wait(|e| matches!(e, Event::Talking { on: true, .. }))
        .await;
    sam.wait_say(&format!("Kim from {NET} talking in Lobby."))
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    sam.wait_say("done").await;
    write(&kim, &there, "from the blocked server");
    assert_eq!(next_message(&mut sam).await.2, "from the blocked server");
    // Kim reacts to what Sam writes.
    write(&sam, &here, "from the channel's server");
    let (_, _, text) = next_message(&mut kim).await;
    assert_eq!(text, "from the channel's server");
    kim.send(Command::History(there.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let item = items
        .iter()
        .find(|i| matches!(&i.kind, ItemKind::Text { text } if text == "from the channel's server"))
        .unwrap()
        .id;
    kim.send(Command::React {
        conversation: there.clone(),
        id: item,
        emoji: "👍".into(),
        on: true,
    });
    sam.wait(|e| matches!(e, Event::Item { item, .. } if !item.reactions.is_empty()))
        .await;

    // Bo gets what Sam wrote, which came after all of that, and nothing
    // of Kim's: no voice, no words said, no message, no reaction, and
    // nothing kept to play later.
    wait_text(&mut bo, &there, "from the channel's server", true).await;
    // She is still there to him: blocking hides what she sends, not her.
    bo.send(Command::TalkStart(there.clone()));
    bo.wait(|e| matches!(e, Event::Talking { on: true, .. }))
        .await;
    kim.wait_say(&format!("Bo from {EDU} talking in Lobby on {ORG}."))
        .await;
    bo.send(Command::TalkStop);
    kim.wait_say("done").await;
    let played = bo.played()[before..].to_vec();
    assert!(
        !played
            .iter()
            .any(|p| p.starts_with("frame") || p == "tone Nudge" || p == "tone Missed"),
        "{played:?}"
    );
    let seen = bo.earlier().join("\n");
    assert!(!seen.contains("Kim from"), "{seen}");
    bo.send(Command::History(there.clone()));
    let Event::History { items, .. } = bo.wait(|e| matches!(e, Event::History { .. })).await else {
        unreachable!()
    };
    assert!(
        items
            .iter()
            .all(|i| !i.from.ends_with(NET) && i.reactions.is_empty()),
        "{items:?}"
    );
    assert!(items.iter().any(|i| i.from == at("sam", ORG)), "{items:?}");

    // Her contact request does not reach him either.
    kim.send(Command::AddContact(at("Bo", EDU)));
    kim.wait_say(&format!("Added Bo@{EDU}.")).await;
    sam.send(Command::AddContact(at("Bo", EDU)));
    wait_requests(&mut bo, &[at("Sam", ORG)]).await;

    // Unblocked, he hears her again. What she sent meanwhile stays
    // away.
    bo.send(Command::Unblock(BlockTarget::Domain(NET.into())));
    bo.wait_say(&format!("Unblocked everyone at {NET}.")).await;
    bo.wait(|e| matches!(e, Event::Blocked { people, domains } if people.is_empty() && domains.is_empty()))
        .await;
    let before_unblock = frames_played(&sam);
    kim.send(Command::TalkStart(there.clone()));
    let grant = kim.wait(|e| matches!(e, Event::Talking { .. })).await;
    assert_eq!(grant, talking(true, &there));
    assert!(!kim.saw("That request needs a current device, channel and account."));
    bo.wait_say(&format!("Kim from {NET} talking in Lobby on {ORG}."))
        .await;
    // The unblocked turn must reach both the local and remote listeners.
    wait_frames_past(&sam, before_unblock).await;
    wait_heard_frames(&bo).await;
    kim.send(Command::TalkStop);
    bo.wait_say("done").await;
    wait_heard_frames(&bo).await;
    write(&kim, &there, "after the block");
    wait_text(&mut bo, &there, "after the block", true).await;
    assert!(
        !texts(&mut bo, &there)
            .await
            .contains(&"from the blocked server".to_string())
    );
}

/// A contact on a blocked server: their conversation stays, and
/// nothing they send in it is played, said or kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_contact_on_a_blocked_server_is_not_heard() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    // Their conversation is on Sam's server, the one Kim blocks.
    let (to_kim, to_sam) = befriend_across(&mut sam, &mut kim).await;
    kim.send(Command::Block(BlockTarget::Domain(ORG.into())));
    kim.wait_say(&format!("Blocked everyone at {ORG}.")).await;
    let before = kim.played().len();

    sam.send(Command::Nudge(to_kim.clone()));
    sam.wait_say("Nudged").await;
    write(&sam, &to_kim, "can you hear me");
    let turn = leave_voice(&mut sam, &to_kim).await;

    // Kim can still write. Wait for her own room stream to bring back
    // the server's receipt, after Sam's traffic in the same conversation.
    write(&kim, &to_sam, "I blocked your server");
    assert_eq!(next_message(&mut sam).await.2, "I blocked your server");
    kim.wait(|e| {
        matches!(e, Event::Item { conversation, item, .. }
        if conversation == &to_sam && item.own && item.seq > turn
        && matches!(&item.kind, ItemKind::Text { text } if text == "I blocked your server"))
    })
    .await;
    // The one sound is that of her own message going out.
    assert_eq!(kim.played()[before..], ["tone MessageSent".to_string()]);
    assert_eq!(
        texts(&mut kim, &to_sam).await,
        ["I blocked your server".to_string()]
    );
    kim.send(Command::History(to_sam.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    assert!(items.iter().all(|i| i.own), "{items:?}");
    let seen = kim.earlier().join("\n");
    assert!(!seen.contains("Nudged {"), "{seen}");
    assert!(!seen.contains("talking to you"), "{seen}");

    // Unblocked: the next message is heard.
    kim.send(Command::Unblock(BlockTarget::Domain(ORG.into())));
    kim.wait_say(&format!("Unblocked everyone at {ORG}.")).await;
    write(&sam, &to_kim, "and now");
    assert_eq!(next_message(&mut kim).await.2, "and now");
}

/// Waits until `client`'s history of `of` has, or no longer has, `text`.
async fn wait_text(client: &mut Client, of: &Target, text: &str, there: bool) {
    wait_traced_text(client, of, text, there, None).await;
}

async fn wait_traced_text(
    client: &mut Client,
    of: &Target,
    text: &str,
    there: bool,
    trace: Option<(&RogueHub, &RogueHub)>,
) {
    for _ in 0..100 {
        if texts(client, of).await.iter().any(|t| t == text) == there {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if let Some((home, follower)) = trace {
        let sam = home.text_trace();
        let kim = follower.text_trace();
        let stage = if sam.sent_epochs.is_empty() {
            "Sam has not sent"
        } else if sam.delivery_seqs.is_empty() {
            "no home acceptance"
        } else if kim.delivery_seqs.is_empty() {
            "no follower delivery"
        } else {
            "Kim has no local item after delivery"
        };
        panic!("{stage} after both audiences settled. Sam {sam:?}, Kim {kim:?}");
    }
    panic!("message in history: expected {there}");
}

async fn wait_for_only_listener(client: &mut Client, target: &Target, remaining: String) {
    let audience = settled!(
        {
            client.send(Command::WhoCanHear(target.clone()));
            let Event::Audience { hearers, .. } =
                client.wait(|e| matches!(e, Event::Audience { .. })).await
            else {
                unreachable!()
            };
            hearers
        },
        |people| people.len() == 1 && hermod_proto::same_address(&people[0].address, &remaining)
    );
    assert_eq!(audience.len(), 1);
    assert!(hermod_proto::same_address(&audience[0].address, &remaining));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channels_staff_on_another_server() {
    use hermod_proto::moderation::Level;
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let home = RogueHub::before(&servers[0]).await;
    let follower = RogueHub::before(&servers[1]).await;
    let mut sam = Client::logged_in(&home.addr, "Sam").await;
    let mut kim = Client::logged_in(&follower.addr, "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    // Another Sam, on the third server.
    let mut other = Client::logged_in(&servers[2], "Sam").await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    for client in [&mut kim, &mut bo, &mut other] {
        client.send(Command::AddChannel(chan("Lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 3).await;
    kim.wait_online(&chan("Lobby", ORG), 3).await;
    let at_home = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };
    let from_afar = |what| Command::Moderate {
        channel: chan("Lobby", ORG),
        what,
    };

    // The owner puts Kim, on another server, on the channel's staff.
    let staff = |level| Moderate::Staff(at("Kim", NET), Some(level));
    ask_until_looked_up(&mut sam, || at_home(staff(Level::Admin)), "is now an Admin").await;
    kim.wait_say(&format!("You are now an Admin of #Lobby@{ORG}"))
        .await;

    // What she changes from there holds on every server.
    kim.send(from_afar(Moderate::TalkLimit(7)));
    sam.wait_say("is now 7 seconds").await;
    bo.wait_say("is now 7 seconds").await;
    // A rule notice precedes verification of its new control head.
    // A delivered message proves that the next sender has caught up.
    write(&kim, &there, "seven seconds");
    assert_eq!(
        next_spoken(&mut sam).await,
        (
            Some(format!("Kim from {NET}")),
            format!("Kim from {NET} in Lobby: seven seconds")
        )
    );
    kim.send(from_afar(Moderate::Welcome("Be kind.".into())));
    kim.wait_say("are now told: Be kind.").await;
    sam.wait_say("Be kind.").await;
    bo.wait_say("Be kind.").await;

    // She takes the floor from whoever has it.
    write(&bo, &there, "welcome received");
    assert_eq!(
        next_spoken(&mut kim).await,
        (
            Some(format!("Bo from {EDU}")),
            format!("Bo from {EDU} in Lobby: welcome received")
        )
    );
    // The first messages already announced both home servers.
    bo.send(Command::TalkStart(there.clone()));
    kim.wait_say(&format!("Bo talking in Lobby on {ORG}."))
        .await;
    kim.send(Command::TalkStart(there.clone()));
    bo.wait_say("channel staff interrupted you").await;
    sam.wait_say("Kim talking in Lobby.").await;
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
        .wait_say(&format!("You were kicked from #Lobby@{ORG}."))
        .await;
    kim.send(from_afar(Moderate::Ban(format!("@{NET}"))));
    kim.wait_say("You cannot ban your own server.").await;
    kim.send(from_afar(Moderate::Ban(format!("@{EDU}"))));
    kim.wait_say(&format!("Banned everyone on {EDU} from #Lobby@{ORG}."))
        .await;
    bo.wait_say(&format!("You are not allowed in #Lobby@{ORG}: banned"))
        .await;
    bo.wait_lists(|channels, _| channels.is_empty()).await;
    kim.send(from_afar(Moderate::Show));
    kim.wait_say(&format!("Banned: everyone on {EDU}.")).await;

    // The ban notification on Kim's server does not acknowledge
    // either device's MLS change. Require both to see the precise
    // remaining audience before testing delivery and deletion.
    for (client, target, remaining) in [
        (&mut sam, &here, at("Kim", NET)),
        (&mut kim, &there, at("Sam", ORG)),
    ] {
        wait_for_only_listener(client, target, remaining).await;
    }
    home.trace_text();
    follower.trace_text();
    write(&sam, &here, "ban applied");
    wait_traced_text(
        &mut kim,
        &there,
        "ban applied",
        true,
        Some((&home, &follower)),
    )
    .await;
    assert_eq!(
        texts(&mut kim, &there)
            .await
            .iter()
            .filter(|t| *t == "ban applied")
            .count(),
        1
    );
    assert!(!home.text_trace().sent_epochs.is_empty());
    assert!(!follower.text_trace().delivery_seqs.is_empty());
    // The local Owner deletes it for everyone.
    sam.send(at_home(Moderate::Close));
    sam.wait_say("Lobby was deleted.").await;
    sam.wait_lists(|channels, _| channels.is_empty()).await;
    kim.wait_lists(|channels, _| channels.is_empty()).await;
    // The server that hosts the channel took all she signed, the
    // deletion of Bo's message included: that one names the item by
    // what the servers keep of it.
    let refused: Vec<&String> = kim
        .earlier()
        .iter()
        .filter(|e| e.contains("can delete that message") || e.contains("cannot name the item"))
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
}

/// The moderator's home server can deliver the next message before
/// forwarding the change that lets her read it. Exercise that order
/// independently of the ordinary delivery test above.
#[tokio::test(flavor = "multi_thread")]
async fn a_remote_moderator_gets_text_that_arrives_before_the_ban_update() {
    use hermod_proto::{RoomEvent, moderation::Level};
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let follower = RogueHub::before(&servers[1]).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&follower.addr, "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(here.clone())).await;
    for member in [&mut kim, &mut bo] {
        member.send(Command::AddChannel(chan("Lobby", ORG)));
        member.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;
    ask_until_looked_up(
        &mut sam,
        || Command::Moderate {
            channel: "Lobby".into(),
            what: Moderate::Staff(at("Kim", NET), Some(Level::Admin)),
        },
        "is now an Admin",
    )
    .await;
    kim.wait_say(&format!("You are now an Admin of #Lobby@{ORG}"))
        .await;

    follower.text_before_change("Kim");
    let delivery = follower.hold_next("Kim", |e| matches!(e, RoomEvent::Message { .. }));
    kim.send(Command::Moderate {
        channel: chan("Lobby", ORG),
        what: Moderate::Ban(format!("@{EDU}")),
    });
    bo.wait_say(&format!("You are not allowed in #Lobby@{ORG}: banned"))
        .await;
    wait_for_only_listener(&mut sam, &here, at("Kim", NET)).await;

    let text = "after the change";
    write(&sam, &here, text);
    tokio::time::timeout(Duration::from_secs(10), async {
        let early = delivery.await.unwrap();
        let RoomEvent::Message { seq, .. } = &early else {
            unreachable!()
        };
        let seq = *seq;
        assert!(seq > 0);
        assert!(follower.commits_held() > 0);
        // Both use the same queue. The real message reaches Kim first.
        follower.tell("Kim", early);
        follower.lets_commits_go();
        kim.wait(|e| {
            matches!(e, Event::Item { conversation, item, .. }
            if *conversation == there && !item.own && item.seq == seq
            && text_of(e).as_deref() == Some(text))
        })
        .await;
        assert_eq!(
            texts(&mut kim, &there)
                .await
                .iter()
                .filter(|t| *t == text)
                .count(),
            1
        );
    })
    .await
    .expect("Kim never opened the message after the ban update");
}

/// The reports a server's staff see, once one of them asks.
/// An item this device kept with no note of what the servers keep of
/// it (the note is written apart, and a write can fail): a channel's staff on another server can still
/// delete it on everyone's devices, and are told plainly that the
/// servers keep their copy.
#[tokio::test(flavor = "multi_thread")]
async fn staff_delete_an_item_their_device_cannot_name_and_are_told_what_stays() {
    use hermod_proto::moderation::Level;
    use sqlx::ConnectOptions;
    const TOLD: &str = "Deleted on the devices of everyone in the channel. The servers keep their copy until its time runs out: this device cannot name the item to them.";
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut bo = Client::logged_in(&servers[0], "Bo").await;
    let mut kim = Client::with_keys(&servers[1], "Kim", &store).await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    bo.send(Command::AddChannel("Lobby".into()));
    bo.wait(|e| *e == Event::Secured(here.clone())).await;
    kim.send(Command::AddChannel(chan("Lobby", ORG)));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    sam.wait_online("Lobby", 2).await;
    // Kim, on the other server, is one of the channel's admins.
    let staff = Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Staff(at("Kim", NET), Some(Level::Admin)),
    };
    ask_until_looked_up(&mut sam, || staff.clone(), "is now an Admin").await;
    kim.wait_say(&format!("You are now an Admin of #Lobby@{ORG}"))
        .await;

    // Bo writes twice. Kim's device keeps both, with what the servers
    // keep of each.
    write(&bo, &here, "the first message");
    assert_eq!(next_message(&mut kim).await.2, "the first message");
    write(&bo, &here, "the second message");
    assert_eq!(next_message(&mut kim).await.2, "the second message");
    wait_text(&mut sam, &here, "the second message", true).await;
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    drop(kim);

    // Make the first as a device keeps it when that write failed: with no
    // note of what the servers keep. The history is this device's own
    // file, opened with this device's own key.
    let key = hermod_core::links::store_key(&store).unwrap();
    let mut history = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(dir.path().join("kim.db.history"))
        .pragma("key", hermod_e2ee::cipher_pragma(&key).to_string())
        .connect()
        .await
        .unwrap();
    let noted: i64 = sqlx::query_scalar("SELECT count(*) FROM items WHERE sealed IS NOT NULL")
        .fetch_one(&mut history)
        .await
        .unwrap();
    assert!(noted >= 2, "{noted}");
    // The oldest numbered item from someone else is Bo's first message.
    let changed = sqlx::query(
        "UPDATE items SET sealed = NULL WHERE id =
             (SELECT min(id) FROM items WHERE own = 0 AND seq > 0 AND sealed IS NOT NULL)",
    )
    .execute(&mut history)
    .await
    .unwrap();
    assert_eq!(changed.rows_affected(), 1);
    sqlx::Connection::close(history).await.unwrap();

    let mut kim = Client::with_keys(&servers[1], "Kim", &store).await;
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    kim.send(Command::History(there.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let id_of = |text: &str| {
        items
            .iter()
            .find(|i| {
                !i.own && i.seq > 0 && matches!(&i.kind, ItemKind::Text { text: t } if t == text)
            })
            .unwrap_or_else(|| panic!("{text}: {items:?}"))
            .id
    };
    let (old, new) = (id_of("the first message"), id_of("the second message"));

    // The first: gone from everyone's devices, and Kim is
    // told what stays.
    kim.send(Command::DeleteItem {
        conversation: there.clone(),
        id: old,
        everywhere: true,
    });
    kim.wait(|e| *e == Event::Say(TOLD.into())).await;
    wait_text(&mut sam, &here, "the first message", false).await;
    wait_text(&mut bo, &here, "the first message", false).await;
    wait_text(&mut kim, &there, "the first message", false).await;

    // The one from after is named to the servers, so nothing of the
    // kind is said.
    kim.send(Command::DeleteItem {
        conversation: there.clone(),
        id: new,
        everywhere: true,
    });
    wait_text(&mut sam, &here, "the second message", false).await;
    wait_text(&mut bo, &here, "the second message", false).await;
    wait_text(&mut kim, &there, "the second message", false).await;
    // Said once, for the first of the two.
    let said = kim
        .earlier()
        .iter()
        .filter(|e| e.starts_with("Say(\"Deleted on the devices of everyone in the channel."))
        .count();
    assert_eq!(said, 1, "{:?}", kim.earlier());
}

/// A list of servers started right after an admin is added, while that
/// change is still on its way, keeps the new admin's server on it.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_list_started_right_after_a_new_admin_keeps_their_server() {
    use hermod_proto::moderation::Level;
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let there = Target::Channel(chan("Lobby", ORG));
    for client in [&mut kim, &mut bo] {
        client.send(Command::AddChannel(chan("Lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;
    // Sam's app knows Kim's keys, so making her staff goes at once.
    sam.send(Command::AddContact(at("Kim", NET)));
    sam.wait_say("You can talk once they accept your contact request.")
        .await;
    let at_home = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };
    sam.send(at_home(Moderate::Staff(at("Kim", NET), Some(Level::Admin))));
    sam.send(at_home(Moderate::AllowServer(ORG.into())));
    sam.wait_say(&format!(
        "Lobby now takes people only from these servers: {ORG}, {NET}."
    ))
    .await;
    // Bo is put out once the list holds, so he is told why, and the
    // channel leaves his list.
    bo.wait_say(&format!(
        "You are not allowed in #Lobby@{ORG}: banned, or your server is not allowed there."
    ))
    .await;
    bo.wait_lists(|channels, _| channels.is_empty()).await;
    kim.wait_say(&format!("You are now an Admin of #Lobby@{ORG}"))
        .await;
    let kicked: Vec<&String> = kim
        .earlier()
        .iter()
        .filter(|e| e.contains("kicked") || e.contains("not allowed"))
        .collect();
    assert!(kicked.is_empty(), "{kicked:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_takes_people_only_from_the_servers_on_its_list() {
    use hermod_proto::moderation::Level;
    let servers = start_federated(&[ORG, NET, EDU], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let home = RogueHub::before(&servers[0]).await;
    let mut sam = Client::logged_in(&home.addr, "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[2], "Bo").await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let here = Target::Channel("Lobby".into());
    let there = Target::Channel(chan("Lobby", ORG));
    for client in [&mut kim, &mut bo] {
        client.send(Command::AddChannel(chan("Lobby", ORG)));
        client.wait(|e| *e == Event::Secured(there.clone())).await;
    }
    sam.wait_online("Lobby", 2).await;
    let at_home = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };
    let from_afar = |what| Command::Moderate {
        channel: chan("Lobby", ORG),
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
    ask_until_looked_up(&mut sam, || at_home(staff.clone()), "is now an Admin").await;
    kim.wait_say(&format!("You are now an Admin of #Lobby@{ORG}"))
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
        "You are not allowed in #Lobby@{ORG}: banned, or your server is not allowed there."
    ))
    .await;
    bo.wait_lists(|channels, _| channels.is_empty()).await;
    sam.send(at_home(Moderate::AllowServer(NET.into())));
    sam.wait_say(&format!("{NET} is on Lobby's list of servers already."))
        .await;
    wait_rules_say(
        &mut kim,
        &chan("Lobby", ORG),
        &format!("Takes people only from these servers: {ORG}, {NET}."),
    )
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
        "#Lobby@{ORG} is on {ORG}. A channel's own server stays on its list."
    ))
    .await;
    kim.send(from_afar(Moderate::RemoveServer(NET.into())));
    kim.wait_say("You cannot take your own server off the list.")
        .await;

    // An admin on another server lets the third server in, and its
    // people join again.
    kim.send(from_afar(Moderate::AllowServer(EDU.into())));
    kim.wait_say(&format!("#Lobby@{ORG} takes people from {EDU} too."))
        .await;
    sam.wait(|e| matches!(e, Event::Lists { channels, .. } if channels.iter().any(|c| c.name == "Lobby")))
        .await;
    let mut tries = 0;
    loop {
        bo.send(Command::AddChannel(chan("Lobby", ORG)));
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
    bo.wait_say(&format!("You are not allowed in #Lobby@{ORG}"))
        .await;
    // Kim can be removed before Sam gets his own confirmation.
    let confirmed = home.hold_next("Sam", |e| {
        matches!(
            e,
            hermod_proto::RoomEvent::ChannelChanged { edit: Some(_), .. }
        )
    });
    sam.send(at_home(Moderate::RemoveServer(NET.into())));
    kim.wait_say(&format!("You are not allowed in #Lobby@{ORG}"))
        .await;
    kim.wait_lists(|channels, _| channels.is_empty()).await;
    let confirmed = tokio::time::timeout(WAIT, confirmed)
        .await
        .unwrap()
        .unwrap();
    sam.send(at_home(Moderate::Show));
    // A subsequent local command must not find the old summary queued.
    sam.send(Command::History(here.clone()));
    sam.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.contains("Takes people only from")),
            "Show answered before Sam received the new roster"
        );
        matches!(e, Event::History { .. })
    })
    .await;
    home.tell("Sam", confirmed);
    sam.wait_say(&format!("Took {NET} off Lobby's list of servers."))
        .await;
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
        kim.send(Command::AddChannel(chan("Lobby", ORG)));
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

async fn reports_of(staff: &mut Client, count: usize) -> Vec<hermod_proto::CaseSummary> {
    staff.send(Command::Send(hermod_proto::ClientMessage::Admin(
        hermod_proto::AdminRequest::State,
    )));
    let Event::Admin { reports, .. } = staff
        .wait(|e| matches!(e, Event::Admin { reports, .. } if reports.len() == count))
        .await
    else {
        unreachable!()
    };
    reports
}

/// The report a request makes, in words, as its reporter reads it
/// before it is sent.
async fn review(client: &mut Client, request: &ReportRequest) -> String {
    client.send(Command::ReportReview(request.clone()));
    let Event::ReportReview { text, .. } = client
        .wait(|e| matches!(e, Event::ReportReview { .. }))
        .await
    else {
        unreachable!()
    };
    text
}

/// Evidence is delivered only after the moderator requests this one case.
async fn read_in_full(staff: &mut Client, number: u32) -> Box<hermod_proto::CaseDetail> {
    staff.send(Command::StaffReport {
        number,
        act: ReportAct::Show,
    });
    let Event::CaseDetail { detail, .. } = staff
        .wait(|e| matches!(e,Event::CaseDetail {number:n,..} if *n==number))
        .await
    else {
        unreachable!()
    };
    detail
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_is_passed_on_to_another_server_as_its_reporter_allows() {
    use hermod_core::commands::{self, Pick, ReportOptions};
    use hermod_proto::{CaseSubject, ReportOutcome, ReportState, ReportedKind};
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Bo"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[0], "Bo").await;
    let mut root = Client::logged_in(&servers[0], "Rae").await;
    let mut their_root = Client::logged_in(&servers[1], "Rae").await;
    let (to_kim, to_sam) = befriend_across(&mut sam, &mut kim).await;
    write(&kim, &to_sam, "buy now");
    next_message(&mut sam).await;
    write(&sam, &to_kim, "stop it");
    next_message(&mut kim).await;
    write(&kim, &to_sam, "last chance");
    next_message(&mut sam).await;
    kim.send(Command::TalkStart(to_sam.clone()));
    kim.wait(|e| matches!(e, Event::Talking { on: true, .. }))
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    sam.wait_say("done").await;
    write(&kim, &to_sam, "not in the report");
    next_message(&mut sam).await;

    // Sam reports what Kim wrote and said, from the history shown: the
    // four items he names, and nothing else of the conversation.
    sam.send(Command::History(to_kim.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let numbered = |n: usize| Pick::Number(n).of(&items);
    // He lets his server's admins pass it on: left alone, a report
    // stays on his server.
    assert_eq!(
        ReportOptions::default().forward,
        hermod_core::engine::ReportForward::No
    );
    let options = ReportOptions {
        note: "Every day.".into(),
        forward: hermod_core::engine::ReportForward::Allowed,
        ..ReportOptions::default()
    };
    let Ok(Command::ReportReview(request)) = commands::report_items(
        Some(to_kim.clone()),
        &items,
        vec![numbered(1), numbered(2), numbered(3), numbered(4)],
        options,
    ) else {
        panic!("the items make a report");
    };
    // He reads it first, exactly as it goes. Nothing is sent by that.
    let text = review(&mut sam, &request).await;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("To: the Admins of {ORG}"));
    assert!(
        lines[1].eq_ignore_ascii_case(&format!("From: you, sam@{ORG}")),
        "{text}"
    );
    assert!(
        lines[2].eq_ignore_ascii_case(&format!("About: kim@{NET}")),
        "{text}"
    );
    // Kim is a contact of his.
    assert_eq!(lines[3], "What happened: Harassment or threats");
    assert_eq!(
        lines[4],
        "Staff can't read or hear your conversations. If someone reports a message, staff see what that person chose to send them."
    );
    assert_eq!(
        lines[5],
        "The server's staff include its Owners, Admins and Moderators."
    );
    assert_eq!(
        lines[6],
        "Your server automatically closes an open report after 180 days and deletes its contents then. If staff resolve it first, the server keeps the note, items and recordings for up to 90 days after resolution. Withdrawal removes the contents. The summary stays for 365 days after resolution or withdrawal. Staff actions stay on record for 730 days."
    );
    assert!(
        lines[7].starts_with("In: your conversation with "),
        "{text}"
    );
    assert_eq!(lines[8], "4 items:");
    assert!(lines[9].ends_with(": buy now"), "{text}");
    assert!(
        lines[10].starts_with("You, ") && lines[10].ends_with(": stop it"),
        "{text}"
    );
    assert!(lines[11].ends_with(": last chance"), "{text}");
    // What she said goes as a plain recording, made from what his
    // device played.
    assert!(
        lines[12].contains(", voice, ") && lines[12].ends_with(", recording included"),
        "{text}"
    );
    assert_eq!(lines[13], "Your note: Every day.");
    assert_eq!(
        lines[14],
        format!(
            "{ORG}'s Admins may pass this on to {NET}'s Admins, without your name and without your note."
        )
    );
    assert_eq!(
        lines[15],
        "A receiving server sets its own retention period. Taking this report back cannot erase a copy already passed on."
    );
    assert_eq!(lines.len(), 16, "{text}");
    assert!(!text.contains("not in the report"), "{text}");
    assert!(reports_of(&mut root, 0).await.is_empty());
    // Without the recording, the report says only that she talked.
    let mut quiet = request.clone();
    for pick in &mut quiet.items {
        pick.audio = false;
    }
    assert!(
        review(&mut sam, &quiet)
            .await
            .lines()
            .any(|l| l.ends_with(", recording left out"))
    );
    // Kept on his server, as a report is unless he says otherwise,
    // the review says so.
    let here = ReportRequest {
        forward: hermod_core::engine::ReportForward::default(),
        ..request.clone()
    };
    assert!(
        review(&mut sam, &here)
            .await
            .ends_with("Not passed on to other servers.")
    );
    // Nobody reports themselves, or Echo.
    for (who, said) in [
        ("Sam", "You cannot report yourself."),
        ("Echo", "Echo cannot be reported."),
    ] {
        sam.send(Command::ReportReview(ReportRequest::about(
            ReportWho::Person(who.into()),
            None,
        )));
        sam.wait_say(said).await;
    }

    review_and_send(&mut sam, request).await;
    sam.wait_say(&format!("Report sent to {ORG}'s Admins."))
        .await;
    // An account made in the last day sends one report a day.
    review_and_send(
        &mut sam,
        ReportRequest::about(ReportWho::Person("Bo".into()), None),
    )
    .await;
    sam.wait_say("You have sent many reports recently. Try again later.")
        .await;

    // His server's admins are sent it without being asked, with a
    // number that is its own on this device.
    root.wait_say("A new report is waiting.").await;
    let reports = reports_of(&mut root, 1).await;
    let report = read_in_full(&mut root, 1).await;
    assert_eq!(report.summary, reports[0]);
    assert!(report.from.eq_ignore_ascii_case(&at("sam", ORG)));
    assert!(
        matches!(&report.summary.about, CaseSubject::Person { address } if address.eq_ignore_ascii_case(&at("kim", NET)))
    );
    assert_eq!(report.note, "Every day.");
    assert_eq!(report.destination.as_deref(), Some(NET));
    let words: Vec<&str> = report
        .items
        .iter()
        .map(|i| match &i.kind {
            ReportedKind::Text { text } => text.as_str(),
            _ => "",
        })
        .collect();
    assert_eq!(words, ["buy now", "stop it", "last chance", ""]);
    assert!(report.items.iter().all(|i| i.seq.is_none()));
    // The recording stays on the server: a moderator's app is told how
    // large it is, and is not sent it.
    assert!(
        matches!(
            report.items[3].kind,
            ReportedKind::Voice { audio: None, kept_audio, .. } if kept_audio > 0
        ),
        "{:?}",
        report.items[3]
    );
    let full = commands::report_in_full(&report, 1);
    assert!(full.last().unwrap().contains("staff web page"));
    assert!(full[0].starts_with("Report 1, "), "{full:?}");
    assert!(full.iter().any(|l| l.ends_with(": buy now")), "{full:?}");
    assert!(
        full.contains(&"The reporter's note: Every day.".to_string()),
        "{full:?}"
    );
    assert!(
        full.iter()
            .any(|l| l.contains(", voice, ") && l.contains(", recording kept on the server, ")),
        "{full:?}"
    );
    assert!(
        full.contains(&format!(
            "{NET} is another server; the reporter allows passing it on, without their name or their note."
        )),
        "{full:?}"
    );
    root.send(Command::StaffReport {
        number: 2,
        act: ReportAct::Show,
    });
    root.wait_say("There is no report 2 waiting.").await;

    // Passed on: the other server's admins get what Kim wrote under
    // her address, what Sam wrote without his, and no note.
    let forward = Command::StaffReport {
        number: 1,
        act: ReportAct::Forward,
    };
    root.send(forward.clone());
    // The server names the report by its id; the app says its number.
    root.wait_say(&format!(
        "Passed report 1 on to {NET}, without the reporter's name and without their note."
    ))
    .await;
    root.send(forward.clone());
    root.wait_say(&format!("Report 1 was already passed on to {NET}."))
        .await;
    their_root
        .wait_say(&format!("A new report is waiting, passed on by {ORG}."))
        .await;
    let summaries = reports_of(&mut their_root, 1).await;
    let theirs = read_in_full(&mut their_root, 1).await;
    assert_eq!(theirs.summary, summaries[0]);
    assert_eq!(theirs.from, "");
    assert_eq!(theirs.note, "");
    assert_eq!(theirs.forwarded_by.as_deref(), Some(ORG));
    assert_ne!(
        theirs.summary.id, report.summary.id,
        "an id of that server's own"
    );
    let from: Vec<&str> = theirs.items.iter().map(|i| i.from.as_str()).collect();
    assert!(from[0].eq_ignore_ascii_case(&at("kim", NET)), "{from:?}");
    assert_eq!(from[1], "The reporter");
    assert!(from[2].eq_ignore_ascii_case(&at("kim", NET)), "{from:?}");
    assert!(from[3].eq_ignore_ascii_case(&at("kim", NET)), "{from:?}");
    assert!(matches!(
        theirs.items[3].kind,
        ReportedKind::Voice { audio: None, kept_audio, .. } if kept_audio > 0
    ));
    // That server does not host the conversation: the items' numbers
    // would mean nothing there.
    assert!(theirs.items.iter().all(|i| i.seq.is_none()));
    let queue = commands::report_lines(&summaries, &[1], 0);
    assert!(!queue[1].contains(ORG));
    let lines = commands::report_in_full(&theirs, 1);
    assert!(lines[0].ends_with(&format!("from someone on {ORG}, who is not named")));
    assert!(
        lines
            .iter()
            .any(|line| line.to_lowercase().contains(&format!("about: kim@{NET}")))
    );
    assert!(lines.contains(&format!("Passed on by {ORG}.")));
    their_root.send(forward);
    their_root
        .wait_say(&format!(
            "Report 1 was passed on to this server by {ORG}. It is not passed on again."
        ))
        .await;

    // Resolved: the reporter is told that it was looked at, not what
    // was made of it, and his list says the same.
    root.send(Command::StaffReport {
        number: 1,
        act: ReportAct::Resolve(ReportOutcome::Acted),
    });
    root.wait_say("Report 1 is resolved: acted on.").await;
    sam.wait_say(&format!(
        "{ORG}'s Admins have looked at your report about Kim"
    ))
    .await;
    sam.send(Command::SentReports);
    let Event::SentReports { reports, lines } =
        sam.wait(|e| matches!(e, Event::SentReports { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].state, ReportState::Resolved);
    assert!(
        lines[0].starts_with(&format!("1. To {ORG}, about Kim"))
            && lines[0].ends_with(", looked at"),
        "{lines:?}"
    );
    assert!(reports_of(&mut root, 0).await.is_empty());
    // It is no longer his to take back.
    sam.send(Command::WithdrawReport(1));
    sam.wait_say("That report is no longer open, so it cannot be taken back.")
        .await;

    // Bo reports a channel, then takes the report back: the admins
    // no longer have it.
    bo.send(Command::CreateChannel("#Lobby".into()));
    let lobby = Target::Channel("Lobby".into());
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    let mut about_lobby =
        ReportRequest::about(ReportWho::Channel("Lobby".into()), Some(lobby.clone()));
    about_lobby.category = Some(hermod_proto::ReportCategory::Spam);
    about_lobby.welcome = true;
    let text = review(&mut bo, &about_lobby).await;
    assert!(text.contains(&format!("About: #Lobby@{ORG}")), "{text}");
    assert!(text.contains("What happened: Spam"), "{text}");
    assert!(text.contains("In: the channel Lobby"), "{text}");
    assert!(text.contains("No items."), "{text}");
    assert!(text.ends_with("Not passed on to other servers."), "{text}");
    bo.send(Command::Report(about_lobby));
    bo.wait_say(&format!("Report sent to {ORG}'s Admins."))
        .await;
    let waiting = reports_of(&mut root, 1).await;
    assert!(
        matches!(&waiting[0].about, CaseSubject::Channel { address } if *address == format!("#Lobby@{ORG}"))
    );
    assert_eq!(read_in_full(&mut root, 2).await.summary, waiting[0]);
    bo.send(Command::WithdrawReport(1));
    bo.wait_say("There is no report 1 in the list of reports you sent.")
        .await;
    bo.send(Command::SentReports);
    let Event::SentReports { lines, .. } =
        bo.wait(|e| matches!(e, Event::SentReports { .. })).await
    else {
        unreachable!()
    };
    assert!(
        lines[0].starts_with(&format!("1. To {ORG}, about the channel Lobby, "))
            && lines[0].ends_with(", received"),
        "{lines:?}"
    );
    bo.send(Command::WithdrawReport(1));
    bo.wait_say(&format!(
        "Report taken back. What it held is deleted from {ORG}."
    ))
    .await;
    assert!(reports_of(&mut root, 0).await.is_empty());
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
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    kim.send(Command::AddChannel(chan("lobby", ORG)));
    let there = Target::Channel(chan("Lobby", ORG));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    kim.wait_online(&chan("Lobby", ORG), 1).await;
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

/// When a member invites someone across servers, the newcomer's own
/// admission can arrive before its directory answer about the inviter.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_invitation_waits_for_the_inviters_device_list() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let hub = RogueHub::before(&servers[1]).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    sam.send(Command::CreatePrivateChannel("#Den".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Den".into())))
        .await;
    sam.send(Command::ChannelLink("Den".into()));
    let Event::ChannelLink { link, .. } =
        sam.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    let there = Target::Channel(chan("Den", ORG));
    kim.send(Command::JoinLink(link));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    kim.send(Command::ChannelLink(chan("Den", ORG)));
    let Event::ChannelLink { link, .. } =
        kim.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    // Both are on NET, so the directory names Kim without a domain.
    hub.holds_entry_to("Bo", "Kim");
    bo.send(Command::JoinLink(link));
    let first = bo.wait(|e| {
        matches!(e, Event::Say(s) if s.contains("Checking a new device") || s.contains("until an unverified device"))
            || *e == Event::Secured(there.clone())
    }).await;
    assert!(
        matches!(first, Event::Say(ref s) if s.contains("Checking a new device")),
        "{first:?}"
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        while hub.lookups_held() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("waiting for directory answers");
    hub.lets_lookups_go();
    bo.wait(|e| *e == Event::Secured(there.clone())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invite_link_brings_someone_on_another_server_in_once() {
    use hermod_core::engine::LinkTerms;
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[1], "Bo").await;
    sam.send(Command::CreatePrivateChannel("#Den".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Den".into())))
        .await;
    sam.send(Command::CreateChannelLink {
        channel: "Den".into(),
        terms: LinkTerms {
            expires_in: Some(3600),
            uses: Some(1),
            label: None,
            ..LinkTerms::default()
        },
    });
    let Event::ChannelLink { link, private, .. } =
        sam.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    assert!(private);
    assert!(link.contains(ORG), "{link}");

    // The channel's server takes the ticket from an account of the
    // other server, once.
    let there = Target::Channel(chan("Den", ORG));
    kim.send(Command::JoinLink(link.clone()));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    bo.send(Command::JoinLink(link));
    bo.wait_say(&format!(
        "This invite link has been used up. Ask one of the Admins of Den on {ORG} for a new one."
    ))
    .await;

    // Kim, a member there now, makes a link of her own, which the
    // channel's server keeps and Bo comes in with.
    kim.send(Command::ChannelLink(chan("Den", ORG)));
    let Event::ChannelLink { link, about, .. } =
        kim.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(about, "It lasts 7 days and lets 25 people in.");
    bo.send(Command::JoinLink(link));
    bo.wait(|e| *e == Event::Secured(there.clone())).await;
    sam.send(Command::ChannelLinks("Den".into()));
    let Event::ChannelLinks { links, .. } =
        sam.wait(|e| matches!(e, Event::ChannelLinks { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].by, at("kim", NET));
    assert_eq!((links[0].uses_left, links[0].used), (Some(24), 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_on_another_server_finds_a_listed_channel_and_asks_to_join() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    // Rae is on the staff of its server, and so lists a channel there.
    let mut root = Client::logged_in(&servers[0], "Rae").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[1], "Bo").await;
    root.send(Command::CreatePrivateChannel("#Den".into()));
    let den = Target::Channel("Den".into());
    root.wait(|e| *e == Event::Secured(den.clone())).await;
    root.send(Command::CreateChannel("#Lobby".into()));
    root.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    root.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::List {
            description: Some("For the choir".into()),
        },
    });
    root.wait_say(&format!(
        "Den is on {ORG}'s public list as Den, with this description: For the choir"
    ))
    .await;

    // The other server's accounts see the list, public channels and all.
    kim.send(Command::PublicChannels(Some(ORG.into())));
    let Event::PublicChannels {
        domain,
        channels,
        lines,
        ..
    } = kim
        .wait(|e| matches!(e, Event::PublicChannels { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(domain.as_deref(), Some(ORG));
    assert_eq!(channels.len(), 2);
    assert_eq!(lines, ["Den: private. For the choir", "Lobby: public"]);
    kim.send(Command::PublicChannels(Some(UNREACHABLE.into())));
    kim.wait_say(&format!(
        "{UNREACHABLE} could not be reached. Try again later."
    ))
    .await;
    // Their own server has nothing on its list, and a remote account
    // lists nothing on another server's.
    kim.send(Command::PublicChannels(None));
    kim.wait(|e| {
        matches!(e, Event::PublicChannels { domain: None, channels, lines, .. }
            if channels.is_empty()
                && lines == &["Your server has no channels on its public list."])
    })
    .await;

    // Joining by its address says to ask; asking reaches its admins.
    let there = chan("Den", ORG);
    kim.send(Command::AddChannel(there.clone()));
    kim.wait_say(&format!(
        "Den on {ORG} is a private channel. Ask to join it, and its Admins can let you in."
    ))
    .await;
    kim.send(Command::AskToJoin(there.clone()));
    kim.wait_say(&format!("Asked to join Den on {ORG}.")).await;
    root.wait_say("asks to join Den.").await;
    root.send(Command::JoinRequests("Den".into()));
    let Event::JoinRequests { waiting, .. } = root
        .wait(|e| matches!(e, Event::JoinRequests { asked: true, .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].address.to_lowercase(), at("kim", NET));
    kim.send(Command::AskToJoin(there.clone()));
    kim.wait_say(&format!(
        "You have asked to join Den on {ORG} already. Its Admins have not answered."
    ))
    .await;
    // The asker's keys were asked for when the request came.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    root.send(Command::AnswerJoinRequest {
        channel: "Den".into(),
        who: at("kim", NET),
        let_in: true,
    });
    root.wait_say("Invited kim").await;
    kim.wait_say(&format!(
        "to Den on {ORG}. A private channel made by Rae@{ORG}. It is not one of {ORG}'s own channels."
    ))
    .await;
    let Event::Invitations { waiting, .. } = kim
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if !waiting.is_empty()))
        .await
    else {
        unreachable!()
    };
    kim.send(Command::AcceptInvitation(waiting[0].id.clone()));
    kim.wait(|e| *e == Event::Secured(Target::Channel(there.clone())))
        .await;
    // A member on another server is not its owner, and lists nothing.
    kim.send(Command::Moderate {
        channel: there.clone(),
        what: Moderate::Unlist,
    });
    kim.wait_say(&format!(
        "Only {there}'s Owners, Admins and Moderators can do that."
    ))
    .await;

    // Bo is declined, and told only that.
    bo.send(Command::AskToJoin(there.clone()));
    bo.wait_say(&format!("Asked to join Den on {ORG}.")).await;
    root.wait_say("asks to join Den.").await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    root.send(Command::AnswerJoinRequest {
        channel: "Den".into(),
        who: at("bo", NET),
        let_in: false,
    });
    root.wait_say("They are told only that it was declined.")
        .await;
    bo.wait_say(&format!("Your request to join Den on {ORG} was declined."))
        .await;
}

/// A channel on one server only is out of reach of every other server:
/// its name looks up as a missing one does, and nobody there is
/// invited, linked or put on its staff. Its owner opens it, which moves
/// it for its members, and then it is joined from anywhere.
#[tokio::test(flavor = "multi_thread")]
async fn a_channel_on_one_server_only_is_out_of_reach_until_its_owner_opens_it() {
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut bo = Client::logged_in(&servers[0], "Bo").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let lobby = Target::Channel("Lobby".into());
    let moderate = |channel: &str, what| Command::Moderate {
        channel: channel.into(),
        what,
    };
    let reach = |channels: &[hermod_proto::ChannelInfo], name: &str| {
        channels
            .iter()
            .find(|c| c.name == name)
            .map(|c| (c.local, c.on.clone()))
    };

    // Channels start on their own server only, where federating too.
    sam.send(Command::CreateChannel("Lobby".into()));
    sam.wait_say("Created Lobby, a public channel on this server only.")
        .await;
    sam.send(Command::CreateChannel("Yard".into()));
    sam.wait_say("Created Yard, a public channel on this server only.")
        .await;
    bo.send(Command::AddChannel("Lobby".into()));
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    sam.wait_online("Lobby", 1).await;

    // From another server, one that is there and one that is not get
    // the same words.
    for name in ["Yard", "Nothing"] {
        kim.send(Command::AddChannel(chan(name, ORG)));
        kim.wait_say(&format!("There is no channel called {}.", chan(name, ORG)))
            .await;
    }

    // Nobody on another server is invited, put on its staff or let in
    // by its list of servers.
    let only = "Lobby is on this server only: people on other servers cannot join it. Open it to other servers first.";
    sam.send(Command::InviteToChannel {
        channel: "Lobby".into(),
        who: at("Kim", NET),
    });
    sam.wait_say(only).await;
    sam.send(moderate(
        "Lobby",
        Moderate::Staff(
            at("Kim", NET),
            Some(hermod_proto::moderation::Level::Moderator),
        ),
    ));
    sam.wait_say(only).await;
    sam.send(moderate("Lobby", Moderate::AllowServer(NET.into())));
    sam.wait_say(only).await;

    // A link to it is for its own server's accounts, and the app of
    // anyone else says so without asking any server.
    sam.send(Command::ChannelLink("Lobby".into()));
    let Event::ChannelLink { link, .. } =
        sam.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    assert!(link.starts_with(&format!(
        "https://{}/open#local-channel/{ORG}/Lobby",
        servers[0].addr
    )));
    kim.send(Command::JoinLink(link.clone()));
    kim.wait_say(&format!(
        "That link is for a channel that is on {ORG} only. People on other servers cannot join it."
    ))
    .await;

    // Its owner opens it: it moves, and its members follow.
    bo.send(moderate("Lobby", Moderate::OpenToServers));
    bo.wait_say("owner").await;
    sam.send(moderate("Lobby", Moderate::OpenToServers));
    let opened = format!(
        "Lobby is open to other servers now, as {}. Links to it that were made before no longer work.",
        chan("Lobby", ORG)
    );
    sam.wait_say(&opened).await;
    bo.wait_say(&opened).await;
    for client in [&mut sam, &mut bo] {
        let (channels, _) = client
            .wait_lists(|c, _| reach(c, "Lobby").is_some_and(|(local, _)| !local))
            .await;
        assert_eq!(
            reach(&channels, "Lobby"),
            Some((false, Some(ORG.to_string())))
        );
        // Each is in the new room, with the other.
        client
            .wait_lists(|c, _| {
                c.iter()
                    .any(|c| c.name == "Lobby" && !c.local && c.online >= 1)
            })
            .await;
    }
    sam.send(moderate("Lobby", Moderate::OpenToServers));
    sam.wait_say("Lobby is open to other servers already.")
        .await;
    sam.send(moderate("Lobby", Moderate::Show));
    sam.wait_say(&format!("On {ORG}, open to people on other servers."))
        .await;

    // Now it is found and joined from the other server, and its new
    // link is one anyone can use.
    let there = Target::Channel(chan("Lobby", ORG));
    kim.send(Command::AddChannel(chan("Lobby", ORG)));
    kim.wait(|e| *e == Event::Secured(there.clone())).await;
    sam.send(Command::ChannelLink("Lobby".into()));
    let Event::ChannelLink { link: new_link, .. } =
        sam.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    assert!(new_link.starts_with(&format!(
        "https://{}/open#channel/{ORG}/Lobby",
        servers[0].addr
    )));
    // The old link names a channel that is not there any more.
    let mut root = Client::logged_in(&servers[0], "Rae").await;
    root.send(Command::JoinLink(link));
    root.wait(|e| matches!(e, Event::Say(_))).await;
    let (channels, _) = root.wait_lists(|_, _| true).await;
    assert!(reach(&channels, "Lobby").is_none(), "{channels:?}");

    // A private channel opens the same way, and then takes someone
    // from the other server.
    let den = Target::Channel("Den".into());
    sam.send(Command::CreatePrivateChannel("Den".into()));
    sam.wait_say("Created the private channel Den, on this server only.")
        .await;
    sam.send(Command::AddContact("Bo".into()));
    bo.wait_say("wants to add you as a contact").await;
    bo.send(Command::AddContact("Sam".into()));
    sam.wait_lists(|_, contacts| contacts.iter().any(|c| c.name == "Bo" && c.mutual))
        .await;
    sam.send(Command::InviteToChannel {
        channel: "Den".into(),
        who: "Bo".into(),
    });
    let Event::Invitations { waiting, .. } = bo
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if !waiting.is_empty()))
        .await
    else {
        unreachable!()
    };
    bo.send(Command::AcceptInvitation(waiting[0].id.clone()));
    bo.wait(|e| *e == Event::Secured(den.clone())).await;
    sam.send(Command::InviteToChannel {
        channel: "Den".into(),
        who: at("Kim", NET),
    });
    sam.wait_say("Den is on this server only").await;
    sam.send(moderate("Den", Moderate::OpenToServers));
    sam.wait_say(&format!(
        "Den is open to other servers now, as {}.",
        chan("Den", ORG)
    ))
    .await;
    // Bo's app learns it from the server once it is in the new room.
    let (channels, _) = bo
        .wait_lists(|c, _| reach(c, "Den").is_some_and(|(local, _)| !local))
        .await;
    assert_eq!(
        reach(&channels, "Den"),
        Some((false, Some(ORG.to_string())))
    );
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    sam.send(Command::InviteToChannel {
        channel: "Den".into(),
        who: at("Kim", NET),
    });
    let Event::Invitations { waiting, .. } = kim
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if !waiting.is_empty()))
        .await
    else {
        unreachable!()
    };
    kim.send(Command::AcceptInvitation(waiting[0].id.clone()));
    kim.wait(|e| *e == Event::Secured(Target::Channel(chan("Den", ORG))))
        .await;
}

/// An account that is local to its server reaches no other server and
/// is not found from one, by its own choice or its admins', and comes
/// back when that ends.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_local_to_its_server_reaches_no_other_server() {
    use hermod_proto::{AdminRequest, ClientMessage};
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    servers[0].run(&["user", "make-admin", "Sam"], "");
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("bo.db");
    let sam_store = dir.path().join("sam.db");
    let mut sam = Client::with_keys(&servers[0], "Sam", &sam_store).await;
    let mut bo = Client::with_keys(&servers[0], "Bo", &store).await;
    let mut root = Client::logged_in(&servers[0], "Rae").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut net_bo = Client::logged_in(&servers[1], "Bo").await;
    let (to_kim, to_sam) = befriend_across(&mut sam, &mut kim).await;
    sam.send(Command::AddContact("Bo".into()));
    bo.wait_say("wants to add you as a contact").await;
    bo.send(Command::AddContact("Sam".into()));
    sam.wait_lists(|_, contacts| {
        contacts
            .iter()
            .any(|c| c.name == "Bo" && c.mutual && c.online)
    })
    .await;
    bo.wait_lists(|_, contacts| {
        contacts
            .iter()
            .any(|c| c.name == "Sam" && c.mutual && c.online)
    })
    .await;
    let lobby = Target::Channel("Lobby".into());
    sam.send(Command::CreateChannel("#Lobby".into()));
    sam.wait(|e| *e == Event::Secured(lobby.clone())).await;
    sam.send(Command::CreateChannel("Den".into()));
    sam.wait_say("Created Den, a public channel on this server only.")
        .await;
    let local = |on| Command::SetLocalAccount { on, review: None };
    let told = |on, locked| Event::LocalAccount {
        on,
        locked,
        domain: ORG.into(),
    };
    let cannot_reach =
        |whom: &str| format!("Your account is local to {ORG}, so it cannot reach {whom}.");

    // Lobby still has only Sam's device. Sam is also an ordinary
    // member of Workshop, which has to be left for real.
    let workshop = Target::Channel("Workshop".into());
    root.send(Command::CreateChannel("#Workshop".into()));
    root.wait(|e| *e == Event::Secured(workshop.clone())).await;
    sam.send(Command::AddChannel("#Workshop".into()));
    sam.wait(|e| *e == Event::Secured(workshop.clone())).await;
    root.wait_say("Sam joined Workshop").await;
    sam.send(local(true));
    let Event::Confirm { question, command } =
        sam.wait(|e| matches!(e, Event::Confirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(
        question,
        format!(
            "Make this account local to {ORG}? You keep ownership and membership of Lobby. You cannot reach it while the account is local. You leave Workshop and must join again to return. Contacts on other servers stay in your list and cannot be reached."
        )
    );
    // A second review supersedes the first. An old reply cannot sign
    // the departure for any of the channels in the new one.
    sam.send(local(true));
    let Event::Confirm {
        command: next,
        question: same,
    } = sam.wait(|e| matches!(e, Event::Confirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(same, question);
    sam.send(*command);
    sam.wait_say("That review is no longer current").await;
    sam.send(*next);
    sam.wait_say("Left Workshop.").await;
    root.wait_say("Sam left Workshop.").await;
    sam.wait(|e| *e == told(true, false)).await;
    sam.wait_say(&format!(
        "This account is local to {ORG}. Your contacts on other servers stay in your list and cannot be reached."
    ))
    .await;
    // Kim and the owned channel are unreachable. The other channel
    // is gone, while the server-only channel is still reachable.
    let (channels, contacts) = sam
        .wait_lists(|channels, contacts| {
            contacts
                .iter()
                .any(|c| c.name == at("Kim", NET) && c.local_account)
                && channels.iter().any(|c| c.name == "Lobby" && c.unreachable)
                && !channels.iter().any(|c| c.name == "Workshop")
        })
        .await;
    assert!(
        channels.iter().any(|c| c.name == "Den" && !c.unreachable),
        "{channels:?}"
    );
    let reachable = contacts.iter().find(|c| c.name == "Bo").unwrap();
    assert!(!reachable.local_account, "{reachable:?}");
    // To Kim, Sam is not there.
    kim.wait_lists(|_, contacts| {
        contacts
            .iter()
            .any(|c| c.name == at("Sam", ORG) && !c.online)
    })
    .await;

    // What would reach another server, or a channel one can reach, is
    // refused with whom it cannot reach.
    sam.send(Command::AddContact(at("Bo", NET)));
    sam.wait_say(&cannot_reach(&at("bo", NET))).await;
    write(&sam, &to_kim, "are you there");
    sam.wait_say(&cannot_reach(&at("Kim", NET))).await;
    sam.send(Command::TalkStart(to_kim.clone()));
    assert_eq!(
        sam.wait(common::is_talking).await,
        common::talking(false, &to_kim)
    );
    sam.wait_say(&cannot_reach(&at("Kim", NET))).await;
    sam.send(Command::AddChannel(chan("Yard", NET)));
    sam.wait_say(&cannot_reach(&chan("Yard", NET))).await;
    sam.send(Command::PublicChannels(Some(NET.into())));
    sam.wait_say(&cannot_reach(NET)).await;
    sam.send(Command::AddChannel("#Lobby".into()));
    sam.wait_say(&format!(
        "Your account is local to {ORG}, so it cannot join {}: other servers can reach that channel.",
        chan("Lobby", ORG)
    ))
    .await;
    sam.send(Command::CreateChannel("#Yard".into()));
    sam.wait_say(&format!(
        "Your account is local to {ORG}, so it cannot create a channel that other servers can reach."
    ))
    .await;
    sam.send(local(true));
    sam.wait_say(&format!("This account is local to {ORG} already."))
        .await;

    // Bo has no such channel: nothing is asked. Contacts on the same
    // server go on, local accounts both.
    bo.send(local(true));
    bo.wait(|e| *e == told(true, false)).await;
    let to_bo = Target::Contact("Bo".into());
    write(&sam, &to_bo, "still here");
    assert_eq!(
        next_message(&mut bo).await,
        (
            Target::Contact("Sam".into()),
            at("sam", ORG),
            "still here".into()
        )
    );
    // From another server, Bo is like an account that does not exist.
    for name in ["Bo", "Nobody"] {
        net_bo.send(Command::AddContact(at(name, ORG)));
        net_bo
            .wait_say(&format!(
                "There is no account called {}.",
                at(&name.to_lowercase(), ORG)
            ))
            .await;
    }
    // At the next login the app knows it, and does not say it again.
    bo.send(Command::Quit);
    bo.wait(|e| matches!(e, Event::Closed(_))).await;
    let mut bo = Client::with_keys(&servers[0], "Bo", &store).await;
    bo.send(Command::AddContact(at("Kim", NET)));
    bo.wait_say(&cannot_reach(&at("kim", NET))).await;
    assert!(
        !bo.earlier()
            .iter()
            .any(|e| e.contains("is local to") && !e.contains("cannot reach")),
        "{:?}",
        bo.earlier()
    );

    // Reopen the same key store. No in-memory review or head is
    // available to reconstruct the membership.
    close(&mut sam).await;
    drop(sam);
    let mut sam = Client::with_keys(&servers[0], "Sam", &sam_store).await;
    sam.wait_lists(|channels, _| {
        channels.iter().any(|c| c.name == "Lobby" && c.unreachable)
            && !channels.iter().any(|c| c.name == "Workshop")
    })
    .await;
    // Sam can reach Kim and the owned channel again without a
    // second join. Workshop still needs a fresh admission.
    sam.send(local(false));
    sam.wait(|e| *e == told(false, false)).await;
    sam.wait_say(
        "This account can reach other servers again. Channels you left have to be joined again.",
    )
    .await;
    sam.wait_lists(|channels, contacts| {
        contacts
            .iter()
            .any(|c| c.name == at("Kim", NET) && !c.local_account && c.online)
            && channels.iter().any(|c| c.name == "Lobby" && !c.unreachable)
            && !channels.iter().any(|c| c.name == "Workshop")
    })
    .await;
    write(&sam, &to_kim, "back again");
    assert_eq!(
        next_message(&mut kim).await,
        (to_sam.clone(), at("sam", ORG), "back again".into())
    );
    sam.send(local(false));
    sam.wait_say("This account can reach other servers already.")
        .await;
    write(&sam, &lobby, "same channel");
    sam.wait(|e| {
        matches!(e,Event::Item {item,..} if item.own && item.seq>0)
            && text_of(e).as_deref() == Some("same channel")
    })
    .await;

    // An admin makes the account local. Sam is told who did, the
    // channel stays in the list as one that cannot be reached, and Sam
    // cannot change it back.
    let admin = |local| {
        Command::Send(ClientMessage::Admin(AdminRequest::SetLocalAccount {
            name: "Sam".into(),
            local,
        }))
    };
    root.send(admin(true));
    root.wait_say(&format!("Sam is local to {ORG} now.")).await;
    sam.wait(|e| *e == told(true, true)).await;
    sam.wait_say(&format!(
        "The Admins of {ORG} made this account local to the server. It cannot reach other servers, and your contacts on other servers cannot be reached. Only the Admins can change this."
    ))
    .await;
    sam.wait_lists(|channels, contacts| {
        channels.iter().any(|c| c.name == "Lobby" && c.unreachable)
            && contacts
                .iter()
                .any(|c| c.name == at("Kim", NET) && c.local_account)
    })
    .await;
    sam.send(local(false));
    sam.wait_say(&format!(
        "The Admins of {ORG} made this account local to the server. Only they can change that."
    ))
    .await;
    write(&sam, &lobby, "anyone");
    sam.wait_say("Lobby").await;

    // The admin ends it: the channel and the contact open again.
    root.send(admin(false));
    root.wait_say("Sam can reach other servers again").await;
    sam.wait(|e| *e == told(false, false)).await;
    sam.wait_lists(|channels, contacts| {
        channels.iter().any(|c| c.name == "Lobby" && !c.unreachable)
            && contacts
                .iter()
                .any(|c| c.name == at("Kim", NET) && !c.local_account && c.online)
    })
    .await;
    write(&sam, &to_kim, "and again");
    assert_eq!(
        next_message(&mut kim).await,
        (to_sam, at("sam", ORG), "and again".into())
    );
}

/// A contact link gets its holder's contact request to someone who
/// takes requests from nobody new, on their own server or another,
/// until it is used up, ends or is revoked.
#[tokio::test(flavor = "multi_thread")]
async fn a_contact_link_gets_a_request_past_what_the_account_takes() {
    use hermod_core::engine::{ContactLinkAct, LinkTerms};
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut bo = Client::logged_in(&servers[0], "Bo").await;
    let mut root = Client::logged_in(&servers[0], "Rae").await;
    let near = Client::logged_in(&servers[1], "Sam").await;
    let mut near_bo = Client::logged_in(&servers[1], "Bo").await;
    let mut near_root = Client::logged_in(&servers[1], "Rae").await;
    kim.send(Command::SetInvitesFrom(InvitesFrom::Contacts));
    kim.wait(|e| matches!(e, Event::Invitations { from, .. } if *from == InvitesFrom::Contacts))
        .await;
    let link = |kim: &Client, expires_in, uses| {
        kim.send(Command::ContactLink(ContactLinkAct::Create(LinkTerms {
            expires_in,
            uses,
            label: Some("Choir".into()),
            ..LinkTerms::default()
        })));
    };
    async fn made(kim: &mut Client) -> (String, String) {
        let Event::ContactLink { link, about } =
            kim.wait(|e| matches!(e, Event::ContactLink { .. })).await
        else {
            unreachable!()
        };
        (link, about)
    }
    let kim_address = at("kim", NET);

    // Without a link, a request is dropped, and its sender is not told.
    bo.send(Command::AddContact(at("Kim", NET)));
    bo.wait_say("You can talk once they accept your contact request.")
        .await;

    // One link, for one person.
    link(&kim, Some(3600), Some(1));
    let (first, about) = made(&mut kim).await;
    assert!(
        first.starts_with(&format!(
            "https://{}/open#contact/{NET}/kim?t=",
            servers[1].addr
        )),
        "the link names her address"
    );
    assert_eq!(
        about,
        "It lasts 1 hour and lets 1 person send you a contact request, whatever requests you take otherwise."
    );
    // Sam, on another server, follows it: the app says whom it is for
    // and asks, and Kim gets the request.
    sam.send(Command::AskJoinLink(first.clone()));
    let Event::Confirm { question, command } =
        sam.wait(|e| matches!(e, Event::Confirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(
        question.to_lowercase(),
        format!("this is a contact link for {kim_address}. send them a contact request?")
    );
    sam.send(*command);
    sam.wait_say("You can talk once they accept your contact request.")
        .await;
    kim.wait_say(&format!("sam@{ORG} wants to add you as a contact"))
        .await;
    // It is used up: the next holder's request is dropped.
    root.send(Command::AddContactLink(first.clone()));
    root.wait_say("You can talk once they accept your contact request.")
        .await;

    // A link for five, followed by someone on Kim's own server and by
    // Bo, whose earlier request she never got.
    link(&kim, Some(3600), Some(5));
    let (second, _) = made(&mut kim).await;
    near.send(Command::AddContactLink(second.clone()));
    kim.wait_say("sam wants to add you as a contact. Answer it under Invites and requests, or with contact requests.")
        .await;
    bo.send(Command::AddContactLink(second.clone()));
    kim.wait_say(&format!("bo@{ORG} wants to add you as a contact"))
        .await;
    // Nothing came from Rae, whose link was used up, and Bo's came
    // once, with the link.
    let asked = |kim: &Client, who: &str| {
        let start = format!("say(\"{who} wants to add you");
        kim.earlier()
            .iter()
            .filter(|e| e.to_lowercase().starts_with(&start))
            .count()
    };
    assert_eq!(asked(&kim, &at("rae", ORG)), 0, "{:?}", kim.earlier());
    assert_eq!(asked(&kim, &at("bo", ORG)), 1, "{:?}", kim.earlier());

    // The open links: the first is used up, the second has three left.
    kim.send(Command::ContactLink(ContactLinkAct::List));
    let Event::ContactLinks { links, lines } =
        kim.wait(|e| matches!(e, Event::ContactLinks { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(links.len(), 1);
    assert_eq!(lines[0], "You have 1 open contact link:");
    assert!(
        lines[1].ends_with("label Choir, ends in 59 minutes, 3 uses left, used 2 times.")
            || lines[1].ends_with("label Choir, ends in 1 hour, 3 uses left, used 2 times."),
        "{lines:?}"
    );
    let ticket = second.parse::<hermod_proto::ContactLink>().unwrap().ticket;
    assert!(!format!("{links:?} {lines:?}").contains(&ticket.to_text()));

    // Revoked: it lets nobody else through.
    kim.send(Command::ContactLink(ContactLinkAct::Revoke(links[0].id)));
    kim.wait_say("Revoked 1 contact link. Nobody new can send you a contact request with it. Your contacts stay.")
        .await;
    near_bo.send(Command::AddContactLink(second.clone()));
    near_bo
        .wait_say("You can talk once they accept your contact request.")
        .await;
    kim.send(Command::ContactLink(ContactLinkAct::List));
    kim.wait(|e| {
        matches!(e, Event::ContactLinks { links, lines }
            if links.is_empty() && lines == &["You have no open contact links."])
    })
    .await;

    // One that ends: after its time it lets nobody through.
    link(&kim, Some(1), None);
    let (third, _) = made(&mut kim).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    near_root.send(Command::AddContactLink(third));
    near_root
        .wait_say("You can talk once they accept your contact request.")
        .await;

    // Her own link is no use to her, and a blocked person's request is
    // dropped whatever link it comes with.
    kim.send(Command::AddContactLink(first));
    kim.wait_say("That is your own contact link.").await;
    kim.send(Command::Block(BlockTarget::Person(at("rae", ORG))));
    kim.wait(|e| matches!(e, Event::Blocked { .. })).await;
    link(&kim, None, None);
    let (fourth, about) = made(&mut kim).await;
    assert_eq!(
        about,
        "It does not end and lets any number of people send you a contact request, whatever requests you take otherwise."
    );
    root.send(Command::AddContactLink(fourth.clone()));
    root.wait_say("You can talk once they accept your contact request.")
        .await;
    // What was dropped did not arrive before this one, which does.
    near_root.send(Command::AddContactLink(fourth));
    kim.wait(|e| {
        matches!(e, Event::Say(t) if t.to_lowercase().starts_with("rae")
            && t.contains("wants to add you as a contact"))
    })
    .await;
    assert_eq!(asked(&kim, &at("rae", ORG)), 0, "{:?}", kim.earlier());
    for bo in ["bo", &at("bo", NET)] {
        assert_eq!(asked(&kim, bo), 0, "{:?}", kim.earlier());
    }
    // Rae of her own server: once, with the link that holds, and not
    // with the one that had ended.
    assert_eq!(
        asked(&kim, "rae") + asked(&kim, &at("rae", NET)),
        1,
        "{:?}",
        kim.earlier()
    );

    // Kim makes her account local to her server: a link of hers works
    // for people there, and from another server she is not found.
    kim.send(Command::SetLocalAccount {
        on: true,
        review: None,
    });
    kim.wait(|e| matches!(e, Event::LocalAccount { on: true, .. }))
        .await;
    link(&kim, None, None);
    let (fifth, about) = made(&mut kim).await;
    assert_eq!(
        about,
        format!(
            "It does not end and lets any number of people send you a contact request, whatever requests you take otherwise. Your account is local to {NET}, so the link works only for people on {NET}."
        )
    );
    // Someone on the other server: adding her asks her server afresh,
    // and it does not say she is there, whatever the other server kept
    // of her keys from before.
    let mut far = Client::logged_in(&servers[0], "Kim").await;
    far.send(Command::AddContactLink(fifth.clone()));
    far.wait_say(&format!("There is no account called kim@{NET}."))
        .await;
    near_bo.send(Command::AddContactLink(fifth));
    kim.wait(|e| {
        matches!(e, Event::Say(t) if t.to_lowercase().starts_with("bo")
            && t.contains("wants to add you as a contact"))
    })
    .await;
    assert_eq!(asked(&kim, &at("bo", ORG)), 1, "{:?}", kim.earlier());
    assert_eq!(asked(&kim, &at("kim", ORG)), 0, "{:?}", kim.earlier());
}

/// A guest pass and a listen-only link work for someone on another
/// server as for one of the channel's own: the channel's server holds
/// the guest to the pass and the Listener to listening, through the
/// guest's own server.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_and_a_listener_on_another_server() {
    use hermod_core::engine::{LinkTerms, Moderate};
    let servers = start_federated(&[ORG, NET], |_| String::new()).await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    let mut bo = Client::logged_in(&servers[1], "Bo").await;
    sam.send(Command::CreatePrivateChannel("#Den".into()));
    let den = Target::Channel("Den".into());
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    let there = Target::Channel(chan("Den", ORG));
    let listener = format!(
        "You are a Listener in Den on {ORG}: you hear and read there, and cannot talk, write or react."
    );
    let link = |terms: LinkTerms| Command::CreateChannelLink {
        channel: "Den".into(),
        terms,
    };
    let made = |e: &Event| matches!(e, Event::ChannelLink { .. });

    // Kim joins with a link that makes her a guest for an hour who
    // only listens.
    sam.send(link(LinkTerms {
        uses: Some(1),
        guest: Some(3600),
        listener: true,
        ..LinkTerms::default()
    }));
    let Event::ChannelLink {
        link: pass, about, ..
    } = sam.wait(made).await
    else {
        unreachable!()
    };
    assert_eq!(
        about,
        "It lasts 7 days and lets 1 person in. Whoever joins with it is a guest for 1 hour, and only listens."
    );
    kim.send(Command::JoinLink(pass));
    kim.wait_all(&[
        &|e| *e == Event::Secured(there.clone()),
        &|e| matches!(e, Event::Say(t) if t.starts_with(&format!("Your guest pass for Den on {ORG} ends "))),
        &|e| matches!(e, Event::Say(t) if *t == listener),
    ])
    .await;
    kim.wait_lists(|channels, _| {
        channels
            .iter()
            .any(|c| c.name == chan("Den", ORG) && c.listener && c.guest_until.is_some())
    })
    .await;
    // Sam sees both where he asks who can hear, once Kim's joining has
    // reached his device.
    let hearers = settled!(
        {
            sam.send(Command::WhoCanHear(den.clone()));
            let Event::Audience { hearers, .. } =
                sam.wait(|e| matches!(e, Event::Audience { .. })).await
            else {
                unreachable!()
            };
            hearers
        },
        |hearers| hearers.len() == 1 && hearers[0].listener && hearers[0].guest_until.is_some()
    );
    assert_eq!(hearers.len(), 1, "{hearers:?}");
    assert_eq!(hearers[0].address, at("kim", NET));
    assert!(hearers[0].listener && hearers[0].guest_until.is_some());

    // She talks and writes nowhere there. Nothing reaches Sam.
    kim.send(Command::TalkStart(there.clone()));
    kim.wait(|e| matches!(e, Event::Say(t) if *t == listener))
        .await;
    write(&kim, &there, "hello");
    kim.wait(|e| matches!(e, Event::Say(t) if *t == listener))
        .await;

    // Sam makes her a full member, and then a member whose time does
    // not end: she talks.
    let moderate = |what| Command::Moderate {
        channel: "Den".into(),
        what,
    };
    sam.send(moderate(Moderate::Listener(at("kim", NET), false)));
    kim.wait_say(&format!("You are a full member of Den on {ORG} again"))
        .await;
    sam.send(moderate(Moderate::KeepGuest(at("kim", NET))));
    kim.wait_say(&format!(
        "You are now a member of Den on {ORG}: your guest pass no longer ends."
    ))
    .await;
    kim.send(Command::TalkStart(there.clone()));
    sam.wait_say("talking in Den").await;
    kim.send(Command::TalkStop);
    assert!(
        !sam.earlier().iter().any(|e| e.contains("hello")),
        "a Listener's message came through"
    );

    // Bo joins for a few seconds. The channel's server puts him out
    // when they are over, across servers.
    sam.send(link(LinkTerms {
        uses: Some(1),
        guest: Some(6),
        ..LinkTerms::default()
    }));
    let Event::ChannelLink { link: short, .. } = sam.wait(made).await else {
        unreachable!()
    };
    bo.send(Command::JoinLink(short));
    bo.wait_all(&[&|e| *e == Event::Secured(there.clone()), &|e| {
        matches!(e, Event::Say(t) if t.starts_with(&format!("Your guest pass for Den on {ORG} ends ")))
    }])
    .await;
    bo.wait_up_to(Duration::from_secs(20), |e| {
        matches!(e, Event::Say(t) if t.starts_with(&format!("Your guest pass for Den on {ORG} ended.")))
    })
    .await;
    // The members' devices on both servers take him out of the group,
    // and say why. The channel keeps its key.
    let ended = |e: &Event| matches!(e, Event::Say(t) if t.contains("'s guest pass for ") && t.contains("Den") && t.ends_with(" ended."));
    sam.wait_up_to(Duration::from_secs(20), ended).await;
    kim.wait_up_to(Duration::from_secs(20), ended).await;
    for client in [&sam, &kim] {
        assert!(
            !client
                .earlier()
                .iter()
                .any(|e| e.contains("changed its key")),
            "{:?}",
            client.earlier()
        );
    }
}

/// An owner makes a pairing ticket in their app, the other server's
/// operator enters it on that server's command line, and the two
/// servers' people reach each other.
#[tokio::test(flavor = "multi_thread")]
async fn an_owner_pairs_their_server_with_another() {
    // Each server talks only to the servers on its allow list.
    let servers = start_federated(&[ORG, NET], |_| "mode = \"allowlist\"".into()).await;
    let mut root = Client::logged_in(&servers[0], "Rae").await;
    let mut sam = Client::logged_in(&servers[0], "Sam").await;
    let mut kim = Client::logged_in(&servers[1], "Kim").await;
    sam.send(Command::AddContact(at("Bo", NET)));
    sam.wait_say(&format!(
        "You cannot add bo@{NET}: your server does not talk to {NET}."
    ))
    .await;

    // Someone with no role on the server makes no ticket, and an owner
    // makes only one that lasts up to a day.
    let said = |text: &'static str| move |e: &Event| matches!(e, Event::Say(t) | Event::Warning(t) if t.contains(text));
    sam.send(Command::PairTicket { minutes: None });
    sam.wait(said("Only server staff can do that.")).await;
    for minutes in [0, 1441] {
        root.send(Command::PairTicket {
            minutes: Some(minutes),
        });
        root.wait(said(
            "A pairing ticket lasts from 1 minute to 1440 minutes, which is 24 hours.",
        ))
        .await;
    }
    root.send(Command::PairTicket { minutes: Some(10) });
    let made = root.wait(|e| matches!(e, Event::PairTicket { .. })).await;
    let Event::PairTicket { ticket, about } = made else {
        unreachable!()
    };
    assert!(
        ticket.starts_with(&format!("hermod-pair:{ORG}#")),
        "{about}"
    );
    // "ends at 18:10", or "ends on 16 Dec 00:06" when the ten minutes
    // pass midnight.
    let start = format!("It pairs one server with {ORG}, once, and ends ");
    assert!(
        about.starts_with(&format!("{start}at ")) || about.starts_with(&format!("{start}on ")),
        "{about}"
    );
    assert!(
        about.ends_with("They run hermod-server federation pair use and enter it."),
        "{about}"
    );
    // Nothing the app said before that event holds the ticket.
    let secret = ticket.split_once('#').unwrap().1;
    let (_, before) = root.earlier().split_last().unwrap();
    assert!(before.iter().all(|line| !line.contains(secret)));

    // The other server's operator enters it, and the owner is told.
    servers[1].run(&["federation", "pair", "use"], &format!("{ticket}\n"));
    root.wait(said(
        &*format!("{NET} used a pairing ticket: it is on this server's allow list.").leak(),
    ))
    .await;
    // The running server there reads its lists within seconds.
    tokio::time::sleep(Duration::from_secs(6)).await;
    befriend_across(&mut sam, &mut kim).await;
}
