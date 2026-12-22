# The terminal clients

Hermod has two programs for a Linux console or terminal. Both run on
Linux only; on Windows, use [the desktop app](desktop-app.md).

- `hermod-cli` prints everything as plain lines and takes commands on one
  input line, so a console or terminal screen reader reads it as it comes.
- `hermod-tui` is a full-screen terminal app: your conversations, the
  selected one's history, an activity log and a command line, one above
  another. It needs no desktop, so it works on a server, a small
  single-board computer or over a remote shell.

Both take the same commands. `hermod-cli` can also be used:

- **as one-shot commands** from a shell or a script, such as
  `hermod-cli talk Lobby`, which control the Hermod already running on
  this computer, then exit;
- **in the background**, with `hermod-cli daemon`, as a systemd user
  service, for scripts, key bindings and the other terminal programs.

Only one Hermod program logs in on a computer at a time. The others
control it through the control socket (see [scripting](scripting.md)):
`hermod-cli` on its own, `hermod-tui` without an address, and every
one-shot command control the Hermod that is already running, whether it
is the desktop app, the daemon or the other terminal program.

## Starting hermod-cli

```sh
hermod-cli
hermod-cli kim@example.org
hermod-cli login kim@example.org
```

- `hermod-cli` on its own controls the Hermod already running on this
  computer, with no login of its own, and says "Hermod is already running
  on this computer; this terminal controls it, with no login of its own.
  To log in here instead, run hermod-cli login." It opens its input line
  once that Hermod says it is connected, or after 8 seconds, and throws
  away what was typed before. If no Hermod is running, it logs in itself
  with the saved login, or asks for your address and password.
- `hermod-cli ADDRESS` logs in itself as that address.
- `hermod-cli login [ADDRESS]` always logs in itself, with your password
  (or a link, or the browser), and saves the login, which the daemon uses
  too. If Hermod already runs on this computer, the login is saved for
  it, `hermod-cli login` says so, and exits: restart the background
  Hermod if it was logged in before
  (`systemctl --user restart hermod.service`). Otherwise it stays as the
  interactive client.

`hermod-cli` needs a terminal to log in or to take commands one after
another. Without one, it says "hermod-cli needs a terminal to log in or
to take commands one after another. Without one, give it a command to run,
such as hermod-cli list, or run hermod-cli daemon."

### hermod-cli options

Options go before a command's words.

| Option | Meaning |
|--------|---------|
| `-a`, `--address ADDRESS` | Your address, name@domain. Without one, the last address used. |
| `-s`, `--server SERVER` | The server, if it cannot be found from the address's domain: a host, `host:port`, or a `ws://` or `wss://` URL. Without one, the server last used with that address. See [logging in](logging-in.md). |
| `--no-remember` | Do not stay logged in on this computer. Off to start with: the login is saved. |
| `-b`, `--browser` | Log in by approving the app on the server's web page, with a short code, instead of typing your password here. Off to start with. |
| `-y`, `--yes` | Answer yes to a one-shot command's question, such as removing a contact. Off to start with: the command asks, and does nothing. |
| `--audio-driver DRIVER` | The sound system: `pipewire`, `pulse`, `alsa` or `oss`. Without one, the first that works. The environment variable `HERMOD_AUDIO_DRIVER` sets it too. |
| `-h`, `--help` | Help. |
| `-V`, `--version` | The version. `--version` adds the build. |

