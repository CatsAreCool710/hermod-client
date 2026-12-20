# Reporting to your server's Admins

A report shows the Admins of your own server what someone did, or
what a channel is. You choose what goes into it, and you read it before
it is sent. This page covers what a report holds, how to send one from
each app, how to take one back, and what the server's staff do with it.

## What a report is

Staff can't read or hear your conversations. If someone reports a message, staff see what that person chose to send them.

Channel reports start with the welcome message selected if available.
Clear its checkbox or include `no-welcome` in the channel report command
to omit it. Check the review before Send. It names recipients, lists exactly what
will go with the report, and gives this server's retention periods.
Other servers and channel staff control their own copies.

If the server changes its retention periods while you are reviewing,
Send stops and asks you to review again. If the dialog has already
closed, open **Report drafts** to pick up your selections and note.
Check the new periods before sending.

A report goes to your own server. The apps call the people who read it
there the server's Admins. They are the server's staff: its Owners, its
Admins and its Moderators. Each of them can read a report. This page
says "a staff member" where one of them does something.

The person you report is not told that there is a report, or who sent
it. In a conversation with only the two of you, they may still work out
that it was you.

A report holds:

- Your address.
- Whom or what it is about: a person's address, or a channel.
- What happened, one of: Spam; Harassment or threats; Hate; Sexual
  content; Impersonation; Something illegal; Something else.
- The items you chose, up to 50: each one's sender, time, and words. A
  message goes with its first 2,000 characters. A voice message goes
  with its length, and with its recording if you include it.
- The channel's welcome message if you include it and this device has it.
- Your note, up to 1,000 characters. It is optional.
- Which conversation the items come from.
- Whether the Admins may pass it on to another server, as below.

A report holds nothing else. Items you did not choose are not sent.

What a report holds is a copy that your app made. It is plain words and
plain recordings. It never carries the signatures of the messages, so
it does not prove what was said, and the staff read it as what you
copied. The recordings in one report are at most 700 KiB together. When
they are more, nothing is sent and the app says so, as in "The
recordings are too large for one report: 912 kilobytes, and at most 700
fit. Leave a recording out."

A recording goes only when this device still has it. The review says,
for each voice message, one of "recording included", "recording left
out", "recording not on this device" and "recording cannot be included
at its sound quality".

## Sending a report in the desktop app

There are three ways to start:

- In the history list, select an item from someone else, open its menu
  with the Applications key or Shift+F10, and choose **Report Kim...**,
  where Kim is its sender.
- Select a contact or a channel, then choose **Channel > Report
  someone...**, or **Report to the server's Admins...** in the
  conversation's menu. For a channel, the app asks whom, by name or
  `name@server`.
- Select a channel, then choose **Channel > Report this channel...**.

The dialog is called "Report Kim to example.org's Admins", where
example.org is your server. It has, in order:

- **What happened**: a list with the seven choices above. It starts on
  Spam for someone who is not your contact, and on Harassment or
  threats otherwise.
- **What will be sent**: a list of items with a checkbox each. From an
  item, it lists that item and up to 10 before it; the item and up to 4
  earlier ones from the same person in the day before it are checked.
  From a person or a channel, it lists the latest 10 items of the
  conversation whose history is shown, and none is checked. From an
  item, your own items between the others are listed too, not checked,
  so that you can show what you answered. The list is left out when
  there is nothing to list.
- **Play the recording** and **Stop playing**: there only when a voice
  message is listed. Select a voice message in the list and choose
  **Play the recording** to hear it. What plays is the recording that
  the report copies. A voice message whose recording is not on this
  computer reads "recording not on this computer: Play the recording
  downloads it" in the list. Playing it downloads it, and the report
  can then include it. Playing stops when the dialog closes.
- **Include the recordings of voice messages you tick**: checked by
  default. It is there only when a voice message is listed.
- **Note for the Admins (optional)**: several lines of your own
  words.
