# Scripting and the control socket

While it is logged in, the program running Hermod serves a control
socket: a local connection that your scripts and other programs use to
control it. They can start and stop talking, send messages and follow
everything the app announces: a foot pedal script, say, or a status
light. Only your own user account can open it.

Whichever program runs Hermod serves the socket: the desktop app,
`hermod-tui`, `hermod-cli` or `hermod-cli daemon` (see [the terminal
clients](terminal-clients.md)). Only one program serves it at a time. If
another Hermod already serves it, the desktop app says once "Another
Hermod already serves the control socket, so scripts reach that one, not
this app.", and scripts reach that one.

## Turning it on

In the desktop app, the socket is served while you are logged in and
**Let scripts and other programs control Hermod**, in **File** >
**Settings...** > **Scripting**, is on. It is on to start with. Turn it
off, and nothing can control the desktop app this way. See
[settings](settings.md).

The terminal programs always serve it while they run Hermod themselves.

## Where it is

| System | Socket |
|--------|--------|
| Windows | The named pipe `\\.\pipe\hermod-control-SID`, where SID is your account's security id, such as `S-1-5-21-...` (`whoami /user` shows it). Only you and the system can open it. |
| macOS | `~/Library/Application Support/Hermod/control.sock`, in Hermod's data folder, which only you can open. If that path is longer than a socket's may be (103 bytes, with a very long user name), it is `control.sock` in a `hermod` folder in your temporary folder (`$TMPDIR`). |
| Linux | `$XDG_RUNTIME_DIR/hermod/control.sock`, in a folder only you can open. Without `XDG_RUNTIME_DIR`, it is in Hermod's data folder. |

`HERMOD_SOCKET` set to another pipe name or path moves it; set it the
same for the program serving it and the programs using it.

Both sides check that the other runs as the same user before sending
anything. There is no background service on Windows: the pipe is there
only while the desktop app runs and is logged in.

## The format

Each line is one JSON value: a request from your program, or an event
from Hermod. Lines from your program may be up to 64 KiB. A line that
is not a request is ignored.

As soon as you connect, Hermod sends the current state, then every
event as it happens. The current state is the newest of each of these, as
far as there are any: `Connected` (or `Reconnecting`), `OwnStatus`,
`OwnProfile`, `OwnBot`, `Deafened`, `ServerName`, `Vox`, `Admin` or
`AdminChanged`, `Sort`, `Lists`, `Invitations`, `ContactRequests`,
`Blocked`, `LocalAccount`, `PlayMissed`, `Missed`, `Unread`, `Talking`,
`TalkTargets`, `Listening`, `Motd` and `Keep`.

For example:

```json
{"Talking":{"on":true,"to":{"kind":"channel","name":"Lobby"},"scripted":true}}
{"Say":"kim@example.org talking in Lobby."}
```

In `Talking`, `to` is the conversation being talked to, and `scripted`
says a program connected to the socket asked for it rather than the app.
`Say` carries what the app announces, as it appears in the activity log.

A conversation is written `{"kind":"channel","name":"Lobby"}` or
`{"kind":"contact","name":"kim@example.org"}`. Below, TARGET stands for
one of these.

If the connection to the server drops, Hermod sends `"Reconnecting"`
and keeps trying by itself; a program that connects to the socket
meanwhile is told so too. When it is back it sends `Connected` with
`"resumed":true`, and the session carries on. Until then, `TalkStart` and
other requests that need the server are answered with a `Say` of "Not
connected. Reconnecting.".

The requests and events are the `Command` and `Event` types in
`crates/hermod-core/src/engine.rs`, which give every field. They are
still changing as Hermod develops: do not rely on them staying the same
between versions.

## Talking

```json
{"TalkStart":{"kind":"channel","name":"Lobby"}}
"TalkStop"
"Talk"
"TalkToggle"
"TalkReply"
{"Select":{"kind":"channel","name":"Lobby"}}
{"SetTalkMode":"last_heard"}
{"SetTalkMode":"selected"}
```

| Request | What it does |
|---------|--------------|
| `{"TalkStart":TARGET}` | Starts talking to that conversation. |
| `"TalkStop"` | Stops talking, whoever started it. |
| `"Talk"` | Talks where the program running Hermod says: to the conversation selected there, or with `SetTalkMode` `last_heard`, to whoever talked last (the selected one until someone has). |
| `"TalkToggle"` | Stops talking if you are talking, else is `Talk`. |
| `"TalkReply"` | Talks to whoever talked last, whatever the mode. |
| `{"Select":TARGET}` | Selects a conversation in the program running Hermod, as if picked there; the desktop app and the terminal programs move to it. `{"Select":null}` selects none. |
| `{"SetTalkMode":"selected"}`, `{"SetTalkMode":"last_heard"}` | Where `Talk` goes. `selected` is the mode to start with. |

