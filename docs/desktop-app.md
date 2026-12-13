# The desktop app

`heimdall` is the desktop app for Windows and Linux. It is made with
native controls: every control has a visible label and can be reached
with the keyboard, everything it announces is also written in the window,
and everything it does has a menu item. This guide goes through the
window from top to bottom, then each menu and dialog.

For installing it, see [installing and building](install.md). The
`heimdall-cli` and `heimdall-tui` terminal clients have their own guides:
[the terminal client](terminal-client.md) and [the terminal UI](tui.md).

`heimdall -V` prints the version, and `heimdall --version` prints the
version and the build. Neither opens a window. `heimdall --quit` closes
the copy of the app that is running, as **File > Quit** does, and
starts none. The installer uses it.

## The login window

When you are not logged in, the window shows a form in its middle, under
the heading "Log in to Heimdall". From top to bottom, which is also the
Tab order:

| Control | What it is for |
|---------|----------------|
| Address, like kim@example.org (Alt+A) | Your whole address. The app finds the server from it. |
| Password (Alt+P) | Enter here logs in. |
| Server, only if it cannot be found from your address (Alt+V) | Usually empty. See [logging in](logging-in.md#your-address-and-the-server). |
| Stay logged in on this computer (Alt+R) | Checked by default. The app then logs in by itself next time. |
| Log in (Alt+L) | The default button. |
| Log in with your browser... (Alt+B) | Logs in on the server's web page, with your password or a passkey there. |
| Create a new account... (Alt+W) | Opens the sign-up dialog. |

A line of text under the buttons says what is happening ("Connecting",
why a login was refused), and the status bar at the bottom of the
window says "Not logged in". The same is spoken.

- **Create a new account** asks for the address you want, a password
  twice, an invite code or link if you have one, and a note for the
  server's admins. If something is wrong (the name is taken, the password
  too short, the invite used up), the dialog opens again at the box
  concerned. If the account must wait for an Admin's approval, the app
  says so.
- **Log in with your browser** asks how. One way is the browser on this
  computer, which opens the server's page and comes back by itself. The
  other is a code to approve on another device: the dialog shows a web
  address and a short code that works for 15 minutes.
- **Two-step verification.** If your account has an authenticator app on,
  a dialog asks for its 6-digit code or a backup code after the password.
  Cancel stops the login.
