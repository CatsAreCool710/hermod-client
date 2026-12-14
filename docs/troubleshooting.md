# Troubleshooting

## Logs

Each app keeps a diagnostic log, a file per day, for a week, in the `logs`
folder of its data folder:

| System | Folder |
|--------|--------|
| Windows | `%APPDATA%\Heimdall\logs` |
| Linux | `~/.local/share/heimdall/logs` |
| A portable copy | `data\logs` beside the program |

The files are named `heimdall.` followed by the date and `.log`. The log
never holds keys, passwords, login links, recovery key words, audio or what
was said or written, at any level. From the detailed level up it does
name conversations and contacts, so it stays on your computer unless you
send it to someone; read it before you do. Nothing is ever sent anywhere
by itself.

There are four levels:

| Level | What it holds |
|-------|---------------|
| Off | Nothing. |
| Normal (the default) | Connections, problems and warnings. |
| Detailed | Also each time someone talks, each conversation and key change: for bug reports. |
| Everything | Also every message to and from the server by kind, every command, and each step of connecting and encrypting. It grows fast. |

- In the desktop app: **File > Settings > Diagnostics > Diagnostic
  log**.
- In the terminal clients, `log off`, `log normal`, `log detailed` or
  `log everything` (or `settings set log ...`) changes it at once, also
  in a Heimdall running in the background.
- Off, normal and detailed are saved for next time. Everything lasts until
  Heimdall next starts, then it is normal again, so it is not left on by
  mistake.
- The `HEIMDALL_LOG` environment variable, a filter such as `debug`, wins
  over all of these, for that run.

Lines that belong together carry the same short random id: `conn` for a
connection, `room` for a conversation, `talk` for one time someone talks.
To follow one through the log, search for its id.

### A diagnostic report

A diagnostic report is a zip file to send with a bug report. It holds:

- `report.txt`: the app's version and build (the commit it was made
  from), the system (Windows or Linux, and the processor type), the log
  level, and this computer's settings. The settings are such as speech,
  sounds, history limits and, in the desktop app, the push-to-talk key
  and whether it is connected. It does not hold your address, server,
  display name, status, contacts or channels;
- the last two log files;
- the newest crash report, if there is one.

It never holds keys, passwords, logins, history or audio. The log files
in it do name conversations and contacts if the level was detailed or
everything, so read them before sending. Heimdall only writes the file
where you say; sending it is up to you.

- Desktop app: **Help > Save a diagnostic report...**, then choose
  where to save it. The app says where it was saved.
- Terminal clients: `settings report FILE`, as in
  `settings report ~/heimdall-report.zip`.

To catch a problem that can be made to happen again: set the log to
everything, make it happen, then save a report.

### "Heimdall closed unexpectedly last time"

If the program stopped because of a fault in it, it wrote a crash report
first: a file named `crash-` followed by the date and time and `.txt`,
in the log folder. It holds the version and build, what went wrong, where in the
program, and the path the program took there; nothing of yours. The ten
newest are kept.

The next time it starts, Heimdall says so once. The desktop app shows a
dialog with the text, an "Open the log folder" button and Close; the
terminal clients print a line with the folder. Please send the crash
file, or a diagnostic report, which includes it, with a bug report.

If only the part of Heimdall that talks to the server stops, the app
stays open, says "Heimdall's connection to the server stopped
unexpectedly. A crash report is in the log folder. Reconnecting.", and
connects again. If it happens three times within two minutes,
the session ends and says why.

`heimdall-cli daemon` also prints what happens; under systemd, follow it
with `journalctl --user -u heimdall -f`.

## Finding the server

### "Could not find the Heimdall server for example.org"

