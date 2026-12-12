# People on other servers

A Heimdall server can talk to other Heimdall servers. This is called
federation. It is off by default: the people who run your server turn it
on, and choose which servers it talks to. While it is off, you reach only
people on your own server, and everything on this page answers "your
server does not talk to" the other one.

What works across servers so far:

- Adding someone on another server as a contact, and answering their
  contact request.
- Comparing safety words with them and marking them verified.
- Blocking a person, or everyone on another server.
- Choosing whose contact requests and channel invites reach you.

Talking, messages and channels across servers are not supported yet. The
app says so when you add someone on another server: "Talking across
servers is not supported yet: you can compare safety words."

## Addresses

An address is a name, an at sign and the server's domain, as in
`kim@example.net`. A name without a domain means someone on your own
server. `kim@example.org` and `kim@example.net` are two people.

Someone on another server is always shown with their server. The contact
list shows the whole address. Where the app uses a short name, it adds
the server in parentheses, as in "Kim (example.net)". A display name
never replaces the server.

## Adding a contact on another server

In the desktop app, choose **Conversations > Add contact...** (Ctrl+K)
and type the whole address. In the terminal clients, type
`contact add kim@example.net`.

Your server asks theirs for their keys, then passes on your contact
request. The app says "Added Kim@example.net. They can accept your
contact request. Talking across servers is not supported yet: you can
compare safety words."

If it cannot add them, the app says why:

| Message | What it means |
|---------|---------------|
| "You can't add kim@example.net: your server does not talk to example.net." | Federation is off on your server, or your server's operators do not allow that server. |
| "You can't add kim@example.net: example.net does not talk to your server." | Their server has federation off, or does not allow yours. |
| "You can't add kim@example.net: example.net could not be reached. Try again later." | Their server did not answer. |
| "There is no account called kim@example.net." | Their server answered, and has no such account. |
| "example.net is not a server's domain." | The part after the at sign is not a domain a server can have. |

## Contact requests and invites from other servers

A contact request reads "kim@example.net wants to add you as a contact."
A channel invite from someone who is not a contact reads "Invitation from
kim@example.net, who is not a contact, to Lobby."

In the desktop app, **Conversations > Invites and requests...**
(Ctrl+Shift+J) lists them. Choose one, then:

- For a contact request: **Accept**, **Decline** or **Block**.
- For a channel invite: **Join** or **Decline**, and **Block** when the
  sender is not a contact.

**Block** asks "Block kim@example.net, or everyone on their server?",
with **This person** and **Everyone at example.net**. For someone on your
own server it blocks the person, without asking.

In the terminal clients, `requests` lists contact requests and channel
invites in one numbered list:

| Command | What it does |
|---------|--------------|
| `requests` | Lists what waits. |
| `requests accept N` | Accepts contact request N, or joins the channel of invite N. |
| `requests decline N` | Declines it. |
| `requests block N` | Blocks the person who sent it. |
| `requests block N server` | Blocks everyone on their server. |

Declining and blocking do not tell the sender.

Joining a channel on another server is not supported yet. The app says
"Channels on other servers are not supported yet." and the invite stays
in the list.

## Blocking

A block stops contact requests and channel invites from a person, or from
everyone on another server, on every device of your account. What already
waits from them is removed. They are not told: to them, the request looks
delivered.

You cannot block yourself or your own server. You can block at most 500
people and servers.

In the desktop app, **Conversations > Blocked people and servers...**
lists whom you block. The same button is in **File > Account > Invites**.

- **Block someone...** asks for an address, as in `kim@example.net`, or
  an at sign and a domain, as in `@example.net`, for everyone on that
  server.
- Choosing an entry asks "Unblock kim@example.net?" or "Unblock everyone
  at example.net?".

In the terminal clients:

| Command | What it does |
|---------|--------------|
| `block ADDRESS` | Blocks a person. |
| `block @DOMAIN` | Blocks everyone on that server. |
| `unblock ADDRESS`, `unblock @DOMAIN` | Removes the block. |
| `blocked` | Says whom you block. |

`contact block`, `contact unblock` and `contact blocked` do the same.

## Whose requests and invites reach you

By default, contact requests and channel invites reach you from anyone
your server talks to. You can narrow that. The setting goes to every
device of your account.

| Choice | Terminal value | What reaches you |
|--------|----------------|------------------|
| **Anyone** (the default) | `anyone` | Contact requests and channel invites from anyone. |
| **People on my server** | `server` | Only those from people on your own server. |
| **My contacts** | `contacts` | Channel invites from your contacts. No contact requests. |

What does not pass is dropped, and its sender is not told. The app does
this, not the server: the server does not know who your contacts are.

In the desktop app, it is **File > Account > Invites > Take contact
requests and channel invites from**. In the terminal clients, it is
`settings set invites-from VALUE`.

## What other servers learn

Everything you say and write stays end-to-end encrypted. No server, yours
or theirs, can hear or read it. With federation on, another server learns
more about who is in touch with whom:

- When you look someone up or add them, their server learns that someone
  on your server asked about that account. It is not told who asked.
- When you send a contact request or a channel invite, their server
  learns your address, whom the request is for, and when. It cannot read
  the request.
- Your own server learns whom you look up and whom you send requests to,
  as it does for people on your own server.
- Your server keeps your block list, to drop what blocked people send.
  It sees whom you block.

The server's operators can see which servers it talks to, and can block
a whole server for everyone.
