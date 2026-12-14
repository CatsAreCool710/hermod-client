# The terminal client

`hermod-cli` is Hermod for a Linux console or terminal. It prints
everything as plain lines, so a console or terminal screen reader reads it
as it comes, and takes commands on one input line. It runs on Linux only;
on Windows, use the desktop app.

It can be used three ways:

- **interactively**, typing commands and talking with F1;
- **as one-shot commands** from a shell or script, such as
  `hermod-cli talk Lobby`, which control the Hermod that is already
  running, then exit;
- **in the background**, with `hermod-cli daemon`, as a systemd user
  service, for scripts and other terminals.

The terminal UI, `hermod-tui`, takes the same commands; see
[the terminal UI](tui.md).

## Starting it

```sh
hermod-cli
hermod-cli kim@example.org
hermod-cli login kim@example.org
```

- `hermod-cli` on its own controls the Hermod already running on this
  computer (the daemon, the terminal UI, another `hermod-cli` or the
  desktop app), through the control socket, with no login of its own. It
  opens its input line once that Hermod says it is connected, and throws
  away what was typed before. If no Hermod is running, it logs in itself
  with the saved login, or asks for one.
- `hermod-cli ADDRESS` logs in itself as that address.
- `hermod-cli login [ADDRESS]` always logs in itself, with the password
  (or a link, or the browser), and saves the login (the background
  service uses it too). If Hermod is already running in the background,
  the login is saved for it and `hermod-cli login` exits: restart the background Hermod if it was
  logged in before. Otherwise it stays as the interactive client.

### Options

Options go before the command.

| Option | Meaning |
|--------|---------|
| `-a`, `--address ADDRESS` | Your address. Without one, the last address used. |
| `-s`, `--server SERVER` | The server, if it cannot be found from the address's domain: a host, `host:port`, or a `ws://` or `wss://` URL. See [your address and the server](logging-in.md#your-address-and-the-server). |
| `--no-remember` | Do not stay logged in on this computer. |
| `-b`, `--browser` | Log in by approving the app on the server's web page, with a short code, instead of typing your password here. |
| `-y`, `--yes` | Answer yes to a one-shot command's question, such as removing a contact. |
| `--audio-driver DRIVER` | The sound system OpenAL uses: `pipewire`, `pulse`, `alsa` or `oss`. Without it, OpenAL uses the first that works. Also `HERMOD_AUDIO_DRIVER`. |
| `-h`, `--help` | Help. |
| `-V`, `--version` | The version. `--version` adds the build. |

## Logging in

```sh
hermod-cli login kim@example.org
hermod-cli login --link
hermod-cli --browser login kim@example.org
hermod-cli account signup kim@example.org
hermod-cli account signup --invite
```

- `login` asks for the password without showing it, then saves the login:
  in the system keyring, or where there is none, in a file only you can
  read (`~/.local/share/hermod/tokens/`). `--no-remember` saves nothing.
- `login --link` asks you to paste a login link from the account web page,
  without showing it. It also takes an invite link, which opens sign-up,
  or a channel link, joined once you are logged in. A link works like a
  password, so it is never taken on the command line.
- `--browser` prints a web address and a short code. Open the address in
  any browser, on a phone if you like, log in there with your password or
  a passkey, and type the code; `hermod-cli` logs in by itself once you
  approve it. The code works for 15 minutes; Control+C cancels.
- `account signup [ADDRESS]` (or `account sign-up`) creates a new account, then logs in and
  saves the login. It asks for the address if not given, the password twice
  (not shown), and a note for the server's Admins. If the account must
  wait for approval, it says so and exits; log in once it is approved. With
  `--invite` it first asks for an invite code or link, without showing
  it. An invite link names its server, so a bare name will do
  for the address. `account signup` also takes `--address` (or `-a`),
  `--server` (or `-s`) and `--no-remember`.

If your account has two-step verification on, it asks for a code after
the password. Wherever it asks for your address, you may paste a Hermod link
instead. More in [logging in](logging-in.md).

## Keys

| Key | Action |
|-----|--------|
| F1, or Enter on an empty line | Start talking to the selected conversation; press again to stop. |
| F10 or Control+D | Quit. |
| Up and Down | Bring back commands typed before. |

Terminals do not report a key being let go, so talking is a toggle.

## Selecting a conversation

- `list` (or `l`, `ls`) numbers the conversations: channels first, then
  contacts. It starts on Echo, the test contact, which plays back what
  you said.
- `go NAME` or `go NUMBER` (or `g`) selects one; a name can be shortened if only
  one conversation starts that way.
- `talk NAME` selects one and starts talking; `stop` stops. For a
  conversation called on, off, start, stop or the like, `talk to NAME`.
  `t` is short for `talk`, and `s` for `stop`.

Every command that acts on a conversation acts on the selected one unless
you name another.

The selected conversation is shared: selecting one here selects it in the
desktop app or terminal UI running Hermod, and the other way round.

## Talk commands

| Command | What it does |
|---------|--------------|
| `talk on` (or `talk start`) | Starts talking where talking goes (see `talk mode`). |
| `talk off` (or `talk stop`) | Stops talking, whoever started it. |
| `talk toggle` | Stops talking if you are talking, else as `talk on`. |
| `talk reply` | Talks to whoever talked to you last. |
| `talk mode selected` (or `talk mode chosen`) | Talking goes to the selected conversation (the default). |
| `talk mode reply` (or `talk mode last`, `talk mode last-heard`) | Talking goes to whoever talked to you last; the selected conversation until someone has. **Talk > Reply mode: the push-to-talk key talks to whoever talked last** in the desktop app is the same setting. |
| `talk status` | Says whether you are talking, and where talking goes. `talk mode` alone says the same. |

`talk status` prints one `name: value` line each, for people and scripts
alike:

```text
connected: yes
talking: no
mode: selected
selected: Lobby
last heard: kim@example.org
```

`talking` is the conversation being talked to, or `no`; `selected` and
`last heard` are `none` when there is none. A sixth line, `held: Den`,
is there only while the push-to-talk key is on a channel because you
scan or talk back to the last channel heard.

## Everyday commands