- When the report concerns another server, three checkboxes about
  passing it on. See
  [reports that concern another server](#reports-that-concern-another-server).
- When the report is about a person and its items are from a channel,
  **Also send to General's Admins** and **Include my name for General's
  Admins**, where General is the channel. Neither is checked. They are
  left out for a channel that takes no such reports. See
  [reports to a channel's Admins](#reports-to-a-channels-admins).
- **Block Kim too**: not checked. It is there only for a report about a
  person. When it is checked, sending the report also blocks them: their
  contact requests and channel invites no longer reach you, and they
  are not told. The review ends with a line that says so. The block is
  made when your server says that it has the report. When your server
  refuses the report, or the app cannot make it, nobody is blocked, and
  the draft keeps this choice. To undo a block, see
  [blocking](other-servers.md#blocking).
- **Review...**, the default button, and **Cancel**.

When this computer keeps a draft of a report about the same person or
channel, the dialog opens filled in from it, and starts with "This is
filled in from your draft, which was not sent:" and the reason. See
[report drafts](#report-drafts).

**Review...** sends nothing. It opens "Review the report", a read-only
text field with the whole report, exactly as it goes:

```text
To: the Admins of example.org
From: you, sam@example.org
About: kim@example.net
What happened: Harassment or threats
In: your conversation with Kim
2 items:
Kim, 10 December 14:02: last chance
Kim, 10 December 14:03, voice, 8 seconds, recording included
Your note: Every day.
example.org's Admins may pass this on to example.net's Admins, without your name and without your note.
```

**Send** sends it. **Back** returns to the dialog as you left it.

## Sending a report in the terminal clients

| Command | What it reports |
|---------|-----------------|
| `history report N` | Whoever sent item N of the history last shown, with that item and up to 4 earlier ones of theirs from the day before it. `last` in place of N is the newest message from someone else. |
| `history report N N N` | The same person, with exactly the items you number. |
| `contact report [NAME]` | A contact, or anyone by `name@server`. Without a name, the selected contact. No item goes with it. |
| `channel report [in CHANNEL]` | A channel: the selected one, or the one you name. Use `no-welcome` to leave out the welcome message. |

After what each command names, you can add these words:

| Word | What it does | Default |
|------|--------------|---------|
| `as WHAT` | What happened: `spam`, `harassment`, `hate`, `sexual`, `impersonation`, `illegal` or `other`. | `spam` for someone who is not your contact, `harassment` otherwise. |
| `no-recordings` | Leaves the recordings of voice messages out. | Recordings are included. |
| `pass-on` | Lets your server's Admins pass the report on to the Admins of the other server it concerns, without your name and without your note. | The report stays on your server. |
| `named` | Lets them pass it on with your name. You do not need `pass-on` as well. | Your name does not go. |
| `with-note` | Lets them pass it on with your note. You do not need `pass-on` as well. | Your note does not go. |
| `admins` | For `history report` in a channel: also sends the words to the channel's Admins, without recordings and without your name. See [reports to a channel's Admins](#reports-to-a-channels-admins). | Nothing goes to them. |
| `admins-named` | The same, with your name. | Nothing goes to them. |
| `block` | For a report about a person: also blocks them when the report is sent. | Nobody is blocked. |
| `note TEXT` | Your note. It must come last. | No note. |

The app then shows "This will be sent:" and the report, line for line
as above, and asks "Type yes to send it. Anything else cancels, and
nothing is sent." Any other answer gives "The report was not sent."

In `hermod-tui`, Control+R on an item of the history starts
`history report` for that item.

To hear a voice message before you report it, type `history play N`
with its number in the history last shown. What plays is the recording
that the report copies. Playing downloads a recording that is not on
this device, and the report can then include it. `play stop` stops it.

A one-shot command asks the same question. When it does not run in a
terminal, as in a script, nothing is sent: "A report goes only after a
person reads it and types yes. Run this in a terminal."

## After you send it

"Report sent to example.org's Admins." says that your server has
it. Your server may refuse it:

- "You have sent many reports recently. Try again later." By default
  one account may send 5 reports an hour and 20 a day, and an account
  made in the last day may send 1 a day. Your server's operators can
  change the first two.
- "Your server does not take reports from your account." Your server's
  operators can set this for an account that sends false reports.

A report that your server refuses is kept as a draft. See
[report drafts](#report-drafts).

When you report the same person or channel again within a day, and
your first report is still open, your server adds the new items and
your new note to the first report. The app then says "Added to your
earlier report about Kim." The second report still counts toward how
many you may send, and **Reports you sent** shows one report.

When a staff member resolves your report, you are told "example.org's
Admins have looked at your report about kim@example.net." You are
not told what they did.

## Report drafts

A report that was not sent is kept on this device as a draft, so that
you do not have to fill it in again. This happens when:

- Your server refuses it. The app says "The report about Kim was not
  sent:", the reason, and "It is kept as a draft; Report again to send
  it."
- The app cannot make the report when you send it, for example because
  a recording is too large. The app says "The report was not sent:",
  the reason, and the same.
- The connection closes before your server answers. When you are next
  logged in on this device, the app says "The report about Kim was not
  sent: The connection to your server closed before it answered. It is
  kept as a draft; Report again to send it."

A draft holds what you filled in: whom or what it is about, what
happened, which items you ticked, your note and your choices. It is
encrypted like the history. It never leaves the device: your server
does not have it, and your other devices do not get it. Clearing the
history leaves the drafts.

This device keeps one draft for each person or channel, and 20 drafts
at most. A newer draft about the same person or channel replaces the
older one, and past 20 the oldest is deleted. A draft is deleted when
its report is sent, and when another report about the same person or
channel is sent. Nothing else deletes a draft: it stays until you send
it or delete it.

What goes besides the report goes when your server says that it has
the report. The app then blocks the person and sends the copy to the
channel's Admins, if you chose those. When your server refuses the
report, when the connection ends before it answers, or when the app
cannot make the report, for example because a recording is too large,
the app blocks nobody and sends no copy. The draft then keeps both
choices as you made them.

To send a draft in the desktop app, do one of these:

- Report the same person or channel again. The Report dialog opens
  filled in from the draft: what happened, your note and your choices
  are as they were, and the same items are ticked if you start from
  the same conversation. Started from an item of the history, the
  items ticked are the ones for that item. Change what you want, then
  choose **Review...** and **Send**.
- Choose **File > Report drafts...**. The dialog lists the drafts,
  oldest first, as in "Draft 3, 12 December 14:02: Spam. About Kim. 2
  items, with a note. Not sent: You have sent many reports recently.
  Try again later." The buttons are:
  - **Review and send...**: closes the dialog and opens "Review the
    report" with the report exactly as it goes. **Send** sends it.
    **Cancel** sends nothing and keeps the draft.
  - **Delete...**: deletes the draft from this computer, after asking.
  - **Close**.

In the terminal clients:

| Command | What it does |
|---------|--------------|
| `account reports drafts` | Lists the drafts this device keeps, oldest first, each with its number. |
| `account reports draft N` | Shows the report of draft N as it goes, then asks "Type yes to send it. Anything else cancels, and nothing is sent." |
| `account reports draft delete N` | Deletes draft N from this device, after asking. |

A draft sent as it was goes under the same number it had for your
server. If your server did get the report the first time, it keeps one
report, not two.

A draft names its items by where they are in this device's history. If
an item is no longer there, the review does not list it.

## Reports to a channel's Admins

A channel's Admins are its staff: its Owners, Admins and Moderators.
They are members of the channel who run it. They are not your server's
staff, and they can act in the channel: kick, ban, or delete an item
for everyone. So a report about what someone did in a channel can go
to them too.

This is off unless you choose it for a report. When you choose it:

- Your app sends a copy of the report to each person on the channel's
  staff list, except you and the person you report. The review ends
  with a line that names each of them, as in "Also to General's Admins,
  kim@example.org, ana@example.net, without your name: the words, and
  no recordings." Past 10 people it names 10 and counts the rest, as
  in "and 3 more". The staff list comes from the channel's server, so
  read whom it names before you send.
- Your app sends the copy only when the channel is connected and its
  staff list and rules have arrived. Otherwise the review says
  "General's staff list and rules have not arrived on this device yet,
  so the report cannot go to its Admins now. Try again when the channel
  is connected, or send the report without that."
- The copy has an id of its own. Nothing in it matches the report that
  your server keeps.
- The copy holds what happened, the items you ticked as plain words,
  and your note. It holds no recording: a voice message goes as its
  sender, its time and its length. It holds your address only if you
  choose **Include my name for General's Admins**, or `admins-named`.
- Each copy is encrypted for one person on the staff, so only their
  devices can read it. It is not signed, so it is not proof of what
  was said or of who sent it.
- Your server and theirs see that a note went from your account to
  each of them. They do not see what it says. Someone who knows this
  can guess that you sent a report, even without your name in it.
- The copy must fit in one note of 4,048 bytes. If it does not, the
  review says "The report is too long to send to General's Admins" and
  nothing is sent. Leave some items out, shorten the note, or uncheck
  the box.
- The copies do not go through your server's report queue. They are
  held to the limits for contact requests and channel invites. They go
  only after your server has taken the report itself. When it refuses
  the report, for example with "You have sent many reports recently.
  Try again later.", no copy goes, and the draft keeps the choice.
- You are not told what the channel's Admins did.

A channel can refuse these reports. Then the desktop app leaves the
two checkboxes out, and the terminal clients say "General does not
take reports to its Admins. Send the report without that."

### For a channel's staff

When a member sends such a report, your app says "A report about Kim
in General. To read it, choose Reports about General in the channel's
menu, or type channel reports in General." Reports that arrive within
30 seconds of that one are kept without being announced.

The device that takes a report from your account's inbox keeps it,
encrypted like the history. Your other devices do not get it. A device
keeps at most 10 reports about one person for one channel. Past that,
it deletes the oldest report about that person. It keeps at most 100
reports for one channel in all. Past that, it deletes the newest
report about whoever the fewest reports are about, and that is often
the report that just came. So many reports about one person do not
push out a report about someone else, and many reports about many
people do not push out the reports that came before them. Delete the
reports you have read to make room. Clearing the channel's history
leaves them. Leaving the channel
deletes them. A report that arrives after you were taken off the
staff is not kept.

In the desktop app, select the channel and choose **Channel > Reports
about this channel...**, or **Reports about General...** in the
conversation's menu. The dialog lists the reports, oldest first, as in
"Report 3, 12 December 14:02: Spam. About kim@example.net, from
someone who did not give their name. 2 items, with a note." The
buttons are:

- **Read...**: the whole report in a read-only text field.
- **Delete...**: deletes it from this device, after asking. Whoever
  sent it is not told, and the others on the staff keep their copies.
- **Close**.

A report reads like this:

```text
Report 3 to the Admins of General, received 12 December 14:02
From: someone who did not give their name
About: kim@example.net
What happened: Spam
2 items:
Kim, 12 December 13:58: buy now
Kim, 12 December 13:59, voice, 8 seconds, no recording
Their note: Every day.
This is what its reporter copied. It is not signed, so it is not proof of what was said or of who sent it.
```

With a name, the second line is "From: someone who gives the address
sam@example.org". The name is a claim like the rest.

In the terminal clients, where Staff means the channel's Owners, Admins
and Moderators:

| Command | Who | What it does |
|---------|-----|--------------|
| `channel reports [in CHANNEL]` | Staff | Lists the reports this device keeps for the channel's staff. |
| `channel reports N [in CHANNEL]` | Staff | Reads report N. |
| `channel reports delete N [in CHANNEL]` | Staff | Deletes report N from this device, after asking. |
| `channel reports off [in CHANNEL]` | Admins and Owners | The channel takes no reports to its Admins. Members' apps stop offering it. |
| `channel reports on [in CHANNEL]` | Admins and Owners | The channel takes them again. This is the default. |

In the desktop app, **Channel > Channel settings... > Reports to the
Admins...** sets the same, for Admins and Owners. **Channel > Channel info** says
"Takes no reports to its Admins." for a channel that takes none.

Act on a report with what the channel gives you. You have no powers
on any server because of it, and nothing tells the reporter's server
what you did.

## The reports you sent

**File > Reports you sent...** in the desktop app, and `account
reports` in the terminal clients, list the reports your server still
holds from you, newest first, as in "1. To example.org, about
kim@example.net, 10 December 14:05, received". The last word is one of:

- "received": no staff member has resolved it.
- "looked at": a staff member resolved it.
- "taken back": you withdrew it.

You can take back a report that reads "received". In the desktop app,
select it and choose **Withdraw...**. In the terminal clients, type
`account reports withdraw N`, with its number in the list. Both ask
first. The app then says "Report taken back. What it held is deleted
from example.org." If your server's Admins had passed the report on to
another server, your server tells that server that you took it back.
That server then deletes what its copy held, unless its Admins have
already resolved it. If that server cannot be reached, your server
tries again every five minutes. You are not told whether a report was
passed on, so the app says the same in both cases.

Your device keeps no copy of a report after it is sent.

## Reports that concern another server

This applies only when your server has federation on, which is off by
default. See [people on other servers](other-servers.md).

A report concerns another server when the person is on one, the channel
is on one, or the conversation is hosted on one. Your own server's
Admins cannot act on an account or a channel of another server.
They can pass the report on to that server's Admins, if you allow
it.

In the desktop app, the Report dialog then has three more checkboxes:

- **Let example.org pass this on to example.net's Admins**, not
  checked by default. A report stays on your server unless you check
  it.
- **Include my name if it is passed on**, not checked by default.
- **Pass my note on too**, not checked by default.

The last two count only when the first is checked. In the terminal
clients, `pass-on`, `named` and `with-note` choose the same.

The last line of the review says what you chose: "Not passed on to
other servers." or "example.org's Admins may pass this on to
example.net's Admins, without your name and without your note.",
with "with" in place of either "without".

Your choice only allows. A staff member of your server decides whether to
pass the report on, and it is passed on once. You are not told when
that happens. The other server's Admins cannot pass it on again.

What the other server gets:

- Whom or what the report is about, and what happened.
- The items you chose, with their recordings. Items from the person
  reported keep that person's address. Your own items read "The
  reporter". Items from anyone else read "Another member".
- Your address, only if you chose that. Otherwise the report reads
  "someone on example.org, who is not named".
- Your note, only if you chose that.
- That it came from your server.

The conversation is named only to the server that hosts it.

## For server staff

Moderators, Admins and Owners of a server read its reports. A new one
is announced as "A new report is waiting for the server's Admins:
see Admin, Reports." in the desktop app, and as
"New report 4: sam@example.org reported kim@example.net. Type server
report 4 to read it." in the terminal clients. The number is this
device's own, and it stays the same while the app runs, also when the
connection is lost and made again.

What a report holds is what its reporter copied. It is not proof of
what was said, and the server never saw the conversation. Staff see the
items the reporter chose and nothing more of the conversation.

A server that has its web pages on also shows the reports in a browser,
at `/admin/reports` on the server's web address, to the same staff. The
page has the same actions, and it is where a recording is downloaded.
The server's operator guide describes it.

In **Admin > Reports...** the queue shows the subject, date,
category and permission to pass the report on. A private channel
appears as “an invite-only channel”. Two reports with that label
can be about different channels.

- **Read...** asks the server for one report. The server checks
  access each time and records the read. Only then do you see
  the permitted reporter details, note and copied items.
- **Resolve...**: asks what was made of it: "Acted on it", "Looked at
  it, and did nothing", or "It was false: this counts against its
  reporter". The reporter is told that it was looked at, never which.
- **Pass on...**: sends it to the Admins of the other server it
  concerns, if the reporter allowed that. It asks first, as in "Pass
  report 4 on to the Admins of example.net, without the reporter's
  name and without their note? They get the items the reporter chose,
  with nobody named but the person reported. This cannot be taken
  back."
- **Act on the account...**: for a report about a person, lists what
  you can do to that account: **Warn...**, **Suspend...**, **End the
  suspension**, **Keep out of public channels...** and **Let back into
  public channels**. Suspending is for Admins and Owners. The server's
  record then names this report with what you did. The report stays
  open until you resolve it. See
  [acting on an account](#acting-on-an-account).
- **Delete...**: deletes the report and what it holds, after asking.
  The reporter is not told.
- **Done**: closes the dialog.

In the terminal clients:

| Command | What it does |
|---------|--------------|
| `server reports` | Lists the reports that are waiting, numbered. |
| `server report N` | Reads report N in full. |
| `server resolve N acted`, `server resolve N no-action`, `server resolve N false` | Resolves report N. The reporter is told that it was looked at, never which. |
| `server forward N` | Passes report N on to the other server's Admins, if the reporter allowed that. |
| `server delete-report N` | Deletes report N and what it holds, after asking. |

To download recordings or see cases beyond the first page, sign
in to the staff web page and open **Reports**. The server checks
each download and records it.

The staff's actions on reports go into a record on the server:
resolving, passing on and deleting. Reading a report in an app is not
recorded.

### Acting on an account

As one of the server's staff, you have three ways to act on an account,
short of disabling it. None of them shows you anything the person said. Each is recorded on
the server with your address.

- **A warning.** You write it, at most 1,000 characters. The person's
  apps show and speak it once, as "Warning from example.org's Admins:"
  and your text. It reaches them now if one of their apps is logged in,
  and at their next login otherwise. Do not quote a report in it: the
  reporter showed those items to the staff, not to the person reported.
  Moderators, Admins and Owners can warn.
- **A suspension.** The account cannot log in for a time, from one
  minute to five years, and it ends by itself. The person is logged out
  on every device at once and is told until when, and the reason if
  you give one, at most 500 characters. Admins and Owners can suspend,
  and end a suspension early.
- **Keeping the account out of public channels.** The account opens no
  public channel and creates no public channel, until a staff member
  lets it back in. Its contacts and invite-only channels are not touched. The
  person is told that the server's staff did this, not why: a reason you give is
  for the server's record only. Moderators, Admins and Owners can do
  this. With a full address on another server, such as
  `sam@example.net`, it keeps that account out of the public channels
  your server hosts.

You act on nobody at your own role or above, and not on your own
account. An Owner is acted on only with the operator commands on the
server. Only an account on your own server can be warned or suspended.

In the desktop app, **Admin > Accounts...** lists the accounts, for
Admins and Owners. Each row says what holds for the account, as in
"sam, suspended until 19 December 14:00, kept out of public channels".
Choose an account, then what to do with it. The list offers what fits:
**Warn...**, **Suspend...** or **End the suspension**, and **Keep out
of public channels...** or **Let back into public channels**. It also
offers **Disable...** or **Enable...**, and **Remove the bot label...**
for a bot. It offers **Make local to this server...** or **Let reach
other servers again**: see
[an account that is local to your server](other-servers.md#an-account-that-is-local-to-your-server).

- **Warn...** asks for the warning.
- **Suspend...** asks how long: **1 hour**, **1 day**, **3 days**, **7
  days**, which is selected first, **30 days** or **Another
  length...**, which takes a length such as `12h`, `7d` or `2w`. It then
  asks for the reason, which you can leave empty, and asks "Suspend sam
  until 19 December 14:00? They are logged out on every device at once
  and cannot log in until then."
- **Keep out of public channels...** asks for the reason for the
  record, which you can leave empty, and then asks before it does it.

Moderators have no **Accounts...** item. They act from a report with
**Act on the account...**, or with the commands.

In the terminal clients, and in the command box of the terminal UI,
where Staff means the server's Moderators, Admins and Owners:

| Command | Who | What it does |
|---------|-----|--------------|
| `server warn NAME TEXT` | Staff | Sends the account a warning. |
| `server suspend NAME TIME [REASON]` | Admins and Owners | Suspends the account, after asking. `TIME` is a length such as `30m`, `12h`, `7d` or `2w`. A day is 24 hours. The person is told the reason. |
| `server unsuspend NAME` | Admins and Owners | Ends the suspension early. |
| `server restrict NAME [REASON]` | Staff | Keeps the account out of public channels, after asking. The reason is for the record. |
| `server unrestrict NAME` | Staff | Lets it back in. |

In place of `NAME`, `#N` means whoever report N is about, as in
`server warn #4 Stop sending links.` The server's record then names
that report. A report about a channel names no account: "Report 4 is
about a channel, not a person."

The server answers each command, as in "Warned Sam. They are told now
if they are logged in, and at their next login otherwise." or
"Suspended Sam until 19 December 2026, 14:00 UTC. The suspension ends
by itself." The server gives its times in UTC.

There is no appeal inside the apps. If you disagree with what the
staff did to your account, write to them some other way.

### Suspending a channel

When a channel itself is the problem, you can suspend it as one of
your server's staff. A suspended channel opens for nobody until you or
another staff member lifts the suspension. Moderators, Admins and
Owners can do this on their own server. For an invite-only channel
the server needs a report it can bind to a verified place in the
channel. A complaint alone gives no control over a channel.

- Everyone who has the channel open is put out and told "An Admin of
  example.org suspended General. Nobody can open it until the suspension
  is lifted. It stays in your channels, with its history."
- Nobody can open it while it lasts: not its members, not its Owners,
  and not the staff. People on other servers are put out and refused in
  the same way.
- Nothing is deleted. The channel keeps its history, its members, its
  settings and its encryption, and a public channel keeps its name.
- Leave identifying details out of reasons. Free text stays out of
  the audit record.
- When you lift the suspension, people's apps open the channel again
  the next time they connect.
- Lifting the suspension gives the channel back to its own Owners. Server
  staff can suspend the channel, lift individual suspensions or confirm
  deletion. The channel Owner can offer ownership to a member on the
  same server who has a device in the channel. They have to accept.

Suspending a channel does not let anyone read it. Your server cannot
read what is said in a channel, suspended or not.

For a public channel use **Admin > Channels...** or type
`server channels` first. Choose **Suspend channel...** or type
`server channel-suspend Lobby because spam`. To undo this, refresh
the list and use **Lift suspension** or `server channel-unsuspend Lobby`.

For a private channel use **Read...** under **Admin > Reports...**
or type `server report N` with its number. A verified case lets you
choose **Suspend reported channel...** or `server case-suspend N REASON`.
Suspension resolves the case. Reopen that case through the staff web
page or its original report number, then choose **Lift suspension**
or `server case-lift N`. A resolved case can lift only the hold it
created.

**Delete reported channel...** or `server case-delete N` asks before
permanently deleting the channel, settings and stored history for
everyone. **Delete...** or `server delete-report N` deletes the report
alone. Staff never choose individual members through these tools.

## What your server keeps

Your server keeps a report until its staff delete it, you take it back,
or its time runs out. By default, what a resolved report held is
deleted 90 days after it was resolved, and an open report that nobody
resolved ends after 180 days. A summary without the items, the note and
the recordings stays for 365 days after that. Your server's operators
can change these times. The review gives the current settings before you send.
