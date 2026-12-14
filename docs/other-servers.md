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
- Talking, voice messages, messages, replies, reactions, nudges, status
  and stored history with a contact on another server.
- Joining a channel on another server, by name, by link or by invite,
  and everything above in it.
- Blocking a person, or everyone on another server.
- Choosing whose contact requests and channel invites reach you.
- Reporting someone on another server, or someone in a channel that
  another server hosts, and choosing whether the report may be passed
  on.

## Addresses

An address is a name, an at sign and the server's domain, as in
`kim@example.net`. A name without a domain means someone on your own
server. `kim@example.org` and `kim@example.net` are two people.

A channel has an address too. It starts with a number sign:
`#General@example.org` is the channel General on example.org. The sign
tells a channel from a person.

A channel that is on one server only has no server in its address. It
is written with an ampersand in front, as in `&General`. See [channels
on your server only](#channels-on-your-server-only).

| You type | It means |
|----------|----------|
| `kim@example.net` | A person. |
| `@kim@example.net` | The same person. The app takes the at sign in front, and never shows it. |
| `#General@example.org` | A channel on example.org that is open to other servers. |
| `&General` | A channel that is on your own server only. |
| `#General` | A channel on your own server that is open to other servers. |
| `General` | A channel on your own server, of either kind. |
| `@example.net` | Everyone on example.net, in a channel ban. |

The app tells you when you type one where it expects the other:

- A channel's address without the number sign: "A channel's address
  starts with #. If you mean the channel, type #General@example.org."
- A person where a channel is expected: "@kim@example.net is not a
  channel. A channel's address looks like #General@example.org."
- A channel where a person is expected: "#General@example.org is a
  channel, not a person. A person's address looks like kim@example.org."

A channel's name cannot start with a number sign or an ampersand. The
app says "A channel's name cannot start with #." or "A channel's name
cannot start with &." An ampersand with a server after it is refused
too: "A channel written with & is on one server only, and has no server
in its address. Type &General, or #General@example.org for a channel
that other servers can reach."

Channel links start with `heimdall://channel/`, or with
`heimdall://local-channel/` for a channel that is on one server only.
They have neither sign in them.

The conversations list never shows a sign. A channel's row names its
kind and where it is. A channel on your server only reads "General,
public, this server only". A channel that is open to other servers
reads "General on example.org, public", on your own server as on any
other. An invite-only channel reads "private" in place of "public", and
who made it.

What the app says names a channel on another server as "Lobby on
example.org". Some messages give a channel's whole address, with its
sign, as in "General is open to other servers now, as
#General@example.org. Links to it that were made before no longer
work."

Someone on another server is always shown with their server. The contact
list shows the whole address. Where the app uses a short name, it adds
the server in parentheses, as in "Kim (example.net)". A display name
never replaces the server.

What the app says aloud is shorter. When someone on another server
talks, writes or nudges, the app says their server the first time in
that conversation since you logged in, as in "Kim from example.net
talking in Lobby." After that it says "Kim talking in Lobby." When
someone else in the conversation goes by the same name, the app says
the server every time, so that you can tell them apart. Someone on your
own server is said without a server.

To hear the server every time, turn on **File > Settings > Talking >
Always say which server someone on another server is on, as in Kim from
example.net** in the desktop app, or `settings set say-servers on` in
the terminal clients. It is off by default, and it is a setting of this
computer.

## Adding a contact on another server

In the desktop app, choose **Conversations > Add contact...** (Ctrl+K)
and type the whole address. In the terminal clients, type
`contact add kim@example.net`.

Your server asks theirs for their keys, then passes on your contact
request. The app says "Added Kim@example.net. You can talk once they
accept your contact request." When you accept someone's request, it says
"Added Kim@example.net. You can talk to each other now."

If it cannot add them, the app says why:

| Message | What it means |
|---------|---------------|
| "You cannot add kim@example.net: your server does not talk to example.net." | Federation is off on your server, or your server's operators do not allow that server. |
| "You cannot add kim@example.net: example.net does not talk to your server." | Their server has federation off, or does not allow yours. |
| "You cannot add kim@example.net: example.net could not be reached. Try again later." | Their server did not answer. |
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
| `requests` (or `requests list`) | Lists what waits. `request` and `req` work in place of `requests`. |
| `requests accept N` (or `requests add N`, `requests join N`, `requests yes N`) | Accepts contact request N, or joins the channel of invite N. |
| `requests decline N` (or `requests reject N`, `requests no N`) | Declines it. |
| `requests block N` | Blocks the person who sent it. |
| `requests block N server` (or `requests block N everyone`, `requests block N domain`) | Blocks everyone on their server. |

Declining and blocking do not tell the sender.

## Channels on your server only

A channel is either on your server only or open to other servers. How
you create a channel decides which it is.

In the terminal clients, a new channel is on your server only by
default. `channel create NAME` creates a public channel on your server
only, and `channel create private NAME` creates an invite-only one.

In the desktop app, **Kind of channel** in the **New channel** dialog
decides:

| Kind | Where the new channel is |
|------|--------------------------|
| **Private** | An invite-only channel. **A private channel takes people from** is **This server only** by default, so the channel is on your server only unless you choose **Other servers too**. |
| **Public** | A public channel that is open to other servers from the start. |
| **Local** | A public channel that anyone on your server joins by its name. It is on your server only. |

The dialog first offers the kind of the section shown. From Contacts,
Requests or Reports it offers **Local**, or **Private** where only the
server's staff create public and local channels.

A channel that is on your server only stays there, whether or not your
server talks to other servers:

- No other server can find it. Someone on another server who looks up
  its address gets the answer for a channel that does not exist.
- Nobody on another server can join it, be invited to it or use a link
  to it.
- Nothing of it is sent to another server.

To create a channel that is open to other servers in the desktop app,
choose **Public** under **Kind of channel**. For an invite-only
channel, choose **Private** there, and **Other servers too** under **A
private channel takes people from**. In the terminal clients, type
`channel create open NAME`, or `channel create private open NAME` for
an invite-only one. Typing the number
sign does the same, as in `channel create #General`. The app says
"Created General on example.org, a public channel that is open to other
servers. Your server can see who is in it, and so can the server of
anyone in it."

An Owner can open a channel to other servers later: **Channel > Channel
settings... > Open to other servers...**, or `channel open` in the
terminal clients. The app asks first: "Opening General to other servers
moves it to #General@example.org. Old links stop working." Then:

- The channel moves to a new room and gets a new key. Its members' apps
  follow, and each says "General is open to other servers now, as
  #General@example.org. Links to it that were made before no longer
  work."
- Its address changes from `&General` to `#General@example.org`.
- Make new links and send them. The old ones name the channel as it
  was.
- A channel that is open cannot be put back on one server only.

While a channel is on your server only, the app refuses what is for
people on other servers: inviting someone on another server, putting
someone on another server on its staff, and its list of servers. It
says "General is on this server only: people on other servers cannot
join it. Open it to other servers first." **Channel info** says "On
this server only: people on other servers cannot find or join it." or
"On example.org, open to people on other servers."

Where your server does not talk to other servers, every channel is on
it only. Creating or opening one for other servers says "This server
does not talk to other servers, so its channels live on it only."

One account's lists hold one public channel of a name on its own
server. If `&General` is in your channels, leave it before you join a
`#General@example.org` on your own server.

## Channels with the same name

A server has one public channel of a name. The name counts once for
channels on that server only and channels open to other servers
together: where `&General` exists, nobody can create
`#General@example.org`, and an Owner cannot open another channel under
that name.

A public channel, and an invite-only channel on the public list, cannot
have a name that looks like one that exists. Letters that look the same
count as the same: capital and small letters, letters of another
alphabet that look like Latin ones, and a capital I, a small l and the
digit 1. The app says "That name looks too much like Help, which
already exists."

No channel name starts with `-`, and these names are reserved, in any
case and in any spelling that looks like them: admin, administrator,
owner, moderator, mod, support, staff, system, root, hermod, heimdall
and server. The app says "The name Admin is reserved. Choose another
name." or "Invalid channel name: name cannot start with -." This holds
for invite-only channels too.

An invite-only channel that is not on the public list can have any
name. The server does not know the name, so it cannot compare it. Three
things tell such a channel from a public one of the same name:

- Its row and what the app says always name its kind and who made it:
  "test, public, this server only", "test on example.org, public" or
  "test, private, made by Kim, this server only". See [the conversation
  list](desktop-app.md#the-conversation-list).
- Before you join one from a link or an invitation, the app says what
  it is: "Join test? A private channel made by kim@example.org. It is
  not one of example.org's own channels." For a public channel it says
  "Join test? One of example.org's public channels." Who made the
  channel is what the link or invitation says. Once the channel is
  open, the row takes it from the channel's signed staff list.
- When you create an invite-only channel with the name of a public
  channel on your server, or a name that looks like one, the app asks:
  "There is already a public channel called test on this server. Use
  the name anyway?" The app compares the name with the public list it
  fetched when you logged in. It does not ask the server, so the server
  does not learn the name.

When you join an invite-only channel whose name is in your channels
already, the app keeps it with a number after the name, as in "test
(2)". Give it a name of your own with **Channel > Nickname...** or
`channel nickname TEXT`. A nickname is kept with your account's
encrypted settings on your own devices. No server and no other member
learns it.

## Channels on other servers

A channel on another server has that server in its name: `Lobby` on
`example.org` is `#Lobby@example.org` where you type it, and reads "Lobby
on example.org" in the conversations list and in what the app says.

- To join a public channel there, choose **Conversations > Join
  channel...** (Ctrl+Shift+A) and type `#Lobby@example.org`. In the
  terminal clients, type `channel join #Lobby@example.org`. The app says
  "Added Lobby on example.org. Channels are public: your server and
  example.org can see who is in them."
- A channel link works from any server that talks to the channel's
  server. The app says "Joined Lobby on example.org."
- An invite to a channel on another server reads "Invitation from
  kim@example.org, who is not a contact, to Lobby on example.org."
  Joining it works as for a channel on your own server.
- Only a channel that is open to other servers can be joined from
  another server. See [channels on your server
  only](#channels-on-your-server-only).
- You make channels on your own server only. For a name with another
  server in it, the app says "You can make channels on your own server
  only. To join a channel on another server, add it."
- When you invite someone to a channel, or copy its link, the invite
  and the link name the channel's own server. Someone on a third
  server can join with them if their server talks to that server.
- An invite link or invitation to an invite-only channel holds a join
  ticket. No server is sent the ticket. Your app signs with a key that
  only the ticket gives, and the server that hosts the channel checks
  that signature, for accounts of any server. Your own server passes
  on what your app signed. It learns that your account joined a
  channel it knows by a number, not the channel's name.

The channel's staff and rules are those of the channel, whatever server
each person is on.

### The public list of another server

A server has a public list of channels: its public channels, and the
invite-only channels their Owners put there. You can read the list of
any server that talks to yours.

- In the desktop app, choose **Conversations > Public channels...** and
  then **Another server...**, and type the domain. In the terminal
  clients, type `channel browse example.org`.
- **Join** joins a public channel there. **Ask to join**, or `channel
  ask #General@example.org`, asks the Admins and Owners of an
  invite-only channel to let you in. The app says "Asked to join
  General on example.org." and the rest as for a channel on your own
  server.
- Your server passes the request to the channel's server, which keeps
  your address and the time for the channel's Admins and Owners. Your
  own server learns that you asked to join that channel.
- The answer comes from an Admin's or Owner's app to yours: an
  invitation, or "Your request to join General on example.org was
  declined."
- When the servers do not talk, the app says "Your server does not talk
  to example.org, so its public list cannot be shown." or "example.org
  does not talk to your server, so its public list cannot be shown."
  When the server does not answer: "example.org could not be reached.
  Try again later."
- You put a channel on the list of its own server only, and only with
  an account of that server: "Den on example.org is on another server:
  only an account of example.org can put it on that server's public
  list."

With federation on, your server gives its public list to every server
it talks to, and through them to their accounts: the names of its
public channels, and the names and descriptions of the listed
invite-only channels. Federation is off by default.

## Channel staff on other servers

The staff of a channel can be on any server. An Owner of `Lobby` on
`example.org` can make `kim@example.net` a Moderator, an Admin or an
Owner, and Kim then does from her own server everything that role
allows:

- kick and ban people, and lift a ban;
- set the talk time limit, how long the server keeps the channel's
  history, the voice quality and the welcome message;
- take over from whoever is talking, nudge the whole channel and delete
  someone else's message or voice message for everyone;
- as an Owner, choose the staff, make the channel invite-only or public,
  and delete it.

The channel stays on the server that hosts it. When an Owner on another
server makes it invite-only or public again, it gets its new key there.
The apps of people on every server then join it again, and a message
written in those seconds waits for them: see
[when a channel's key changes](desktop-app.md#when-a-channels-key-changes).

When staff delete someone else's item for everyone, the devices of the
channel's people delete it, and the servers delete their copy. For a
channel on another server, your app signs the deletion for that one
item, so your own server, which passes the request on, cannot point it
at another item.

A ban names a whole address, such as `kim@example.net`, so it holds
whatever server the person is on. To ban everyone on a server, type an
at sign and its domain where the app asks whom to ban:

- In the desktop app, choose **Ban someone...** in the channel's
  settings and type `@example.net`. The app asks "Ban everyone on
  example.net from Lobby? They are removed and cannot rejoin." and then
  says "Banned everyone on example.net from Lobby."
- In the terminal clients, type `channel ban @example.net`.
- To lift it, choose **Unban someone...** and type `@example.net`, or
  type `channel unban @example.net`. The app says "Unbanned everyone on
  example.net from Lobby: they can join again."
- **Channel info** (Ctrl+I) lists it as "Banned: everyone on
  example.net."
- You cannot ban your own server. The app says "You cannot ban your own
  server."

Someone banned, or on a banned server, is kept out by the server that
hosts the channel and by their own server. Their app says "You are not
allowed in #Lobby@example.org: banned, or your server is not allowed
there. It was taken off your channels."

## Which servers a channel takes people from

A channel takes people from every server that its own server talks to.
An Owner or Admin of the channel can make a list of servers instead.
The channel then takes people only from the servers on its list. A
channel has no list to start with.

The list is part of the channel's signed rules. The server that hosts
the channel, every other server and every member's app hold people to
it. Someone on a server that is not on the list cannot open the
channel, cannot find it by its name from their server, and is removed
from it when the list changes. A list has at most 64 servers.

In the desktop app, select the channel, choose **Channel > Channel
settings...** and use these buttons. They are there for Admins
and Owners.

- **Allow a server...** asks "Which server may people in Lobby be on?"
  Type the server's domain, such as `example.net`. The first server
  you allow starts the list. The list then also names the channel's
  own server, your server and the server of each person on the
  channel's staff, so that nobody on the staff is shut out. The app
  says "Lobby now takes people only from these servers: example.org,
  example.net. The list starts with the channel's own server, yours and
  its staff's. People on other servers are removed and cannot rejoin."
  For each server after the first it says "Lobby takes people from
  example.net too."
- **Take a server off the list...** asks for the server's domain. The
  app says "Took example.net off Lobby's list of servers. People there
  are removed and cannot rejoin." Anyone on that server who is on the
  channel's staff leaves the staff too.
- **Allow any server...** asks "Delete Lobby's list of servers? People
  on any server can then join it." and then says "Lobby takes people
  from any server again."

In the terminal clients, type `channel allow-server example.net`,
`channel remove-server example.net` and `channel any-server`. Each can
end with `in` and the channel's name. `channel remove-server` asks
"Take example.net off Lobby's list of servers? People on it are removed
and cannot rejoin." `channel servers` and `channel info` show the list.

- **Channel info** (Ctrl+I) lists it as "Takes people only from these
  servers: example.org, example.net."
- The channel's own server stays on the list. The app says "Lobby is on
  example.org. A channel's own server stays on its list."
- You cannot take your own server off the list. The app says "You
  cannot take your own server off the list."
- You cannot take off the server of someone on the channel's staff who
  is at your level or above. The app says who that is.
- With no list, the app says "Lobby has no list of servers: it takes
  people from any server."
- In an invite-only channel, when taking a server off removes someone,
  the channel also gets a new key, as with a ban. The app says "Lobby's
  key changes, so they cannot rejoin with the old key or a link."
- When you invite someone who is banned, or whose server is not on the
  list, the app sends nothing and says "Kim cannot join Lobby: they are
  banned there, or their server is not one the channel takes people
  from."

Someone whose server is not on the list is told what a banned person is
told: "You are not allowed in #Lobby@example.org: banned, or your server
is not allowed there. It was taken off your channels."

The operators of the server that hosts a public channel can keep a list
of their own for it. When their list leaves your server out, the app
says "This channel does not take people from your server." The channel
stays in your channels.

## Talking across servers

Talking works as on one server. You hold the push-to-talk key, the app
plays the talk-permit tone when you have the floor, and one person talks
at a time.

- The server that hosts the conversation gives the floor. When two
  people on different servers press at once, that server decides who
  talks. The other hears the busy sound and "Kim (example.net) is
  talking. Wait for them to finish."
- When that server takes longer than one second to answer, the app says
  "Waiting for example.org." Keep holding the key. What you say while
  you wait is kept, up to 2 seconds, and sent when you get the floor.
- When no answer comes within 5 seconds, the app plays the busy sound
  and says "The server did not answer. Try again."
- When someone on another server talks, the app says who with their
  server, as in "Kim (example.net) talking in Lobby on example.org." or
  "Kim (example.net) talking to you."
- The talk time limit is the one of the server that hosts the
  conversation, or the channel's own.
- Voice between two servers goes over a voice link of its own, which
  needs QUIC on both servers and UDP between them. Messages do not need
  it. When your server has no voice link to the server that hosts the
  conversation, pressing the push-to-talk key plays the busy sound and
  the app says "Can't talk: the voice link to example.org is not open."
  You also hear nothing live from that server until the link is open.
  Voice messages still arrive, and messages work. Your server keeps
  trying to open the link. If it stays closed, tell your server's
  operators.
- Voice passes through the server that hosts the conversation. People
  on your own server hear you without that detour. People on the
  hosting server hear you one server later, and people on a third
  server two servers later. Each server adds the time the network takes
  between the two, usually well under a tenth of a second.

Voice messages work as on one server. Your own server keeps each voice
message for you, whether or not you were listening, for as long as the
conversation and your own settings allow. **Talk > Play missed voice
messages** (Ctrl+P) and `play` play them from your own server. Deleting
your own voice message for everyone deletes it on every server that
kept it.

Push notifications about talk in a conversation on another server come
from your own server. The other server does not get your push
notification address.

## Which server hosts a conversation

One server hosts each conversation. It passes on what is said and
written there, keeps the order, and holds the channel's rules and bans.

- A channel is hosted by the server it was made on.
- A conversation with a contact is hosted by the server of whoever added
  the other first.

Your own server keeps the stored history for you, sends your push
notifications and answers when your app catches up. Your app never
connects to another server.

## When another server cannot be reached

When the server that hosts a conversation does not answer, the app
plays the connection lost sound and says, once for that server, "Cannot
reach example.org. Lobby on example.org will come back when it does."
When it hosts several of your conversations, it says "Cannot reach
example.org. Your conversations there will come back when it does."

Until it is back:

- The conversation reads "cannot be reached" in the conversations list.
- A message you write there waits on your device. The app says
  "Waiting to send to Lobby on example.org: example.org is not
  answering." In the history list the message reads "You, 14:03, waiting
  to send: on my way". See [messages that wait](#messages-that-wait).
- A nudge or a reaction there says "Cannot send to Lobby on example.org:
  example.org is not answering." It is not sent later.
- The push-to-talk key plays the busy sound, and the app says "Cannot
  talk in Lobby on example.org: example.org is not answering."
- The history already on your device stays readable.

Your server keeps trying. When the conversation opens again, the app
plays the connected sound and says "Lobby on example.org is back.", or
"Your conversations on example.org are back." You do not need to do
anything.

### Messages that wait

A message that waits is kept in the history on your device, not on a
server. It is encrypted when it goes, not before.

- When the conversation is back, the app sends what waits, oldest
  first, plays the message sent sound and says "Sent your waiting
  message to Lobby on example.org." or "Sent your 3 waiting messages to
  Lobby on example.org." The messages then read as any other.
- A message waits for one hour. Then the app plays the busy sound and
  says "Not sent: example.org did not answer. Your message to Lobby on
  example.org stayed here." The message stays in the history list and
  reads "You, 14:03, not sent: on my way". It is not sent later. To send
  it, write it again.
- If a channel changes its key while your message waits, the message
  goes to the channel as it is then, and only to the people still in
  it. If the channel was invite-only when you wrote and is made public
  meanwhile, the message is not sent: you wrote it for the people of an
  invite-only channel. The app plays the busy sound and says "Not sent:
  #Lobby@example.org was invite-only when you wrote, and is public now.
  Your message to #Lobby@example.org stayed here." To send it to the
  public channel, write it again.
- To stop a waiting message from going, delete it from the history:
  **Delete from this computer** in the desktop app, `history delete N`
  in the terminal clients. The desktop app does not offer **Delete for
  everyone...** for a message that waits or was not sent, because no
  server has it.
- A waiting message survives closing the app. It goes the next time the
  app is connected and the conversation is back, if less than one hour
  passed since you wrote it.

There is no setting for this. Messages wait when the server that hosts
the conversation does not answer, and for a few seconds after a channel
changed its key: see
[when a channel's key changes](desktop-app.md#when-a-channels-key-changes).
When your own server cannot be reached, the app is disconnected and
says so, and nothing can be written.

When the two servers do not talk to each other, the app says instead
"Lobby on example.org cannot be opened: your server does not talk to
example.org." or "Lobby on example.org cannot be opened: example.org
does not talk to your server." The people who run the servers decide
that.

If your own server was out of reach of the other server for more than a
day, that server no longer has everything that was written meanwhile.
The history list then shows an item from "Heimdall", such as "Some
messages in Lobby on example.org from 14:02 to 14:40 may be missing:
example.net could not be reached.", where example.net is your server.
The app also says it, once.

If the clock on your device is wrong by more than 2 minutes, a
conversation on another server does not open, and the app says "The
clock on your device, or on one of the two servers, is more than 2
minutes off, so the conversation did not open." Set the clock, then
start the app again.

## When people do not see the same conversation

The server that hosts a conversation passes every change to its
encryption on to everyone in it: someone joining, someone leaving, a
device changing its keys. A server that is faulty, or one that means
harm, could give some people one change and the others another. Each
half would then go on alone, hearing and reading only itself.

Your app checks for this. Each app in a conversation tells the others
which state of the encryption it has, when it arrives and after every
change. This says nothing about what is said or written. If someone
else has another state for the same step, and still has it a few
seconds later, the app says, once:

- For a channel: "Warning: you and Sam do not see the same conversation
  in Lobby on example.org. Its server may be faulty or hostile. Nothing
  more will be sent there until it is fixed."
- For a contact: "Warning: you and Kim do not see the same
  conversation. The server may be faulty or hostile. Nothing more will
  be sent to them until it is fixed."

In a channel the warning names the people whose apps have another
state: "Sam", "Sam and Bo", or "Sam, Bo and 2 more". One of your own
other devices is named "another of your devices".

Until it is fixed:

- Sending a message or a nudge there says "Cannot send to Lobby on
  example.org: people there do not see the same conversation, and its
  server may be faulty or hostile." For a contact it says "Cannot send
  to Kim: the two of you do not see the same conversation, and the
  server may be faulty or hostile." The message is not sent later.
- The push-to-talk key plays the busy sound, and the app says "Cannot
  talk in Lobby on example.org: people there do not see the same
  conversation, and its server may be faulty or hostile."
- The history already on your device stays readable.

It is fixed when the encryption changes again and everyone has the same
state, for example when someone joins or leaves. The app then sends
again. When the people who had another state report the same one as
yours, the app says "People in Lobby on example.org see the same
conversation again." or "You and Kim see the same conversation again."

### When one person's app causes the warning

Your app cannot check a state that it does not have. So an app that is
broken, or changed to cause trouble, can report a state that does not
exist, and everyone else in the channel gets the warning. Your app
cannot tell this from a server that splits the conversation, and it
does not guess: it stops sending in both cases.

Two things limit what such an app can do:

- The warning names the person. If it is always the same person, and
  everyone else reads each other, tell the channel's staff. When staff
  kick that person, the encryption changes and the warning ends. A ban
  keeps them out.
- If that app then sends a message that your app can read with the
  state it has, the app has shown that it has your state after all.
  Your app says "People in Lobby on example.org see the same
  conversation again." and ignores what that app reports until the
  encryption next changes. Voice and notes such as presence do not
  count for this, only messages.

This check works in every conversation, on your own server too. It is
not a setting. While you are invisible, your app does not tell the
others which state it has, because that would show that you are
connected. It still reads what the others tell.

The check has a limit. Someone who is in the conversation can claim
another state than they have, and so make this warning appear. They
cannot read or change anything that way.

## Blocking

A block stops contact requests and channel invites from a person, or from
everyone on another server, on every device of your account. What already
waits from them is removed. They are not told: to them, the request looks
delivered.

A block also covers these:

- Their request to join a channel that you are an Admin or Owner of is
  not said or shown to you. The channel's other Admins and Owners still
  get it. If you unblock them, the request shows the next time the
  channel's server sends the list, for example when you reconnect.
- Missed voice messages from a contact you block do not play by
  themselves when **Play missed voice messages from contacts when you
  come back** is on.

You cannot block yourself or your own server. You can block at most 500
people and servers.

### Blocking a whole server

Blocking a server does more than blocking a person. Your devices also
drop what the people on that server send in any channel or conversation
you share with them:

- When one of them talks, you hear nothing and the app says nothing.
- Their voice messages are not kept, so they are never missed and cannot
  be played later.
- Their messages and reactions are not shown and not kept.
- Their nudges make no sound.

This holds wherever the channel is hosted: on your server, on the
blocked server, or on a third one. Your devices do it, not a server, so
no server has to agree.

What a block of a server does not do:

- It does not hide you. In a channel you share, they still hear and read
  what you send, and they see you there. To keep them out of a channel,
  ask the channel's Admins or Owners, who can ban them.
- It does not remove them from the lists. They still show in a channel's
  **Who can hear**, and a contact on that server stays in your contacts.
  You can still write and talk to them; you do not get what they answer.
- It does not bring back what they sent while the block stood. After you
  unblock the server, you get what they send from then on.
- It does not hide what they sent before the block. That stays in your
  history.

The block starts with the next thing they send. Someone who is talking
when you block their server is heard until they stop.

The app says "Blocked everyone at example.net. Their contact requests
and channel invites no longer reach you, and what they say or write in
any channel or conversation is not played, shown or kept on your
devices. They are not told. In a channel you share, they still hear
you."

The list of blocked servers is kept in two places. Your server keeps a
copy to refuse their contact requests and channel invites, as it does for
blocked people. Your devices keep their own copy with your account's
encrypted lists, which your server cannot read or change. What your
devices drop in channels and conversations goes by that copy. A device
of yours that logs in later gets it with the other lists. You can block
at most 500 servers; at the limit the app says "You block 500 servers
already. Unblock one first."

Blocking a person does not hide what that person sends in a channel. To
keep someone out of a channel, ask the channel's Admins or Owners, who
can ban them.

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
| `block @DOMAIN` | Blocks everyone on that server. See [blocking a whole server](#blocking-a-whole-server). |
| `unblock ADDRESS`, `unblock @DOMAIN` | Removes the block. |
| `blocked` (or `block` alone) | Says whom you block. |

`contact block`, `contact unblock` and `contact blocked` do the same.

## Reporting someone on another server

A report always goes to the Admins of your own server: its staff, who
are its Owners, Admins and Moderators. When the
person you report is on another server, the channel is on another
server, or the conversation is hosted on another server, your server's
Admins cannot act on that account or that channel. They can pass
the report on to the Admins of the other server, if you allow it.

You choose three things when you make the report:

| In the desktop app | In the terminal clients | Default |
|--------------------|-------------------------|---------|
| **Let example.org pass this on to example.net's Admins** | `pass-on` | The report stays on your server. |
| **Include my name if it is passed on** | `named` | Your name does not go. |
| **Pass my note on too** | `with-note` | Your note does not go. |

Here example.org is your server and example.net is the other one. A
report stays on your server unless you choose the first. In the desktop
app the last two count only when the first is checked. In the terminal
clients, `named` and `with-note` each let the report be passed on, so
you do not need `pass-on` as well.

The report you read before sending ends with what you chose: "Not
passed on to other servers." or "example.org's Admins may pass this
on to example.net's Admins, without your name and without your
note."

A report that is passed on carries whom or what it is about, what
happened, and the items you chose with their recordings, as plain words
and plain recordings. Items from the person reported keep that person's
address. Your own items read "The reporter", and items from anyone else
read "Another member". It carries your address and your note only if
you chose that. It never carries a signed message, so it proves
nothing: the other server's Admins read it as what someone copied.
The conversation is named only to the server that hosts it.

A report about someone on your own server, in a conversation your own
server hosts, is not asked about and is never passed on.

Your choice only allows. A staff member of your server decides whether to
pass the report on, and it is passed on once. You are not told when
that happens. The other server's Admins cannot pass it on again.
Taking a report back deletes what it held from your server. If the
report was passed on, your server tells the other server, which deletes
what its copy held too, unless its Admins have already resolved it.

[Reporting to your server's Admins](reporting.md) has the whole
dialog, every command, and what a report holds.

### For server staff

Each report in **Admin > Reports...** and in `server reports` ends
with what it has to do with other servers:

- "example.net is another server; the reporter allows passing it on,
  without their name or their note.", or "with their name and without
  their note.", "without their name and with their note.", "with their
  name and their note.", or "the reporter does not allow passing it
  on."
- "Passed on to example.net." once it went.
- "Passed on by example.net." for a report that came from another
  server. Its reporter reads "someone on example.net, who is not named,"
  unless they chose to be named. When that server passed on more than
  one report about the same person on the same day, the later ones end
  with "example.net passed on 1 more about them that day; together they
  count as one."

**Pass on...** in the desktop app, and `server forward N` in the
terminal clients, pass a report on. The desktop app asks first: "Pass
report 4 on to the Admins of example.net, without the reporter's
name and without their note? They get the items the reporter chose,
with nobody named but the person reported. This cannot be taken back."
The server answers "Passed report 4 on to example.net, without the
reporter's name and without their note." or says why not, as in "The reporter did not allow
report 4 to be passed on to example.net." or "Report 4 was not passed
on: this server does not talk to example.net."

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

### Contact links

A contact link lets whoever holds it send you a contact request,
whatever you chose above. It does not add them: the request waits for
your answer, as any contact request does. A link looks like
`heimdall://contact/example.org/kim#` followed by a ticket, which is
a random secret your app makes.

Each link has three limits, which you choose when you make it.

| Limit | Choices | Default |
|-------|---------|---------|
| How long it lasts | 1 hour, 1 day, 7 days, or it does not end. The terminal clients also take any number of minutes, hours or days up to 366 days. | 7 days |
| How many people it lets send you a request | 1, 5, 25, or any number. The terminal clients take any number from 1 to 100,000. | 1 person |
| Label | A note for your own list of links. The server can read it. | None |

- In the desktop app, make one with **Conversations > Share a contact
  link...**, with the **Share a contact link...** button under the list
  of the Contacts section, or with **File > Account > Invites > Share a
  contact link...**. The dialog has three controls: **The link lasts**,
  **The link lets this many send you a contact request** and **Label,
  shown in the list of contact links (optional; the server can read
  it)**. The choices read 1 hour, 1 day, 7 days and Does not end, and
  1 person, 5 people, 25 people and Any number of people. **Copy link**
  copies the link, and the app says "Copied a contact
  link. It lasts 7 days and lets 1 person send you a contact request,
  whatever requests you take otherwise." The link is shown once.
- **Conversations > Contact links...** lists your open links, with
  **Revoke** and **Revoke all**. The list never shows a link itself.
- In the terminal clients, it is `contact link`, `contact link create`
  (or `contact link new`), `contact link list`, `contact link revoke N`
  and `contact link revoke all` (or `contact link revoke everything`).
- An account can have 100 open contact links. You can make 20 links at
  once and 60 an hour after that, contact links and invite links
  together. Past that the server says "You are making links too fast.
  Wait a few minutes."

To use a link someone gave you, paste it where you paste a channel
link: **File > Paste a link**, **Conversations > Add contact...**, or
the input line of a terminal client. A portable copy of the desktop
app takes a link only when you paste it: see [links opened from a
browser or another
program](desktop-app.md#links-opened-from-a-browser-or-another-program). The app asks "This is a contact
link for kim@example.org. Send them a contact request?" After **Yes**
it adds them, and says "You can talk once they accept your contact
request."

A link works from any server that talks to yours. If your account is
local to your server, your links work only for people on your server,
and the app says so when it makes one.

What happens to a link:

- The ticket travels inside the contact request, which is encrypted to
  you. No server on the way sees it.
- Your app checks the ticket only when it would drop the request
  otherwise. That is when the sender's requests do not reach you by
  your choice above. With **My contacts**, it is a request from anyone
  you have not added. With **People on my server**, it is a request
  from another server.
- To check a ticket, your app asks your own server whether it holds.
  Your server keeps a fingerprint of each ticket, its label, when it
  ends and how many times it was used. It learns the address of each
  person whose ticket your app asks about.
- When the sender's requests reach you by your choice, your app takes
  a request with a ticket as it takes any other request. With
  **Anyone**, which is the default, that is every request. Your app
  does not check the ticket, and the link counts no use for it. A link
  that ended, is used up or is revoked stops nobody then.
- A link counts one use for each person whose ticket is checked,
  however often they send a request with it.
- A checked request whose ticket ended, is used up or is revoked is
  dropped as any other, and its sender is not told.
- A link does not get a request past a block. Someone you blocked, or
  someone on a server you blocked, stays blocked.
- Revoking a link stops new requests with it from people whose requests
  do not reach you otherwise. It stops nobody whose requests reach you
  by your choice above. The contacts you have stay.
- Anyone who has the link can use it until it ends or is used up. Send
  it only to the people you mean it for.

## An account that is local to your server

An account can be local to its server. Other servers are told nothing
about a local account, not even that it exists: someone on another
server who looks it up, sends it a contact request or invites it gets
the same answer as for an account that does not exist. Accounts are not
local unless you, your server's Admins or your server's settings make
them so.

A local account:

- cannot add a contact on another server, or accept a contact request
  or an invite from one;
- cannot join a channel on another server, or look at another server's
  public list;
- cannot be in a channel that other servers can reach, on its own
  server either. That is every channel written with `#`. It cannot
  create one or open one to other servers;
- has its contacts on its own server and its channels on its own server
  only, written with `&`, as before.

The app refuses these and says why, as in "Your account is local to
example.org, so it cannot reach kim@example.net."

To make your account local, or to let it reach other servers again:

- In the desktop app: **File > Account > Privacy > Local to this
  server**, a check box that is not checked by default. Under it the
  app says how the account stands, as in "This account is local to
  example.org."
- In the terminal clients: `settings set local-account on` or `off`.

The setting is the account's, on every device.

When you make the account local:

- Your contacts on other servers stay in your list. Each reads "not
  reachable: your account is local to this server". You cannot talk or
  write to them, and they see you as not there. What they send while
  the account is local does not reach you.
- If you are in channels that other servers can reach, the app names
  them and asks first, as in "Making this account local to example.org
  leaves 2 channels: General and Lobby. Other servers can reach them,
  and a local account cannot be in them. Your contacts on other servers
  stay in your list and cannot be reached. Leave and make the account
  local?" On yes it leaves them, says "Left General and Lobby.", and
  makes the account local. On no, nothing changes.
- The app says "This account is local to example.org. Your contacts on
  other servers stay in your list and cannot be reached."
- In the desktop app, the **Public channels** section of the sidebar is
  not shown once it is empty.

When you let the account reach other servers again, the app says "This
account can reach other servers again. Channels you left have to be
joined again." Your contacts on other servers can be reached again.

Your server's Admins can make your account local. The app then says
"The Admins of example.org made this account local to the server. It
cannot reach other servers, and your contacts on other servers cannot be
reached. Only the Admins can change this." The check box cannot be
changed, the text under it reads "This account is local to example.org.
The Admins of example.org set this, and only they can change it.", and
`settings set local-account off` answers "The Admins of example.org made
this account local to the server. Only they can change that." A channel
that other servers can reach stays in your list and reads "cannot be
reached" until the Admins end it.

A server can also start every new account as local. You can change that
for your own account as above, unless an Admin set it.

Making an account local does not take back what other servers learned
before. A server that hosted a conversation with you still has its
record of it, and people there keep what you sent them.

For server staff: as an Admin or Owner, you make an account local with
**Admin > Accounts... > Make local to this server...**, which asks
first, or with `server local NAME`. **Admin > Accounts... > Let reach
other servers again**, or `server federated NAME`, ends it. The list of accounts says
"local to this server" for an account whose owner chose it and "local
to this server, set by the Admins" for one an Admin set. You do not
change your own account this way.

## What other servers learn

Everything you say and write stays end-to-end encrypted. No server, yours
or theirs, can hear or read it. With federation on, another server learns
more about who is in touch with whom:

- When you look someone up or add them, their server learns that someone
  on your server asked about that account. It is not told who asked.
- When you send a contact request or a channel invite, their server
  learns your address, whom the request is for, and when. It cannot read
  the request.
- When you are in a conversation that another server hosts, that server
  learns your address, when you have the conversation open, whether you
  are invisible, and when you send something there. It does not learn
  your IP address or your push notification address. Your own server
  learns the same, as it does for conversations it hosts.
- When you talk in a conversation that another server hosts, that
  server learns when you start and stop talking, and passes your voice
  on, encrypted. It keeps your voice message as your own server does,
  encrypted, if the conversation keeps voice messages.
- For a conversation your server hosts, the servers of the other people
  in it get a copy of what is written and said there, encrypted, to
  keep for their own people. They are told when someone starts talking,
  so that they can send push notifications to their own people.
- Your own server learns whom you look up and whom you send requests to,
  as it does for people on your own server.
- Your server keeps your block list, to drop what blocked people send.
  It sees whom you block.
- When your server's Admins pass a report of yours on, the other
  server learns whom or what the report is about, what happened, the
  items you chose with their recordings, and that it came from your
  server. It learns your address only if you chose that, and your note
  only if you chose that.

The server's operators can see which servers it talks to, and can block
a whole server for everyone.
