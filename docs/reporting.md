# Reporting to your server's moderators

A report shows the moderators of your own server what someone did, or
what a channel is. You choose what goes into it, and you read it before
it is sent. This page covers what a report holds, how to send one from
each app, how to take one back, and what the server's staff do with it.

## What a report is

Messages and voice are end-to-end encrypted. Your server cannot read or
hear them, and neither can its staff. A report is the only way they see
any of it, and they see only what you put in.

A report goes to your own server. Its moderators, admins and owners can
read it. The person you report is not told that there is a report, or
who sent it. In a conversation with only the two of you, they may still
work out that it was you.

A report holds:

- Your address.
- Whom or what it is about: a person's address, or a channel.
- What happened, one of: Spam; Harassment or threats; Hate; Sexual
  content; Impersonation; Something illegal; Something else.
- The items you chose, up to 50: each one's sender, time, and words. A
  message goes with its first 2,000 characters. A voice message goes
  with its length, and with its recording if you include it.
- The channel's welcome message, when you report a channel and this
  device has it.
- Your note, up to 1,000 characters. It is optional.
- Which conversation the items come from.
- Whether the moderators may pass it on to another server, as below.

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
  someone...**, or **Report to the server's moderators...** in the
  conversation's menu. For a channel, the app asks whom, by name or
  `name@server`.
- Select a channel, then choose **Channel > Report this channel...**.

The dialog is called "Report Kim to example.org's moderators", where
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
- **Include the recordings of voice messages you tick**: checked by
  default. It is there only when a voice message is listed.
- **Note for the moderators (optional)**: several lines of your own
  words.
