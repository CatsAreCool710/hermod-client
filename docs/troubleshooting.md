# Troubleshooting

## A save or missed voice download got stuck

If the server has not confirmed an account list or read position save
or returned a page of missed voice messages within 30 seconds, Hermod
tells you and reconnects. It reapplies pending edits and asks again for
missing pages. A list that is too large to send stays on this device
for the session. Reduce it before signing out.

## Logging in

### "Could not find the Hermod server for example.org"

The app could not read `https://example.org/.well-known/hermod`, which
says where the server for addresses ending in `@example.org` is. What
follows the message says why.

- Check that your address is typed in full, with the part after the `@`.
- Ask whoever runs the server whether they have set it up to be found
  this way.
- For a test server, give the server yourself. See
  [your address and the server](logging-in.md#your-address-and-the-server).

### "the server gives an unencrypted address ..., so the app will not connect"

The server's discovery document gives a plain `ws://` address for a host
that is not this computer or the local network. The app refuses to
connect, so your password never crosses the internet unencrypted. Whoever
runs the server needs to give an encrypted `wss://` address there.

### "the server uses protocol version N and this app uses version M"

The app and the server speak different versions of the protocol.
Hermod is unreleased, and its protocol still changes. Update the app,
or ask the server's Admins to update the server, so that both match.

### "Wrong address or password."

Check your address and password. Passwords are case-sensitive.

### "This server does not offer logging in through the browser"

The server has no web pages to log in on. Log in with your password
instead.

### "This account is open in another Hermod app on this computer"

Only one Hermod program can use an account's keys at a time. Close the
other one, or control it instead: `hermod-cli` on its own and
`hermod-tui` without an address control the Hermod already running.
See [the terminal clients](terminal-clients.md).

### It asks for the password every time

- In the desktop app, check that **Stay logged in on this computer** is
  on in the login window.
- In the terminal clients, check that you did not use `--no-remember`.
- If the app says "Could not save the login on this computer", followed
  by why, the login could not be kept. On Linux, the apps keep it in the
  Secret Service keyring, such as GNOME Keyring or KWallet, when one is
  running, or else in a file only you can read, in
  `~/.local/share/hermod/tokens/`.

### "This device is not linked to your account yet"

This computer does not have your account's keys yet. Link it from
another device, restore with your recovery key, or start over. See
[on a new device](logging-in.md#on-a-new-device).

When Hermod runs in the background, a terminal client that controls it
says "This device is not linked to your account yet. Link it, recover the
account or start over in the program running Hermod. For Hermod
running in the background, stop it, then run hermod-cli on its own."

### The session ends and the login is no longer good

The password was changed, this device was logged out from another one or
from the account web page, the account's keys were changed, or the
account was disabled or deleted. Log in again with your password, then
link this device again if it asks. If the account was disabled, ask the
server's Admins.

## Connecting

### Connection lost. Reconnecting.

The connection to the server dropped, or the server is restarting. You
stay logged in, and the window stays as it was.

- Hermod says "Connection lost. Reconnecting." once, with the
  `connection_lost` sound.
- The desktop app's title ends with "(not connected, reconnecting)", and
  its status bar says "Not connected. Reconnecting as" your address. The
  `hermod-tui` status line says so too.
- It tries again after about 1 second, then 2, 4 and so on, up to every
  30 seconds, for as long as it runs. When the server said it is
  restarting, it first waits as long as the server said, up to 5 minutes.
- Once it is back, it says "Reconnected.", and you are in your channels
  again.

While the connection is down, talking and anything else that needs the
server is answered with "Not connected. Reconnecting.". A message written
meanwhile is not sent later: write it again once you are reconnected.

A connection that died without a word, such as when a cable is pulled
out, is noticed within 20 seconds over QUIC, and within 60 seconds over
the WebSocket.

Hermod does not try again when the server refuses the login, or speaks
a different protocol version. The session then ends and says why. See
[when a login ends](logging-in.md#when-a-login-ends).

### It always uses the WebSocket, not QUIC

QUIC needs UDP to get through to the server's QUIC port. A firewall on
your network, or on the server's, may block it. The app then waits 3
seconds for QUIC and uses the WebSocket. The WebSocket works without UDP,
but voice copes less well with a poor connection.

To see which one it used, look in the diagnostic log (see [logs](#logs)).
At the Normal level and above, it says "connected over QUIC", or why it
used the WebSocket.

## Your account and channels

### "Your account on example.org is suspended until ..."

Your server's staff suspended your account for a time. You cannot log
in until then, and the suspension ends by itself. The app keeps your
saved login. If the message ends with "The Admins said:", what follows
is their reason. To ask about it, reach the people who run your server
some other way: the apps have no appeal.

### "Warning from example.org's Admins: ..."

Your server's staff sent your account a warning. It is said and shown
once, with the announcement sound, and it changes nothing else. It
comes from your server, so it is not end-to-end encrypted.

### "An Admin of example.org keeps your account out of public channels."

Your server's staff keep your account out of public channels, on your
server and on others. The channels stay in your list, closed. You
cannot create a public channel. Your contacts, group conversations and
private channels work as before. You are not told why. When the
staff let you back in, the channels open at your next login.

If the message ends with "there", as in "An Admin of example.net keeps
your account out of public channels there.", it is the staff of another
server, and it holds only for the public channels that server hosts.

### "This invite link has expired." or "This invite link has been used up."

An invite link to a private channel lasts for a set time and lets
a set number of people in. The person who made it chose both. Ask one
of the channel's staff, or whoever sent the link, for a new one. The
channel is not added to your list.

"This invite link no longer works." means the link was revoked, or the
channel has a new key since it was made. "This invite link is not
complete, and lets nobody in." means the link lost its last part on its
way to you. A new link fixes both.

"This invite link did not check out: it does not say what the channel's
server has for it, or this device's clock is more than 5 minutes off."
is said for a guest pass. Your app signs for a guest pass with the time
on your computer, and the channel's server refuses a signature whose
time is more than 5 minutes from its own. Set your computer's clock and
open the link again. If the clock is right, the link was changed on its
way to you: ask for a new one.

### "Den did not open: this account is no longer one of its members."

You were in this private channel, and you are no longer a member:
you left it, one of its staff kicked you while your app was not
connected, or you have not opened it for 365 days. The channel stays in
your list with its history. Ask someone who may invite people to it
for a new invite link and join with it: the channel then opens again.
The link you joined with before does not work a second time.

### "You were kicked from Den."

In a public channel a kick puts you out for the moment, and the
channel opens again when you next connect. In a private channel a
kick ends your membership. The channel stays in your list, closed,
with its history. Ask a member for a new invite link and join with it.

If the channel's Admin or Owner used **Kick and change key...**, the
channel also has a new key, which your app does not get. The invite
link you joined with does not work for it. A new invite link from a
member does.

### "The members' apps did not let this device back into Den"

In a private channel the members' apps let in only an account
that shows an invite link, that already has a device in the channel,
or that is on the channel's staff. This device had none of these: your
account has no device left in the channel, which happens when you
start over with new keys or when your devices were taken out of it,
and the invite link you once joined with no longer counts. The channel
stays in your list, closed, with its history. Ask a member for a new
invite link and join with it.

### "Only Den's staff can invite people to it."

An Admin or Owner of the channel lets only its staff invite people:
its Owners, Admins and Moderators. Ask one of them to invite the
person.

### "General is a private channel. Ask to join it, and its Admins can let you in."

The name is that of a private channel on the server's public list.
Its name does not let anyone in. Choose **Conversations > Public
channels...**, select the channel and choose **Ask to join**, or type
`channel ask General` in the terminal clients. An Admin or Owner of
the channel then lets you in or declines.

### "You cannot ask to join General right now. Try again later."

One of the channel's Admins or Owners answered a request of yours in
the last 24 hours, the channel has 100 requests waiting, 25 of them
are from your server and the channel is on another server, or you
asked to join channels too often in a short time. Wait and ask again, or ask
a member for an invite link.

### "Only server staff can put a channel on this server's public list."

On a new server only staff can list a private channel they own. You can
share invite links instead. Only server Admins and Owners create public
channels, whatever the listing rule.

### "General is full: it has 100 members, the most this server allows."

The channel has as many members as its server allows one channel, and
you are not one of them. The members counted are the accounts that
opened it in the last 30 days. A new server allows 100 in a private
channel and 1,000 in a public one; its Owners can change both, and its
Admins can give one channel its own number. For a channel on another
server the message names that server, as in "Lobby on example.net is
full: it has 1000 members, the most example.net allows.": the server
that hosts a channel sets its limit.

A member's place is free again when the member leaves the channel, is
banned from it, or does not open it for 30 days. Disconnecting a
channel keeps the place. Leaving frees the place only while
your app is connected to the channel's server; a channel you leave
while offline, or while it is disconnected, keeps your place for those
30 days.

### "Lobby on example.net takes no more members from example.org: it has 500 members from there, the most it allows one other server."

The channel is on another server and has room, but not for another
account of your server. The accounts of one other server hold at most
half of a channel's places, so that no one server can fill a channel.
The number in the message is how many members the channel has from
your server. You get in when one of them leaves, or when the channel's
server allows the channel more members.

The channel stays in your channels. The app says the message once, tries
again each time it connects, and opens the channel when there is room. If
you are already a member, the limit does not keep you out. To get in
sooner, ask one of the channel's staff, who can ask the server's Admins
for a higher number.

### "An Admin of example.org suspended General. Nobody can open it until the suspension is lifted. It stays in your channels, with its history."

The staff of the server that hosts the channel suspended the channel
itself. This is not about your account: nobody can open the channel,
its Owners included. The channel stays in your list, closed, with the
history you have. Nothing in it is deleted on the server. You are not
told why. The app says this once for each channel. When the staff lift
the suspension, the channel opens the next time you connect.

The domain in the message is the server that hosts the channel. For a
channel on another server, it is that server's staff, not your own.

### "That name looks too much like Help, which already exists."

You created a public channel or put a private channel on the public
list. Its name looks like the name of a public or listed channel on the
same server. Letters that look the same
count as the same: capital and small letters, letters of another
alphabet, and a capital I, a small l and the digit 1. Choose another
name. Some names that read differently count as looking alike, such as
"Modern" and "Modem", because "rn" looks like "m".

### "The name Admin is reserved. Choose another name."

Some names are kept for no account and no channel, so that nobody can
pass for the server's staff: admin, administrator, owner, moderator,
mod, support, staff, system, root, hermod and server. Any
case and any spelling that looks like one of them counts, such as
`R00T`. Choose another name.

### "There is already a public channel called test on this server. Use the name anyway?"

You are creating a private channel, and your server has a public
channel with that name or with a name that looks like it. Answer no and
choose another name if people could take your channel for the public
one. Answer yes to create it. Its row then reads "test, private, made
by you, this server only", and the public one reads "test, public, this
server only".

### Two channels in my list have the same name

A row always says what the channel is: "public", or "private" for a
private one, who made a private one, and its server or "this
server only". A public channel is its server's own channel of that
name. A private one comes from the person the row names. To tell
two apart at once, give one a name of your own: **Channel >
Nickname...**, or `channel nickname TEXT`.

## People on other servers

### "You cannot add kim@example.net: your server does not talk to example.net."

Your server has federation off, which is the default, or its operators
do not allow that server. Only they can change it.

### "You cannot add kim@example.net: example.net does not talk to your server."

Their server has federation off, or does not allow yours. Only its
operators can change it.

### "You cannot add kim@example.net: example.net could not be reached. Try again later."

Their server did not answer. Check the domain for typing mistakes, then
try again later.

### "No audio was sent. Check your microphone and try again."

The server gave you a turn, but the app sent no voice packets. With
nothing to play back, Echo stays silent and a voice message cannot
appear in history. Check the microphone selected under **Settings** >
**Input**. In the desktop app, select Echo with Ctrl+E and hold the
talk key through the permit tone while you speak.

Hermod checks microphone times against the clock used for the press.
It also handles a clock that starts over during the turn. On Android,
it can date input from the queued samples. Changing the time of day on
your device will not change these clocks.

### My headset disconnected while I was talking

On Android, losing the microphone ends the turn. Check the microphone
you want to use and press again to talk.

### "Waiting for example.org."

You pressed the push-to-talk key in a conversation that another server
hosts, and that server took longer than one second to give you the
floor. Keep holding the key: the talk-permit tone plays when you have
the floor. Wait for that tone before speaking. When no answer comes
within 5 seconds, the app says "The server
did not answer. Try again." See [talking across
servers](other-servers.md#talking-across-servers).

### "Cannot talk: the voice link to example.org is not open."

Voice between two servers goes over a link of its own, which needs QUIC
on both servers and UDP between them. Your server has no such link to
the server that hosts this conversation. Messages still work, and voice
messages still arrive. Your server tries again by itself: wait a few
seconds and press the push-to-talk key again. If it keeps happening,
tell your server's operators. They need QUIC on, and its UDP port open
between the two servers.

### "General is on this server only: people on other servers cannot join it. Open it to other servers first."

You invited someone on another server, put someone on another server
on the staff, or changed the list of servers, in a channel that is on
your server only. One of the channel's Owners can open it: **Channel >
Channel settings... > Open to other servers...**, or `channel open`.
The channel then moves to a new address and its old links stop working.
See [channels on your server
only](other-servers.md#channels-on-your-server-only).

### "That link is for a channel that is on example.org only. People on other servers cannot join it."

The link starts with `hermod://local-channel/`, and your account is
on another server. Ask whoever sent it whether one of the channel's
Owners can open the channel to other servers, and then for a new link.

### "This server does not talk to other servers, so its channels live on it only."

You created a channel that is open to other servers, or opened one, on
a server whose operators have not turned federation on. In the desktop
app's **New channel** dialog, choose **Local** under **Kind of
channel**. For a private channel, choose **Private** there, and
**This server only** under **A private channel takes people from**. In
the terminal clients, create the channel without `open` and without
the number sign.

### "There is no channel called General that is open to other servers."

You typed `#General` and your server has no channel of that name that
is open to other servers. It may have one that is on your server only:
type `General` or `&General`. For `&General`, the app says "There is no
channel called General that is on this server only." when there is
none.

### "There is no channel called #General@example.org."

Either example.org has no channel of that name, or the channel is on
example.org only. The two get the same answer, so that nobody on
another server can tell which channels a server keeps to itself. After
an Owner opens a channel, another server can take up to 5 minutes to
find it.

### "This channel does not take people from your server."

The operators of the server that hosts the channel let in people from
some servers only, and yours is not one of them. The channel stays in
your channels. Ask the channel's staff, or the operators of that
server.

### "Cannot reach example.org. Lobby on example.org will come back when it does."

The server that hosts the conversation does not answer your server. The
conversation reads "cannot be reached" in the list until it is back.
Your server keeps trying, and the app says "Lobby on example.org is
back." when it opens again. See [when another server cannot be
reached](other-servers.md#when-another-server-cannot-be-reached).

### "Warning: you and Sam do not see the same conversation in Lobby."

The app found that someone in the conversation has another state of its
encryption than you have. The warning names them. Nothing is sent there
until everyone has the same state again. See
[when people do not see the same conversation](other-servers.md#when-people-do-not-see-the-same-conversation).
If it does not pass, tell the people who run the server that hosts the
conversation. If the warning always names the same person, tell the
channel's staff: see
[when one person's app causes the warning](other-servers.md#when-one-persons-app-causes-the-warning).

### "The clock on your device, or on one of the two servers, is more than 2 minutes off, so the conversation did not open."

A conversation on another server opens with a proof that names the
time. Set the clock on your device, then start the app again. If your
clock is right, tell the people who run your server.

## Hermod in the background

These are about `hermod-cli daemon` and the systemd user service. See
[running in the background](terminal-clients.md#running-in-the-background).

### "Hermod is not running here"

A one-shot command found no Hermod to control. Start one with
`hermod-cli daemon`, with `systemctl --user start hermod.service`, or
run `hermod-cli` on its own to log in.

### "That can only be done in the program running Hermod"

Linking devices, changing keys, recovery, starting over, changing the
password, logging devices out, two-step verification and verifying
contacts are not done through the control socket or one-shot commands.
Stop the background Hermod and run `hermod-cli` on its own:

```sh
systemctl --user stop hermod.socket hermod.service
hermod-cli
```

When you are done, quit it and start the background Hermod again.

### The service does not restart

`hermod-cli daemon` ends with exit status 3 when starting it again
would not help: it has no login, its login is no longer good, the server
refused the account (disabled, or waiting for approval), or another
Hermod already runs. systemd then leaves it stopped. Log in with
`hermod-cli login`, and the next use of the socket starts it again.
`journalctl --user -u hermod` says why it stopped.

### Hermod starts again after I stop it

The socket starts Hermod whenever a program uses it. Stop the socket as
well:

```sh
systemctl --user stop hermod.socket hermod.service
```

### It stops when I log out

User services stop when you log out, unless lingering is on for your
user: `loginctl enable-linger`.

## Sound

### No sound in a terminal client on Linux

- Install OpenAL Soft (`openal` on Arch, `libopenal1` on Debian and
  Ubuntu), which reaches PipeWire, PulseAudio, ALSA or OSS.
- Choose the sound system with `--audio-driver pipewire` (or `pulse`,
  `alsa`, `oss`), or with `HERMOD_AUDIO_DRIVER`.
- `HERMOD_AUDIO=alsa` skips OpenAL Soft and uses ALSA directly.
- The user service starts after PipeWire when it can. If sound fails
  under systemd but works in a terminal, check that your sound server runs
  as your user.

See [sound on Linux](install.md#sound-on-linux).

### A sound pack's sound does not play

Each file must be named after its sound, be WAV, OGG Vorbis, FLAC or MP3,
and be under 16 MB. The app names any file it could not load. See
[checking a pack](making-sound-packs.md#checking-a-pack).

## Speech on Windows

The desktop app speaks through your screen reader with
`nvdaControllerClient64.dll` and `SAAPI64.dll`, which must be beside
`hermod.exe`. The installer and the portable copy include them. A copy
you built has them in `target\release`.

## On macOS

### "Hermod" Not Opened

macOS refuses to open an app that is not notarized until you allow it.
Choose **Done**, then **Open Anyway** in **System Settings** > **Privacy
& Security**. It is needed again after each update. See [Open
Anyway](install.md#opening-it-the-first-time-open-anyway).

### "Hermod may not use the microphone"

Allow it in **System Settings** > **Privacy & Security** >
**Microphone**. After an update macOS may count the new version as not
allowed, as its signature changed: turn **Hermod** off and on there. See
[the microphone](install.md#the-microphone).

### Nothing is spoken

Announcements are spoken by VoiceOver while it is on. With VoiceOver
off, turn on **With VoiceOver off, speak with the system voice** in
**Hermod** > **Settings...** > **Speech**. Check that **Speak
announcements** (Command+Shift+S) is on.

### The window is gone

Closing the window keeps Hermod running. Click Hermod in the Dock to
bring it back, or choose **Show Hermod** in its menu bar item.

### The copy fails when updating

The Finder cannot replace Hermod while it runs. Quit it with **Hermod** >
**Quit Hermod** (Command+Q), then copy the new one again.

### "macOS does not let Hermod show notifications"

You chose **Don't Allow** when macOS asked, or turned them off later.
Allow them in **System Settings** > **Notifications** > **Hermod**: turn
on **Allow notifications**. Hermod's **Settings** > **Notifications**
says whether they are allowed now.

### "macOS would not say whether Hermod may show notifications"

macOS did not answer Hermod's request, so Hermod shows none. If Hermod
is in **System Settings** > **Notifications**, allow it there. If it is
not listed, macOS does not accept notifications from this copy of
Hermod, which may happen because it is not signed by an Apple developer;
report it, with a [diagnostic report](#a-diagnostic-report).

### No notifications

Check that **Show desktop notifications when Hermod is not in front** is
on in Hermod's **Settings** > **Notifications**, and what the line under
it says. They show only while Hermod is not in front, never for
conversations with notifications muted, and never while your status is
Busy or a Focus is on that silences them.

## Links do not open the app

- A portable copy does not register itself for `hermod://` links, so
  nothing opens it when you follow one. If an installed copy has
  registered itself on the computer, the link opens that copy. Otherwise,
  nothing opens the link. Copy the link, then choose **File** > **Paste a
  link** (Ctrl+Shift+K) in the portable copy. See [links opened from a
  browser or another
  program](desktop-app.md#links-opened-from-a-browser-or-another-program).
- The desktop app, unless it is a portable copy, makes `hermod://` links
  open it each time it starts. Run it once. On macOS, the links open
  Hermod once it is in Applications and has been opened once. On Linux, the Arch package's
  menu entry does it too.
- A login link works once, for a few minutes. Get a new one.

## Files from another version

When an update changes the layout of the key store, Hermod first saves a
copy of it beside it, in the `keys` folder of the data folder (see
[installing](install.md)). The copy is named like the key store, such as
`kim@example.org.db`, followed by `.before-` and a number. It is
encrypted like the key store itself.

Hermod deletes the copy as soon as the key store opens after the update.
A copy that is still there is from an update that did not finish. Close
Hermod, put the copy in the place of the key store (take away the
`.before-` ending), and start the version you had before. Logging out
deletes the copy with the key store.

The history has no copy. Hermod does not open a history that another
version made. It says "This device's history was made by another version
of Hermod, which this one cannot read. Delete the history file to start a
new one". The history file is beside the key store, named like it with
`.history` at the end, such as `kim@example.org.db.history`. Deleting it
loses what this computer kept of your conversations, and nothing else.

## Logs

Each app keeps a diagnostic log, a file for each day, for a week, in the
`logs` folder of its data folder, or on macOS in the system's folder for
logs, where the Console app shows them too:

| System | Folder |
|--------|--------|
| Windows | `%APPDATA%\Hermod\logs` |
| macOS | `~/Library/Logs/Hermod` |
| Linux | `~/.local/share/hermod/logs` |
| A portable copy | `data\logs` beside the program |

The files are named `hermod.`, then the date, then `.log`. In the
desktop app, **Help** > **Open the log folder** opens it.

The log never holds keys, passwords, logins, login links, recovery key
words, audio, or what was said or written, at any level. Detailed logs
can say an announcement was queued. They omit the words, including
channel welcomes and the message of the day. From
**Detailed** up, it does name conversations and contacts, so it stays on
your computer unless you send it to someone. Read it before you do.
Nothing is ever sent anywhere by itself.

There are four levels:

| Level | What it holds |
|-------|---------------|
| Off | Nothing. |
| Normal (to start with) | Connections, problems and warnings. |
| Detailed | Also each time someone talks, each conversation and each key change: for bug reports. |
| Everything | Also each step the app takes. It grows fast. |

- In the desktop app: **File** > **Settings** > **Diagnostics** >
  **Diagnostic log**. See [settings](settings.md).
- In the terminal clients: `log off`, `log normal`, `log detailed` or
  `log everything`. It changes at once, also in a Hermod running in the
  background.
- Off, Normal and Detailed are kept for next time. Everything lasts until
  Hermod next starts, then it is Normal again, so it is not left on by
  mistake.
- The `HERMOD_LOG` environment variable, a filter such as `debug`, wins
  over all of these, for that run.

Lines that belong together carry the same short random id: `conn` for a
connection to the server, `room` for a conversation, and `talk` for one
time someone talks. To follow one through the log, search for its id.

### A diagnostic report

A diagnostic report is a zip file to send with a bug report. It holds:

- `report.txt`: the app's version and build, the system (Windows or
  Linux, and the processor type), the log level, and this computer's
  settings, such as speech, sounds, history limits and, in the desktop
  app, the push-to-talk key and whether it is connected. It does not hold
  your address, server, display name or status message;
- the last two log files;
- the newest crash report, if there is one.

It never holds keys, passwords, logins, history or audio. The log files
in it name conversations and contacts if the level was Detailed or
Everything, so read them before you send it.

- In the desktop app, choose **Help** > **Save a diagnostic report...**,
  then choose where to save it. The file is named `hermod-report.zip` to
  start with.
- In the terminal clients, type `settings report FILE`, such as
  `settings report ~/hermod-report.zip`.

The app then says "Diagnostic report saved to" the file, "Nothing was
sent anywhere: attach the file yourself if you report a bug."

To catch a problem you can make happen again: set the log to Everything,
make it happen, then save a report.

### "Hermod closed unexpectedly last time"

If the program stopped because of a fault in it, it wrote a crash report
first: a file named `crash-`, then the date and time, then `.txt`, in the
log folder. It holds the version and build, what went wrong, where in the
program, and the path the program took there. It holds nothing of yours.
The ten newest are kept.

The next time Hermod starts, it says "Hermod closed unexpectedly last
time. A crash report is in the log folder." once.

- The desktop app shows a dialog named **Hermod closed unexpectedly**,
  with **Open the log folder** and **Close**.
- The terminal clients print the folder.

Send the crash file, or a diagnostic report, which includes it, with a
bug report.

If only the part of Hermod that talks to the server stops, the app
stays open and says "Hermod's connection to the server stopped
unexpectedly. A crash report is in the log folder. Reconnecting.", then
connects again. If that happens three times within two minutes, the
session ends and says why.

`hermod-cli daemon` also prints what happens. Under systemd, follow it
with `journalctl --user -u hermod -f`.

## Reporting a problem

Where to report problems is on [the documentation's front page](index.md).
Say which app and version you have (**Help** > **About Hermod** in the
desktop app, or `hermod-cli -V`), what you did, and what happened.
Attach a diagnostic report if you can. Never include passwords, login
links, invite links or codes, recovery keys, or what people said.
