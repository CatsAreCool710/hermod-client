//! Drives the client engine against two real servers that federate:
//! people on one add, block and turn away people on the other.

mod common;

use common::*;
use heimdall_core::engine::{Command, Event, InvitesFrom};
use heimdall_proto::BlockTarget;

const ORG: &str = "example.org.heimdall.test";
const NET: &str = "example.net.heimdall.test";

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
        "Added Kim@{NET}. They can accept your contact request. Talking across servers is not supported yet"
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
    kim.wait_say(&format!("Added Sam@{ORG}. Talking across servers"))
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
        "Invitation from Sam@{ORG}, who is not a contact, to Lobby@{ORG}. Join, decline or block it in Invites and requests."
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
    kim.send(Command::AcceptInvitation(invite.id.clone()));
    kim.wait_say("Channels on other servers are not supported yet.")
        .await;
    // Blocking him takes his request and his invite away together.
    kim.send(Command::Block(BlockTarget::Person(at("Sam", ORG))));
    wait_requests(&mut kim, &[]).await;
    kim.send(Command::AcceptInvitation(invite.id.clone()));
    kim.wait_say("That invite is no longer waiting.").await;
}
