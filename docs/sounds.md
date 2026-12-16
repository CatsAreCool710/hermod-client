# Sounds and sound packs

Hermod plays a short sound for each thing that happens: you can talk,
someone starts talking, a message arrives, and so on. There are 29
sounds. The built-in ones come in several styles, and a sound pack can
replace any of them with your own files. You can also turn each sound off,
and set how loud they all play.

This page covers the desktop app and the terminal clients. The Android app
has the same styles, sounds and packs, under **Settings** > **Sounds and
vibration**. [Making a sound pack](making-sound-packs.md) covers making
and adding a pack in every Hermod app.

## Sound styles

A style is a set of built-in sounds. Each app lists them as here:

| Style | What it sounds like |
|-------|---------------------|
| Dispatch radio | A business radio: a quick high go-ahead tone, a low busy tone when someone else is talking, and a data burst as someone starts |
| Handheld radio | A walkie-talkie: a chirp to talk, a roger beep as you let go, and a squelch tail as others stop |
| Digital radio | A digital radio: short chirps, and a warbled squawk as others start and stop |
| Soft | Gentle plucks and tones, with no radio sounds |
| Classic beeps | Plain beeps, Hermod's original sounds |

The style is Dispatch radio to start with.

The three radio styles have their own sounds for talking: You can talk,
You stop talking, the busy and cut-off sounds, the talk time warning,
deafen and undeafen, changing the conversation you talk to, someone
starting and stopping, and missed voice messages. For the rest, such as
messages and contacts, they play Soft's sounds. Soft and Classic beeps
have their own sound for everything.

Choosing a style plays its "You can talk" sound, so you hear it at once.
The style holds for every Hermod app on this computer.

A sound pack plays over the style: a sound the pack has no file for plays
the style's.

## The sounds

Each sound is listed by what it is for, as in the table, in this order.
The number is the one the terminal clients' `sounds` commands take. The
file name is the name a pack's file must have, followed by its extension,
such as `granted.wav`.

| Number | Sound | File name | When it plays |
|--------|-------|-----------|---------------|
| 1 | You can talk | `granted` | You press the push-to-talk key and the server lets you talk. |
| 2 | You stop talking | `own_end` | You let go, and your talking ends. |
| 3 | You cannot talk: someone else is, or it was refused | `busy` | You try to talk and cannot: someone else is talking, the server refuses or does not answer, you are not connected, or Hermod warns you first, as about members who are not verified. It also plays when a message cannot be sent. |
| 4 | You are cut off: talk time limit, an Admin interrupts, or the conversation closes | `cut_off` | The server ends your talking. |
| 5 | Five seconds of talk time left | `time_warning` | Five seconds before the talk time limit, when the limit is over 10 seconds. |
| 6 | You deafen | `deafened` | You turn on Deafen. |
| 7 | You undeafen | `undeafened` | You turn off Deafen. |
| 8 | You select another conversation to talk to | `channel_changed` | The conversation you talk to changes, as a radio's channel does. |
| 9 | Someone starts talking | `incoming_start` | Someone starts talking in a conversation you hear. |
| 10 | Someone stops talking | `incoming_end` | Their talking ends, after the last of their voice has played. |
| 11 | Logged in | `connected` | You are logged in and connected. After the connection was lost, The connection comes back plays instead. |
| 12 | The connection is lost or the session ends | `connection_lost` | The connection drops, or the server ends the session. |
| 13 | The connection comes back after it was lost | `reconnected` | The app logs in again by itself after the connection dropped. It plays in place of Logged in. |
| 14 | You log out | `disconnected` | You log out, or the app logs out for you. |
| 15 | A contact comes online | `contact_online` | One or more contacts come online. Contacts already online when you log in are counted, with no sound. |
| 16 | A contact goes offline | `contact_offline` | One or more contacts go offline. |
| 17 | Someone joins a channel you are in | `someone_joined` | Someone comes into a channel you are in, once for everyone who came at the same moment. |
| 18 | Someone leaves a channel you are in, or is put out of it | `someone_left` | Someone leaves a channel you are in, is kicked, or loses the connection. |
| 19 | Someone invites you to a channel | `invitation` | An invite to a channel arrives. |
| 20 | Someone asks to join a channel you run | `join_request` | Someone asks to join an invite-only channel whose Admins or Owners you are among. |
| 21 | Someone asks to add you as a contact | `contact_request` | A contact request arrives. |
| 22 | A contact's keys changed | `keys_changed` | A contact's encryption keys change. |
| 23 | A text message arrives | `message` | Someone else's text message arrives. |
| 24 | Someone answers one of your messages | `reply` | A reply to one of your messages arrives. It plays in place of A text message arrives. |
| 25 | Someone reacts to one of your messages | `reaction` | Someone reacts to one of your messages. |
| 26 | Your text message is sent | `message_sent` | You send a text message. |
| 27 | Someone nudges you | `nudge` | Someone nudges you. |
| 28 | Missed voice messages are waiting | `missed` | Voice messages you missed are waiting to be played. |
| 29 | An announcement from the server's Admins | `announcement` | The server's Admins send an announcement. |