The program running Hermod sends `TalkTargets` when any of this
changes, and on connecting, to say where talking goes:

```json
{"TalkTargets":{"mode":"selected","selected":{"kind":"channel","name":"Lobby"},"last_heard":{"kind":"contact","name":"kim@example.org"}}}
```

Talking a script starts shows in the app too, which says "A script
started talking to Lobby." and, when it stops, "Stopped talking.". In the
desktop app, Ctrl+T stops it. Always send `"TalkStop"` when your script
ends, even when it is interrupted.

## Messages and history

```json
{"SendMessage":{"to":{"kind":"channel","name":"Lobby"},"text":"Back in five."}}
{"SendMessage":{"to":{"kind":"channel","name":"Lobby"},"text":"Yes.","reply_to":41}}
```

| Request | What it does |
|---------|--------------|
| `{"SendMessage":{"to":TARGET,"text":"...","reply_to":ID}}` | Sends a message. `reply_to` is optional: it makes the message a reply to item ID. Short codes such as `:thumbsup:` become emoji. |
| `{"History":TARGET}` | Asks for a conversation's history on this computer, which comes as a `History` event. |
| `{"React":{"conversation":TARGET,"id":ID,"emoji":"👍","on":true}}` | Reacts to item ID with an emoji or a short word, or with `"on":false` takes the reaction back. |
| `{"DeleteItem":{"conversation":TARGET,"id":ID,"everywhere":false}}` | Deletes item ID from this computer; with `"everywhere":true`, for everyone (your own, or anyone's for a channel's staff). |
| `{"MarkHeard":{"conversation":TARGET,"id":ID,"heard":true}}` | Marks a voice message heard on all your devices; with `"heard":false`, marks the conversation unread from it. |
| `{"MarkRead":TARGET}` | Marks what waits in a conversation as read and heard on all your devices. `{"MarkRead":null}` marks every conversation. |
| `{"MarkUnread":{"conversation":TARGET,"id":ID}}` | Makes item ID, and what came after it, wait again on all your devices. With `"id":null`, from the newest message someone else sent. |
| `"UndoMark"` | Within 10 seconds of a `MarkRead`, puts back what waited. |
| `{"ReadItem":{"conversation":TARGET,"id":ID}}` | Item ID was read: shown or read aloud by your script. It is read on all your devices. |
| `{"PlayMissed":TARGET}` | Plays a conversation's missed voice messages, one after another. |
| `{"PlayItem":{"conversation":TARGET,"id":ID}}` | Plays one voice message of the history. |
| `"PlayAgain"` | Plays the last one played again. |
| `"StopPlaying"` | Stops playing. |
| `{"ClearHistory":TARGET}` | Deletes a conversation's history from this computer. `{"ClearHistory":null}` deletes every conversation's. |
| `{"SetRetention":[TARGET,{"text_days":7,"text_count":1000,"voice_hours":24,"voice_count":100}]}` | How long the server keeps a conversation's history. All four are needed. |
| `{"HistoryLimits":{"texts":10000,"turns":1000,"total_bytes":209715200}}` | How much this computer keeps: messages and voice messages per conversation, and bytes in all. These numbers are the ones to start with. |
| `"Motd"` | Says the server's message of the day again. |

An item's `id` is its number on this computer, from an `Item` or
`History` event; an item's `reply` field says what it answers in turn.

## Conversations and people