- When the report concerns another server, three checkboxes about
  passing it on. See
  [reports that concern another server](#reports-that-concern-another-server).
- **Review...**, the default button, and **Cancel**.

**Review...** sends nothing. It opens "Review the report", a read-only
text field with the whole report, exactly as it goes:

```text
To: the moderators of example.org
From: you, sam@example.org
About: kim@example.net
What happened: Harassment or threats
In: your conversation with Kim
2 items:
Kim, 10 December 14:02: last chance
Kim, 10 December 14:03, voice, 8 seconds, recording included
Your note: Every day.
example.org's moderators may pass this on to example.net's moderators, without your name and without your note.
```

**Send** sends it. **Back** returns to the dialog as you left it.

## Sending a report in the terminal clients

| Command | What it reports |
|---------|-----------------|
| `history report N` | Whoever sent item N of the history last shown, with that item and up to 4 earlier ones of theirs from the day before it. `last` in place of N is the newest item from someone else. |
| `history report N N N` | The same person, with exactly the items you number. |
| `contact report [NAME]` | A contact, or anyone by `name@server`. Without a name, the selected contact. No item goes with it. |
| `channel report [in CHANNEL]` | A channel: the selected one, or the one you name. Its welcome message goes with it if this device has it. |

After what each command names, you can add these words:

| Word | What it does | Default |
|------|--------------|---------|
| `as WHAT` | What happened: `spam`, `harassment`, `hate`, `sexual`, `impersonation`, `illegal` or `other`. | `spam` for someone who is not your contact, `harassment` otherwise. |
| `no-recordings` | Leaves the recordings of voice messages out. | Recordings are included. |
| `here` | Keeps the report on your server. | The moderators may pass it on. |
| `named` | Lets your name go with it if it is passed on. | Your name does not go. |
| `with-note` | Lets your note go with it if it is passed on. | Your note does not go. |
| `note TEXT` | Your note. It must come last. | No note. |

The app then shows "This will be sent:" and the report, line for line
as above, and asks "Type yes to send it. Anything else cancels, and
nothing is sent." Any other answer gives "The report was not sent."

In `heimdall-tui`, Control+R on an item of the history starts
`history report` for that item.

A one-shot command asks the same question. When it does not run in a
terminal, as in a script, nothing is sent: "A report goes only after a
person reads it and types yes. Run this in a terminal."

## After you send it

"Report sent to example.org's moderators." says that your server has
it. Your server may refuse it:

- "You have sent many reports recently. Try again later." By default
  one account may send 5 reports an hour and 20 a day, and an account
  made in the last day may send 1 a day. Your server's operators can
  change the first two.
- "Your server does not take reports from your account." Your server's
  operators can set this for an account that sends false reports.

When a moderator resolves your report, you are told "example.org's
moderators have looked at your report about kim@example.net." You are
not told what they did.

## The reports you sent

**File > Reports you sent...** in the desktop app, and `account
reports` in the terminal clients, list the reports your server still
holds from you, newest first, as in "1. To example.org, about
kim@example.net, 10 December 14:05, received". The last word is one of:

- "received": no moderator has resolved it.
- "looked at": a moderator resolved it.
- "taken back": you withdrew it.

You can take back a report that reads "received". In the desktop app,
select it and choose **Withdraw...**. In the terminal clients, type
`account reports withdraw N`, with its number in the list. Both ask
first. The app then says "Report taken back. What it held is deleted
from example.org." A copy that was already passed on to another server
stays there.

Your device keeps no copy of a report after it is sent.

## Reports that concern another server

This applies only when your server has federation on, which is off by
default. See [people on other servers](other-servers.md).

A report concerns another server when the person is on one, the channel
is on one, or the conversation is hosted on one. Your own server's
moderators cannot act on an account or a channel of another server.
They can pass the report on to that server's moderators, if you allow
it.

In the desktop app, the Report dialog then has three more checkboxes:

- **Let example.org pass this on to example.net's moderators**, checked
  by default.
- **Include my name if it is passed on**, not checked by default.
- **Pass my note on too**, not checked by default.

The last two count only when the first is checked. In the terminal
clients, `here`, `named` and `with-note` choose the same.

The last line of the review says what you chose: "Not passed on to
other servers." or "example.org's moderators may pass this on to
example.net's moderators, without your name and without your note.",
with "with" in place of either "without".

Your choice only allows. A moderator of your server decides whether to
pass the report on, and it is passed on once. You are not told when
that happens. The other server's moderators cannot pass it on again.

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

Moderators, admins and owners of a server read its reports. A new one
is announced as "A new report is waiting for the server's moderators:
see Admin, Reports." in the desktop app, and as
"New report 4: sam@example.org reported kim@example.net. Type server
report 4 to read it." in the terminal clients. The number is this
device's own, and it stays the same while the app runs.

What a report holds is what its reporter copied. It is not proof of
what was said, and the server never saw the conversation. Staff see the
items the reporter chose and nothing more of the conversation.

In the desktop app, **Admin > Reports...** lists the reports that are
waiting, oldest first, as in "Report 4, 14:02: Spam. sam@example.org
reported kim@example.net. 2 items, with a note." A report that concerns
another server ends with whether it may be passed on, where it went, or
where it came from. The buttons are:

- **Read...**: the whole report in a read-only text field.
- **Resolve...**: asks what was made of it: "Acted on it", "Looked at
  it, and did nothing", or "It was false: this counts against its
  reporter". The reporter is told that it was looked at, never which.
- **Pass on...**: sends it to the moderators of the other server it
  concerns, if the reporter allowed that. It asks first, as in "Pass
  report 4 on to the moderators of example.net, without the reporter's
  name and without their note? They get the items the reporter chose,
  with nobody named but the person reported. This cannot be taken
  back."
- **Delete...**: deletes the report and what it holds, after asking.
  The reporter is not told.
- **Done**: closes the dialog.

In the terminal clients:

| Command | What it does |
|---------|--------------|
| `server reports` | Lists the reports that are waiting, numbered. |
| `server report N` | Reads report N in full. |
| `server resolve N acted`, `server resolve N no-action`, `server resolve N false` | Resolves report N. The reporter is told that it was looked at, never which. |
| `server forward N` | Passes report N on to the other server's moderators, if the reporter allowed that. |
| `server delete-report N` | Deletes report N and what it holds, after asking. |

The apps do not play a report's recordings, and do not download them.
On the server, `heimdall-server report show ID --save-audio FOLDER`
saves them as Ogg Opus files. When more reports are waiting than fit in
one answer, the list ends with how many more there are; `heimdall-server
report list` on the server shows all of them.

The staff's actions on reports go into a record on the server:
resolving, passing on and deleting. Reading a report in an app is not
recorded.

The apps have no warn, suspend or restrict action for an account. Use
the account tools under **Admin**, and the operator commands on the
server.

## What your server keeps

Your server keeps a report until its staff delete it, you take it back,
or its time runs out. By default, what a resolved report held is
deleted 90 days after it was resolved, and an open report that nobody
resolved ends after 180 days. A summary without the items, the note and
the recordings stays for 365 days after that. Your server's operators
can change these times.
