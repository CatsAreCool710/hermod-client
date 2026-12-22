# Settings, profiles and who can hear

This guide explains what Hermod's settings do, in every app on this
computer. [The desktop app](desktop-app.md#the-settings-dialog) lists
each control in its **Account** and **Settings** dialogs.

## Your account and settings on this device

Hermod keeps two kinds of settings:

- **Your account's**, which go to every device you use, in your
  encrypted account storage: your display name, status and status
  message, **Auto-join channels when a verified contact invites you**,
  whose contact requests and channel invites reach you, whether the
  account is local to your server, **Keep on the server for**, **Play missed
  voice messages from contacts when you come back**, **Read receipts**,
  what you have read and heard, how the lists are
  sorted, how you listen to your channels, which channels are
  disconnected, channel nicknames, and each conversation's pin, **Mute
  notifications**, **Mute voice**, volume and read aloud. The server keeps
  this storage but cannot open it.
- **This computer's**: the push-to-talk key, audio, speech, sounds, how
  much history this computer keeps, whether missed voice messages are
  downloaded ahead, scripting and the diagnostic log.

Each app keeps an account setting in one place, under **Account** in the
desktop app, and this computer's under **Settings**. A conversation's
own settings are with the conversation. Where this device can differ
from your account, as a conversation's pin or volume can, the two sit
together, labeled **your account** and **on this device**. A menu item
or button that leads to a setting kept elsewhere opens it there rather
than holding a second copy.

The audio settings hold for every Hermod app on this computer, and
change at once: the microphone and its volume, the speakers and the
output volume, deafening, voice activity, noise suppression, echo
cancellation, automatic gain, what happens when the device is too slow,
duplex, other voices while you talk, hearing yourself, the speed of missed voice messages, voice quality and voice packets, the
sound style, the sound volume, which sounds are off, each conversation's
own volume here, and the time before you show as away. They are saved in
`audio.json` in the data folder.

**Settings** > **Talking** > **Reply mode: the push-to-talk key talks
to whoever talked last** in the desktop app, also in the **Talk** menu, makes the push-to-talk key talk to whoever
talked to you last. In the terminal clients it is `talk mode reply`, and
`talk mode selected` turns it off. It is off to start with.

## In the terminal clients

`settings list` shows settings on this device, their values and what they take.
`account settings` lists the settings that apply across devices. `settings` alone, `settings ls` and `settings show` do the same.
`settings get NAME` shows one, and `settings set NAME VALUE` changes it.
`setting` and `set` work in place of `settings`. In `hermod-tui`, F9 shows both groups in a pane, and Enter on one puts
`settings set NAME ` on the command line. See [the terminal
clients](terminal-clients.md#settings).

| Name | Whose | Takes |
|------|-------|-------|
| `display-name` | account | a name of up to 64 characters, or `none` (to start with) |
| `status` | account | `available` (to start with), `away`, `busy` or `invisible` |
| `status-message` | account | up to 100 characters, or `none` (to start with) |
| `auto-join` | account | `on` or `off`: join channels by yourself when a verified contact invites you. `off` to start with |
| `play-missed` | account | `on` or `off`: play the voice messages from contacts that you missed when the app connects again. `off` to start with. See [playing what you missed when you come back](#playing-what-you-missed-when-you-come-back) |
| `read-receipts` | account | `on` or `off` (to start with): in conversations with contacts, your contacts see when you read their messages or hear their voice messages, and you see theirs. Both of you must turn it on. Your messages that were read end with `read` in the history, and voice messages with `heard`; nothing is announced. Your server sees when you read, in which conversation. Never in channels |
| `invites-from` | account | `anyone` (to start with), `server` or `contacts`: whose contact requests and channel invites reach you. See [people on other servers](other-servers.md#whose-requests-and-invites-reach-you) |
| `keep-on-server` | account | `all` (to start with, as long as the server allows), `month`, `week`, `day` or `none`: **Keep on the server for**, how long your server keeps your messages and voice messages for your devices to catch up. Only the choices within what your server keeps are taken. `account keep` reads and sets it too. Its old name, `keep-history`, still works. See [Keep on the server for](#keep-on-the-server-for) |
| `local-account` | account | `on` or `off`: make the account local to your server. `off` to start with, unless the server starts new accounts as local. Review affected channels first. Those you own stay out of reach and you leave the others. If the server's Admins set it, only they can change it. See [an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server) |
| `sort` | account | `added` (to start with), `name`, `online` or `recent` |
| `unread-first` | account | `on` or `off` (to start with): after the pinned ones, the conversations with anything unread or missed come first. It changes this device's own while it keeps its own order |
| `sort-here` | on this device | `added`, `name`, `online` or `recent`, or `account` (to start with) |
| `say-listeners` | on this device | `on` (to start with) or `off`: announce how many can hear when you start talking |
| `voice-ahead` | on this device | `on` (to start with) or `off`: download missed voice messages as the app catches up, one at a time, so they play at once and your server does not learn which ones you play. Voice in conversations whose voice is muted is left for when you play it, and nothing is downloaded past what the history keeps (`history-megabytes`). `off` downloads each when you play it |
| `say-servers` | on this device | `on` or `off` (to start with): always say which server someone on another server is on when they talk, write or nudge. When it is off, the server is said the first time in each conversation, and whenever two people there share a name. See [people on other servers](other-servers.md#addresses) |
| `noise-suppression` | on this device | `off` (to start with), `low`, `medium` or `high` |
| `echo-cancellation` | on this device | `on` or `off` (to start with) |
| `auto-gain` | on this device | `on` or `off` (to start with) |
| `duplex` | on this device | `full` (to start with) or `half` |
| `when-too-slow` | on this device | `turn-off` (to start with), `warn` or `nothing` |
| `voice-activity` | on this device | `on` or `off` (to start with) |
| `voice-activity-sensitivity` | on this device | `lowest`, `very-low`, `low`, `medium` (to start with), `high` or `very-high` |
| `talk-lock-ms` | on this device | `0` (off, the default) to `1000` milliseconds between presses to lock a live turn in hold mode. Shared by the desktop and terminal clients. |
| `talk-release-ms` | on this device | `0` (off, the default) to `1000` milliseconds of extra microphone time after you let go of a granted turn in hold mode. |
| `voice-activity-silence` | on this device | `500`, `1000` (to start with), `1500`, `2000` or `3000` milliseconds |
| `mic-volume` | on this device | `0` to `200` percent; `100` to start with |
| `output-volume` | on this device | `0` to `100` percent; `100` to start with |
| `sound-style` | on this device | `dispatch` (to start with), `handheld`, `digital`, `soft` or `classic`, or the start of a style's name as `sounds style` lists them |
| `sounds-volume` | on this device | `0` to `100` percent; `50` to start with |
| `replay-speed` | on this device | `100` (to start with), `125`, `150`, `175` or `200` percent |
| `away-when-idle` | on this device | `never`, `5`, `10` (to start with), `15`, `30` or `60` minutes; the desktop app shows you as away after that long unused |
| `while-talking` | on this device | `play`, `quieter` (to start with) or `silent` |
| `hear-yourself` | on this device | `on` or `off` (to start with) |
| `quality` | on this device | `auto` (to start with), `minimal`, `ultra-low`, `very-low`, `low`, `medium`, `standard`, `high` or `uhq` |
| `voice-packets` | on this device | `auto` (to start with), `10`, `20` or `40` milliseconds |
| `sounds` | on this device | a pack's name, or `built-in` (to start with) |
| `history-messages` | on this device | a number: the most messages kept per conversation; `10000` to start with |
| `history-voice-messages` | on this device | a number: the most voice messages kept per conversation; `1000` to start with |
| `history-megabytes` | on this device | a number: the most space the history takes in all, in megabytes; `200` to start with |
| `log` | on this device | `off`, `normal` (to start with), `detailed` or `everything` |

A name may be typed with `_` in place of `-`. Where a setting takes `on`
or `off`, `yes`, `true` and `1` work in place of `on`, and `no`, `false`
and `0` in place of `off`. A volume or a speed may end in `%`, and
`voice-activity-silence` in `ms`. For `status`, `online` and `here` work
in place of `available`, `dnd` in place of `busy`, and `hidden` and
`offline` in place of `invisible`. For `sort` and `sort-here`, `order` and
`default` work in place of `added`; `names`, `alphabetical` and `abc` in
place of `name`; `online-first` and `presence` in place of `online`; and
`recent-activity`, `activity` and `latest` in place of `recent`. `same`
works in place of `account` for `sort-here`. `trace` works in place of
`everything` for `log`.

`log everything` lasts until Hermod next starts; then it is `normal`
again.

A conversation's own settings are in the `channel` and `contact`
commands: `mute` and `unmute` for notifications, `voice off` and `voice
on`, `read on`, `off` or `default`, `volume`, and `pin` and `unpin`, as
in `channel voice off`. They act on the selected conversation. For
another channel, end the command with `in CHANNEL`, as in `channel voice
off in Lobby`; `channel mute` and `channel unmute` also take the name
straight after. For another contact, put the name last, as in `contact
voice off Kim`.

## Keep on the server for

Your server keeps messages and voice messages so that your devices can
catch up on what came while they were away. How long is the shortest of
three: what the server keeps at most, the conversation's own **Keep on
the server for**, and your account's, **Keep on the server for**.

Your devices keep their own history up to their **History on this
device** limits, whatever the server keeps: 10,000 messages and 1,000
voice messages per conversation, and 200 MB in all, to start with, with
no time limit.

Your account's **Keep on the server for** holds on every device. It is
**As long as the server allows** to start with. The other choices are
**A month of messages, a day of voice**, **A week of messages, a day of
voice**, **A day of messages, an hour of voice** and **Nothing**. An app
offers only the choices within what your server keeps. When you change
it, every device of your account says so, as in "Keep on the server for
is now: A week of messages, a day of voice."

It also caps what you are handed when you join a channel, or a new
device of yours joins a conversation: a member's device hands you the
history the channel gives newcomers, and your device keeps no more of
it than **Keep on the server for** allows.

- In the desktop app, it is in **Account** > **History on the server**.
  **Settings** > **History on this device** names it, with a button that
  opens it.
- In the terminal clients, `account keep` says it, and `account keep
  week` changes it. `history mine` and `settings set keep-on-server week`
  do the same.

A conversation has its own **Keep on the server for**, with the same
choices, only those within what your server keeps. For a contact, the
shorter of your two choices counts. A channel's is set by its Admins.

- In the desktop app: the conversation's **Conversation settings...**,
  which shows it read only for a channel unless you are one of its
  Admins; **Channel settings...** > **Keep on the server for...**; and
  **New channel...**.
- In the terminal clients: `contact keep [NAME] week` (or `none`, `day`,
  `month`, `all`, or days of messages and hours of voice, as in `contact
  keep Sam 7 24`), and `channel keep` for a channel's Admins.
  `history keep` does the same for either.

## Your profile

Your display name and status message are your profile. It is encrypted
with a key that only your contacts and the members of your conversations
get, so the server knows only your address. People see "Sam Jones
(sam@example.org)" where they saw the address before, and the app shows
the address for anyone whose profile it does not have. When you remove a
contact, your account changes to a new profile key, so they cannot read
your profile from then on. See
[privacy](../protocol/docs/privacy.md#profiles).

## Being invisible

Invisible shows you as offline to your contacts, with no status message,
and leaves you out of the online counts. Talking or writing still shows
you for that moment. It does not hide everything: the server still knows
you are connected, and the members of your conversations still see that
you are in them and count you among those who can hear. Your profile does
not change, so going invisible looks the same as going offline.

## Away when idle

**Settings > Talking > Away when idle** in the desktop app shows you as
away when nobody has used this computer for a while; **Status > Away
when idle...** opens it. It counts only while your
status is available. You choose 5, 10, 15, 30 or 60 minutes, or never.
It is 10 minutes by default. The setting is this computer's; the terminal clients set it with `settings set away-when-idle`.

## Who can hear

Each conversation in the list says how many can hear and how many are
online, as in "Testers, public, this server only: channel, 4 can hear, 2
online".

- **Can hear** counts every other account with a device in the
  conversation's encrypted group, worked out on your computer. They get
  the keys to what is said there, online or not, visible or not. While
  the app is still checking who is in a conversation, such as right after
  someone's keys changed, talking there waits and the count says "nobody
  else can hear". The count comes back once the check is done, usually
  within a few seconds.
- **Online** is who is connected now.
- A member who [disconnected the
  channel](#connecting-and-disconnecting-channels) is not counted, and
  **Who can hear** names them apart. Neither is a member who is in the
  channel now and [listens to another
  channel](#listening-to-channels-all-one-at-a-time-or-scan).
- **Who can hear** (Ctrl+Shift+W in the desktop app; `channel hear` and
  `contact hear` in the terminal clients) lists them with their display
  name, address, how many devices and whether you verified them. You can
  verify anyone there, contact or not: see [verifying channel
  members](keys-and-devices.md#verifying-channel-members).
- When the group changes, the app says so, as in "Sam joined Testers."
  or "Sam left Testers." It says why someone is out when their removal
  shows it: "Sam's guest pass for Testers ended.", "Sam was kicked from
  Testers by Kim.", or "Sam's account was closed by example.org." A
  device of someone who still has another in the conversation is not
  announced: **Who can hear** counts their devices.
- Starting to talk says "To Testers, 4 can hear", unless you turn that
  off: **Announce who can hear when I talk** in the desktop app, or
  `say-listeners`.
- If someone you have not verified joined a private conversation
  since you last talked there, or a member's keys changed since then, the
  app warns you before you talk, in a message box in the desktop app.
  Talking again talks anyway.
- In a contact's conversation, anyone besides the two of you is named in
  a warning at once, and the row says "someone else is in this
  conversation". Such a device fails every member's checks and is
  removed.

## Audio on this computer

These settings are this computer's, and hold for every Hermod app on it.
You set them in the desktop app's **Settings** > **Input**,
**Settings** > **Output** and **Settings** > **Sounds**, or with the
terminal clients' `audio`, `sounds` and `settings` commands.

### Microphone and speakers

- **Microphone** and **Speakers**: the system's default to start with, or
  one by name. A device that is not connected is remembered and used
  again when it is back; the system's default plays meanwhile.
- **Microphone volume** (`mic-volume`) turns the microphone up or down
  before anything else hears it, up to twice as loud for a quiet one.
  Voice activity, noise suppression and the rest work on what it gives.
  100% to start with.
- **Volume of everything Hermod plays** (`output-volume`) is for voices
  and sounds together, under the system's own volume. 100% to start
  with.

### The effects

The microphone goes through echo cancellation first, then noise
suppression, then automatic gain, so gain does not lift the noise. Voice
activity listens after echo cancellation and noise suppression, so
speakers and room noise set it off less.

- **Noise suppression** (`noise-suppression`) removes background noise
  from your microphone before your voice is sent, with a neural network
  made for speech. Off to start with. Low removes some and keeps a little
  of the room, so voices sound natural. Medium removes as much as it can.
  High does that and also silences the gaps between words. It works best
  on steady noise, such as fans, hum and traffic. Your voice goes out 10
  milliseconds later with it on.
- **Echo cancellation** (`echo-cancellation`) stops your speakers being
  heard through your microphone, for talking without headphones while
  others' voices play. Off to start with. Hermod uses only the sound
  played by this session as its echo reference. A separate sound preview
  can still be picked up by the microphone.
- **Automatic gain** (`auto-gain`) evens out how loud your voice is sent,
  for a quiet microphone or a voice that comes and goes. Off to start
  with. With headphones, or a microphone at a steady distance, you need
  neither this nor echo cancellation.
- **If this device is too slow for these effects** (`when-too-slow`): on
  a device too slow or too busy for them, they would make your voice
  arrive later and later. Then they are turned off until you stop talking,
  and you are told (`turn-off`, to start with); or kept on, and you are
  warned that your voice may lag (`warn`); or kept on silently, noted only
  in the log (`nothing`). You are told at most once per session.

### While you talk

- **Hear others while talking (duplex)** (`duplex`): with full duplex, to
  start with, others' voices and sounds play while you talk. Half duplex
  silences every voice and sound while you talk, and what was said
  meanwhile is not played later. Only your own talking sounds still play:
  you can talk, busy, a few seconds left, cut off, and stop.
- **Other conversations while you talk** (`while-talking`): other
  conversations' voices play quieter to start with, so speakers do not
  carry them into your microphone. They can play as usual instead, or be
  silent; then what they say while you talk is not played. Sounds are
  never lowered.
- **Hear yourself when you talk from another device of your account**
  (`hear-yourself`): off to start with. When you talk from another
  device, this one says so, as in "You are talking in Lobby from another
  device.", and does not play your voice. Turn it on to hear it here too.

### Deafen

**Deafen** stops every voice, and the sounds of others starting and
stopping, until you turn it off. Who is talking is still announced. It
stays on when Hermod starts again. Off to start with.

### Missed voice messages

**Speed of missed voice messages** (`replay-speed`) plays them 1.25 to 2
times as fast, at the same pitch, so voices do not sound high. Normal
speed to start with. Live voice always plays at normal speed.

Missed voice messages are downloaded as the app catches up, one at a
time, so they play at once and your server does not learn which ones you
play (`voice-ahead`, **File > Settings > Output** in the desktop app). On
to start with on a computer; on a phone, on Wi-Fi only to start with, or
always with at most 20 MB a day on mobile data. Off, each is downloaded
when you play it.

### Playing what you missed when you come back

Hermod can play the voice messages from contacts that you missed, by
itself, when you come back. Turn on **Account** > **Listening** > **Play
missed voice messages from contacts when you come back** in the desktop
app, or run `settings set play-missed on`. It is off to start with. The
setting belongs to your account, so it holds on every device you use.

With it on, this happens when Hermod connects and finds voice messages
from a contact that are new to this device:

- Two seconds later, it plays every missed voice message from your
  contacts, one after another, oldest first. A voice message that you
  left unplayed earlier is one of them.
- If it says "Downloading the voice message.", you have a second to
  stop automatic playback or start talking. The download runs during
  that second. Live talk always plays first.
- It announces each message when playback starts, for example
  "Kim, 5 minutes ago, 9 seconds."
- It marks each one heard when it has played to the end.
- After the last one it says "No more missed voice messages."

Talking ends the run. So does deafening this device, and so does
**Talk** > **Stop playing** (Ctrl+Shift+X), or `play stop` in the
terminal clients. The voice message that was playing and the ones after
it stay missed. Play them with **Talk** > **Play missed voice messages**
(Ctrl+P) or `play NAME`.

The run does not start while you are deafened, while your status is
busy, or while you are talking. It leaves out a contact with **Mute
voice** or **Mute notifications** on, and every contact but the one you
solo. Live talking comes first: the run waits for it. A voice message
that is no longer available is left out, and the run goes on with the
next one. If one cannot be downloaded within 30 seconds, the run ends.

Voice messages in channels never play by themselves.

### Voice activity

Voice activity starts talking when it hears your voice and stops when you
go quiet, with no key: **Talk** > **Voice activity** (Ctrl+Shift+H) in the
desktop app, F7 in `hermod-tui`, `audio voice-activity`, or `settings set
voice-activity on`. Off to start with.

While it is on, the microphone listens on this computer all the time, to
hear when you speak; nothing is sent until you do. The 0.3 seconds before
it heard you are sent first, so your first word is whole. That is never
sent when you start talking with the push-to-talk key, and voice activity
never stops you then: you stop when you choose.

Voice activity does not start while someone else is heard, so your
speakers cannot set it off and it never interrupts whoever is talking.

- **Voice activity sensitivity** (`voice-activity-sensitivity`): how sure
  it must be that you are speaking, and for how long, before talking
  starts. Lowest counts only clear speech that goes on for 0.15 seconds,
  for a loud room. Then come Very low (0.1 seconds), Low, Medium (to start
  with), High, and Very high, which counts quiet speech after 0.03
  seconds, for a quiet room. What you said just before it starts is sent
  all the same.
- **Stop talking after silence of** (`voice-activity-silence`): how long
  it waits after you stop speaking, from half a second to 3 seconds. 1
  second to start with, so a pause for breath does not stop it.

### Voice quality and weak connections

Your voice goes as packets that are all the same size, so their sizes say
nothing about what you say. **Preferred voice quality** (`quality`) is
**Auto**, to start with (see [what Automatic does](#what-automatic-does)),
or one of:

- **Minimal**: Codec2 at 1,200 bit/s, a packet every 240 milliseconds,
  about 6 kbit/s with what each packet carries besides. Robotic, and the
  least data there is. Others hear you 230 milliseconds later than at
  standard.
- **Ultra low**: Codec2 at 1,600 bit/s, a packet every 120 milliseconds,
  about 11 kbit/s in all. Robotic, but clear enough, for the worst
  connections. Others hear you 110 milliseconds later than at standard.
- **Very low**: Opus at 8 kbit/s, to the telephone's band, a packet every
  60 milliseconds, about 31 kbit/s in all. Others hear you 50
  milliseconds later.
- **Low**: Opus at 12 kbit/s, a packet every 60 milliseconds, about 39
  kbit/s in all, a little less clear than standard.
- **Medium** sends 18 kbit/s twice in 40 ms packets, about 58 kbit/s in
  all. It can replace a lost packet with a complete copy.
- **Standard** sends 36 kbit/s, about 125 kbit/s with 10 ms packets.
  At 10 and 20 ms it requests fullband sound. At 40 ms it uses wideband
  to let Opus protect a whole packet in one frame.
- **High** sends 52 kbit/s, about 141 kbit/s with 10 ms packets.
- **UHQ** (ultra high quality) sends 72 kbit/s, about 161 kbit/s with
  10 ms packets. Choose it for more detail when the connection allows.
  High and UHQ need a microphone that records at 44.1 kHz or higher.
  With a slower microphone the encoder uses Standard.

Each packet carries about 111 bytes besides the voice. That covers encryption
(41 to 45 bytes), the stream and packet numbers and the network headers
for QUIC over IPv4. That is why the lower qualities send fewer, longer packets, and
why the figures are not much smaller than the voice's own bitrates
suggest.

At Standard, High and UHQ, Opus can include a smaller copy of the previous
frame. Hermod starts by preparing for 10% loss. As you talk, it adjusts
that estimate between 5% and 25% based on the loss it measures on your
connection to the server. The listener's connection is unknown. With a
WebSocket there is no loss measurement, so the estimate stays as it was.
Below Standard each packet carries the whole previous packet. With that
copy Medium costs the same as Standard in 40 ms packets.

When capture stops, Hermod drains the microphone processing and the
codec, padding only to whole packets. Playback also finishes converting
the last samples to the speaker rate. Echo keeps quiet endings even when
several packets arrive at once. To keep speaking briefly after you let go,
set the push-to-talk release delay (`talk-release-ms`). Zero is off,
the default. The range is 0 to 1,000 milliseconds. This delay and
the lock time overlap. Your server frees the floor as soon as the turn
is complete. It can wait up to 30 milliseconds for missing datagrams.
Across servers the host can wait up to another 250 milliseconds.
Listeners can play late packets for up to 60 milliseconds after release.
A new turn ends that playback wait. An interruption cuts it off at once.

**Preferred voice packets** (`voice-packets`) is how much voice goes in each
packet. A shorter packet is heard sooner and takes more data:

- **Automatic: 10 ms, or longer on a poor connection** (`auto`), to
  start with. See [what Automatic does](#what-automatic-does).
- **10 ms: least delay**. Others hear you soonest.
- **20 ms: less data, about 44 kbit/s less**. Others hear you 10
  milliseconds later.
- **40 ms: least data, about 67 kbit/s less at standard quality. High
  and UHQ go in 20 ms**. Others hear you 30 milliseconds later at
  standard quality.

The choice counts at Standard, High and UHQ. Each lower quality has
one packet length of its own: 240 ms at minimal, 120 ms at ultra low,
60 ms at very low and low, and 40 ms at medium.

| Quality | Voice | Packet | Packets a second | You send | Each listener receives |
|---|---|---|---|---|---|
| Minimal | 1.2 kbit/s, sent twice | 240 ms | 4 | 6 kbit/s | 6 kbit/s |
| Ultra low | 1.6 kbit/s, sent twice | 120 ms | 8 | 11 kbit/s | 11 kbit/s |
| Very low | 8 kbit/s, sent twice | 60 ms | 17 | 31 kbit/s | 31 kbit/s |
| Low | 12 kbit/s, sent twice | 60 ms | 17 | 39 kbit/s | 39 kbit/s |
| Medium | 18 kbit/s, sent twice | 40 ms | 25 | 58 kbit/s | 58 kbit/s |
| Standard | 36 kbit/s | 40 ms | 25 | 58 kbit/s | 58 kbit/s |
| Standard | 36 kbit/s | 20 ms | 50 | 80 kbit/s | 80 kbit/s |
| Standard | 36 kbit/s | 10 ms | 100 | 125 kbit/s | 125 kbit/s |
| High | 52 kbit/s | 20 ms | 50 | 96 kbit/s | 96 kbit/s |
| High | 52 kbit/s | 10 ms | 100 | 141 kbit/s | 141 kbit/s |
| UHQ | 72 kbit/s | 20 ms | 50 | 116 kbit/s | 116 kbit/s |
| UHQ | 72 kbit/s | 10 ms | 100 | 161 kbit/s | 161 kbit/s |

The figures are for QUIC over IPv4. IPv6 adds 20 bytes to each packet:
1 kbit/s at 4 or 8 packets a second, 3 kbit/s at 17, 4 kbit/s at 25,
8 kbit/s at 50 and 16 kbit/s at 100. Both directions use the same
nine-byte voice header. A person who listens
can receive packets of every length at once, and in one talk: each
packet says its own length.

At one quality and one packet length, every packet of your voice is
the same size, whatever you say and when you are silent. The size of a
packet tells a server the quality and the packet length, and nothing
of what is said.

A server's Owners set the shortest voice packets anyone sends there
(**Admin** > **Server settings...** > **Shortest voice packets (people
choose this or longer)**, or `server set voice-packets`): 10 ms, to start
with, 20 or 40 ms. Your app sends packets no shorter than that there,
whatever you chose, and says so once: "The shortest voice packets on
example.org are now 20 ms."

If the packet length changes while you hold the talk key and wait for the
floor, your microphone starts with the new length. If you let go first, it
stays off. A change to the quality of the requested turn still cancels it.

### What Automatic does

Both **Preferred voice quality** and **Preferred voice packets** are automatic to
start with. Your voice then starts at standard quality in 10 ms packets,
which is heard soonest.

While you talk, the app measures your connection about once a second:
how many packets are lost, how long the round trip to the server takes
and how much that varies, how fast the connection takes data, and
whether sending falls behind. It measures the network only, never the
sound, so what you say does not change how it is sent.

When the connection does not keep up, the app goes one step down this
list. After 10 good measurements in a row,
the app goes one step back up. Each step takes less data than the one
before it.

1. Standard quality in 10 ms packets, about 125 kbit/s.
2. Standard quality in 20 ms packets, about 80 kbit/s.
3. Standard quality in 40 ms packets, about 58 kbit/s.
4. Low quality, about 39 kbit/s.
5. Very low quality, about 31 kbit/s.
6. Ultra low quality, about 11 kbit/s.
7. Minimal quality, about 6 kbit/s.

- **Short turns count together.** A measurement needs ten sends.
  The app carries smaller groups into your next turn on the same
  connection. Time and traffic between turns do not count. A reconnect
  starts fresh.
- **The packet length changes at once**, between two packets, also in
  the middle of talking. The encoder keeps the samples waiting for the next packet.
- **The quality changes from the next time you talk.** The app tells you
  when you stop talking: "Your connection could not keep up: your voice
  is now sent at low quality." or "Your connection is better: your voice
  is sent at standard quality again."
- **The app does not go back and forth.** If a step up fails within five
  measurements, the next step up waits for 20 good measurements, then 40,
  then 80. A step up that holds puts the wait back to ten measurements.
- **Automatic never goes above standard.** Choose High or UHQ
  yourself if you have enough bandwidth.
- **Automatic never chooses medium.** Medium takes the same data as
  standard in 40 ms packets, and is less clear. Choose it yourself
  for a connection that loses packets and has room to spare.

If you choose one quality and leave **Preferred voice packets** automatic, the
app keeps that quality and changes only the packets: 10, 20 and 40 ms
at standard, and 10 and 20 ms at High and UHQ. If you choose one packet length
and leave the quality automatic, the app keeps those packets at
standard quality and changes only the quality, from standard down to
minimal. If you choose both, nothing changes by itself.

You keep one quality and packet preference on this computer. All choices
stay available. Input shows what the next turn would use for the selected
conversation, including any adjustment for the connection. With no open
conversation selected, it uses your home server's limits, available as
soon as you log in. A host changing a limit updates the result without
changing your preference. High and UHQ still need a microphone recording
at 44.1 kHz or above.

Three settings determine what you send. You hear other people at the
quality they send.

1. The server's Owners set the highest voice quality anyone talks at
   on it (**Admin** > **Server settings...** > **Highest voice quality
   (channels and people choose within it)**, or `server set
   voice-quality`). It starts at High. Owners can raise it to UHQ.
   The server that hosts a conversation decides: for a channel on
   another server, that server's limit counts.
2. A channel's Admins and Owners choose the lowest and highest quality
   for the channel, no higher than the server's limit (**Channel** >
   **Channel settings...** > **Voice quality...** in the desktop app, or
   `channel quality`). A channel has no limit to start with.
3. You choose your own quality. Your app moves it into the channel's
   range, and never sends above the server's limit.

When an Owner changes the limit, your app says so once: "The highest
voice quality on example.org is now low." The next time you talk follows
it. Where the limit is below high, a channel's information says "Its
server takes voice up to low quality." The server cannot hear what you
say, so it holds each talker to the amount of data and the number of
packets its limits allow, and drops what is over.

Each live turn starts with a short wait for the speakers, usually
20 milliseconds on a steady connection. If packets arrive unevenly or
the voice runs dry, the wait can grow to 0.8 seconds. It comes back
down as that voice plays smoothly. Other voices and later turns keep
their own timing, even in the same conversation. When more of a live
voice is waiting than needed, the app shortens pauses to catch up.
There is no setting for this.

Recorded voice messages keep quiet speech and pauses at your chosen
playback speed. If the speakers fall behind, playback waits for them.

### Sounds

**Sound volume (not voices)** (`sounds-volume`, or `sounds volume` in
the terminal clients) is how loud Hermod's sounds play, from 0% to 100%
of the sound file; 50% to start with. It does not change voices.
[Sounds and sound packs](sounds.md) covers the rest.

## Pinning and sorting

A pinned conversation stays at the top of its list. The rest follow in
the order chosen: in the order added (to start with), by name, online
first (then by name), or most recent first, from this device's history.
Echo is sorted like any other; pin it to keep it first.

Pins and the order go to every device of your account. A device can also
have its own, which counts there instead: a conversation pinned or not
pinned here, and an order of its own, until set back to **Same as your
account** (`account` in the terminal clients). Pinning says which pin it
changed, as in "Kim: pinned on all your devices.", and adds "This
device has its own pin, and keeps it unpinned." when this device's own
pin still counts here.

- In the desktop app: **Conversations** > **Pin to the top**
  (Ctrl+Shift+T), and **Pinned to the top, on this device** in a conversation's
  **Conversation settings...**; **Conversations** > **Sort and show...**
  (Ctrl+J) for the order, with **Use this order on this device only**.
- In the terminal clients: `contact pin`, `contact unpin`, `contact pin
  here`, `contact unpin here` and `contact pin here account` (or `contact
  pin here same`), the same under `channel`, and `sort NAME` and `sort
  here NAME` (or `settings set sort` and `settings set sort-here`).

Rows say ", pinned", ", pinned here" or ", not pinned here".

## Connecting and disconnecting channels

Every channel you join starts connected. **Disconnect** stops everything
from one channel while you stay a member:

- No voice comes from it, live or as a missed voice message.
- No messages come from it.
- No notification comes from it, on a phone either.
- You do not count among those who can hear it, and you do not show as
  online there. Its other members' apps say that you disconnected it.
- You cannot talk or write there, and the app says "General is
  disconnected. Connect it first."

You keep your place in the channel, your level on its staff and its
history on your devices. The channel stays in your list, and its row
reads like "General, public, this server only: channel, disconnected".
It keeps its place in the list.

**Connect** opens the channel again. What was said while it was
disconnected comes from the channel's history on the server, as it does
after you were offline: the messages arrive, and the voice messages
count as missed. A channel that keeps no history on the server has
nothing to bring back.

The setting belongs to your account. Every device of your account
follows it.

In the desktop app, select the channel and choose **Channel > Connect or
disconnect**, or **Disconnect** or **Connect again** in the channel's
own menu. In the terminal clients, type `channel disconnect` and
`channel connect`, with the channel's name after either to act on a
channel that is not selected.

Disconnecting is not the same as **Mute voice**. With **Mute voice**
on, the channel stays connected: its messages still arrive, its voice
is still kept as missed voice messages, and you still count among those
who can hear. Disconnecting stops all of that.

Solo is for contacts only. To stop hearing a channel, disconnect it or
turn on **Mute voice** for it.

What this reveals: the other members of the channel learn that you
disconnected it and when you connected it again, from a note only
members can read. The channel's server sees that your devices are not
in the channel now, as it does when you are offline. It cannot read the
note.

Two limits to know about:

- Your device tells the channel that you are disconnecting before it
  stops. If the channel is not open on that device yet, the app says so
  and the channel stays connected. Try again in a moment.
- A member who was offline when you disconnected learns of it from the
  channel's history. In a channel that keeps no messages on the server,
  that member's app goes on counting you until you connect again.

## Listening to channels: all, one at a time, or scan

The Listening setting chooses which of your connected channels you hear
live. It belongs to your account, so every device of your account
follows it. It has three modes. Contacts are heard in every mode. Solo
is how you hear one contact only.

In the desktop app the modes are in **Talk > Listening**. In the
terminal clients they are `listen all`, `listen one` and `listen scan`.
`listen` alone (or `listen show`, `listen status`) says how you listen.
`listening` works in place of `listen`.

Voice that a mode does not play is kept as a missed voice message where
the channel keeps voice messages. A channel that keeps none has nothing
to play later. The server keeps no talking that is shorter than half a
second.

### All channels

This is the default. You hear every connected channel.

**Talk > Listening > Connect all channels** and **Talk > Listening >
Disconnect all channels...** connect or disconnect every channel at
once; so do `channel connect all` and `channel disconnect all`. Disconnect all asks first in
the desktop app. A channel that is not open on the device yet stays
connected, and the app names it.

**Talk back to the last channel heard** is off by default. While it is
on, and you listen to all channels, the push-to-talk key follows what
you hear. When someone talks in a channel, the push-to-talk key talks to
that channel while they talk and for the hold time after they stop. Then
it talks to the selected conversation again. The hold time is 4 seconds
to start with. You can set it from 0 to 30 seconds. It is the same hold
time that scanning uses. Turn the setting on with **Talk > Listening >
Talk back to the last channel heard** or `listen talkback on`, and off
with the same item or `listen talkback off`. `listen talk-back` works
in place of `listen talkback`.

### One channel at a time

You hear only the selected channel live. Nothing is disconnected:

- Every channel stays connected.
- Messages from the other channels still arrive.
- Voice from the other channels is not played. It is kept as missed
  voice messages, which you play when you choose.
- Selecting another channel makes that channel the live one at once.
  A voice that was already under way there when you selected it is not
  played: it is kept as a missed voice message.
- The push-to-talk key talks to the selected conversation.
- The other members' apps count you among those who can hear only in
  the channel you have selected.

The app does not ask before it changes channel.

Which channel is selected belongs to each device. Two devices of your
account can have different channels selected, and each plays its own.

### Scan

You choose a scan list from your channels. The scan list is empty to
start with. All of them stay connected.

- You hear the channels of the scan list, and the selected channel
  whether it is on the list or not.
- One voice plays at a time. A voice that starts while another plays is
  not played: it is kept as a missed voice message.
- Voice from a channel that is neither on the scan list nor selected is
  kept as missed voice messages. Its messages still arrive.
- While a voice plays, the push-to-talk key talks to the channel that
  voice is in. After the voice ends, the key stays on that channel for
  the hold time. Then it talks to the selected conversation again. The
  hold time is 4 seconds by default, and you can set it from 0 to 30
  seconds. The hold time starts again when you stop talking to that
  channel.
- A voice on another scanned channel during the hold time plays, and
  the push-to-talk key moves with it.
- One channel can be the priority channel. Its voice cuts in on another
  channel's voice. The app says "General cuts in. What Kim was saying is
  kept as a missed voice message." Where the channel that was cut keeps
  no voice messages, it says "General cuts in. What Kim was saying is
  not kept: that channel keeps no voice messages." Nothing cuts in on
  the priority channel. There is no priority channel to start with.
- While you scan, the other members' apps count you among those who can
  hear every channel on your scan list and the selected channel.

In the desktop app, **Talk > Listening > Scan list...** has the channels
to scan as check boxes, the priority channel, the hold time and how a
change of channel is announced. In the terminal clients:

- `scan add [CHANNEL]` and `scan remove [CHANNEL]` (or `scan rm`) change
  the scan list. Without a name they act on the selected channel.
- `scan priority CHANNEL` sets the priority channel and puts it on the
  scan list. `scan priority off` (or `scan priority none`) sets none.
- `scan hold SECONDS` sets the hold time.
- `scan announce speech` (or `scan announce name`), `scan announce
  sound` and `scan announce off` (or `scan announce none`) choose the
  announcement.
- `scan on` is `listen scan`, and `scan off` is `listen all`.
- `scan` alone (or `scan list`, `scan show`) says how you listen.

### When the push-to-talk key moves

When talking back or scanning moves the push-to-talk key to another
channel, the app says "To General." When the hold time ends, it says
"Back to Lobby." with the name of the selected conversation. Your screen
reader reads both. You can replace the words with a short sound, the one
that plays when you select another conversation, or turn the
announcement off: **Talk > Listening > Scan list...** in the desktop
app, or `scan announce`. The default is the spoken name.

`talk status` in the terminal clients adds a `held:` line while the
push-to-talk key is on a channel in this way.

### What this reveals

A device that does not play a channel live says so to that channel's
members, in a note only they can read. Their apps use it to leave you
out of those who can hear. So the members of a channel can tell whether
you listen to it now. The server cannot read the note. While you are
invisible, your devices say nothing, and you are counted as any member
who is offline.

A member's app shows this in **Who can hear**: "Sam listens to another
channel now. What is said here is kept for them as a missed voice
message."

Missed voice messages come from what the channel's server keeps. In a
channel that keeps no voice on the server, voice that is not played live
is lost.

## Mute notifications, Mute voice, volume and read aloud

**Mute notifications** makes a conversation's messages and nudges
silent: no sound and nothing spoken. They are still saved in its history.
**Mute notifications** and **Mute voice** are off to start with. The
terminal clients do not print the messages of a conversation with
notifications muted or read aloud off as they arrive; `history` shows
them.

**Read aloud** can be on, off, or follow the app's own setting, **Read
messages aloud as they arrive**, which is on to start with.

**Mute voice** stops anyone in a conversation being heard, and their
talking is not announced. Muting a contact's voice mutes them everywhere,
channels included; muting a channel's voice mutes everyone in it.

**Volume** is how loud a conversation's voices play, from 0% to 200%;
100%, unchanged, to start with. A contact's volume is their voice
wherever you hear it, in channels too. A channel's volume is everyone in
it, and multiplies with each contact's own: a channel at 50% and Kim at
150% plays Kim at 75% there. **Mute voice** does not change the volume.

A conversation's volume goes to every device of your account, unless
this device has its own: **Volume on this device** in the desktop app's
**Conversation settings...**, or `contact volume here` and `channel
volume here` in the terminal clients, with `here account` (or `here
same`, `here off`) to follow the account's again. This device's own are
saved in its `audio.json`, for each account separately. Setting one
says which it changed, as in "Kim: volume 80% on this device, whatever
your account says (100%)."

In the desktop app, **Conversations** > **Conversation settings...** has
these controls for the selected conversation, in groups:

- **On the list**: **Pinned to the top, your account**, off to start
  with; and **Pinned to the top, on this device**: **Same as your
  account** (to start with), **Pinned on this device** or **Not pinned
  on this device**.
- **Notifications**: **Mute notifications: its messages and nudges make
  no sound and are not spoken**, off to start with (**their** for a
  contact); and **Read its messages aloud**: **Use the default** (to
  start with), **Always read aloud** or **Never read aloud**. **Use the
  default** says what the default is now, as in **Use the default (now
  read aloud)**.
- **Voice**: **Mute voice: nobody in it is heard**, off to start with
  (for a contact, **Mute voice: heard nowhere, channels included**);
  **Volume, your account**, a slider from 0 to 200, 100 to start with;
  **Volume on this device**: **Same as your account** (to start with) or
  **Its own volume on this device**, with **Volume on this device, in
  percent**.
- **History**: **Keep on the server for**, and **Clear this
  conversation's history on this device...**.

## Email and security

In **File > Account > Security**, check the verification date or pending requests, change your address by verifying the new one, or remove the address. If someone requests a password reset or web account deletion, choose **Stop it** before the deadline. A logged-in device can also **Approve it now** for a waiting password reset. A web deletion reviews the channels again at the deadline and applies succession as on staff closure. App deletion still requires settling ownership and signing with the device.

Owners can open **Server settings > Email and rules** to require verification, enable reset by email, set the account limit and shared wait (0 to 604800 seconds, initially 3600), send a test email or change the rules. An empty rules field removes the agreement step. Mail delivery must be configured on the server.