| Request | What it does |
|---------|--------------|
| `{"AddChannel":"Lobby"}` | Joins a channel by name. |
| `{"JoinLink":"LINK"}` | Joins a channel from its link. |
| `{"CreateChannel":"NAME"}`, `{"CreatePrivateChannel":"NAME"}` | Creates a public or a private channel. |
| `{"NewChannel":{"name":"NAME","invite_only":true,"rules":[],"invite":[]}}` | Creates a channel and sets it up: `invite_only` is `false` for a public channel, `rules` are moderation requests to make once it exists (see `Moderate` below), and `invite` the contacts to invite. Only `name` is needed; without `invite_only`, the channel is private. |
| `{"ChannelLink":"Lobby"}` | Asks for a channel's link, which comes as a `ChannelLink` event. |
| `{"InviteToChannel":{"channel":"Lobby","who":"sam@example.org"}}` | Invites a contact to a channel. |
| `{"AcceptInvitation":"ID"}`, `{"DeclineInvitation":"ID"}` | Answers a channel invite, by its `id` from the `Invitations` event. |
| `{"SetAutoJoin":true}` | Joins invites from verified contacts at once, or with `false` has them wait. Off to start with. |
| `{"AddContact":"sam@example.org"}` | Adds a contact, or accepts someone who added you. |
| `{"DeclineContact":"sam@example.org"}` | Declines a contact request. They are not told. |
| `{"Remove":TARGET}` | Leaves a channel, or removes a contact; a contact's conversation is closed for both of you. |
| `{"Who":"Lobby"}` | Says who is online in a channel. |
| `{"WhoCanHear":TARGET}` | Says who can hear a conversation, as an `Audience` event. |
| `{"SafetyWords":"sam@example.org"}` | Shows the safety words to compare with a contact, or with a channel member who is not one, as a `SafetyWords` event. |
| `{"Nudge":TARGET}` | Gets a contact's attention, or a whole channel's if you are on its staff. |
| `{"Solo":TARGET}` | Hears only that contact. `{"Solo":null}` hears them all again. A channel is refused: disconnect it or mute its voice instead. |
| `{"SetMuted":[TARGET,true]}` | Mute notifications, or with `false` unmute them. |
| `{"SetVoiceMuted":[TARGET,true]}` | Mute voice, or with `false` unmute it. |
| `{"SetReadAloud":[TARGET,true]}` | Reads its messages aloud, or not; `null` follows the app's own setting. |
| `{"SetVolume":[TARGET,150]}` | A conversation's volume on every device of your account, 0 to 200; 100 plays it as it comes. A contact's is their voice everywhere, channels included. |
| `{"SetLocalVolume":[TARGET,150]}` | This computer's own volume for a conversation, 0 to 200; `null` follows the account's. |
| `{"SetPinned":[TARGET,true]}` | Pins a conversation on every device of your account, or not. |
| `{"SetLocalPinned":[TARGET,true]}` | Pins it on this computer only, or not; `null` follows the account's. |
| `{"SetSort":"added"}` | Orders the lists on every device: `added`, `name`, `online_first` or `recent`. `added` is the order to start with. |
| `{"SetLocalSort":"name"}` | Orders them on this computer only; `null` follows the account's. |
| `{"SetUnreadFirst":true}` | Puts the conversations with anything unread or missed first, after the pinned ones: on this computer while it keeps its own order, or else on every device. |
| `{"ChannelStaff":"Lobby"}` | Asks for a channel's staff and rules, as a `ChannelStaff` event, and says nothing. |
| `{"Report":{"who":"sam@example.org","conversation":TARGET,"reason":"...","quoted":"..."}}` | Tells the server's moderators about someone. `conversation` and `quoted` are optional. |

## You and this computer