`hermod-cli login` also takes `--link`; `hermod-cli daemon` takes an
address after it; `hermod-cli account signup` takes its own options (see
[logging in](#logging-in)).

## Logging in

```sh
hermod-cli login kim@example.org
hermod-cli login --link
hermod-cli --browser login kim@example.org
hermod-cli account signup kim@example.org
hermod-cli account signup --invite
```

- `login` asks "Password for ADDRESS: " without showing what you type,
  then saves the login: in the system keyring, or where there is none, in
  a file only you can read (`~/.local/share/hermod/tokens/`).
  `--no-remember` saves nothing.
- `login --link` asks "Paste the link (it is not shown): ". It takes a
  login link from the account web page; an invite link, which opens
  sign-up; or a channel link, joined once you are logged in. A login link
  works like a password, so it is never taken on the command line.
- `--browser` prints a web address and a short code. Open the address in
  a browser, on this or any other device, log in there with your password
  or a passkey, and type the code; `hermod-cli` logs in by itself once
  you approve it. It says how many minutes the code works for; Control+C
  cancels.
- `account signup [ADDRESS]` (or `account sign-up`) creates a new
  account, then logs in and saves the login. It asks for the address if
  it was not given, the password twice (not shown), and "Note to the
  Admins (if sign-ups need approval), or Enter for none". If the account
  must wait for an Admin's approval, it says so and exits; log in with
  `hermod-cli login` once it is approved. With `--invite`, it first asks
  "Invite code or link (not shown), or Enter for none". An invite link
  names its server and domain, so a bare name will do for the address.
  Once it has the address, it says what that server says about itself,
  as `server about` does, before it asks for the password.
  `account signup` also takes `-a` or `--address`, `-s` or `--server`,
  and `--no-remember`. An invite is never taken on the command line.

Wherever it asks for your address, you may paste a Hermod link instead.
If your account has two-step verification on, it asks for a code after
the password: "The 6-digit code from your authenticator app, or a backup
code: ", or, for an account with passkeys only, a backup code. More in
[logging in](logging-in.md) and [keys and devices](keys-and-devices.md).

## Keys in hermod-cli

| Key | Action |
|-----|--------|
| F1, or Enter on an empty line | Starts talking to the selected conversation; press again to stop. |
| Up and Down | Bring back commands typed before. |
| F10, Control+C or Control+D | Quits. |

Terminals do not say when a key is let go, so in `hermod-cli` talking is
started with one press and stopped with the next.

## Starting hermod-tui

```sh
hermod-tui
hermod-tui kim@example.org
hermod-tui --server 127.0.0.1:7373 --address kim@hermod.test
hermod-tui --plain
```

Started without an address while another Hermod program runs on this
computer, `hermod-tui` controls that one and skips logging in; that
program keeps the login. It says "Controlling the Hermod already running
on this computer, which saves the login. To log in here instead, start
hermod-tui with your address." Otherwise, or given an address, it logs
in with the saved login, or shows the login screen, then runs Hermod
itself and serves the control socket for other programs until it logs out
or quits.

### hermod-tui options

| Option | Meaning |
|--------|---------|
| `ADDRESS`, or `-a`, `--address ADDRESS` | Your address, name@domain. Without one, the last address used. |
| `-s`, `--server SERVER` | The server, if it cannot be found from the address's domain: a host, `host:port`, or a `ws://` or `wss://` URL. |
| `--no-remember` | Do not stay logged in on this computer. Off to start with. |
| `--plain` | No colors, bold or reversed text: the selected row shows only by its marker. Off to start with. |
| `--audio-driver DRIVER` | The sound system: `pipewire`, `pulse`, `alsa` or `oss`. Without one, the first that works. `HERMOD_AUDIO_DRIVER` sets it too. |
| `-h`, `--help` | Help. |
| `-V`, `--version` | The version. `--version` adds the build. |

## The login screen

The login screen is headed "Hermod: log in", and has two lines,
**Address** and **Password**. Tab, Shift+Tab, Up and Down move between
them.

| Key | Action |
|-----|--------|
| Enter, on the address | Logs in with the saved login, if there is one; otherwise asks for the password. |
| Enter, on the password | Logs in with the password typed. |
| F2 | Signs up for a new account; F2 again or Escape goes back to logging in. |
| F3 | Logs in through your browser instead of the password. |
| Escape | Cancels a link, a sign-up or a browser login. |
| F10, Control+Q or Control+C | Quits. |

- **Links.** A Hermod link may be pasted at the address. A login link
  names its account and server: Enter logs in with it, and Escape leaves
  it. An invite link opens sign-up with the invite filled in. A channel
  link is kept, and the channel joined once you are logged in. A login
  link or invite link at the address shows as stars.
- **Signing up (F2).** The lines are **Address**, **Password**,
  **Confirm password**, **Invite code or link (optional)** and **Note to
  the Admins (optional)**. Enter goes on to the next line, and on the last
  it signs up. With an invite link, a bare name will do for the address.
  Leaving **Address** shows, above the lines, what that server says about
  itself, as `server about` does, so you can tell what it is before you
  sign up.
  The passwords and the invite show as stars. If the account must wait
  for an Admin's approval, it says so and goes back to logging in.
- **The browser (F3),** for the address typed: it shows a web address and
  a short code. Open the address on this or any other device, log in
  there with your password or a passkey, and type the code; the app logs
  in once you approve it. With a desktop (`DISPLAY` or `WAYLAND_DISPLAY`
  set), the browser opens too. A server whose web pages are off says so.
- **Two-step verification.** An account with it on asks for a code after
  the password, on the command line, as stars: the authenticator app's
  code or a backup code. Escape cancels the login.

More in [logging in](logging-in.md).

## The screen

From top to bottom, each pane the full width of the screen, with no
borders:

1. **The status line**: connected or not, your status, whether you are
   talking and where, then, when there are any, invites waiting, "voice
   activity", "deafened", contact requests, missed voice messages and new
   messages.
   Such as "Connected as kim@example.org. status available. not talking,
   Lobby selected. 1 invite waiting."
2. **Conversations**: channels, then contacts, starting with Echo, the
   test contact. Each row reads as the desktop app's list does, then how
   many messages are unread and voice messages missed there, and ",
   selected" for the selected one.
3. **History** of the selected conversation, as saved on this computer:
   messages, and voice messages heard, sent or missed, each with its
   number.
4. **Activity**: everything announced, newest last. The last 2,000 lines
   are kept.
5. **The command line**, after "Command: ".

Each pane starts with a heading, such as "Conversations, 5:", "History of
Lobby, 12:" and "Activity:". The terminal's cursor sits on the focused
row. The selected row of the focused pane starts with `> `, and the
selected row of each other pane with `* `.

The help (F12) and the settings (F9) take the place of the three middle
panes while they are shown.

## Keys in hermod-tui

| Key | Action |
|-----|--------|
| Tab, Shift+Tab | Move between the conversation list, the history, the activity log and the command line. |
| Up, Down, Home, End, Page Up, Page Down | Scroll within a long entry first, then move between entries. Home and End go to the start and end of the list. |
| A letter, in the conversation list | Moves to the next conversation starting with it. |
| A letter, in the history or the activity log | Starts typing a command on the command line. |
| Enter, on a conversation | Selects it: talking goes there, and its history is shown. |
| Enter, on a voice message in the history | Plays it. |
| Enter, on a message in the history | Starts a reply to it: the command line gets `history reply` and the message's number, and you type your answer after it. |
| Control+O, on a reply in the history | Goes to the message it answers. If the history shown does not have it, the activity log says what is known of it. |
| Control+R, on an item in the history | Starts a report about whoever sent it to your server's Admins, as `history report` and the item's number does. The report is shown first, and it is sent only when you type `yes`. See [reporting](reporting.md). |
| F1 | Talks to the selected conversation (see below). |
| Control+T | Starts talking; pressing again stops, in any terminal. |
| F2 | Goes to the command line. |
| Up, Down, on the command line | Bring back commands typed before. The last 100 are kept. |
| Enter, on an empty command line | Starts or stops talking, as F1 does. |
| Control+A, Control+E | On the command line, go to the start and the end. |
| Control+U | Clears the command line. |
| Escape | Closes the help or the settings; leaves a question or a hidden answer, saying "Nothing changed."; otherwise stops playing. |
| F12 | Shows or hides the keys and commands. `help` shows them too. |
| F9 | Shows or hides the settings. Enter on one puts `settings set` and its name on the command line, to type the new value. F9 includes both account and device choices. See [settings](settings.md). |
| F8 | Deafens you, so nobody's voice plays, or hears everyone again. |
| F7 | Turns voice activity on or off: talking starts when the app hears your voice and stops when you go quiet. |
| F10, Control+Q or Control+C | Quits. |

**F1** works two ways. In a terminal that says when a key is let go (one
that supports the kitty keyboard protocol), hold F1 to talk and let go to
stop. Releasing F1 before your turn begins cancels the request at once.
Double-tap locking starts off. Set `settings set talk-lock-ms 200` to
allow 200 milliseconds between F1 presses. Once you have permission to
talk, release and press F1 again within that time to keep the same
turn. The app says "Talk lock on. F1 stops." Press F1 to stop.
To keep the microphone live for 150 milliseconds after you let go,
use `settings set talk-release-ms 150`. Zero is off, the default.
The maximum is 1,000 milliseconds. This delay and the lock time overlap.
A new press during the delay keeps the same turn. Only a press inside
the lock time locks it.

In terminals without key releases, F1 starts talking and pressing again stops.

## Selecting a conversation

- `list` (or `l`, `ls`) numbers the conversations: channels first, then
  contacts. `hermod-cli` prints them; `hermod-tui` puts them in the
  activity log and moves to the conversation list.
- `go NAME` or `go NUMBER` (or `g`) selects one. A name can be shortened
  if only one conversation starts that way. It says "Talking goes to
  NAME."
- `talk NAME` (or `t NAME`) selects one and starts talking; `stop` (or
  `s`) stops. For a conversation called on, off, start, stop or the like,
  `talk to NAME`.

Both programs start on Echo, the test contact, which plays back what you
say. Every command that acts on a conversation acts on the selected one
unless you name another.

The selected conversation is shared with the program running Hermod:
selecting one here selects it in the desktop app or the other terminal
program, and the other way round.

## Talk commands

| Command | What it does |
|---------|--------------|
| `talk on` (or `talk start`) | Starts talking where talking goes (see `talk mode`). |
| `talk off` (or `talk stop`) | Stops talking, whoever started it. |
| `talk toggle` | Stops talking if you are talking, else as `talk on`. |
| `talk reply` | Talks to whoever talked to you last. With no one yet, it says "No one has talked to you yet since Hermod connected, so there is no one to reply to." |
| `talk mode selected` (or `talk mode chosen`) | Talking goes to the selected conversation. This is the mode to start with. |
| `talk mode reply` (or `talk mode last`, `talk mode last-heard`) | Talking goes to whoever talked to you last; to the selected conversation until someone has. **Talk > Reply mode: the push-to-talk key talks to whoever talked last** in the desktop app is the same setting. |
| `talk status` (or `talk mode`) | Says whether you are talking, and where talking goes. |

`talk status` prints one `name: value` line each, for people and scripts
alike:

```text
connected: yes
talking: no
mode: selected
selected: Lobby
last heard: kim@example.org
```

`talking` is the conversation being talked to, or `no`; `mode` is
`selected` or `reply`; `selected` and `last heard` are `none` when there
is none. A sixth line, `held: Den`, is there only while the push-to-talk
key is on a channel because you scan or talk back to the last channel
heard (see [listening to channels](#listening-to-channels)).

As talking starts, the terminal says "Talking to NAME."; when you stop it,
"Stopped talking."; and when a script starts talking, the program running
Hermod says "A script started talking to NAME."

## Everyday commands

| Command | What it does |
|---------|--------------|
| `msg TEXT` (or `m`) | Writes a message to the selected conversation. |
| `msg NAME: TEXT` | Writes to another. NAME is a conversation's whole name, or a contact's without the server. |
| `nudge [NAME]` | Gets a contact's attention, or a whole channel's if you are on its staff. |
| `play [NAME]` | Plays a conversation's missed voice messages, one after another. |
| `play again` | Plays the last one played again. |
| `play stop` | Stops playing. |
| `missed` | Says which conversations have missed voice messages or new messages, and how many. |
| `read all` | Marks everything waiting, in every conversation, as read and heard on all your devices. |
| `read [NAME]` | Marks what waits in one conversation as read and heard. |
| `unread [NAME]` | Makes a conversation's newest message wait to be read again. |
| `undo` | Within 10 seconds of `read all` or `read`, puts back what waited. |
| `solo [NAME]` | Hears only that contact; `solo off` hears everyone again. Solo is for contacts: for a channel, use `channel disconnect` or `channel voice off`. |
| `status available`, `away`, `busy` or `invisible` `[MESSAGE]` | Sets your status, with a status message if you like. Without a message, the status message is cleared. `online` and `here` work in place of `available`, `dnd` in place of `busy`, and `hidden` and `offline` in place of `invisible`. `back` is `status available`. Invisible shows you offline to your contacts; the server still knows you are connected, and members of your conversations still see you in them. |
| `help` (or `h`, `?`) | Lists the commands. Staff commands show only to those whose role on the server, or level on a channel's staff, lets them use them. |
| `log off`, `normal`, `detailed` or `everything` | Sets the diagnostic log's level. `everything` (or `trace`) is for hunting one bug, and goes back to `normal` when Hermod next starts. See [troubleshooting](troubleshooting.md#logs). |
| `quit` (or `exit`, `q`) | Quits. |

Your display name, the other settings, and who can hear each
conversation are covered in [settings](settings.md).

## Listening to channels

`listening` works in place of `listen`.

| Command | What it does |
|---------|--------------|
| `listen all` | Hears every connected channel. This is how you listen to start with. |
| `listen one` | Hears only the selected channel live, and keeps the voice of the others as missed voice messages. |
| `listen scan` | Hears the channels of the scan list, one voice at a time. |
| `listen` (or `listen show`, `listen status`) | Says how you listen. |
| `listen talkback on`, `listen talkback off` | Talk back to the last channel heard: while you listen to all channels, the push-to-talk key talks to the channel a voice came from for the hold time. Off to start with. `listen talk-back` works in place of `listen talkback`. |
| `scan add [CHANNEL]`, `scan remove [CHANNEL]` | Puts a channel on the scan list, or takes it off. Without a name they act on the selected channel. `scan rm` is short for `scan remove`. |
| `scan priority CHANNEL`, `scan priority off` (or `scan priority none`) | Sets the channel whose voice cuts in while you scan, or none. |
| `scan hold SECONDS` | Sets the hold time, 0 to 30. It is 4 to start with. |
| `scan announce speech` (or `scan announce name`), `scan announce sound`, `scan announce off` (or `scan announce none`) | Chooses how a move of the push-to-talk key to another channel is announced: its name said, a short sound, or nothing. Its name is said to start with. |
| `scan on`, `scan off` | `scan on` is `listen scan`; `scan off` is `listen all`. |
| `scan` (or `scan list`, `scan show`) | Says how you listen. |

See [listening to channels](settings.md#listening-to-channels-all-one-at-a-time-or-scan).

## Messages, nudges and history

Incoming messages print as lines, with a sound, such as `Kim in Lobby: on
my way`; a reply reads `Kim in Lobby, replying to Sam, "where are you":
on my way`. In `hermod-tui` they go to the activity log, and to the
conversation's history when it is shown. Nudges, announcements from the
server's Admins and the message of the day print the same way. The
message of the day prints at login only if it changed since this computer
last showed it, and when it changes while you are logged in;
`server motd` says it again. A conversation with notifications muted, or
with reading aloud off, is not printed as messages arrive.

Each computer keeps its own history of each conversation: messages, and
voice messages heard, sent or missed, encrypted with a key only it has.
`history` lists it with a number before each item, as in
`3. Kim, 14:02: on my way`, and reactions at the end of the item, such as
`Reactions: 👍 from Sam and You`. The other `history` commands count in
the history last shown, and messages that arrive for that conversation
are added at its end. `hist` works in place of `history` in each of
these commands.

| Command | What it does |
|---------|--------------|
| `history [NAME]` (or `history show [NAME]`) | Shows a conversation's history on this computer, each item with a number. |
| `history reply N TEXT` | Answers item N. Which item it answers is encrypted with the message, and those who get it read "replying to" and the start of that item. |
| `history reply last TEXT` | Answers the newest message from someone else in the history last shown. |
| `history original N` | Shows the message that item N answers. In `hermod-tui`, it moves to it. |
| `history play N` | Plays voice message N. It is downloaded first if it is not on this computer. `play stop` stops it. |
| `history react N EMOJI` | Reacts to item N with an emoji or a short word; the same again takes it back. The reaction is encrypted like a message, so the server does not learn who reacted to what. |
| `history report N` | Reports whoever sent item N to your server's Admins, with that item and up to 4 earlier ones of theirs. `history report N N N` sends exactly the items you number. The app shows the report, and sends it only when you type `yes`. See [reporting](reporting.md#sending-a-report-in-the-terminal-clients) for the words you can add. |
| `history delete N` | Deletes item N from this computer. |
| `history delete N everyone` | Deletes item N for everyone, after asking: "Delete this for everyone? The server deletes it, and others' devices stop showing it." It goes when you type `yes`. Only the item's sender, or a channel's staff, can do this; to anyone else it says "Only its sender, or a channel's staff, can delete it for everyone." `everywhere`, `for everyone` and `all` work in place of `everyone`. See [deleting an item for everyone](#deleting-an-item-for-everyone). |
| `history emoji WORDS` | Lists the emoji whose names have the words, such as `history emoji thumbs up`, each with its short codes. A short code such as `:thumbsup:` becomes its emoji in messages and reactions; emoji typed or pasted in work as they are. |
| `history clear [NAME]` | Deletes a conversation's history from this computer, after asking. |
| `history clear all` | Deletes every conversation's history from this computer, after asking. |
| `history keep [NAME] none`, `day`, `week`, `month` or `all` | Sets a conversation's **Keep on the server for**: how long the server keeps its messages and voice messages. `contact keep` and `channel keep` do the same. |
| `history keep [NAME] DAYS HOURS` | The same in days of messages and hours of voice messages. |
| `history keep [NAME] off` | Has the server keep none of it. |
| `account keep` | Says your account's **Keep on the server for**: how long your server keeps your messages and voice messages, for your devices to catch up. `history mine` does the same. |
| `account keep all`, `month`, `week`, `day` or `none` | Changes it, on every device of your account. `all`, as long as the server allows, is the default. Only the choices within what your server keeps are taken. `history mine` and `settings set keep-on-server` do the same. See [Keep on the server for](settings.md#keep-on-the-server-for). |

Every place N goes but `history play`, `last` may go instead: the newest
message from someone else in the history shown.

The server keeps text and voice messages for members who were offline, as
long as its own limits, the conversation's setting and your own allow. For
a contact, the shorter of your two settings counts. For a channel, its
Admins and Owners set it with `channel keep`.

Missed voice messages are fetched from the server when you are back,
counted (`missed` says where they are), and played with `play`, or in
`hermod-tui` with Enter on one in the history. Live talking always plays
before missed voice messages.

With `settings set play-missed on`, the voice messages from contacts that
you missed play by themselves when the app connects, oldest first. It is
off to start with, and it belongs to your account. Talking, deafening or
`play stop` ends that, and the rest stay missed. Voice messages in
channels never play by themselves. See [playing what you missed when you
come back](settings.md#playing-what-you-missed-when-you-come-back).

### Deleting an item for everyone

`history delete N everyone` sends a signed note, and the other devices
delete their copy only if the note comes from the item's sender or one of
the channel's staff. The server deletes its own copy only of an item it
has. It gives each item it keeps a number, and these items have none:

- a message of yours that waits to be sent, or that was not sent;
- a message you just sent, until the server's number for it arrives;
- a message or voice message that the server did not keep, as in a
  conversation whose server history is off;
- a voice message you heard live or sent, until the server says it kept
  it.

For such an item the command asks the same question. After `yes` it tells
the other devices to delete their copy and deletes the item from this
computer, and it asks the server for nothing. The desktop app does not
offer **Delete for everyone...** for such an item. To stop a waiting
message from going, `history delete N` is enough.

## Command groups

The other commands come in groups: `channel`, `contact`, `history`,
`account`, `server`, `audio`, `sounds` and `settings`. Each acts on the
selected conversation unless you name one. `channel`, `contact` and
`account` alone say what to type next. `history` alone shows the
selected conversation's history, `server` alone what your role lets you
see, `settings` alone the settings, `audio` alone the devices in use, and
`sounds` alone the sound packs.

### channel

`ch` and `channels` are short for `channel`.

| Command | What it does |
|---------|--------------|
| `channel create NAME` (or `channel new`) | Creates a private channel on your server only: only people with an invite or its link can join, the server does not know its name, and people on other servers cannot find or join it. `channel create private NAME` does the same. If your server's public list has a public channel with that name, or with a name that looks like it, it asks first: "There is already a public channel called test on this server. Use the name anyway? Type yes to go ahead." |
| `channel create public NAME` | For server Admins. Creates a public channel on your server only, which anyone on the server can find by its name and join. |
| `channel create open NAME`, `channel create public open NAME` | Creates a channel that is open to other servers: a private one, or a public one. The words before the name go in either order. `channel create #NAME` also makes one that is open to other servers, and `channel create &NAME` one on your server only. See [channels on your server only](other-servers.md#channels-on-your-server-only). |
| `channel limits` | Says how many channels of each kind you have created on your server and still have, and how many you can have, such as "Private channels: 2 of 25 used." and "Public channels: 1 used, with no limit." Private channels are the private ones. Where you cannot create a kind, it says "Public channels: you cannot create them on this server." At the limit it says "Private channels: 25 of 25 used. That is the most this server allows one account. Deleting one frees a slot." Channels you joined, and channels on other servers, are not counted. |
| `channel join NAME` or `channel join LINK` (or `channel add`) | Joins a channel by name or link. A link is asked about first, with what the channel is and who made it: "Join test? A private channel made by kim@example.org. It is not one of example.org's own channels. Type yes to go ahead." A channel on another server is typed by its address, as in `channel join #Lobby@example.org`. On your own server, `channel join Lobby` finds a channel of either kind, `channel join &Lobby` only one that is on your server only, and `channel join #Lobby` only one that is open to other servers. |
| `channel browse`, `channel browse DOMAIN` | Lists the channels on your server's public list, or on another server's: its public channels, and the private channels their Owners put there. A line reads "Lobby: public", "General: private. For the choir" or "Den: private, takes no requests to join". `channel public-list` does the same as `channel browse`. See [the public list](#the-public-list-and-asking-to-join). |
| `channel ask NAME` | Asks the Admins and Owners of a private channel on the public list to let you in. For one on another server, type its address, as in `channel ask #General@example.net`. They see your address and that you asked. |
| `channel leave [CHANNEL]` | Leaves it, and tells its server that you are no longer a member, so your place is free for someone else. It asks first, saying what leaving means: rejoining a private channel needs a new invite, and its history on this computer is deleted. The last member of a private channel deletes it by leaving. For the last Owner alone in a public channel, yes disconnects and keeps membership. Only `channel delete` closes it. The only Owner of a channel others are in cannot just leave: it lists who is in it, to make one of them the Owner with `channel hand-over`, or to delete it. See [leaving a channel you made](channels-and-staff.md#leaving-a-channel-you-made). |
| `channel hand-over NAME [in CHANNEL]` (or `channel handover`) | Offers ownership to a member on the channel's server who has a device in the channel. Once they accept, you can leave separately. |
| `channel successor NAME [in CHANNEL]`, `channel successor clear [in CHANNEL]` | Names a successor for a private channel or cancels the choice. The same membership rules apply as for a handover. They must accept. |
| `channel accept N [in CHANNEL]`, `channel decline N [in CHANNEL]`, `channel withdraw N [in CHANNEL]` | Answers or withdraws the numbered offer. If the proposed Owner's last device leaves, a new offer is needed. |
| `channel erase-copy N` | Asks before erasing a closed copy and its history. Use the number shown with the copy. |
| `channel nickname TEXT`, `channel nickname off` (or `channel nick`) | Gives the selected channel a name of your own, or takes it away. The nickname is said and shown before the channel's real name, as in "Friends (test, private, made by Kim, this server only)", and `go` and the other commands take it. It is kept with your account's encrypted settings: your other devices get it, and no server and no other member learns it. A nickname has at most 32 characters on one line, and a longer one is cut there. A channel has no nickname to start with. |
| `channel who` | Says who is online in it. |
| `channel hear` | Says who can hear it, from its encryption: each with display name, address, devices and whether you verified them. |
| `channel words ADDRESS` | Shows the safety words, in two rows, to compare with a member who is not your contact. See [verifying channel members](keys-and-devices.md#verifying-channel-members). |
| `channel verify ADDRESS`, `channel unverify ADDRESS` | Marks the member verified, or not. |
| `channel accept ADDRESS` | Accepts a verified member's new keys. Use their full address including the server. A number alone accepts an ownership offer. |
| `channel info` (or `channel show`, `channel rules`) | Its staff (Owners, Admins and Moderators), its rules and welcome message, and the most history the server lets channels keep. |
| `channel servers` | The servers it takes people from, with its staff and rules, as `channel info` shows them. |
| `channel link` (or `channel share`) | Makes a link to it and shows it. For a private channel the link lasts 7 days and lets 25 people in. See [invite links](#invite-links-to-an-private-channel). |
| `channel link create [expires TIME] [uses N] [guest TIME] [listen-only] [label NOTE]` (or `channel link new`) | Makes an invite link with its own limits. `expires` (or `lasts`) takes a time of at most 366 days, as in `45m`, `1h`, `7d` or `2w`, or `never` (or `none`); `7d` to start with. `uses` takes a number from 1 to 100,000, or `unlimited` (or `any`); 25 to start with. `guest` makes the link a guest pass, and takes a time up to `30d`; without it, or with `guest off` (or `guest no`, `guest none`), whoever joins is a member. `listen-only` (or `listener`) makes whoever joins a Listener. `label` takes a note of at most 64 characters on one line, which the server can read; it comes last. For a time or a number outside these limits it makes no link and says what the command takes; for a longer label it says "A label has at most 64 characters, on one line." |
| `channel link list` | Lists the channel's open invite links: yours, or everyone's if you are an Admin or Owner. |
| `channel link revoke N` | Revokes link N of that list: one you made, or any as an Admin or Owner. |
| `channel invite NAME` | Invites a contact. |
| `channel report [in CHANNEL]` | Reports the channel to your server's Admins: the selected one, or the one you name. Its welcome message goes with the report if this computer has it. The app shows the report, and sends it only when you type `yes`. To report someone in the channel, use `history report` or `contact report`. See [reporting](reporting.md). |
| `channel disconnect [CHANNEL]`, `channel connect [CHANNEL]` | Disconnects the channel on every device of your account, or connects it again. While it is disconnected you stay a member, no voice, messages or notifications come from it, and you do not count among those who can hear. Connecting brings what was said meanwhile from the channel's history. See [connecting and disconnecting channels](settings.md#connecting-and-disconnecting-channels). |
| `channel connect all`, `channel disconnect all` | Connects or disconnects every channel at once. |
| `channel mute`, `channel unmute` | Mute notifications, or unmute them: its messages and nudges make no sound and are not printed as they arrive. |
| `channel voice off`, `channel voice on` | Mute voice in it, or unmute it. `channel voice mute` and `channel voice muted`, and `channel voice unmute` and `channel voice heard`, work too. |
| `channel read on`, `off` or `default` | Reads its messages aloud as they arrive, or not, whatever the app's own setting; `default` follows that setting again, and is what a channel starts with. `yes` and `no` work in place of `on` and `off`, and `app` and `auto` in place of `default`. |
| `channel volume PERCENT` | How loud it plays on every device of your account, 0 to 200, or `default` for 100. `normal` and `reset` work in place of `default`, and the number may end in `%`. A contact's own volume counts as well: 50 here and 150 for Kim plays Kim at 75. |
| `channel volume here PERCENT` | This computer's own volume for it, counted instead of the account's. |
| `channel volume here account` | Follows the account's volume again. `same` and `off` work in place of `account`. |
| `channel pin`, `channel unpin` | Keeps it at the top of the lists, or not, on every device of your account. |
| `channel pin here`, `channel unpin here` | The same on this computer only. |
| `channel pin here account` | Follows the account's pin again. `same` works in place of `account`. |
| `channel invites` (or `channel invitations`, `channel inv`) | Lists channel invites waiting, numbered, and whether those from verified contacts join automatically. `channel invites list` does the same. |
| `channel invites join N` (or `accept N`) | Joins invite N. |
| `channel invites decline N` (or `reject N`) | Declines invite N. |
| `channel invites auto on`, `channel invites auto off` | Joins invites from verified contacts automatically, or has every invite wait. Off to start with. |

Where a command takes a channel in your lists, type its name, its number
in `list`, or its address; the start of the name is enough. End a command
with `in CHANNEL` for another channel than the selected one, as in
`channel who in Lobby`. `who`, `hear`, `info`, `show`, `rules`, `share`,
`link`, `mute`, `unmute`, `connect`, `disconnect`,
`open` and `delete` also take the channel's name straight after, as in
`channel disconnect Lobby`.

A link to a private channel carries a ticket, so it is never taken
as a one-shot command: start `hermod-cli`, type `account paste`, and paste
it there. As a one-shot command, `hermod-cli --yes channel join LINK`
answers yes for a link to a public channel.

A channel's staff are its Owners, Admins and Moderators. Each level may
do what the levels below it may. Nobody kicks or bans someone at their
own level or above, only someone below them: an Admin cannot kick or ban
another Admin or an Owner, and an Owner cannot kick or ban another Owner.
It says, for example, "Kim is an Owner of General, like you. You can act
only on those below you." An Owner who wants another Owner out first
changes that person's level with `channel staff`. A channel always keeps
at least one Owner. `help` lists what your highest level allows. Each of
these can end with `in CHANNEL`, except `channel welcome`.

| Command | Who | What it does |
|---------|-----|--------------|
| `channel kick NAME` | Moderators | Removes someone. From a public channel they can rejoin at once. From a private channel they need a new invite link to come back, and the invite links they made stop working. This holds for a member who is not connected too. |
| `channel reports` (or `channel reports list`), `channel reports N`, `channel reports delete N` | Moderators | Lists the reports members sent to the channel's Admins, reads report N, or deletes it from this computer after asking. This computer keeps them. See [reports to a channel's Admins](reporting.md#reports-to-a-channels-admins). |
| `channel kick-and-change-key NAME` (or `channel kick-key NAME`) | Admins | Only in a private channel: removes someone and changes the channel's key at once, after asking. See [kick and change key](#kick-and-change-key). |
| `channel limit SECONDS` | Admins | Sets the talk time limit; 0 for the server's, which is what a channel starts with. |
| `channel ban NAME` | Admins | Bans someone, after asking. In a private channel, the channel's key changes. `channel ban @example.net` bans everyone on that server. |
| `channel unban NAME` | Admins | Lets them rejoin. `channel unban @example.net` lifts a ban on a server. |
| `channel listener NAME`, `channel listener NAME off` | Admins | Makes someone a Listener, who hears and reads and cannot talk, write or react, or makes them a full member again. `on` (or `yes`) after the name does the same as the name alone, and `no` works in place of `off`. See [guest passes and Listeners](#guest-passes-and-listeners). |
| `channel keep-guest NAME` | Admins | Makes a guest of a private channel a member whose time does not end. |
| `channel allow-server DOMAIN` | Admins | Takes people from that server. The first server starts the channel's list of servers: from then on, only people on the servers on the list can be in the channel. A channel has no list to start with. See [which servers a channel takes people from](other-servers.md#which-servers-a-channel-takes-people-from). |
| `channel remove-server DOMAIN` | Admins | Takes a server off the list, after asking. People on it are removed and cannot rejoin. |
| `channel any-server` | Admins | Deletes the list: people on any server can join. |
| `channel keep DAYS HOURS`, `channel keep off` | Admins | How long the server keeps the channel's history. A channel follows the server's limits to start with. |
| `channel quality LOWEST HIGHEST`, `channel quality ONE`, `channel quality any` | Admins | The voice quality members may send: `minimal`, `ultra-low`, `very-low`, `low`, `medium`, `standard`, `high` or `uhq`. The word `to` may go between the two, as in `channel quality low to high`. `channel quality any` sets no limit, which is what a channel starts with. A highest quality above the one the server's Owners allow is refused: "The highest voice quality on example.org is low. Choose a highest quality for Lobby that is no higher." |
| `channel welcome TEXT`, `channel welcome off` | Admins | Sets or clears the selected channel's welcome message. |
| `channel reports off`, `channel reports on` | Admins | Whether the channel takes reports to its Admins. It takes them to start with. |
| `channel set history-for-newcomers none`, `hour`, `day`, `week` or `all` | Admins | How far back people who join the channel can read and hear. A public channel gives the last day to start with, a private channel nothing. `channel newcomers day` is the same. |
| `channel set guest-history on`, `channel set guest-history off` | Admins | Whether guests get the history newcomers get. Off to start with: a guest gets nothing from before they joined. |
| `channel link revoke-all` | Admins | Revokes every invite link to a private channel, after asking. The channel's key does not change, nobody is banned, and the members stay. |
| `channel member-invites off`, `channel member-invites on` | Admins | In a private channel: `off` lets only the channel's staff invite people, `on` lets any member. Any member can, to start with. |
| `channel requests` (or `channel requests list`) | Admins | Lists who asked to join a private channel that is on the public list, as in "Kim (kim@example.org) asks to join General, 2 hours ago." |
| `channel requests let-in ADDRESS`, `channel requests decline ADDRESS` | Admins | Answers a request. `let-in` (or `letin`, `accept`) sends that person an invitation with a join ticket for one account. `decline` tells them only that the request was declined. |
| `channel requests off`, `channel requests on` | Admins | Whether people who see the channel on the public list can ask to join it. They can, to start with. |
| `channel mod NAME` (or `channel moderator NAME`) | Admins | Makes someone a Moderator. |
| `channel unstaff NAME` (or `channel unadmin NAME`) | Admins | Removes someone from the staff. |
| `channel admin NAME`, `channel owner NAME` | Owners | Makes someone an Admin or an Owner. |
| `channel staff NAME LEVEL` | Admins, Owners | Sets someone's level: `owner`, `admin`, `moderator` or `none`. `off` and `member` work in place of `none`. Admins choose only Moderators. |
| `channel listed on [DESCRIPTION]` | Owners | Puts a private channel on your server's public list, after asking, with a description of at most 200 characters if you type one. The server and everyone who sees the list learn the channel's name and the description. Typing it again changes the description. |
| `channel listed off` | Owners | Takes the channel off the public list. Requests to join it that wait are dropped. |
| `channel open` | Owners | Opens a channel that is on your server only to other servers, after asking: "Opening General to other servers moves it to #General@example.org. Old links stop working." It cannot be put back on one server only. |
| `channel delete` | Owners | Deletes it for everyone, after asking: its history and settings are deleted on the server, and this cannot be undone. |

Staff can interrupt someone who is talking. See [channels and
staff](channels-and-staff.md).

After a ban or a
`channel kick-and-change-key` in a private channel, the channel has
a new key and everyone's app joins it again. A message you write in those
seconds waits, for 10 seconds at most, and the program says "Waiting to
send to Lobby: the channel changed its key, and its people are joining
again." See [when a channel's key
changes](desktop-app.md#when-a-channels-key-changes).

#### Kick and change key

`channel kick NAME` removes someone, and the channel's server then
refuses the invite link that person joined with. The members' programs
cannot see that a link was used before, so after a kick alone the
channel's server is what keeps that person out.

`channel kick-and-change-key NAME`, for the Admins and Owners of a
private channel, kicks the person and then changes the channel's
key. The new key is encrypted for the members who are left, and every
invite link made for the old key stops working, for everyone. A kick
alone already keeps the person out: the members' programs remember it,
and take them back only with a link made after it. Use this when you
want every old link to stop working too.

It asks first: "Kick sam from Den and change the channel's key? sam is
removed and needs a new invite link to come back. The device of every
member changes to the new key, which takes a moment, and the invite links
made before stop working. Use this when you do not trust the server that
hosts the channel to keep sam out." It goes when you type `yes`. The name
is shown as you typed it.

It is refused in a public channel, for someone on the channel's staff
(take them off the staff first), and for someone at your level or above.
The messages are the same as in the desktop app: see [kick and change
key](desktop-app.md#kick-and-change-key).

#### Invite links to a private channel

A private channel takes a new member only with an invite link or an
invitation. Each holds the channel's key and a join ticket, both after
the number sign, which the program sends to no server when the link is
opened. The channel's server checks that the program holds the ticket
before it lets a new account in: the program signs with a key that only
the ticket gives. The server keeps a fingerprint of the ticket, who made
it, its label, when it ends and how many times it was used. It does not
know the channel's name or key, and is never sent the ticket.

`channel link create expires 1d uses 5 label Choir` answers with one
line: "Invite link to Den:", the link, and "It lasts 1 day and lets 5
people in." The link is shown once. `channel invite NAME` sends an
invitation with its own ticket, which lets one account in and lasts 30
days. A channel can have 100 open invite links at a time. You can make 20
links at once and 60 an hour after that, invite links and contact links
together. Past that the server says "You are making links too fast. Wait
a few minutes."

`channel link list` reads like "Den has 2 open invite links:" and then
"Link 12: made by kim@example.org, label Choir, ends in 6 days, 3 uses
left, used 2 times." for each. Invitations that nobody has answered yet
are listed with the label Invitation.

Once you are in the channel you do not need a ticket again while you
stay a member. A member who has not opened the channel for 365 days, who
left it, who was kicked from it, or who has no device left in it needs a
new link. A link lets you in once: the one you joined with before is
answered with "This invite link has been used up." The members' programs
take out whoever comes into the channel with no invite link to show,
unless the account already has a device there or is on the channel's
staff.

When a link does not let you in, the program says "This invite link has
expired.", "This invite link has been used up.", "This invite link no
longer works.", "This invite link is not complete, and lets nobody in."
or, for a guest pass, "This invite link did not check out: it does not
say what the channel's server has for it, or this device's clock is more
than 5 minutes off.", each followed by "Ask one of the Admins of Den for
a new one." When a channel's key changes, every invite link to it stops
working. The desktop app's guide has [the same in
full](desktop-app.md#invite-links-to-an-private-channel).

#### Guest passes and Listeners

`channel link create guest 1d uses 1` makes a guest pass: whoever joins
with it is a member for one day, counted from joining, and the program
adds "Whoever joins with it is a guest for 1 day." A guest pass lasts 30
days at most. Someone who opens the link is told "This link is a guest
pass: you are a member of Den for 1 day from when you join.", and their
program signs for the pass with the account's key. The guest is told
"Your guest pass for Den ends at 18:00." at joining and at each
connection, and `channel hear` and `channel info` say who is a guest and
until when. When the pass ends the channel's server removes the guest,
who is told "Your guest pass for Den ended. It stays in your channels,
with its history. To join again, ask one of its Admins for a new invite
link." The channel then gets a new key, at most once an hour, made by an
Admin's or Owner's program when it is connected. `channel keep-guest
NAME` makes a guest a member whose time does not end.

`channel link create listen-only` makes a link whose holder joins as a
Listener, and the program adds "Whoever joins with it only listens."
`channel listener NAME` makes a member a Listener, and
`channel listener NAME off` makes them a full member again. A Listener
hears and reads, and is told "You are a Listener in Den: you hear and
read there, and cannot talk, write or react." when they try to talk,
write, react or nudge. `guest` and `listen-only` can be used together,
and both come before `label`. Neither works on a public channel's link or
on a contact link. The desktop app's guide has [guest
passes](desktop-app.md#guest-passes) and
[Listeners](desktop-app.md#listeners) in full.

#### The public list and asking to join

Every server has a public list of channels: its public channels, and the
private channels their Owners put there. `channel browse` shows your
server's list, and `channel browse example.net` another server's. A list
shows at most 500 channels.

`channel ask General` asks the Admins and Owners of a listed private
channel to let you in. The program says "Asked to join General. Its
Admins see your address and that you asked. If one of them lets you in,
you get an invitation to it." The invitation then shows in
`channel invites`, and `channel invites join N` joins it. If an Admin or
Owner declines, the program says "Your request to join General was
declined." A request waits for 30 days, and you can ask again 24 hours
after an answer.

`channel listed on For the choir` asks "Listing Den shows its name and
description to the server and to everyone on its public list. Put it on
the list?" and lists the channel when you type `yes`. Only an Owner of
the channel can, on the channel's own server, and only where the server
lets that account list private channels. On a new server that means only
its staff. The channel stays private and encrypted.

When someone asks, the program says "Kim asks to join Den." to the
channel's Admins and Owners. `channel requests` lists who waits.
`channel requests let-in kim@example.org` sends an invitation, and
`channel requests decline kim@example.org` declines. The desktop app's
guide has [the same in
full](desktop-app.md#the-public-list-and-asking-to-join).

### contact

`contacts` and `ct` are short for `contact`.

| Command | What it does |
|---------|--------------|
| `contact add ADDRESS` | Adds a contact. They get a contact request. Someone on another server needs their whole address, as in `kim@example.net`; see [people on other servers](other-servers.md). |
| `contact remove [NAME]` | Removes one, after asking; your conversation is closed for both of you. |
| `contact words [NAME]` | Shows the safety words, in two rows, to compare with them. |
| `contact verify [NAME]`, `contact unverify [NAME]` | Marks the contact verified, or not. |
| `contact accept [NAME]` | Accepts their new keys. |
| `contact link` | Makes a contact link and shows it: "Contact link:", the link, and "It lasts 7 days and lets 1 person send you a contact request, whatever requests you take otherwise." Whoever holds the link can send you a contact request, whatever `invites-from` is set to. The link is shown once. `contact links` works in place of `contact link` in each of these commands, so `contact links` alone also makes a link. See [contact links](other-servers.md#contact-links). |
| `contact link create [expires TIME] [uses N] [label NOTE]` (or `contact link new`) | Makes a contact link with its own limits. `expires` (or `lasts`) takes a time of at most 366 days, as in `45m`, `1h`, `7d` or `2w`, or `never` (or `none`); `7d` to start with. `uses` takes a number from 1 to 100,000, or `unlimited` (or `any`); 1 to start with. `label` takes a note of at most 64 characters on one line, which the server can read; it comes last. What is outside these limits is refused as `channel link create` refuses it. With `guest` or `listen-only` it makes no link and says "A contact link makes nobody a guest or a Listener: those are for invite links to channels." |
| `contact link list` | Lists your open contact links, never a link itself. |
| `contact link revoke N`, `contact link revoke all` (or `contact link revoke everything`) | Revokes link N of that list, or every link after you type `yes`. The contacts you have stay. |
| `contact requests` (or `contact request`, `contact req`) | Lists contact requests, numbered. `contact requests list` does the same. |
| `contact requests accept N` | Accepts request N, so you can talk. `add N` and `yes N` work in place of `accept N`. |
| `contact requests decline N` | Declines request N. Declining does not tell them. `reject N` and `no N` work in place of `decline N`. |
| `contact report [NAME]` | Reports someone to your server's Admins: a contact, or anyone by their address. Without a name, the selected contact. No item goes with it: to show what they said, use `history report`. The app shows the report, and sends it only when you type `yes`. See [reporting](reporting.md). |
| `contact hear [NAME]` | Says who can hear your conversation with them. Anyone besides the two of you is a warning. |
| `contact mute [NAME]`, `contact unmute [NAME]` | Mute notifications, or unmute them: their messages and nudges make no sound and are not printed as they arrive. |
| `contact voice off [NAME]`, `contact voice on [NAME]` | Mute voice for them everywhere, channels included, or unmute it. Their talking is not announced while muted. `contact voice mute` and `contact voice muted`, and `contact voice unmute` and `contact voice heard`, work too. |
| `contact read on`, `off` or `default` `[NAME]` | Reads their messages aloud as they arrive, or not; `default` follows the app's own setting, and is what a contact starts with. `yes` and `no` work in place of `on` and `off`, and `app` and `auto` in place of `default`. |
| `contact volume PERCENT [NAME]` | How loud they play on every device of your account, 0 to 200, or `default` for 100: when they talk to you, and in every channel. `normal` and `reset` work in place of `default`, and the number may end in `%`. |
| `contact volume here PERCENT [NAME]` | This computer's own volume for them, counted instead of the account's. |
| `contact volume here account [NAME]` | Follows the account's volume again. `same` and `off` work in place of `account`. |
| `contact pin [NAME]`, `contact unpin [NAME]` | Keeps them at the top of the lists, or not, on every device of your account. |
| `contact pin here [NAME]`, `contact unpin here [NAME]` | The same on this computer only. |
| `contact pin here account [NAME]` | Follows the account's pin again. `same` works in place of `account`. |
| `contact keep [NAME] none`, `day`, `week`, `month` or `all` | Sets how long the server keeps your conversation's messages and voice messages for whichever of you is away; the shorter of your two choices counts. Days of messages and hours of voice, as in `contact keep Sam 7 24`, also work. |

Requests and blocking have commands of their own, without `contact` in
front:

| Command | What it does |
|---------|--------------|
| `requests` (or `request`, `req`) | Lists contact requests and channel invites in one numbered list. `requests list` does the same. |
| `requests accept N` | Accepts or joins request N. `add N`, `join N` and `yes N` work in place of `accept N`. |
| `requests decline N` | Declines request N. `reject N` and `no N` work in place of `decline N`. |
| `requests block N`, `requests block N server` | Blocks the sender of request N, or everyone on their server. `everyone` and `domain` work in place of `server`. |
| `block ADDRESS`, `block @DOMAIN` | Stops contact requests and channel invites from a person, or from everyone on a server. With `@DOMAIN`, what the people on that server say or write in any channel or conversation is also not played, shown or kept on your devices. `contact block` does the same. See [blocking](other-servers.md#blocking). |
| `unblock ADDRESS`, `unblock @DOMAIN` | Removes the block. `contact unblock` does the same. |
| `blocked` (or `block` alone) | Says whom you block. `contact blocked` does the same. |

Those you block or decline are not told.

Removing Echo asks "Remove echo, the test contact? Adding a contact named
echo brings it back." The lists' order is set with `sort` (`added`,
`name`, `online` or `recent`) on every device, as `settings set sort`
does, or `sort here NAME` on this computer only; `sort here account`
follows the account's order again. `sort` alone, or `sort here`, says
which is in force. `sort unread on` puts the conversations with anything
unread or missed first, after the pinned ones, and `sort unread off`
stops that; `list unread` lists only those, with their usual numbers. See [verifying
contacts](keys-and-devices.md#verifying-contacts).

### history

See [messages, nudges and history](#messages-nudges-and-history).

### account

`acct` is short for `account`.

| Command | What it does |
|---------|--------------|
| `account devices` | Lists your logged-in devices, numbered. |
| `account logout-device N` (or `account forget-device N`, `account forget N`) | Logs out device N, after asking. |
| `account delete` | Reviews your channels. Finish any required handovers or deletions, then ask again for the final question. |
| `account confirm N`, `account cancel` | Confirms the numbered review for deletion or a key change, or cancels the review. A handover or channel deletion already completed stays in effect. |
| `account password` (or `account passwd`) | Changes your password, asking for the current one and the new one twice, without showing them. Your other devices are logged out, and it says "Password changed. Your other devices are logged out." |
| `account paste` | Asks for a Hermod link without showing it, and opens it: a channel link joins the channel; a contact link asks whether to send a contact request; a login link or invite link says what it is for. |
| `account link CODE` | Links a new device that shows that code. |
| `account recovery` | Creates a new recovery key, after asking. The old one stops working. |
| `account recover` | Restores your keys on a device not linked yet. In `hermod-cli`, it asks for your recovery key's twelve words without showing them; `account recover WORDS` takes them on the line, and the line is not kept to bring back with Up. |
| `account startover` | Makes new keys on a device not linked yet, after asking. Your other devices must be linked again, and your saved contacts and channels are lost. |
| `account changekeys` | Makes new keys and logs out every other device, after asking. Your lists are kept. |
| `account login` | Logs in again after a disconnect. |
| `account logout` | Forgets this computer's login and keys, after asking. |
| `account reports` (or `account report`, `account reports list`) | Lists the reports your server holds from you, numbered, newest first. |
| `account reports withdraw N` | Takes back report N of that list, after asking, if no staff member has resolved it. What it held is deleted from your server. |
| `account reports drafts` | Lists the reports that were not sent, which this computer keeps, numbered, oldest first. See [report drafts](reporting.md#report-drafts). |
| `account reports draft N` | Shows the report of draft N as it goes, and sends it after you type `yes`. |
| `account reports draft delete N` | Deletes draft N from this computer, after asking. |
| `account security` | Shows your two-step verification: the authenticator app, passkeys and backup codes left. |
| `account totp on` | Sets up an authenticator app: it shows a setup key and a setup link. |
| `account totp confirm CODE` | Finishes setting it up, with the code the app shows. Until then nothing changes. |
| `account totp off CODE` | Turns the authenticator app off, with a code from it or a backup code. |
| `account backup-codes CODE` | Creates new backup codes, with a code from the authenticator app or a backup code. The new codes replace the old ones. |
| `account passkeys` | Lists your passkeys, numbered. Passkeys are added on the account web page. |
| `account passkey remove N` | Removes passkey N, after asking. |
| `account code CODE` | Answers a login that asks for a code. |
| `account approve CODE` | Logs in a browser whose login page shows that code. |
| `account signup` | Only from the shell, as `hermod-cli account signup` (see [logging in](#logging-in)). Typed on the input line, it says "To sign up for another account, quit, then run hermod-cli account signup." |

See [keys and devices](keys-and-devices.md) and
[reporting](reporting.md#the-reports-you-sent).

### server

`admin` is short for `server`, as in `admin approve NAME`. Anyone may use
these; the invite commands only if the server lets members invite.
`server invites` works in place of `server invite` in each of them.

| Command | What it does |
|---------|--------------|
| `server invite create [PEOPLE] [DAYS]` (or `server invite new`, `server invite make`) | Creates an invite that lets someone sign up even when sign-ups are closed, and shows its link and code this once. Only Admins may create one for more than one person, as in `server invite create 5 30`. |
| `server invite list` (or `server invite`) | Lists unused invites. |
| `server invite revoke ID` (or `server invite withdraw ID`, `server invite remove ID`) | Revokes one. |
| `server motd` | Says the server's message of the day again. |
| `server about [DOMAIN]` | Says what your server, or the server for DOMAIN or an address, says about itself, one line each: its name, description, who can sign up, languages, location, contact, how to reach the staff, the number of accounts and blocked servers if it publishes them, its pages and its version. Lines it leaves out are not shown. |

The server's staff are its Moderators, Admins and Owners. Each role may
do what the roles below it may; `help` lists what yours allows. At login,
staff are told their role, such as "You are a server Admin: type server
for its accounts, sign-ups and reports, and help for the staff
commands."

| Command | Who | What it does |
|---------|-----|--------------|
| `server` (or `server reports`, `server show`, `server info`) | Moderators | Shows what your role lets you see: the reports waiting, numbered, for everyone on the staff; also the settings, sign-up requests, bot requests, accounts and blocked channel names for Admins and Owners. New reports and requests are announced as they arrive. What a report holds is what its reporter copied, not proof. |
| `server report N` | Moderators | Reads report N in full: who reported whom, what happened, the items the reporter chose, and their note. |
| `server resolve N acted`, `server resolve N no-action`, `server resolve N false` | Moderators | Resolves report N: you acted on it, you looked and did nothing, or it was false, which counts against its reporter. The reporter is told that it was looked at, never which. |
| `server delete-report N` | Moderators | Deletes report N and what it holds, after asking. Its reporter is not told. |
| `server forward N` | Moderators | Passes report N on to the Admins of the other server it concerns, if the reporter allowed that. It says what happened, as in "Passed report 4 on to example.net, without the reporter's name and without their note." See [reporting](reporting.md#for-server-staff). |
| `server channels` | Moderators | Lists hosted public channels, their Owners, counts, limits and suspensions. Refresh before acting again. |
| `server delete CHANNEL` | Moderators | Deletes a channel for everyone, after asking: its history and settings are deleted, and this cannot be undone. |
| `server case-suspend N REASON` | Moderators | After reading a verified report, suspend its channel for everyone. |
| `server case-lift N` | Moderators | Reopen the same report to lift its suspension. |
| `server case-delete N` | Moderators | Delete the reported channel and its stored history permanently, after confirmation. |
| `server channel-suspend CHANNEL [because REASON]` | Moderators | Suspends a channel, after asking: everyone in it is put out, and nobody can open it until the suspension is lifted. Nothing in it is deleted. The reason is for the record, as in `server channel-suspend Lobby because spam`. See [suspending a channel](reporting.md#suspending-a-channel). |
| `server channel-unsuspend CHANNEL` | Moderators | Lifts the suspension. |
| `server warn NAME TEXT` | Moderators | Sends an account a warning from the Admins, which its apps show once. See [acting on an account](reporting.md#acting-on-an-account). |
| `server restrict NAME [REASON]`, `server unrestrict NAME` | Moderators | Keeps an account out of public channels, after asking, or lets it back in. The reason is for the server's record. A full address on another server keeps that account out of this server's public channels. |
| `server approve NAME`, `server reject NAME` | Admins | Answers a sign-up request. |
| `server approve-bot NAME`, `server reject-bot NAME` | Admins | Answers a request for the bot label, after reading what the bot does; `reject-bot` also removes the bot label. |
| `server close-account NAME`, `server confirm-closure N` | Admins | Reviews the named account and asks before closing it permanently. Check the account name and use the number in the current review. Private channels pass to an eligible, accepted successor or close. If the account is suspended, they all close. |
| `server disable NAME`, `server enable NAME` | Admins | Disables or enables an account. |
| `server suspend NAME TIME [REASON]`, `server unsuspend NAME` | Admins | Keeps an account from logging in for a time, after asking, as in `server suspend Sam 7d Spam.`, or ends that early. TIME is from one minute to five years: `30m`, `12h`, `7d`, `2w`. The person is told until when, and the reason. |
| `server local NAME`, `server federated NAME` | Admins | Makes an account local to this server, after asking, or lets it reach other servers again. Other servers are told nothing about a local account, it reaches no other server, and the person cannot change it back. See [an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server). |
| `server announce TEXT` | Admins | Sends an announcement to everyone. |
| `server motd TEXT`, `server motd off` | Admins | Sets or clears the message of the day. |
| `server block NAME`, `server unblock NAME` | Admins | Stops anyone creating a public channel by that name, or allows it again. A channel that has it already stays until deleted. |
| `server signups closed`, `approval` or `open` | Owners | Sets who can sign up. |
| `server set NAME VALUE` | Owners | Changes one of the server's settings (below). |
| `server restart 5m [REASON]` | Owners | Restarts the server in five minutes (or `1h30m`, `90s`; a bare number is minutes), warning everyone now and as it gets closer. The reason is optional. |
| `server restart off` (or `cancel`) | Owners | Cancels the planned restart; everyone is told. |
| `server talk-limit 90s` | Owners | Sets the talk time limit for the whole server (or `2m`; a bare number is seconds), up to `10m`. Channels can set a shorter one. |
| `server pair [MINUTES]` | Owners | Makes a pairing ticket and prints it, this once, on a line that starts "Pairing ticket:". Two servers that have federation on use one to put each other on their allow lists. The ticket lasts 30 minutes, or the number of minutes you give, from 1 to 1440. Give it to the other server's operator in a way you trust: they run `hermod-server federation pair use` there and enter it. It pairs one server. Your device makes the ticket, and the server keeps only its hash. |
| `server staff NAME moderator`, `admin` or `none` | Owners | Chooses the server's staff. `off` works in place of `none`. `server make-admin NAME` and `server remove-admin NAME` are short for `admin` and `none`. Owners are made on the server itself, and no Owner's role changes from here. |

In place of NAME, `server warn`, `suspend`, `unsuspend`, `restrict` and
`unrestrict` take `#N` for whoever report N is about.

`server set` takes these names:

- `name`: the server's name, shown when people log in; `off` for none.
- `description`: a sentence or two, at most 300 characters, shown on the
  web pages and before people sign up; `off` for none.
- `accent` and `accent-dark`: the color of links and buttons on the
  server's web pages in the light and dark themes, in any CSS form, such
  as `#1d4ed8`; `off` for Hermod's. The server refuses a color with less
  than 4.5 to 1 contrast against that theme's background, and says which
  one it failed against.
- `signups`: `closed`, `approval` or `open`.
- `talk-limit`: the talk time limit, as in `90s`, `2m` or `60`.
- `voice-quality` (or `quality`): the highest voice quality anyone talks
  at on the server: `minimal`, `ultra-low`, `very-low`, `low`, `medium`,
  `standard`, `high` (the default) or `uhq`. Channels and people choose
  within it. Everyone in a conversation there hears "The highest voice
  quality on example.org is now low."
- `voice-packets` (or `packets`): the shortest voice packets anyone sends
  on the server: `10`, which is the default, `20` or `40`. Longer packets
  are heard later and take less data, for the talker and for each person
  listening: with `20`, 10 ms later and about 44 kbit/s less at standard
  and at High and UHQ. With `40`, standard quality goes in 40 ms packets and
  High and UHQ in 20 ms ones. Everyone in a conversation there hears "The
  shortest voice packets on example.org are now 20 ms."
- `text-days`, `text-count`, `voice-hours` and `voice-count`: the history
  the server keeps.
- `member-invites`: `on` or `off` (or `yes` or `no`).
- `invite-days` and `invites-per-member`.
- `announcement-days`: how long announcements are kept for people who are
  offline.
- `refresh-hours`: hours between fresh keys for conversations where
  something was said, 4 to 168; 24 on a new server.
- `idle-days`: days a device may stay away before it is taken out of the
  conversations it is in, 30 to 365; 90 on a new server. It comes back
  by itself when it is used again.
- `public-channels` controls private listings. `private-channels` controls
  private creation. Both take
  `everyone`; `staff`, the server's Moderators, Admins and Owners;
  `admins`, its Admins and Owners only; or `nobody`.
- Only server Admins and Owners create public channels. A channel keeps its kind.
- `private-channels-per-account`: the most private channels one
  account can have, 25 on a new server.
- `public-members-per-channel`: the most members of a public channel,
  1,000 on a new server.
- `private-members-per-channel`: the most members of a private
  channel, 100 on a new server.
- `auto-join`: public channels everyone joins once, separated by commas,
  or `none`, which is the default.

Each of the four limits on channels and members is 0 for no limit.
Use a public name from `server channels`. For a private channel,
open a verified report with `server report N`. The server records
each read. Keeping less history deletes, within a minute,
what is older or over the new limits. See [channels and
staff](channels-and-staff.md) and [reporting](reporting.md#for-server-staff).

### settings

`setting` and `set` are short for `settings`, so `set set sort name` is
`settings set sort name`.

| Command | What it does |
|---------|--------------|
| `settings list` (or `settings`, `settings ls`, `settings show`) | Shows settings on this device. In `hermod-tui`, it opens the settings pane. |
| `account settings` | Shows settings that apply to your account on every device. |
| `settings get NAME` | Says one setting's value. |
| `settings set NAME VALUE` | Changes it, as in `settings set display-name Sam Jones` or `settings set say-listeners off`. |
| `settings report FILE` | Saves a diagnostic report to that file, to attach to a bug report: a zip file with the version, the system, this computer's settings, the log level, the last two log files and the newest crash report. Nothing is sent anywhere. |

Every setting, with its default, is in [settings](settings.md).

### audio

| Command | What it does |
|---------|--------------|
| `audio` (or `audio show`) | Says the microphone and speakers in use, and whether you are deafened. |
| `audio devices` (or `audio list`) | Lists the microphones and speakers there are, numbered. |
| `audio microphone N`, `audio speakers N` | Uses that one, by number, by part of its name, or `default` for the system's default. Hermod uses the system's default until you choose. They change at once. `audio mic` and `audio input` work in place of `audio microphone`, and `audio speaker` and `audio output` in place of `audio speakers`. |
| `audio deafen` (or `audio deaf`) | Deafens you, so nobody's voice plays, or hears everyone again. `audio deafen on` and `audio deafen off` go one way only; `audio undeafen` is `audio deafen off`. Who is talking is still announced. You are not deafened to start with. |
| `audio voice-activity` | Turns voice activity on or off: talking starts when the app hears your voice and stops when you go quiet. `audio voice-activity on` and `audio voice-activity off` go one way only. Off to start with. See [voice activity](settings.md#voice-activity). |

These hold for every Hermod app on this computer, and deafening stays on
when Hermod starts again. See [audio on this
computer](settings.md#audio-on-this-computer).

### sounds

| Command | What it does |
|---------|--------------|
| `sounds` (or `sound`) | Says the sounds in use and their volume, and lists the sound packs. |
| `sounds NAME` | Uses a sound pack. |
| `sounds built-in` | Goes back to the built-in sounds. |
| `sounds style` | Lists the styles of built-in sounds. |
| `sounds style NAME` | Changes the built-in sounds to that style. |
| `sounds new NAME` | Creates a pack from the built-in sounds, to change, and uses it. |
| `sounds play` | Plays every sound, one after another. |
| `sounds show` | Lists each sound, numbered, on or off. |
| `sounds play N` | Plays one. |
| `sounds off N`, `sounds on N` | Turns one off and on. |
| `sounds off`, `sounds on` | Turns every sound off and on. |
| `sounds set N FILE` | Gives it your own file. |
| `sounds reset N` | Puts the built-in one back. |
| `sounds volume PERCENT` | How loud sounds play, 0 to 100, or `default`; 50 to start with. It plays one at the new volume. |

See [sounds](sounds.md) and [making sound packs](making-sound-packs.md).

## Questions and secrets

A command that asks first, such as `contact remove`, ends its question
with "Type yes to go ahead". Type `yes` to go ahead; anything else says
"Nothing changed."

Secrets never show and are never kept to bring back with Up:

- In `hermod-cli`, `account password` and `account paste` ask on their
  own prompts, without showing what you type.
- In `hermod-tui`, they ask on the command line itself, which shows
  stars until they are answered; Escape leaves them.
- A login link or invite link typed or pasted on the input line shows as
  stars, and is opened as `account paste` opens it. A channel link pasted
  there joins the channel.
- A contact link pasted on the input line, or given to `account paste`,
  is asked about first: "This is a contact link for kim@example.org. Send
  them a contact request?" Type `yes` to send it.
- `account recover` followed by your recovery key's words is not kept
  either.

## When the connection drops

If the connection drops or the server restarts, you stay logged in.
Hermod says "Connection lost. Reconnecting." once, with a sound, and
tries again by itself: after 1 second, then 2, 4 and so on up to every 30
seconds. When it is back it says "Reconnected.", and you are in your
channels again. Meanwhile talking and anything else that needs the server
answers "Not connected. Reconnecting.". In `hermod-tui`, the status line
shows "Not connected, reconnecting as" your address.

A login the server refuses is not tried again: the session ends and says
why, then what to do, such as "Type account login to try again with your
password, or quit." (in `hermod-tui`, "or press F10 to quit."). When the
session ends for another reason, it says "Type account login to connect
again, or quit.". `account login` connects again.

If Hermod closed unexpectedly the last time, it says "Hermod closed
unexpectedly last time. A crash report is in the log folder." once when it
starts, with the folder.

## One-shot commands

Any command can follow the program's name instead. It then controls the
Hermod already running here (the daemon, `hermod-tui`, another
`hermod-cli` or the desktop app), prints only what answers it, and
exits.

```sh
hermod-cli talk Lobby
hermod-cli stop
hermod-cli go Lobby
hermod-cli talk on
hermod-cli talk off
hermod-cli talk status
hermod-cli msg Sam: running late
hermod-cli status away at lunch
hermod-cli --yes contact remove sam@example.org
hermod-cli account devices
hermod-cli server invite list
```

- `hermod-cli talk Lobby` says "Talking to Lobby. hermod-cli stop stops
  talking."; `hermod-cli talk on` says "Talking to Lobby. hermod-cli talk
  off stops talking."
- `hermod-cli go NAME` selects a conversation in the program running
  Hermod, where `talk on` and key bindings then talk.
- A command that asks first says its question and "Add --yes to go
  ahead."; with `--yes`, it goes ahead.
- `hermod-cli help` lists every command, staff commands included, even
  when Hermod is not running.
- `hermod-cli sounds ...` changes the sounds for every Hermod app on this
  computer, and says "Hermod uses the new sounds once it starts again."
- `hermod-cli account paste` asks for the link without showing it, and
  needs a terminal.

When no Hermod is running, it says "Hermod is not running here. Start it
with hermod-cli daemon, or systemctl --user start hermod.service, or run
hermod-cli on its own to log in."

It ends with exit status 1 if it could not: Hermod is not running or not
connected, the command was wrong or asked a question without `--yes`,
`talk` could not start ("Could not start talking."), or the command is
one only the program running Hermod may do. A refusal the server gives
in words is printed, but does not change the exit status.

These are never taken as one-shot commands:

- `talk` alone, `quit`, and `history reply`, `original`, `react`,
  `report`, `delete` and `play`, which count in a history shown before;
- recovery key words, login links, invite links, contact links and links
  to private channels, because the shell's history and other programs
  would see them. For a contact link or a link to a private channel,
  it says "A contact link or a link to a private channel carries a
  ticket, and on the command line the shell's history and other programs
  can see it. Start hermod-cli, type account paste, and paste it when
  asked, where it is not shown.";
- linking a device, new keys, recovery, changing the password, logging
  out a device, logging in and logging out, which are done in the program
  running Hermod.

## Talking with your desktop's keys

A key your desktop binds can run one-shot commands, so it talks from any
app. Under Wayland this is the way to talk when the desktop app's global
push-to-talk key is not available (see [the desktop app](desktop-app.md)).
Bind `hermod-cli talk on` to the key going down and
`hermod-cli talk off` to it coming up, to hold it to talk; or
`hermod-cli talk toggle` alone, to press once to start and again to
stop. `hermod-cli talk reply` answers whoever talked last.

In sway, in its configuration file:

```text
bindsym --no-repeat Control+Mod1+t exec hermod-cli talk on
bindsym --release Control+Mod1+t exec hermod-cli talk off
```

In Hyprland, `bind` runs on the press and `bindr` on the release:

```text
bind = CTRL ALT, T, exec, hermod-cli talk on
bindr = CTRL ALT, T, exec, hermod-cli talk off
```

Desktops whose keyboard settings run a command only on the press, such as
KDE Plasma and GNOME, take `hermod-cli talk toggle`. Talking goes to the
conversation selected in the program running Hermod, or in reply mode
to whoever talked last.

## Running in the background

```sh
hermod-cli daemon
hermod-cli daemon kim@example.org
```

The daemon runs Hermod with no terminal or desktop. It logs in with the
saved login of the address given, after `daemon` or with `--address`, or
of the last address used (log in once with `hermod-cli login` first;
started from a terminal with no saved login, it asks for the password).
It serves the control socket, prints what happens ("Connecting as
ADDRESS...", "Connected as ADDRESS."), and keeps trying for as long as it
runs: when the server cannot be reached as it starts (the network may not
be up yet), when the connection drops, when the server restarts, and when
the server refuses it for now (too many attempts, a server error). It
waits 1 second, then 2, 4 and so on up to every 30 seconds. Control+C or
SIGTERM stops it.

It ends with exit status 3, and tells the program that started it why,
when starting it again would not help:

- it has no login: "Hermod in the background has no login yet. Log in
  once with hermod-cli login name@example.org; Hermod in the background
  uses that login when it next starts.";
- the login is no longer valid, and is forgotten: "The server refused the
  login for ADDRESS: it is no longer valid. Log in again with hermod-cli
  login ADDRESS; Hermod in the background uses that login when it next
  starts.";
- the server refused the account, as when it is disabled or waits for
  approval: the login is kept, and it says to start Hermod again once
  that is sorted out;
- another Hermod already serves the control socket: it says "Hermod is
  already running here:" and why.

### As a systemd user service

`crates/hermod-cli/systemd` has a user service and socket for it. The
Arch packages install them to `/usr/lib/systemd/user`; otherwise copy
`hermod.service` and `hermod.socket` to `~/.config/systemd/user/`. If
`hermod-cli` is not in `/usr/bin` or `/usr/local/bin`, change
`ExecStart` in your copy of `hermod.service` to its full path, such as
`%h/.cargo/bin/hermod-cli daemon`.

Nothing is enabled for you. As your own user, not root:

```sh
hermod-cli login kim@example.org
systemctl --user daemon-reload
systemctl --user enable --now hermod.socket
```

Hermod then starts the first time anything uses the socket, such as
`hermod-cli talk Lobby`. To start it whenever you log in, enable the
service too:

```sh
systemctl --user enable hermod.service
```

The service is restarted 10 seconds after a failure, but not after exit
status 3: log in again with `hermod-cli login`, and the next use of the
socket starts it. To stop Hermod and keep it stopped, stop the socket
too, or the next program to use the socket starts it again:

```sh
systemctl --user stop hermod.socket hermod.service
```

User services stop when you log out. To keep Hermod running while you
are not logged in, turn on lingering for your user, if you want that:

```sh
loginctl enable-linger
```

Follow its output with `journalctl --user -u hermod -f`.

### Controlling the background Hermod

While the daemon runs, `hermod-cli` on its own, `hermod-tui` without
an address, and one-shot commands all control it through the control
socket. Linking devices, new keys, recovery, changing the password and
logging out other devices cannot be done that way: stop the background
Hermod (`systemctl --user stop hermod.socket hermod.service`), then
run `hermod-cli` on its own, or `hermod-tui`, to do them. Logging out
is done the same way, with `account logout`.

The same holds whenever a terminal program controls a Hermod running
elsewhere, the desktop app included. These are refused, with a message
that they are done in the program running Hermod: two-step
verification (`account code` included), `contact verify`, `contact
unverify`, `contact accept`, `channel verify`, `channel unverify` and
`channel accept`.
`server invite create` shows the new invite's link and code only in the
terminal program that asked for it.

## Email

Use `hermod-cli account forgot-password kim@example.org` or press **F4** on the text login screen after entering your Hermod address. Type the email address and codes at the hidden prompts. During sign-up, type `agree` to accept the displayed rules. On either code prompt press Enter with no digits for **Send again**.

On a narrow terminal the TUI wraps the hidden prompt above your masked input. In the interactive terminal running Hermod, use `account email` to check verification and pending requests. Use `account email change`, then `account email verify`, or `account email remove`. To cancel, use `account email stop reset` or `account email stop deletion`. Only a reset can be approved early with `account email approve`.

Owners can inspect `server email`, send a test with `server email test`, and set `server email require on`, `server email reset on`, `server email wait 3600`, `server email limit 1` or `server rules Be kind.`. Use `off` to turn off a switch or clear the rules.

## Web links

The app reads shared HTTPS links without opening the page. When the
server does not publish its web pages, it creates app links instead.
Login links always use `hermod://`.

A private channel offers both forms. **Copy web link** is first.
Whoever runs your server could change the page and use this link to join.
To avoid that, use **Copy app link** and paste it into Hermod.
Keep invitations, contact tickets and private links off the shell command line.\n