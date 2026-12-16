# Channels and staff

This guide covers creating and joining channels, a channel's staff and
their settings, and the server's staff. Each part names the desktop app's
menus and dialogs; the terminal clients' commands are in [the terminal
clients](terminal-clients.md#channel) under `channel` and `server`.
Channels and people on other servers are in [people on other
servers](other-servers.md), and reports in [reporting](reporting.md).

## Invite-only, public and local channels

A channel is one of:

- **Private**, or invite-only: only people with an invite or an invite
  link can join. The server does not know its name.
- **Public**: anyone finds it by its name and joins, people on other
  servers too. Its address starts with `#` and ends with its server, as
  in `#General@example.org`. Your server can see who is in it, and so can
  the server of anyone in it.
- **Local**: a public channel that stays on your server. Anyone on your
  server finds it by its name and joins it, and nobody on another
  server can. It is written `&General`. Your server knows its name and
  can see who is in it.

An invite-only channel is on your server only too, unless it is made to
take people from other servers. See [channels on your server
only](other-servers.md#channels-on-your-server-only). Where your server
does not talk to other servers, every channel is on it only.

A new channel is invite-only unless you choose public, in the desktop
app and the terminal clients. Make it public when you create it, or
later in [Channel settings](#channel-settings).

What is said in any kind is end-to-end encrypted. The server cannot
hear or read it.

In the desktop app, each kind has its section in the sidebar:
**Private channels** (Ctrl+2), **Public channels** (Ctrl+3) and **Local
channels** (Ctrl+4). A channel's row names its kind, as in "Testers,
public, this server only" or "Testers on example.org, private, made by
Kim". See [the sections](desktop-app.md#the-sections).

## Creating a channel

**Conversations** > **New channel...** (Ctrl+N), or **New channel...**
under the list of a channel section, opens **New channel**:

- **Kind of channel**: **Private**, **Public** or **Local**, each with
  what it is and the most members it takes as a server starts: 100 for
  an invite-only channel and 1,000 for the others. Once the server has
  said, each also says how many channels of that kind you have created
  and how many you can have, as in "Private channels: 2 of 25 used."
  Public and local channels count together. It starts on **Public**
  when the Public channels section is shown, on **Local** when the Local
  channels section is shown, and on **Private** otherwise.
- **Name**.
- **A private channel takes people from**: **This server only** (to
  start with) or **Other servers too**. It counts only for **Private**:
  a public channel is open to other servers, and a local one is not.
- **Talk time limit**: **The server's limit** (to start with), or 15
  seconds, 30 seconds, 1 minute, 2 minutes or 5 minutes.
- **Keep on the server for**: how long the server keeps the channel's
  messages and voice messages for members who are away. **The server's
  default** (to start with), **Nothing**, **A day of messages, an hour of voice**, **A week of
  messages, a day of voice**, **A month of messages, a day of voice**, or
  **As long as the server allows**, only those within what your server
  keeps.
- **Welcome message for people who join, if any**: empty to start with.
- **Invite these contacts**: your contacts, to check the ones to invite.
  None is checked to start with. It is there only if you have contacts.

Choose **Create**. You are the channel's Owner. Everything but the name
can be changed later in [Channel settings](#channel-settings), except
that a channel open to other servers stays open.

In the terminal clients:

- `channel create NAME` creates an invite-only channel on your server
  only.
- `channel create public NAME` creates a public channel on your server
  only, written `&NAME`.
- `open` makes the new channel open to other servers, written
  `#NAME@DOMAIN`, as in `channel create open NAME` (invite-only) or
  `channel create public open NAME`. `open` and `public` or `private`
  come before the name, in any order.
- `channel limits` says how many channels of each kind you have created
  on this server and how many you can have, as in "Private channels: 2
  of 25 used." Channels you joined, and channels on other servers, are
  not counted.

The server's Owners decide who may create public and invite-only
channels, how many each account may have, and how many members a
channel may have. On a new server, only the server's staff create
public and local channels, everyone creates invite-only ones, and each
account can have 25 invite-only channels. Where you cannot create a
kind, its choice in **Kind of channel** ends "you cannot create them on
this server."

## Joining a channel

- **Conversations** > **Join channel...** (Ctrl+Shift+A) asks for the
  channel's name or link. On your own server, `General` finds a channel
  of either kind, `&General` only a local one, and `#General` only one
  that is open to other servers. For a channel on another server, type
  its address, as in `#General@example.org`. See
  [addresses](other-servers.md#addresses).
- **Conversations** > **Public channels...** lists your server's public
  list: its public channels, and the invite-only channels their Owners
  put there. **Join** joins a public channel. **Ask to join** asks the
  Admins and Owners of an invite-only one to let you in; they see your
  address. **Another server...** shows another server's list. The
  Public channels and Local channels sections have it as **Find public
  channels...** and **Find local channels...**. See [the public list and
  asking to join](desktop-app.md#the-public-list-and-asking-to-join).
- A channel link opened from a browser or another program, or with
  **File** > **Paste a link** (Ctrl+Shift+K), joins the channel. The app
  asks first, and says what the channel is and who made it. See
  [Hermod links](logging-in.md#hermod-links).
- An invite waits in **Conversations** > **Invites and requests...**
  (Ctrl+Shift+J) and in the **Requests** section (Ctrl+5), where you
  choose **Join** or **Decline**. With **File** > **Account...** >
  **Invites** > **Auto-join channels when a verified contact invites
  you** on, invites from verified contacts join at once. It is off to
  start with. Whose invites reach you at all is under [whose requests and
  invites reach you](other-servers.md#whose-requests-and-invites-reach-you).

To invite someone, select the channel and choose **Channel** > **Invite
someone...** (Ctrl+Shift+I). Type a contact's name, or `name@server`.
They choose whether to join. An invite to an invite-only channel lets
one account in, and lasts 30 days.

**Channel** > **Copy invite link...** copies a link to share. A public
channel's link does not end. For an invite-only channel, it first asks:

- **The link lasts**: 1 hour, 1 day, 7 days (to start with) or Does not
  end.
- **The link lets in**: 1 person, 5 people, 25 people (to start with) or
  Any number of people.
- **Whoever joins is**: A member (to start with), A guest for 1 hour, A
  guest for 1 day, A guest for 1 week, or A guest for a number of days.
  See [guests and Listeners](#guests-and-listeners).
- **Number of days as a guest, 1 to 30, for the last choice above**: 30
  to start with.
- **Whoever joins only listens: they hear and read, and cannot talk,
  write or react**: off to start with.
- **Label, shown in the list of invite links (optional; the server can
  read it)**: empty to start with.

**Copy link** copies it. The link is shown this once. **Channel** >
**Invite links...** lists the open links to an invite-only channel:
yours, or everyone's for its Admins and Owners. **Revoke** ends the one
selected, and **Revoke all**, for Admins and Owners, ends every one.
Every link and unanswered invite to a channel stops working when its key
changes. See [invite links to an invite-only
channel](desktop-app.md#invite-links-to-an-invite-only-channel).

**Channel** > **Channel info** (Ctrl+I) says the channel's staff, rules,
welcome message and bans, and the most history the server lets channels
keep.

To leave, choose **Leave channel...** (Ctrl+D) in the channel's context
menu, **Leave channel** under a channel section's list, or
**Conversations** > **Leave or remove...**.

### Leaving a channel you made

A channel is never left without an Owner among its members, and an
invite-only channel never stays with nobody in it:

- The last member of an invite-only channel deletes it by leaving, after
  being asked: nobody would be left to let anyone in. Its server deletes
  it too, whoever leaves last.
- An Owner who is the last in a public or local channel chooses to leave
  it for others to find, or to delete it.
- The only Owner of a channel others are in either makes one of them its
  Owner and then leaves, or deletes the channel for everyone. Leaving
  alone is not offered. The one leaving stays on the channel's staff list
  until an Owner takes them off: nobody signs themself off it, as the
  rules that come with a staff list are signed by someone on it.
- If a channel's last Owner goes anyway, as when their account is
  closed, its Admins carry on running it, and the server's staff can
  delete it. Nobody can make a new Owner: that takes an Owner's
  signature.

## Channel staff

A channel's staff have three levels: **Owner**, **Admin** and
**Moderator**. Each level can do everything the one below it can.
Nobody kicks or bans someone at their own level or above. An Owner can
change the level of anyone on the staff, other Owners too; an Admin
changes Moderators only. A channel always keeps at least one Owner. A
channel's staff act with their own account's keys; there is no channel
password, and someone taken off the staff loses every staff right at
once. The staff can be on any server: see [channel staff on other
servers](other-servers.md#channel-staff-on-other-servers).

- **Moderators** kick people, delete anyone's message for everyone
  (**Delete for everyone...** in the history list's menu), nudge the
  whole channel, interrupt whoever is talking, and read the reports
  members send to the channel's Admins.
- **Admins** also ban and unban people, make people Listeners, make
  guests members, change the channel's settings, choose which servers it
  takes people from, revoke anyone's invite links, answer requests to
  join, and choose its Moderators. An Admin can only add, change or
  remove Moderators.
- **Owners** also choose Admins and Owners, make the channel invite-only
  or public, open it to other servers, put it on the server's public
  list, and delete it.

A channel whose staff you are on says your level in the conversation
list, as in "Testers, public, this server only: channel, you are a
Moderator, 4 can hear, 2 online". For its Admins and Owners, the row
also counts the requests to join that wait, and **Channel** > **Requests
to join...** lists them, with **Let in** and **Decline**.

### Channel settings

**Channel** > **Channel settings...** is there only for the channel's
staff. It opens **Channel settings:** and the channel's name, with a line
saying what your level lets you do. It has a tab for each subject, which Ctrl+Tab and Ctrl+Shift+Tab move
between, and the tabs have the focus when it opens:

- **For you**: your own settings for the channel, kept where they are
  for every conversation: **Conversation settings...** (Ctrl+Shift+G
  from the list) and **Nickname...**.
- **Members and staff**: the summary, the staff list, **Add to
  staff...**, **Change level...**, **Remove from staff...**, and the
  kicks, bans, Listeners and guests.
- **Rules** (Admins): **Talk time limit...**, **Keep on the server
  for...**, **History for newcomers...**, **Voice quality...**,
  **Welcome message...** and **Reports to the Admins...**.
- **Joining and servers** (Admins): **Who can invite...** and
  **Requests to join...** for an invite-only channel, and the servers
  it takes people from.
- **Owner** (Owners): making it public or invite-only, opening it to
  other servers, the public list, and **Delete channel...**.

The dialog can be made larger.

**Members and staff** has:

- **Summary**: the channel's staff, rules, bans, welcome message, how
  long its history is kept, and the most the server allows.
- **Staff**: each person on the staff with their level. It follows
  changes as they come.

Then these buttons, on the tabs above, each only for the levels shown, and **Done**:

- **Add to staff...** (Admins): asks who, then what they can do:
  **Owner: everything, including deleting the channel**, **Admin: bans,
  settings and Moderators**, or **Moderator: kicks people, deletes
  messages**. Admins add Moderators only.
- **Change level...** (Admins): for the person selected in **Staff**.
- **Remove from staff...** (Admins): for the person selected in
  **Staff**, after asking. They stay a member.
- **Kick someone...** (Moderators): asks who. From a public channel they
  can rejoin at once. From an invite-only channel they need a new invite
  link: the members' apps remember the kick, so the link they joined with
  before does not let them back in, even if the server tries.
- **Kick and change key...** (Admins, invite-only channels): kicks
  someone and changes the channel's key at once, after asking, so every
  old invite link stops working too. See [kick and change
  key](desktop-app.md#kick-and-change-key).
- **Ban someone...** (Admins): removes someone and stops them rejoining.
  Type `@example.net` to ban everyone on that server. In an invite-only
  channel, the channel's key changes, so old links stop working.
- **Unban someone...** (Admins).
- **Make someone a Listener...** and **Make a Listener a full member...**
  (Admins): see [guests and Listeners](#guests-and-listeners).
- **Make a guest a member...** (Admins, invite-only channels): their
  guest pass no longer ends.
- **Talk time limit...** (Admins): how long one person can talk at a
  time, in seconds; 0 uses the server's limit. It is 0 to start with.
- **Keep on the server for...** (Admins): how long the server keeps the
  channel's messages and voice messages for members who are away, with
  the same choices as for a contact, only those within what your server
  keeps. It opens on the channel's setting now. A channel follows the
  server's default to start with. Every member sees it in **Conversation
  settings**.
- **History for newcomers...** (Admins): how far back people who join
  can read and hear: **Nothing from before they join**, **The last
  hour**, **The last day**, **The last week**, or **All the history the
  channel keeps**, never more than the channel and the server keep. With
  **Guests get it too** checked, guests get the same; otherwise a guest
  gets nothing from before they joined. A public channel gives the last
  day to start with, and an invite-only channel nothing. When someone
  joins, a member's device hands them the keys to that history, by the
  rules it holds, and their app says so, as in "Den: you can read and
  hear the last day of history." A new device of your own is handed
  what your account could read, whatever this setting says. If the
  keys a device hands cannot open the messages or voice messages they
  are for (the app checks voice messages without playing them), it
  asks another member's device, once, and if those cannot either, it
  says "Some history in Den could not be opened."
- **Voice quality...** (Admins): the lowest and the highest voice quality
  members send in the channel, or **Any quality: each member's own
  choice**, as it is to start with. Their apps follow it.
- **Welcome message...** (Admins): what people joining are shown. It is
  encrypted, for members only. Leave it empty for none, as it is to
  start with.
- **Reports to the Admins...** (Admins): whether members who report
  someone in the channel can send the same words to its Admins too. They
  can, to start with.
- **Who can invite...** (Admins, invite-only channels): any member (to
  start with), or only the channel's staff.
- **Requests to join...** (Admins, invite-only channels): whether people
  who see the channel on the public list can ask to join it. They can,
  to start with.
- **Allow a server...**, **Take a server off the list...** and **Allow
  any server...** (Admins): which servers the channel takes people from.
  A channel has no list to start with, and takes people from any server
  its own server talks to. See [which servers a channel takes people
  from](other-servers.md#which-servers-a-channel-takes-people-from).
- **Make invite-only...** or **Make public...** (Owners): after asking.
  The channel gets a new key either way. Making it invite-only makes the
  server forget its name. Making it public lets the server learn its
  name.
- **Open to other servers...** (Owners, channels on your server only):
  after asking. The channel moves to `#Name@domain` with a new key, old
  links to it stop working, and it cannot be put back on one server
  only.
- **Put on the public list...**, or **Public list description...** and
  **Take off the public list...** (Owners, invite-only channels): the
  server and everyone who sees the list then learn the channel's name
  and description. It stays invite-only.
- **Delete channel...** (Owners): deletes it for everyone, after asking.
  Its history and settings are deleted on the server, and this cannot be
  undone.

When two of the staff change the channel's settings at the same moment,
both changes count, each made on top of the other. If both changed the
same setting, the first one counts, and the other person's app says so,
as in "Someone else changed the talk time limit of Den to 60 seconds.
Yours was not saved."

### Guests and Listeners

A guest joins an invite-only channel with a guest pass: an invite link
whose **Whoever joins is** is a guest choice. They are a member for that
time, from when they join, and can do what any member does. When it
ends, the channel's server removes them, and the channel gets a new key.
See [guest passes](desktop-app.md#guest-passes).

A Listener hears and reads in a channel, and cannot talk, write, react
or nudge there. An Admin or Owner makes a member a Listener, in a public
or an invite-only channel, or someone joins with a listen-only link.
**Make a Listener a full member...** undoes it. Nobody on the channel's
staff is a Listener. See [Listeners](desktop-app.md#listeners).

## Reporting someone

Reports go to your own server's staff, whom the apps call the server's
Admins. **Channel** > **Report someone...** and **Report this
channel...**, the conversation list's menu and the history list's menu
open the Report dialog, where you choose what is sent and read it
before it goes. A report about someone in a channel can go to the
channel's Admins too; its staff read those in **Channel** > **Reports
about this channel...**. See [reporting](reporting.md).

## Server staff

A server's staff have three roles: **Owner**, **Admin** and
**Moderator**. Each role can do everything the one below it can. The
server's staff manage accounts and channels, never what is said: nothing
they can do reads or hears a conversation, and the server's staff are not
a channel's staff.

Owners are made on the server itself, by whoever runs it. Owners choose
Admins and Moderators in the app.

In the desktop app, the **Admin** menu holds the server staff's tools,
and the **Reports** section (Ctrl+6) is for the staff only. New reports,
sign-up requests and bot requests are announced as they arrive, as in "A
new report is waiting for the server's Admins: see Admin, Reports."

### For Moderators

- **Reports...**: opens **Reports**, what people showed the server's
  Admins, oldest first, with **Read...**, **Resolve...**, **Pass
  on...**, **Act on the account...**, **Delete...** and **Done**.
  **Act on the account...** offers **Warn...**, **Keep out of public
  channels...** and **Let back into public channels**; Admins and Owners
  also get **Suspend...** and **End the suspension**. See [for server
  staff](reporting.md#for-server-staff).
- **Channels...**: opens **Channels on this server**: each channel's name
  (the server does not know the names of invite-only ones), Owners,
  members, who is in it now, who is blocked from it, and whether it is
  suspended. Its buttons:
  - **Delete channel...**: deletes it for everyone, after asking, with
    its history and settings. This cannot be undone.
  - **Suspend channel...**: puts everyone in it out, and nobody can open
    it until **Lift suspension**. Nothing is deleted. See [suspending a
    channel](reporting.md#suspending-a-channel).
  - **Lift suspension**.
  - **Block someone...**: asks for an account's name, or the full address
    of one on another server, removes it from the channel now, and stops
    it opening the channel again until unblocked.
  - **Unblock someone...**.
  - **Refresh**.

### For Admins

- **Sign-up requests...**: the people waiting for an account, each with
  their note. Choose one, then **Approve** or **Reject**. Rejecting asks
  first, and deletes the request.
- **Bot requests...**: accounts asking for the bot label, each with what
  it says it does. Choose one, then approve or reject it.
- **Accounts...**: every account, as in "Sam, Admin, bot, kept out of
  public channels". Choose one, then what to do with it: **Warn...**,
  **Suspend...** or **End the suspension**, **Keep out of public
  channels...** or **Let back into public channels**, **Disable...** or
  **Enable...**, **Make local to this server...** or **Let reach other
  servers again**, and **Remove the bot label...** for a bot. Suspending
  and disabling log the account out on every device at once. You cannot
  act on your own account, and an Owner's account is acted on only from
  the server's command line. See [acting on an
  account](reporting.md#acting-on-an-account) and [an account that is
  local to your
  server](other-servers.md#an-account-that-is-local-to-your-server).
- **Invite someone to this server...**: opens **Invite someone to this
  server**. An invite lets people create an account on this server, even
  when sign-ups are closed or need approval. Everyone else has **Invite
  someone to this server...** in the **File** menu, for one person at a
  time, if the server lets members invite.
  - **How many people** and **For how many days**: leave them empty for
    one person and the server's default time.
  - **Create invite**: shows the **Invite link** and **Invite code** this
    once, each with **Copy link** or **Copy code**.
  - **Unused invites**, with **Revoke...** for the one selected.
- **Blocked channel names...**: public channel names nobody can create.
  **Add...** blocks one and **Remove** allows it again. A channel that
  already has one stays until it is deleted.
- **Send an announcement...**: a message to everyone on the server.
- **Message of the day...**: shown to everyone as they log in, and again
  when it changes. Leave it empty for none.

### For Owners

- **Server settings...**: opens **Server settings**, with the server's
  current values. What a new server starts with is in brackets.
  - **Server name, shown when people log in (empty for none)** [empty].
  - **Who can sign up**: **Closed: only Admins create accounts (invites
    still work)** [the default], **By approval: anyone can ask, an Admin
    approves**, or **Open: anyone can sign up**.
  - **Talk time limit (channels can set a shorter one)**: 15 seconds to
    10 minutes [1 minute].
  - **Highest voice quality (channels and people choose within it)**
    [high] and **Shortest voice packets (people choose this or longer)**
    [10 ms]. See [voice quality and weak
    connections](settings.md#voice-quality-and-weak-connections).
  - **Days text messages are kept** [30], **Maximum text messages per
    conversation** [10,000], **Hours voice messages are kept** [24] and
    **Maximum voice messages per conversation** [50].
  - **Any member can create invites** [off], **Days an invite lasts** [7]
    and **Unused invites per member, at most** [5].
  - **Days announcements are kept for offline people** [7].
  - **Hours between fresh keys in conversations where something was
    said** [24], from 4 to 168, and **Days before a device that stayed
    away is removed from conversations** [90], from 30 to 365.
  - **Who can create public channels** [the staff] and **Who can create
    invite-only channels** [everyone]: **Everyone**, **The server's
    staff: Moderators, Admins and Owners**, **The server's Admins and
    Owners, not its Moderators**, or **Nobody**.
  - **Most public channels one account can have (0 for no limit; staff
    have none)** [0] and **Most invite-only channels one account can have
    (0 for no limit; staff have none)** [25].
  - **Most members of a public channel (0 for no limit)** [1,000] and
    **Most members of an invite-only channel (0 for no limit)** [100].
  - **Channels everyone joins, one per line (optional; each joins once
    and can leave)** [empty].

  **Save** saves them. Keeping less history deletes what is older or over
  the new limits from the server, for everyone, within a minute, so the
  app asks first. The rest, such as the server's domain and storage, is
  in the server's configuration file.
- **Staff...**: choose an account, then its role: **Moderator: reports,
  the server's channels, blocking someone from one**, **Admin: that, and
  accounts, sign-ups, bots, announcements and blocked channel names**, or
  **None: not on the server's staff**.
- **Schedule a restart...**: asks how long, such as `5m`, `1h30m` or
  `90s`, and a reason, which is optional and not end-to-end encrypted.
  Everyone is warned now, and again ten minutes, one minute and ten
  seconds before. Type `off` to cancel a planned restart.
- **Pair with another server...**: makes a pairing ticket that puts this
  server and one other on each other's allow lists. It asks how many
  minutes the ticket lasts, from 1 to 1440 (30 to start with), and
  copies it. Give it
  to the other server's operator in a way you trust; they enter it with
  `hermod-server federation pair use`. The ticket is shown this once.

### For everyone on the staff

- **Open the admin page**: the server's admin page, in the browser.
