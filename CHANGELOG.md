# Changelog

What changed in each release of the Hermod desktop app and terminal clients. Each version starts with Breaking changes, what stops working with apps or servers of the version before, and Upgrading, what to do when moving to it, when it has any. Its changes are then grouped as Added, Changed, Removed, Fixed and Security, in the style of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), one line each; the [user guide](docs/index.md) has the details. The first release has no version before it, so its entry describes what the apps do, grouped by subject. Dev builds also list their own commits. Versions follow [Semantic Versioning](https://semver.org).

## [0.1.0] Unreleased

- Input keeps every voice preference available and shows the quality and packet length for the selected conversation. The readout follows live host limits, channel rules and automatic connection adjustments.

- Make the report review test wait until the sender's device has its message's number before deleting it.

- Make the report draft test wait for the server to store the report and cover quitting both before and after the acknowledgment reaches the app.

- Give the push-to-talk lock time and release delay sliders distinct labels on Windows. Show the current value in milliseconds below each slider, including Off at zero.

- Fix two voice test failures. Wait for the microphone to start before releasing a turn that needs audio, and measure sound when the speaker actually gets it. Playback in the apps is unchanged.

- Build the Kotlin bindings generator without compiling a fourth copy of the engine for the build computer.

- Let short voice turns count together toward automatic quality changes, leaving out idle time and starting fresh on reconnect.

- Add UHQ at 72 kbit/s and improve Medium, Standard and High. Standard starts at 36 kbit/s in 10 ms packets and can recover a full wideband frame at 40 ms. Automatic quality still starts at Standard.

- Finish sending and playing the last samples of a turn, including in Echo and recordings. The desktop and terminal UI offer a hold-to-talk release delay, off by default.

- On Windows, Ctrl+A selects text in single-line fields and read-only boxes are reachable by Tab. Linux adds one-step Undo for ordinary text fields. The message field keeps Backspace and Delete even as talk keys.
- The desktop title names your server once. Contact lists, requests and invitations use short local names, keeping the server for people elsewhere and full addresses for identity checks.

- Start desktop and phone login with the server. Continue to browser sign-up or login, keep device codes available and use the app forms when discovery reports no web pages.

- Open and share HTTPS invites, contact links and channel links. Private channels also offer an app-only link with the same ticket. Login links stay app-only.

- Keep each microphone's echo reference separate from other sessions and sound previews. Use the speaker's exact sample rate for echo cancellation.

- Measure network timing separately for each live turn. A delayed voice no longer makes other speakers or later turns wait longer.

- Keep quiet passages in recorded voice messages and wait for the speakers to finish. Stopping cuts queued audio immediately. The last-second rule counts only what played.

- Keep voice and Echo working when a microphone clock differs from the system clock or wraps during a turn. Check Android timestamps against the input queue. Explain an empty recording.

- Make the contact, moderation and voice tests wait for device events. Check that a remote moderator receives a message delivered before the ban update exactly once.

- Wait for numbered turns and messages, saved read marks and completed shutdown in the client tests. Verify Solo and Deafen against actual playback.

- Record the three tested revisions with CI builds and downloads. Verify the macOS disk image before publication.

- Use private channel, Join channel, Find public channels, Ask to join and On this device consistently in desktop and terminal text.

- Scroll within wrapped entries in the terminal UI, keep hidden email labels readable, and list device and account settings separately with `settings list` and `account settings`.

- Choose members or contacts when inviting, reporting or moderating. Review sign-ups in one list, filter staff account actions and edit personal choices directly in Channel settings. Add distinct keyboard access keys.

- Show dialog feedback in Activity and password errors in the form. Moving focus no longer replays speech. File > Repeat last announcement repeats one announcement on request.

- Keep filtered contacts available for invitations and read-aloud preferences. Scope server information to the open dialog and preview sounds without changing the saved pack or mixer until Apply or OK.

- Group Account into nine tabs. Change and verify email on one page, view devices and scan settings in place, and cancel a pending web deletion. Validate Profile before applying other edits and preserve changes from other windows.

- Build Settings pages on first visit and load device lists, sound packs, login state and notification permission in the background. Keep edits and focus when results arrive. Jump to numbered tabs with Ctrl and a digit in Settings and Account.

- Open Edit welcome message from the Channel menu or Channel settings, Rules. Channel Admins and Owners can edit the current message or clear it.

- Keep spoken announcements, channel welcomes and the message of the day out of diagnostic logs, even with detailed tracing.

- Count a spoken message as read on other devices only when the speech service confirms the whole line finished. This now builds on macOS and matches each callback to its message even when replies arrive out of order.

- Ask to unlock the credential store when access is denied. Never create a replacement key for an existing device database or history.

- Release the previous playback stream when switching to a recording that is still downloading.

- Play and download missed recordings in timestamp order, with the item number breaking ties even when senders' clocks differ.

- Stop a phone turn when its input disappears and wait for the next press before opening another microphone.

- Retry text that beats a channel membership change to this device and keep its place in history until verification.

- Say which rules, welcome message or invitations still need attention when a new channel loses its connection. Stop waiting for an unconfirmed invitation or link after 30 seconds.

- Keep device settings through the login code prompt. Renew push and room watches on reconnect and honor a request to turn push off while offline.

- Use microphone capture times for push-to-talk, including Echo. Wait for the last in-turn samples and finish partial processing frames once. Let Android open input while waiting for a grant.

- Keep the report draft when its retention periods change during review, so a closed dialog does not lose the reporter's selections.

- Make double-tap locking optional in hold mode. Set the desktop slider or `talk-lock-ms` from 0 (off, the default) to 1,000 milliseconds between presses. Only a granted turn can lock. Releasing before permission cancels the request on desktop, in the terminal and on Android.

- Use the shared freeze rule for protocol version changes.

- Represent a pending handshake or succession lookup as one step in private restart review.

- Show the report recipients, selected attachments and the home server's actual retention periods before Send. Request a new review if those periods change.

- Stop waiting for list saves, read positions and missed voice pages after 30 seconds. Explain a reconnect and retry from saved progress. Refuse oversized encrypted lists before transmission.

- Keep the original press until its grant or refusal. A repeated start while waiting no longer announces a live microphone. A refused press ends on the phone too.

- Keep channel changes across reconnects and confirm only the exact signed change. Give each edit a deadline and announce pending, confirmed, uncertain and refused results.

- Judge signed group changes by the device clock and time room bindings with a monotonic clock.

- Verify the signed creation record before joining by name and check invitation and link pins before accepting channel staff. Wait when the chain is missing or inconsistent.

- Remove conversion of pre-v4 groups. Each occupied place now has an exact entry epoch.

- Use one push subscription per saved login on the home server. Removing the login clears all its room watches.

- Channel info waits for your own changes to the rules and staff to settle before reading them back.
- Talking or stopping playback can interrupt an automatic download right up to playback. The app announces the voice message when it starts playing.

- Releases and dev pre-releases carry the macOS disk image, and wait for the macOS tests.

- Reconnecting while a recording finishes now counts it once in the catch-up announcement. A channel's messages no longer get stuck when a membership update arrives during reconnection.

- Stop capture at release, send the encoder's remaining audio, then give the floor back without a fixed QUIC delay. Late microphone packets and floor answers belong only to their own turn. Upgrade together with the servers and other apps.

- When a turn's last sound plays before its end signal arrives, the next voice no longer waits extra for that gap. A gap followed by more speech on the same turn still increases the buffer.

- A change in voice packet length while you wait for the floor no longer cancels your turn. Letting go before the grant still keeps the microphone off.

- The voice delay test now shows each turn's first decoded samples, playback queue, first sound and underruns.

- A new channel's talk time limit offers only what the server allows, and **The server's limit** says how long that is. The server now says its limit at login.
- Local channels shows in the sidebar to start with, like the other sections, and each section but Contacts can be turned off on this computer in **Conversations > Sections**.

- See what a server says about itself before you sign up, and later under Help > About this server or `server about`: its name, description, sign-ups, languages, location, contact, pages and version, as text.

- Owners set the server's description and the web pages' accent colors in Server settings, next to its name.

- Verify email and accept server rules during sign-up, reset a password by email and stop pending resets or web deletions on a logged-in device. Upgrade servers and apps together.

- Update the server and apps together. A release now says which voice packet was last. Listeners can finish immediately or wait up to 60 ms for missing audio while the next person answers.

- Talk pressed while a conversation checks a change, such as new rules, now waits for the check instead of being refused with "Encryption is still being set up". The app says "Checking a change in NAME. Keep holding to talk, or release to cancel.", and the turn starts when the check is done. Released first, or still checking after five seconds, the press ends.

- Stop refusing a server's key log answers when the server's clock is a fraction of a second ahead. This showed as "an encryption update was not verified" every few minutes, and as contacts waiting for a verified update. The log now says why such a check failed.

- Encryption goes by the server's clock, as measured at login, everywhere: a device clock a second, a minute or an hour off no longer stalls channel restarts, removals or member lists, or breaks setting up encryption.

- Refresh an unfinished join if another device joins while the app is downloading the group.

- Use a public or local channel name again after deletion. Reopening the app also recovers an empty entry stuck on an earlier deletion.

This is the first release of the Hermod desktop app and the terminal clients.

Data from development builds is not supported.

Delete the history, the key store and the settings that a development build left, and log in again.

### The apps

- The desktop app, built with native controls so screen readers work with it, speaking announcements through them; hermod-cli, a terminal client made for console screen readers, with plain lines, F1 to talk and F10 to quit; and hermod-tui, a terminal app with heading and status bars.
- A Windows installer, for the current user with no administrator rights, that updates an installed Hermod in place and registers it for `hermod://` links; a portable zip that keeps all its data in its own folder; a Linux download for x86_64 and 64-bit ARM (aarch64, such as a Raspberry Pi); and Arch packages, from source or from the downloads, in the hermod-pkgbuilds repository. Each download has a GitHub build attestation.
- The desktop app on macOS, for Apple silicon: `hermod-VERSION-macos.dmg` holds `Hermod.app`, ad hoc signed and not notarized, so macOS asks once, and after each update, to allow it with Open Anyway. Announcements go to VoiceOver; Settings, About and Quit are in the Hermod menu; shortcuts macOS keeps move (Control+Tab for sections, Command+Option for status, the message field and Who is online); closing the window keeps Hermod running in the Dock; an optional menu bar item; `hermod://` links; a check of the microphone permission that says where to allow it; and notifications through macOS's UserNotifications, asking permission the first time one is shown or when they are turned on, and saying where to allow them if refused.
- A control socket that scripts and other programs use to work a running Hermod.
- Each build's version, commit and protocol, in `hermod --version` and **Help > About Hermod**.
- A user guide, in docs/, with a guide to making sound packs.
- The apps need a Hermod server of the same release. Until version 1.0, the protocol changes between releases while its version on the wire stays 1, so a server or an app of another release may refuse to connect, or work only in part.
- Until version 1.0, an update keeps settings and sound packs, and may mean logging in again, linking a device again, or losing the history kept on the device.

### Accounts and logging in

- Logging in with a password, a login link, two-step verification, or **Log in with your browser...** through your server's web page, where passkeys and password managers work; `--browser` in the terminal client. A phone logs in with a QR code from the desktop app.
- A browser login stays logged in when **Stay logged in on this computer** is checked, asks whether to stay logged in when it was not, and sets up a first device's keys.
- Creating an account, inviting people, changing the password, linking devices with a code, managing devices, and a recovery key, from every app. After a password change, every app says "Password changed. Your other devices are logged out."
- A device linked to your account is said on your other devices, with its name and when, even on a device that was offline: "A new device was linked to your account: Kim's phone, today at 18:02. If this was not you, change your keys in Keys and devices." A verified contact's new device is noted quietly in your conversation with them: "Sam linked a new device."
- Status: Available, Away, Busy or Invisible, with a profile, and Away when idle. The terminal clients set Away when idle with `settings set away-when-idle`.
- An account can be local to its server: other servers are told nothing about it, not even that it exists, and it reaches no other server. Set it with **File > Account > Privacy > Local to this server** or `settings set local-account on`. A local account cannot add contacts on other servers, join channels on other servers, or use a channel that other servers can reach. The app says, for example, "Your account is local to example.org, so it cannot reach kim@example.net." or "Your account is local to example.org, so it cannot open a channel to other servers." Contacts on other servers stay in the list and read "not reachable: your account is local to this server". The app shows which channels you keep as Owner and asks before leaving the rest. You can disconnect from an empty public channel you own without giving up your place. Admins make an account local with **Admin > Accounts... > Make local to this server...** or `server local NAME`, and then only they can change it back.

### Contacts and the conversation lists

- Conversations with contacts, with contact requests, safety words to verify a contact, and Echo to test with.
- The app remembers the keys of everyone you share a channel with, as it does a contact's. When someone's keys change it says so in each channel you share, for example "Sam's keys changed in Den, perhaps because they set up the app again. Compare safety words with them if you want to be sure.", and warns before your next talk there. Verify a channel member with **Who can hear > Verify...** or `channel words`, `channel verify` and `channel accept` in the terminal clients. A verified member's audio is held when their keys change, until you accept the new ones.
- After **Change keys and unlink other devices**, your device comes back into your invite-only channels under the new keys, with no new invite link. Before, the other members' apps took it for a newcomer with no link and put it out.
- Conversation lists with who is online, unread messages and missed voice, pins on the account or this computer only, and a choice of order.
- A choice of whose contact requests and channel invites reach you: anyone, people on your server, or your contacts, in **File > Account > Contacts and invites** and as the `invites-from` setting. `requests` in the terminal clients lists contact requests and channel invites together.
- Contact links: a link that lets whoever holds it send you a contact request, whatever you chose under **Take contact requests and channel invites from**. Each link has an end (7 days by default), a number of people it lets send a request (1 by default) and an optional label. Make one with **Conversations > Share a contact link...**, the Contacts section's More options menu, **File > Account > Invites**, or `contact link` in the terminal clients; list and revoke them with **Conversations > Contact links...** or `contact link list` and `contact link revoke`.
- A contact link's ticket travels inside the encrypted contact request and your own server checks it, so a link works across servers; a blocked person stays blocked, and a local account's links work only on its own server. A contact link names your account the way addresses are compared, and following a link to someone you had asked before replaces that request.
- Where you type a person's whole address, an at sign in front is taken too, as in `@kim@example.net`. The app never shows it. A channel typed where a person is expected, and a person typed where a channel is expected, each get a message that says what to type.
- Blocking a person, or everyone on another server: **Block** in **Conversations > Invites and requests...**, **Blocked people and servers...**, and `block`, `unblock` and `blocked` in the terminal clients. They are not told.
- Blocking a whole server (`block @DOMAIN`, or **Blocked people and servers...**) also drops what the people on that server send in any channel or conversation, wherever it is hosted: their voice is not played, their messages, reactions and voice messages are not shown or kept, and their nudges make no sound. The list is kept with the account's encrypted lists, so every device follows it and no server can read or change it. They hear you in channels you share.
- A request to join a channel from someone you block is not said or shown to you as one of the channel's Admins or Owners, and missed voice messages from a contact you block do not play by themselves.

### Channels

- Channels on one server only, and channels that are open to other servers. A channel on your server only is written `&General`, and reads "General, this server only": nobody on another server can find it, join it, be invited to it or use a link to it. A channel that is open to other servers is written `#General@example.org`, and reads "General on example.org". An Owner opens a channel to other servers with **Channel > Channel settings... > Open to other servers...** or `channel open`: it moves to `#General@example.org`.
- Desktop app: **New channel...** asks **Kind of channel** first, **Private**, **Public** or **Local**, each with the most members it takes and how many you have created and can have. A public channel is open to other servers, and a local one is not. **A private channel takes people from** applies to a private channel only: **This server only**, which is the default, or **Other servers too**. The dialog opens with the invite-only choice selected.
- In the terminal clients, `channel create NAME` creates a channel on your server only, `channel create open NAME` and `channel create private open NAME` create an open one, and `channel create #NAME` and `channel create &NAME` say which by the sign. `channel join &NAME` finds only a channel on your server only, `channel join #NAME` only one that is open, and `channel join NAME` either.
- A channel on another server is written `#Name@domain`, as in `#General@example.org`. Type it that way in **Conversations > Join channel...** and in `channel join`. `General@example.org` without the number sign is refused: "A channel's address starts with #. If you mean the channel, type #General@example.org." The app says such a channel as "General on example.org". Channel names cannot start with `#`.
- **Channel info** says which a channel is. Inviting someone on another server to a channel on your server only, putting them on its staff, or changing its list of servers says "General is on this server only: people on other servers cannot join it. Open it to other servers first."
- Channels of one name are told apart. A channel is always said and shown with its kind: "test, public, this server only", "test on example.org, public" or "test, private, made by Kim, this server only". A channel's row in the conversation list starts with its name and kind, as in "Testers, public, this server only: channel, 4 can hear, 2 online". An invite-only channel reads "private" there, with who made it.
- Before joining from a link or an invitation, the app says what the channel is and who made it, as in "Join test? A private channel made by kim@example.org. It is not one of example.org's own channels.", and asks. Joining a channel from a link always asks first, in every app. As one command, `hermod-cli --yes channel join LINK` answers yes.
- Creating an invite-only channel with the name of a public channel on your server, or a name that looks like one, asks first: "There is already a public channel called test on this server. Use the name anyway?" The app compares with the public list it fetched at login and does not ask the server. A server refuses a public or listed name that looks like one that exists: "That name looks too much like Help, which already exists."
- A channel name cannot start with `-`, and the names admin, administrator, owner, moderator, mod, support, staff, system, root, hermod and server are reserved, in any case and spelling: "The name Admin is reserved. Choose another name."
- A nickname for a channel: **Channel > Nickname...**, and `channel nickname TEXT` or `channel nickname off` in the terminal clients. It is said and shown before the channel's real name, as in "Friends (test, private, made by Kim, this server only)". It is kept with your account's encrypted settings, so your other devices get it and no server and no other member learns it.
- Channels can be disconnected and connected again: **Channel > Connect or disconnect**, **Disconnect** in a channel's own menu, and `channel disconnect` and `channel connect` in the terminal clients. A disconnected channel stays in your list and you stay a member. No voice, messages or notifications come from it on any device of your account, and you do not count among those who can hear. Connecting it again brings what was said from the channel's history. The other members' apps say who disconnected the channel. Someone who disconnected a channel, left it and joined it again counts among those who can hear it.
- **Connect all channels** and **Disconnect all channels...** in **Talk > Listening**, and `channel connect all` and `channel disconnect all`.
- A public list of channels, and asking to join. **Conversations > Public channels...** lists your server's public channels and the invite-only channels their Owners put on the list, and **Another server...** shows the list of a server that talks to yours. **Join** joins a public channel. **Ask to join** asks the Admins of an invite-only channel to let you in: they hear "Kim asks to join General.", and **Channel > Requests to join...** lists the requests with **Let in**, which sends an invitation, and **Decline**, which tells the person only "Your request to join General was declined."
- An Owner lists an invite-only channel with **Put on the public list...** in **Channel settings...**, after reading "Listing General shows its name and description to the server and to everyone on its public list." The channel stays invite-only and encrypted. A channel's Admins turn requests off with **Requests to join...** in **Channel settings...**. In the terminal apps: `channel browse`, `channel ask NAME`, `channel requests`, `channel requests let-in ADDRESS`, `channel requests decline ADDRESS`, `channel requests on` or `off`, and `channel listed on [DESCRIPTION]` or `off`.
- A request to join a listed channel carries a token, which your app made and only the channel's Admins and Owners are shown. Only an invitation or a decline that carries the same token is its answer: an invitation to a channel you asked to join gets past **Take contact requests and channel invites from** only with it, and a note that says your request was declined is checked the same way.
- How many channels you have and can have: the **New channel** dialog of the desktop app ends each kind with it, as in "Private channels: 2 of 25 used.", and `channel limits` says it in the terminal apps. Private channels are the invite-only ones, counted apart from public ones. Only channels you created on your own server count, and deleting one frees its slot. If creating a channel is refused, the message says why: "Only server Admins and Owners can create public channels." or "You have 25 invite-only channels, the most this server allows one account. Deleting one frees a slot."
- Large public channels take new people: the app fetches a channel's encryption tree apart from the rest, in parts, and sends it the same way when it changes who is in the channel. A channel with too many member devices for its server to keep the tree, about 7,300, says so instead of failing in silence: "Could not set up encryption for General: it has grown too large for anyone new to join."
- A channel that is full says how many members it has: "General is full: it has 100 members, the most this server allows." For a channel on another server it names that server. The app says it once, and opens the channel at a later connection when there is room.
- Leaving a channel tells its server that you are not a member any more, so your place is free for someone else. If the server that hosts the channel cannot be reached when you leave, your place there stays taken for 30 days. Closing or disconnecting a channel keeps your place. A kick from a public channel does not give up your place: you can open the channel again. A kick from an invite-only channel ends your membership.
- A link to an invite-only channel that is in your list, and that the channel's server refuses, does not take the channel and its history off your list.
- New channels are invite-only to start with: in the desktop app's New channel, Who can join starts at Only people with an invite; in the terminal clients, `channel create NAME` creates an invite-only channel and `channel create public NAME` a public one; and a script's `NewChannel` without `invite_only` is invite-only.

### Invite links to invite-only channels

- An invite-only channel takes a new member only with a join ticket, which invite links and invitations hold. An invitation to an invite-only channel lets one account in and lasts 30 days.
- Invite links have limits. **Channel > Copy invite link...** asks how long the link lasts (1 hour, 1 day, 7 days or without end; 7 days by default), how many people it lets in (1, 5, 25 or any number; 25 by default), and for an optional label. **Channel > Invite links...** lists the open links with their uses left and when they end, and revokes one or, for Admins and Owners, all of them. Revoking does not change the channel's key, ban anyone or remove members.
- In the terminal apps: `channel link`, `channel link create`, `channel link list`, `channel link revoke N` and `channel link revoke-all`. `channel link create` and `contact link create` take any time up to 366 days and from 1 to 100000 people, as their built-in help says. `channel link create expires` and `guest` take a time, and one that ends in a letter outside English, such as `7д`, is not valid. `channel link list` writes times as in "2026-12-12 09:30 UTC".
- A channel's Admins choose whether any member can invite people to an invite-only channel or only its staff: **Who can invite...** in **Channel settings...**, and `channel member-invites on` or `off`. Any member can, by default.
- The app signs every term of an invite link it makes: how long it lasts, how many people it lets in, whether it is a guest pass, whether it is listen-only, and its label. A server on the way cannot change the link, and no server can make a link in a member's name. A server of this release refuses a link with no signature.
- Your app checks how each newcomer got into an invite-only channel. The newcomer's app signs for the link it joined with, and the members' apps check that someone who may invite signed that link: one of the channel's staff, or a member where any member may invite. A newcomer whose link does not check out is taken out of the channel's encrypted group, and the app says, for example, "Sam joined Den with an invite link that did not check out: nobody in the channel signed the link. This device takes them out of the channel's encrypted group." If it happens to you, the app says "The members' apps did not take the invite link you joined Den with: they could not check who made it. Den stays in your channels, closed. Ask a member for a new invite link, and join with it."
- The members' apps take out whoever comes into the channel's encrypted group with no invite link to show, unless the account already has a device there or is on the channel's staff. They say "Sam came into Den with no invite link to show, and is not on its staff. This device takes them out of the channel's encrypted group." A member who has no device left in a channel, after starting over with new keys or after every device was taken out, needs another invite link: "The members' apps did not let this device back into Den: your account has no device left in the channel, and no invite link that they take. Den stays in your channels, closed. Ask a member for a new invite link, and join with it."
- An invite link lets one account in once. The link you joined a channel with does not let you in a second time, after a kick or after you left: "This invite link has been used up. Ask one of the Admins of Den for a new one."
- When an Admin's app moves an invite-only channel to a new key, the sealed note with the new key also carries an invite link for the new room, signed by that Admin. Only the members at that moment can open the note. Their apps show that link when they come into the new room, where the members' apps let nobody in without one.
- Who takes whom out of a channel's encrypted group: one member's app at a time, when the server asks, and only on something every member's app checks itself. That is the channel's signed rules, a kick one of its staff signed, a guest's own signature on a pass that is over, an account's own signed list of its devices, a device's own signed leave, a closure signed by the account's own server, or the app's own record that a device stayed away longer than the server allows (90 days by default). Your app tells you when someone takes a member out on nothing that checks out, and that member's app joins again by itself. A server that makes up such a change has nobody taken out.
- Logging a device out, or forgetting a lost one, takes it out of every channel it was in: your other device signs a new list of your devices, and the members' apps take the old one out. An account its server deletes or disables is taken out of every channel, on the server's signed word.
- Leaving a channel takes your device out of its encryption at once: your app signs its leave and sends it, and a device that was not connected sends its own when it next connects.
- When someone is taken out of a channel, the app says why, when the removal shows it: "Sam's guest pass for Den ended.", "Sam was kicked from Den by Kim.", or "Sam's account was closed by example.org." A device of someone who still has another in the channel is counted in **Who can hear**, not announced.
- Two of a channel's staff who change its settings at the same moment both count, each made on top of the other. When both changed the same setting, the app of the second says "Someone else changed the talk time limit of Den to 60 seconds. Yours was not saved."
- A server's Owners set how often keys are refreshed and how long a device may stay away, in **Server settings**: **Hours between fresh keys in conversations where something was said** and **Days before a device that stayed away is removed from conversations**, or `server set refresh-hours` and `server set idle-days` in the terminal clients.
- The apps remember a kick in an invite-only channel, so the channel's server cannot let the kicked person back in with a link made before the kick. A device that comes back with a new link after the kick stays, even if the kick is carried out late.
- A server lets an account make 20 invite links and contact links at once, and 60 an hour after that. Past that it says "You are making links too fast. Wait a few minutes."

### Guests and Listeners

- Guest passes: an invite link to an invite-only channel can make whoever joins with it a guest for 1 hour, 1 day, 1 week or a number of days up to 30. **Channel > Copy invite link...** has **Whoever joins is**, and the terminal apps take `channel link create guest 1d`. A guest hears "Your guest pass for Den ends at 18:00.", the list and **Who can hear** say "guest until 18:00", and the server removes the guest when the pass ends. Taking the guest out of the channel's encryption gives it fresh keys; the channel's key does not change. An Admin or Owner makes a guest a member with **Make a guest a member...** or `channel keep-guest NAME`.
- A guest's app signs for its pass when it joins, and your app removes a guest only on that signature, once its time is over by your device's clock. A server that hosts a channel cannot have your app remove a member from the channel's encrypted group by saying that a guest pass ended. A link to a guest pass says that it is one, and the app says so as you join: "This link is a guest pass: you are a member of Den for 1 hour from when you join."
- A device that could not complete a change of a channel's key does not try again against a room that has moved.
- Listeners: a member who hears and reads in a channel and cannot talk, write, react or nudge. An Admin or Owner makes a member one with **Make someone a Listener...** or `channel listener NAME`, and a full member again with **Make a Listener a full member...** or `channel listener NAME off`. An invite link can be listen-only: **Whoever joins only listens** in the dialog, or `channel link create listen-only`. **Who can hear** says "Listener" after the name, and counts Listeners. A channel's rules list its Listeners as a mark of each address.
- The app takes nothing new from a Listener, live or kept by a server, for as long as the channel's signed rules list them, or for as long as they are held to the listen-only link they joined with. That includes what they sent before they were made a Listener, if your device did not have it yet. What your device already has from them stays.
- Someone who joined with a listen-only link is held to listening by every member's app, from what the Listener's own app signed when it joined. A server cannot silence a member by saying that they joined with such a link: only the Listener's own signature counts.
- Someone who joined with a listen-only link stays a Listener on every member's app when the channel changes its key: the app of the Admin or Owner who changes the key puts them on the channel's list of Listeners, in its signed rules. When an Admin or Owner makes a Listener in an invite-only channel a full member, the app also tells the channel's server.

### Voice

- Letting go before a turn starts cancels it immediately, even on a quick tap. Only a live turn can lock on a double tap.
- Push-to-talk in channels and with contacts, end-to-end encrypted, with talk tones, Reply to talk back to whoever talked last, and **Talk or stop talking**.
- The push-to-talk key, the backtick by default, changeable in **File > Settings**; keys the screen reader needs are refused. A global push-to-talk key that works from any app, none by default, and a choice of holding it to talk or pressing it to start and stop.
- **Voice activity**, off by default: talking starts when you speak and stops when you go quiet, with six sensitivities and how long a pause ends it.
- **File > Settings**, Input and Output: the microphone and output devices and their volumes, noise suppression, echo cancellation and automatic gain, off by default, the voice quality and the voice packets, what happens when this device is too slow, and full or half duplex.
- There are seven voice qualities, each a constant bitrate so that packet sizes say nothing of what is said: `minimal` (Codec2 at 1,200 bit/s, 240 ms packets, about 6 kbit/s with everything a packet carries), `ultra-low` (Codec2 at 1,600 bit/s, 120 ms packets, about 10 kbit/s), `very-low` (Opus 8 kbit/s, 60 ms, about 30 kbit/s), `low` (Opus 12 kbit/s, 60 ms, about 38 kbit/s), `medium` (Opus 16 kbit/s, 40 ms, about 53 kbit/s), `standard` (Opus 24 kbit/s; about 110 kbit/s in 10 ms packets, 67 in 20 ms, 45 in 40 ms) and `high` (Opus 48 kbit/s; about 134 kbit/s in 10 ms packets, 91 in 20 ms).
- Below standard, each packet carries the whole packet before it too, so one lost packet is heard exactly as sent. At standard and high, Opus's own smaller copy (in-band FEC) does that, sized from the loss measured on your connection while you talk.
- Voice quality is the setting `quality` (**Voice quality I send**): `auto`, which is the default, or one of the seven.
- Voice packets at standard quality are 10, 20 or 40 ms long, and at high quality 10 or 20 ms. You choose with the setting `voice-packets` (**File > Settings > Input > Voice packets**): `auto`, which is the default, `10`, `20` or `40`.
- With both automatic, the app starts at standard quality in 10 ms packets and measures only the network (loss, round trip and its variation, how fast the connection takes data, slow sends), never the sound. On a poor connection it steps down: standard in 20 ms packets, standard in 40 ms, then low, very low, ultra low, minimal. It steps back up after 10 good seconds of talk, and waits longer after a step up that failed. The packet length changes in the middle of a talk; the quality changes from the next talk and the app says so. Automatic never chooses medium or high.
- A server's Owners set the highest voice quality anyone talks at on it: **Admin > Server settings... > Highest voice quality (channels and people choose within it)** in the desktop app, or `server set voice-quality low`. It is high by default, which is every quality. A channel's Admins and Owners choose the channel's range within it, and the desktop app offers them only the qualities up to it. Your own choice stays yours, and your app never sends above the limit of the server that hosts the conversation. When an Owner changes it, your app says so once, as in "The highest voice quality on example.org is now low.", and a channel's information says what its server takes.
- A server's Owners set the shortest voice packets anyone sends on it, with `server set voice-packets`: 10, 20 or 40 ms, 10 by default. Your app sends none shorter in a conversation that server hosts.
- The server cannot hear sealed sound, so it counts the sound and the packets each account sends, from one talk to the next and across its devices, and drops what is past what its limits allow. An app that keeps to the limits never reaches that.
- Connecting over QUIC first, so lost audio is skipped instead of stalling, falling back to the WebSocket when UDP is blocked, and keeping the session through a lost connection.
- A phone asleep with its screen off keeps its QUIC connection: the app asks for a 60-second idle timeout, which outlasts two of the server's 25-second keep-alives, and the phone answers those. It asked for 20 seconds before, and QUIC uses the shorter side's timeout, so the server dropped every sleeping phone and it reconnected on waking. A server that goes silent is still noticed within 20 seconds of the phone being awake, by the app's own clock, which stops while the phone sleeps; its keep-alive goes every 10 seconds instead of 5.
- On a network where QUIC keeps dropping, as where a carrier forgets quiet UDP flows within seconds, the app uses the WebSocket instead: two QUIC connections lost within 10 minutes, broken or gone silent rather than closed by the server, and it connects over the WebSocket for the next 30 minutes, then tries QUIC again.
- The app sends each message as it is written. Over the WebSocket, Nagle's algorithm is off, so asking for the floor, and sound where QUIC is not available, do not wait for more to fill a packet. Over QUIC, a message written right after sound waits 30 ms at most.
- A conversation's members are checked once for each change of its keys, so a talk's first sound does not wait for that check, however many members there are.
- A voice waits a moment before it plays, to ride out an uneven connection. The app measures how unevenly sound arrives and keeps that much waiting and a little more: 20 ms on a steady connection, up to 800 ms on one that needs it. When more is waiting than needed, as at the start of a talk, whose first words waited for the floor, the app shortens the pauses in the voice until it has caught up. A voice begins once its first packet has waited that long.
- On Linux, the app keeps 40 ms of sound queued for the speakers and reads the microphone every 5 ms.
- **Mute voice** and **Mute notifications** for each conversation, its own volume on this computer, **Deafen**, and **Who can hear**.
- **Who can hear** leaves out a member who is in the channel and listens to another channel, and names them: "Sam listens to another channel now. What is said here is kept for them as a missed voice message."
- Whether this device hears a channel live is told to everyone in the channel when it changes, and at once when the device starts to play the channel live again.

### Listening

- Listening modes for channels, kept for your account: **All channels** (the default), **One channel at a time**, which plays only the selected channel live and keeps the voice of the others as missed voice messages where the channel keeps voice messages, and **Scan**, which plays the channels of a scan list one voice at a time, with a priority channel whose voice cuts in. They are in **Talk > Listening**, and `listen all`, `listen one`, `listen scan` and `scan add`, `remove`, `priority`, `hold` and `announce` in the terminal clients.
- Scan: talking to a channel holds the scan on it only when that channel is heard live, and choosing another conversation ends the hold. Once nothing has come of a voice for 3 seconds, another voice takes its place. A channel that you leave, or that is deleted, is taken off the scan list and is not the priority channel any more.
- When a voice with priority cuts in on a channel that keeps no voice messages, the app says so: "Kim cuts in. What Sam was saying is not kept: that channel keeps no voice messages."
- **Talk back to the last channel heard**, off by default: while you listen to all channels, the push-to-talk key talks to the channel a voice came from for the hold time (4 seconds to start with, 0 to 30), then to the selected conversation again. Scanning holds the push-to-talk key the same way. Each move is said, as in "To General." and "Back to Lobby.", or plays a sound, or is silent.
- While you talk back or scan, the push-to-talk key goes back to the selected conversation at once when the voice it followed stops being heard: when you deafen this device, turn Solo on, disconnect the channel, or lose the channel. Talk back does not follow a voice into a channel where you are a Listener: you cannot talk there.
- Solo is for contacts only. With a channel it says "Solo is for contacts. To stop hearing General, disconnect it or mute its voice."
- **Play missed voice messages**, which can play faster with their pitch kept.
- A setting to play the voice messages from contacts that you missed when you come back: **File > Account > Listening > Play missed voice messages from contacts when you come back** in the desktop app, `settings set play-missed on` in the terminal apps. It is off by default and belongs to your account. They play oldest first when the app connects; talking, deafening or **Stop playing** ends that, and the rest stay missed. Voice messages in channels never play by themselves.
- A run of missed voice messages that the end of the connection cut short starts again when the connection is back. A recording that does not arrive in time is skipped, and a voice message that someone deletes while they play is left out; the run goes on with the next one. The run does not start for a contact whose voice you muted or whose alerts are off, and it ends when you turn the setting off while it runs.

### Text and history

- Messages, nudges, replies, reactions, and the history of each conversation.
- `history play N` in the terminal clients plays voice message N of the history last shown.
- Read and heard on all your devices: a message read aloud or shown in the open conversation is read, and a voice message played to within its last second is heard, on every device of yours. The server keeps it encrypted, apart from your lists, and sees only when it changes and its size. On connecting, one summary says what is new and was not read or heard elsewhere, such as "Caught up: 3 missed voice messages in Kim, 2 in Lobby. 5 new messages in Testers."; muted conversations are counted, never said.
- What you read or hear on one device shows on your others that are connected within about 2 seconds, in a small encrypted note the server passes on and does not keep, instead of at the next save, up to 10 seconds later. A device alone sends none.
- **Conversations > Mark all as read and heard** (Ctrl+Shift+E), **Mark as read and heard**, **Mark as unread**, **Undo marking** (Ctrl+Shift+Z, for 10 seconds) and, in the history, **Mark as unread from here**; `read all`, `read NAME`, `unread NAME` and `undo` in the terminal clients, where `missed` also counts new messages. A conversation's unread count comes from the engine in every app.
- **Keep on the server for**, your account's own limit on how long your server keeps your history for your devices to catch up, on every device: **File > Account > History on the server** in the desktop app, and `account keep`, `history mine` or `settings set keep-on-server` (once `keep-history`, still taken) in the terminal clients. It is As long as the server allows by default, and offers only the choices within what the server keeps. Every device says a change: "Keep on the server for is now: A week of messages, a day of voice." Your devices keep their own history up to **History on this device** (Settings), with no time limit, whatever it says.
- Each conversation's own **Keep on the server for**, with the same choices, showing what it is now and offering only what the server keeps: in **Conversation settings...** (read only in a channel for anyone but its Admins), **Channel settings > Keep on the server for...**, and **New channel...** in the desktop app; `contact keep`, `channel keep` and `history keep` in the terminal clients, which take the choices' words (`week`) as well as days and hours.
- A stored voice message as long as the longest talk time limit is kept whole, and is downloaded in parts.
- Read receipts, off to start with and for contacts only: **File > Account > Privacy > Read receipts** in the desktop app, `settings set read-receipts on` in the terminal clients, kept with your account. When both of you have them on, your message's line in the history ends with "read" once the contact read it, and a voice message's with "heard"; nothing is announced. Your server sees when you read, in which conversation.
- Missed voice messages are downloaded as the app catches up, one at a time, so they play at once and your server does not learn which you play: **File > Settings > Output > Download missed voice messages ahead, as Hermod catches up** in the desktop app, kept on this computer, with a door from **File > Account > Listening**, and `settings set voice-ahead` in the terminal clients, on to start with. Conversations with voice muted are left out, and nothing is downloaded past what the history keeps.
- Messages that wait: a message written while the server that hosts the conversation does not answer is kept on the device, reads "waiting to send" in the history, and goes by itself when the conversation is back, "Sent your waiting message to Lobby on example.org." After one hour it reads "not sent" and the app says "Not sent: example.org did not answer." Deleting a waiting message stops it from going.
- A message written just after a channel changed its key (for example after a ban) waits on your device until the people who were connected to the channel have joined it again, for 10 seconds at most. The app says "Waiting to send to Lobby: the channel changed its key, and its people are joining again." Someone who was not connected when the key changed cannot read what was sent before their app joins again: an app cannot encrypt for a device that has not joined.
- Channels keep their kind when they change key. Public rooms never send private invitations or labels.
- A message written while someone is being taken out of a conversation, just after a ban or a kick, or while the app checks who is in it, waits on your device until that is done, instead of being refused with "still being set up".
- Names and messages are shown and said without any Unicode control or format character. That takes out the zero-width joiner and non-joiner too, so an emoji made of several joined together is shown and said as those several, and some words in Persian and in Indic scripts join differently.

### Sounds and notifications

- Sounds: built-in sound styles, Dispatch radio by default, sound packs, each sound changeable or turned off, and sounds for replies, reactions, contact requests and deafening. Every built-in sound, in every style, plays equally loud.
- Desktop notifications, the notification area, emoji, and starting at login.
- Every built-in sound, in every style, plays equally loud.
- Sounds for someone joining or leaving a channel you are in, someone asking to join a channel you run, the connection coming back after it was lost, and logging out. Each has its own name in sound packs (`someone_joined`, `someone_left`, `join_request`, `reconnected`, `disconnected`) and its own switch in the sounds settings.

### Desktop app

- A sidebar of sections: **Contacts**, **Private channels**, **Public channels**, **Local channels**, **Requests** and **Reports**. Each row reads the section's name and what waits there, as in "Private channels, 3 unread" and "Requests, 2". The window opens on Contacts, the first section.
- Ctrl+1 to Ctrl+6 go to a section, Ctrl+Tab and Ctrl+Shift+Tab to the next and the previous one, Alt+I goes to the sections, and F6 and Shift+F6 move between the sidebar, the list and the history. In the sidebar the arrow keys choose a section while the focus stays there, and Enter or Tab goes into its list. Local channels is left out while the server lists none, you are in none and the server does not let you make them, and Reports is for the server's staff. **Conversations > Sections** lists the keys.
- The **Requests** section answers contact requests and channel invites, and opens the requests to join a channel you help run. The **Reports** section lists the reports that wait for the server's staff.
- The Status menu's keys are Ctrl+Shift+1, Ctrl+Shift+2, Ctrl+Shift+3 and Ctrl+Shift+4.
- A list in the Admin, report and channel-report dialogs keeps the selection on the same row when the list changes while the dialog is open.
- Each section has its own menu, after **Conversations**, with its own keys. Ctrl+N makes something new in the section shown: **Add contact...** on Contacts, and **New private channel...**, **New public channel...** or **New local channel...** on the channel sections. Ctrl+F finds public or local channels, and Ctrl+B on Requests lists who you blocked. **Conversations > New channel...**, for any kind, is Ctrl+Shift+N.
- New public and local channels are offered only to those the server lets make them: the menu item, the button and Ctrl+N are not there for anyone else. **New private channel...** makes an invite-only channel with no choice of kind.
- A message is written in a field under the history, as in other chat apps: Enter sends, and Ctrl+M goes to the field. A reply chosen in the history is written there too. The message field and the buttons that act on a conversation show only while one is selected.
- A list of check boxes, such as **Invite these contacts**, lands on its first item when tabbed into, so a screen reader reads the item.
- Each setting has one home: your account's under **File > Account**, in the tabs Profile, Listening, Contacts and invites, History on the server, Privacy, Security, Devices and keys, and Lists; this computer's under **File > Settings**; a conversation's in its **Conversation settings...**. Menu items and buttons for a setting kept elsewhere open it there, such as **Status > Away when idle...**, which opens **Settings > Talking**.
- **Conversation settings...** groups its controls under On the list, Notifications, Voice and History, and puts each setting this computer can have its own of with your account's: **Pinned to the top, your account** and **Pinned to the top, on this device**, **Volume, your account** and **Volume on this device**.
- **Channel settings...** has tabs: For you, Members and staff, Rules, Joining and servers, and Owner, each shown only to the levels that use it. Ctrl+Shift+G opens the selected conversation's **Conversation settings...**.
- **Sort and show** (Ctrl+J, a button under each conversation list, and the list's own menu) holds the order of the lists, **Use this order on this device only**, and **Show online only** for the section shown, which lasts until Hermod starts again. **Unread first** puts the conversations with anything unread or missed first, after the pinned ones, on all your devices or this one, and **Show unread only** (Ctrl+U) shows only those. It replaces **Account > Lists** and **Settings > Lists**. In the terminal clients, `sort NAME`, `sort here NAME`, `sort unread on` and `list unread`.
- **Reply mode** and **Away when idle** are in **Settings > Talking**; **Talk > Reply mode** stays in the menu.
- Pinning says which pin it changed, as in "Kim: pinned on all your devices.", and setting a volume says whether it is your account's or this device's own.

### Channel staff

- A replacement device checks the last verified group and every pending removal before starting over. A private channel waits for the Owner to approve unchanged rules.
- Review personal account deletion and outstanding channel decisions before confirming. Staff closure has a separate review tied to the chosen account.
- Receiving the same signed removal announcement again no longer stalls a nomination. Encrypted messages that arrive before the recipient verifies the new group wait in memory.
- A disconnected member can queue a signed departure. Devices compare the signed group change even at the same epoch and keep sending paused on disagreement.
- Show numbered instructions for ownership, account changes and old copies in the terminal. Desktop and phone users answer a dialog.
- The terminal distinguishes a numbered ownership offer from an account address when accepting an offer or changed keys.
- A starter can recover the original attempt after a disconnect. Only people already entitled to the original invitation can receive its sealed proof for a restart.

- Private channels have one Owner. A successor must accept while they have a device in the channel and stay eligible until the transfer. Closing a suspended account closes its private channels.
- Check the full idle period up to the server's signed observation. Report missing history separately from contradictory backing for each removal.
- Rejoin with the original device credential when a ban ends before the group removes that device. Check the signed change of rules before releasing the hold.
- Match a read receipt to the signed send time even if the sender saves the message a second later.
- Include the wait for permission to speak in the delay test’s time from pressing Talk to hearing the first sound.
- Keep a request to talk active when a background check for another conversation fails. Only a refusal for that request ends the wait early.
- When live audio arrives ahead of a membership change, the listener keeps the sealed start and frames for up to two seconds while waiting to verify the new group. The two servers still relay voice immediately.
- Apps wait for membership checks before sending messages or voice. Releasing the talk button cancels a pending request. A late answer cannot turn on the microphone.
- A returning device checks the sealed record of membership changes before using a replacement room key. Missing evidence leaves the channel paused.

- Channel staff levels, Owner, Admin and Moderator, and the Channel menu for them: kick, ban, the channel's settings with its own talk time limit and its range of voice quality, its staff, and **Delete channel** for its Owner.
- A handover needs the recipient’s acceptance and a device in the channel when offered and accepted. The recipient must belong to the same server. The outgoing Owner loses ownership on acceptance and can then leave. A disputed member count blocks last-member deletion.
- A channel's staff kick and ban only those below them. An Admin cannot kick or ban another Admin, and an Owner cannot kick or ban another Owner: "Kim is an Owner of General, like you. You can act only on those below you." The same holds for banning a whole server, or taking a server off a channel's list, when someone at your level is on it. The server refuses these too. An Owner who wants another Owner out first changes that person's level in the staff list.
- A kick from an invite-only channel, with **Kick someone...**, ends the membership. The person who was kicked needs another invite link to come back, from anyone who may invite, and the invite links they made stop working. The app says "You were kicked from Den. It stays in your channels, closed, with its history. To come back, ask a member for a new invite link, and join with it." A kick names the account and reaches someone who is not connected. **Ban someone...** is what keeps someone out.
- Kick and change key, for the Admins and Owners of an invite-only channel: **Kick and change key...** in the desktop app's channel settings, and `channel kick-and-change-key NAME` (or `channel kick-key NAME`) in the terminal client and the command-line program. It kicks someone and changes the channel's key at once, after asking. The key is encrypted for the members who are left, and the invite link the kicked person joined with belongs to the key before it, so the server that hosts the channel cannot let them back in. Use it when you do not trust that server. It is refused in a public channel and for someone on the channel's staff. Moderators keep the plain kick.
- An Admin of a channel changes its key, as an Owner does: when the Admin bans someone from an invite-only channel. An app does not follow a change of key that a Moderator signed.

### Server staff

- Server roles, Owner, Admin and Moderator, each with the server's tools they may use under **Admin**: Reports, channels, sign-ups, accounts and their roles, bot requests, announcements and the message of the day, and restarts; **Server settings** for Owners, with the server's name and its talk time limit. The built-in help lists `server signups` under the server's Owners, who are the ones who can set it.
- Only server Admins and Owners create public channels. **Who can list private channels in the public directory** and `server set public-channels` control only private listings.
- Separate member limits for Owners to set: **Most members of a public channel** and **Most members of an invite-only channel** in **Server settings**, and `server set public-members-per-channel N` and `server set private-members-per-channel N` in the terminal apps. A server allows 1,000 and 100 as it starts. The staff's list of channels shows a channel's own member limit where the server's Admins gave it one, as in "12 members of at most 40".
- Owners set the number of private channels each account can create with **Most invite-only channels one account can have** or `server set private-channels-per-account N`. It starts at 25.
- **Admin > Channels...** and `server channels` list public channels only. Each change applies to the exact channel you reviewed. Staff can suspend or delete a private channel only through a verified report. Server staff can no longer remove or reinstate an individual channel member.
- Report lists omit reporter details and evidence. **Read...** and `server report N` request one case. The server checks access and records the read. Private routing IDs stay out of staff views and diagnostic logs.
- Warnings, suspensions and being kept out of public channels. A warning from your server's staff is said once, with the announcement sound: "Warning from example.org's Admins: TEXT". A suspended account is logged out and told "Your account on example.org is suspended until 19 December 14:00. The Admins said: REASON.", and the app keeps its saved login for when the suspension ends. An account that is kept out of public channels is told "An Admin of example.org keeps your account out of public channels.", and the channels stay in its list.
- For server staff: **Warn...**, **Suspend...**, **End the suspension**, **Keep out of public channels...** and **Let back into public channels**, in **Admin > Accounts...** and from a report with **Act on the account...**; and `server warn NAME TEXT`, `server suspend NAME TIME [REASON]`, `server unsuspend NAME`, `server restrict NAME [REASON]` and `server unrestrict NAME` in the terminal clients, where `#N` in place of the name means whoever report N is about.

### Reports

- Reports to your server's staff, about a person or a channel: you choose what happened from seven kinds, check which items of the conversation are sent, with or without the recordings of voice messages, add a note, and read the whole report before it goes. Nothing is sent that you did not check. What is sent is plain words and plain recordings, never signed messages.
- In the desktop app, Report on an item, Report someone and Report this channel open the dialog, and **Review...** shows the report before **Send**; in the terminal clients, `history report N`, `contact report` and `channel report` show it and send it when you type `yes`; Control+R on an item in hermod-tui. `channel report` reports the channel, not someone in it. After `report`, the terminal clients take `pass-on`, `named`, `with-note` and `note TEXT`.
- A report goes as you read it in review, also when the connection was lost and made again in between: the app does not make it again from what the device holds when you send it. A report you did not read is shown to you first, and not sent.
- **Play the recording** and **Stop playing** in the Report dialog play a listed voice message, as the report copies it. Playing downloads a recording that is not on the computer, and the report can then include it.
- **Block Kim too** in the Report dialog, and `block` after a report command, block the person you report when the report is sent. Neither is on unless you choose it.
- Report drafts: a report that was not sent is kept on the device, encrypted, with the reason. Reporting the same person or channel again opens the Report dialog filled in from it, **File > Report drafts...** in the desktop app lists the drafts to send or delete, and the terminal clients have `account reports drafts`, `account reports draft N` and `account reports draft delete N`. A device keeps one draft for each person or channel, and 20 at most.
- A second report about the same person or channel within a day is added to your first, and the app says "Added to your earlier report about Kim."
- Reports you sent, under **File** in the desktop app and `account reports` in the terminal clients: each report your server holds from you, and whether it was received, looked at or taken back. **Withdraw...**, or `account reports withdraw N`, takes one back while no staff member has resolved it. You are told when a Moderator has looked at a report, never what they did.
- Reports to a channel's staff: when you report someone for what they did in a channel, **Also send to General's Admins** in the Report dialog, or `admins` after `history report`, sends the same words to the channel's Owners, Admins and Moderators too, encrypted for each of them, without recordings and without your name unless you choose **Include my name for General's Admins**, or `admins-named`. Their apps keep these on the device that took them: **Channel > Reports about this channel...** in the desktop app, and `channel reports`, `channel reports N` and `channel reports delete N` in the terminal clients. A channel's Admins turn them off with **Reports to the Admins...** in **Channel settings...**, or `channel reports off`.
- A device keeps at most 10 reports to a channel's staff about one person, and 100 for one channel. Past 10, the oldest about that person goes; past 100, the newest about whoever the fewest reports are about. So a flood of reports, about one person or about many, does not push out the reports that came before it.
- The review of a report that also goes to a channel's staff names each of them by address, up to 10, as in "Also to General's Admins, kim@example.org, ana@example.net, without your name: the words, and no recordings."
- The block and the copy for a channel's staff that you chose with a report are made when your server says that it has the report. When the server refuses the report, nobody is blocked and no copy goes, and the draft keeps both choices.
- A report's copy for a channel's staff is not made while the channel's staff list and rules have not arrived on this device. The app says "General's staff list and rules have not arrived on this device yet, so the report cannot go to its Admins now. Try again when the channel is connected, or send the report without that."
- The copy of a report for a channel's staff has an id of its own, so someone on the channel's staff who also reads reports for a server cannot match the copy to the report. A copy whose `about` or `from` is not an address, a name and a domain with no spaces, is dropped.
- Reports to a channel's staff: past 100 for one channel, the app deletes the oldest report about the person whom the most reports are about. A report that arrives while 200 wait for their channel stays in the inbox until the next login.
- For server staff: Read, Resolve, Pass on and Delete in **Admin > Reports...**, and `server report N`, `server resolve N acted`, `no-action` or `false`, `server delete-report N` and `server forward N`. Staff see the items the reporter chose and nothing more of the conversation; recordings stay on the server. The number of a report in `server reports` stays the same when the connection is lost and made again.

### Other servers

- Conversations across servers, where your server has federation on: messages, replies, reactions, nudges, status and stored history with contacts on other servers, and channels on other servers, joined as `#Lobby@example.org`, by link or by invite, and listed as "Lobby on example.org".
- Contacts on other servers, where both servers have federation on: add someone by their whole address, as in `kim@example.net`, answer their contact request, and compare safety words. The app says why when it cannot: "You cannot add kim@example.net: your server does not talk to example.net." Contact requests and channel invites name the server that hosts the conversation.
- When someone in a conversation shows a device that the last lookup of their account did not list, as a new account's first device does at first, the app asks their server again for a fresh answer, instead of taking one your server kept for up to 5 minutes. Until then what you write there waits on your device.
- Talking across servers: push-to-talk and voice messages with contacts and in channels on other servers. The server that hosts the conversation gives the floor, and the app says "Waiting for example.org." when that takes longer than one second. Your own server keeps voice messages for you and sends your push notifications. Voice between servers needs QUIC on both: without it the app says "Cannot talk: the voice link to example.org is not open.", and messages work all the same.
- A channel on another server is said as "Lobby on example.org" in every announcement: messages read out as they come, nudges, reactions, notifications, solo and clearing its history.
- The server of someone on another server is said the first time they talk, write or nudge in a conversation, as in "Kim from example.net talking in Lobby", and after that just their name, unless someone else there goes by the same name. Lists show "Kim (example.net)". **File > Settings > Talking > Always say which server someone on another server is on**, or `settings set say-servers on`, says it every time; off by default.
- When the server that hosts a conversation cannot be reached, the app says so once, the conversation reads "cannot be reached" in the list, and it comes back by itself. Messages a server had to drop while yours was out of reach show as a gap in the history list.
- Channel staff on other servers: an Owner can put someone on another server on a channel's staff, and they kick, ban, change the rules, set the welcome message, take over from whoever is talking, and delete messages from their own server. A ban can name a whole server: `channel ban @example.net`, or `@example.net` in **Ban someone...**.
- Only an Owner whose account is on the server that hosts a channel makes the channel public. An Owner on another server is told, for example, "Only an Owner whose account is on example.org can make #Lobby@example.org public: the channel is on that server." Such an Owner makes it invite-only, and does everything else. A public name is one of the hosting server's names, and that server does not tell another server which names it has.
- When a channel's staff delete someone else's item in a channel that another server hosts, the app signs the deletion for that item, by the hash of what the servers keep of it, so the staff member's own server, which passes the request on, cannot point it at another item.
- Which servers a channel takes people from: a channel's Owners and Admins can list the only servers its people may be on, with **Allow a server...**, **Take a server off the list...** and **Allow any server...** in **Channel settings...**, and `channel allow-server`, `channel remove-server`, `channel any-server` and `channel servers` in the terminal clients. People on other servers are removed and cannot rejoin, and **Channel info** shows the list. A channel has no list to start with.
- An invite to a channel is not sent to someone who is banned there or whose server the channel does not take people from; the app says so.
- A channel on another server takes at most half of its members from any one other server, so no one server can fill it. When your server has its share, the app says, for example, "Lobby on example.net takes no more members from example.org: it has 500 members from there, the most it allows one other server."
- Pairing tickets. An Owner makes one with **Admin > Pair with another server...** in the desktop app or `server pair` in the terminal apps. The other server's operator enters it there, and each server goes on the other's allow list. The device makes the ticket and the server keeps only its hash; the ticket is copied or printed once. After another server uses a pairing ticket you made, the notice says what your server did: "example.net used a pairing ticket: it is on this server's allow list. The pairing is complete when example.net has checked this server's answer."
- Reports across servers: when the person you report, the channel or the conversation is on another server, you choose whether your server's staff may pass the report on to that server's, whether with your name, and whether with your note: three checkboxes in the desktop app, and `pass-on`, `named` and `with-note` in the terminal clients. A report stays on your server unless you say so: **Let example.org pass this on to example.net's Admins** starts unchecked, and a report that is passed on goes without your name and without your note unless you choose those too.
- In a report that is passed on, your own items read "The reporter" and items from anyone but the person reported read "Another member". Server staff pass a report on with **Pass on...** in **Admin > Reports...**, or `server forward N`, once, and only if its reporter allowed it.
- Taking back a report reaches a copy that was passed on. When you take back a report that your server's staff had passed on to another server, your server tells that server, which deletes what its copy held. A copy that server's staff have resolved stays as it is.

### Security

- End-to-end encryption for voice and text: no server hears or reads what is said.
- A warning when the people in a conversation do not see the same conversation, which a faulty or hostile server could cause. It names who has another state: "Warning: you and Sam do not see the same conversation in Lobby." Nothing is sent there until everyone has the same state of the encryption again. The app believes it only when someone's app says so again 4 seconds or more later, by that app's own signed time, so a server that repeats one app's word cannot raise the warning.
- An app that reports another state of a conversation and then sends a message that opens with your state is not believed until the encryption next changes, and the warning it caused ends. An app can cause the warning by reporting a state that does not exist and sending no messages: your app cannot check a state it does not have. The guide says what staff do then.
- What a server keeps of your text messages for devices that were away is a history item: the message signed by your device and sealed with a key of the group's epoch, which a device keeps for as long as the history is kept and no longer. So a device that was away reads what it missed however much the group changed meanwhile, and a stolen device holds keys to live messages of only the last two changes of the group, not of the last 64.
- Someone who joins a channel is handed, by a member's device, the keys to the history the channel's rules let newcomers have: the last day of a public channel, by default, and nothing of an invite-only one. A new device of your own is handed what your account could read. The member's device decides from the rules it holds, not from the server's word, and seals the keys to a key the joining device made for that alone; the joining device keeps no more than your Keep on the server for setting allows, says what you can now read and hear, as in "Den: you can read and hear the last day of history.", and fetches it. If the keys a member's device handed open none of the stored messages or voice messages they are for (voice messages are checked without being played), the app tells the server, which asks another member's device, once; if that fails too, it says "Some history in Den could not be opened." A member's device hands nothing to someone who has not passed every check it runs on a join: an invite link that checks out, the device on its account's list of devices, and keys your account trusts for them. Someone whose new keys you have not accepted, after you verified them, is handed the history once you accept the keys.
- Channel settings > History for newcomers... (desktop) and `channel set history-for-newcomers` with `channel set guest-history` (terminal): a channel's Admins choose how far back people who join can read and hear, from nothing to all the channel keeps, and whether guests get it too. The summary of the channel's rules says it.
- Names, messages and everything else that other people and servers wrote are cleaned of every control and format character before the app shows or says them, the marks U+061C, U+200E and U+200F and the characters that take no room among them, so a name cannot be made to read another way, or to look like someone else's. The question the app asks before it follows a contact link shows the address cleaned the same way.
- A contact request that comes with a contact link's ticket: the app asks your own server whether the ticket holds before it asks the sender's server for the sender's keys, so the sender's server does not learn from a bad ticket that your account exists and that a device of it is online. With requests taken from your contacts only, a request from someone who is no contact and shows no ticket is dropped without asking any server.
- Desktop app: a `hermod://` link that holds a secret does not stay on the command line of the app that runs, where other programs of yours could read it. That is a login link, an invitation to the server, a contact link, and a link to an invite-only channel or to a channel on one server only. The copy of the app that your desktop starts with the link hands it to the running app and ends, or starts the app again without it, hands it over and ends. The desktop itself puts the link on the command line of that first copy for the moment it runs.
- Key logs: every lookup of someone's keys and devices is checked against their server's key log, a public record of every key and device list it gave out that it can only add to. A key or list the server did not log is not used, and the app says once a day for each person "Could not check Sam's keys against example.org's key log. Trying again later." The newest state of each server's log seen is kept with your saved lists, on all your devices. A log that no longer follows from it is said once, "example.org's key log changed its past. Its owners may have restored a backup, or it may be showing false keys. Keys you checked before are kept.", and the app carries on with the log as it is now, keeping the keys it trusts.
- Apps share the newest state of the key logs they have with the other people in each conversation, under their signature, and compare it with their own: a server that showed two people different logs is found out, "example.org showed you and Sam different key logs. Someone may have been given a false key. Messages to Den are held until this is resolved.", and nothing more is sent there until the app starts again.
- Your own devices read your server's key log, after logging in, every hour and whenever it grows, and say at once a key or a device list logged for your account that none of them made: "Your server, example.org, lists a key for your account that none of your devices made. It may be showing others a false key for you. Compare safety words with your contacts." A server that will not show its whole log is said once a day: "Your server, example.org, would not show its whole key log. It may be hiding a false key for you."
- The terminal apps do not take a contact link, or a link to an invite-only channel, on a shell's command line, where the shell's history and other programs see its ticket. Start the app and use `account paste`. A link to a public channel is taken there.

### Changed

- The desktop app, the terminal client, the terminal UI and the engine are under the GNU General Public License, version 3 or later, instead of the GNU Affero General Public License, version 3 only, for the apps and the Apache License for the engine. The protocol crates are under the MIT license or the Apache License, version 2.0, at your choice.

### Fixed

- A device whose clock is a minute or two off sets up encryption: times the server issued, such as when a group challenge expires, are judged by the server's clock as measured at login. A computer 77 seconds slow got "Could not set up encryption for Kim: waiting for a verified update." for every new contact, and could not talk to them.
- When the app cannot set up or verify encryption, an account update, a departure or a choice of Owner, the log says why, such as which check of a group challenge failed. The reasons name the check only, never what was said or written, nor keys.
- When you follow a member's invite link, the app waits for the server to send that member's device list. A slow reply could leave the channel paused.

- A voice message you heard on another of your devices is not said as missed on this one when it connects: it said "1 missed voice message in Kim." on the phone for a turn heard live on the laptop.
- A message you wrote on another of your devices is not counted among the new messages a device says when it catches up: it said "1 new message in Kim." for your own message from the laptop.
- A device waits for the server's answer to its own change to a conversation's encryption only while the way to the server that hosts it is open: when that server cannot be reached it gives the change up, and after a minute with no answer while nobody talks there it gives it up too and fetches the group again. A device whose change was on its way when the hosting server restarted read and sent nothing in the conversation, and talked to nobody there, until it connected again.
- A message written just before a change to who is in a conversation reached the device is sealed again once the change is in, and goes, when the server turns it away for having been sealed for the group as it was: nothing is said of it.
- Voice sealed for the group as it is after a change, which can come from a server that hosts the conversation before the change itself does, is kept a moment and played, instead of being lost as audio this device could not decrypt.
- The start of a turn is heard when the device is slow to take in what came before it, as a phone or a busy computer can be. The first moments of a voice can come before the message that starts it, and they wait for it only a short while. The time the device spends on other messages, such as a change to who is in a conversation, no longer counts against that wait: the start was often already waiting behind them.
- When the server that hosts a channel says you are banned from it and gives the channel's signed rules, your device checks the ban against them: a ban made while your server was down takes the channel off your list as the staff's, instead of saying the server claims a ban its staff did not sign.
- When the server that hosts a conversation has an older state of its encryption than your device had, as after its owners restored a backup, your device says so once, and that it does not go back to it, instead of a failure to set up encryption.

- A welcome message set right after another rule change, before the server had taken that one, reaches the channel's members, instead of being refused with "This channel's rules have no welcome message.": the sealed message goes once the rules that pin it are taken.
- A list of servers started right after you add someone to a channel's staff keeps that person's server on it, instead of leaving it off and removing them. People a list leaves out are removed once the server has taken it, so they are told their server is not allowed there and the channel leaves their list, instead of being told they were kicked and can come back. Banning a server right after giving someone there a higher rank than yours is refused, as it is once the change is taken.
- A terminal program controlling another Hermod, a one-shot command and a script can set a conversation's volume for the account and turn voice activity on or off: `channel volume`, `contact volume`, `audio vox` and F7 in hermod-tui are no longer refused.
- `channel leave` and `channel hand-over` work from a terminal program controlling another Hermod, from a script and as one-shot commands, instead of being refused.
- `settings set sounds` takes a sound pack's name, or built-in, and no longer runs the sounds command's own words: `settings set sounds off` is refused instead of turning every sound off.
- In the desktop app, F1 lists Ctrl+R, Ctrl+I and Ctrl+Shift+O too.
- `server invite create` from a terminal program controlling another Hermod, or from a script, gets the new invite's link and code, and only the program that asked gets them.
- `sounds off` with nothing after it turns every sound off, as the help says, instead of going back to the built-in sounds; `sounds on` turns every sound on again. The help lists `sounds style`, and says all that `settings report` saves.
- In Settings, Sounds, Enter on the list of sounds plays the selected one, as the page says, instead of closing Settings. The list says "(built in)" and Use built-in says "built in again.", as the terminal clients do.
- In the desktop app, members and Moderators can invite someone to the server from **File > Invite someone to this server...**, when the server lets members invite; it was only in the Admin menu for Admins.
- In the desktop app, Start over with new keys... is offered only on a device that is not linked yet, the only time it works, and Add a passkey in the browser only when the server has web pages, as Open my account page is.
- A program connecting to the control socket is told the contact requests waiting, whether you are deafened, whether voice activity is on, the lists' order and the server's name.
