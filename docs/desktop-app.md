# The desktop app

`hermod` is the desktop app for Windows, macOS and Linux. This guide goes
through the login window, then the main window from top to bottom, then
each menu in the menu bar's order, and then the **Account** and
**Settings** dialogs, setting by setting.

To install it, see [installing and building](install.md). The terminal
apps, `hermod-cli` and `hermod-tui`, have their own guide:
[the terminal clients](terminal-clients.md).

Keys and menus are written as on Windows and Linux. On macOS, Ctrl is
Command and Alt is Option, and a few things are elsewhere: see [on
macOS](#on-macos).

`hermod -V` prints the version, and `hermod --version` prints the
version and the build. Neither opens a window. `hermod --quit` closes
the copy of the app that is running, as **File > Quit** does, and
starts none. The installer uses it.

## The login window

When you are not logged in, the window shows **Log in to Hermod** and
these controls, in this order, which is also the Tab order:

- **Address, like kim@example.org** (Alt+A): your whole address. The app
  finds the server from it.
- **Password** (Alt+P). Enter here logs in.
- **Server, only if it cannot be found from your address** (Alt+V):
  usually empty. See [your address and the server](logging-in.md#your-address-and-the-server).
- **Stay logged in on this computer** (Alt+R): on to start with. The app
  then logs in by itself the next time it starts.
- **Log in** (Alt+L): the default button.
- **Log in with your browser...** (Alt+B): logs in on the server's web
  page, with your password or a passkey there. It asks how: **In the
  browser on this computer**, which opens the server's page and comes back
  by itself, or **Show a code to approve on another device**, which shows
  a web address and a short code that works for 15 minutes.
- **Create a new account...** (Alt+W): opens **Create an account**. It
  asks for the address you want, a password twice, an invite code or link
  if you have one, and a note for the server's Admins. If something is
  wrong, such as a name that is taken, a password that is too short or an
  invite that is used up, the dialog opens again at the box concerned. If
  the account must wait for an Admin's approval, the app says so.
  **About this server...** (Alt+V) opens **About this server** for the
  server in the address typed, or the invite's server: what it says about
  itself, so you can tell what it is before you sign up. See
  [Help](#help).

A line of text under the buttons says what is happening, such as
"Connecting" or why a login was refused, and the status bar says "Not
logged in". The app speaks it too.

If your account has an authenticator app on, the app asks for its 6-digit
code or a backup code after the password. **Cancel** stops the login.

A `hermod://` link pasted into the **Address** box is taken out of the box
at once, never shown, and opened. A login link logs in after asking. An
invite link opens **Create an account** with the server and code filled
in. A channel link is saved and joined once you are logged in. Links
opened from a browser or another program arrive the same way, and the app
always asks before logging in with one. See [links opened from a browser
or another program](#links-opened-from-a-browser-or-another-program).

[Logging in](logging-in.md) describes each of these.

### Links opened from a browser or another program

When you follow a `hermod://` link in a browser or another program,
a Windows or Linux desktop starts the app with the link. That copy of
the app does not keep a link that holds a secret. These links hold
one:

- A login link.
- An invitation to the server.
- A contact link.
- A link to a private channel, whether the channel is open to
  other servers or on one server only.

What that copy does depends on whether the app is running:

- If the app is running, the copy hands the link to the running app
  and ends. It does this with every link, with a secret or without.
- If the app is not running, the copy starts the app again without the
  link, hands the link over, and ends.
- If the copy cannot start the app again, it keeps running with the
  link, so that the link still works.

The link is handed over on the channel that the app uses to find a copy
of itself that is already running. Only programs in your own session on
the computer can reach that channel. Except in that last case, the app
that keeps running does
not have the link on its command line, where other programs on the
computer could read it. For the short time the first copy runs, the
link is on its command line, because that is how the desktop hands a
link over: Windows and the Linux desktops start the program that is
registered for `hermod://` links with the link as its argument.
Nothing the app does changes that. While that copy runs:

- Other programs that run as you can read its command line.
- On Linux, programs of the other users of the computer can read it
  too, unless the system hides other users' processes from them.
- On Windows, a computer that is set to record the command line of
  every program that starts keeps the link in its security log, which
  its administrators can read.

To keep a link off every command line, copy it and use **File > Paste
a link**.

A link to a public channel holds no secret. When the app is not
running, the copy that starts with such a link keeps running as the
app.

Pasting a link into the app with **File > Paste a link** never puts it
on a command line.

The Windows installer registers the app for `hermod://` links, so a
link opens Hermod even before you first start it. Uninstalling takes
that away again.

A portable copy of the app does not register itself for `hermod://`
links. When you follow a link in a browser or another program, nothing
starts the portable copy, and a portable copy that is running does not
get the link. If an installed copy has registered itself on the
computer, the link opens that copy, which has its own login and data.
Otherwise nothing opens the link.

To use a link with a portable copy, copy the link and choose **File >
Paste a link** (Ctrl+Shift+K) in the portable copy. It opens the link
on the clipboard. **Conversations > Join channel...** and
**Conversations > Add contact...** take a pasted link too, and so does
the **Address, like kim@example.org** box of the login window. See
[the portable copy](install.md#the-portable-copy).

## The main window

Once you are logged in, the window has, from top to bottom:

1. **The menu bar**: **File**, **Talk**, **Conversations**, the menu of
   the section shown (such as **Private channels**), **Channel**,
   **Status**, **Admin** (only for the server's staff) and **Help**. See
   [the section menu](#the-section-menu).
2. **Sections** (Alt+I), the list of the section shown, and **History of
   the selected conversation** (Alt+Y), side by side:
   - **Sections** has a row for each section: **Contacts**, **Private
     channels**, **Public channels**, **Local channels**, **Requests**
     and **Reports**. See [the sections](#the-sections).
   - The list of the section shown is named after the section and your
     push-to-talk key, such as "Private channels (hold ` to talk)". The
     section's own buttons are under it.
   - The history, on the right, is the widest. Under it is the message
     field, named for where it goes, as in "Write to Kim" (Alt+W), with
     **Emoji...** and **Send** beside it. Type and press Enter to send.
     Under those are the buttons for the selected conversation: **Talk**,
     **Nudge** and **Conversation settings...**.

   The message field and the buttons that act on a conversation, here
   and under each section's list, show only while a conversation is
   selected. Each button does what the menu item of the same name does.
   In a narrow window the buttons wrap onto another row.
3. **Activity** (Alt+A): a read-only box with a line for everything the
   app announced, newest at the bottom. Everything the app says through
   your screen reader is written there too, so nothing is only spoken or
   only a sound.
4. **The status bar**, in two parts: on the left, who you are logged in
   as and your status; on the right, while you talk, "Talking to" and the
   conversation's name.

Tab goes through the parts in that order: the sections, the list of the
section shown and its buttons, the history, the message field and the
buttons under it, and **Activity**. F6 moves from the sections to the
list, from the list to the history, and from the history or the message
field to the sections again. Shift+F6 goes the other way.

The window title gives your name and the server, as in
"Hermod - kim on Example Server". Without a server name, it reads
"Hermod - kim on example.org".

In a text field, Ctrl+A selects all the text. Use Command+A on macOS.
On Windows you can also Tab to a read-only box and select its text.
The usual editing keys work in the message field even if you picked
Backspace or Delete as the talk key. Password fields keep the system's
limits on copying and undoing edits.

On Linux, Ctrl+Z undoes the last keyboard edit in ordinary text fields
while they have focus. Sending a message clears its undo. Login, email,
code, recovery and link fields use only the system's own editing features.

Right after you log in or reconnect, the app says how many of your contacts
are online, as in "2 contacts online.", with no sound. Echo counts while
it is in your list. After that, each contact coming online or going is
announced, with a sound.

### When the connection drops

If the connection drops or the server restarts, the window stays as it
is. The app says "Connection lost. Reconnecting." once, with a sound. The
title gets "(not connected, reconnecting)" at the end, and the status bar
says "Not connected. Reconnecting as" and your address. The app keeps
trying by itself. When it is back, it says "Reconnected.". Until then,
the push-to-talk key and anything else that needs the server say "Not
connected. Reconnecting.". See
[troubleshooting](troubleshooting.md#connection-lost-reconnecting).

### The sections

**Sections** has a row for each section. A conversation is in one
section only.

- **Contacts** (Ctrl+1): your contacts, with Echo.
- **Private channels** (Ctrl+2): the private channels you are in, on
  your server or another.
- **Public channels** (Ctrl+3): the public channels you are in that other
  servers can reach, written `#General`, on your server or another.
- **Local channels** (Ctrl+4): the public channels you are in that are on
  your server only, written `&General`.
- **Requests** (Ctrl+5): what waits for your answer: contact requests,
  invites to channels, and, for a channel's Admins and Owners, the
  channels where people ask to join.
- **Reports** (Ctrl+6): the reports that wait for the server's staff.

A row of **Sections** reads the section's name and what waits there:

- `Private channels, 3 unread` counts the messages not yet read in the
  section's conversations, here or on your other devices. `, 1 missed` is
  added for voice messages not heard.
- `Requests, 2` counts the answers that wait. Requests to join count
  one each.
- `Reports, 4` counts the reports that wait.
- A section where nothing waits reads its name alone.

The counts change in place. A change of count is not announced by
itself: what arrives is announced as before, by the message, the voice
or the request itself.

Three sections are left out of **Sections** when they are always empty
for your account:

- **Public channels** is left out while your account is local to your
  server and you are in no public channel that other servers can reach.
  An account is not local to start with. See
  [an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server).
- **Reports** is shown only to the server's staff.

The others, Local channels included, are shown to start with.

You can turn any section but **Contacts** off on this computer, in
**Conversations > Sections**: **Show Private channels**, **Show Public
channels**, **Show Local channels**, **Show Requests** and **Show
Reports** are checked while the section shows. The app says "Local
channels turned off." or "Local channels shown." A section you turn off
stays off when Hermod starts again. Turning one off changes only the
sidebar: a request that arrives still says so. A section with no rows says so in its
list, as in "No local channels yet.", and its buttons find or create
one.

Keys:

- Ctrl+1 to Ctrl+6 go to a section and put the focus in its list. For a
  section that is left out, the app says why. For one you turned off,
  as in "Local channels is turned off. Turn it on in Conversations,
  Sections." For **Reports** it says "Reports is for the server's staff."
  For **Public channels** on an account that is local to its server it
  says "Public channels is not shown: your account is local to its
  server."
- Ctrl+Tab goes to the next section and Ctrl+Shift+Tab to the previous
  one, round at the ends. From **Sections**, the focus stays there. From
  anywhere else, it goes to the section's list.
- F6 and Shift+F6 move between **Sections**, the list of the section
  shown and the history.
- In **Sections**, the arrow keys move between the sections, and the
  section's page follows while the focus stays in **Sections**. Enter
  goes into the section's list, and Tab goes on to it as well.

Each section remembers its own selected row. The selected conversation,
the one you talk and write to, is the selected row of the conversation
section you showed last. It stays the selected conversation while
**Requests** or **Reports** is shown.

The buttons under each list:

- **Contacts**: **Add contact...**, **Share a contact link...**,
  **Remove contact** and **Sort and show...**.
- **Private channels**: **New private channel...**, **Join channel...**,
  **Invite someone...**, **Who is online**, **Leave channel** and
  **Sort and show...**.
- **Public channels**: **Find public channels...**, **Join channel...**,
  **New public channel...**, **Who is online**, **Leave channel** and
  **Sort and show...**.
- **Local channels**: **Find local channels...**, **Join channel...**,
  **New local channel...**, **Who is online**, **Leave channel** and
  **Sort and show...**.
- **Requests**: **Answer...** and **Blocked people and servers...**.
- **Reports**: **Open reports...**.

**Remove contact**, **Invite someone...**, **Who is online** and **Leave
channel** show only while a row is selected. **New public channel...**
and **New local channel...** show only if the server lets you create
those channels: on most servers, only its staff can. A local account
creates no public channels. **New private channel...** makes a
private channel, with no choice of kind. **Find public channels...**
and **Find local channels...** open your server's public list.

### The section menu

The menu after **Conversations** is that of the section shown, named
after it, and changes when the section does. Ctrl+N makes something new
in each:

- **Contacts** (Alt+O): **Add contact...** (Ctrl+N), **Share a contact
  link...** and **Contact links...**.
- **Private channels** (Alt+P): **New private channel...** (Ctrl+N) and
  **Join channel...** (Ctrl+Shift+A).
- **Public channels** (Alt+B): **New public channel...** (Ctrl+N), only
  if you may create one; **Find public channels...** (Ctrl+F); and
  **Join channel...** (Ctrl+Shift+A).
- **Local channels** (Alt+L): **New local channel...** (Ctrl+N), only if
  you may create one; **Find local channels...** (Ctrl+F); and **Join
  channel...** (Ctrl+Shift+A).
- **Requests** (Alt+R): **Answer...** and **Blocked people and
  servers...** (Ctrl+B).
- **Reports** (Alt+E): **Open reports...**.

In **Requests**, Enter, a double-click or **Answer...** answers the
selected row. A contact request can be accepted, declined or blocked. An
invite can be joined or declined, and its sender blocked when they are
not a contact. A row for requests to join opens that channel's requests
to join. It reads the channel as its own row does, then the number, as
in `General, private, made by you, this server only: 2 requests to join`.
Declining and blocking do not tell the other person.

In **Reports**, Enter, a double-click or **Open reports...** opens the
**Reports** dialog. Its buttons are **Read...**, **Resolve...**, **Pass
on...**, **Act on the account...**, **Delete...** and **Done**. See
[the Admin menu](#admin).

### The conversation list

Each conversation section lists its conversations in the order
**Sort and show** gives. A row reads like these:

- `Testers, public, this server only: channel, 4 can hear, 2 online`
- `Lab, private, made by Kim, this server only: channel, you are a Moderator, nobody else can hear, nobody online`
- `Sam Jones (sam): contact, online`
- `Kim (kim@example.net): contact, online, away, back at 3, verified`
- `Echo: test contact, plays back what you say`

For a contact on your server, the list and speech leave out the server
name. Verification, blocking and reports show the full address. A name
without `@` means your own server even when inviting someone to a
channel hosted elsewhere.

#### Sort and show

**Conversations** > **Sort and show...** (Ctrl+J), **Sort and show...**
in a conversation's menu, or the **Sort and show** button under each
conversation list opens a menu at the list. The button's name says what
is in force, as in "Sort and show: by name, unread first, unread
only". The menu has:

- The order, one checked: **In the order added** (to start with), **By
  name**, **Online first, then by name**, or **Most recent first**.
  Pinned conversations come first, then the rest in this order. It
  changes the order that counts here: your account's, on every device,
  or this device's own while it keeps one. The app says which, as in
  "Lists sorted by name on every device of your account."
- **Unread first**: off to start with. After the pinned ones, the
  conversations with anything unread or missed come first, each group in
  the order chosen. What is unread is the same on all your devices. Like
  the order, it changes your account's, or this device's own while it
  keeps one.
- **Show all** (to start with), **Show unread only** (Ctrl+U, which also
  turns it off again from anywhere) or **Show online only**, for the
  section shown: only the conversations with anything unread or missed,
  or only the contacts who are online and the channels with anyone else
  online. The conversation you have selected stays in the list
  until you move off it. It holds on this computer until Hermod starts
  again; it is a view, not a setting. The app says "Showing unread only
  in Contacts. 3 conversations."
- **Use this order on this device only**: off to start with. On, this
  computer keeps an order of its own, starting from your account's;
  off, it follows your account again.

See [pinning and sorting](settings.md#pinning-and-sorting).

A channel's row starts with its name and its kind, so that two channels
of one name are not taken for each other:

- `Testers, public, this server only` is one of your server's public
  channels, on your server only.
- `Testers on example.org, public` is a public channel that other
  servers can reach, on your server or on another.
- `Testers, private, made by Kim, this server only` is a private
  channel. Anyone can give a private channel any name, the name of
  a public channel too, so the row says who made it: the name of a
  contact, their address, or `made by you`. The app learns who made a
  channel from the channel's staff list when it opens. Until then the
  row says `Testers, private, this server only`.
- `Testers on example.net, private, made by Sam (example.net)` is a
  private channel that other servers can reach.

**Channel > Nickname...** gives the selected channel a name of your own.
It comes first in the row and in what the app says, with the rest after
it, as in `Friends (Testers, private, made by Kim, this server only)`.
A nickname is kept with your account's encrypted settings: your other
devices get it, and no server and no other member learns it. Leave the
box empty to take it away. A channel has no nickname to start with.

A channel whose staff you are on says your level, as in `you are a
Moderator`. A row can also end with:

- `, notifications muted` or `, voice muted`;
- `, volume 150%`, or `, volume 150% here` for this computer's own volume;
- `, pinned`, `, pinned here` or `, not pinned here`;
- `, 2 unread` for messages not yet read, and `, 1 missed` for voice
  messages not heard, on any of your devices.

A channel you disconnected reads `, disconnected` in place of the
counts. A contact's row also says `request pending` until they accept
you, `offline`, `, bot` after the name of a bot, and `, someone else is
in this conversation` if a device that is not theirs or yours joined it.

**Can hear** counts every other account with a device in the
conversation's encryption, online or not. **Online** is who is connected
now. See [who can hear](settings.md#who-can-hear).

Echo is a test contact that plays back what you say. It is in your
contacts to start with. Remove it like any contact (Ctrl+D); adding a
contact named echo brings it back.

Selecting a conversation shows its history and makes it the one you talk
and write to. Typing a letter moves to the next row starting with it.

The Applications key, Shift+F10 or a right-click opens the selected
row's context menu. A right-click acts on the row that is selected, so
select the row first. The menu has:

- **Talk** (Ctrl+T)
- **Write a message** (Ctrl+M)
- **Play missed voice messages** (Ctrl+P)
- **Who can hear** (Ctrl+Shift+W)
- **Mute notifications** or **Unmute notifications** (Ctrl+Shift+U)
- **Mute voice** or **Unmute voice**
- **Pin to the top** or **Unpin** (Ctrl+Shift+T)
- **Sort and show...** (Ctrl+J): see [sort and show](#sort-and-show).
- **Conversation settings...** (Ctrl+Shift+G)
- for a contact: **Verify...** (Ctrl+Shift+V), except for Echo, and
  **Report to the server's Admins...**
- for a channel: **Report someone to the server's Admins...**,
  **Disconnect** or **Connect again**, and **Report this channel to the
  server's Admins...**
- for a channel whose staff you are on: **Reports about General...**,
  with the channel's name
- **Leave channel...** or **Remove contact...** (Ctrl+D)

### Talking

Wait for confirmation before speaking. If you press again while waiting
for a grant, the first request keeps its original destination and deadline.
A refusal, release or timeout ends the wait. A late grant cannot start a
new turn.

- **The push-to-talk key**: hold it anywhere in the main window to talk
  to the selected conversation, and let it go to stop. It is the backtick
  (`` ` ``), left of 1, to start with. Double-tap locking is off by
  default. To turn it on, move **Settings** > **Talking** >
  **Push-to-talk lock time** above zero. When a second press locks a
  live turn, the app announces it and names the key to press to stop.
  **Settings** > **Talking** > **Push-to-talk key mode** can make it a
  toggle instead: press to start, press again to stop.
- **While a conversation checks a change**, such as new rules, a press
  waits instead of being refused. The app says "Checking a change in
  NAME. Keep holding to talk, or release to cancel." and the turn starts
  when the check is done. Released first, or still checking after five
  seconds, the press ends.
- **The global push-to-talk key** talks to the selected conversation from
  any app, with Hermod in the background or in the notification area.
  There is none to start with. It works as the push-to-talk key does,
  locking and toggle mode included. Choose it in **Settings** >
  **Talking** > **Global push-to-talk key...**. It needs Control, Alt or
  Windows with the key, as in Control+Alt+T, or one of F13 to F24, Pause
  or Scroll Lock alone, since every other app stops getting it. Under
  Wayland, where apps may not watch keys, your desktop sets it instead,
  through its global shortcuts portal (KDE Plasma, GNOME 48 and later,
  Hyprland and others): **Set in the desktop...** in that dialog asks it
  for the key. Where the desktop has no such portal, bind keys to
  `hermod-cli talk on` and `talk off`; see [talking with your desktop's
  keys](terminal-clients.md#talking-with-your-desktops-keys).
- **Talk** > **Talk or stop talking** (Ctrl+T), or the **Talk** button,
  starts talking, and the same again stops.
- **Talk** > **Reply: talk to whoever talked last** (Ctrl+R) talks to the
  conversation you last heard; again stops.
- **Talk** > **Reply mode: the push-to-talk key talks to whoever talked
  last**, also in **Settings** > **Talking**, makes the push-to-talk
  key, the global push-to-talk key and Ctrl+T talk to whoever talked
  last, or to the selected conversation until someone has. It is off to
  start with.

While you talk, a sound plays when you can start, and the right part of
the status bar says "Talking to" and the conversation's name. Starting
to talk says who can hear, as in "To Testers, 4 can hear", unless
**Settings** > **Talking** > **Announce who can hear when I talk, as in
To Testers, 4 can hear** is off. It is on to start with.

If someone you have not verified joined a private conversation since
you last talked there, or a member's keys changed since then, a message
box names them before you talk, as in "Before you talk in Den: The keys
of Sam (sam@example.org) changed since you last spoke there. They will
hear what you say. Press talk again to talk anyway." Press the
push-to-talk key again to talk anyway.

In a channel, its staff can interrupt: when you are on the staff,
talking while someone else talks cuts them off. A talk time limit, set by
the server or the channel, ends long talking.

Talking stops by itself, and the app says why, when the window loses
focus: when you switch to another window, minimize it, a dialog opens or
Hermod goes to the notification area. Talking with a held push-to-talk
key also stops when the menu bar or a menu opens. The microphone is never
left on behind your back. Talking started with the global push-to-talk
key is the exception: it is meant for when you are in another app, and
goes on until you let go, or press the key again after locking it.

### The history list

**History of the selected conversation** shows what this computer saved
of the selected conversation: messages, and voice messages heard, sent or
missed. The oldest is at the top, and the list opens at the newest. Items
read like these:

- `Kim, 14:02, voice, 8 seconds, missed`
- `Kim, 14:05: on my way`
- `Sam, 14:06, replying to Kim, "on my way": see you there`

Enter or a double-click on a voice message plays it, and Escape stops it.
Enter or a double-click on a message opens **Reply**, to write a reply to
it. Ctrl+O on a reply goes to the message it answers. The Applications
key, Shift+F10 or a right-click opens the selected item's context menu.

The context menu of an item has:

- for a voice message: **Play**, **Stop playing**, **Reply in text**, and
  **Mark heard** or **Mark unheard**, on all your devices;
- for someone else's item: **Mark as unread from here**;
- for a message: **Reply** and **Copy text**;
- for a reply: **Go to the original** (Ctrl+O);
- **React...**;
- **Reply by talking**;
- **Delete from this computer**;
- **Report Kim...**, with the sender's name, for someone else's item;
- **Delete for everyone...**, for your own items, and for any item if you
  are on the channel's staff, only for an item the server has: see below;
- **Clear this conversation's history...**.

**Report Kim...** opens the **Report** dialog about whoever sent the
item. The item and up to 10 before it are listed, and you check what is
sent. Nothing is sent until you have read the report and chosen
**Send**. See [reporting to your server's Admins](reporting.md).

**React...** lists common emoji, each with what it means, and **Find
another emoji...**, which finds one by name, as in [messages and
nudges](#messages-and-nudges). One you already gave says so, and choosing
it takes it back. Reactions are read at the end of the item, as in
"Reactions: 👍 from Sam and You", and a reaction to your own message is
announced as it arrives. The server does not learn who reacted to what.

**Delete for everyone...** asks first: "Delete this for everyone? The
server deletes it, and others' devices stop showing it." It deletes the
item on the server, and sends a signed note to every device. Other
devices delete their copy only if the note comes from the item's sender
or from the channel's staff, never on the server's word alone.

The menu has **Delete for everyone...** only for an item the server
has. The server gives each item it keeps a number, and the app names
the item to the server by that number. These items have no number, so
the menu does not have **Delete for everyone...** for them:

- A message of yours that waits to be sent, or that was not sent.
- A message you just sent, until the server's number for it arrives.
- A message or voice message that the server did not keep, as in a
  conversation whose server history is off. It is on this computer,
  and on the devices of those who were connected when it was sent.
- A voice message you heard live or sent, until the server says it
  kept it.
- A line the app wrote in the history itself, as in "Some messages in
  Lobby on example.org from 14:02 to 14:40 may be missing: example.net
  could not be reached."

**Delete from this computer** deletes any of these from this computer.

### Replies

A reply is a message that says which message or voice message it
answers. That is encrypted inside the reply, so the server cannot tell a
reply from any other message.

- To reply to a message, choose it and press Enter. For a voice message,
  choose **Reply in text** in its context menu. The focus goes to the
  message field, which is named for who you are answering and quotes the
  start of their message. Escape there makes it a message again.
- A reply is read aloud and listed with a lead-in, as in `Sam in Testers,
  replying to Kim, "on my way": see you there`. The quote is at most the
  first 60 characters of the original.
- If the original was deleted, the lead-in is "replying to a deleted
  message". If this computer never had it, it is "replying to a message
  this computer does not have".
- Ctrl+O on a reply selects the original when it is in the list.
  Otherwise the app says what it knows of it.

### Messages and nudges

- The message field under the history writes to the selected
  conversation: type and press Enter, or **Send**. **Talk** > **Write a
  message** (Ctrl+M) goes to it. A message is one line of up to 2,000
  characters. While the field has the focus, a push-to-talk key that
  types a character, such as the backtick, types it; hold it anywhere
  else to talk. **Emoji...**, beside **Send**, asks for
  a word such as thumbs, heart or smile, lists the emoji whose names have
  it, each read with its name, and puts the one you choose at the cursor.
  Short codes also work, in messages and reactions from every Hermod app:
  `:thumbsup:` is sent as 👍.
- An incoming message plays a sound, is read aloud, as in "Kim in
  Testers: on my way", and is written in **Activity** and the history.
  The conversation counts it as unread until speech confirms it finished or you
  select the conversation, on this computer or another of your devices.
- **Settings** > **Speech** > **Read messages aloud as they arrive**, on
  to start with, reads messages in every conversation. A conversation can
  have its own, in **Conversations** > **Conversation settings...**.
- **Talk** > **Read the newest unread message** (Ctrl+Shift+R) reads the
  newest message that was not read aloud.

### Read and heard on all your devices

What you read or hear on one device is read or heard on all of them. A
message shown in the conversation in front of you counts as read.
Reading aloud counts only when the speech service confirms it finished
that particular message. Finishing a later message does not confirm an
earlier one. An interrupted line or a screen reader announcement without
a completion signal leaves a closed conversation unread.

A voice message is heard when playback finishes, or if you stop it after
playing into its last second. Audio still waiting for the speakers does
not count. If playback never starts, the message stays unheard. Your
other devices stop counting a heard message and say nothing of it when
they connect.

When Hermod connects and something new waits that you did not read or
hear elsewhere, it says it once, two seconds later, for example "Caught
up: 3 missed voice messages in Kim, 2 in Lobby. 5 new messages in
Testers." A recording that finishes while Hermod catches up counts
once, even if the server also announces it live. Conversations with
notifications muted are counted, never said.

- **Conversations** > **Mark all as read and heard** (Ctrl+Shift+E)
  marks everything waiting, in every conversation, muted or not. It says
  what it marked: "Marked as read and heard: 7 voice messages and 12
  messages in 5 conversations. You can undo this for 10 seconds."
- **Conversations** > **Mark as read and heard** does it for the
  selected conversation, and **Mark as unread** makes its newest message
  wait again.
- **Conversations** > **Undo marking** (Ctrl+Shift+Z), within 10 seconds,
  puts back what waited before.
- In the history, **Mark as unread from here** makes the selected item,
  and what came after it, wait again.

The server keeps what you read and heard encrypted, so it cannot read it.
It sees when your devices save it, and how large it is.
- **Talk** > **Nudge** (Ctrl+G), or the **Nudge** button, plays a sound for
  the selected contact and tells them "Kim nudged you.", with your name.
  In a channel, only its staff can nudge.
- While Hermod's window is not in front, a message, a reaction to one of
  yours, a nudge, a contact request or an invite also shows as a desktop
  notification: a Windows notification, or one from the Linux desktop's
  notification service. None come for a conversation with notifications
  muted, or while your status is **Busy, do not disturb**. **Settings** >
  **Notifications** > **Show desktop notifications when Hermod is not in
  front**, on to start with, turns them off.

### Missed voice messages

Voice you missed is kept on the server, encrypted, for as long as the
conversation's history settings allow, and the conversation counts it as
missed.

- **Talk** > **Play missed voice messages** (Ctrl+P) plays the selected
  conversation's missed voice messages in time order. At the same
  time, the one that arrived first plays first. Live talking
  comes first: playing pauses for it.
- **Talk** > **Play again** (Ctrl+Shift+P) plays the last one again.
- **Talk** > **Stop playing** (Ctrl+Shift+X) stops. Choosing another
  recording ends the first immediately, even while the next downloads.
- With **Account** > **Listening** > **Play missed voice messages from
  contacts when you come back** on, the voice messages from contacts that
  you missed play by themselves when Hermod connects, oldest first. It is
  off to start with. Talking or Ctrl+Shift+X ends that, and the rest stay
  missed. Voice messages in channels never play by themselves. See
  [playing what you missed when you come
  back](settings.md#playing-what-you-missed-when-you-come-back).

### The notification area

Hermod can keep running in the notification area, with its window
hidden, so it stays logged in and plays voice. That is the system tray,
beside the clock, on Windows, and the panel's status icons, through
Ayatana AppIndicator, on Linux. In **Settings** > **Window**, each off to
start with:

- **Closing the window (Alt+F4) puts Hermod in the notification
  area**. **File** > **Quit** (Ctrl+Q) still quits.
- **Minimizing puts Hermod in the notification area**.
- **Start in the notification area when the login is saved**: Hermod
  logs in by itself and stays out of the way.
- **Start Hermod when I log in to Windows**, or **Start Hermod when I
  log in** on Linux. The app says "Hermod starts when you log in." With
  the login saved and **Start in the notification area when the login is
  saved** on too, Hermod is in the notification area and logged in, with
  no window. On Windows this is your own startup entry, so Windows'
  **Settings** > **Apps** > **Startup** and Task Manager list it too, and
  turning it off there is the same. The Windows installer offers it on a
  first install. On Linux it is an autostart file,
  `~/.config/autostart/Hermod.desktop`, which GNOME, KDE, Xfce, Cinnamon,
  MATE and LXQt run when you log in. It starts the program where it is
  now, so move Hermod to where it will stay, such as `~/.local/bin`,
  before turning it on. A window manager without autostart, such as i3 or
  sway, needs `exec hermod`, or the full path, in its own configuration
  instead.

The app says so when it goes to the notification area. To bring the
window back, start Hermod again, from the Start menu or a shortcut, or
choose **Show Hermod** in its icon's menu. The menu also has **Talk or
stop talking**, to the selected conversation, and **Quit**. On Windows,
Windows+B moves to the notification area, Enter on Hermod's icon shows
the window, and the Applications key opens its menu. On Linux the icon
has only the menu.

### On macOS

Hermod on macOS is the same app, made to fit the Mac.

**Menus.** **Settings...** (Command+comma), **About Hermod** and **Quit
Hermod** (Command+Q) are in the **Hermod** menu, the first in the menu
bar, rather than in **File** and **Help**. The Hermod menu also has
macOS's own **Hide Hermod** (Command+H). **Help** keeps **Keys**,
**About this server...** and the rest.

**Access keys.** macOS has no underlined letters in menus and dialogs, so
the Alt+letter keys this guide gives for buttons and boxes, such as
Alt+V for **About this server...** in the sign-up dialog, do nothing
there. Use Tab, or VoiceOver's rotor.

**Shortcuts.** Every Ctrl shortcut in this guide is Command, and every
Alt in a shortcut is Option, except these, which macOS keeps for itself:

| On Windows and Linux | On macOS | Why |
|----------------------|----------|-----|
| Ctrl+Tab, Ctrl+Shift+Tab: next and previous section | Control+Tab, Control+Shift+Tab | Command+Tab switches apps |
| Ctrl+Shift+1 to Ctrl+Shift+4: Available, Away, Busy, Invisible | Command+Option+1 to Command+Option+4 | Command+Shift+3 and 4 take screenshots |
| Ctrl+M: write a message | Command+Option+E | Command+M minimizes the window |
| Ctrl+W: who is online | Command+Option+O | Command+W closes the window |
| The Applications key or Shift+F10: a list's menu | VO+Shift+M | |

**Help** > **Keys** (F1) lists the keys as macOS has them, and spoken
messages name them so. F1, F6 and the other function keys may need the
Fn key, depending on your keyboard's settings.

**Closing the window** keeps Hermod running, logged in and playing
voice, as Mac apps do; Hermod says "Hermod keeps running. Click Hermod in
the Dock to bring the window back." Click Hermod in the Dock, or open it
again from Applications, and the window comes back. **Hermod** > **Quit
Hermod** (Command+Q) quits, and so do **Quit** in its Dock menu and
logging out of macOS.

**The menu bar item.** With **Show Hermod in the menu bar** on, in
**Settings** > **Window**, Hermod has an item on the right of the menu
bar, a white H on blue. Its menu has **Show Hermod**, **Talk or stop
talking**, to the selected conversation, and **Quit**. With VoiceOver,
VO+M twice moves to the menu bar's items.

**Speech.** Announcements are spoken by VoiceOver, as announcements at
high priority, while VoiceOver is on. **Speak announcements through
VoiceOver** (Command+Shift+S) is on to start with when VoiceOver is
running when Hermod first starts. With VoiceOver off, nothing is spoken
unless **With VoiceOver off, speak with the system voice** is on, in
**Settings** > **Speech**.

**The global push-to-talk key** is held with Command and Option, as in
Command+Option+T, or is F13 to F19 alone. Control+Option is refused, as
VoiceOver uses it. It needs no permission in **Privacy & Security**.

**The microphone.** Before the first turn, macOS asks whether Hermod may
use the microphone. If it may not, Hermod says where to allow it:
**System Settings** > **Privacy & Security** > **Microphone**. See [the
microphone](install.md#the-microphone).

**Links.** `hermod://` links open Hermod from any app, as soon as it is
in Applications and has been opened once. If it is running, the link
goes to it.

**Notifications** come from Hermod in Notification Center. macOS asks
once whether Hermod may show them: **"Hermod" would like to send you
notifications**, with **Allow** and **Don't Allow**. Hermod asks when it
first has one to show, or when you turn on **Show desktop notifications
when Hermod is not in front** in **Settings** > **Notifications**, never
when it starts. If they are not allowed, Hermod says "macOS does not let
Hermod show notifications. Allow them in System Settings > Notifications
> Hermod.", once each time it runs, and turning the setting on says how
it stands. **Settings** > **Notifications** says whether macOS lets
Hermod show them. To change how they show, or allow them later, use
**System Settings** > **Notifications** > **Hermod**.

## The menus

Every shortcut works from anywhere in the main window. **Help** >
**Keys** (F1) lists them.

### File

- **Account...**: what goes with your account to every device. See
  [the Account dialog](#the-account-dialog).
- **Settings...** (Ctrl+,): what this computer does. See [the Settings
  dialog](#the-settings-dialog).
- **Repeat last announcement** speaks the latest announcement on request.
  Moving focus never repeats earlier speech. Dialog feedback also appears
  in Activity. A password error stays in the form with the field to fix.
- **Speak announcements** (Ctrl+Shift+S): whether announcements are
  spoken, through your screen reader on Windows and through Speech
  Dispatcher on Linux. On to start with when a screen reader is running.
- **Paste a link** (Ctrl+Shift+K): opens the Hermod link on the
  clipboard. A channel link joins the channel, a contact link sends its
  owner a contact request after asking, a login link logs in after
  asking, and an invite link opens **Create an account**.
- **Log in on a phone...**: shows a QR code that Hermod on your phone
  scans from its login page, and **Login link, to send to your phone**,
  with **Copy link**. It works once, for ten minutes. Anyone who has it
  can log in as you, so show it to no one else. Then give the phone your
  keys with **Link a device...**.
- **Link a device...** (Ctrl+Shift+L): asks for the 8-digit code a new
  device shows, and gives it your account's keys. See [keys and
  devices](keys-and-devices.md).
- **Reports you sent...**: lists the reports your server holds from you,
  newest first, each with whom it is about, when, and whether it was
  received, looked at or taken back. **Withdraw...** takes back one that
  the server's staff have not resolved, after asking: what it held is
  deleted from the server.
- **Report drafts...**: lists the reports that were not sent, which this
  computer keeps, oldest first. **Review and send...** shows one exactly
  as it goes, and **Send** sends it. **Delete...** deletes one from this
  computer, after asking. See [report drafts](reporting.md#report-drafts).
- **Invite someone to this server...**, for everyone but the server's
  Admins and Owners, who have it in the **Admin** menu: opens **Invite
  someone to this server**, which makes an invite for one person. The
  server decides whether members can create invites, and if it does not
  let them, it says why. See [server
  staff](channels-and-staff.md#for-admins) for the dialog.
- **Log out** (Ctrl+L): logs out. If this computer stays logged in, it
  asks first, because logging out then also deletes this computer's
  encryption keys and history for the account, and using the account
  here again needs another of your devices or your recovery key. To keep
  them, close the window instead.
- **Quit** (Ctrl+Q): closes Hermod, keeping a saved login.

### Talk

- **Talk or stop talking** (Ctrl+T): talks to the selected conversation,
  or in reply mode to whoever talked last. While you scan, or talk back
  to the last channel heard, it talks to the channel just heard for the
  hold time.
- **Reply: talk to whoever talked last** (Ctrl+R).
- **Reply mode: the push-to-talk key talks to whoever talked last**: off
  to start with. The app says "Reply mode on: talking goes to whoever
  talked last." or "Reply mode off: talking goes to the selected
  conversation."
- **Select Echo test** (Ctrl+E): selects Echo. The server plays back
  the voice packets you sent. Windows checks the microphone clock
  before you talk and estimates capture times from regularly arriving
  blocks if the device provides no timestamps. An empty recording
  gives a warning and has no playback.
- **Solo: hear only the selected contact** (Ctrl+Shift+O): while it is
  on, only that contact is heard and only their messages are read aloud;
  the rest count as missed. Choose it again to hear them all. Solo is for
  contacts. With a channel selected the app says "Solo is for contacts.
  Select a contact first. To stop hearing a channel, disconnect it or mute
  its voice."
- **Deafen** (Ctrl+Shift+D): you hear no one, nor the sounds of others
  starting and stopping, until you turn it off. Who is talking is still
  announced, as in "Kim talking in General, not heard: you are
  deafened.", and the status bar says "Deafened". It stays on when
  Hermod starts again, and holds for every Hermod app on this
  computer. Off to start with.
- **Voice activity** (Ctrl+Shift+H): talks when the app hears your voice
  and stops when you go quiet, with no key. Off to start with. If you
  start talking with the push-to-talk key, voice activity does not stop
  you. See [voice activity](settings.md#voice-activity).
- **Write a message** (Ctrl+M): goes to the message field.
- **Nudge** (Ctrl+G).
- **Play missed voice messages** (Ctrl+P).
- **Play again** (Ctrl+Shift+P): plays the last voice message played
  again.
- **Stop playing** (Ctrl+Shift+X).
- **Read the newest unread message** (Ctrl+Shift+R).
- **Listening**: how you listen to your channels. See [listening to
  channels](settings.md#listening-to-channels-all-one-at-a-time-or-scan).
  It has:
  - **All channels**, selected to start with: every connected channel is
    heard.
  - **One channel at a time**: only the selected channel is heard live.
    The other channels stay connected, their messages arrive, and their
    voice is kept as missed voice messages where the channel keeps voice
    messages.
  - **Scan**: the channels of the scan list are heard, one voice at a
    time.
  - **Scan list...** opens **Account > Listening**. Choose **Apply** or
    **OK** to save these settings for the account.
    - **Channels heard while you scan**: a check box for each channel.
      None is checked to start with.
    - **Priority channel: its voice cuts in on another channel's**:
      **None** to start with.
    - **Hold time in seconds: how long the push-to-talk key stays on a
      channel after a voice ends there**: 0 to 30; 4 to start with.
    - **When the push-to-talk key moves to another channel**: **Say the
      channel's name** (to start with), **Play a sound**, or **Do
      nothing**.
  - **Talk back to the last channel heard**: off to start with. While it
    is on and you listen to all channels, the push-to-talk key talks to
    the channel a voice came from for the hold time, then to the selected
    conversation again.
  - **Connect all channels**: connects every channel you disconnected.
  - **Disconnect all channels...**: asks, then disconnects every channel.
    You stay a member of each.

### Conversations

- **New channel...** (Ctrl+Shift+N): opens **New channel**, one dialog
  with these controls, from any section. A channel section's own **New
  private channel...**, **New public channel...** or **New local
  channel...** (Ctrl+N) opens the same dialog for that kind alone, titled
  for it, with no choice of kind. Its rules are set, and then the invites sent, as soon
  as the channel is created. See also [creating a
  channel](channels-and-staff.md#creating-a-channel).
  - **Kind of channel**, with a choice for each kind you may create. **Private**: only people
    with an invite can join, and the server does not know its name.
    **Public**: anyone finds it by its name and joins, people on other
    servers too. **Local**: anyone on your server finds it by its name and
    joins, and it stays on your server. Only server Admins and Owners
    create public and local channels. A channel keeps its kind. Each choice
    says the most members such a channel takes as a server starts: 100
    for a private channel and 1,000 for the others. Once the server
    has said, each choice ends with how many channels of that kind you
    have created on this server and how many you can have, as in "Private
    channels: 2 of 25 used." Public and local channels are counted
    together. Where you cannot create a kind, its choice reads "Public
    channels: you cannot create them on this server." Only the kinds
    you may create are offered: **Private**, and **Public** and
    **Local** if the server lets you. A local account is offered no
    **Public**.
  - **Name**.
  - **A private channel takes people from**: **This server only** (to
    start with) or **Other servers too**. It is there when a private
    channel is offered, and applies to a private channel only: see [channels on your server
    only](other-servers.md#channels-on-your-server-only).
  - **Talk time limit**: **The server's limit** (to start with), which
    says how long it is, as in "The server's limit (1 minute)", or a
    shorter one: 15 seconds, 30 seconds, 1 minute, 2 minutes, 5 minutes
    or 10 minutes, as far as the server allows. A longer one would be
    cut to the server's, so none is offered.
  - **Keep on the server for**: **The server's default** (to start
    with), **Nothing**, **A day of messages, an hour of voice**, **A week
    of messages, a day of voice**, **A month of messages, a day of
    voice**, or **As long as the server allows**, only those within what
    your server keeps.
  - **Welcome message for people who join, if any**: empty to start with.
  - **Invite these contacts**: a check box for each contact, none checked
    to start with. It is there only if you have contacts. Tabbing into it
    lands on the first contact; Space checks it.

  Everything but the kind and the name can be changed later in
  **Channel** > **Channel settings...**.
- **Join channel...** (Ctrl+Shift+A): joins a channel by its name, or by
  a link to it. Before it joins from a link, the app asks, and says what
  the channel is and who made it, as in "Join test? A private channel
  made by kim@example.org. It is not one of example.org's own channels."
  or "Join test? One of example.org's public channels." A channel on
  another server is typed by its address, as in `#Lobby@example.org`; see
  [people on other servers](other-servers.md#channels-on-other-servers).
  On your own server, `Lobby` finds a channel of either kind, `&Lobby`
  only one that is on your server only, and `#Lobby` only one that is
  open to other servers.
- **Find public channels...**: the channels on your server's public list: its
  public channels, and the private channels their Owners put there.
  **Join** joins a public channel, **Ask to join** asks the Admins and
  Owners of a private one to let you in, and **Another server...**
  shows another server's list. See [the public list and asking to
  join](#the-public-list-and-asking-to-join).
- **Add contact...** (Ctrl+K) takes a name like `kim` for someone on your
  server, or `kim@example.org` for someone on [another server](other-servers.md).
  You can talk once they accept.
- **Share a contact link...**: makes a link that lets whoever holds it
  send you a contact request, whatever you chose in **Account** >
  **Invites** > **Take contact requests and channel invites from**. The
  link is shown once. See [contact
  links](other-servers.md#contact-links). The dialog has:
  - **The link lasts**: 1 hour, 1 day, 7 days (to start with), or Does
    not end.
  - **The link lets this many send you a contact request**: 1 person (to
    start with), 5 people, 25 people or Any number of people.
  - **Label, shown in the list of contact links (optional; the server can
    read it)**: a note of at most 64 characters on one line, empty to
    start with.
  - **Copy link** copies the link and says what it allows. **Cancel**
    makes no link.
- **Contact links...**: lists your open contact links with their labels,
  when they end and how often they were used. **Revoke** ends the selected
  link and **Revoke all** ends every one, after asking. The contacts you
  have stay.
- **Invites and requests...** (Ctrl+Shift+J): lists contact requests and
  channel invites waiting for you, or says "No invites or contact
  requests waiting.". The **Requests** section holds the same, and the
  requests to join your channels. **Accept**, **Decline** or **Block** a
  contact request. **Join** or **Decline** an invite, or **Block** its
  sender when they are not a contact. **Block** asks whether to block the
  person or everyone on their server. Declining and blocking do not tell
  them.
- **Blocked people and servers...**: lists the people and servers whose
  contact requests and channel invites do not reach you. What people on a
  blocked server say or write is also not played, shown or kept. **Block
  someone** adds one; choosing an entry unblocks it, after asking. See
  [blocking](other-servers.md#blocking).
- **Leave or remove...** (Ctrl+D): leaves the selected channel, or
  removes the selected contact, after asking. Leaving a channel tells its
  server that you are no longer a member, so your place is free for
  someone else. What it asks depends on the channel:
  - Others stay: "Leave General?", Yes or No. For a private
    channel it adds that rejoining needs a new invite.
  - You are the last member of a private channel: leaving deletes
    it, as nobody is left to let anyone in. It asks "Leave and delete
    Den?" first.
  - You are an Owner and nobody else is in a public or local channel:
    **Disconnect** to stop listening and keep your membership, or
    **Delete channel** to close it for everyone. You can reconnect
    without joining again.
  - If you are the only Owner and other members remain, you can
    **Offer ownership and stay until they accept** or **Delete
    channel**. Only a member on this server with a device in the
    channel can accept. You can also name a successor for when your
    account closes or clear that choice. A successor has to accept
    and remain in the channel.

  Removing a contact closes your conversation with them for
  both of you. Removing Echo takes it off every device until a contact
  named echo is added again.
- **Verify contact...** (Ctrl+Shift+V): shows the safety words to compare
  with the selected contact. See [verifying a
  contact](#verifying-a-contact).
- **Clear history...**: deletes the selected conversation's history from
  this computer, after asking. What the server still keeps can be fetched
  again.
- **Mark all as read and heard** (Ctrl+Shift+E), **Mark as read and
  heard**, **Mark as unread** and **Undo marking** (Ctrl+Shift+Z): see
  [read and heard on all your devices](#read-and-heard-on-all-your-devices).
- **Who is online** (Ctrl+W): says who is in the selected channel now.
- **Who can hear** (Ctrl+Shift+W): lists everyone who can hear the
  selected conversation, from its encryption, with display name, address,
  devices and whether you verified them. **Verify...** compares safety
  words with the person selected in the list, contact or not; see
  [verifying a contact](#verifying-a-contact).
- **Mute notifications** (Ctrl+Shift+U): the selected conversation's
  messages and nudges make no sound and are not spoken. They are still
  saved in the history.
- **Mute voice**: nobody in the selected conversation is heard, and their
  talking is not announced. Muting a contact's voice mutes them
  everywhere, channels included; muting a channel's voice mutes everyone
  in it.
- **Sort and show...** (Ctrl+J): see [sort and show](#sort-and-show).
- **Pin to the top** (Ctrl+Shift+T): keeps the selected conversation at
  the top of its list. This computer's own pin changes if it has one,
  otherwise the account's. See [pinning and
  sorting](settings.md#pinning-and-sorting).
- **Conversation settings...** (Ctrl+Shift+G): see [conversation
  settings](#conversation-settings).
- **Clear activity log**: empties **Activity**.
- **Sections**: the sections and the keys that move between the parts of
  the window. See [the sections](#the-sections). It has:
  - **Contacts** (Ctrl+1), **Private channels** (Ctrl+2), **Public
    channels** (Ctrl+3), **Local channels** (Ctrl+4), **Requests**
    (Ctrl+5) and **Reports** (Ctrl+6): each goes to that section and its
    list. For a section that is left out, the app says so.
  - **Next section** (Ctrl+Tab): goes to the next section; from the last,
    to the first.
  - **Previous section** (Ctrl+Shift+Tab): goes to the previous section;
    from the first, to the last.
  - **Next part of the window** (F6): moves from the sections to the list
    of the section shown, then to the history, then to the sections
    again.
  - **Previous part of the window** (Shift+F6): moves the other way.

#### Conversation settings

**Conversation settings...** opens the selected conversation's settings,
in named groups. Each setting that can differ on this computer sits
with its account setting: the first is labeled **your account** and
goes to every device of your account, the second is labeled **on this
device**. [Mute notifications, Mute voice, volume and read
aloud](settings.md#mute-notifications-mute-voice-volume-and-read-aloud)
gives each label in full. The dialog can be made larger.

- **On the list**:
  - **Pinned to the top, your account**: off to start with.
  - **Pinned to the top, on this device**: **Same as your account**,
    which says what your account's is (to start with), **Pinned on this
    device** or **Not pinned on this device**.
- **Notifications**:
  - **Mute notifications**: off to start with.
  - **Read its messages aloud** (**their** for a contact): **Use the
    default**, which says what the default is now (to start with),
    **Always read aloud** or **Never read aloud**.
- **Voice**:
  - **Mute voice**: off to start with.
  - **Volume, your account**, a slider in percent, from 0 to 200; 100,
    unchanged, to start with. A contact's volume is their voice
    everywhere, channels included. A channel's volume is everyone in
    it, and multiplies with each contact's own.
  - **Volume on this device**: **Same as your account** (to start with)
    or **Its own volume on this device**, which turns on **Volume on
    this device, in percent**, a slider like the one above.
- **History**:
  - **Keep on the server for**: how long the server keeps the
    conversation's messages and voice messages for whichever of you is
    away: **Nothing**, **A day of messages, an hour of voice**, **A week
    of messages, a day of voice**, **A month of messages, a day of
    voice**, or **As long as the server allows** (to start with), only
    those within what your server keeps. It shows the conversation's
    setting now. For a contact, the shorter of your two choices counts.
    A channel's is set by its Admins, here or in **Channel
    settings...**; for everyone else it is a read-only box, **Keep on
    the server for, set by the channel's Admins**. Your account's
    **Keep on the server for** still applies, and your devices keep
    their own history whatever this says.
  - **Clear this conversation's history on this device...**: as
    **Conversations** > **Clear history...**.

### Channel

These act on the selected channel.

- **Channel info** (Ctrl+I): says its staff (Owners, Admins and
  Moderators), rules, welcome message and bans, and the most history the
  server lets channels keep.
- **Connect or disconnect**: disconnects the selected channel on every
  device of your account, or connects it again. While it is disconnected
  you stay a member, nothing comes from it, and you do not count among
  those who can hear. See [connecting and disconnecting
  channels](settings.md#connecting-and-disconnecting-channels).
- **Nickname...**: asks for your own name for the channel, which is then
  said and shown before its real one. Only your own devices know it. See
  [the conversation list](#the-conversation-list).
- **Invite someone...** (Ctrl+Shift+I) takes a name like `kim` or
  `kim@example.org` for another server. They choose whether to join. The invitation says what
  the channel is and who made it, as in "Kim invites you to test. A
  private channel made by kim@example.org. It is not one of example.org's
  own channels."
- **Copy invite link...**: copies a link to the channel, to share.
  Pasting it in **Join channel...** joins it. For a private channel
  it first asks how long the link lasts and how many people it lets in:
  see [invite links to a private
  channel](#invite-links-to-an-private-channel).
- **Invite links...**: for a private channel, lists its open invite
  links, to revoke them.
- **Requests to join...**: for the Admins and Owners of a private
  channel that is on the public list, lists who asked to join. **Let in**
  sends the selected person an invitation, and **Decline** declines after
  asking.
- **Report someone...**: asks who in the selected channel, then opens the
  **Report** dialog about them. You choose what happened and what is
  sent, and read the report before it goes. See
  [reporting](reporting.md).
- **Report this channel...**: opens the **Report** dialog about the
  selected channel. Clear **Include the channel's welcome message if
  available** to leave it out. Check who will receive the report, its
  attachments and how long the server keeps it before choosing **Send**.
- **Channel settings...**: only for the channel's staff. See [channel
  settings](#channel-settings).
- **Reports about this channel...**: only for the channel's staff. The
  reports members sent to the channel's Admins, which this computer
  keeps. **Read...** shows one in full, and **Delete...** deletes it from
  this computer. See [reports to a channel's
  Admins](reporting.md#reports-to-a-channels-admins).

#### Channel settings

A channel's staff are its Owners, Admins and Moderators. Each level may
do what the levels below it may. Nobody kicks or bans someone at their
own level or above, only someone below them: an Admin cannot kick or
ban another Admin or an Owner, and an Owner cannot kick or ban another
Owner. The app says, for example, "Kim is an Owner of General, like
you. You can act only on those below you." An Owner who wants another
Owner out first changes that person's level in the staff list. See also
[channels and staff](channels-and-staff.md#channel-settings).

Every member can open **Channel settings...**. The personal switches
also appear in **Conversation settings...** (Ctrl+Shift+G). Staff have
tabs for their role. Ctrl+Tab and Ctrl+Shift+Tab move between them.
Pick a member for moderation or a report, or enter a name or address.
An invitation offers the contact list as well as manual entry.

- **For you** contains personal pins, volume, notifications, history and
  **Nickname...**. Save personal settings to keep your edits. A staff
  action has its own confirmation and does not wait for that button.
- **Members and staff**: the summary, the staff list, **Add to
  staff...**, **Change level...**, **Remove from staff...**, and the
  kicks, bans, Listeners and guests.
- **Rules** (Admins): **Talk time limit...**, **Keep on the server
  for...**, **History for newcomers...**, **Voice quality...**,
  **Edit welcome message...** and **Reports to the Admins...**.
- **Joining and servers** (Admins): **Who can invite...** and
  **Requests to join...** for a private channel, and the servers
  it takes people from.
- **Owner** (Owners) can open the channel to
  other servers, the public list, and **Delete channel...**.

The dialog can be made larger.

**Members and staff** has a read-only summary of the channel (staff,
rules, bans, welcome message, how long its history is kept and the most
the server allows) and the staff list with each one's level. These are
the buttons, each for the level named and those above it:

- **Kick someone...** (Moderators): removes someone from the channel.
  From a public channel they can rejoin at once. From a private
  channel they need a new invite link to come back, and the invite links
  they made stop working. This holds for a member who is not connected
  too: the app then says "Sam is not in Den right now. If they were a
  member, they now need a new invite link to come back." Once Sam is
  out of the channel's encryption, the members hear "Sam was kicked
  from Den by Kim.", and you hear "Sam was kicked from Den by you."
- **Kick and change key...** (Admins): only in a private channel.
  Removes someone and changes the channel's key at once, after asking.
  Use it after you decide to kick someone if you do not trust the server
  that hosts the channel. See [kick and change key](#kick-and-change-key).
- **Ban someone...** (Admins): removes someone and stops them rejoining.
  In a private channel this also changes the channel's key, so old
  invite links stop working. Type an at sign and a domain, as in
  `@example.net`, to ban everyone on that server.
- **Unban someone...** (Admins): lets someone rejoin. Type
  `@example.net` to lift the ban of a server.
- **Make someone a Listener...** (Admins): makes a member a Listener:
  they hear and read, and cannot talk, write or react. See
  [Listeners](#listeners).
- **Make a Listener a full member...** (Admins): makes a Listener a full
  member again.
- **Make a guest a member...** (Admins): for a private channel,
  makes a guest a member whose time does not end. See [guest
  passes](#guest-passes).
- **Allow a server...** (Admins): takes people from a server, by its
  domain, such as `example.net`. The first server starts the channel's
  list of servers: from then on, only people on the servers on the list
  can be in the channel, and people on other servers are removed. A
  channel has no list to start with. See [which servers a channel takes
  people from](other-servers.md#which-servers-a-channel-takes-people-from).
- **Take a server off the list...** (Admins): takes a server off the
  channel's list of servers. People on it are removed and cannot rejoin.
- **Allow any server...** (Admins): deletes the channel's list of
  servers, after asking. People on any server can then join.
- **Talk time limit...** (Admins): how long one person may talk at a
  time, in seconds; 0 uses the server's limit. 0 to start with.
- **Keep on the server for...** (Admins): how long the server keeps the
  channel's messages and voice messages: **Nothing**, **A day of
  messages, an hour of voice**, **A week of messages, a day of voice**,
  **A month of messages, a day of voice**, or **As long as the server
  allows**, only those within what your server keeps. It opens on the
  channel's setting now. A channel follows the server's limits to start
  with.
- **History for newcomers...** (Admins): how far back people who join
  the channel can read and hear, from a list: **Nothing from before they
  join**, **The last hour**, **The last day**, **The last week**, or
  **All the history the channel keeps**. Check **Guests get it too** to
  give guests the same. A public channel gives the last day to start
  with, a private channel nothing, and guests nothing. The summary
  at the top of Channel settings says what it is now.
- **Voice quality...** (Admins): the lowest and highest voice quality
  members may send in this channel, or no limit. Their apps follow it.
  Where the server's Owners set a highest voice quality below UHQ, only
  the qualities up to it are offered, and the first choice reads **Any
  quality the server allows: each member's own choice**. A channel has
  no limit to start with.
- **Edit welcome message...** is also on the **Channel** menu for
  a channel's Admins and Owners. Select the channel and open the editor
  to read the current message. Replace the text or clear it and choose
  **OK** to remove it. **Cancel** leaves it alone. The message is
  encrypted for members. New channels start without one.
- **Reports to the Admins...** (Admins): whether a member who reports
  someone in the channel can send the same words to the channel's Admins
  too. Members can, to start with.
- **Who can invite...** (Admins): only in a private channel, whether
  any member can invite people, or only the channel's staff. Any member
  can, to start with.
- **Requests to join...** (Admins): only in a private channel,
  whether people who see the channel on the public list can ask to join
  it. They can, to start with. It matters only while the channel is on
  the list.
- **Add to staff...** (Admins): asks who, then their level. Admins add
  Moderators; Owners add anyone.
- **Change level...** (Admins): for the person selected in the staff
  list. Admins change Moderators only.
- **Remove from staff...** (Admins): takes the selected person off the
  staff, after asking; they stay a member.
- **Open to other servers...** (Owners): only in a channel that is on
  your server only. Asks first: "Opening General to other servers moves
  it to #General@example.org. Old links stop working." The channel moves
  to a new room with a new key, and cannot be put back on one server
  only. See [channels on your server
  only](other-servers.md#channels-on-your-server-only).
- **Put on the public list...** (Owners): only in a private channel
  that is not on the public list. Puts it on your server's public list,
  with an optional description. See [the public list and asking to
  join](#the-public-list-and-asking-to-join).
- **Public list description...** (Owners): only in a channel that is on
  the public list. Changes its description there.
- **Take off the public list...** (Owners): only in a channel that is on
  the public list. Takes it off, after asking.
- **Delete channel...** (Owners): deletes it for everyone, after asking.
  Its history and settings are deleted on the server, and this cannot be
  undone.

Moderators also delete anyone's message for everyone from the history
list, if the server has the message: see [the history
list](#the-history-list). The staff list follows changes as they come.
Staff act under their own account's keys. There is no channel password,
someone removed from the staff loses all staff rights at once, and a
channel always keeps an Owner.

#### Kick and change key

**Kick and change key...** is in the channel settings of a private
channel, for its Admins and Owners. Moderators have **Kick someone...**
only.

A kick removes someone, and the members' apps remember it: they take
that person back in only with an invite link made after the kick, even
if the channel's server lets them in with an older one. An app that
joined the channel after the kick does not know of it, and counts on the
members who do.

**Kick and change key...** also changes the channel's key. The new key
is encrypted for the members who are left, so the kicked person's app
never gets it, and every invite link made before stops working, for
everyone. The person comes back only if a member sends them a new
invite link.

Use it when you want every old invite link to the channel to stop
working too. Otherwise **Kick someone...** keeps the person out with no
change of key.

The app asks who, and then asks: "Kick Sam from Den and change the
channel's key? Sam is removed and needs a new invite link to come
back. The device of every member changes to the new key, which takes
a moment, and the invite links made before stop working. Use this
when you do not trust the server that hosts the channel to keep Sam
out." **Yes** does it. **No** is selected first, and changes nothing.

The app then says "Kicked Sam from Den. The channel's key changes:
every member's device moves to the new key, and Sam cannot come back
with the old key or an old invite link. They need a new invite link."
If Sam is not connected to the channel at that moment, it starts "Sam
is not in Den right now. If they were a member, they are one no
longer." and goes on with the same words about the key.
Every member's app says "Den changed its key, so anyone shut out
cannot rejoin with the old one." What a change of key means for the
members is under [when a channel's key
changes](#when-a-channels-key-changes).

The app refuses it in three cases:

- The channel is public. The app says "Lobby is public: anyone can
  join it by its name, so a new key keeps nobody out. Kick Sam, or ban
  them to keep them out."
- The person is on the channel's staff. The app says "Sam is on Den's
  staff, and the staff come into the channel without an invite link,
  whatever its key. Take them off the staff first."
- The person is at your level or above, as for any kick.

If the hosting server later lets the kicked person in anyway, each
member's app takes them out and says "Sam joined Den with an invite
link that did not check out: nobody in the channel signed the link.
This device takes them out of the channel's encrypted group." or "Sam
came into Den with no invite link to show, and is not on its staff.
This device takes them out of the channel's encrypted group."

A ban also changes the key of a private channel, and keeps the
person out until an Admin or Owner lifts it.

#### Invite links to a private channel

A private channel takes a new member only with an invite link or
an invitation. Each holds two secrets: the channel's key, and a join
ticket. The key lets an app read and hear the channel. The ticket is
what lets a new account in: your app shows the channel's server, and
the members' apps, that it holds the ticket. Both are in the part of
the link after the number sign, which no app sends to a server when the
link is opened.

**Channel > Copy invite link...** opens a dialog with these controls:

- **The link lasts**: 1 hour, 1 day, 7 days (to start with), or Does not
  end.
- **The link lets in**: 1 person, 5 people, 25 people (to start with), or
  Any number of people.
- **Whoever joins is**: A member (to start with), A guest for 1 hour, A
  guest for 1 day, A guest for 1 week, or A guest for a number of days.
  See [guest passes](#guest-passes).
- **Number of days as a guest, 1 to 30, for the last choice above**: a
  number from 1 to 30; 30 to start with. It counts only with **A guest
  for a number of days**.
- **Whoever joins only listens: they hear and read, and cannot talk,
  write or react**: off to start with. See [Listeners](#listeners).
- **Label, shown in the list of invite links (optional; the server can
  read it)**: a note of at most 64 characters on one line, empty to start
  with.

**Copy link** copies the link and says, for example, "Copied an invite
link to Den. It lasts 7 days and lets 25 people in." For a guest pass
it adds "Whoever joins with it is a guest for 1 day.", and for a
listen-only link "Whoever joins with it only listens." **Cancel** makes
no link. A channel can have 100 open invite links at a time. You can
make 20 links at once and 60 an hour after that, invite links and
contact links together. Past that the server says "You are making
links too fast. Wait a few minutes."

**Channel > Invite someone...** sends an invitation instead. It
carries its own ticket, which lets one account in and lasts 30 days.

**Channel > Invite links...** lists the open links: yours, or
everyone's if you are an Admin or Owner of the channel. Each line reads
like "Link 12: made by kim@example.org, label Choir, ends in 6 days, 3
uses left, used 2 times." A guest pass adds "guest pass for 1 day"
after the label, and a listen-only link adds "listen-only". Invitations
that nobody has answered yet are in the list too, with the label
Invitation. The list never shows a link itself: a link is shown once,
when it is made.

- **Revoke** ends the selected link, after asking. You can revoke a
  link you made. Admins and Owners can revoke any link.
- **Revoke all**, for Admins and Owners, ends every link, after asking.
  The channel's key does not change, nobody is banned, and the members
  stay.

What the channel's server knows about a link: a fingerprint of the
ticket, which channel it is for, who made it, its label, when it ends,
and its number of uses so far. It does not know the channel's name or
its key, and it never has the ticket itself. When you join, your app
signs with a key that only the ticket gives. The server checks that
signature, and so does every member's app. A copy of everything the
server stores lets nobody into the channel.

Once you are in the channel you do not need a ticket again, on any of
your devices, while you stay a member. You need a new link in these
cases:

- You do not open the channel for 365 days, or you leave it. The
  channel then stays in the list, closed, and the app says "Den did
  not open: this account is no longer one of its members. Ask one of
  its Admins for a new invite link, and join with it."
- One of the channel's staff kicks you. The app says "You were kicked
  from Den. It stays in your channels, closed, with its history. To
  come back, ask a member for a new invite link, and join with it."
- None of your devices is in the channel any more: you started over
  with new keys, or your devices were all taken out of it. The app
  says "The members' apps did not let this device back into Den: your
  account has no device left in the channel, and no invite link that
  they take. Den stays in your channels, closed. Ask a member for a
  new invite link, and join with it."

A link lets you in once. The link you joined with before does not let
you in again, even if it has uses left: the app says "This invite link
has been used up. Ask one of the Admins of Den for a new one." Anyone
who may invite people to the channel can give you a new one.

The members' apps check every newcomer themselves, and do not take the
server's word for it. Your app shows theirs the link you joined with,
as its maker signed it, when it comes into the channel. Only an
account that already has a device in the channel, or is on the
channel's staff, comes in without a link. When someone else does, each
member's app takes them out again and says "Sam came into Den with no
invite link to show, and is not on its staff. This device takes them
out of the channel's encrypted group." When the link is not one that a
member or the staff signed, it says "Sam joined Den with an invite
link that did not check out: nobody in the channel signed the link.
This device takes them out of the channel's encrypted group." The
other reasons it can give in that message are:

- "their app did not show what they signed to join"
- "the link they showed is not the one they signed for"
- "they did not show that they hold the link": the newcomer has what
  the link's maker signed, which the channel's server stores, and not
  the link itself.
- "whoever made the link does not belong in the channel": the link is
  from someone whom your app is taking out of the channel.
- "only the channel's staff can invite people to it"
- "a guest made the link, and guests cannot invite"
- "a Listener made the link, and it is not listen-only"

Your account remembers whom your app takes out until they are out of
the channel, on all your devices and when the app starts again. Until
then your app sends no voice and no messages to the channel.

The person who was taken out is told "The members' apps did not take the
invite link you joined Den with: they could not check who made it. Den
stays in your channels, closed. Ask a member for a new invite link,
and join with it."

When a link does not let you in, the app says which it is. It takes
the channel off your list, unless the channel was in your list before
you opened the link:

- "This invite link has expired. Ask one of the Admins of Den for a new
  one."
- "This invite link has been used up. Ask one of the Admins of Den for
  a new one."
- "This invite link no longer works. Ask one of the Admins of Den for a
  new one.": the link is revoked, or the channel has a new key.
- "This invite link is not complete, and lets nobody in. Ask one of
  the Admins of Den for a new one.": the link lost its last part on its
  way to you.
- "This invite link did not check out: it does not say what the
  channel's server has for it, or this device's clock is more than 5
  minutes off. Ask one of the Admins of Den for a new one.": the link is
  a [guest pass](#guest-passes) and the channel's server could not
  match it with what your app signed for it. Set your computer's clock
  first, then open the link again. You need a new link if the link is
  not as its maker sent it.

If a member invited you, your app may still be waiting for that
member's device list when you join. Messages wait while the app
checks it. Once the channel is ready, press Talk again to speak.

For an invitation the messages say "This invite" in place of "This
invite link".

As an Admin or Owner of a channel, you can keep inviting to its staff:
**Channel > Channel settings... > Who can invite...**. A member who then
tries is told "Only Den's staff can invite people to it." Links that
members already have keep working until they end or you revoke them.

When a channel's key changes, every invite link and unanswered
invitation to it stops working.

A public channel's link has no key and no ticket, and does not end.

#### Guest passes

A guest pass is an invite link to a private channel that makes
whoever joins with it a guest. As a guest, you are a member for a set
time: 1 hour, 1 day, 1 week, or a number of days up to 30. The time
counts from the moment you join, not from the making of the link. You
hear, read, talk and write as any member does. A link you make gives
whoever joins a member's place unless you choose otherwise in
**Whoever joins is**.

- When you open a link that is a guest pass, the app says "This link is
  a guest pass: you are a member of Den for 1 hour from when you join."
  For one that is also listen-only it ends ", and you only listen
  there." Your app then signs, with your account's key, that your
  account joins the channel as a guest for that time. The channel's
  server lets a guest in only with that signature.
- When you join with a guest pass, the app says "Your guest pass for
  Den ends at 18:00." For an end on another day it says the day too, as
  in "Your guest pass for Den ends on Mon 18:00." It says so again each
  time you connect. The channel's line in the list has "guest until
  18:00".
- [Who can hear](settings.md#who-can-hear) says who is a guest, as in
  "Sam Jones (sam@example.org), guest until 18:00, 1 device, not
  verified". **Channel settings...** lists them in its summary: "Guests:
  Sam until 18:00."
- When your pass ends, the channel's server removes you from the
  channel. The app says "Your guest pass for Den ended. It stays in
  your channels, with its history. To join again, ask one of its Admins
  for a new invite link." The others hear "Sam's guest pass for Den
  ended."
- Taking a guest out of the channel's encryption gives it fresh keys,
  and the guest's devices get none of them. The channel's key does not
  change. A guest who left cannot come back with it: the server refuses
  the used pass, and the members' apps refuse a join on a pass whose
  time is over, whatever the server does. To take the old key from them
  too, use **Kick and change key...** on them: it works for someone who
  is no longer in the channel.
- As an Admin or Owner, you can make a guest a member whose time does
  not end: **Channel > Channel settings... > Make a guest a
  member...**.
  The app says "Sam is now a member of Den: their guest pass no longer
  ends." The guest's app says "You are now a member of Den: your guest
  pass no longer ends."
- If you are a member already and open a guest pass, you stay a member:
  the pass does nothing for you.

The channel's server knows who is a guest and when each pass ends, and
tells the channel's members. It also hands them what each guest's app
signed. When the server says a pass ended, your app takes that guest
out of the channel's encrypted group only if all of this holds:

- The guest's own signature for the pass checks out against the
  guest's key as your app knows it.
- The time the guest signed for is over by your computer's clock, and
  has not been over for more than a day.
- The channel's rules, which its Admins and Owners sign, do not say
  that the guest was made a member since.
- The account is not on the channel's staff.

The server's word alone removes nobody from the encrypted group. When
you make a guest a member, your app writes that into the channel's
rules with the time, so a server cannot use the guest's old signature
afterward. If your computer's clock is more than 5
minutes off, a guest pass does not let you in, and the app says "This
invite link did not check out: it does not say what the channel's
server has for it, or this device's clock is more than 5 minutes off.
Ask one of the Admins of Den for a new one." A public channel has no
guest passes: anyone can join it.

#### Listeners

A Listener is a member who hears and reads in a channel, and cannot
talk, write, react or nudge there. A Listener counts among those who
can hear. A channel has no Listeners unless its staff make some.

There are two ways to become one:

- An Admin or Owner makes a member a Listener: **Channel > Channel
  settings... > Make someone a Listener...**. The app says "Sam is now a
  Listener in Den: they hear and read there, and cannot talk, write or
  react." This works in public and private channels.
- Someone joins a private channel with a listen-only link, which
  is one made with **Whoever joins only listens: they hear and read,
  and cannot talk, write or react** checked.

As a Listener, you hear "You are a Listener in Den: you hear and read
there, and cannot talk, write or react." when it starts. You hear it
again whenever you press the push-to-talk key there, send a message,
react or nudge. The channel's line in the list has "you are a
Listener".
[Who can hear](settings.md#who-can-hear) says who listens, as in "Sam
Jones (sam@example.org), Listener, 1 device, not verified", and
**Channel settings...** lists them: "Listeners: Sam."

**Channel > Channel settings... > Make a Listener a full member...**
undoes it. The app says "Sam is a
full member of Den again: they can talk, write and react there." Sam's
app says "You are a full member of Den again: you can talk, write and
react there." A channel can have 1,000 Listeners. Nobody on a channel's
staff is a Listener: take someone off the staff first.

Who listens is part of the channel's rules, which its Admins and Owners
sign. The channel's server refuses a Listener the floor and their
messages. Every member's app takes nothing new from a Listener in the
rules: no voice, no message and no reaction, live or kept by a server.
What your device already has from that person stays. What it does not
have yet is not taken while they are a Listener, even if they sent it
before. It is taken again once they are a full member.

When you open a listen-only link, the app says "This link is
listen-only: you hear and read in Den, and do not talk, write or react
there." For someone who joined with a listen-only link, every member's
app holds that person to listening by what their own app signed when
it joined, and the server refuses them the floor and their messages.
That lasts until an Admin or Owner makes them a full member. What they
signed names the channel's key at the time. When the channel changes
its key, the app of the Admin or Owner who changes it puts everyone
who joined with a listen-only link on the channel's list of Listeners,
in its signed rules. The members' apps then hold them to listening in
the same way as before, whatever the channel's server does.

An Admin's, Owner's or Moderator's app signs each invite link it makes,
over all of it: how long it lasts, how many people it lets in, whether
it is a guest pass and for how long, whether it is listen-only, and its
label. The channel's server takes a link from the channel's staff only
as it was signed.

#### The public list and asking to join

Every server has a public list of channels. Each of its public channels
is on the list by its name. A private channel is on the list only
when one of its Owners puts it there.

**Conversations > Find public channels...** opens the list of your own
server. The dialog has a list, **Channels on your server's public
list**, and four buttons: **Join**, **Ask to join**, **Another
server...** and **Close**. Each channel is one line:

- "Lobby: public" is a public channel. **Join** joins it.
- "General: private. For the choir" is a private channel with
  the description its Owner wrote. **Ask to join** asks its Admins and
  Owners.
- "Den: private, takes no requests to join" is a private
  channel whose Admins or Owners turned requests off. You need an
  invitation or an invite link from a member.

**Another server...** asks for a domain, such as `example.net`, and
opens that server's list. This needs both servers to talk to each
other; see [people on other servers](other-servers.md#the-public-list-of-another-server).
A list shows at most 500 channels. When a server has more, the dialog
says "The server has more channels than fit in one list. Join a channel
by its name to find it."

**Ask to join** first asks: "Ask to join General? Its Admins see your
address and that you asked. If one of them lets you in, you get an
invitation." After **Yes** the app says "Asked to join General. Its
Admins see your address and that you asked. If one of them lets you in,
you get an invitation to it."

- When an Admin or Owner lets you in, an invitation arrives, as in
  "Invitation from kim@example.org, who is not a contact, to General. A
  private channel made by kim@example.org. It is not one of
  example.org's own channels. Join, decline or block it in Invites and
  requests." Join it in **Conversations > Invites and requests...**.
  The app does not join it by itself. The invitation reaches you
  whatever you chose in **File > Account > Invites > Take contact
  requests and channel invites from**, unless you blocked its sender or
  their server.
- When an Admin or Owner declines, the app says "Your request to join
  General was declined." It does not say who declined or why.
- A request waits for 30 days. While it waits, asking again says "You
  have asked to join General already. Its Admins have not answered."
- After an answer, you can ask again 24 hours later. Before that, and
  when you ask too often, the app says "You cannot ask to join General
  right now. Try again later." The server limits requests to join as it
  limits contact requests.

Typing the name of a listed private channel in **Join channel...**
does not join it. The app says "General is a private channel. Ask
to join it, and its Admins can let you in."

##### Putting a private channel on the list

Only an Owner of the channel can, and only on the channel's own server.
On a new server only staff can list a private channel they own.
Owners can change who can list one. Otherwise the
app says "Only server staff can put a channel on this server's public
list." or "Nobody can put a channel on this server's public list."

Choose **Channel > Channel settings... > Put on the public list...**. The
dialog says "Listing General shows its name and description to the
server and to everyone on its public list." and has one field for a
description of at most 200 characters, which can stay empty. After
**OK** the app says "General is on example.org's public list as
General, with no description.", or the same with the description.

Listing changes these things and nothing else:

- The server learns the channel's name and the description. Before, it
  knew a private channel only by a number. The people who run the
  server can read both.
- Everyone with an account on the server sees the name and the
  description in the list. So does everyone on a server that talks to
  yours.
- The name is taken on that server: nobody can create a public channel
  with it or list another channel by it. The app says "A channel with
  that name is on this server's public list already."

The channel stays private. Its key, its messages and its voice stay
encrypted for its members, and the server still cannot read or hear
them. Nobody joins without an invitation or an invite link, and the
limit on members of a private channel still applies.

**Channel > Channel settings... > Public list description...** changes
the description. **Channel > Channel settings... > Take off the public
list...** asks "Take General off the public list? Requests to
join it that wait are dropped." and then says "General is off
example.org's public list. Requests to join it that waited are
dropped." A channel also leaves the list when it is
deleted. It stays on the list when its key changes. The people who run
the server can take a channel off the list.

##### Answering requests to join

Requests go to the channel's Admins and Owners. When someone asks, the
app plays the invitation sound and says "Kim asks to join General." The
channel's line in the conversation list then ends its level with the
number waiting, as in "General, private, made by you, this server only:
channel, you are an Admin, 1 request to join".

**Channel > Requests to join...** lists them, one line each: "Kim
(kim@example.org) asks to join General, 2 hours ago." With none, the
app says "Nobody is waiting to join General."

- **Let in** sends the selected person an invitation with a join ticket
  for one account, which lasts 30 days. The app says "Invited
  kim@example.org to General.", and adds that the invitation went to
  keys nobody has verified when the person is not one of your contacts.
- **Decline** asks "Decline Kim's request to join General? They are
  told only that it was declined." After **Yes** the app says "Declined
  Kim's request to join General. They are told only that it was
  declined."

The server keeps each request's address and time until it is answered
or 30 days have passed, and shows it only to the channel's Admins and
Owners. Your app tells the server that a request has its answer, not
which answer. The server does see that an invitation ticket was made.
A channel holds at most 100 waiting requests. Of these, at most 25
come from any one other server.

To stop requests, choose **Channel > Channel settings... > Requests to
join...** and then **General takes no requests to join**. The app
says "General takes no requests to join now. Requests that wait stay
until an Admin answers them." The channel stays on the list, marked as
taking no requests. **People can ask to join General** allows them
again.

#### When a channel's key changes

A private channel's key changes when an Admin or Owner bans someone
or uses **Kick and change key...** there. The app says "Lobby changed
its key, so anyone shut out cannot rejoin with the old one."

The encryption of the channel then starts again, and the app of each
person in the channel joins it again by itself. This takes a few
seconds. An app cannot read what was written before it joined. So:

- A message you write in those seconds waits on your device until the
  people who were connected to the channel have joined again, and for
  10 seconds at most. The app says "Waiting to send to Lobby: the
  channel changed its key, and its people are joining again." and then
  "Sent your waiting message to Lobby."
- Someone who was not connected when the key changed joins again when
  their app next connects. They cannot read or hear what was sent in
  the channel between the change and that moment. The app does not wait
  for them, because it cannot encrypt for a device before that device
  has joined.
- The history that was already on each device stays there.

A message you write while someone is being taken out of a
conversation, just after a ban or a kick, waits on your device the same
way until they are out, so it never reaches them. So does one written
while the app checks who is in the conversation and takes out anyone
who should not be there. The app says "Waiting to send to Lobby: a
change to who is in it is still going through." or "Waiting to send to
Lobby: checking who is in it and removing anyone who should not be
there." and then "Sent your waiting message to Lobby."

There is no setting for this.

### Status

- **Available** (Ctrl+Shift+1).
- **Away** (Ctrl+Shift+2).
- **Busy, do not disturb** (Ctrl+Shift+3): no desktop notifications come
  while it is on.
- **Invisible** (Ctrl+Shift+4): your contacts see you as offline, with no
  status message. It does not hide everything: the server still knows you
  are connected, and the members of your conversations still see that
  you are in them. See [being invisible](settings.md#being-invisible).
- **Away when idle...**: opens **Settings** at **Talking**, where
  **Away when idle** shows you as away while your status is Available
  and nobody has used this computer for a while: after 10 minutes to
  start with.
- **Status message...** (Ctrl+Shift+M): a short message for your
  contacts, up to 100 characters. Leave it empty for none.

The status in force is checked, and the status bar shows it. Each of your
devices says how available it is, and your contacts see the most
available: busy on any device, then available on any, and away only if
every device is. So an idle computer does not hide that you are using
your phone. **Away when idle** never changes Busy or Invisible, and your
status as you set it stays as it is.

### Admin

Only the server's staff have this menu: its Moderators, Admins and
Owners. Each role sees what it may do, and what the roles below it may.
See also [server staff](channels-and-staff.md#server-staff).

- **Reports...** shows Moderators the subject, category, date and
  forwarding consent for each open report. New reports are announced.
  - **Read...** asks the server for just that report. It checks access
    and records the read. The reporter chose what to send.
  - A verified private case lets you suspend or delete the reported
    channel. The action applies to everyone. Deleting the report
    itself leaves the channel alone.
  - **Resolve...** asks what was made of it: "Acted on it", "Looked at
    it, and did nothing" or "It was false: this counts against its
    reporter". The reporter is told that it was looked at, never which.
  - **Pass on...** sends it to the Admins of the other server it
    concerns, if the reporter allowed that, after asking.
  - **Act on the account...**, for a report about a person, lists what
    you can do to that account: **Warn...**, **Keep out of public
    channels...** and **Let back into public channels**. Admins and
    Owners also get **Suspend...** and **End the suspension**. For a
    report about a channel the app says "Report 4 is about a channel,
    not a person."
  - **Delete...** deletes the report and what it holds, after asking.
  - **Done** closes the dialog.

  See [reporting](reporting.md#for-server-staff).
- **Channels...** lists hosted public channels, their Owners,
  member counts and limits, online counts and suspension status.
  **Suspend channel...** stops everyone opening it until **Lift
  suspension**. **Delete channel...** permanently removes the channel,
  its settings and stored history. Both ask first. A change to the
  channel may require **Refresh** before you can act again.
- **Sign-up requests...** (Admins): review requests in one list. Approve or reject the selected request and continue with the next one.
- **Bot requests...** (Admins): lists accounts asking for the bot label,
  with what each says it does and who runs it; approve or reject one.
- **Accounts...** (Admins): the accounts, each with its role and whether
  it is a bot, disabled, suspended, kept out of public channels or local
  to this server. Filter accounts, select a row and choose an available action. Actions include **Warn...**,
  **Suspend...** or **End the suspension**, **Keep out of public
  channels...** or **Let back into public channels**, **Disable...** or
  **Enable...**, **Make local to this server...** or **Let reach other
  servers again**, and **Remove the bot label...** for a bot.
  **Close account permanently...** shows the account name and asks
  for confirmation. Private channels pass to an eligible successor
  who accepted or close. If the account is suspended, they all close.
  An Owner's
  account, and your own, are not acted on from here. See [acting on an
  account](reporting.md#acting-on-an-account).
- **Invite someone to this server...** (Admins): creates an invite link
  that lets someone sign up, even when sign-ups are closed. The link and
  the code are shown once, each in a read-only box with a **Copy**
  button. Unused invites are listed below; select one to revoke it.
- **Blocked channel names...** (Admins): public channel names nobody may
  use. **Add...** blocks one, **Remove** allows it again. A channel that
  has one already stays until it is deleted.
- **Send an announcement...** (Admins): a message to everyone on the
  server.
- **Message of the day...** (Admins): a message everyone sees when they
  next log in, and again only when it changes.
- **Server settings...** (Owners): one dialog for the server's rules: see
  below. Keeping less history asks first, as older history is then
  deleted for everyone. The rest, such as the server's domain, addresses
  and storage, is set in its configuration file.
- **Staff...** (Owners): choose an account, then its role: Moderator,
  Admin, or none. Owners are made on the server itself, and are not
  listed.
- **Schedule a restart...** (Owners): restarts the server later. It asks
  how long (5m, 1h30m, 90s) and, optionally, why. Everyone is warned now,
  ten minutes, one minute and ten seconds before. Type off to cancel a
  planned restart.
- **Pair with another server...** (Owners): makes a pairing ticket. Two
  servers that have federation on use one to put each other on their
  allow lists, so that neither operator edits a list. The app asks how
  many minutes the ticket lasts, from 1 to 1440; 30 to start with. It
  copies the ticket to the clipboard and says "Copied a pairing ticket.
  It pairs one server with example.org, once, and ends at 14:30. Give it
  to that server's operator in a way you trust. They run hermod-server
  federation pair use and enter it." The ticket is shown this once: your
  device makes it, and the server keeps only its hash. It pairs one
  server, and whoever holds it can use it until it ends, so send it only
  to that operator. When the other server has used it, the Owners who
  are logged in are told "example.net used a pairing ticket: it is on
  this server's allow list. The pairing is complete when example.net has
  checked this server's answer." Your server is not told whether the
  other server took its answer. The other server's operator sees "Paired
  with example.org." when it did. If federation is off on your server,
  the app says "Federation is off on this server, so it cannot be paired
  with another server."
- **Open the admin page** (Moderators): the server's admin page, in the
  browser.

The server's staff manage accounts and channels, never content: nothing
here reads or hears a conversation, and the server's staff never act as
a channel's staff.

**Admin** > **Server settings...** has these controls. The terminal
clients set each with `server set` and the name in brackets. What a new
server starts with is given for each, unless its configuration file
says otherwise.

- **Server name, shown when people log in (empty for none)** (`name`):
  shown when people log in and in the title bar. Empty to start with.
- **Description, a sentence or two shown on the web pages and before
  people sign up (empty for none)** (`description`): at most 300
  characters, on one line. Empty to start with.
- **Web pages' accent color, light theme** (`accent`) and **Web pages'
  accent color, dark theme** (`accent-dark`): the color of links and
  buttons on the server's web pages, in any CSS form, such as `#1d4ed8`
  or `rgb(29 78 216)`; empty for Hermod's own. The server refuses a color
  with less than 4.5 to 1 contrast against that theme's background, and
  says which one it failed against. The logo is set on the web page
  **Branding** or with `hermod-server brand logo`.
- **Who can sign up** (`signups`): **Closed: only Admins create accounts
  (invites still work)** (to start with), **By approval: anyone can ask,
  an Admin approves**, or **Open: anyone can sign up**.
- **Talk time limit (channels can set a shorter one)** (`talk-limit`):
  15 seconds, 30 seconds, 1 minute (to start with), 1 minute 30 seconds,
  2 minutes, 3 minutes, 5 minutes or 10 minutes.
- **Highest voice quality (channels and people choose within it)**
  (`voice-quality`): from Minimal to UHQ. High to start with. See [voice
  quality](settings.md#voice-quality-and-weak-connections).
- **Shortest voice packets (people choose this or longer)**
  (`voice-packets`): 10, 20 or 40 ms; 10 ms to start with. See [voice
  quality](settings.md#voice-quality-and-weak-connections).
- **Days text messages are kept** (`text-days`): 30 to start with.
- **Maximum text messages per conversation** (`text-count`): 10,000 to
  start with.
- **Hours voice messages are kept** (`voice-hours`): 24 to start with.
- **Maximum voice messages per conversation** (`voice-count`): 50 to
  start with.
- **Any member can create invites** (`member-invites`): off to start
  with.
- **Days an invite lasts** (`invite-days`): 7 to start with.
- **Unused invites per member, at most** (`invites-per-member`): 5 to
  start with.
- **Days announcements are kept for offline people**
  (`announcement-days`): 7 to start with.
- **Hours between fresh keys in conversations where something was said**
  (`refresh-hours`): 24 to start with, from 4 to 168. The members'
  devices make new keys for a conversation that often, so keys copied
  from a device reach back less far.
- **Days before a device that stayed away is removed from
  conversations** (`idle-days`): 90 to start with, from 30 to 365. A
  device comes back by itself when it is used again.
- **Who can list private channels in the public directory** (`public-channels`): **Everyone**,
  **The server's staff: Moderators, Admins and Owners** (to start with),
  **The server's Admins and Owners, not its Moderators**, or **Nobody**.
- **Who can create private channels** (`private-channels`): the same
  choices; **Everyone** to start with.
- **Most private channels one account can have (0 for no limit; staff
  have none)** (`private-channels-per-account`): 25 to start with.
- **Most members of a public channel (0 for no limit)**
  (`public-members-per-channel`): 1,000 to start with.
- **Most members of a private channel (0 for no limit)**
  (`private-members-per-channel`): 100 to start with.
- **Channels everyone joins, one per line (optional; each joins once and
  can leave)** (`auto-join`): empty to start with. Each person joins each
  once, and one they leave stays left.

The server's staff have no limit on channels, and count as members like
anyone.

### Help

- **Keys** (F1): lists the keys, in a message box.
- **Message of the day**: announces the server's message of the day
  again, and writes it in **Activity**.
- **Save a diagnostic report...**: asks where to save a zip file with the
  version and build, the system, this computer's settings and the last
  two log files, to attach to a bug report. Nothing is sent. See
  [troubleshooting](troubleshooting.md#a-diagnostic-report).
- **Open the log folder**: opens the folder with the diagnostic logs and
  crash reports.
- **About this server...**: opens **About this server**, with one
  read-only text box, **Server information**, that has the focus: what
  your server says about itself, one line each, such as "Name: Example
  Talk", "Description:", "Sign-ups:", "Languages: English, German",
  "Location:", "Contact email:" or "Contact account:", a line on reaching
  the staff by reporting from the app, the number of accounts and the
  blocked servers if the server publishes them, the web addresses of its
  about page, its "What it can and cannot see" page, its terms of service
  and privacy policy, and the server's version. Lines the server leaves
  out are not shown. It says "Reading what the server for ... says about
  itself..." until the answer comes, then speaks "Read what the server
  says about itself." The server's logo is never shown. **Close** (Enter
  or Escape) closes it.
- **About Hermod**: the version, such as 0.1.1-dev.57 for a dev build,
  and the build: the commit it was made from and its date, and the
  protocol commit. A bug report should name the build.

If Hermod closed unexpectedly the last time, **Hermod closed
unexpectedly** opens once when it starts, saying "Hermod closed
unexpectedly last time. A crash report is in the log folder.", with
**Open the log folder** (Alt+O) and **Close**, which Enter and Escape
press.

## The Account dialog

**File** > **Account...** holds what goes with your account to every
device. It has a tab for each subject, and **OK**, **Cancel** and
**Apply**. Ctrl+Tab and Ctrl+Shift+Tab move between tabs. Ctrl+1
through Ctrl+9 select a tab by number. You can resize the dialog or
scroll a page to reach controls outside the visible area. If a
display name or status message is too long, **OK** says so and leaves
the dialog open at that box.

### Profile

Your display name and status message are encrypted with your profile
key, which only your contacts and the members of your conversations
have. The server sees only your address.

- **Display name**: up to 64 characters; empty to start with. People see
  it with your address after it, as in "Sam Jones (sam@example.org)".
- **Status**: **Available** (to start with), **Away**, **Busy, do not
  disturb** or **Invisible, shown offline to contacts**.
- **Status message**: up to 100 characters; empty to start with.

### Sign-in and security

**Email** shows the verification date or **No verified email address**.
Hermod does not save the address. Enter a new address, choose **Send code**
and enter the six digits here. **Send again** uses the same address.
Choose **Verify** to finish or **Cancel email change** to clear the form.
Closing Account or logging out also clears the address and code.
**Remove email address** asks for confirmation. **Pending requests**
lists requests you can stop or approve.

- **Change password...**: asks for your current password and the new one
  twice, all hidden. This device stays logged in; your other devices and
  browsers are logged out. The app then says "Password changed. Your
  other devices are logged out."
The same tab lists passkeys, backup codes and two-step verification.
Setting up an
  authenticator app shows the setup key as text, with **Copy key**, and
  its `otpauth://` setup link; enter a code from the app to turn it on.
  The backup codes are then shown once, to copy and save. Passkeys are
  listed, and **Remove passkey...** removes one. **Add a passkey in the
  browser**, when the server has web pages, opens your account page,
  where you add one. **Approve a browser's login...** logs in a browser
  that shows a code.
- **Open my account page**, when the server has web pages: your account
  on the server's web page.

See [login security](keys-and-devices.md#login-security).

### Devices and keys

- **Devices** lists the devices and browsers logged in to your account,
  with this one marked. **Log out device...** logs the selected one out,
  after asking.
- **Link a device...**.
- **Create a new recovery key...**: your current one stops working.
- **Change keys and unlink other devices...**: for a lost or stolen
  device.
- **Start over with new keys...**: only on a device that is not linked
  yet, for when you have no other device to link it with.

[Keys and devices](keys-and-devices.md) explains each of them.

### Listening

Choose the channels to scan, priority, hold time, announcement and
whether to talk back to the last channel heard. **Talk > Listening >
Scan list...** opens this tab directly.


How voice messages reach you, on every device of your account.

- **Play missed voice messages from contacts when you come back**: off to
  start with. See [playing what you missed when you come
  back](settings.md#playing-what-you-missed-when-you-come-back).
- **Download missed voice messages ahead on this device...** opens
  **Settings > Output**. Following the link back applies changes to
  the second window and returns to the first one.

### Contacts and invites

- **Auto-join channels when a verified contact invites you**: off to
  start with. Otherwise each invite waits in **Conversations** >
  **Invites and requests...**.
- **Invites waiting...**: opens **Invites and requests**.
- **Take contact requests and channel invites from**: **Anyone** (to
  start with), **People on my server** or **My contacts**. Requests and
  invites from anyone else are dropped, and their senders are not told.
  See [whose requests and invites reach
  you](other-servers.md#whose-requests-and-invites-reach-you).
- **Share a contact link...** and **Contact links...** work as in the
  [Conversations](#conversations) menu.

Inviting someone to the server itself is in **File** > **Invite someone
to this server...**, or **Admin** > **Invite someone to this server...**
for the server's Admins and Owners.

### History on the server

- **Keep on the server for**: how long your server keeps your messages
  and voice messages, so that your devices can catch up on what came
  while they were away, and a new device of yours can take on history.
  **Nothing**, **A day of messages, an hour of voice**, **A week of
  messages, a day of voice**, **A month of messages, a day of voice**, or
  **As long as the server allows** (to start with). It offers only the
  choices within what your server keeps, which the tab says, as in "The most
  your server keeps: messages for 30 days, and voice messages for 24
  hours." Your devices keep their own history up to their [History on
  this device](#history-on-this-device) limits, whatever this is set to.
  See [Keep on the server for](settings.md#keep-on-the-server-for).

### Privacy and blocking

**Blocked people and servers...** lists blocks you can remove.

- **Read receipts**: off to start with, on every device you use, with
  contacts only. When both of you have it on, each sees when the other
  read their messages or heard their voice messages: your messages end
  with "read" or "heard". If someone reads a message while you are away,
  the receipt can update your copy when you reconnect. Your server sees
  when you read and in which conversation. `read-receipts` in the terminal clients.
- **Local to this server**: off to start with. Under it is how the
  account stands, as in "This account can reach other servers." A local
  account is known to its server only: other servers are told nothing
  about it, and it reaches no other server. If the server's Admins set
  it, the check box cannot be changed. See [an account that is local to
  your server](other-servers.md#an-account-that-is-local-to-your-server).

### Reports

**Reports you sent...** and **Report drafts...** open the corresponding
lists. The File menu shortcuts open this tab.

### Delete account

**Review deleting my account...** lists the channels to hand over,
leave to other Owners or delete. Finish those steps and review again
before confirming. Declining the final question cancels the review.
**Cancel account deletion** appears only for a pending web deletion.
It stops that request. Completed channel changes remain in effect.

## The Settings dialog

**File > Settings...** (Ctrl+,) opens on Talking. Ctrl+Tab and
Ctrl+Shift+Tab move between tabs. Ctrl+1 through Ctrl+9 jump directly
to Talking, Input, Output, Sounds, Speech, Notifications, History on
this device, Window and Scripting. Diagnostics is last. You can scroll
each page and use Tab to move through its controls.

Hermod builds each page the first time you visit it. You can change
tabs or cancel while it looks for audio devices, sound packs, the
login setting or notification permission. A loading message on the
page changes when the result arrives. A disconnected device stays
available by name. List updates leave focus where you put it.

**Apply** saves your edits and keeps the dialog open. **OK** saves
them and closes it. **Cancel** discards unapplied edits. Changes to
sounds take effect immediately. Input, Output and Sounds apply to
every Hermod app on this device.

The diagnostic log can record the time to first focus, first paint,
page construction and list readiness. These measurements contain
only durations, page numbers and counts.

### Talking

- **Push-to-talk key...**: asks you to press the key you want. Keys that
  screen readers or moving around the app need are refused, with the
  reason: Insert, Caps Lock, Tab, Enter, Space, Escape, the arrow keys,
  Home, End, Page Up, Page Down, letters and digits, F1, F10, lock keys,
  and Shift, Control, Alt or Windows on their own. Escape cancels. The
  backtick (`` ` ``) to start with.
- **Push-to-talk key mode**: **Hold to talk** (to start with), or
  **Press to start talking, press again to stop**. In hold mode, letting
  go while the app is waiting for membership checks or permission to
  speak cancels the request at once. A late grant cannot start the
  microphone.
- **Push-to-talk lock time in milliseconds** sets the time between the
  two key presses, from 0 (off, the default) to 1,000. Arrow keys
  change it by 10 milliseconds and Page Up and Page Down by 100.
  In hold mode, once you have permission to talk, a quick release keeps
  the turn open for the remainder of this interval. Press the same key
  again in the same conversation before the interval ends to lock that
  turn. Press once more to stop. Holding past the interval and letting
  go stops at once unless you set a release delay.
- **Push-to-talk release delay in milliseconds** keeps the microphone
  live after you let go. Off by default. Try 150 if you cut off the last
  word. The same keys and range apply as for lock time. Both settings
  work with the global talk key too. The timers overlap. Pressing again
  during the delay continues the same turn, or locks it if the second
  press is within the lock time. Releasing before the grant cancels at once.

  Start speaking at the talk-permit tone. Hermod uses the microphone's
  capture time to keep what you say from the grant until capture stops,
  even when the final sound reaches the app a little later. On Linux, OpenAL
  estimates that time from how much sound is waiting. Echo uses the
  same microphone path as any other turn.
- **Global push-to-talk key...**: none to start with. A line of text
  above it says which is set. It asks for a key with Control, Alt or
  Windows (Shift may be added), or F13 to F24, Pause or Scroll Lock
  alone. Insert and Caps Lock are refused, and so is a key alone that
  typing needs. If another app already uses the key, it says so. **No
  global key** removes it; **Cancel** keeps what there was. Where the
  desktop sets global keys itself, as under Wayland, **Set in the
  desktop...** asks the desktop for the key. Where it has no way to, bind
  keys to `hermod-cli talk on` and `talk off`: see [talking with your
  desktop's keys](terminal-clients.md#talking-with-your-desktops-keys).
- **Announce who can hear when I talk, as in To Testers, 4 can hear**: on
  to start with.
- **Always say which server someone on another server is on, as in Kim
  from example.net**: off to start with. See [people on other
  servers](other-servers.md#addresses).
- **Reply mode: the push-to-talk key talks to whoever talked last**: off
  to start with; the same as **Talk** > **Reply mode**.
- **Away when idle: show as away after not using this computer for**:
  **Never**, **After 5 minutes**, **After 10 minutes** (to start with),
  **After 15 minutes**, **After 30 minutes**, or **After 60 minutes**.
  Only while your status is Available. **Status** > **Away when
  idle...** opens this page. See [away when idle](settings.md#away-when-idle).

### Input

- **Microphone**: **The system's default** (to start with), or one by
  name.
- **Microphone volume**: 0% to 200%, in steps of 10%; **100%
  (unchanged)** to start with.
- **If this device is too slow for these effects**: **Turn them off
  until I stop talking, and tell me** (to start with), **Keep them on, and
  warn that my voice may lag**, or **Keep them on silently**.
- **Voice activity: talk when I speak, with no key (Ctrl+Shift+H)**: off
  to start with.
- **Voice activity sensitivity**: six choices, from **Lowest: only clear,
  steady speech, for a loud room** to **Very high: quiet speech too, for
  a quiet room**; **Medium** to start with.
- **Stop talking after silence of**: half a second to 3 seconds; 1 second
  to start with.
- **Noise suppression: removes background noise from your microphone**:
  **Off** (to start with), **Low: removes some noise, keeps room sound**,
  **Medium: removes as much noise as it can**, or **High: also silences
  gaps between words**.
- **Echo cancellation: stops your speakers being heard through your
  microphone**: off to start with.
- **Automatic gain: evens out how loud your voice is sent**: off to start
  with.
- **Voice quality I send**: **Auto: standard, lowered automatically on a
  poor connection** (to start with), or **Minimal**, **Ultra low**,
  **Very low**, **Low**, **Medium**, **Standard**, **High** or **UHQ**, each with
  about how much data it uses.
- **Voice packets**: **Automatic: 10 ms, or longer on a poor connection**
  (to start with), **10 ms: least delay**, **20 ms: less data, about 44
  kbit/s less**, or **40 ms: least data, about 67 kbit/s less at standard
  quality. High and UHQ go in 20 ms**.

[Audio on this computer](settings.md#audio-on-this-computer) and [voice
quality](settings.md#voice-quality-and-weak-connections) explain each of
them.

### Output

- **Speakers**: **The system's default** (to start with), or one by name.
- **Volume of everything Hermod plays**: 0% to 100%, in steps of 10%;
  **100% (unchanged)** to start with.
- **Deafen: hear no one (Ctrl+Shift+D)**: off to start with.
- **Hear others while talking (duplex)**: **Full duplex: hear others and
  sounds while you talk** (to start with), or **Half duplex: hear nothing
  while you talk**.
- **Other conversations while you talk**: **Play as usual**, **Play
  quieter** (to start with) or **Silent**.
- **Hear yourself when you talk from another device of your account**:
  off to start with.
- **Speed of missed voice messages**: **Normal speed** (to start with), or
  1.25, 1.5, 1.75 or 2 times as fast.
- **Play missed voice messages, for your account...**: opens the
  [Account dialog's Listening tab](#listening), where that setting
  lives.
- **Download missed voice messages ahead, as Hermod catches up**: on to
  start with, on this computer. Missed voice messages play at once, and
  your server does not learn which ones you play. Off, each is
  downloaded when you play it. `voice-ahead` in the terminal clients.

A device that is not connected is remembered, and used again when it is
back; the system's default plays meanwhile.

### Sounds

The built-in sound style (**Dispatch radio** to start with), the sound
pack (**Built-in sounds** to start with), the sound volume (50% to start
with), and each sound, every one on to start with. Play previews your
choices. Apply or OK saves them, including changes to pack files. See [the Sounds
page](sounds.md#the-sounds-page-in-the-desktop-app).

### Speech

- **Speak announcements through the screen reader (Ctrl+Shift+S)**: on to
  start with when a screen reader is running, and off otherwise.
- **Read messages aloud as they arrive**: on to start with. A
  conversation can have its own, in its [conversation
  settings](#conversation-settings).
- On macOS, the first is **Speak announcements through VoiceOver**, and
  there is **With VoiceOver off, speak with the system voice**, off to
  start with. See [on macOS](#on-macos).

### Notifications

- **Show desktop notifications when Hermod is not in front**: on to
  start with. For messages, reactions to your messages, nudges, contact
  requests and invites; never for conversations with notifications
  muted, or while your status is Busy. See [messages and
  nudges](#messages-and-nudges).
- On macOS, a line under it says whether macOS lets Hermod show them, or
  that macOS asks the first time. Turning the setting on asks macOS, if
  it never asked, and says the answer. See [on macOS](#on-macos).

### History on this device

How much this computer saves of your conversations, on this device only.
Older items go first when a limit is reached. There is no time limit:
what the server keeps does not change what this device keeps.

- **Most messages per conversation**: 10,000 to start with.
- **Most voice messages per conversation**: 1,000 to start with.
- **Most space in all, in megabytes**: 200 to start with.
- **Clear all history...**: deletes the history of every conversation
  from this computer, after asking.
- **Change history on the server for your account...** opens
  **Account > History on the server**.

### Window

On Windows and Linux: closing, minimizing and starting in the
notification area, each off to start with, and **Start Hermod when I log
in to Windows**, or **Start Hermod when I log in** on Linux, off to start
with. See [the notification area](#the-notification-area).

On macOS, where closing the window always keeps Hermod running, each off
to start with:

- **Show Hermod in the menu bar**: the [menu bar item](#on-macos).
- **Start with the window hidden when the login is saved**: Hermod logs
  in by itself and stays in the Dock; click it there to see the window.
- **Start Hermod when I log in**: a launch agent,
  `~/Library/LaunchAgents/Hermod.plist`, which **System Settings** >
  **General** > **Login Items & Extensions** lists. It starts Hermod
  where it is now, so move it to Applications first.

### Scripting

- **Let scripts and other programs control Hermod**: on to start with.
  Programs of yours on this computer can then talk, send messages and
  follow events while you are logged in. See [scripting](scripting.md).

### Diagnostics

- **Diagnostic log**: **Off**, **Normal** (to start with), **Detailed,
  for bug reports**, or **Everything (trace), until Hermod next
  starts**. The log stays on this computer. A detailed log names your
  conversations, so share it only with someone you trust.
- **Open the log folder**.

## Verifying a contact

**Conversations** > **Verify contact...** (Ctrl+Shift+V) shows two rows of
twelve safety words, one row for each of you. You both see the same rows
in the same order. Read them to each other in person or on a call. If
they match, answer **Yes**, and the contact is marked verified. If they do
not, the app says so and the contact stays unverified.

When a verified contact's keys change, the app holds the conversation
until you compare the words again and accept the new keys. [Verifying
contacts](keys-and-devices.md#verifying-contacts) has more.

A member of a channel who is not your contact is verified the same way,
from **Who can hear** (Ctrl+Shift+W): select them in **People who can
hear**, then choose **Verify...**. The same **Verify** dialog opens.
[Verifying channel
members](keys-and-devices.md#verifying-channel-members) has more.

## Announcements from the server

Announcements from the server's Admins and the message of the day are
spoken and written in **Activity**. The message of the day is shown when
you log in only if it changed since this computer last showed it, and
when it changes while you are logged in. **Help** > **Message of the
day** reads it again.

When the server's Owners schedule a restart, the app announces it, as in
"The server restarts in 5 minutes: Updating.", and again ten minutes, one
minute and ten seconds before, and at login while one is scheduled. When
it comes, the app says the connection was lost and reconnects by itself.

## What is saved on this computer

- Your address, the server if you gave one, and this computer's
  settings.
- With **Stay logged in on this computer** on, a device token in the
  system's credential store: Windows Credential Manager, your login
  keychain on macOS, or the Secret Service on Linux. **File** > **Log out** revokes it.
- This device's encryption keys and its history of each conversation,
  encrypted with a key kept in the same credential store. **File** >
  **Log out** deletes them, after asking; closing the window or **Quit**
  keeps them.

[Troubleshooting](troubleshooting.md) says where the logs are and what to
do about common problems.

## Email, rules and pending requests

Enter your Hermod address and choose **Forgot password** on the login page. The app asks separately for your email address. During sign-up, review any server rules, check **I agree to the server's rules** and enter your address if asked. The code field takes focus and accepts paste. Choose **Send again** for a new code.

**File > Account > Sign-in and security** starts with **Email**. **Stop it** cancels a waiting web deletion or password reset. For a password reset you can also choose **Approve it now**. Owners can open **Server settings > Email and rules** from the staff menu.