Some sounds stay quiet at times:

- A text message, a reply, a reaction, a nudge and missed voice messages
  make no sound in a conversation with **Mute notifications** on, while
  your status is Busy, or while **Solo** is on for another conversation.
- While Deafen is on, you hear no one, so someone starting and stopping
  makes no sound.
- In half duplex, while you talk, only the sounds of your own talking play:
  You can talk, You stop talking, the busy sound, the cut-off sound and the
  talk time warning. See [settings](settings.md).
- A sound turned off does not play in any Hermod app on this computer.
  Playing it on purpose, with **Play** or `sounds play N`, still plays it.

## The sound volume

The sound volume is how loud the sounds play, from 0% to 100% of the
sound file. It is 50% to start with. It does not change voices. The
output volume, in **Settings** > **Output**, turns down everything Hermod
plays, sounds included. Changing the sound volume plays the "A text message
arrives" sound at the new volume.

## The Sounds page in the desktop app

**Settings**, in the **File** menu, has a **Sounds** page. What it changes
takes effect at once, and holds for every Hermod app on this computer.
See [the Settings dialog](desktop-app.md#the-settings-dialog).

- **Built-in sound style**: each style with what it sounds like, such as
  "Soft: Gentle plucks and tones, with no radio sounds". Dispatch radio to
  start with. Choosing one says "The built-in sounds are Soft now." and
  plays its "You can talk" sound.
- **Sound pack**: **Built-in sounds** (to start with), or a pack by its
  folder's name. Choosing one says what is in use, such as "Sounds:
  Lighthouse, with 6 of its own out of 29; the rest are Dispatch radio."
  If any of the pack's files would not load, it adds "These would not
  load:" with each file and why.
- **Sound volume (not voices)**: 0% to 100%, in steps of 10. **50% (the
  default)** to start with.
- **Sounds (checked ones play)**: a list with a check box for each sound,
  such as "Someone starts talking (built in)" or "You can talk (the pack's
  own)". All are checked to start with. Clear a check box to turn that
  sound off. Enter or a double-click on a sound plays it, as **Play**
  does.
- **Play**: plays the selected sound, even when it is off.
- **Change...**: choose a WAV, OGG, FLAC or MP3 file for the selected
  sound. It is copied into the pack in use and played, and Hermod says,
  for example, "You can talk plays your sound now." The built-in sounds
  cannot change, so while they are in use, Change first asks for a name
  for a pack of your own, "My sounds" to start with, and makes it as with
  **New pack...**.
- **Use built-in**: removes the pack's own file for the selected sound, so
  the style's sound plays again. Hermod says, for example, "You can
  talk: built in again."
- **Play all**: plays every sound, one after another.
- **New pack...**: asks for a name, "My sounds" to start with, and makes a
  pack from the built-in sounds of the style in use, then uses it.
  Hermod says "Created the sound pack My sounds, and it is in use."
- **Open the packs folder**: opens the folder sound packs are in. If it
  cannot be opened, Hermod says where it is, as "Sound packs are in"
  and the folder.

A pack you put in the packs folder while Settings is open is listed the
next time you open Settings.

## The sounds commands in the terminal clients