The app could not read `https://example.org/.well-known/heimdall`. Check
the address is typed in full, and that whoever runs the server has set
up discovery. For a test server, give the server yourself; see
[your address and the server](logging-in.md#your-address-and-the-server).

### "the server gives an unencrypted address ..., so the app will not connect"

The server's discovery document points at a plain `ws://` address on
something other than this computer or the local network. The app refuses,
so your password never goes in the clear. Whoever runs the server needs
to fix the server's `websocket_url`.

### "The server uses protocol version N and this app uses version M"

Heimdall is unreleased, and its protocol still changes. Update the app,
or ask the server's Admins to update the server, so both match.

## Connecting

### It always uses the WebSocket, not QUIC

The log says which it connected over. QUIC needs UDP to get through to the
server's QUIC port (7373 by default); a firewall on your network, or the
server's, may block it. The WebSocket works without it; only lost audio is
handled less well.

### "Connection lost. Reconnecting."

The connection to the server dropped, or the server is restarting. You
stay logged in and the window stays as it was. Heimdall says this once,
with a sound, and shows "not connected, reconnecting" in the title or
status line. It tries again after 1 second, then 2, 4 and so on up to
every 30 seconds, for as long as it runs. When the server said it is
restarting, it waits as long as the server said first. Once back it says
"Reconnected.", and you are in your channels again.

While it is down, talking and anything else that needs the server fails
with "Not connected. Reconnecting.". A message written
meanwhile is not sent later: write it again once reconnected.

It can take up to 20 seconds to notice a connection that died without a
word, such as a cable pulled out.

It does not try again when the server refuses the login (see the next
section), or uses a different protocol version: then the session ends
and says why.

### The session ends and the app says the login is no longer valid

The password was changed, this device was logged out from another one or
from the web page, or the account was disabled or deleted. Log in again
with your password. If the account was disabled, ask the server's Admins.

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
invite-only channels work as before. You are not told why. When the
staff let you back in, the channels open at your next login.

If the message ends with "there", as in "An Admin of example.net keeps
your account out of public channels there.", it is the staff of another
server, and it holds only for the public channels that server hosts.

### "This invite link has expired." or "This invite link has been used up."

An invite link to an invite-only channel lasts for a set time and lets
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

You were in this invite-only channel, and you are no longer a member:
you left it, one of its staff kicked you while your app was not
connected, or you have not opened it for 365 days. The channel stays in
your list with its history. Ask someone who may invite people to it
for a new invite link and join with it: the channel then opens again.
The link you joined with before does not work a second time.

### "You were kicked from Den."

In a public channel a kick puts you out for the moment, and the
channel opens again when you next connect. In an invite-only channel a
kick ends your membership. The channel stays in your list, closed,
with its history. Ask a member for a new invite link and join with it.

If the channel's Admin or Owner used **Kick and change key...**, the
channel also has a new key, which your app does not get. The invite
link you joined with does not work for it. A new invite link from a
member does.

### "The members' apps did not let this device back into Den"

In an invite-only channel the members' apps let in only an account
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

### "General is an invite-only channel. Ask to join it, and its Admins can let you in."

The name is that of an invite-only channel on the server's public list.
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

The server lets only its staff create public channels, and the same
accounts put invite-only channels on its public list. A new server
starts that way. Ask one of the server's staff, or share invite links
instead.

### "General is full: it has 100 members, the most this server allows."

The channel has as many members as its server allows one channel, and
you are not one of them. The members counted are the accounts that
opened it in the last 30 days. A new server allows 100 in an invite-only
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

You created a public channel, put an invite-only channel on the public
list, or made a channel public, and its name looks like the name of a
public or listed channel on the same server. Letters that look the same
count as the same: capital and small letters, letters of another
alphabet, and a capital I, a small l and the digit 1. Choose another
name. Some names that read differently count as looking alike, such as
"Modern" and "Modem", because "rn" looks like "m".

### "The name Admin is reserved. Choose another name."

Some names are kept for no account and no channel, so that nobody can
pass for the server's staff: admin, administrator, owner, moderator,
mod, support, staff, system, root, hermod, heimdall and server. Any
case and any spelling that looks like one of them counts, such as
`R00T`. Choose another name.

### "There is already a public channel called test on this server. Use the name anyway?"

You are creating an invite-only channel, and your server has a public
channel with that name or with a name that looks like it. Answer no and
choose another name if people could take your channel for the public
one. Answer yes to create it. Its row then reads "test, private, made
by you, this server only", and the public one reads "test, public, this
server only".

### Two channels in my list have the same name

A row always says what the channel is: "public", or "private" for an
invite-only one, who made an invite-only one, and its server or "this
server only". A public channel is its server's own channel of that
name. An invite-only one comes from the person the row names. To tell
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

### "Waiting for example.org."

You pressed the push-to-talk key in a conversation that another server
hosts, and that server took longer than one second to give you the
floor. Keep holding the key: the talk-permit tone plays when you have
the floor, and what you said while you waited is sent, up to 2 seconds
of it. When no answer comes within 5 seconds, the app says "The server
did not answer. Try again." See [talking across
servers](other-servers.md#talking-across-servers).

### "Can't talk: the voice link to example.org is not open."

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

The link starts with `heimdall://local-channel/`, and your account is
on another server. Ask whoever sent it whether one of the channel's
Owners can open the channel to other servers, and then for a new link.

### "This server does not talk to other servers, so its channels live on it only."

You created a channel that is open to other servers, or opened one, on
a server whose operators have not turned federation on. In the desktop
app's **New channel** dialog, choose **Local** under **Kind of
channel**. For an invite-only channel, choose **Private** there, and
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

## Logging in on Linux

### It asks for the password every time

The terminal clients save the login in the Secret Service keyring when one
is running, or else in a file only you can read under
`~/.local/share/heimdall/tokens/`. The desktop app on Linux needs a
Secret Service keyring (GNOME Keyring, KWallet) to stay logged in. Check
one is running in your session, and that you did not use `--no-remember`.

### "This device is not linked to your account yet"

This computer does not have the account's keys. Link it from another
device, recover with your recovery key, or start over; see
[on a new device](logging-in.md#on-a-new-device). When Heimdall runs in the
background, do that in the program running it: stop the background
Heimdall, then run `heimdall-cli` on its own.

## The terminal client and the background service

### "Heimdall is not running here"

A one-shot command found no Heimdall to control. Start one: `heimdall-cli
daemon`, `systemctl --user start heimdall.service`, or `heimdall-cli` on
its own to log in.

### "That can only be done in the program running Heimdall"

Linking devices, new keys, recovery, changing the password and logging
out devices are not done through the control socket or one-shot commands.
Stop the background Heimdall and run `heimdall-cli` on its own:

```sh
systemctl --user stop heimdall.socket heimdall.service
heimdall-cli
```

### The service does not restart

`heimdall-cli daemon` ends with exit status 3 when starting it again would
not help: it has no login, the login is no longer valid, the account was
refused (disabled or awaiting approval), or another Heimdall already runs. systemd then leaves it
stopped. Log in with `heimdall-cli login`, and the next use of the socket
starts it again. `journalctl --user -u heimdall` says why it stopped.

### Heimdall starts again after I stop it

The socket starts it whenever a program uses it. Stop the socket as well:

```sh
systemctl --user stop heimdall.socket heimdall.service
```

### It stops when I log out

User services stop when you log out, unless lingering is on for your user:
`loginctl enable-linger`.

## Sound

### No sound in a terminal client on Linux

- Install OpenAL Soft (`openal` on Arch, `libopenal1` on Debian and
  Ubuntu), which reaches PipeWire, PulseAudio, ALSA or OSS.
- Choose the sound system with `--audio-driver pipewire` (or `pulse`,
  `alsa`, `oss`), or `HEIMDALL_AUDIO_DRIVER`.
- `HEIMDALL_AUDIO=alsa` skips OpenAL and uses ALSA directly.
- A user service starts after PipeWire when it can; if sound fails under
  systemd but works in a terminal, check your sound server runs as your
  user.

### A sound pack's sound does not play

The file must be named after the sound, be WAV, OGG Vorbis, FLAC or MP3,
and be under 16 MB. The app names any file it could not load. See
[sounds](sounds.md).

## Speech on Windows

The desktop app speaks through your screen reader with
`nvdaControllerClient64.dll` and `SAAPI64.dll`, which must be beside
`heimdall.exe`. The installer and the portable copy include them; a copy
you built has them in `target\release`.

## Files from another version

When an update changes the layout of the key store, Heimdall first
saves a copy of it beside it, in the `keys` folder of the data folder.
The copy is named like the key store (your address, then `.db`) with
`.before-` and a number at the end, and is encrypted like the key store
itself. Heimdall deletes the copy as soon as the key store opens after
the update. A copy that is still there is from an update that did not
finish: close Heimdall, put the copy in the place of the key store
(remove the ending), and start the version you had before. Logging out
deletes the copy with the key store.

The history has no copy. Heimdall does not open a history that another
version made, and says "This device's history was made by another
version of Heimdall, which this one cannot read. Delete the history
file to start a new one". The history file is beside the key store,
named like it with `.history` at the end. Deleting it loses what this
computer kept of your conversations, and nothing else.

## Links do not open the app

- A portable copy does not register itself for `heimdall://` links, so
  nothing opens it when you follow one. If an installed copy has
  registered itself on the computer, the link opens that copy.
  Otherwise nothing opens the link. Copy the link and choose **File >
  Paste a link** (Ctrl+Shift+K) in the portable copy. See [links opened
  from a browser or another
  program](desktop-app.md#links-opened-from-a-browser-or-another-program).
- On Linux, the desktop app registers itself for links when it first runs;
  the Arch package's menu entry does it too. Run the app once.
- Login links work once, within ten minutes. Get a new one on the account
  web page.
