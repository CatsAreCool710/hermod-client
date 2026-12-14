# Settings, profiles and who can hear

Hermod keeps two kinds of settings:

- **Your account's**, which go to every device you use through your
  encrypted account storage: your display name, status and status
  message, auto-joining invites, playing missed voice messages from
  contacts when you come back, and each conversation's pin, Mute
  notifications, Mute voice, volume and read-aloud settings. The server
  stores it but cannot open it.
- **This computer's**: the push-to-talk key, speech, sounds, how much history this
  computer keeps, scripting and the diagnostic log.

## In the desktop app

**File > Account...** and **File > Settings...** (Ctrl+,) are laid
out with a tab for each category, then **OK**, **Cancel** and **Apply**.
Ctrl+Tab and Ctrl+Shift+Tab move between the tabs, and Tab from the tabs
to the controls and on to the buttons; each control has its label just
before it.

Account:

| Category | What is in it |
|----------|---------------|
| Profile | Display name (empty by default), status (available, away, busy or invisible; available by default) and status message (empty by default). |
| Invites | Auto-join channels when a verified contact invites you (off by default); the invites waiting; whose contact requests and channel invites reach you (anyone, by default); the people and servers you block. Inviting someone to this server is in **Admin > Invite someone to this server...**. |
| Security | Change password; authenticator app, backup codes and passkeys; your account page. |
| Keys and devices | Devices; linking a device; creating a new recovery key; changing keys; starting over. |
| Lists | How the conversation lists are sorted on every device (in the order added, by default). |
| Privacy | **Local to this server** (not checked by default): other servers are told nothing about the account, and it reaches no other server. See [an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server). |

Settings:

| Category | What is in it |
|----------|---------------|
| Talking | The push-to-talk key (the backtick by default). A global push-to-talk key that works from any app (none by default). Whether you hold the key to talk (double-tap to lock talking on), which is the default, or press it to start and stop. Announce who can hear when you start talking (on by default). Always say which server someone on another server is on (off by default). With that off, the server is said the first time in each conversation, and whenever two people there share a name. |
| Input | Microphone (the system's default, by default) and its volume (100% by default). What to do if this device is too slow for these effects (turn them off, by default). Voice activity (off by default), its sensitivity (medium by default) and the silence that stops talking (1 second by default). Noise suppression, echo cancellation and automatic gain (all off by default). Voice quality (auto by default), and the voice packets at standard and high quality. |
| Output | Speakers (the system's default, by default), the volume of everything Hermod plays (100% by default), and deafen (off by default; also Ctrl+Shift+D). Whether you hear others while you talk (full duplex by default), and other conversations while you talk (quieter by default). Hearing yourself from your other devices (off by default), syncing volumes (on by default), and how fast missed voice messages play (normal speed by default). Playing missed voice messages from contacts when you come back (off by default; your account's, on every device). |
| Sounds | The built-in sound style (Dispatch radio by default), the sound pack (the built-in sounds by default), the sound volume (50% by default), and each sound to play, turn on or off, or change (all on by default; see [sounds](sounds.md)). |
| Speech | Speak announcements (on by default when a screen reader is running; also Ctrl+Shift+S); read messages aloud as they arrive (on by default). |
| Notifications | Show desktop notifications when Hermod is not in front (on by default). |
| History | Most messages saved per conversation (10,000 by default), most voice messages saved per conversation (1,000 by default), and most space in all (200 MB by default); clear all history. **Keep my history for**: how long your server keeps your messages and voice messages in every conversation, for when you are away. It is Keep no history; A day of messages, an hour of voice; A week of messages, a day of voice; A month of messages, a day of voice; or As long as the server allows, which is the default. Only the choices within what your server keeps are offered. It belongs to your account and holds on every device, and you can change it only while logged in. See [how long your server keeps your history](#how-long-your-server-keeps-your-history). |
| Scripting | Let scripts and other programs control Hermod (on by default; see [scripting](scripting.md)). |
| Diagnostics | The diagnostic log (off, normal, detailed or everything; normal by default) and its folder. Everything lasts until Hermod next starts. |
| Lists | How the conversation lists are sorted on this computer, or the same as your account, which is the default. |
| Window | Whether closing, minimizing or starting puts Hermod in the notification area, and whether Hermod starts when you log in to the computer (all off by default). |

The **Status** menu (Ctrl+Shift+1 to Ctrl+Shift+4, Ctrl+Shift+M),
**Conversations > Mute notifications** (Ctrl+Shift+U), **Conversations >
Mute voice**, **Conversations > Pin to the top** (Ctrl+Shift+T) and
**Conversations > Conversation settings...** are shortcuts to the same
settings.

**Talk > Reply mode: the push-to-talk key talks to whoever talked last**
makes the push-to-talk key talk to whoever talked to you last. In the
terminal clients it is `talk mode reply`, and `talk mode selected` turns
it off. It is off by default.

## In the terminal clients

`settings list` shows every setting, its value, whose it is and what it
takes. `settings` alone, `settings ls` and `settings show` do the same.
`settings get NAME` shows one; `settings set NAME VALUE` changes it.
`setting` and `set` work in place of `settings`.
In `hermod-tui`, F9 (or `settings` on its own) shows them in a pane:
Enter on one puts `settings set NAME ` on the command line.

| Name | Whose | Takes |
|------|-------|-------|
| `display-name` | account | a name of up to 64 characters, or `none`. `none` by default. |
| `status` | account | `available`, `away`, `busy` or `invisible`. `available` by default. |
| `status-message` | account | up to 100 characters, or `none`. `none` by default. |
| `auto-join` | account | `on` or `off`: join channels automatically when a verified contact invites you. `off` by default. |
| `play-missed` | account | `on` or `off`: play the voice messages from contacts that you missed when the app connects again. `off` by default. See [playing what you missed when you come back](#playing-what-you-missed-when-you-come-back). |
| `invites-from` | account | `anyone`, `server` or `contacts`: whose contact requests and channel invites reach you. `anyone` by default. See [people on other servers](other-servers.md#whose-requests-and-invites-reach-you). |
| `keep-history` | account | `all`, `month`, `week`, `day` or `none`: **Keep my history for**, how long your server keeps your messages and voice messages in every conversation. `all` by default, as long as the server allows. Only the choices within what your server keeps are taken. `history mine` reads and sets it too. See [how long your server keeps your history](#how-long-your-server-keeps-your-history). |
| `local-account` | account | `on` or `off`: make the account local to your server. `off` by default, unless the server starts new accounts as local. The app asks before it leaves channels. If the server's Admins set it, only they can change it. See [an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server). |
| `sort` | account | `added`, `name`, `online` or `recent`. `added` by default. |
| `sort-here` | this computer | `added`, `name`, `online` or `recent`, or `account`. `account` by default. |
| `say-listeners` | this computer | `on` or `off`: announce how many can hear when you start talking. `on` by default. |
| `say-servers` | this computer | `on` or `off`: always say which server someone on another server is on when they talk, write or nudge. `off` by default: it is said the first time in each conversation, and whenever two people there share a name. See [people on other servers](other-servers.md#addresses). |
| `noise-suppression` | this computer | `off`, `low`, `medium` or `high`. `off` by default. |
| `echo-cancellation` | this computer | `on` or `off`. `off` by default. |
| `auto-gain` | this computer | `on` or `off`. `off` by default. |
| `duplex` | this computer | `full` or `half`. `full` by default. |
| `when-too-slow` | this computer | `turn-off`, `warn` or `nothing`. `turn-off` by default. |
| `voice-activity` | this computer | `on` or `off`. `off` by default. |
| `voice-activity-sensitivity` | this computer | `lowest`, `very-low`, `low`, `medium`, `high` or `very-high`. `medium` by default. |
| `voice-activity-silence` | this computer | `500`, `1000`, `1500`, `2000` or `3000` (milliseconds; `1000` by default) |
| `mic-volume` | this computer | `0` to `200` (percent; `100` by default) |
| `output-volume` | this computer | `0` to `100` (percent; `100` by default) |
| `sound-style` | this computer | `dispatch`, `handheld`, `digital`, `soft` or `classic`, or the start of a style's name as `sounds style` lists them. `dispatch` by default. |
| `sounds-volume` | this computer | `0` to `100` (percent; `50` by default) |
| `replay-speed` | this computer | `100`, `125`, `150`, `175` or `200` (percent; `100` by default) |
| `while-talking` | this computer | `play`, `quieter` or `silent`. `quieter` by default. |
| `hear-yourself` | this computer | `on` or `off`. `off` by default. |
| `sync-volumes` | this computer | `on` or `off`. `on` by default. |
| `quality` | this computer | `auto`, `minimal`, `ultra-low`, `very-low`, `low`, `medium`, `standard` or `high`. `auto` by default. |
| `voice-packets` | this computer | `auto`, `10`, `20` or `40` (milliseconds). `auto` by default. |
| `sounds` | this computer | a pack's name, or `built-in`. `built-in` by default. |
| `history-messages` | this computer | a number: the most messages kept per conversation. `10000` by default. |
| `history-voice-messages` | this computer | a number: the most voice messages kept per conversation. `1000` by default. |
| `history-megabytes` | this computer | a number: the most space the history takes in all, in megabytes. `200` by default. |
| `log` | this computer | `off`, `normal`, `detailed` or `everything`. `normal` by default. |

A name may be typed with `_` in place of `-`. Where a setting takes `on`
or `off`, `yes`, `true` and `1` work in place of `on`, and `no`, `false`
and `0` in place of `off`. A volume or a speed may end in `%`, and
`voice-activity-silence` in `ms`. For `status`, `online` and `here` work in place of
`available`, `dnd` in place of `busy`, and `hidden` and `offline` in
place of `invisible`. For `sort` and `sort-here`, `order` and `default`
work in place of `added`; `names`, `alphabetical` and `abc` in place of
`name`; `online-first` and `presence` in place of `online`; and
`recent-activity`, `activity` and `latest` in place of `recent`. `same`
works in place of `account` for `sort-here`. `trace` works in place of
`everything` for `log`.

`log everything` lasts until Hermod next starts; then it is `normal`
again. `settings report FILE` saves a diagnostic report, a zip file, to
FILE: see [troubleshooting](troubleshooting.md#a-diagnostic-report).

A conversation's own settings are `channel mute` and `channel unmute`
(notifications), `channel voice off` and `channel voice on` (voice),
`channel read on`, `off` or `default`, `channel pin` and `channel unpin`,
and the same under `contact`. They act on the selected conversation.
For another channel, end the command with `in CHANNEL`, as in `channel
voice off in Lobby`. `channel mute` and `channel unmute` also take the
name straight after. For another contact, put the name last, as in
`contact voice off Kim`.

## How long your server keeps your history

Your server keeps messages and voice messages for when you are away. How
long is the shortest of three: what the server keeps at most, the
conversation's own setting, and your own, **Keep my history for**.

**Keep my history for** belongs to your account, so it holds on every
device. It is **As long as the server allows** by default. The other
choices are **A month of messages, a day of voice**, **A week of
messages, a day of voice**, **A day of messages, an hour of voice** and
**Keep no history**. An app offers only the choices within what your
server keeps. When you change it, every device of your account says so,
as in "Keep my history for is now: A week of messages, a day of voice."

- In the desktop app, it is in **File > Settings > History**.
- In the terminal clients, `history mine` says it, and `history mine
  week` changes it. `settings set keep-history week` does the same.

## Your profile

Your display name and status message are your **profile**. It is
encrypted with a key that only your contacts and the members of your
conversations get, so the server knows only your address. People see
"Sam Jones (sam@example.org)" where they saw the address before, and the
app falls back to the address for anyone whose profile it has not got.
When you remove a contact, your account switches to a new profile key, so
they cannot read your profile from then on. See
[privacy](../protocol/docs/privacy.md#profiles) for the details.

## Being invisible

Invisible shows you as offline to your contacts, with no status message,
and leaves you out of the online counts. Talking or writing still shows
you for that moment. It does not hide everything: the server still knows
you are connected, and the members of your conversations still see that
you are in them and count you among those who can hear. Your profile is
not changed, so going invisible looks the same as going offline.

## Away when idle

**Status > Away when idle...** in the desktop app shows you as away when
nobody has used this computer for a while. It counts only while your
status is available. You choose 5, 10, 15, 30 or 60 minutes, or never.
It is 10 minutes by default. The setting is this computer's.

## Who can hear

Each conversation in the list reads like "Testers, public, this server
only: channel, 4 can hear, 2 online". **Can hear** counts every other account with a device in the
conversation's encrypted group, worked out on your computer: they get the
keys to what is said there, online or not, visible or not. While the app
is still checking who is in a conversation, such as just after someone's
keys changed, talking there waits and it says nobody can hear; the count
comes back once the check is done, usually within a few seconds.
**Online** is who is connected now. A member who
[disconnected the channel](#connecting-and-disconnecting-channels) is
not counted, and Who can hear names them apart. Neither is a member who
is in the channel now and
[listens to another channel](#listening-to-channels-all-one-at-a-time-or-scan).

- **Conversations > Who can hear** (Ctrl+Shift+W; `channel hear`,
  `contact hear`) lists them
  with their display name, address, how many devices and whether you
  verified them.
- When the group changes, the app says so: "Sam joined Testers", "Sam left
  Testers".
- Starting to talk says "To Testers, 4 can hear", unless you turn
  `say-listeners` off.
- If someone you have not verified has joined an invite-only
  conversation since you last talked there, the app warns you before you
  talk (a message box in the desktop app); talking again talks anyway.
- In a contact's conversation, anyone besides the two of you is named in a
  warning straight away. Such a device fails every member's checks and is
  removed.

## Audio on this computer

These settings are this computer's, and hold for every Hermod app on
it: the microphone and its volume, the speakers and the output volume,
deafening, voice activity, noise suppression, echo cancellation,
automatic gain, what happens when the device is too slow, duplex, other
voices while you talk, hearing yourself, syncing volumes, the speed of
missed voice messages, voice quality, the sound style, the sounds
volume, which sounds are off, each conversation's own volume here, and
the time before you show as away. You set them in the desktop app's
**File > Settings > Input**, **File > Settings > Output** and **File >
Settings > Sounds**, or with the terminal clients' `audio`, `sounds` and
`settings` commands. They are saved in `audio.json` in the data folder. A device that
is not connected is remembered and used again when it is back; the system's
default plays meanwhile.

The microphone volume (`mic-volume`) turns the microphone up or down
before anything else hears it, up to twice as loud for a quiet one;
voice activity, noise suppression and the rest work on what it gives. The
output volume (`output-volume`) is for everything Hermod plays, voices
and sounds, under the system's own volume. They are **File > Settings >
Input > Microphone volume** and **File > Settings > Output > Volume of
everything Hermod plays**. Both are 100% by default.

The microphone goes through echo cancellation first, then noise
suppression, then automatic gain, so gain does not lift the noise.
Voice activity listens after echo cancellation and noise suppression,
so speakers and room noise set it off less.

Deafen stops every voice playing, and the sounds of others starting and
stopping, until it is turned off; who is talking is still announced. It
is off by default. It stays on when Hermod starts again.

Noise suppression removes background noise from your microphone before
your voice is sent, with a neural network made for speech. It is off by
default. Low removes some and keeps a little of the room, so
voices sound natural; Medium removes as much as it can; High does that
and also silences the gaps between words. It works best on steady noise
like fans, hum and traffic. Your voice goes out 10 ms later with it on.
Choose it in **File > Settings > Input > Noise suppression: removes
background noise from your microphone**, or with `settings set
noise-suppression`.

Echo cancellation stops your speakers being heard through your
microphone, for talking without headphones while others' voices play.
Automatic gain evens out how loud your voice is sent, for a quiet
microphone or a voice that comes and goes. Both are off by default: with
headphones, or a microphone at a steady distance, you need neither.
Turn them on in **File > Settings > Input**, or with `settings set
echo-cancellation on` and `settings set auto-gain on`.

Echo cancellation, automatic gain and noise suppression take work. On a
device too slow or too busy for them, they would make your voice arrive
later and later while you talk. You choose what happens then in
**File > Settings > Input > If this device is too slow for these effects**, or
with `settings set when-too-slow`. With `turn-off`, the default, they
are turned off until you stop talking, and you are told. With `warn`,
they are kept on, and you are warned your voice may lag. With
`nothing`, they are kept on silently, noted only in the log. You are
told at most once per session.

While you talk, other conversations' voices play quieter by default, so
speakers do not carry them into your microphone. They can play as usual
instead, or be silent: then what they say while you talk is not played.
Choose in **File > Settings > Output > Other conversations while you
talk**, or with `settings set while-talking`. Sounds are never lowered.

Missed voice messages can play faster (**File > Settings > Output >
Speed of missed voice messages**, or `settings set replay-speed 150`):
1.25 to 2 times as fast, at the same pitch, so voices do not sound
high. Normal speed is the default. Live voice always
plays at normal speed.

Full duplex is the default: while you talk, others' voices play as above,
and sounds play. Half duplex (**File > Settings > Output > Hear others
while talking (duplex)**, or `settings set duplex half`) silences every voice and sound
while you talk, until you stop talking; what was said meanwhile is not
played later. Only your own talk sounds still play: you can talk, busy,
a few seconds left, cut off, and stop.

When you talk from another device of your account, this one says so, as
in "You are talking in Lobby from another device.", and does not play your
voice. Turn on **File > Settings > Output > Hear yourself when you talk
from another device of your account** in the desktop app, or type
`settings set hear-yourself on`, to hear it here too. It is off by
default.

### Playing what you missed when you come back

Hermod can play the voice messages from contacts that you missed, by
itself, when you come back. Turn on **File > Settings > Output > Play
missed voice messages from contacts when you come back**, or run
`settings set play-missed on`. It is off by default. The setting belongs
to your account, so it holds on every device you use.

With it on, this happens when Hermod connects and finds voice messages
from a contact that are new to this device:

- Two seconds later, it plays every missed voice message from your
  contacts, one after another, oldest first. A voice message that you
  left unplayed earlier is one of them.
- It announces each one as it does when you play it yourself, such as
  "Kim, 5 minutes ago, 9 seconds."
- It marks each one heard when it has played to the end.
- After the last one it says "No more missed voice messages."

Talking ends the run. So does deafening this device, and so does
**Talk > Stop playing** (Ctrl+Shift+X), or `play stop` in the terminal
clients. The voice message that was playing
and the ones after it stay missed. Play them with **Talk > Play missed
voice messages** (Ctrl+P) or `play NAME`.

The run does not start while you are deafened, while your status is
busy, or while you are talking. It leaves out a contact with **Mute
voice** or **Mute notifications** on, and every contact but the one you
solo. Live
talk comes first: the run waits for it. A voice message that is no
longer available is left out, and the run goes on with the next one. If
one cannot be downloaded within 30 seconds, the run ends.

Voice messages in channels never play by themselves.

### Voice activity

Voice activity starts talking when it hears your voice and stops when
you go quiet, with no key: Ctrl+Shift+H in the desktop app (**Talk >
Voice activity**), F7 in the terminal UI, `audio voice-activity`, or
`settings set voice-activity on`. It is off by default.

While it is on, the microphone listens on this computer all the time, to
hear when you talk; nothing is sent until you do. The moment before it
heard you, 0.3 seconds, is sent first, so your first word is whole. That
is never sent when you start talking with the push-to-talk key, and voice
activity never stops you then: you stop when you choose.

Voice activity does not start while someone else is heard, so your
speakers cannot set it off and it never interrupts whoever is talking.
Echo cancellation helps it further on speakers.

- **Voice activity sensitivity** (`voice-activity-sensitivity`): how
  sure it must be that you are talking, and for how long, before
  talking starts. Lowest counts only clear speech that goes on for 0.15
  seconds, for a loud room; then very low (0.1 seconds), low, medium
  (the default), high, and very high, which counts quiet speech after
  0.03 seconds, for a quiet room. What you said just before it starts
  is sent all the same.
- **Stop talking after silence of** (`voice-activity-silence`): how
  long it waits after you stop talking: 0.5 to 3 seconds, 1 second by
  default, so a pause for breath does not stop it.

### Voice quality, and weak connections

Your voice goes as constant-size packets, so their sizes say nothing of
what you say. How clearly it goes (**File > Settings > Input > Voice
quality I send**, or `settings set quality`) is auto (below), which is
the default, or one of:

- **Minimal**: Codec2 at 1,200 bit/s, a packet every 240 ms, about
  6 kbit/s with what each packet carries besides. Robotic, and the
  least data there is. Others hear you 230 ms later than at standard.
- **Ultra low**: Codec2 at 1,600 bit/s, a packet every 120 ms, about
  10 kbit/s in all. Robotic, but clear enough, for the worst
  connections. Others hear you 110 ms later than at standard.
- **Very low**: Opus at 8 kbit/s, to the telephone's band, a packet every
  60 ms, about 30 kbit/s in all. Others hear you 50 ms later.
- **Low**: Opus at 12 kbit/s, a packet every 60 ms, about 38 kbit/s in
  all, a little less clear than standard.
- **Medium**: Opus at 16 kbit/s, a packet every 40 ms, about 53 kbit/s in
  all. It holds up when packets are lost.
- **Standard**: Opus at 24 kbit/s, a packet every 10 ms, about
  110 kbit/s in all.
- **High**: Opus at 48 kbit/s, a packet every 10 ms, about
  134 kbit/s in all. It needs a microphone that records at 44.1 or 48 kHz;
  from a slower one your voice goes at standard.

Each packet carries some 107 bytes besides the voice: its encryption (41
to 45 bytes), its number, and the network's own headers (over QUIC and
IPv4). That is why the lower qualities send fewer, longer packets, and
why the figures are not much smaller than the voice's own bitrates
suggest.

A listener who loses a packet still hears it. At standard and high
quality, each packet carries a smaller copy of the packet before it,
which Opus makes. Below standard, Opus leaves that copy out, so each
packet carries the whole packet before it, and one lost packet is heard
exactly as it was sent. That doubles the voice in each packet. It is
why medium takes more data than standard does in 40 ms packets.

You choose how much voice goes in each packet (**File > Settings >
Input > Voice packets**, or `settings set voice-packets`). A shorter
packet is heard sooner and takes more data:

- **Automatic: 10 ms, or longer on a poor connection** is the default
  (`auto`). See "What Automatic does" below.
- **10 ms: least delay**. Others hear you soonest.
- **20 ms: less data, about 43 kbit/s less**. Others hear you 10 ms
  later.
- **40 ms: least data, about 64 kbit/s less at standard quality. High
  quality goes in 20 ms**. Others hear you 30 ms later at standard
  quality.

The choice counts at standard and high quality. Each lower quality has
one packet length of its own: 240 ms at minimal, 120 ms at ultra low,
60 ms at very low and low, and 40 ms at medium.

| Quality | Voice | Packet | Packets a second | You send | Each listener receives |
|---|---|---|---|---|---|
| Minimal | 1.2 kbit/s, sent twice | 240 ms | 4 | 6 kbit/s | 6 kbit/s |
| Ultra low | 1.6 kbit/s, sent twice | 120 ms | 8 | 10 kbit/s | 11 kbit/s |
| Very low | 8 kbit/s, sent twice | 60 ms | 17 | 30 kbit/s | 31 kbit/s |
| Low | 12 kbit/s, sent twice | 60 ms | 17 | 38 kbit/s | 39 kbit/s |
| Medium | 16 kbit/s, sent twice | 40 ms | 25 | 53 kbit/s | 54 kbit/s |
| Standard | 24 kbit/s | 40 ms | 25 | 45 kbit/s | 46 kbit/s |
| Standard | 24 kbit/s | 20 ms | 50 | 67 kbit/s | 68 kbit/s |
| Standard | 24 kbit/s | 10 ms | 100 | 110 kbit/s | 113 kbit/s |
| High | 48 kbit/s | 20 ms | 50 | 91 kbit/s | 92 kbit/s |
| High | 48 kbit/s | 10 ms | 100 | 134 kbit/s | 137 kbit/s |

The figures are for QUIC over IPv4. IPv6 adds 20 bytes to each packet:
1 kbit/s at 4 or 8 packets a second, 3 kbit/s at 17, 4 kbit/s at 25,
8 kbit/s at 50 and 16 kbit/s at 100. A listener's packet carries
4 bytes more than yours, the number of the talk. A person who listens
can receive packets of every length at once, and in one talk: each
packet says its own length.

At one quality and one packet length, every packet of your voice is
the same size, whatever you say and when you are silent. The size of a
packet tells a server the quality and the packet length, and nothing
of what is said.

A server's Owners set the shortest voice packets anyone sends there
(**Admin > Server settings... > Shortest voice packets (people choose
this or longer)**, or `server set voice-packets`): 10 ms, which is the
default, 20 or 40 ms. Your app sends packets no shorter than that
there, whatever you chose, and says so once: "The shortest voice
packets on example.org are now 20 ms."

### What Automatic does

Both **Voice quality I send** and **Voice packets** are automatic by
default. Your voice then starts at standard quality in 10 ms packets,
which is heard soonest.

While you talk, the app measures your connection about once a second:
how many packets are lost, how long the round trip to the server takes
and how much that varies, how fast the connection takes data, and
whether sending falls behind. It measures the network only, never the
sound, so what you say does not change how it is sent.

When the connection does not keep up, the app goes one step down this
list. When the connection does well for 10 seconds of talk in a row,
the app goes one step back up. Each step takes less data than the one
before it.

1. Standard quality in 10 ms packets, about 110 kbit/s.
2. Standard quality in 20 ms packets, about 67 kbit/s.
3. Standard quality in 40 ms packets, about 45 kbit/s.
4. Low quality, about 38 kbit/s.
5. Very low quality, about 30 kbit/s.
6. Ultra low quality, about 10 kbit/s.
7. Minimal quality, about 6 kbit/s.

- **The packet length changes at once**, between two packets, also in
  the middle of a talk. Nothing is lost and nobody hears the change.
- **The quality changes from your next talk.** The app tells you when
  the talk is over: "Your connection could not keep up: your voice is
  now sent at low quality." or "Your connection is better: your
  voice is sent at standard quality again."
- **The app does not go back and forth.** If a step up fails within 5
  seconds, the next step up waits 20 good seconds, then 40, then 80.
  A step up that holds puts the wait back to 10 seconds.
- **Automatic never goes above standard.** High is only ever chosen,
  as it takes the most data.
- **Automatic never chooses medium.** Medium takes more data than
  standard in 40 ms packets, and is less clear. Choose it yourself
  for a connection that loses packets and has room to spare.

If you choose one quality and leave **Voice packets** automatic, the
app keeps that quality and changes only the packets: 10, 20 and 40 ms
at standard, and 10 and 20 ms at high. If you choose one packet length
and leave the quality automatic, the app keeps those packets at
standard quality and changes only the quality, from standard down to
minimal. If you choose both, nothing changes by itself.

The choice is how this computer sends: what you hear is as each talker
sends it. A channel's Admins and
Owners may set the lowest and highest voice quality members may send
there (`channel quality`, or **Channel > Channel settings... > Voice
quality...** in the desktop app); your app follows it. A channel has
no limit by default.

Three choices decide the quality of a talk, and the lowest limit wins:

1. The server's Owners set the highest voice quality anyone talks at
   on it (**Admin > Server settings... > Highest voice quality
   (channels and people choose within it)**, or
   `server set voice-quality`). It is high by default, which is every
   quality. The server that hosts a conversation decides: for a
   channel on another server, that server's limit counts.
2. A channel's Admins and Owners choose the lowest and highest quality
   for the channel, no higher than the server's limit.
3. You choose your own quality. Your app moves it into the channel's
   range, and never sends above the server's limit.

When an Owner changes the limit, your app says so once: "The highest
voice quality on example.org is now low." Your next talk follows it.
Where the limit is below high, a channel's information says "Its
server takes voice up to low quality." The server cannot hear a talk,
so it holds each talk to the amount of data and the number of packets
its limits allow, and drops what is over.

Each packet carries a copy of the one before (Opus's in-band FEC, or the
whole Codec2 packet before), so one lost on the way is rebuilt from the
next, and a voice waits a moment
before it plays, to ride out packets that come unevenly. The app
measures how unevenly they come and waits that long and a little more:
20 ms on a steady connection, and up to 0.8 seconds on one that needs
it. When a voice runs dry, the wait grows; it comes back down while
voice plays smoothly. When more of a voice is waiting than needed, as
at the start of a talk, the app shortens the pauses in it until it has
caught up. There is no setting for this. Missed voice messages are
only downloaded when you play them.

The sound volume (**File > Settings > Sounds > Sound volume (not
voices)**, `settings set sounds-volume` or `sounds volume`) is how loud
Hermod's sounds play, from 0% to 100% of the sound file. It is 50% by
default. It does not change voices.

## Pinning and sorting

A pinned conversation stays at the top of its list. The rest follow in
the order chosen: as they were added (the default), by name, online first
(then by name), or most recent first, from this device's history. The
test contact Echo is sorted like any other; pin it to keep it first.

Pins and the order go to every device of your account. A device can
also have its own, which counts there instead: a conversation pinned or
not pinned here, and an order of its own, until set back to **Same as your account** (`account` in the
terminal clients). In the desktop app: **Conversations > Pin to the top**
(Ctrl+Shift+T), and **Conversations > Conversation settings...** for
this computer's own pin; **File > Account > Lists > Sort
conversations** and **File > Settings > Lists > Sort conversations on
this computer** for the order. In
the terminal clients: `contact pin`, `contact unpin`, `contact pin here`,
`contact unpin here` and `contact pin here account` (or `contact pin
here same`), and the same under `channel`, and `settings set sort` and `settings set sort-here`. Lists
say ", pinned", ", pinned here" or ", not pinned here".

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

Mute notifications makes a conversation's messages and nudges silent: no
sound, nothing spoken, though they are still saved in its history. Read aloud can
be on, off, or follow the app's own setting (**File > Settings > Speech >
Read messages aloud as they arrive**, on by default). A conversation
follows the app's setting by default. Mute notifications and Mute voice
are off by default. The terminal clients do
not print the messages of a conversation with notifications muted or
read aloud off as they arrive; `history` shows
them.

Mute voice stops anyone in a conversation being heard, and their talking
is not announced. Muting a contact's voice mutes them everywhere,
channels included; muting a channel's voice mutes everyone in it.

Volume is how loud a conversation's voices play, from 0% to 200%. It is
100% by default, which is unchanged. A contact's volume is their voice wherever you hear it, in
channels too. A channel's volume is everyone in it, and multiplies with
each contact's own: a channel at 50% and Kim at 150% plays Kim at 75%
there. Mute voice does not change the volume setting.

A conversation has one volume. While **Sync conversation volumes
across your devices** is on, it goes to every device of your account,
unless this device has its own. The setting is in **File > Settings >
Output**, or `settings set sync-volumes`, and is on by default. In
**Conversations > Conversation settings...** in the desktop app,
**Volume applies to** is **All your devices** or **This device only**.
In the terminal clients, `contact volume
here` and `channel volume here` set this device's own, and `here
account` (or `here same`, `here off`) follows the account's again. With syncing off, the
account's volumes do not count on this device, and every volume set here
stays here. This device's own are saved in its `audio.json`, for each
account separately.

In the desktop app, **Conversations > Conversation settings...** has
these controls for the selected conversation:

- **Pinned to the top of the list, on every device of your account** is
  a check box. It is off by default.
- **Pinned on this computer** is **Same as your account**, **Pinned
  here** or **Not pinned here**. It is **Same as your account** by
  default.
- **Mute notifications: its messages and nudges make no sound and are
  not spoken** is a check box. It is off by default. For a contact it
  reads **Mute notifications: their messages and nudges make no sound
  and are not spoken**.
- **Mute voice: nobody in it is heard** is a check box. It is off by
  default. For a contact it reads **Mute voice: heard nowhere, channels
  included**.
- **Volume of everyone in it, as well as each contact's own volume, in
  percent (100 is unchanged)** is a slider from 0 to 200. It is 100 by
  default. For a contact it reads **Volume of their voice, here and in
  channels, in percent (100 is unchanged)**.
- **Volume applies to** is **All your devices** or **This device
  only**. It is **All your devices** by default. It is there only while
  **File > Settings > Output > Sync conversation volumes across your
  devices** is on.
- **Read its messages aloud** is **Use app setting**, **Always read
  aloud** or **Never read aloud**. It is **Use app setting** by default,
  and that choice says what the app's setting is now, as in **Use app
  setting (now read aloud)**. For a contact it reads **Read their
  messages aloud**.