- **Links.** A `heimdall://` link pasted into the Address box is taken out
  of the box at once, never shown, and opened. A login link logs in
  after asking. An invite link opens Create a new account with the
  server and code filled in. A channel link is saved and joined once
  you are logged in. Links opened from a browser or another program arrive the
  same way, and the app always asks before logging in with one. See
  [links opened from a browser or another program](#links-opened-from-a-browser-or-another-program).

[Logging in](logging-in.md) has the details of each.

### Links opened from a browser or another program

When you follow a `heimdall://` link in a browser or another program,
a Windows or Linux desktop starts the app with the link. That copy of
the app does not keep a link that holds a secret. These links hold
one:

- A login link.
- An invitation to the server.
- A contact link.
- A link to an invite-only channel, whether the channel is open to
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
registered for `heimdall://` links with the link as its argument.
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

A portable copy of the app does not register itself for `heimdall://`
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

Once logged in, the window has, from top to bottom:

1. **The menu bar**: File, Talk, Conversations, Channel, Status, Admin
   (for the server's staff only) and Help.
2. **The sections, the list of the section shown, and the history.**
   On the left, "Sections" (Alt+I), a list with a row for each section:
   Contacts, Private channels, Public channels, Local channels, Requests
   and Reports. Beside it is the list of the section shown, labeled with
   the section's name and your push-to-talk key, as in "Private channels
   (hold ` to talk)", and under that list the section's own buttons. On
   the right, "History of the selected conversation", the wider one, and
   under it what to do in that conversation: Talk (in bold), Message,
   Nudge and Conversation settings. Buttons wrap onto another row in a
   narrow window. Each does what the menu item of the same name does.
   See [the sections](#the-sections).
3. **Activity**, a read-only text box that keeps a line for everything
   the app announced, newest at the bottom.
4. **The status bar**, in two parts: on the left who you are logged in as
   and your status; on the right who you are talking to while you talk.

The window's title is "Heimdall -" and your address.

If the connection drops or the server restarts, the window stays as it
is. Heimdall says "Connection lost. Reconnecting." once, with a sound;
the title becomes "Heimdall - your address (not connected,
reconnecting)" and the status bar "Not connected. Reconnecting as" your
address. It keeps trying by itself. When it is back it says
"Reconnected.", the title and status bar go back, and the focus stays
where it was. Meanwhile the push-to-talk key and anything else that
needs the server say "Not connected. Reconnecting.". See
[troubleshooting](troubleshooting.md#connection-lost-reconnecting).

Just after logging in, or reconnecting, your contacts who are online are
counted in one sentence, as in "2 contacts online.", with no sound; Echo
counts while it is on your list. After
that, each contact coming online or going is said, with a sound.

Tab goes through them in that order: the sections, the list of the
section shown and its buttons, the history and its buttons, activity.
Alt+I goes to the sections, Alt+Y to the history and Alt+A to the
activity log. F6 moves from the sections to the list, from the list to
the history, and from the history to the sections again. Shift+F6 goes
the other way.

Everything the app says through your screen reader is also written in
the activity log, so nothing is only spoken or only a sound.

### The sections

The sidebar has a row for each section. A conversation is in one
section only.

| Section | Key | What is in it |
|---------|-----|---------------|
| Contacts | Ctrl+1 | Your contacts, with Echo. |
| Private channels | Ctrl+2 | The invite-only channels you are in, on your server or another. |
| Public channels | Ctrl+3 | The public channels you are in that other servers can reach, written `#General`, on your server or another. |
| Local channels | Ctrl+4 | The public channels you are in that are on your server only, written `&General`. |
| Requests | Ctrl+5 | What waits for your answer: contact requests, invites to channels, and, for a channel's Admins and Owners, the channels where people ask to join. |
| Reports | Ctrl+6 | The reports that wait for the server's staff. |

A row of the sidebar reads the section's name and what waits there:

- `Private channels, 3 unread` counts the messages not read aloud in the
  section's conversations. `, 1 missed` is added for voice messages not
  heard.
- `Requests, 2` counts the answers that wait. Requests to join count
  one each.
- `Reports, 4` counts the reports that wait.
- A section where nothing waits reads its name alone.

The counts change in place. A change of count is not announced by
itself: what arrives is announced as before, by the message, the voice
or the request itself.

Three sections are left out of the sidebar when they are always empty
for your account:

- **Public channels** is left out while your account is local to your
  server and you are in no public channel that other servers can reach.
  An account is not local by default. See
  [an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server).
- **Local channels** is left out while your server's public list has no
  local channel and you are in none. It appears when either changes.
- **Reports** is shown only to the server's staff.

The other three are always shown. A section with no rows says so in its
list, as in "No local channels yet.", and its buttons find or create
one.

Keys:

- Ctrl+1 to Ctrl+6 go to a section and put the focus in its list. For a
  section that is left out, the app says so. For Local channels it says
  "Local channels is not shown: this server lists no local channels,
  and you are in none." For Reports it says "Reports is for the
  server's staff." For Public channels it says "That section is not
  shown."
- Ctrl+Tab goes to the next section and Ctrl+Shift+Tab to the previous
  one, round at the ends. From the sidebar, the focus stays in the
  sidebar. From anywhere else, it goes to the section's list.
- F6 and Shift+F6 move between the sidebar, the list of the section
  shown and the history.
- In the sidebar, the arrow keys move between the sections, and the
  section's page follows.

Each section remembers its own selected row. The selected conversation,
the one you talk and write to, is the selected row of the conversation
section you showed last. It stays the selected conversation while
Requests or Reports is shown.

The buttons under each list:

| Section | Buttons |
|---------|---------|
| Contacts | **Add contact...**, **Share a contact link...**, **Remove contact** |
| Private channels | **New channel...**, **Join channel...**, **Invite someone...**, **Who is online**, **Leave channel** |
| Public channels | **Find public channels...**, **Join channel...**, **New channel...**, **Who is online**, **Leave channel** |
| Local channels | **Find local channels...**, **Join channel...**, **New channel...**, **Who is online**, **Leave channel** |
| Requests | **Answer...**, **Blocked people and servers...** |
| Reports | **Open reports...** |

**New channel...** offers the kind of the section shown first.
**Find public channels...** and **Find local channels...** open your
server's public list.

In **Requests**, Enter, a double-click or **Answer...** answers the
selected row. A contact request can be accepted, declined or blocked. An
invite can be joined or declined, and its sender blocked when they are
not a contact. A row for requests to join opens that channel's requests
to join. It reads the channel as its own row does, then the number, as
in `General, private, made by you, this server only: 2 requests to join`.
Declining and blocking do not tell the other person.

In **Reports**, Enter, a double-click or **Open reports...** opens the
Reports dialog. Its buttons are **Read...**, **Resolve...**, **Pass
on...**, **Act on the account...**, **Delete...** and **Done**. See
[the Admin menu](#admin).

### The conversation list

Each conversation section lists its conversations in the order your
sorting setting gives. Echo, a test contact that plays back
what you say, is in your contacts by default. Remove it like any contact
(Ctrl+D), and
add a contact named echo to bring it back. A row reads like:

- `Testers, public, this server only: channel, 4 can hear, 2 online`
- `Sam Jones (sam@example.org): contact, online, available`

A channel's row starts with its name and its kind, so that two channels
of one name are not taken for each other:

- `Testers, public, this server only` is one of your server's public
  channels, on your server only.
- `Testers on example.org, public` is a public channel that other
  servers can reach, on your server or on another.
- `Testers, private, made by Kim, this server only` is an invite-only
  channel. Anyone can give an invite-only channel any name, the name of
  a public channel too, so the row says who made it: the name of a
  contact, their address, or `made by you`. The app learns who made a
  channel from the channel's staff list when it opens. Until then the
  row says `Testers, private, this server only`.
- `Testers on example.net, private, made by Sam (example.net)` is an
  invite-only channel that other servers can reach.

**Channel > Nickname...** gives the selected channel a name of your own.
It comes first in the row and in what the app says, with the rest after
it, as in `Friends (Testers, private, made by Kim, this server only)`.
A nickname is kept with your account's encrypted settings: your other
devices get it, and no server and no other member learns it. Leave the
box empty to take it away. A channel has no nickname by default.

A channel whose staff you are on says your level, as in `Testers,
public, this server only: channel, you are a moderator, 4 can hear, 2
online`. Rows come
with `, 2 unread` and `, 1 missed` added for messages not read aloud and
voice messages not heard, and `, pinned`, `, notifications muted` or
`, voice muted` when those are on. A channel you disconnected reads
`, disconnected` in place of the counts. "Can hear" counts everyone with a device in the
conversation's encrypted group, online or not; see
[who can hear](settings.md#who-can-hear).

Selecting a conversation shows its history on the right and makes it the
one you talk and write to. Typing a letter moves to the next row starting
with it.

The Applications key, Shift+F10 or a right-click opens the selected
conversation's menu. A right-click acts on the row that is selected, so
select the row first. The menu has these items:

- **Talk**, **Write a message...**, **Play missed voice messages** and
  **Who can hear**.
- **Mute notifications** or **Unmute notifications**, and **Mute
  voice** or **Unmute voice**.
- **Pin to the top** or **Unpin**, and **Conversation settings...**.
- For a contact: **Verify...** and **Report to the server's
  admins...**.
- For a channel: **Report someone to the server's admins...**,
  **Disconnect** or **Connect again**, and **Report this channel to the
  server's admins...**.
- For a channel whose staff you are on: **Reports about General...**,
  with the channel's name.
- **Leave channel...** or **Remove contact...**.

### Talking

- **Hold the push-to-talk key** (the backtick, `` ` ``, left of 1, unless
  you changed it) anywhere in the main window to talk to the selected
  conversation, and let go to stop. Double-tap it (press again within 200
  milliseconds of letting go) to lock talking on; it says "Talk lock on",
  and the next press stops. In **File > Settings > Talking**,
  **Push-to-talk key mode** can instead make it a toggle: press to
  start, press again to stop.
- **The global push-to-talk key**, if you choose one in **File >
  Settings > Talking**, talks to the selected conversation from any app, even with
  Heimdall in the background or in the notification area. None is set by
  default. It works as the push-to-talk key does, double-tap and toggle
  included.
  It needs Control, Alt or both with the key, as in Control+Alt+T, or one
  of F13 to F24, Pause or Scroll Lock alone, since every other app stops
  getting it. Under Wayland, where apps may not watch keys, your desktop
  sets it instead, through its global shortcuts portal (KDE Plasma,
  GNOME 48 and later, Hyprland and others): **File > Settings > Talking >
  Global push-to-talk key... > Set in the desktop...** asks it for the key. Where the desktop has
  no such portal, bind keys to `heimdall-cli talk on` and `talk off`; see
  [talking with your desktop's keys](terminal-client.md#talking-with-your-desktops-keys).
- **Ctrl+R** (**Talk > Reply: talk to whoever talked last**) talks to
  whoever talked to you last; again stops. **Talk > Reply mode: the
  push-to-talk key talks to whoever talked last** makes the
  push-to-talk key, the global push-to-talk key and Ctrl+T talk to
  whoever talked last too, or to the selected conversation until
  someone has. It is off by default.
- **Ctrl+T**, the **Talk** button or **Talk > Talk or stop talking**
  starts talking; the same again stops.
- While you talk, the right part of the status bar says "Talking to" and
  the conversation's name, and a tone plays when you can start talking.
- Starting to talk says who can hear, as in "To Testers, 4 can hear",
  unless you turn off **File > Settings > Talking > Announce who can
  hear when I talk, as in To Testers, 4 can hear**. It is on by default.
- If someone you have not verified has joined an invite-only
  conversation since you last talked there, a message box names them
  before you talk. Press the push-to-talk key again to talk anyway.
- In a channel, the channel's staff can interrupt. When you are on the
  staff, talking while someone else talks cuts them off.
- Talking stops by itself, and says so, when the window loses focus
  (switching to another window, minimizing, a dialog opening). Talking
  with a held push-to-talk key also stops when a menu opens. The
  microphone is never left on behind your back. Talking started with the
  global push-to-talk key is the exception: it is meant for when you are in another app, and goes on
  until you let go, or press it again after a double tap.

### The notification area

Heimdall can keep running in the notification area (the system tray,
beside the clock on Windows; on Linux, the panel's status icons, through
Ayatana AppIndicator), with its window hidden, so it stays logged in and
plays incoming voice. **File > Settings > Window** has three check
boxes for it:

- **Closing the window (Alt+F4) puts Heimdall in the notification
  area**. **File > Quit** (Ctrl+Q) still quits.
- **Minimizing puts Heimdall in the notification area**.
- **Start in the notification area when the login is saved**: Heimdall
  logs in by itself and stays out of the way.

All are off by default. Going there says so.

**Start Heimdall when I log in to Windows**, on the same page, starts
it at login. On Linux it reads **Start Heimdall when I log in**. It is
off by default; with the login saved and starting in the notification
area on too, it is there and logged in without a window. On Windows it
is the usual startup entry, so **Settings > Apps > Startup** in Windows
and Task Manager list it too, and switching it off there is the same. The installer
offers it on a first install. On Linux it is an autostart file,
`~/.config/autostart/Heimdall.desktop`, that GNOME, KDE, Xfce, Cinnamon,
MATE and LXQt run at login; it starts the program where it is now, so
move Heimdall to where it will stay (such as `~/.local/bin`) before
turning it on. A window manager without autostart, such as i3 or sway,
needs `exec heimdall` (or the full path) in its own configuration
instead. To bring the window back,
start Heimdall again (from the Start menu or a shortcut), or use its
icon's menu: Show Heimdall, Talk or stop talking, and Quit. On Windows,
Windows+B moves to the notification area; Enter on Heimdall's icon shows
the window, and the Applications key opens its menu. On Linux the icon
has only the menu.

### The history list

The history list shows what this computer saved of the selected
conversation: messages, and voice messages heard, sent or missed. The oldest
is at the top and the list opens at the newest. Lines read like:

- `Kim, 14:02, voice, 8 seconds, missed`
- `Kim, 14:05: on my way`
- `Sam, 14:06, replying to Kim, "on my way": see you there`

| Key or click | What it does |
|--------------|--------------|
| Enter, or a double-click | On a voice message, plays it. On a message, opens a box to write a reply to it. |
| Escape | Stops playing. |
| Ctrl+O | On a reply, goes to the message it answers. |
| Applications key, Shift+F10, or a right-click | Opens the selected item's menu. |

The item's menu has these items:

- For a voice message: **Play**, **Stop playing**, **Reply in text**,
  and **Mark heard** or **Mark unheard**.
- For a message: **Reply** and **Copy text**.
- For a reply: **Go to the original**.
- **React...**, **Reply by talking** and **Delete from this computer**.
- For someone else's item: **Report Kim...**, with the sender's name.
- For your own item, or any item when you are on the channel's staff:
  **Delete for everyone...**. It is there only for an item the server
  has: see below.
- **Clear this conversation's history...**.

**Report Kim...** opens the Report dialog about whoever sent the item.
The item and up to 10 before it are listed, and you check what is
sent. Nothing is sent until you have read the report and chosen
**Send**. See
[reporting to your server's admins](reporting.md).

React offers common emoji, each with what it means, and Find another
emoji, which finds one by name, as in [messages and nudges](#messages-and-nudges); one you already gave says so, and choosing
it takes it back. Reactions read at the end of the item, such as
"Reactions: 👍 from Sam and You", and a reaction to your own message is
announced as it arrives. They are encrypted like messages: the server does not
learn who reacted to what.

**Delete for everyone...** asks first: "Delete this for everyone? The
server deletes it, and others' devices stop showing it." Deleting for
everyone sends a signed note. Other devices delete their
copy only if the note comes from the item's sender or one of the
channel's staff, never on the server's word alone.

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

When you are on a channel's staff and delete someone else's item, the
app can say "Deleted on the devices of everyone in the channel. The
servers keep their copy until its time runs out: this app saved the
item before an update, and cannot name it to them." This happens only
in a channel that another server hosts.

### Replies

A reply is a message that says which message or voice message it
answers. Which message it answers is encrypted inside the reply, so the
server cannot tell a reply from any other message.

- To reply, select the item in the history list and press Enter (for a
  voice message, choose Reply in text from its menu). The box names who you
  are answering and quotes the start of their message.
- A reply is read aloud, and listed, with a lead-in: `Sam in Testers,
  replying to Kim, "on my way": see you there`. The quote is at most the
  first 60 characters of the original.
- If the original was deleted, the lead-in is "replying to a deleted
  message". If this computer never had it, because you joined later or
  its history limits dropped it, it is "replying to a message this
  computer does not have".
- Ctrl+O on a reply moves the selection to the original when it is in
  the list. Otherwise the app says what it knows of it, in the activity
  log too.

### Messages and nudges

- **Ctrl+M** (**Talk > Write a message...**) writes a message to the selected
  conversation. Messages are at most 2,000 characters on one line.
  Emoji... (Alt+E) beside Send asks for a word, such as heart or thumbs,
  lists the emoji whose names have it, each read with its name, and puts
  the chosen one where the cursor was. Short codes work too, in messages
  and reactions, from any Heimdall app: `:thumbsup:` is sent as 👍.
- While Heimdall's window is not in front, a message, a reaction to
  yours, a nudge, a contact request or an invite also shows as a
  desktop notification: a Windows notification, or one from the Linux
  desktop's notification service. None come for a conversation with
  notifications muted, nor while your status is Busy. **File > Settings >
  Notifications > Show desktop notifications when Heimdall is not in
  front** turns them off. It is on by default.
- An incoming message plays a sound and is read aloud, as in "Kim in
  Testers: on my way", and is written in the activity log and the
  history. The conversation list counts it as unread until you select
  the conversation.
- **Ctrl+Shift+R** (**Talk > Read the newest unread message**) reads the
  newest message that was not read aloud.
- **Ctrl+G** (**Talk > Nudge**) gets the selected contact's attention with a
  sound and "Kim nudged you". In a channel, only its staff can nudge.
- Turning off **File > Settings > Speech > Read messages aloud as they
  arrive** stops reading for all conversations. It is on by default.
  **Conversations > Conversation settings...** sets it for one.

### Missed voice

Voice you missed is stored on the server, encrypted, for as long as the
conversation's settings allow, and counts as missed in the conversation
list.

- **Ctrl+P** (**Talk > Play missed voice messages**) plays the selected
  conversation's missed voice messages one after another. Live talk comes first: playing pauses
  for it.
- **Ctrl+Shift+P** (**Talk > Play again**) replays the last one played,
  and **Ctrl+Shift+X** (**Talk > Stop playing**) stops playing.
- With **File > Settings > Output > Play missed voice messages from
  contacts when you come back** on, the voice messages from contacts
  that you missed play by themselves when Heimdall connects, oldest
  first. It is off by default. Talking or **Ctrl+Shift+X** ends that,
  and the rest stay missed. Voice messages in channels never play by
  themselves. See [playing what you missed when you come back](settings.md#playing-what-you-missed-when-you-come-back).

## The menus

Every shortcut works from anywhere in the main window. F1 (**Help >
Keys**) lists them.

### File

| Item | Shortcut | What it does |
|------|----------|--------------|
| Account... | | Your display name, status, invites, security, keys and devices. See [the Account dialog](#the-account-dialog). |
| Settings... | Ctrl+, | What this computer does. See [the Settings dialog](#the-settings-dialog). |
| Speak announcements | Ctrl+Shift+S | A check box: whether announcements are spoken: through your screen reader on Windows, through Speech Dispatcher on Linux. On by default when a screen reader is running. |
| Paste a link | Ctrl+Shift+K | Opens the Heimdall link on the clipboard: a channel link joins the channel, a contact link sends its owner a contact request after asking, a login link logs in after asking, an invite link opens Create a new account. |
| Log in on a phone... | | Shows a QR code that Heimdall on your phone scans to log in as you, and the link itself to copy. It works once, for ten minutes; anyone who has it can log in as you. Then link the phone with Link a device. |
| Link a device... | Ctrl+Shift+L | Gives a new device your account's keys, with the code it shows. See [keys and devices](keys-and-devices.md). |
| Reports you sent... | | Lists the reports your server holds from you, newest first, each with whom it is about, when, and whether it was received, looked at or taken back. **Withdraw...** takes back one that the server's staff have not resolved, after asking: what it held is deleted from the server. |
| Report drafts... | | Lists the reports that were not sent, which this computer keeps, oldest first. **Review and send...** shows one exactly as it goes, and **Send** sends it. **Delete...** deletes one from this computer, after asking. See [report drafts](reporting.md#report-drafts). |
| Log out | Ctrl+L | Logs out. If this computer stays logged in, it asks first: logging out then also deletes this computer's encryption keys and history for the account, so using the account here again needs another of your devices or your recovery key. |
| Quit | Ctrl+Q | Closes Heimdall. Closing the window does the same; both keep a saved login. |

### Talk

| Item | Shortcut | What it does |
|------|----------|--------------|
| Talk or stop talking | Ctrl+T | Talks to the selected conversation, or in reply mode to whoever talked last. While you scan, or talk back to the last channel heard, it talks to the channel just heard for the hold time. |
| Reply: talk to whoever talked last | Ctrl+R | Talks to the conversation you last heard; again stops. |
| Reply mode: the push-to-talk key talks to whoever talked last | | A check box: the push-to-talk keys talk to whoever talked last. Off by default. |
| Select Echo test | Ctrl+E | Selects Echo, which plays back what you say. |
| Solo: hear only the selected contact | Ctrl+Shift+O | A check box. While on, only that contact is heard and only their messages are read aloud; the rest count as missed. Solo is for contacts. With a channel selected the app says "Solo is for contacts. Select a contact first. To stop hearing a channel, disconnect it or mute its voice." |
| Deafen | Ctrl+Shift+D | A check box. While on, you hear no one, nor the sounds of others starting and stopping; who is talking is still announced, as in "Kim talking in General, not heard: you are deafened". The status bar says "Deafened". It stays on when Heimdall starts again, and holds for every Heimdall app on this computer. |
| Voice activity | Ctrl+Shift+H | A check box. While on, talking starts when the app hears your voice and stops when you go quiet, with no key: see [voice activity](settings.md#voice-activity). If you start talking with the push-to-talk key, voice activity does not stop you. |
| Write a message... | Ctrl+M | |
| Nudge | Ctrl+G | |
| Play missed voice messages | Ctrl+P | |
| Play again | Ctrl+Shift+P | Replays the last voice message played. |
| Stop playing | Ctrl+Shift+X | |
| Read the newest unread message | Ctrl+Shift+R | |
| Listening | | A submenu: how you listen to your channels. See the next table and [listening to channels](settings.md#listening-to-channels-all-one-at-a-time-or-scan). |

The **Listening** submenu:

| Item | What it does |
|------|--------------|
| All channels | A radio item, selected by default: every connected channel is heard. |
| One channel at a time | A radio item: only the selected channel is heard live. The other channels stay connected, their messages arrive, and their voice is kept as missed voice messages where the channel keeps voice messages. |
| Scan | A radio item: the channels of the scan list are heard, one voice at a time. |
| Scan list... | A dialog with four controls. **Channels heard while you scan** is a list of check boxes. No channel is checked by default. **Priority channel: its voice cuts in on another channel's** is None by default. **Hold time in seconds: how long the push-to-talk key stays on a channel after a voice ends there** takes 0 to 30, and is 4 by default. **When the push-to-talk key moves to another channel** is Say the channel's name (the default), Play a sound, or Do nothing. **Save** keeps them for your account. |
| Talk back to the last channel heard | A check box, off by default. While you listen to all channels, the push-to-talk key talks to the channel a voice came from for the hold time, then to the selected conversation again. |
| Connect all channels | Connects every channel you disconnected. |
| Disconnect all channels... | Asks, then disconnects every channel. You stay a member of each. |

### Conversations

| Item | Shortcut | What it does |
|------|----------|--------------|
| New channel... | Ctrl+N | One dialog. **Kind of channel** comes first, with three choices. **Private**: only people with an invite can join, and the server does not know its name. **Public**: anyone finds it by its name and joins, people on other servers too. **Local**: anyone on your server finds it by its name and joins, and it stays on your server. Only the server's staff create public and local channels, unless its Owners let everyone. Each choice says the most members such a channel takes as a server starts: 100 for an invite-only channel and 1,000 for the others. Once the server has said, each choice ends with how many channels of that kind you have created on this server and how many you can have, as in "Private channels: 2 of 25 used." Public and local channels are counted together. Where you cannot create a kind, its choice reads "Public channels: you cannot create them on this server." The kind of the section shown is selected first; from Contacts, Requests or Reports it is Local, or Private where only the staff create the others. **Name** comes next. Then comes **A private channel takes people from**, which is **This server only** by default, or **Other servers too**. It applies to an invite-only channel only: see [channels on your server only](other-servers.md#channels-on-your-server-only). **Talk time limit** is The server's limit by default, or 15 seconds, 30 seconds, 1 minute, 2 minutes or 5 minutes. **History kept on the server for offline members** is The server's default by default. The other choices are Keep no history; A day of messages, an hour of voice; A week of messages, a day of voice; A month of messages, a day of voice; and As long as the server allows. **Welcome message for people who join, if any** is empty by default. **Invite these contacts** is a list of check boxes, none checked by default. It is there only if you have contacts. Everything but the kind and the name can be left as it is and changed later in **Channel > Channel settings...**. Its rules are set, and then the invites sent, as soon as the channel is created. |
| Join channel... | Ctrl+Shift+A | Joins an existing channel by its name, or by a link to it. Before it joins from a link, the app asks, and says what the channel is and who made it, as in "Join test? A private channel made by kim@example.org. It is not one of example.org's own channels." or "Join test? One of example.org's public channels." A channel on another server is typed by its address, as in `#Lobby@example.org`; see [people on other servers](other-servers.md#channels-on-other-servers). On your own server, `Lobby` finds a channel of either kind, `&Lobby` only one that is on your server only, and `#Lobby` only one that is open to other servers. |
| Public channels... | | Opens the list of channels on your server's public list: its public channels, and the invite-only channels their Owners put there. **Join** joins a public channel, **Ask to join** asks the Admins and Owners of an invite-only one to let you in, and **Another server...** shows another server's list. See [the public list and asking to join](#the-public-list-and-asking-to-join). |
| Add contact... | Ctrl+K | Adds a person by name or address, as in `kim` or `kim@example.org`. You can talk once they accept. Someone on another server needs their whole address; see [people on other servers](other-servers.md). |
| Share a contact link... | | Makes a link that lets whoever holds it send you a contact request, whatever you chose under **File > Account > Invites > Take contact requests and channel invites from**. A dialog with three controls opens. **The link lasts** is 1 hour, 1 day, 7 days, which is the default, or Does not end. **The link lets this many send you a contact request** is 1 person, which is the default, 5 people, 25 people or Any number of people. **Label, shown in the list of contact links (optional; the server can read it)** takes a note of at most 64 characters on one line, and is empty by default. **Copy link** copies the link and says what it allows. **Cancel** makes no link. The link is shown once. See [contact links](other-servers.md#contact-links). |
| Contact links... | | Lists your open contact links with their labels, when they end and how often they were used. **Revoke** ends the selected link and **Revoke all** ends every one, after asking. The contacts you have stay. |
| Invites and requests... | Ctrl+Shift+J | Lists contact requests and the channel invites waiting for you, in a dialog. The Requests section holds the same, and the requests to join your channels. Accept, decline or block a contact request; join or decline an invite, or block its sender when they are not a contact. Block asks whether to block the person or everyone on their server. Declining and blocking do not tell them. |
| Blocked people and servers... | | Lists the people and servers whose contact requests and channel invites do not reach you. What people on a blocked server say or write is also not played, shown or kept. Block someone adds one; choosing an entry unblocks it, after asking. See [blocking](other-servers.md#blocking). |
| Leave or remove... | Ctrl+D | Leaves the selected channel, or removes the selected contact, after asking. Leaving a channel tells its server that you are no longer a member, so your place is free for someone else. Removing a contact closes the conversation for both of you. Removing Echo, the test contact, takes it off every device until a contact named echo is added again. |
| Verify contact... | Ctrl+Shift+V | Shows the safety words to compare with the selected contact. See [verifying](#verifying-a-contact). |
| Server history... | | For the selected contact: how long the server keeps messages and voice for whoever was offline. The choices are Keep no history; A day of messages, an hour of voice; A week of messages, a day of voice; A month of messages, a day of voice; and As long as the server allows. The dialog opens with A week of messages, a day of voice selected. The shorter of your two choices counts. |
| Clear history... | | Deletes the selected conversation's history from this computer, after asking. |
| Who is online | Ctrl+W | Says who is in the selected channel now. |
| Who can hear | Ctrl+Shift+W | Lists everyone who can hear the selected conversation, from its encryption: display name, address, devices and whether you verified them. |
| Mute notifications | Ctrl+Shift+U | A check box: the selected conversation's messages and nudges make no sound and are not spoken. They are still saved in the history. |
| Mute voice | | A check box: nobody in the selected conversation is heard, and their talking is not announced. Muting a contact's voice mutes it everywhere, channels included; muting a channel's voice mutes everyone in it. |
| Pin to the top | Ctrl+Shift+T | A check box: the selected conversation stays at the top of its list. This computer's own pin changes if it has one, otherwise the account's. See [pinning and sorting](settings.md#pinning-and-sorting). |
| Conversation settings... | | A dialog for the selected conversation. **Pinned to the top of the list, on every device of your account** is a check box, off by default. **Pinned on this computer** is **Same as your account** (the default), **Pinned here** or **Not pinned here**. **Mute notifications** and **Mute voice** are check boxes, off by default. The volume is a slider from 0 to 200 percent, and is 100 by default. **Volume applies to** is **All your devices** (the default) or **This device only**. That choice is there only while **File > Settings > Output > Sync conversation volumes across your devices** is on, as it is by default. **Read its messages aloud** is **Use app setting** (the default), **Always read aloud** or **Never read aloud**. A contact's volume is their voice everywhere, channels included. In a channel, its volume and the talker's multiply. See [mute notifications, mute voice, volume and read aloud](settings.md#mute-notifications-mute-voice-volume-and-read-aloud) for each label in full. |
| Clear activity log | | Empties the activity log. |
| Sections | | A submenu: the sections of the sidebar and the keys that move between the parts of the window. See the next table and [the sections](#the-sections). |

The **Sections** submenu:

| Item | Shortcut | What it does |
|------|----------|--------------|
| Contacts | Ctrl+1 | Goes to the Contacts section and its list. |
| Private channels | Ctrl+2 | Goes to the Private channels section. |
| Public channels | Ctrl+3 | Goes to the Public channels section. While it is left out, the app says "That section is not shown." |
| Local channels | Ctrl+4 | Goes to the Local channels section. While it is left out, the app says "Local channels is not shown: this server lists no local channels, and you are in none." |
| Requests | Ctrl+5 | Goes to the Requests section. |
| Reports | Ctrl+6 | Goes to the Reports section. For everyone but the server's staff, the app says "Reports is for the server's staff." |
| Next section | Ctrl+Tab | Goes to the next section in the sidebar; from the last, to the first. |
| Previous section | Ctrl+Shift+Tab | Goes to the previous section; from the first, to the last. |
| Next part of the window | F6 | Moves from the sections to the list of the section shown, then to the history, then to the sections again. |
| Previous part of the window | Shift+F6 | Moves the other way. |

Pins, Mute notifications, Mute voice, volume and read aloud go to every device of your
account; the pin and volume for this device only stay on this device.

### Channel

These act on the selected channel.

| Item | Shortcut | What it does |
|------|----------|--------------|
| Channel info | Ctrl+I | Says its staff (Owners, Admins and Moderators), rules, welcome message and bans, and the most history the server lets channels keep. |
| Connect or disconnect | | Disconnects the selected channel on every device of your account, or connects it again. While it is disconnected you stay a member, nothing comes from it, and you do not count among those who can hear. See [connecting and disconnecting channels](settings.md#connecting-and-disconnecting-channels). |
| Nickname... | | Asks for your own name for the channel, which is then said and shown before its real one. Only your own devices know it. See [the conversation list](#the-conversation-list). |
| Invite someone... | Ctrl+Shift+I | Invites a contact, or `name@server`. They choose whether to join. The invitation says what the channel is and who made it, as in "Kim invites you to test. A private channel made by kim@example.org. It is not one of example.org's own channels." |
| Copy invite link... | | Copies a link to the channel, to share. Pasting it in Join channel joins it. For an invite-only channel it first asks how long the link lasts and how many people it lets in: see [invite links to an invite-only channel](#invite-links-to-an-invite-only-channel). |
| Invite links... | | For an invite-only channel: lists its open invite links, to revoke them. |
| Requests to join... | | For the Admins and Owners of an invite-only channel that is on the public list: lists who asked to join. **Let in** sends the selected person an invitation, and **Decline** declines after asking. |
| Report someone... | | For a contact, opens the Report dialog about them. For a channel, asks who, then opens it. You choose what happened and what is sent, and read the report before it goes. See [reporting](reporting.md). |
| Report this channel... | | Opens the Report dialog about the selected channel. Its welcome message goes with the report if this computer has it. |
| Channel settings... | | Only for the channel's staff: see below. |
| Reports about this channel... | | Only for the channel's staff: the reports members sent to the channel's admins, which this computer keeps. Read shows one in full, and Delete deletes it from this computer. See [reports to a channel's admins](reporting.md#reports-to-a-channels-admins). |

A channel's staff are its Owners, Admins and Moderators. Each level may
do what the levels below it may. Nobody kicks or bans someone at their
own level or above, only someone below them: an Admin cannot kick or
ban another Admin or an Owner, and an Owner cannot kick or ban another
Owner. The app says, for example, "Kim is an owner of General, like
you. You can act only on those below you." An Owner who wants another
Owner out first changes that person's level in the staff list.
Channel settings shows what your level allows and nothing else. It has
a line saying what you may do. It has a read-only summary of the
channel: staff, rules, bans, welcome message, how long its history is
kept and the most the server allows. It has the staff list with each
one's level, and these buttons:

| Button | Who | What it does |
|--------|-----|--------------|
| Kick someone... | Moderators | Removes someone from the channel. From a public channel they can rejoin at once. From an invite-only channel they need a new invite link to come back, and the invite links they made stop working. This holds for a member who is not connected too: the app then says "Sam is not in Den right now. If they were a member, they now need a new invite link to come back." |
| Kick and change key... | Admins | Only in an invite-only channel: removes someone and changes the channel's key at once, after asking. Use it after you decide to kick someone if you do not trust the server that hosts the channel. See [kick and change key](#kick-and-change-key). |
| Ban someone... | Admins | Removes someone and stops them rejoining. In an invite-only channel this also changes the channel's key, so old invite links stop working. Type an at sign and a domain, as in `@example.net`, to ban everyone on that server. |
| Unban someone... | Admins | Lets someone rejoin. Type `@example.net` to lift the ban of a server. |
| Make someone a listener... | Admins | Makes a member a listener: they hear and read, and cannot talk, write or react. See [listeners](#listeners). |
| Make a listener a full member... | Admins | Makes a listener a full member again. |
| Make a guest a member... | Admins | For an invite-only channel: makes a guest a member whose time does not end. See [guest passes](#guest-passes). |
| Allow a server... | Admins | Takes people from a server, by its domain, such as `example.net`. The first server starts the channel's list of servers: from then on, only people on the servers on the list can be in the channel, and people on other servers are removed. A channel has no list to start with. See [which servers a channel takes people from](other-servers.md#which-servers-a-channel-takes-people-from). |
| Take a server off the list... | Admins | Takes a server off the channel's list of servers. People on it are removed and cannot rejoin. |
| Allow any server... | Admins | Deletes the channel's list of servers, after asking. People on any server can then join. |
| Talk time limit... | Admins | How long one person may talk at a time, in seconds; 0 uses the server's limit. It is 0 by default. |
| Server history... | Admins | How long the server keeps the channel's messages and voice: Keep no history; A day of messages, an hour of voice; A week of messages, a day of voice; A month of messages, a day of voice; or As long as the server allows. A channel follows the server's limits by default. |
| Voice quality... | Admins | The lowest and highest voice quality members may send in this channel, or no limit. Their apps follow it. Where the server's Owners set a highest voice quality below high, only the qualities up to it are offered, and the first choice reads **Any quality the server allows: each member's own choice**. A channel has no limit by default. |
| Welcome message... | Admins | What people joining are told. It is encrypted, for members only. A channel has no welcome message by default. |
| Reports to the admins... | Admins | Whether a member who reports someone in the channel can send the same words to the channel's admins too. Members can, to start with. |
| Who can invite... | Admins | Only in an invite-only channel: whether any member can invite people, or only the channel's staff. Any member can, to start with. |
| Requests to join... | Admins | Only in an invite-only channel: whether people who see the channel on the public list can ask to join it. They can, to start with. It matters only while the channel is on the list. |
| Add to staff... | Admins | Asks who, then their level. Admins add Moderators; Owners add anyone. |
| Change level... | Admins | For the person selected in the staff list: Admins change Moderators only. |
| Remove from staff... | Admins | Takes the selected person off the staff, after asking; they stay a member. |
| Make invite-only... or Make public... | Owners | Changes who can join. The channel's key changes either way. |
| Open to other servers... | Owners | Only in a channel that is on your server only. Asks first: "Opening General to other servers moves it to #General@example.org. Old links stop working." The channel moves to a new room with a new key, and cannot be put back on one server only. See [channels on your server only](other-servers.md#channels-on-your-server-only). |
| Put on the public list... | Owners | Only in an invite-only channel that is not on the public list: puts it on your server's public list, with an optional description. See [the public list and asking to join](#the-public-list-and-asking-to-join). |
| Public list description... | Owners | Only in a channel that is on the public list: changes its description there. |
| Take off the public list... | Owners | Only in a channel that is on the public list: takes it off, after asking. |
| Delete channel... | Owners | Deletes it for everyone, after asking: its history and settings are deleted on the server, and this cannot be undone. |

Moderators also delete anyone's message for everyone from the history
list, if the server has the message: see [the history
list](#the-history-list). The staff list follows changes as they come. Staff act under their
own account's keys. There is no channel password, someone removed from
the staff loses all staff rights at once, and a channel always keeps an
Owner.

#### Kick and change key

**Kick and change key...** is in the channel settings of an invite-only
channel, for its Admins and Owners. Moderators have **Kick someone...**
only.

A kick removes someone, and the channel's server then refuses the
invite link that person joined with. The members' apps cannot see that
a link was used before. So after a kick alone, the channel's server is
what keeps that person out. A server whose operator works with that
person could let them in again.

**Kick and change key...** does not rely on the server. It kicks the
person, and then changes the channel's key. The new key is encrypted
for the members who are left, so the kicked person's app never gets
it. The invite link they joined with belongs to the old key, and the
members' apps take nobody in with it. The person comes back only if a
member sends them a new invite link.

Use it when you kick someone and do not trust the server that hosts
the channel. On a server you trust, **Kick someone...** does the same
with no change of key.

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

A ban also changes the key of an invite-only channel, and keeps the
person out until an Admin or Owner lifts it.

#### Invite links to an invite-only channel

An invite-only channel takes a new member only with an invite link or
an invitation. Each holds two secrets: the channel's key, and a join
ticket. The key lets an app read and hear the channel. The ticket is
what lets a new account in: your app shows the channel's server, and
the members' apps, that it holds the ticket. Both
are in the part of the link after the number sign, which no app sends
to a server when the link is opened.

**Channel > Copy invite link...** opens a dialog with six
controls:

| Control | Choices | Default |
|---------|---------|---------|
| **The link lasts** | 1 hour, 1 day, 7 days, Does not end | 7 days |
| **The link lets in** | 1 person, 5 people, 25 people, Any number of people | 25 people |
| **Whoever joins is** | A member, A guest for 1 hour, A guest for 1 day, A guest for 1 week, A guest for a number of days. See [guest passes](#guest-passes). | A member |
| **Number of days as a guest, 1 to 30, for the last choice above** | A number from 1 to 30. It counts only with **A guest for a number of days**. | 30 |
| **Whoever joins only listens: they hear and read, and cannot talk, write or react** | A check box. See [listeners](#listeners). | Not checked |
| **Label, shown in the list of invite links (optional; the server can read it)** | A note of at most 64 characters on one line. | Empty |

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
  its admins for a new invite link, and join with it."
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
has been used up. Ask one of the admins of Den for a new one." Anyone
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
- "a listener made the link, and it is not listen-only"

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

- "This invite link has expired. Ask one of the admins of Den for a new
  one."
- "This invite link has been used up. Ask one of the admins of Den for
  a new one."
- "This invite link no longer works. Ask one of the admins of Den for a
  new one.": the link is revoked, or the channel has a new key.
- "This invite link is from before invite links had tickets, and lets
  nobody in. Ask one of the admins of Den for a new one.": the link
  comes from an older version of the app.
- "This invite link did not check out: it does not say what the
  channel's server has for it, or this device's clock is more than 5
  minutes off. Ask one of the admins of Den for a new one.": the link is
  a [guest pass](#guest-passes) and the channel's server could not
  match it with what your app signed for it. Set your computer's clock
  first, then open the link again. You need a new link if the link is
  not as its maker sent it, or comes from an older version of the app.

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

A guest pass is an invite link to an invite-only channel that makes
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
  your channels, with its history. To join again, ask one of its admins
  for a new invite link." The others hear "Sam left Den."
- A guest who left still holds the channel's key. The channel gets a
  new key, as after a ban, which the guest's devices do not get. The
  server asks for this at most once an hour for one channel, so guests
  whose passes end within the same hour are covered by one change. An
  Admin's or Owner's app makes the change when it is connected, and
  says "A guest pass for Den ended. The channel's key changes, so the
  guests who left cannot rejoin with the old key." The other members
  hear what they hear at any change of key. Every open invite link to
  the channel stops working then. Until an Admin's or Owner's app is
  connected, the key stays: the guests are out of the channel and
  cannot open it.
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
afterwards. If your computer's clock is more than 5
minutes off, a guest pass does not let you in, and the app says "This
invite link did not check out: it does not say what the channel's
server has for it, or this device's clock is more than 5 minutes off.
Ask one of the admins of Den for a new one." A guest pass link made by
an older version of the app says nothing of the pass, and is refused
the same way. A public channel has no guest passes: anyone can join
it.

#### Listeners

A listener is a member who hears and reads in a channel, and cannot
talk, write, react or nudge there. A listener counts among those who
can hear. A channel has no listeners unless its staff make some.

There are two ways to become one:

- An Admin or Owner makes a member a listener: **Channel > Channel
  settings... > Make someone a listener...**. The app says "Sam is now a
  listener in Den: they hear and read there, and cannot talk, write or
  react." This works in public and invite-only channels.
- Someone joins an invite-only channel with a listen-only link, which
  is one made with **Whoever joins only listens: they hear and read,
  and cannot talk, write or react** checked.

As a listener, you hear "You are a listener in Den: you hear and read
there, and cannot talk, write or react." when it starts. You hear it
again whenever you press the push-to-talk key there, send a message,
react or nudge. The channel's line in the list has "you are a
listener".
[Who can hear](settings.md#who-can-hear) says who listens, as in "Sam
Jones (sam@example.org), listener, 1 device, not verified", and
**Channel settings...** lists them: "Listeners: Sam."

**Channel > Channel settings... > Make a listener a full member...**
undoes it. The app says "Sam is a
full member of Den again: they can talk, write and react there." Sam's
app says "You are a full member of Den again: you can talk, write and
react there." A channel can have 1,000 listeners. Nobody on a channel's
staff is a listener: take someone off the staff first.

Who listens is part of the channel's rules, which its Admins and Owners
sign. The channel's server refuses a listener the floor and their
messages. Every member's app takes nothing new from a listener in the
rules: no voice, no message and no reaction, live or kept by a server.
What your device already has from that person stays. What it does not
have yet is not taken while they are a listener, even if they sent it
before. It is taken again once they are a full member.

When you open a listen-only link, the app says "This link is
listen-only: you hear and read in Den, and do not talk, write or react
there." For someone who joined with a listen-only link, every member's
app holds that person to listening by what their own app signed when
it joined, and the server refuses them the floor and their messages.
That lasts until an Admin or Owner makes them a full member. What they
signed names the channel's key at the time. When the channel changes
its key, the app of the Admin or Owner who changes it puts everyone
who joined with a listen-only link on the channel's list of listeners,
in its signed rules. The members' apps then hold them to listening in
the same way as before, whatever the channel's server does.

An Admin's, Owner's or Moderator's app signs each invite link it makes,
over all of it: how long it lasts, how many people it lets in, whether
it is a guest pass and for how long, whether it is listen-only, and its
label. The channel's server takes a link from the channel's staff only
as it was signed.

#### The public list and asking to join

Every server has a public list of channels. Each of its public channels
is on the list by its name. An invite-only channel is on the list only
when one of its Owners puts it there.

**Conversations > Public channels...** opens the list of your own
server. The dialog has a list, **Channels on your server's public
list**, and four buttons: **Join**, **Ask to join**, **Another
server...** and **Close**. Each channel is one line:

- "Lobby: public" is a public channel. **Join** joins it.
- "General: invite only. For the choir" is an invite-only channel with
  the description its Owner wrote. **Ask to join** asks its Admins and
  Owners.
- "Den: invite only, takes no requests to join" is an invite-only
  channel whose Admins or Owners turned requests off. You need an
  invitation or an invite link from a member.

**Another server...** asks for a domain, such as `example.net`, and
opens that server's list. This needs both servers to talk to each
other; see [people on other servers](other-servers.md#the-public-list-of-another-server).
A list shows at most 500 channels. When a server has more, the dialog
says "The server has more channels than fit in one list. Join a channel
by its name to find it."

**Ask to join** first asks: "Ask to join General? Its admins see your
address and that you asked. If one of them lets you in, you get an
invitation." After **Yes** the app says "Asked to join General. Its
admins see your address and that you asked. If one of them lets you in,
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
  have asked to join General already. Its admins have not answered."
- After an answer, you can ask again 24 hours later. Before that, and
  when you ask too often, the app says "You cannot ask to join General
  right now. Try again later." The server limits requests to join as it
  limits contact requests.

Typing the name of a listed invite-only channel in **Join channel...**
does not join it. The app says "General is an invite-only channel. Ask
to join it, and its admins can let you in."

##### Putting an invite-only channel on the list

Only an Owner of the channel can, and only on the channel's own server.
The server allows it for the accounts that may create public channels
there: only the server's staff, on a server as it starts. Otherwise the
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
  knew an invite-only channel only by a number. The people who run the
  server can read both.
- Everyone with an account on the server sees the name and the
  description in the list. So does everyone on a server that talks to
  yours.
- The name is taken on that server: nobody can create a public channel
  with it or list another channel by it. The app says "A channel with
  that name is on this server's public list already."

The channel stays invite-only. Its key, its messages and its voice stay
encrypted for its members, and the server still cannot read or hear
them. Nobody joins without an invitation or an invite link, and the
limit on members of an invite-only channel still applies.

**Channel > Channel settings... > Public list description...** changes
the description. **Channel > Channel settings... > Take off the public
list...** asks "Take General off the public list? Requests to
join it that wait are dropped." and then says "General is off
example.org's public list. Requests to join it that waited are
dropped." A channel also leaves the list when it is made public or
deleted. It stays on the list when its key changes. The people who run
the server can take a channel off the list.

##### Answering requests to join

Requests go to the channel's Admins and Owners. When someone asks, the
app plays the invitation sound and says "Kim asks to join General." The
channel's line in the conversation list then ends its level with the
number waiting, as in "General, private, made by you, this server only:
channel, you are an admin, 1 request to join".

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
until an admin answers them." The channel stays on the list, marked as
taking no requests. **People can ask to join General** allows them
again.

#### When a channel's key changes

A channel's key changes when an Owner makes it invite-only or public,
and when an Admin or Owner bans someone from an invite-only channel or
uses **Kick and change key...** there.
The app
says "Lobby is invite-only now: the channel has a new key, and others
need an invite.", "Lobby is public now: anyone on the server can find
and join it by name." or "Lobby changed its key, so anyone shut out
cannot rejoin with the old one."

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

There is no setting for this.

### Status

| Item | Shortcut | What your contacts see |
|------|----------|------------------------|
| Available | Ctrl+Shift+1 | |
| Away | Ctrl+Shift+2 | |
| Busy, do not disturb | Ctrl+Shift+3 | |
| Invisible | Ctrl+Shift+4 | Offline, with no status message. |
| Away when idle... | | Away, while your status is available and nobody has used this computer for the time you choose: 5, 10 (the default), 15, 30 or 60 minutes, or never. |
| Status message... | Ctrl+Shift+M | A short message, up to 100 characters; empty for none. |

The one in force is checked, and the status bar shows it. Invisible does
not hide everything: the server still knows you are connected, and the
members of your conversations still see that you are in them. See
[being invisible](settings.md#being-invisible).

Each of your devices says for itself how available it is, and your
contacts see the most available: busy on any device, then available on
any, and away only if every device is. So an idle computer does not hide
that you are using your phone. Away when idle never changes Busy or
Invisible, and your status as you set it stays as it is.

### Admin

Only the server's staff have this menu: its Moderators, Admins and
Owners. Each role sees what it may do, and what the roles below it may.

| Item | Who | What it does |
|------|-----|--------------|
| Reports... | Moderators | What people showed the server's admins, oldest first, each with who reported whom, where, when, what happened, and how many items it holds. What a report holds is what its reporter copied, not proof of what was said. A report that concerns another server says whether it may be passed on, where it went or where it came from. The buttons are these. **Read...** shows the whole report. **Resolve...** asks what was made of it: "Acted on it", "Looked at it, and did nothing" or "It was false: this counts against its reporter". The reporter is told that it was looked at, never which. **Pass on...** sends it to the admins of the other server it concerns, if the reporter allowed that, after asking. **Act on the account...**, for a report about a person, lists what you can do to that account: **Warn...**, **Keep out of public channels...** and **Let back into public channels**. Admins and Owners also get **Suspend...** and **End the suspension**. For a report about a channel the app says "Report 4 is about a channel, not a person." **Delete...** deletes the report and what it holds, after asking. **Done** closes the dialog. New reports are announced as they arrive. See [reporting](reporting.md#for-server-staff). |
| Channels... | Moderators | The server's channels: each one's name (invite-only ones have none the server knows), Owners, members (with the channel's own limit, as in "12 members of at most 40", where the server's admins gave it one), who is in it now, who is blocked from it and whether it is suspended. **Delete channel...** deletes one for everyone, after asking, with its history and settings. **Suspend channel...** closes one for everyone until **Lift suspension**, puts out those in it and deletes nothing (see [suspending a channel](reporting.md#suspending-a-channel)). **Block someone...** removes an account from it and stops it rejoining: type the account's name, or its full address for an account on another server, such as kim@example.net. **Unblock someone...** undoes that. |
| Sign-up requests... | Admins | Approve or reject sign-up requests. |
| Bot requests... | Admins | Lists accounts asking for the bot label, with what each says it does and who runs it; approve or reject one. |
| Accounts... | Admins | The accounts, each with its role and whether it is a bot, disabled, suspended, kept out of public channels or local to this server. Choose one, then what to do with it. The list offers **Warn...**, **Suspend...** or **End the suspension**, and **Keep out of public channels...** or **Let back into public channels**. It also offers **Disable...** or **Enable...**, **Make local to this server...** or **Let reach other servers again**, and **Remove the bot label...** for a bot. An Owner's account, and your own, are not acted on from here. See [acting on an account](reporting.md#acting-on-an-account). |
| Invite someone to this server... | Admins | Creates an invite link that lets someone sign up, even when sign-ups are closed. The link and the code are shown once, each in a read-only box with a Copy button; unused invites are listed below; select one to revoke it. |
| Blocked channel names... | Admins | Public channel names nobody may use: Add blocks one, Remove allows it again. A channel that has one already stays until it is deleted. |
| Send an announcement... | Admins | A message to everyone on the server. |
| Message of the day... | Admins | A message everyone sees when they next log in, and again only when it changes. |
| Server settings... | Owners | One dialog. It sets the server's name, shown when people log in and in the title bar. It sets who can sign up: closed, by approval or open. Invites still work when sign-ups are closed. It sets the talk time limit for the whole server, from 15 seconds to 10 minutes. Channels can set a shorter one. It sets the highest voice quality anyone talks at on the server, from minimal to high; it is high by default, and channels and people choose within it. It sets the shortest voice packets anyone sends at standard and high quality, 10, 20 or 40 ms; it is 10 ms by default, and people choose that or longer. It sets how long the server keeps text and voice, and how much per conversation. It sets whether any member can create invites, how long invites last and how many unused ones each member may have. It sets how long announcements are kept for people who are offline. The channel rules come last. They say who may make public channels and who may make invite-only ones: everyone; the server's staff, which is its Moderators, Admins and Owners; the server's Admins and Owners, not its Moderators; or nobody. They set the most public channels one account can have, and the most invite-only channels one account can have (25 on a new server). They set the most members of a public channel (1,000 on a new server) and the most members of an invite-only channel (100 on a new server). Each of these numbers is 0 for no limit. The server's staff have no limit on channels, and count as members like anyone. The rules end with the public channels everyone joins, one a line. That last list is optional and empty by default. Each person joins each once, and one they leave stays left. Keeping less history asks first, as older history is then deleted for everyone. The rest, such as the server's domain, addresses and storage, is set in its configuration file. |
| Staff... | Owners | Choose an account, then its role: Moderator, Admin, or none. Owners are made on the server itself, and are not listed. |
| Schedule a restart... | Owners | Restarts the server later: asks how long (5m, 1h30m, 90s) and, optionally, why. Everyone is warned now, ten minutes, one minute and ten seconds before. Type off to cancel a planned restart. |
| Pair with another server... | Owners | Makes a pairing ticket. Two servers that have federation on use one to put each other on their allow lists, so that neither operator edits a list. The app asks how many minutes the ticket lasts, from 1 to 1440, and starts at 30. It copies the ticket to the clipboard and says "Copied a pairing ticket. It pairs one server with example.org, once, and ends at 14:30. Give it to that server's operator in a way you trust. They run heimdall-server federation pair use and enter it." The ticket is shown this once: your device makes it, and the server keeps only its hash. It pairs one server, and whoever holds it can use it until it ends, so send it only to that operator. When the other server has used it, the Owners who are logged in are told "example.net used a pairing ticket: it is on this server's allow list. The pairing is complete when example.net has checked this server's answer." Your server is not told whether the other server took its answer. The other server's operator sees "Paired with example.org." when it did. If federation is off on your server, the app says "Federation is off on this server, so it cannot be paired with another server." |
| Open the admin page | Moderators | The admin page, in the browser. |

The server's staff manage accounts and channels, never content: nothing
here reads or hears a conversation, and the server's staff never act as
a channel's staff.

**Admin > Server settings...** has these controls. The terminal clients
set each with `server set` and the name in the second column. The last
column is what a new server starts with, unless its configuration file
says otherwise.

| Control | `server set` | On a new server |
|---------|--------------|-----------------|
| **Server name, shown when people log in (empty for none)** | `name` | Empty |
| **Who can sign up** | `signups` | **Closed: only Admins create accounts (invites still work)**. The other choices are **By approval: anyone can ask, an Admin approves** and **Open: anyone can sign up**. |
| **Talk time limit (channels can set a shorter one)** | `talk-limit` | 1 minute. The choices are 15 seconds, 30 seconds, 1 minute, 1 minute 30 seconds, 2 minutes, 3 minutes, 5 minutes and 10 minutes. |
| **Highest voice quality (channels and people choose within it)** | `voice-quality` | See [voice quality](settings.md#voice-quality-and-weak-connections). |
| **Shortest voice packets (people choose this or longer)** | `voice-packets` | See [voice quality](settings.md#voice-quality-and-weak-connections). |
| **Days text messages are kept** | `text-days` | 30 |
| **Maximum text messages per conversation** | `text-count` | 10,000 |
| **Hours voice messages are kept** | `voice-hours` | 24 |
| **Maximum voice messages per conversation** | `voice-count` | 50 |
| **Any member can create invites** | `member-invites` | Off |
| **Days an invite lasts** | `invite-days` | 7 |
| **Unused invites per member, at most** | `invites-per-member` | 5 |
| **Days announcements are kept for offline people** | `announcement-days` | 7 |
| **Who can create public channels** | `public-channels` | **The server's staff: Moderators, Admins and Owners**. The other choices are **Everyone**, **The server's Admins and Owners, not its Moderators** and **Nobody**. |
| **Who can create invite-only channels** | `private-channels` | **Everyone**. The other choices are the same. |
| **Most public channels one account can have (0 for no limit; staff have none)** | `channels-per-account` | 0 |
| **Most invite-only channels one account can have (0 for no limit; staff have none)** | `private-channels-per-account` | 25 |
| **Most members of a public channel (0 for no limit)** | `public-members-per-channel` | 1,000 |
| **Most members of an invite-only channel (0 for no limit)** | `private-members-per-channel` | 100 |
| **Channels everyone joins, one per line (optional; each joins once and can leave)** | `auto-join` | Empty |

### Help

| Item | Shortcut | What it does |
|------|----------|--------------|
| Keys | F1 | Lists the keys in a message box. |
| Message of the day | | Announces the server's message of the day again, and writes it in the activity log. |
| Save a diagnostic report... | | Asks where to save a zip file with the version and build, the system, this computer's settings and the last two log files, to send with a bug report. Nothing is sent. See [troubleshooting](troubleshooting.md#a-diagnostic-report). |
| Open the log folder | | Opens the folder with the diagnostic logs and crash reports. |
| About Heimdall | | Says the version, such as 0.1.1-dev.57 for a dev build, and the build: the commit it was made from and its date, and the protocol commit. A bug report should name it. |

If Heimdall closed unexpectedly the last time, a dialog says so once
when it starts: "Heimdall closed unexpectedly last time. A crash report
is in the log folder." It has two buttons, **Open the log folder**
(Alt+O) and **Close**, which Enter and Escape press.

## The Account dialog

**File > Account...** holds what goes with your account to every
device. It has a tab for each category, and **OK**, **Cancel** and
**Apply** at the bottom.
Ctrl+Tab and Ctrl+Shift+Tab move between the tabs. The dialog can be made
larger by dragging its edge; the controls grow with it.

| Category | What is in it |
|----------|---------------|
| Profile | **Display name** takes at most 64 characters, and is empty by default. **Status** has four choices: Available, which is the default; Away; Busy, do not disturb; and Invisible, shown offline to contacts. **Status message** takes at most 100 characters, and is empty by default. People see your display name with your address after it. Your display name and your status message are encrypted so the server cannot read them. |
| Invites | **Auto-join channels when a verified contact invites you** is a check box, off by default. **Invites waiting...** opens the invites and requests that wait for you. **Take contact requests and channel invites from** is Anyone (the default), People on my server, or My contacts. **Share a contact link...**, **Contact links...** and **Blocked people and servers...** do what the items of the same names in the Conversations menu do. Inviting someone to the server itself is in **Admin > Invite someone to this server...**. |
| Security | Three buttons: **Change password...**, **Authenticator app, backup codes and passkeys...** and **Open my account page**. The last is there only if the server has web pages. |
| Keys and devices | Five buttons: **Devices...**, **Link a device...**, **Create a new recovery key...**, **Change keys and unlink other devices...** and **Start over with new keys...**. |
| Lists | **Sort conversations** sets the order of the lists on every device of your account. It has four choices: In the order added, which is the default; By name; Online first, then by name; and Most recent first. Pinned conversations come first. |
| Privacy | **Local to this server** is a check box, not checked by default. Under it is how the account stands, as in "This account can reach other servers." A local account is known to its server only: other servers are told nothing about it, and it reaches no other server. If the server's admins set it, the check box cannot be changed. See [an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server). |

If a display name or status message is too long, **OK** says so and
leaves the dialog open at that box.

- **Change password...** asks for the current password and the new one
  twice, all hidden. This device stays logged in; your other devices and
  browsers are logged out.
- **Authenticator app, backup codes and passkeys...** opens Login security,
  which shows the two-step verification status. Setting up an
  authenticator app shows the setup key as text, with a **Copy key**
  button, and its `otpauth://` setup link; enter a code from the app to
  turn it on. The backup codes are then shown once, to copy and save.
  Passkeys are listed, to remove one; adding one is done on your
  account page, in the browser. **Approve a browser's login...** logs
  in a browser that shows a code.
- **Devices...** lists the devices and browsers logged in to your account,
  with this one marked. **Log out device...** logs the selected one
  out, after asking.

[Keys and devices](keys-and-devices.md) explains the recovery key,
linking, changing keys and starting over.

## The Settings dialog

**File > Settings...** (Ctrl+,) holds what this computer does, laid
out like the Account dialog.

| Category | What is in it |
|----------|---------------|
| Talking | **Push-to-talk key...** chooses the key, which is the backtick (`` ` ``) by default. **Push-to-talk key mode** has two choices. The default is Hold to talk; double-tap to lock talking on until the next press. The other is Press to start talking, press again to stop. A line of text says which global push-to-talk key is set, and **Global push-to-talk key...** chooses one. None is set by default. **Announce who can hear when I talk, as in To Testers, 4 can hear** is a check box, on by default. **Always say which server someone on another server is on, as in Kim from example.net** is a check box, off by default. See [people on other servers](other-servers.md#addresses). |
| Input | **Microphone** is The system's default, which is the default, or a microphone by name. **Microphone volume** is 0% to 200% in steps of 10%, and 100% (unchanged) by default. **If this device is too slow for these effects** has three choices: Turn them off until I stop talking, and tell me, which is the default; Keep them on, and warn that my voice may lag; and Keep them on silently. **Voice activity: talk when I speak, with no key (Ctrl+Shift+H)** is a check box, off by default. **Voice activity sensitivity** has six choices from Lowest to Very high, and is Medium by default. **Stop talking after silence of** is 0.5 to 3 seconds, and 1 second by default. **Noise suppression: removes background noise from your microphone** is Off (the default), Low, Medium or High, each with what it does. **Echo cancellation: stops your speakers being heard through your microphone** and **Automatic gain: evens out how loud your voice is sent** are check boxes, off by default. **Voice quality I send** is Auto (the default: standard, lowered automatically on a poor connection), Minimal, Ultra low, Very low, Low, Medium, Standard or High, each with about how much data it takes. **Voice packets** is Automatic: 10 ms, or longer on a poor connection, which is the default, or 10 ms: least delay, 20 ms: less data, about 43 kbit/s less, or 40 ms: least data, about 64 kbit/s less at standard quality. High quality goes in 20 ms. |
| Output | **Speakers** is The system's default, which is the default, or speakers by name. **Volume of everything Heimdall plays** is 0% to 100% in steps of 10%, and 100% (unchanged) by default. **Deafen: hear no one (Ctrl+Shift+D)** is a check box, off by default. **Hear others while talking (duplex)** is Full duplex (the default) or Half duplex, which silences every voice and sound while you talk. **Other conversations while you talk** is Play as usual, Play quieter (the default) or Silent. **Hear yourself when you talk from another device of your account** is a check box, off by default. **Sync conversation volumes across your devices** is a check box, on by default. **Speed of missed voice messages** is Normal speed (the default), or 1.25, 1.5, 1.75 or 2 times as fast. **Play missed voice messages from contacts when you come back** is a check box, off by default. It belongs to your account and holds on every device, and you can change it only while logged in. See [audio on this computer](settings.md#audio-on-this-computer) and [playing what you missed when you come back](settings.md#playing-what-you-missed-when-you-come-back). The other Input and Output settings hold for every Heimdall app on this computer, and change at once. |
| Sounds | **Built-in sound style** is Dispatch radio by default. **Sound pack** is Built-in sounds by default. **Sound volume (not voices)** is 50% by default. **Sounds (checked ones play)** lists each sound, to play, turn on or off, or change. Every sound is on by default. See [the Sounds page](#the-sounds-page). |
| Speech | **Speak announcements through the screen reader (Ctrl+Shift+S)** is a check box. It is on by default when a screen reader is running, and off otherwise. **Read messages aloud as they arrive** is a check box, on by default. |
| Notifications | **Show desktop notifications when Heimdall is not in front** is a check box, on by default. See [messages and nudges](#messages-and-nudges). |
| History | **Most messages per conversation** is 10,000 by default. **Most voice messages per conversation** is 1,000 by default. **Most space in all, in megabytes** is 200 by default. **Clear all history...** deletes the history of every conversation from this computer, after asking. |
| Scripting | **Let scripts and other programs control Heimdall** is a check box, on by default. See [scripting](scripting.md). |
| Diagnostics | **Diagnostic log** has four choices: Off; Normal, which is the default; Detailed, for bug reports; and Everything (trace), until Heimdall next starts. **Open the log folder** opens the folder the log is in. |
| Lists | **Sort conversations on this computer** is Same as your account by default. That choice names the account's order, as in Same as your account (in the order added). The others give this computer an order of its own: In the order added; By name; Online first, then by name; and Most recent first. |
| Window | **Closing the window (Alt+F4) puts Heimdall in the notification area**, **Minimizing puts Heimdall in the notification area** and **Start in the notification area when the login is saved** are check boxes, off by default. See [the notification area](#the-notification-area). **Start Heimdall when I log in to Windows** is a check box, off by default. On Linux it reads **Start Heimdall when I log in**. |

### The Sounds page

- **Built-in sound style**: Dispatch radio (the default), Handheld radio,
  Digital radio, Soft or Classic beeps, each with what it sounds like.
  The radio styles have their own sounds for talking and use Soft's for
  the rest. Choosing one uses it at once and plays its "You can talk".
- **Sound pack**: Built-in sounds (the default) or a pack by name.
  Choosing one uses it at once; a pack's own sounds play instead of the
  style's.
- **Sound volume (not voices)**: 0% to 100% in steps of 10%, 50% by
  default. Choosing one plays a sound at that volume.
- **Sounds (checked ones play)**: a list with a check box for each
  sound, as in "Someone starts talking (built-in)" or "(the pack's own)".
  Space turns the selected one on or off; Enter or a double-click plays
  it.
- **Play** plays the selected sound, even when it is off. **Play all**
  plays every sound, one after another.
- **Change...** asks for a WAV, OGG, FLAC or MP3 file and makes it the
  selected sound, then plays it. Your file goes into the pack in use. With
  the built-in sounds, **Change...** first offers to make a pack of your
  own from them, named My sounds unless you type another name.
- **Use built-in** takes the pack's own file for the selected sound out,
  so the built-in one plays.
- **New pack...** makes a pack from the built-in sounds and uses it.
  **Open the packs folder** opens the folder they are in.

What the Sounds page changes takes effect at once; **OK** and **Cancel**
are for the other pages. Turned-off sounds hold for every Heimdall app on this
computer.

**Push-to-talk key...** asks you to press the key you want. Keys that
screen readers or navigation need are refused, with the reason: Insert,
Caps Lock, Tab, Enter, Space, Escape, the arrows, Home, End, Page Up,
Page Down, letters and digits, F1, F10, lock keys and modifier keys on
their own. Escape cancels.

**Global push-to-talk key...** asks the same way, for a key with Control, Alt or
both (Shift may be added), or F13 to F24, Pause or Scroll Lock alone.
Insert and Caps Lock are refused, and so is a key alone that typing
needs. **No global key** removes it; Escape keeps what there was. If
another app already uses the key, it says so.

## Verifying a contact

**Conversations > Verify contact...** (Ctrl+Shift+V) shows two rows of twelve
safety words, one row for each of you. You both see the same two rows in
the same order. Read them to each other in person or by phone; if they
match, answer Yes and the contact is marked verified. If they do not, the
app says so and the contact stays unverified.

When a verified contact's keys change, the app holds the conversation
until you compare the words again and accept the new keys.
[Keys and devices](keys-and-devices.md#verifying-contacts) has more.

## Announcements from the server

Announcements from the server's admins and the message of the day are
spoken and written in the activity log. The message of the day is shown
when you log in only if it changed since this computer last showed it to
you, and when it changes while you are logged in. **Help > Message of
the day** reads it again.

When the admins schedule a restart, it is announced the same way ("The server
restarts in 5 minutes: Updating."), again ten minutes, one minute and ten
seconds before, and at login while one is scheduled. When it comes, the
app says the connection was lost and reconnects by itself.

## What is saved on this computer

- Your address, the server if you gave one, and this computer's settings.
- With **Stay logged in on this computer** checked, a device token in the
  system's credential store (Windows Credential Manager, or the Secret
  Service on Linux). **File > Log out** revokes it.
- This device's encryption keys and its history of each conversation,
  encrypted with a key in the same credential store. **File > Log out**
  deletes them, after asking; closing the window or **File > Quit**
  keeps them.

[Troubleshooting](troubleshooting.md) says where the logs are and what
to do about common problems.