| Command | What it does |
|---------|--------------|
| `msg TEXT` (or `m TEXT`) | Writes a message to the selected conversation. |
| `msg NAME: TEXT` | Writes to another. NAME is a conversation's whole name, or a contact's without the server. |
| `nudge [NAME]` | Gets a contact's attention; a channel's staff can nudge the whole channel. |
| `play [NAME]` | Plays a conversation's missed voice messages, one after another. |
| `play again` | Replays the last one played. |
| `play stop` | Stops playing. |
| `missed` | Says which conversations have missed voice messages. |
| `solo [NAME]` | Hears only that contact; `solo off` hears everyone again. Solo is for contacts: for a channel, use `channel disconnect` or `channel voice off`. |
| `listen all`, `listen one`, `listen scan` | Chooses how you listen to your channels: all connected channels (the default), only the selected channel live, or the channels of the scan list one voice at a time. `listen` alone says how you listen, and so do `listen show` and `listen status`. `listening` works in place of `listen`. See [listening to channels](settings.md#listening-to-channels-all-one-at-a-time-or-scan). |
| `listen talkback on`, `listen talkback off` | Talk back to the last channel heard, off by default: while you listen to all channels, the push-to-talk key talks to the channel a voice came from for the hold time. `listen talk-back` works in place of `listen talkback`. |
| `scan add [CHANNEL]`, `scan remove [CHANNEL]` | Puts a channel on the scan list, or takes it off. Without a name they act on the selected channel. `scan rm` is short for `scan remove`. |
| `scan priority CHANNEL`, `scan priority off` (or `scan priority none`) | Sets the channel whose voice cuts in while you scan, or none. |
| `scan hold SECONDS` | Sets the hold time, 0 to 30. It is 4 to start with. |
| `scan announce speech` (or `scan announce name`), `scan announce sound`, `scan announce off` (or `scan announce none`) | Chooses how a move of the push-to-talk key to another channel is announced: its name said (the default), a short sound, or nothing. |
| `scan on`, `scan off`, `scan` (or `scan list`, `scan show`) | `scan on` is `listen scan`; `scan off` is `listen all`; `scan` alone says how you listen. |
| `status available`, `away`, `busy` or `invisible` `[MESSAGE]` | Sets your status, with a message if you like. Without a message, the status message is cleared. `online` and `here` work in place of `available`, `dnd` in place of `busy`, and `hidden` and `offline` in place of `invisible`. `back` is `status available`. Invisible shows you offline to your contacts; the server still knows you are connected, and members of your conversations still see you in them. |
| `help` (or `h`, `?`) | Lists the commands. Staff commands show only to those whose role on the server, or level on a channel's staff, lets them use them. |
| `log off`, `normal`, `detailed` or `everything` | Sets the diagnostic log's level. `everything` lasts until Hermod next starts, and `trace` works in place of it. See [logs](troubleshooting.md#logs). |
| `quit` (or `exit`, `q`) | Quits. |

Your display name, the other settings, and who can hear each
conversation are covered in [settings, profiles and who can
hear](settings.md).

## Messages, nudges and history

Incoming messages print as lines, such as `Kim in General: on my way`,
with a sound. Nudges, announcements from the server's Admins, and the
message of the day print the same way. The message of the day prints at
login only if it changed since this computer last showed it, and when it
changes while you are logged in; `server motd` shows it again.

Each computer keeps its own history of each conversation: messages, and
voice messages heard, sent or missed, encrypted with a key only it has.

| Command | What it does |
|---------|--------------|
| `history [NAME]` (or `history show [NAME]`) | Shows a conversation's history on this computer, each item with a number. `hist` works in place of `history` in each of these commands. |
| `history reply N TEXT` | Answers item N of the history last shown. Which item it answers is encrypted with the message, and those who get it hear "replying to" and the start of that item. |
| `history reply last TEXT` | Answers the newest message from someone else in the history last shown, counting those that came since. |
| `history original N` | Shows the message that item N answers. `last` in place of N is the newest message from someone else. |
| `history play N` | Plays voice message N of the history last shown. It is downloaded first if it is not on this device. `play stop` stops it. |
| `history report N` | Reports whoever sent item N of the history last shown to your server's Admins, with that item and up to 4 earlier ones of theirs. `history report N N N` sends exactly the items you number. The app shows the report, and sends it only when you type `yes`. See [reporting](reporting.md#sending-a-report-in-the-terminal-clients) for the words you can add. |
| `history react N EMOJI` | Reacts to item N of the history last shown with an emoji or a short word; the same again takes it back. `last` in place of N is the newest message from someone else. The reaction is encrypted like a message, so the server does not learn who reacted to what. |
| `history emoji WORDS` | Lists the emoji whose names have the words, such as `history emoji thumbs up`, each with its name and short codes. A short code such as `:thumbsup:` becomes its emoji in messages and reactions; emoji typed or pasted in work as they are. |
| `history delete N` | Deletes item N of the history last shown from this device. `history delete last` deletes the newest message from someone else. |
| `history delete N everyone` | Deletes item N for everyone, after asking: "Delete this for everyone? The server deletes it, and others' devices stop showing it." It goes when you type `yes`. Only the item's sender, or a channel's staff, can do this. To anyone else the app says "Only its sender, or a channel's staff, can delete it for everyone." `everywhere`, `for everyone` and `all` work in place of `everyone`. See [deleting an item for everyone](#deleting-an-item-for-everyone). |
| `history clear [NAME]` | Deletes a conversation's history from this computer, after asking. |
| `history clear all` | Deletes every conversation's history from this computer, after asking. |
| `history keep [NAME] DAYS HOURS` | Sets how long the server keeps a conversation's messages (days) and voice (hours). |
| `history keep [NAME] off` | Has the server keep none of it. |
| `history mine` | Says **Keep my history for**: how long your server keeps your messages and voice messages in every conversation. |
| `history mine all`, `month`, `week`, `day` or `none` | Changes **Keep my history for**, on every device of your account. `all`, as long as the server allows, is the default. Only the choices within what your server keeps are taken. See [how long your server keeps your history](settings.md#how-long-your-server-keeps-your-history). |

The server keeps text and voice messages for members who were offline, as
long as its own limits, the conversation's setting and your own allow;
see [stored history](../protocol/docs/encryption.md#messages-nudges-and-stored-history).
For a contact, the shorter of your two settings counts. For a channel,
its Admins and Owners set it with `channel keep`.

Missed voice messages are fetched from the server when you are back,
counted (`missed` says where they are), and played by hand with `play`.
Live talk always plays before missed voice messages.

With `settings set play-missed on`, the voice messages from contacts
that you missed play by themselves when the app connects, oldest first.
It is off by default, and it belongs to your account. Talking,
deafening or `play stop` ends that, and the rest stay missed. Voice messages in
channels never play by themselves. See
[playing what you missed when you come back](settings.md#playing-what-you-missed-when-you-come-back).

### Deleting an item for everyone

`history delete N everyone` sends a signed note, and the other devices
delete their copy only if the note comes from the item's sender or one
of the channel's staff. The server deletes its own copy only of an item
it has. It gives each item it keeps a number, and these items have
none:

- A message of yours that waits to be sent, or that was not sent.
- A message you just sent, until the server's number for it arrives.
- A message or voice message that the server did not keep, as in a
  conversation whose server history is off.
- A voice message you heard live or sent, until the server says it
  kept it.

The terminal clients have no message of their own for such an item.
The command asks the same question. After `yes` it tells the other
devices to delete their copy and deletes the item from this device,
and it asks the server for nothing. The desktop app does not offer
**Delete for everyone...** for such an item. To stop a waiting message
from going, `history delete N` is enough.

## Command groups

The other commands come in groups, each acting on the selected conversation
unless you name one. `channel`, `contact` and `account` alone give a
hint. `history` alone shows the selected conversation's history.
`server` alone shows what your role lets you see. `settings` alone
lists the settings. `audio` alone says the devices in use. `sounds`
alone lists the sound packs.

### `channel` (or `ch`)

`channels` works in place of `channel`.

| Command | What it does |
|---------|--------------|
| `channel create NAME` | Creates a public channel. It is on your server only: people on other servers cannot find or join it. `channel new` works in place of `channel create`. |
| `channel create private NAME` | Creates an invite-only channel, on your server only. If your server's public list has a public channel with that name, or with a name that looks like it, the app asks first: "There is already a public channel called test on this server. Use the name anyway? Type yes to go ahead." |
| `channel create open NAME`, `channel create private open NAME` | Creates a channel that is open to other servers. `private` and `open` go in either order. `channel create #NAME` does the same, and `channel create &NAME` creates one on your server only. See [channels on your server only](other-servers.md#channels-on-your-server-only). |
| `channel limits` | Says how many channels of each kind you have created on your server and still have, and how many you can have: "Private channels: 2 of 25 used." and "Public channels: 1 used, with no limit." Private channels are the invite-only ones. Where you cannot create a kind, it says "Public channels: you cannot create them on this server." At the limit it says "Private channels: 25 of 25 used. That is the most this server allows one account. Deleting one frees a slot." Channels you joined, and channels on other servers, are not counted. |
| `channel join NAME` or `channel join LINK` | Joins a channel by name or link. `channel add` works in place of `channel join`. A link is asked about first, with what the channel is and who made it: "Join test? A private channel made by kim@example.org. It is not one of example.org's own channels. Type yes to go ahead." Run as one command, `hermod-cli --yes channel join LINK` answers yes for a link to a public channel. A link to an invite-only channel carries a ticket and is not taken on the command line: start `hermod-cli`, type `account paste`, and paste it there. A channel on another server is typed by its address, as in `channel join #Lobby@example.org`. On your own server, `channel join Lobby` finds a channel of either kind, `channel join &Lobby` only one that is on your server only, and `channel join #Lobby` only one that is open to other servers. Where a command takes a channel in your lists, type its name, its number in `list`, or its address; the start of the name is enough. |
| `channel browse`, `channel browse DOMAIN` | Lists the channels on your server's public list, or on another server's: its public channels, and the invite-only channels their Owners put there. A line reads "Lobby: public", "General: invite only. For the choir" or "Den: invite only, takes no requests to join". `channel public-list` does the same as `channel browse`. See [the public list](#the-public-list-and-asking-to-join). |
| `channel ask NAME` | Asks the Admins and Owners of an invite-only channel on the public list to let you in. For one on another server, type its address, as in `channel ask #General@example.net`. They see your address and that you asked. |
| `channel leave [CHANNEL]` | Leaves it, and tells its server that you are no longer a member, so your place is free for someone else. Leaving an invite-only channel asks first: rejoining needs a new invite. |
| `channel nickname TEXT`, `channel nickname off` | Gives the selected channel a name of your own, or takes it away. The nickname is said and shown before the channel's real name, as in "Friends (test, private, made by Kim, this server only)", and `go` and the other commands take it. It is kept with your account's encrypted settings: your other devices get it, and no server and no other member learns it. A nickname has at most 32 characters on one line, and a longer one is cut there. A channel has no nickname by default. `channel nick` is short for `channel nickname`. |
| `channel who` | Who is online in it. |
| `channel hear` | Who can hear it, from its encrypted group: each with display name, address, devices and whether you verified them. |
| `channel disconnect [CHANNEL]`, `channel connect [CHANNEL]` | Disconnects the channel on every device of your account, or connects it again. While it is disconnected you stay a member, no voice, messages or notifications come from it, and you do not count among those who can hear. Connecting brings what was said meanwhile from the channel's history. See [connecting and disconnecting channels](settings.md#connecting-and-disconnecting-channels). |
| `channel connect all`, `channel disconnect all` | Connects or disconnects every channel at once. |
| `channel mute`, `channel unmute` | Mutes or unmutes notifications: its messages and nudges make no sound and are not printed as they arrive. |
| `channel read on`, `off` or `default` | Reads its messages aloud as they arrive, or not, whatever the app's setting. `yes` and `no` work in place of `on` and `off`, and `app` and `auto` in place of `default`. `default` follows the app's setting, and is what a conversation starts with. |
| `channel pin`, `channel unpin` | Keeps the channel at the top of the lists, or not, on every device of your account. |
| `channel pin here`, `channel unpin here`, `channel pin here account` | The same on this device only; `account` follows the account's again. `same` works in place of `account`. |
| `channel voice off`, `channel voice on` | Mute voice for everyone in the channel, or unmute it. `channel voice mute`, `muted`, `unmute` and `heard` work too. |
| `channel volume PERCENT` | How loud the channel plays on every device of your account, 0 to 200, or `default` for 100. `normal` and `reset` work in place of `default`, and the number may end in `%`. A contact's own volume counts as well: 50 here and 150 for Kim plays Kim at 75. |
| `channel volume here PERCENT`, `channel volume here account` | This computer's own volume for the channel, counted instead of the account's; `account` follows the account's again. `same` and `off` work in place of `account`. |
| `channel info` (or `channel show`, `channel rules`) | Its staff (Owners, Admins and Moderators), rules and welcome message, and the most history the server lets channels keep. |
| `channel report [in CHANNEL]` | Reports the channel to your server's Admins: the selected one, or the one you name. Its welcome message goes with the report if this computer has it. The app shows the report, and sends it only when you type `yes`. To report someone in the channel, use `history report` or `contact report`. See [reporting](reporting.md). |
| `channel link` (or `channel share`) | Makes a link to the channel and shows it. For an invite-only channel the link lasts 7 days and lets 25 people in. See [invite links](#invite-links-to-an-invite-only-channel). |
| `channel link create [expires TIME] [uses N] [guest TIME] [listen-only] [label NOTE]` (or `channel link new`) | Makes an invite link with its own limits. `expires` says how long the link lasts: a time of at most 366 days, as in `45m`, `1h`, `7d` or `2w`, or `never` (or `none`). The default is `7d`. `lasts` works in place of `expires`. `uses` says how many people the link lets in: a number from 1 to 100,000, or `unlimited` (or `any`). The default is 25. `guest` makes the link a guest pass, and takes a time up to `30d`. Without it whoever joins is a member. `guest off` (or `guest no`, `guest none`) makes no guest pass, as leaving `guest` out does. `listen-only` (or `listener`) makes whoever joins a Listener. `label` takes a note of at most 64 characters on one line. It comes last, and the server can read it. For a time or a number outside these limits the app makes no link and says what the command takes. For a longer label it says "A label has at most 64 characters, on one line." |
| `channel link list` | Lists the channel's open invite links: yours, or everyone's if you are an Admin or Owner. |
| `channel link revoke N` | Revokes link N of that list: one you made, or any as an Admin or Owner. |
| `channel invite NAME` | Invites a contact. |
| `channel invitations` (or `channel invites`, `channel inv`) | Lists invites waiting, and so does `list` after it. `join N` or `decline N` answers one; `accept N` works in place of `join N`, and `reject N` in place of `decline N`; `auto on` joins those from verified contacts automatically, `auto off` has them wait. |

End a command with `in CHANNEL` for another than the selected one, as in
`channel who in Lobby`. `who`, `hear`, `info`, `show`, `rules`,
`share`, `link`, `mute`, `unmute`, `connect`, `disconnect`, `private`,
`public`, `open` and `delete` also take the channel's name straight
after, as in `channel disconnect Lobby`.

A channel's staff are its Owners, Admins and Moderators. Each level may
do what the levels below it may. Nobody kicks or bans someone at their
own level or above, only someone below them: an Admin cannot kick or
ban another Admin or an Owner, and an Owner cannot kick or ban another
Owner. The client says, for example, "Kim is an Owner of General, like
you. You can act only on those below you." An Owner who wants another
Owner out first changes that person's level with `channel staff`.
`help` lists what your highest level allows.

| Command | Who | What it does |
|---------|-----|--------------|
| `channel kick NAME` | Moderators | Removes someone. From a public channel they can rejoin at once. From an invite-only channel they need a new invite link to come back, and the invite links they made stop working. This holds for a member who is not connected too. |
| `channel kick-and-change-key NAME` (or `channel kick-key NAME`) | Admins | Only in an invite-only channel: removes someone and changes the channel's key at once, after asking. Use it if you do not trust the server that hosts the channel to keep that person out. See [kick and change key](#kick-and-change-key). |
| `channel limit SECONDS` | Admins | The talk time limit; 0 for the server's, which is the default. |
| `channel ban NAME`, `channel unban NAME` | Admins | Bans someone or lets them rejoin. Banning asks first, and in an invite-only channel changes the channel's key. `channel ban @example.net` bans everyone on that server, and `channel unban @example.net` lifts it. |
| `channel listener NAME`, `channel listener NAME off` | Admins | Makes someone a Listener, who hears and reads and cannot talk, write or react. With `off` it makes them a full member again. `on` (or `yes`) after the name does the same as the name alone, and `no` works in place of `off`. See [guest passes and Listeners](#guest-passes-and-listeners). |
| `channel keep-guest NAME` | Admins | Makes a guest of an invite-only channel a member whose time does not end. |
| `channel allow-server DOMAIN` | Admins | Takes people from that server. The first server starts the channel's list of servers: from then on, only people on the servers on the list can be in the channel. A channel has no list to start with. See [which servers a channel takes people from](other-servers.md#which-servers-a-channel-takes-people-from). |
| `channel remove-server DOMAIN` | Admins | Takes a server off the list, after asking. People on it are removed and cannot rejoin. |
| `channel any-server` | Admins | Deletes the list: people on any server can join. |
| `channel servers` | Everyone | Shows the list with the staff and the rules, as `channel info` does. |
| `channel keep DAYS HOURS`, `channel keep off` | Admins | How long the server keeps the channel's history. A channel follows the server's limits by default. |
| `channel quality LOWEST HIGHEST`, `channel quality ONE`, `channel quality any` | Admins | The voice quality members may send: `minimal`, `ultra-low`, `very-low`, `low`, `medium`, `standard` or `high`. `channel quality any` sets no limit, which is the default. The word `to` may go between the two, as in `channel quality low to high`. A highest quality above the one the server's Owners allow is refused: "The highest voice quality on example.org is low. Choose a highest quality for Lobby that is no higher." |
| `channel welcome TEXT`, `channel welcome off` | Admins | Sets or clears the selected channel's welcome message. |
| `channel reports` (or `channel reports list`), `channel reports N`, `channel reports delete N` | Moderators | Lists the reports members sent to the channel's Admins, reads report N, or deletes it from this device after asking. This device keeps them. See [reports to a channel's Admins](reporting.md#reports-to-a-channels-admins). |
| `channel reports off`, `channel reports on` | Admins | Says whether the channel takes reports to its Admins. It takes them to start with. |
| `channel link revoke-all` | Admins | Revokes every invite link to an invite-only channel, after asking. The channel's key does not change, nobody is banned, and the members stay. |
| `channel member-invites off`, `channel member-invites on` | Admins | In an invite-only channel: `off` lets only the channel's staff invite people, `on` lets any member. Any member can, to start with. |
| `channel requests` (or `channel requests list`) | Admins | Lists who asked to join an invite-only channel that is on the public list, as in "Kim (kim@example.org) asks to join General, 2 hours ago." |
| `channel requests let-in ADDRESS`, `channel requests decline ADDRESS` | Admins | Answers a request. `let-in` sends that person an invitation with a join ticket for one account. `channel requests letin ADDRESS` and `channel requests accept ADDRESS` do the same as `let-in`. `decline` tells them only that the request was declined. |
| `channel requests off`, `channel requests on` | Admins | Says whether people who see the channel on the public list can ask to join it. They can, to start with. |
| `channel listed on [DESCRIPTION]` | Owners | Puts an invite-only channel on your server's public list, after asking, with a description of at most 200 characters if you type one. The server and everyone who sees the list learn the channel's name and the description. Typing it again changes the description. |
| `channel listed off` | Owners | Takes the channel off the public list. Requests to join it that wait are dropped. |
| `channel mod NAME` (or `channel moderator NAME`), `channel unstaff NAME` (or `channel unadmin NAME`) | Admins | Makes someone a Moderator, or removes them from the staff. Admins choose only Moderators. |
| `channel admin NAME`, `channel owner NAME` | Owners | Makes someone an Admin or an Owner. |
| `channel staff NAME LEVEL` | Admins, Owners | Sets someone's level: `owner`, `admin`, `moderator` or `none`. `off` and `member` work in place of `none`. |
| `channel private` | Owners | Makes it invite-only, after asking: the channel's key changes and the server forgets its name. |
| `channel public` | Owners | Makes it public, after asking. |
| `channel open` | Owners | Opens a channel that is on your server only to other servers, after asking: "Opening General to other servers moves it to #General@example.org. Old links stop working." It cannot be put back on one server only. |
| `channel delete` | Owners | Deletes it for everyone, after asking: its history and settings are deleted on the server, and this cannot be undone. |

Staff act under their own account's keys; staff can interrupt someone
who is talking. A channel always keeps at least
one Owner.

After `channel private`, `channel public`, or a ban or a
`channel kick-and-change-key` in an invite-only channel, the channel
has a new key and everyone's app joins it again.
A message you write in those seconds waits, for 10 seconds at most,
and the program says "Waiting to send to Lobby: the channel changed
its key, and its people are joining again." See
[when a channel's key changes](desktop-app.md#when-a-channels-key-changes).

#### Kick and change key

`channel kick NAME` removes someone, and the channel's server then
refuses the invite link that person joined with. The members' programs
cannot see that a link was used before, so after a kick alone the
channel's server is what keeps that person out.

`channel kick-and-change-key NAME`, for the Admins and Owners of an
invite-only channel, does not rely on the server. It kicks the person
and then changes the channel's key. The new key is encrypted for the
members who are left. The invite link the person joined with belongs
to the old key, and the members' programs take nobody in with it. Use
it when you kick someone and do not trust the server that hosts the
channel.

The program asks first: "Kick sam from Den and change the channel's
key? sam is removed and needs a new invite link to come back. The
device of every member changes to the new key, which takes a moment,
and the invite links made before stop working. Use this when you do
not trust the server that hosts the channel to keep sam out." It goes
when you type `yes`. The name is shown as you typed it.

It is refused in a public channel, for someone on the channel's staff
(take them off the staff first), and for someone at your level or
above. The messages are the same as in the desktop app: see
[kick and change key](desktop-app.md#kick-and-change-key).

#### Invite links to an invite-only channel

An invite-only channel takes a new member only with an invite link or
an invitation. Each holds the channel's key and a join ticket, both
after the number sign, which the program sends to no server when the
link is opened. The channel's server checks that the program holds the
ticket before it lets a new account in: the program signs with a key
that only the ticket gives. It keeps a fingerprint of the ticket, who
made it, its label, when it ends and how many times it was used. It
does not know the channel's name or key, and is never sent the ticket.

`channel link create expires 1d uses 5 label Choir` answers with one
line: "Invite link to Den:", the link, and "It lasts 1 day and lets 5
people in." The link is shown once.
`channel invite NAME` sends an invitation with its own ticket, which
lets one account in and lasts 30 days. A channel can have 100 open
invite links at a time. You can make 20 links at once and 60 an hour
after that, invite links and contact links together. Past that the
server says "You are making links too fast. Wait a few minutes."

`channel link list` reads like "Den has 2 open invite links:" and then
"Link 12: made by kim@example.org, label Choir, ends in 6 days, 3 uses
left, used 2 times." for each. Invitations that nobody has answered yet
are listed with the label Invitation.

Once you are in the channel you do not need a ticket again while you
stay a member. A member who has not opened the channel for 365 days,
who left it, who was kicked from it, or who has no device left in it
needs a new link. A link lets you in once: the one you joined with
before is answered with "This invite link has been used up." The
members' programs take out whoever comes into the channel with no
invite link to show, unless the account already has a device there or
is on the channel's staff. When a
link does not let you in, the program says "This invite link has
expired.", "This invite link has been used up.", "This invite link no
longer works.", "This invite link is not complete, and lets nobody
in." or, for a guest pass, "This invite link
did not check out: it does not say what the channel's server has for
it, or this device's clock is more than 5 minutes off.", each followed
by "Ask one of the Admins of Den for a new one." When a channel's key changes, every invite link
to it stops working. The desktop app's guide has
[the same in full](desktop-app.md#invite-links-to-an-invite-only-channel).

#### Guest passes and Listeners

`channel link create guest 1d uses 1` makes a guest pass: whoever
joins with it is a member for one day, counted from joining, and the
program adds "Whoever joins with it is a guest for 1 day." A guest
pass lasts 30 days at most. Someone who opens the link is told "This
link is a guest pass: you are a member of Den for 1 day from when you
join.", and their program signs for the pass with the account's key.
The guest is told "Your guest pass for Den
ends at 18:00." at joining and at each connection, and `channel hear`
and `channel info` say who is a guest and until when. When the pass
ends the channel's server removes the guest, who is told "Your guest
pass for Den ended. It stays in your channels, with its history. To
join again, ask one of its Admins for a new invite link." The channel
then gets a new key, at most once an hour, made by an Admin's or
Owner's program when it is connected. `channel keep-guest NAME` makes
a guest a member whose time does not end.

`channel link create listen-only` makes a link whose holder joins as
a Listener, and the program adds "Whoever joins with it only listens."
`listener` works in place of `listen-only`.
`channel listener NAME` makes a member a Listener, and `channel
listener NAME off` makes them a full member again. A Listener hears and
reads, and is told "You are a Listener in Den: you hear and read there,
and cannot talk, write or react." when they try to talk, write, react
or nudge. `guest` and `listen-only` can be used together, and both
come before `label`. Neither works on a public channel's link or on a
contact link. The desktop app's guide has
[guest passes](desktop-app.md#guest-passes) and
[Listeners](desktop-app.md#listeners) in full.

#### The public list and asking to join

Every server has a public list of channels: its public channels, and
the invite-only channels their Owners put there. `channel browse` shows
your server's list, and `channel browse example.net` another server's.
A list shows at most 500 channels.

`channel ask General` asks the Admins and Owners of a listed
invite-only channel to let you in. The program says "Asked to join
General. Its Admins see your address and that you asked. If one of them
lets you in, you get an invitation to it." The invitation then shows in
`channel invitations`, and `join N` joins it. If an Admin or Owner
declines, the program says "Your request to join General was declined."
A request waits for 30 days, and you can ask again 24 hours after an
answer.

`channel listed on For the choir` asks "Listing Den shows its name and
description to the server and to everyone on its public list. Put it on
the list?" and lists the channel when you type `yes`. Only an Owner of
the channel can, on the channel's own server, and only where the server
lets that account create public channels: on a server as it starts,
only its staff. The channel stays invite-only and encrypted.

When someone asks, the program says "Kim asks to join Den." to the
channel's Admins and Owners. `channel requests` lists who waits.
`channel requests let-in kim@example.org` sends an invitation, and
`channel requests decline kim@example.org` declines. The desktop app's
guide has
[the same in full](desktop-app.md#the-public-list-and-asking-to-join).

### `contact`

`ct` and `contacts` work in place of `contact`.

| Command | What it does |
|---------|--------------|
| `contact add ADDRESS` | Adds a contact. Someone on another server needs their whole address, as in `kim@example.net`; see [people on other servers](other-servers.md). |
| `contact remove [NAME]` | Removes one, after asking; your conversation is closed for both of you. |
| `contact words [NAME]` | Shows the safety words. |
| `contact verify [NAME]`, `contact unverify [NAME]` | Marks the contact verified, or not. |
| `contact accept [NAME]` | Accepts their new keys. |
| `contact link` | Makes a contact link and shows it: "Contact link:", the link, and "It lasts 7 days and lets 1 person send you a contact request, whatever requests you take otherwise." Whoever holds the link can send you a contact request, whatever `invites-from` is set to. The link is shown once. `contact links` works in place of `contact link` in each of these commands, so `contact links` alone also makes a link. See [contact links](other-servers.md#contact-links). |
| `contact link create [expires TIME] [uses N] [label NOTE]` (or `contact link new`) | Makes a contact link with its own limits. `expires` says how long the link lasts: a time of at most 366 days, as in `45m`, `1h`, `7d` or `2w`, or `never` (or `none`). The default is `7d`. `lasts` works in place of `expires`. `uses` says how many people the link lets send you a request: a number from 1 to 100,000, or `unlimited` (or `any`). The default is `1`. `label` takes a note of at most 64 characters on one line. It comes last, and the server can read it. The app refuses what is outside these limits as `channel link create` does. `guest` and `listen-only` are for invite links to channels: with either the app makes no link and says "A contact link makes nobody a guest or a Listener: those are for invite links to channels." |
| `contact link list` | Lists your open contact links, never a link itself. |
| `contact link revoke N`, `contact link revoke all` (or `contact link revoke everything`) | Revokes link N of that list, or every link after you type `yes`. The contacts you have stay. |
| `contact requests` (or `contact request`, `contact req`) | Lists contact requests, and so does `list` after it. `accept N` accepts one, so you can talk; `decline N` declines it without telling them. `add N` and `yes N` work in place of `accept N`, and `reject N` and `no N` in place of `decline N`. |
| `requests` (or `request`, `req`) | Lists contact requests and channel invites in one numbered list, and so does `requests list`. `requests accept N` accepts or joins one; `requests decline N` declines it; `requests block N` blocks its sender; `requests block N server` blocks everyone on their server. They are not told. `add N`, `join N` and `yes N` work in place of `accept N`, `reject N` and `no N` in place of `decline N`, and `everyone` and `domain` in place of `server`. |
| `block ADDRESS`, `block @DOMAIN` | Stops contact requests and channel invites from a person, or from everyone on a server. With `@DOMAIN`, what the people on that server say or write in any channel or conversation is also not played, shown or kept on your devices. They are not told. `contact block` does the same, and `contact unblock` and `contact blocked` do what `unblock` and `blocked` do. See [blocking](other-servers.md#blocking). |
| `unblock ADDRESS`, `unblock @DOMAIN` | Removes the block. |
| `blocked` (or `block` alone) | Says whom you block. |
| `contact report [NAME]` | Reports someone to your server's Admins: a contact, or anyone by their address. Without a name, the selected contact. No item goes with it: to show what they said, use `history report`. The app shows the report, and sends it only when you type `yes`. See [reporting](reporting.md). |
| `contact hear [NAME]` | Who can hear your conversation with them: anyone besides the two of you is a warning. |
| `contact mute [NAME]`, `contact unmute [NAME]` | Mutes or unmutes notifications: their messages and nudges make no sound and are not printed as they arrive. |
| `contact read on`, `off` or `default` `[NAME]` | Reads their messages aloud as they arrive, or not. `yes` and `no` work in place of `on` and `off`, and `app` and `auto` in place of `default`. `default` follows the app's setting, and is what a conversation starts with. |
| `contact pin [NAME]`, `contact unpin [NAME]` | Keeps them at the top of the lists, or not, on every device of your account. |
| `contact pin here [NAME]`, `contact unpin here [NAME]`, `contact pin here account [NAME]` | The same on this device only; `account` follows the account's again. `same` works in place of `account`. |
| `contact voice off [NAME]`, `contact voice on [NAME]` | Mute voice for them everywhere, channels included, or unmute it. Their talking is not announced while muted. `contact voice mute`, `muted`, `unmute` and `heard` work too. |
| `contact volume PERCENT [NAME]` | How loud they play on every device of your account, 0 to 200, or `default` for 100: when they talk to you, and in every channel. `normal` and `reset` work in place of `default`, and the number may end in `%`. |
| `contact volume here PERCENT [NAME]`, `contact volume here account [NAME]` | This computer's own volume for them, counted instead of the account's; `account` follows the account's again. `same` and `off` work in place of `account`. |

See [verifying contacts](keys-and-devices.md#verifying-contacts).

### `history`

See [messages, nudges and history](#messages-nudges-and-history).

### `account`

`acct` works in place of `account`.

| Command | What it does |
|---------|--------------|
| `account devices` | Lists your logged-in devices, numbered. |
| `account logout-device N` (or `account forget-device N`, `account forget N`) | Logs out device N, after asking. |
| `account password` (or `account passwd`) | Changes your password, asking without showing what you type. |
| `account paste` | Asks for a Hermod link without showing it, and opens it. |
| `account link CODE` | Links a new device. |
| `account recovery` | Creates a new recovery key. |
| `account recover` | Restores your keys on a device not linked yet, asking for your recovery key's words without showing them. |
| `account startover` | Makes new keys on a device not linked yet. |
| `account changekeys` | Makes new keys and logs out every other device. |
| `account login` | Logs in again after a disconnect. |
| `account reports` (or `account report`, `account reports list`) | Lists the reports your server holds from you, numbered, newest first. |
| `account reports drafts` | Lists the reports that were not sent, which this device keeps, numbered, oldest first. See [report drafts](reporting.md#report-drafts). |
| `account reports draft N` | Shows the report of draft N as it goes, and sends it after you type yes. |
| `account reports draft delete N` | Deletes draft N from this device, after asking. |
| `account reports withdraw N` | Takes back report N of that list, after asking, if no staff member has resolved it. What it held is deleted from your server. |
| `account logout` | Forgets this computer's login and keys, after asking. |

The two-step verification commands (`account security`, `totp`, `backup-codes`,
`passkeys`, `passkey remove`, `code`, `approve`) are in
[login security](keys-and-devices.md#login-security).

### `server`

`admin` works in place of `server`, as in `admin approve NAME`.

Anyone may use these, if the server lets members invite:

| Command | What it does |
|---------|--------------|
| `server invite create [PEOPLE] [DAYS]` (or `server invite new`, `server invite make`) | Creates an invite that lets someone sign up even when sign-ups are closed, and shows its link and code this once. Only Admins may create one for more than one person. |
| `server invite list` (or `server invite` alone) | Lists unused invites. `server invites` works in place of `server invite` in each of these commands. |
| `server invite revoke ID` (or `server invite withdraw ID`, `server invite remove ID`) | Revokes one. |

The server's staff are its Moderators, Admins and Owners. Each role may
do what the roles below it may; `help` lists what yours allows.

| Command | Who | What it does |
|---------|-----|--------------|
| `server`, `server reports` (or `server show`, `server info`) | Moderators | Shows what your role lets you see: reports waiting, numbered, for everyone on the staff; the settings, waiting requests, accounts and blocked channel names for Admins and Owners. New reports and requests are announced as they arrive. What a report holds is what its reporter copied, not proof. |
| `server report N` | Moderators | Reads report N in full: who reported whom, what happened, the items the reporter chose, and their note. |
| `server resolve N acted`, `server resolve N no-action`, `server resolve N false` | Moderators | Resolves report N: you acted on it, you looked and did nothing, or it was false, which counts against its reporter. The reporter is told that it was looked at, never which. |
| `server delete-report N` | Moderators | Deletes report N and what it holds, after asking. Its reporter is not told. |
| `server forward N` | Moderators | Passes report N on to the Admins of the other server it concerns, if the reporter allowed that. The server says what happened, as in "Passed report 4 on to example.net, without the reporter's name and without their note." See [reporting](reporting.md#for-server-staff). |
| `server channels` | Moderators | Lists the server's channels: name (or ID, for an invite-only one), Owners, members (with the channel's own limit, as in "12 members of at most 40", where the server's Admins gave it one), who is online now, who is blocked from it, and whether it is suspended. Never what is said in them. |
| `server delete CHANNEL` | Moderators | Deletes a channel for everyone, after asking: its history and settings are deleted, and this cannot be undone. |
| `server channel-remove NAME from CHANNEL` | Moderators | Removes an account from a channel and stops it rejoining. For an account on another server, `NAME` is its full address, such as `kim@example.net`. |
| `server channel-allow NAME in CHANNEL` | Moderators | Lets it rejoin. |
| `server channel-suspend CHANNEL` | Moderators | Suspends a channel, after asking: everyone in it is put out, and nobody can open it until the suspension is lifted. Nothing in it is deleted. Add `because` and a reason for the record if you like, as in `server channel-suspend Lobby because spam`. An invite-only channel goes by its ID from `server channels`. See [suspending a channel](reporting.md#suspending-a-channel). |
| `server channel-unsuspend CHANNEL` | Moderators | Lifts the suspension. |
| `server signups closed`, `approval` or `open` | Owners | Sets who can sign up. |
| `server approve NAME`, `server reject NAME` | Admins | Answers a sign-up request. |
| `server approve-bot NAME`, `server reject-bot NAME` | Admins | Answers a request for the bot label, after reading what the bot does; `reject-bot` also removes the bot label. |
| `server disable NAME`, `server enable NAME` | Admins | Disables or enables an account. |
| `server local NAME`, `server federated NAME` | Admins | Makes an account local to this server, after asking, or lets it reach other servers again. Other servers are told nothing about a local account, it reaches no other server, and the person cannot change it back. See [an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server). |
| `server warn NAME TEXT` | Moderators | Sends an account a warning from the Admins, which its apps show once. In place of `NAME`, `#N` means whoever report N is about. See [acting on an account](reporting.md#acting-on-an-account). |
| `server suspend NAME TIME [REASON]`, `server unsuspend NAME` | Admins | Keeps an account from logging in for a time, after asking, as in `server suspend Sam 7d Spam.`, or ends that early. `TIME` is from one minute to five years: `30m`, `12h`, `7d`, `2w`. The person is told until when, and the reason. |
| `server restrict NAME [REASON]`, `server unrestrict NAME` | Moderators | Keeps an account out of public channels, after asking, or lets it back in. The reason is for the server's record. A full address on another server keeps that account out of this server's public channels. |
| `server announce TEXT` | Admins | Tells everyone. |
| `server motd TEXT`, `server motd off` | Admins | Sets or clears the message of the day. |
| `server block NAME`, `server unblock NAME` | Admins | Stops anyone making a public channel by that name, or allows it again. A channel that has it already stays until deleted. |
| `server set NAME VALUE` | Owners | Changes one of the server's settings. `name` is the server's name, shown when people log in; `off` for none. `signups` is `closed`, `approval` or `open`. `talk-limit` is the talk time limit, up to `10m`. `text-days`, `text-count`, `voice-hours` and `voice-count` set the history the server keeps. `member-invites` is `on` or `off` (or `yes` or `no`), and `invite-days` and `invites-per-member` go with it. `announcement-days` says how long announcements are kept for people who are offline. `public-channels` and `private-channels` say who may make them: `everyone`, `staff` for the server's Moderators, Admins and Owners, `admins` for its Admins and Owners only, or `nobody`. `channels-per-account` is the most public channels one account can have. `private-channels-per-account` is the most invite-only channels one account can have, 25 on a new server. `public-members-per-channel` is the most members of a public channel, 1,000 on a new server. `private-members-per-channel` is the most members of an invite-only channel, 100 on a new server. Each of these four is 0 for no limit. `auto-join` is the public channels everyone joins once, separated by commas, or `none`; none by default. |
| `server restart 5m [REASON]` | Owners | Restarts the server in five minutes (or `1h30m`, `90s`; a bare number is minutes), warning everyone now, ten minutes, one minute and ten seconds before. The reason is optional. |
| `server restart off` (or `server restart cancel`) | Owners | Cancels the planned restart; everyone is told that too. |
| `server pair [MINUTES]` | Owners | Makes a pairing ticket and prints it, this once, on a line that starts "Pairing ticket:". Two servers that have federation on use one to put each other on their allow lists. The ticket lasts 30 minutes, or the number of minutes you give, from 1 to 1440. Give it to the other server's operator in a way you trust: they run `hermod-server federation pair use` there and enter it. It pairs one server. Your device makes the ticket, and the server keeps only its hash. |
| `server talk-limit 90s` | Owners | Sets the server-wide talk time limit, up to ten minutes (or `2m`; a bare number is seconds). Channels can set a shorter one. |
| `server set voice-quality low` (or `server set quality low`) | Owners | Sets the highest voice quality anyone talks at on the server: `minimal`, `ultra-low`, `very-low`, `low`, `medium`, `standard` or `high`, which is the default. Channels and people choose within it. Everyone in a conversation there hears "The highest voice quality on example.org is now low." |
| `server set voice-packets 20` (or `server set packets 20`) | Owners | Sets the shortest voice packets anyone sends on the server: `10`, which is the default, `20` or `40`. Longer packets are heard later and take less data, for the talker and for each person listening: with `20`, 10 ms later and about 43 kbit/s less at standard and high quality. With `40`, standard quality goes in 40 ms packets and high quality in 20 ms ones. Everyone in a conversation there hears "The shortest voice packets on example.org are now 20 ms." |
| `server staff NAME moderator`, `admin` or `none` | Owners | Chooses the server's staff. `off` works in place of `none`. `server make-admin NAME` is `server staff NAME admin`, and `server remove-admin NAME` is `server staff NAME none`. Owners are made on the server itself, and no Owner's role changes from here. |

An invite-only channel has no name the server knows: give its ID from
`server channels` instead. Keeping less history deletes, within a minute,
what is older or over the new limits.

### `settings`

`settings list` shows every setting with its value; `settings get NAME`
one; `settings set NAME VALUE` changes it, as in `settings set
display-name Sam Jones`. `settings` alone, `settings ls` and `settings
show` list them too. `setting` and `set` work in place of `settings`, so
`set set sort name` is `settings set sort name`. See
[settings](settings.md).

`settings report FILE` saves a diagnostic report, a zip file with the
version, the system, this computer's settings and the last two log
files, to send with a bug report. Nothing is sent. `log everything` (or
`settings set log everything`) logs everything until Hermod next
starts. See [troubleshooting](troubleshooting.md#logs).

### `audio`

| Command | What it does |
|---------|--------------|
| `audio` (or `audio show`) | Says the microphone and speakers in use, and whether you are deafened. |
| `audio devices` (or `audio list`) | Lists the microphones and speakers there are, numbered. |
| `audio microphone N`, `audio speakers N` | Uses that one, by number, by part of its name, or `default` for the system's default. Hermod uses the system's default until you choose. They change at once. `audio mic` and `audio input` work in place of `audio microphone`, and `audio speaker` and `audio output` in place of `audio speakers`. |
| `audio deafen` | Deafens you, so you hear no one, or undeafens you. `audio deafen on` and `off` go one way only. Who is talking is still announced. You are not deafened by default. `audio deaf` works in place of `audio deafen`, and `audio undeafen` is `audio deafen off`. |
| `audio voice-activity` | Turns voice activity on or off: talking starts when the app hears your voice and stops when you go quiet. `audio voice-activity on` and `off` go one way only. See [voice activity](settings.md#voice-activity). |

These hold for every Hermod app on this computer, and deafening stays
on when Hermod starts again. See [settings](settings.md#audio-on-this-computer).

### `sounds`

`sound` works in place of `sounds`. `sounds` lists the sound packs;
`sounds style` lists the styles of built-in sounds, and `sounds style
NAME` uses a style; `sounds NAME` uses a pack; `sounds built-in`
goes back to the built-in sounds; `sounds new NAME` makes a pack from the
built-in sounds; `sounds play` plays them all. `sounds show` lists each
sound, numbered, on or off. `sounds play N` plays one, and `sounds off
N` and `sounds on N` turn one off and on. `sounds set N FILE` gives it
your own file, and `sounds reset N` puts the built-in one back.
`sounds volume PERCENT` sets how loud sounds play, 0 to 100 (50 by
default), and plays one. See
[sounds](sounds.md).

## Links on the input line

A contact link pasted on the input line, or given to `account paste`,
is asked about first: "This is a contact link for kim@example.org. Send
them a contact request?" Type `yes` to send it.

A Hermod link pasted on the input line is opened as `account paste`
opens it: a channel link joins the channel, and a login link or invite
link says what it is for. A login link or invite link shows as stars
while it is on the line, and is never kept in the input history.

## One-shot commands

Any command can follow the program's name instead. It then controls the
Hermod already running here (the daemon, the terminal UI, another
`hermod-cli` or the desktop app), prints only the result, and exits.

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
hermod-cli server invite create
```

It ends with exit status 1 if it could not: Hermod is not running or not
connected, the command was wrong, `talk` could not start (someone else
was talking), or the
command is one only the program running Hermod may do. A refusal the
server gives in words is printed, but does not yet change the exit
status.

Recovery key words, login links, invite links, contact links and links
to invite-only channels are never accepted as one-shot commands, because
the shell's history and other programs would see them. For a contact
link or a link to an invite-only channel, `hermod-cli` says "A contact
link or a link to an invite-only channel carries a ticket, and on the
command line the shell's history and other programs can see it. Start
hermod-cli, type account paste, and paste it when asked, where it is
not shown." Linking a device, new keys, recovery, changing the password,
logging out a device and logging out are done in the program running
Hermod. `account paste` asks for its link without showing it.

## Talking with your desktop's keys

A key your desktop binds can run one-shot commands, so it talks from any
app. Under Wayland this is the way when the desktop app's global
push-to-talk key is not available (see [the desktop app](desktop-app.md#talking)). Bind
`hermod-cli talk on` to the key going down and `hermod-cli talk off`
to it coming up, to hold it to talk; or `hermod-cli talk toggle` alone,
to press once to start and again to stop. `hermod-cli talk reply`
answers whoever talked last.

In a tiling window manager such as sway, in its configuration file:

```text
bindsym --no-repeat Control+Mod1+t exec hermod-cli talk on
bindsym --release Control+Mod1+t exec hermod-cli talk off
```

In Hyprland, `bind` runs on the press and `bindr` on the release:

```text
bind = CTRL ALT, T, exec, hermod-cli talk on
bindr = CTRL ALT, T, exec, hermod-cli talk off
```

Desktops whose keyboard settings run a command only on the press, as KDE
Plasma and GNOME do, take `hermod-cli talk toggle`. Talking goes to the
conversation selected in the program running Hermod, or in reply mode to
whoever talked last.

## When the connection drops

If the connection drops or the server restarts, you stay logged in.
Hermod prints and says "Connection lost. Reconnecting." once, with a
sound, and tries again by itself: after 1 second, then 2, 4 and so on up
to every 30 seconds. When it is back it says "Reconnected.", and you are
in your channels again. Meanwhile talking and anything else that needs
the server answers "Not connected. Reconnecting.". A login the server refuses is not tried again: the session ends and says
why.

If Hermod closed unexpectedly the last time, it says so once when it
starts, with the folder the crash report is in.

## Running in the background

```sh
hermod-cli daemon
hermod-cli daemon kim@example.org
```

The daemon runs Hermod with no terminal or desktop. `hermod-cli
daemon ADDRESS` runs it as that address, and so does `--address`.
Without one it uses the last address used. It logs in with the
saved login, so log in once with `hermod-cli login` first. With a
terminal it asks for the password if there is no saved login. It
serves the control socket and prints what happens. It keeps trying for
as long as it runs. It tries again when the server cannot be reached as
it starts (the network may not be up yet), when the connection drops,
when the server restarts, and when the server refuses it for now (too
many attempts, a server error). It waits 1 second, then 2, 4 and so on
up to every 30 seconds.
Control+C or SIGTERM stops it.

It ends with exit status 3 when starting it again would not help, and
tells the program that started it why. That is when it has no login,
the login is no longer valid (it is then forgotten), the server refused
the account (disabled, or waiting for approval), or another Hermod
already runs.

### As a systemd user service

`crates/hermod-cli/systemd` has a user service and socket for it. The
Arch packages install them to `/usr/lib/systemd/user`; otherwise copy both
files to `~/.config/systemd/user/`. If `hermod-cli` is not in `/usr/bin`
or `/usr/local/bin`, change `ExecStart` in your copy of `hermod.service`
to its full path, such as `%h/.cargo/bin/hermod-cli daemon`.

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

The service is restarted after a failure, but not after exit status 3:
log in again with `hermod-cli login`, and the next use of the socket
starts it. To stop Hermod and keep it stopped, stop the socket too, or
the next program to use the socket starts it again:

```sh
systemctl --user stop hermod.socket hermod.service
```

User services stop when you log out. To keep Hermod running while you
are not logged in, turn on lingering for your user yourself, if you want
that:

```sh
loginctl enable-linger
```

Follow its output with `journalctl --user -u hermod -f`.

### Controlling the background Hermod

While the daemon runs, `hermod-cli` on its own, `hermod-tui` without an
address, and one-shot commands all control it through the control socket.
Linking devices, new keys, recovery, changing the password and logging out
other devices cannot be done that way: stop the background Hermod, then
run `hermod-cli` on its own to do them.