| Request | What it does |
|---------|--------------|
| `{"SetStatus":{"availability":"away","message":"at lunch"}}` | Sets your status: `available`, `away`, `busy` or `invisible`, with an optional status message. |
| `{"SetDisplayName":"Sam Jones"}` | Sets your display name; `""` for none. |
| `{"SetIdle":true}` | Says this computer is idle (`true`) or in use again (`false`); see [idle](#idle). |
| `{"SetDeafened":true}` | Deafens you, or with `false` hears everyone again. |
| `{"SetVox":true}` | Turns voice activity on, or with `false` off, on this computer. Off to start with. |
| `{"UseDevices":{"microphone":"NAME","speakers":null}}` | The microphone and speakers to use, by name; `null` for the default. |
| `{"SayListeners":true}` | Says who can hear as you start talking, or not. |
| `{"Log":"Detailed"}` | Sets the diagnostic log's level: `"Off"`, `"Normal"`, `"Detailed"` or `"Everything"`, until Hermod next starts. |
| `{"AskBot":"..."}` | Asks for the bot label; see [bots](#bots). |
| `{"PushSubscribe":{...}}`, `"PushUnsubscribe"` | Push for phones and other devices; see [push](#push). |

## Channel staff and server staff

```json
{"Moderate":{"channel":"Lobby","what":{"Kick":"sam@example.org"}}}
{"ServerChannel":["Close","Lobby"]}
{"Send":{"type":"admin","action":"approve","name":"sam"}}
```

`{"Moderate":{"channel":"NAME","what":WHAT}}` acts as a channel's staff,
as the `channel` commands do. WHAT is one of:

| WHAT | What it does |
|------|--------------|
| `"Show"` | Says the staff and the rules. |
| `{"Kick":"ADDRESS"}` | Removes someone; they can rejoin. |
| `{"KickRekey":"ADDRESS"}` | Removes someone from a private channel and moves the channel to a new key at once. They come back only with a new invite link. |
| `{"Ban":"ADDRESS"}`, `{"Unban":"ADDRESS"}` | Bans someone, or lets them rejoin. |
| `{"TalkLimit":60}` | The talk time limit in seconds; 0 for the server's. |
| `{"Staff":["ADDRESS","moderator"]}` | Sets someone's level: `owner`, `admin` or `moderator`; `null` removes them from the staff. |
| `{"Listener":["ADDRESS",true]}` | Makes someone a Listener, who hears and reads but does not talk, write or react; `false` makes them a full member again. |
| `{"KeepGuest":"ADDRESS"}` | Makes a guest a member whose time does not end. |
| `{"History":{"text_days":7,"text_count":1000,"voice_hours":24,"voice_count":100}}` | How long the server keeps the channel's history. |
| `{"Quality":{"lowest":"low","highest":"high"}}` | The voice quality members may send, from `minimal`, `ultra_low`, `very_low`, `low`, `medium`, `standard`, `high` and `uhq`; `null` for any. |
| `{"Welcome":"TEXT"}` | The welcome message; `""` for none. |
| `{"MemberInvites":true}` | Whether members who are not on the staff may invite people to a private channel. |
| `{"Reports":true}` | Whether members may send reports to the channel's staff. |
| `{"JoinRequests":true}` | Whether people who see the channel on the public list may ask to join it. |
| `{"List":{"description":"TEXT"}}`, `"Unlist"` | Puts a private channel on its server's public list, with a short description, or takes it off. Owners only. |
| `"OpenToServers"` | Opens a channel that lives on its own server only to other servers. Its address changes from `&General` to `#General@example.org`. Owners only. Nothing makes it local again. |
| `{"AllowServer":"example.net"}`, `{"RemoveServer":"example.net"}`, `"AnyServer"` | The channel's list of servers. Once it has one, only people on those servers can be in the channel. `"AnyServer"` deletes the list. |
| `"Close"` | Deletes the channel for everyone without asking first here. |

`{"ServerChannel":[ACTION,"CHANNEL"]}` acts on one of the server's
channels as server staff, by its name or its ID: ACTION is `"Close"`,
`{"Remove":"NAME"}`, `{"Allow":"NAME"}`, `{"Suspend":"REASON"}` or
`"Unsuspend"`. Nobody opens a suspended channel until the suspension is
lifted. The reason, which may be `""`, goes in the server's record of what
the staff did.

`{"Send":{"type":"admin","action":ACTION,...}}` sends one of the server's
administration requests, as the `server` commands do: `state`,
`set_settings`, `set_role`, `approve`, `reject`, `approve_bot`,
`reject_bot`, `disable`, `enable`, `announce`, `set_motd`, `plan_restart`,
`cancel_restart`, `channels`, `close_channel`, `remove_from_channel`,
`allow_in_channel`, `suspend_channel`, `unsuspend_channel`, `block_name`,
`unblock_name`, `resolve_report`, `delete_report`, `forward_report`,
`warn`, `suspend`, `unsuspend`, `restrict`, `unrestrict`,
`set_local_account`, `set_private_channels` and `set_channel_members`.
Their fields are the `AdminRequest` type in
`protocol/crates/hermod-proto/src/lib.rs`. The answer comes as an
`Admin` or `ServerChannels` event.

`{"Send":{"type":"invite","request":{"action":"list"}}}` lists server
invites, and `{"action":"revoke","id":3}` revokes one;
`{"action":"create","uses":1,"days":7}` creates one. Its code and link
come back as an `InviteCreated` event to your program only: no other
program connected to the socket gets them, and the desktop app, when it
runs Hermod, says only "Created invite N."
`{"Send":{"type":"list_devices"}}` lists your devices, as a `Devices`
event.

`{"PairTicket":{"minutes":30}}`, for one of the server's Owners, makes a
pairing ticket, which lets one other server pair with this one, so that
each is on the other's allow list. It lasts from 1 to 1440 minutes, 30
if you leave `minutes` out. It comes back as a `PairTicket` event.

## Links, listening and other servers

| Request | What it does |
|---------|--------------|
| `{"AskJoinLink":"LINK"}` | Asks before joining a channel from a link, as a `Confirm` event that says what the channel is. Answering yes sends `JoinLink`. |
| `{"CreateChannelLink":{"channel":"Lobby","terms":TERMS}}` | Makes an invite link to a private channel, which comes as a `ChannelLink` event. TERMS is `{"expires_in":604800,"uses":25,"label":null}`: seconds it lasts and people it lets in, `null` for no end, with optional `"guest":SECONDS` for a guest pass and `"listener":true` for Listeners. |
| `{"ChannelLinks":"Lobby"}` | Lists a channel's open invite links, as a `ChannelLinks` event. |
| `{"RevokeChannelLink":{"channel":"Lobby","link":2}}`, `{"RevokeChannelLinks":"Lobby"}` | Revokes one invite link, by its number in the list, or all of them. |
| `{"PublicChannels":null}` | Asks for your server's public list of channels, or with a domain, such as `"example.net"`, another server's. It comes as a `PublicChannels` event. |
| `{"AskToJoin":"NAME"}` | Asks the admins of a private channel on a public list to let you in. They see your address. |
| `{"JoinRequests":"Lobby"}` | For a channel's admins: who waits to join, as a `JoinRequests` event. |
| `{"AnswerJoinRequest":{"channel":"Lobby","who":"sam@example.net","let_in":true}}` | Lets someone in, with an invite, or declines them. |
| `{"SetNickname":{"channel":"Lobby","nickname":"Ops"}}` | Gives a channel a name of your own, shown before its real one, on your own devices only; `null` takes it away. |
| `{"AddContactLink":"LINK"}` | Follows a contact link (`hermod://contact/DOMAIN/NAME#TICKET`): sends that account a contact request that reaches them whatever requests they take otherwise. |
| `{"ContactLink":{"Create":TERMS}}`, `{"ContactLink":"List"}`, `{"ContactLink":{"Revoke":2}}`, `{"ContactLink":"RevokeAll"}` | Makes, lists or revokes your contact links. A new one comes as a `ContactLink` event, the list as `ContactLinks`. |
| `{"SetConnected":[TARGET,false]}` | Disconnects a channel for your whole account, or with `true` connects it again. Nothing comes from a disconnected channel live, and what was said meanwhile comes from its history when you connect it. A contact is refused. |
| `{"SetAllConnected":true}` | Connects every channel, or with `false` disconnects every one. |
| `{"Listen":{"mode":"scan"}}` | How your account listens to its channels: `all`, `one` (one channel at a time) or `scan`. `all` is the mode to start with. |
| `{"Listen":{"scan_add":"Lobby"}}`, `{"Listen":{"scan_remove":"Lobby"}}` | Adds a channel to the scan list, or takes it off. |
| `{"Listen":{"priority":"Lobby"}}` | The scan list's priority channel, whose voice cuts in on another's; `null` for none. |
| `{"Listen":{"hold":4}}` | The hold time, 0 to 30 seconds: how long the push-to-talk key stays on a channel after a voice ends there. 4 to start with. |
| `{"Listen":{"talk_back":true}}` | With all channels, whether the push-to-talk key talks to the channel last heard for the hold time. Off to start with. |
| `{"Listen":{"announce":"sound"}}` | How a change of channel for the push-to-talk key is announced: `speech`, `sound` or `off`. `speech` to start with. |
| `{"Listen":"show"}` | Says how your account listens. Every `Listen` request is answered with a `Listening` event. |
| `{"SetPlayMissed":true}` | Plays missed voice messages from contacts by themselves when the app connects again, or with `false` has them wait. Off to start with. |
| `{"SetKeep":{"text_days":7,"text_count":4294967295,"voice_hours":24,"voice_count":4294967295}}` | **Keep on the server for**: how long your server keeps your history in every conversation, on every device of your account. Use one of the app's choices within what your server keeps; 4294967295 in all four fields is as long as the server allows, the default. A `Keep` event answers. |
| `{"SetInvitesFrom":"server"}` | Whose contact requests and channel invites reach you: `anyone`, `server` or `contacts`. `anyone` to start with. |
| `{"Block":{"person":"sam@example.net"}}`, `{"Block":{"domain":"example.net"}}` | Takes no more contact requests or channel invites from a person, or from everyone on another server. They are not told. `Unblock` takes the same and lets them through again. |
| `"ListBlocked"` | Says whom you block. |
| `{"SetLocalAccount":{"on":true}}` | Makes the account local. Send `false` to allow other servers again. When asked, show the full `Confirm` question and return its command unchanged only on approval. Its review id applies once to the listed channels. Owned channels stay out of reach. The others in the review are left. A new review replaces an earlier one. Only server Admins can undo a restriction they imposed. See `LocalAccount`. |
| `{"SayServers":true}` | Always says which server someone on another server is on when they talk, write or nudge, or with `false` only the first time in each conversation and when two people there share a name. Off to start with. |

## What the socket does not take

Not taken: linking a device, new keys, recovery, changing the password,
logging out a device, logging out, two-step verification, and any other
account request. Marking a contact verified and accepting a contact's new
keys are not taken either: trusting someone's keys is for you to decide,
after comparing safety words, not for a script. These are done in the
program running Hermod, which alone shows the codes and recovery key
words they involve. A refused
request gets this back, to your program only:

```json
{"Say":"That can only be done in the program running Hermod."}
```

Some events stay with the program running Hermod too: the login token,
a new recovery key, a login link for another device, and two-step
verification's setup key and backup codes. A new server invite's code
and link go to no program on the socket unless it asked for that invite.

Everything else the app is told goes to programs connected to the
socket. That includes a new channel link, a new contact link and a new
pairing ticket, when you or a script make one. A link to a private
channel holds the channel's key and a join ticket. Only programs that
run as you can connect, and such a program can already read your
history and join channels through the socket, so these are not kept
from it. What stays with the program running Hermod is what would let
someone take over the account.

On a device not linked yet, a program connected to the socket
gets this instead of the code to link it:

```json
{"Say":"This device is not linked to your account yet. Link it, recover the account or start over in the program running Hermod. For Hermod running in the background, stop it, then run hermod-cli on its own."}
```

## Events

Each event is one line. Those with nothing in them are a JSON string,
such as `"Reconnecting"`; the others an object with the event's name, such
as `{"Say":"..."}`.

| Event | What it says |
|-------|--------------|
| `Connected` | Logged in: `name`, `address`, `server`, `role` (your place on the server's staff, if any), `quic`, `web` (the server has its web pages) and `resumed` (back after a lost connection). |
| `"Reconnecting"` | The connection was lost or the server is restarting; Hermod is getting it back. |
| `Closed` | The session is over; the text says why. When the program serving the socket stops, the socket closes. |
| `LoginRefused` | The server turned the login down: `"Invalid"`, `"Blocked"` or `"ForNow"`. `Closed` follows. |
| `SecondFactorNeeded` | The login asks for a two-step verification code: `totp` (an authenticator app is on) and `problem` (what was wrong with the code before). |
| `SignupPending` | A new account waits for an admin's approval: `address`. |
| `"PasswordChanged"` | The password was changed from the program running Hermod. |
| `"Linked"` | This device has the account's keys now. |
| `"LinkRequested"` | A new device of the account waits to be linked. |
| `Say` | What the app announces, as text. |
| `Warning` | Something important enough to stop and tell you, such as someone who should not be in a conversation. |
| `Notify` | What would make a desktop notification: `title` and `body`. It comes for a message, a reaction to your own, a nudge, a contact request or an invite; never for a conversation with notifications muted, nor while you are busy. |
| `OwnStatus` | Your status: `availability` and `message`. |
| `OwnProfile` | Your `display_name`. |
| `OwnBot` | Whether your account has the bot label (`bot`), and whether it asked and waits (`pending`). |
| `Lists` | Your conversations, in the lists' order: `channels` and `contacts`, each with its name, who is online, mute, volume and pin. |
| `Invitations` | Channel invites `waiting` (each with `id`, `from`, `address`, `channel`, `private`, `contact`, `verified`, `maker` and `on`), `auto_join`, and `from`: whose contact requests and invites reach you. |
| `Blocked` | Whom you block: `people` and `domains`. |
| `ContactRequests` | People who added you and wait for an answer: `waiting`, each with `name`, `address`, `display_name` and `since`. |
| `LocalAccount` | Whether your account is local to its server: `on`, `locked` (the server's admins set it) and `domain`. |
| `PlayMissed` | Whether missed voice messages from contacts play by themselves: `true` or `false`. |
| `Deafened`, `Vox` | Whether you are deafened, and whether voice activity is on: `true` or `false`. |
| `Sort` | How the lists are ordered: `account`, and `here` for this computer's own order, or `null`; `unread_first` when Unread first counts here. |
| `Talking` | Whether you are talking: `on`, `to` and `scripted`. |
| `TalkTargets` | Where talking goes: `mode`, `selected`, `last_heard`, and `held`, the channel the push-to-talk key talks to for now while you scan or talk back. |
| `VoiceInput` | Limits for the selected conversation or the home server. `highest` is a quality, `shortest` is a packet length in milliseconds, `channel` is the optional quality range, and `adapted` records the quality choice, optional fixed packet length and automatic step when below the first step. |
| `ServerTalkLimit` | The home server's talk limit in seconds, at login and when it changes. |
| `Listening` | How your account listens to its channels: `mode`, `scan`, `priority`, `hold`, `talk_back` and `announce`. |
| `Secured` | A conversation's encryption is set up on this computer: TARGET. |
| `Item` | A history item came or changed: `conversation`, `item` and `live` (it arrived now, rather than coming with the history). |
| `History` | A conversation's history on this computer, oldest first: `conversation` and `items`. |
| `ItemRemoved` | A history item is gone: `conversation` and `id`. |
| `Missed` | Missed voice messages, per conversation: a list of `[TARGET, count]`. |
| `Unread` | Messages not yet read on any of your devices, per conversation: a list of `[TARGET, count]`. |
| `Nudged` | Someone nudged you or a channel you are in: `conversation` and `from`. |
| `Announcement` | From the server's admins, to everyone: `text` and `at`. |
| `AdminWarning` | A warning from the server's admins, to you alone: `text` and `at`. |
| `Motd` | The server's message of the day, or `null`. |
| `ServerName` | The server's name, as its owners set it, or `null`. |
| `Keep` | **Keep on the server for**: `keep`, how long the server keeps your history; `most`, the most it keeps, which the choices stay within; and `changed`, when this or another device of your account just changed it. |
| `Retention` | A conversation's **Keep on the server for**: `conversation`, `retention`, and `changed`, false when its room opens and true when the setting changed. |
| `Audience` | Who can hear a conversation: `conversation`, `hearers` (each with `address`, `display_name`, `devices`, `bot`, `verified` and `online`), `online`, `strangers`, `disconnected` (members who disconnected the channel) and `elsewhere` (members who play another channel now). |
| `ChannelLink` | A channel's link: `channel`, `link`, `private` and `about`. |
| `ChannelLinks` | A channel's open invite links: `channel`, `links` and `lines` to say or show. |
| `ContactLink` | A new contact link: `link` and `about`. |
| `ContactLinks` | Your open contact links: `links` and `lines`. Never a link itself. |
| `PublicChannels` | A server's public list of channels: `domain` (`null` for your own server), `channels`, `more` and `lines`. |
| `JoinRequests` | Who waits to join a channel you are an admin of: `channel`, `waiting`, `lines` and `asked`. |
| `PairTicket` | A new pairing ticket, shown this once: `ticket`, and `about`, which says when it ends and what to do with it. |
| `Confirm` | Hermod asks first: `question`, and `command`, sent back if the answer is yes. |
| `ChannelStaff` | A channel's staff, owners first, and its rules in words: `channel`, `staff` and `summary`. |
| `SafetyWords` | The safety words to compare with a contact or a channel member: `contact`, `words`, and `member` when they are no contact (`contact` is then their address). |
| `KeysChanged` | Someone's keys changed: `contact`, and `verified`. For a channel member who is no contact, `contact` is their address and `channel` names the channel, once for each channel they are in. If they were verified, their audio is held until you accept the new keys. |
| `AdminChanged` | Your place on the server's staff changed: `role`. |
| `Admin` | For server staff, what their role lets them see: `pending`, `accounts`, `bots`, `settings`, `reports`, `report_numbers`, `more_reports`, `blocked_names` and `domain`. |
| `ServerChannels` | For server staff, the server's channels. |
| `InviteCreated` | To your program only, the server invite it asked for: `invite` (with `id`, `uses_left`, `used`, `created_at`, `expires_at` and `by`), `code`, `link` and `scripted`. The code and link are shown this once. |
| `Devices` | Your logged-in devices, newest first. |
| `Invites` | The server invites you may see. |
| `PushKey` | The server's push key, or `null`; see [push](#push). |

Reports have events of their own: `ReportReview`, `ReportDrafts`,
`SentReports`, `ChannelReports`, `ChannelReportArrived` and
`ChannelLimits`. The `Event` type gives their fields.

## Idle

A program that knows when its computer is idle can say so with
`{"SetIdle":true}`, and `{"SetIdle":false}` when it is in use again:
while your status is available, this device then shows as away. Busy and
invisible stay as they are. The desktop app does this itself, with **Away
when idle...** in the **Status** menu (see [the desktop
app](desktop-app.md)).

## Bots

A program built on Hermod, such as a bridge to another service, a voice
assistant or an agent, asks for the bot label on its account, saying what
it does and who runs it:

```json
{"AskBot":"A bridge to the weather radio, run by Kim."}
```

The request waits for a server Admin, who reads that and approves or
rejects it. Once approved, people see ", bot" after the account's name in
their lists and in who can hear. `{"AskBot":null}` removes the bot label,
or withdraws the request. The apps people use offer no way to ask: it is
for programs, so people know when they are talking to one.

## Push

A phone or another device woken by push (UnifiedPush or Web Push) sends
`PushSubscribe` each time it starts, before or after logging in, with
what its push distributor gave it; the login must be saved on the device.
The engine remembers the latest push setting in memory until you
close it, including while it waits for a login code. Reconnecting renews
the subscription and the watches on your rooms. If you turn push off
while disconnected, the engine tells the server when it reconnects.
Only the home server receives the subscription. It can link each watch
to the saved login. Removing the login or sending `PushUnsubscribe`
clears the subscription and all its watches, including remote rooms.
While subscribed, Hermod watches open conversations, so talking there
wakes it while it is not connected, and the server also pushes when a
contact request or invite arrives. The push names no one and nothing
that was said. `PushKey` comes after each login with the server's key for
the distributor, or `null` when the server sends no pushes. Waking needs
no request: start and log in as usual, and missed voice messages come as
always.

```json
{"PushSubscribe":{"endpoint":"https://push.example.org/up/abc","p256dh":"BASE64URL","auth":"BASE64URL"}}
"PushUnsubscribe"
{"PushKey":"BASE64URL"}
```

## From a shell on Linux

`hermod-cli` one-shot commands work through the socket, whichever
Hermod serves it:

```sh
hermod-cli talk Lobby
sleep 3
hermod-cli stop
```

`hermod-cli talk status` says whether you are talking and where talking
goes, one `name: value` line each:

```sh
if hermod-cli talk status | grep -q '^talking: no$'; then
    echo "Not talking."
fi
```

See [talk commands](terminal-clients.md#talk-commands),
[one-shot commands](terminal-clients.md#one-shot-commands), and
[talking with your desktop's keys](terminal-clients.md#talking-with-your-desktops-keys)
for binding keys under Wayland. With the systemd user socket enabled, the
first use starts `hermod-cli daemon` by itself; see [running in the
background](terminal-clients.md#running-in-the-background).

## From a shell on macOS

The terminal clients are not made for macOS, so a script talks to the
socket itself. This one, in the Perl that comes with macOS, talks in
Lobby for three seconds, then stops:

```sh
perl -MIO::Socket::UNIX -e '
    my $path = "$ENV{HOME}/Library/Application Support/Hermod/control.sock";
    my $s = IO::Socket::UNIX->new(Peer => $path)
        or die "Hermod is not running: $!\n";
    $s->autoflush(1);
    # On Ctrl+C too, so the microphone is never left on.
    $SIG{INT} = sub { print $s qq("TalkStop"\n); exit 1 };
    print $s qq({"TalkStart":{"kind":"channel","name":"Lobby"}}\n);
    sleep 3;
    print $s qq("TalkStop"\n);
'
```

## From PowerShell on Windows

This script talks in Lobby for three seconds, then stops:

```powershell
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$name = "hermod-control-$sid"
$pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', $name, 'InOut')
$pipe.Connect(2000)   # fails if Hermod is not running
$writer = New-Object System.IO.StreamWriter($pipe)
$writer.NewLine = "`n"
$writer.AutoFlush = $true
try {
    $writer.WriteLine('{"TalkStart":{"kind":"channel","name":"Lobby"}}')
    Start-Sleep -Seconds 3
} finally {
    # Runs on Ctrl+C too, so the microphone is never left on.
    $writer.WriteLine('"TalkStop"')
    $pipe.WaitForPipeDrain()
    $pipe.Dispose()
}
```

Always send `"TalkStop"` when your script ends, even when it is
interrupted, as above.

## Web links

The app reads shared HTTPS links without opening the page. When the
server does not publish its web pages, it creates app links instead.
Login links always use `hermod://`.

A private `ChannelLink` event with a web link also supplies `app_link`
for the same ticket. Whoever runs your server could change the page
and use this link to join. Keep both forms out of logs and history.\n