The terminal clients have a `sounds` command group, also typed as `sound`.
What it changes holds for every Hermod app on this computer. See
[the terminal clients](terminal-clients.md#sounds).

| Command | What it does |
|---------|--------------|
| `sounds` | Says the sounds and the volume in use, and lists the sound packs and the packs folder. `sounds list` does the same. |
| `sounds style` | Says the style in use and lists every style, with what it sounds like. `sounds styles` does the same. |
| `sounds style NAME` | Uses a style, by its name or the start of it, in any case: `sounds style hand` chooses Handheld radio. It says "The built-in sounds are Handheld radio now." and plays its "You can talk" sound. |
| `sounds NAME` | Uses the sound pack named NAME, in any case. |
| `sounds built-in` | Goes back to the built-in sounds. `sounds builtin` and `sounds default` do the same. |
| `sounds new NAME` | Makes a pack named NAME from the built-in sounds of the style in use, and uses it. |
| `sounds show` | Lists each sound, numbered, as in "9: Someone starts talking: on, built in." or "the pack's own". `sounds each` does the same. |
| `sounds play` | Plays every sound, one after another. `sounds test` does the same. |
| `sounds play N` | Plays one sound, even when it is off. `sounds test N` does the same. |
| `sounds off N`, `sounds on N` | Turns one sound off or on. |
| `sounds off`, `sounds on` | With nothing after them, turns every sound off or on. They say "Every sound is off. sounds on turns them all on again." and "Every sound is on." |
| `sounds set N FILE` | Copies your WAV, OGG, FLAC or MP3 file into the pack in use as that sound. `sounds change N FILE` does the same. |
| `sounds reset N` | Removes the pack's own file for that sound, so the style's sound plays again. |
| `sounds volume` | Says the sound volume. |
| `sounds volume PERCENT` | Sets the sound volume, 0 to 100, with or without `%`, and plays a sound at it. `sounds volume default` or `sounds volume reset` sets it back to 50. Voices do not change. |

N is a sound's number from `sounds show`, its file name, such as
`incoming_start`, or the start of what it is for, such as `someone st`.
In `sounds set N FILE`, N is one word: a number or a file name.

`sounds set` and `sounds reset` change the pack in use. With the built-in
sounds in use, they say "Could not use it: the built-in sounds are in use:
create a sound pack first, to hold your own." (`sounds reset` begins
"Could not change it:"). Make a pack with `sounds new NAME` first.

Some of what the commands say:

- An unknown sound: "There is no sound NAME. Type sounds show to list
  them, numbered."
- An unknown pack: "There is no sound pack called NAME. Type sounds to
  list them."
- An unknown style: "There is no sound style NAME. Type sounds style to
  list them."
- A new pack: "Created the sound pack NAME in FOLDER, and it is in use.
  Replace its files with your own sounds."
- Choosing a pack: as in the desktop app, such as "Sounds: Lighthouse,
  with 6 of its own out of 29; the rest are Dispatch radio."

`hermod-cli sounds ...`, sent to a Hermod already running in the
background, changes the sounds for every Hermod app on this computer
and says "Hermod uses the new sounds once it starts again."

The `settings` command sets these too: `sound-style`, `sounds-volume`,
and `sounds`, which takes a pack's name or `built-in`. See
[settings](settings.md).

## Sound packs

A sound pack is a folder of sound files, one for each sound it replaces,
in the packs folder:

| System | Packs folder |
|--------|--------------|
| Windows | `%APPDATA%\Hermod\sounds` |
| Linux | `~/.local/share/hermod/sounds` (or `$XDG_DATA_HOME/hermod/sounds`) |
| A portable copy | `data\sounds`, beside the program |

The pack's name is its folder's name. Hermod remembers the pack in use,
and uses it again when it starts. If the pack will not load then, Hermod
says "The sound pack NAME would not load, so the built-in sounds play:"
and why. A file in the pack that will not load is named, with why, and
the style's sound plays in its place.

[Making a sound pack](making-sound-packs.md) covers the file names,
formats, sizes and theme.txt, and how to add a pack in each app. If a
pack's sound does not play, see [troubleshooting](troubleshooting.md).
