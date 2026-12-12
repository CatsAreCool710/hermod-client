# Changelog

What changed in each release of the Heimdall desktop app and terminal clients. Each version starts with Breaking changes, what stops working with older apps or servers, and Upgrading, what to do when moving to it, when it has any. Its changes are then grouped as Added, Changed, Removed, Fixed and Security, in the style of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), one line each; the [user guide](docs/index.md) has the details. Dev builds also list their own commits. Versions follow [Semantic Versioning](https://semver.org).

## [0.1.0] Unreleased

### Breaking changes

- The apps need a Heimdall server of the same release. Before version 1.0, the protocol changes between releases while its version on the wire stays 1, so an older server or app may refuse to connect, or work only in part.
- Contact requests and channel invites now name the server that hosts the conversation. Apps from before this change cannot read those from apps after it, or the other way around, and a request still waiting when you update is lost: send it again.
- Reports have a new form, so an app from before this change cannot send a report to a server after it, and a moderator's app from before it cannot read reports. In the terminal clients, `report` no longer takes a reason after the name: `contact report-here`, `contact report-named`, the same two under `channel` and `history`, and `server dismiss` are gone. Use `here`, `named` and `note TEXT` after `report`, and `server resolve` or `server delete-report`. `channel report` now reports the channel, not someone in it.
- Staff deletions in a channel on another server are signed in a new way, so they need a server and apps from after this change.

### Upgrading

- Update the server first, then the apps. Settings and sound packs are kept. Before 1.0, an update may still mean logging in again, linking a device again, or losing the history kept on it.

### Added

- The desktop app, built with native controls so screen readers work with it, speaking announcements through them; heimdall-cli, a terminal client made for console screen readers, with plain lines, F1 to talk and F10 to quit; and heimdall-tui, a terminal app with heading and status bars.
- Push-to-talk in channels and with contacts, end-to-end encrypted, with talk tones, Reply to talk back to whoever talked last, and Talk or stop talking.
- The push-to-talk key, the backtick by default, changeable in File, Settings; keys the screen reader needs are refused. A global push-to-talk key that works from any app, none by default, and a choice of holding it to talk or pressing it to start and stop.
- Voice activity, off by default: talking starts when you speak and stops when you go quiet, with six sensitivities and how long a pause ends it.
- Logging in with a password, a login link, two-step verification, or Log in with your browser through your server's web page, where passkeys and password managers work; `--browser` in the terminal client. A phone logs in with a QR code from the desktop app.
- Creating an account, inviting people, changing the password, linking devices with a code, managing devices, and a recovery key, from every app.
- Channels and Contacts on their own tabs, with who's online, unread messages and missed voice, pins on the account or this computer only, a choice of order, contact requests, and Echo to test with.
- Messages, nudges, replies, reactions, the history of each conversation, and Play missed voice messages, which can play faster with their pitch kept.
- Mute voice and Mute notifications for each conversation, its own volume on this computer, Deafen, and Who can hear.
- Status: Available, Away, Busy or Invisible, with a profile, and Away when idle.
- Safety words to verify a contact.
- Settings, Input and Output: the microphone and output devices and their volumes, noise suppression, echo cancellation and automatic gain, off by default, six voice qualities from Ultra low to High, what happens when this device is too slow, and full or half duplex.
- Sounds: built-in sound styles, Dispatch radio by default, sound packs, each sound changeable or turned off, and sounds for replies, reactions, contact requests and deafening.
- Desktop notifications, the notification area, emoji, and starting at login.
- Server roles, Owner, Admin and Moderator, each with the server's tools they may use under Admin: Reports, channels, sign-ups, accounts and their roles, bot requests, announcements and the message of the day, and restarts; Server settings for owners, with the server's name and its talk time limit.
- Channel staff levels, Owner, Admin and Moderator, and the Channel menu for them: kick, ban, the channel's settings with its own talk time limit, invite-only or public, its staff, and Delete channel for its owner.
- Reports to your server's moderators, about a person or a channel: you choose what happened from seven kinds, check which items of the conversation are sent, with or without the recordings of voice messages, add a note, and read the whole report before it goes. Nothing is sent that you did not check. What is sent is plain words and plain recordings, never signed messages. In the desktop app, Report on an item, Report someone and Report this channel open the dialog, and Review shows the report before Send; in the terminal clients, `history report N`, `contact report` and `channel report` show it and send it when you type `yes`; Control+R on an item in heimdall-tui.
- Warnings, suspensions and being kept out of public channels. A warning from your server's admins is said once, with the announcement sound: "Warning from example.org's admins: TEXT". A suspended account is logged out and told "Your account on example.org is suspended until 19 December 14:00. The admins said: REASON.", and the app keeps its saved login for when the suspension ends. An account that is kept out of public channels is told "An admin of example.org keeps your account out of public channels.", and the channels stay in its list.
- For server staff: Warn, Suspend, End the suspension, Keep out of public channels and Let back into public channels, in Admin, Accounts and from a report with Act on the account; and `server warn NAME TEXT`, `server suspend NAME TIME [REASON]`, `server unsuspend NAME`, `server restrict NAME [REASON]` and `server unrestrict NAME` in the terminal clients, where `#N` in place of the name means whoever report N is about.
- A second report about the same person or channel within a day is added to your first, and the app says "Added to your earlier report about Kim."
- Reports you sent, under File in the desktop app and `account reports` in the terminal clients: each report your server holds from you, and whether it was received, looked at or taken back. Withdraw, or `account reports withdraw N`, takes one back while no moderator has resolved it. You are told when a moderator has looked at a report, never what they did.
- For server staff: Read, Resolve, Pass on and Delete in Admin, Reports, and `server report N`, `server resolve N acted`, `no-action` or `false`, `server delete-report N` and `server forward N`. Staff see the items the reporter chose and nothing more of the conversation; recordings stay on the server.
- Conversations across servers, where your server has federation on: messages, replies, reactions, nudges, status and stored history with contacts on other servers, and channels on other servers, joined as `Lobby@example.org`, by link or by invite, and listed as "Lobby on example.org".
- Channel staff on other servers: an owner can put someone on another server on a channel's staff, and they kick, ban, change the rules, set the welcome message, take over from whoever is talking, delete messages, make the channel invite-only or public, and delete it, from their own server. A ban can name a whole server: `channel ban @example.net`, or `@example.net` in Ban someone.
- A channel on another server is said as "Lobby on example.org" in every announcement: messages read out as they come, nudges, reactions, notifications, solo and clearing its history.
- The server of someone on another server is said the first time they talk, write or nudge in a conversation, as in "Kim from example.net talking in Lobby", and after that just their name, unless someone else there goes by the same name. Lists still show "Kim (example.net)". Settings, Talking, "Always say which server someone on another server is on", or `settings set say-servers on`, says it every time; off by default.
- Messages that wait: a message written while the server that hosts the conversation does not answer is kept on the device, reads "waiting to send" in the history, and goes by itself when the conversation is back, "Sent your waiting message to Lobby on example.org." After one hour it reads "not sent" and the app says "Not sent: example.org did not answer." Deleting a waiting message stops it from going.
- A warning when the people in a conversation no longer see the same conversation, which a faulty or hostile server could cause: "Warning: people in Lobby do not see the same conversation. Its server may be faulty or hostile. Nothing more will be sent there until it is fixed." Nothing is sent there until everyone has the same state of the encryption again.
- Reports across servers: when the person you report, the channel or the conversation is on another server, you choose whether your server's moderators may pass the report on to that server's, whether with your name, and whether with your note: three checkboxes in the desktop app, and `here`, `named` and `with-note` in the terminal clients. By default it may be passed on, without your name and without your note. In a report that is passed on, your own items read "The reporter" and items from anyone but the person reported read "Another member". Server staff pass a report on with Pass on in Admin, Reports, or `server forward N`, once, and only if its reporter allowed it.
- Talking across servers: push-to-talk and voice messages with contacts and in channels on other servers. The server that hosts the conversation gives the floor, and the app says "Waiting for example.org." when that takes longer than one second. Your own server keeps voice messages for you and sends your push notifications. Voice between servers needs QUIC on both: without it the app says "Can't talk: the voice link to example.org is not open.", and messages still work.
- Which servers a channel takes people from: a channel's owners and admins can list the only servers its people may be on, with Allow a server, Take a server off the list and Allow any server in Channel settings, and `channel allow-server`, `channel remove-server`, `channel any-server` and `channel servers` in the terminal clients. People on other servers are removed and cannot rejoin, and Channel info shows the list. A channel has no list to start with.
- An invite to a channel is not sent to someone who is banned there or whose server the channel does not take people from; the app says so.
- When the server that hosts a conversation cannot be reached, the app says so once, the conversation reads "cannot be reached" in the list, and it comes back by itself. Messages a server had to drop while yours was out of reach show as a gap in the history list.
- A control socket that scripts and other programs use to work a running Heimdall.
- A Windows installer, for the current user with no administrator rights, that updates an installed Heimdall in place; a portable zip that keeps all its data in its own folder; a Linux download; and Arch packages.
- Connecting over QUIC first, so lost audio is skipped instead of stalling, falling back to the WebSocket when UDP is blocked, and keeping the session through a lost connection.
- Each build's version, commit and protocol, in `heimdall --version` and Help, About Heimdall.
- A user guide, in docs/, with a guide to making sound packs.
- Contacts on other servers, where both servers have federation on: add someone by their whole address, as in `kim@example.net`, answer their contact request, and compare safety words. The app says why when it cannot: "You can't add kim@example.net: your server does not talk to example.net."
- Blocking a person, or everyone on another server: Block in Invites and requests, Conversations, Blocked people and servers, and `block`, `unblock` and `blocked` in the terminal clients. They are not told.
- A choice of whose contact requests and channel invites reach you: anyone, people on your server, or your contacts, in File, Account, Invites and as the `invites-from` setting. `requests` in the terminal clients lists contact requests and channel invites together.

### Changed

- Every built-in sound, in every style, plays equally loud.

### Fixed

- A message written just after a channel changed its key (made invite-only or public, or someone banned from an invite-only channel) waits on your device until the people who were connected to the channel have joined it again, for 10 seconds at most. The app says "Waiting to send to Lobby: the channel changed its key, and its people are joining again." Before, the message went at once, and people whose apps had not joined again yet, mostly those on other servers, could never read it, or the app refused it with "Encryption for Lobby is still being set up." Someone who was not connected when the key changed still cannot read what was sent before their app joins again: an app cannot encrypt for a device that has not joined.
- A browser login stays logged in when Stay logged in is checked, asks whether to stay logged in when it wasn't, and sets up a first device's keys.

### Security

- The warning that people do not see the same conversation names who has another state in a channel: "Warning: you and Sam do not see the same conversation in Lobby." It said "people in Lobby" before, so staff could not tell whom to remove when one person's app caused it.
- An app that reports another state of a conversation and then sends a message that opens with your state is no longer believed until the encryption next changes, and the warning it caused ends. An app can still cause the warning by reporting a state that does not exist and sending no messages: your app cannot check a state it does not have. The guide says what staff do then.
- When a channel's staff delete someone else's item in a channel that another server hosts, the app signs the deletion for that item, by the hash of what the servers keep of it. The staff member's own server passes the request on, and could point it at another item of the channel before. An item saved before this update is deleted on people's devices only, and the app says so.
