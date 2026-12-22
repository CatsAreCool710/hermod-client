# Logging in

This page covers logging in with every Hermod app: your address and the
server, passwords, staying logged in, creating an account, `hermod://`
links, logging in through the browser, two-step verification, and what
happens the first time you log in on a new device. Accounts and servers
work the same in every Hermod app, the Android app included.

The desktop app's whole window is described in
[the desktop app](desktop-app.md), and the terminal clients' login in
[the terminal clients](terminal-clients.md#logging-in).

## Your address and the server

On desktop and Android, enter a server such as `example.org`. If you enter
`kim@example.org` instead, Hermod finds the same server and fills in Kim's
name on the web page. For a password form in the app, use the full address.

The app finds the server from your address. For `kim@example.org`, it
reads `https://example.org/.well-known/hermod`, which says where the
server is. The server can be on another host, such as
`hermod.example.org`. Once it is found, the app says "Found the server
for example.org at" and the server's address.

In the terminal clients, use `--server` (or `-s`) to specify a server
directly when discovery is unavailable. It accepts these forms.

- a host, such as `hermod.example.org`, reached with encryption
  (`wss://`) on the standard port;
- a host and port, such as `hermod.example.org:8443`;
- a whole `ws://` or `wss://` address.

A host typed without `ws://` or `wss://` is reached without encryption
only when it is this computer or the local network: `localhost`, a name
ending in `.localhost` or `.test`, or a private IP address, such as
`hermod.test` or `192.168.1.20`. Those are reached with plain `ws://` on
port 7373, unless you type another port. For any other server without
encryption, type `ws://` yourself.

A server's own discovery document that gives a plain `ws://` address for
anything but this computer or the local network is refused, so your
password never crosses the internet unencrypted.

For terminal logins type the full address even when you give the server. The computer keeps
its keys for the account under that address. If the server logs you in as
anyone else, the app ends the session and says "The server logged you in
as" the other address, "not as" yours, "The session was ended so nothing
is kept for the wrong account."

The apps connect over QUIC, which uses UDP, when the server offers it,
and over a WebSocket when UDP is blocked. The diagnostic log says which.

## Passwords

In the built-in form the password stays in the app. The browser also
checks it locally, but its script comes from the server. An operator who
changes that script could collect a password. A password alone cannot open
messages on a new device. Linking still needs another device or the
recovery key.

Logging in, creating an account and
changing your password use OPAQUE, so the server keeps only a record it
cannot work out your password from, and learns nothing it could log in
with. A password is 8 to 256 characters. The details are in the
protocol's [logging in](../protocol/docs/login.md).

To change your password, see [login security](keys-and-devices.md#login-security).

## Logging in on the desktop app

Enter the server in **Server, like example.org**. Choose whether to
**Stay logged in** and press Enter or choose **Log in**. Hermod announces
what it is waiting for. On servers with web pages, follow
[logging in through the browser](#logging-in-through-the-browser).
If the server advertises no pages, enter the full address and password
in the app. A discovery error leaves you at the server box.

When the app starts and this computer stays logged in as the address in
**Address, like kim@example.org**, it logs in by itself. With **Start in
the notification area when the login is saved** on, in **File** >
**Settings** > **Window**, it then goes straight to the notification area.
See [the notification area](desktop-app.md#the-notification-area).

Only one copy of the desktop app runs for each Windows or Linux user.
Starting it again brings the running copy to the front.

## Logging in on the terminal clients

```sh
hermod-cli login kim@example.org
hermod-cli --server 127.0.0.1:7373 login kim@hermod.test
hermod-cli --no-remember login kim@example.org
hermod-tui kim@example.org
```

- `hermod-cli login` asks for your password without showing it, then
  logs in and saves the login. From then on, `hermod-cli` on its own, or
  with your address, logs in with the saved login.
- `hermod-tui` opens its login screen with the address filled in. Type
  your password, or press Enter on the address to use the saved login.

Every option and key is in
[the terminal clients](terminal-clients.md#logging-in) and
[the login screen](terminal-clients.md#the-login-screen).

## Staying logged in

Unless you say not to, the server gives the app a login for this
computer, and the app logs in with it by itself next time. The password
itself is never saved.

- The desktop app saves it when **Stay logged in on this computer** is
  on, which it is to start with.
- The terminal clients save it unless you start them with
  `--no-remember`.

Where it is saved:

- on Windows, in Windows Credential Manager;
- on macOS, in your login keychain, as a **Hermod** entry;
- on Linux, in the Secret Service keyring, such as GNOME Keyring or
  KWallet, when one is running, or else in a file only you can read, in
  `~/.local/share/hermod/tokens/`;
- in a portable copy, in its `data` folder.

Each saved login shows in your list of devices as "Hermod on" and the
computer's name. See [devices](keys-and-devices.md#devices-that-stay-logged-in).

If the login cannot be saved, the desktop app says "Could not save the
login on this computer:" and why. You are still logged in, until the app
closes.

When you do not stay logged in, the app still does not ask for your
password again after a lost connection. It holds a login for that session
in memory only, never on disk. That login shows in your devices list as
"Hermod on" and the computer's name, then "(until it closes)", and is
ended on the server when you log out or quit. If the app is stopped
without the chance to end it, that login runs out by itself after a time,
and you can log it out sooner from your devices list.

## Logging out

- In the desktop app, choose **File** > **Log out** (Ctrl+L).
- In the terminal clients, type `account logout`.

When this computer stays logged in, logging out first asks. The desktop
app says "Log out? This computer's encryption keys and history for the
account are deleted too, so using the account here again needs another of
your devices or your recovery key. To keep them, choose No and close the
window instead." Logging out then gives the saved login back to the
server and deletes this computer's keys and history for the account.
When this computer does not stay logged in, logging out ends the session
without asking, and keeps the keys and history.

Closing the window, or **File** > **Quit**, keeps the saved login, the
keys and the history.

You can also log out any of your devices from another one, or from the
server's account web page. See
[devices](keys-and-devices.md#devices-that-stay-logged-in).

## Creating an account

Whether you can create an account depends on the server. Sign-ups may be
open to anyone, need an Admin to approve each new account, or be closed,
in which case you need an invite.

On desktop or Android, enter the server and choose **Create an account**.
Follow the web page through any rules and email checks. Choose **Allow**
to return to Hermod. If an Admin must approve the account, the app says
so and returns to the server box. Log in once the request is approved.

For an invite link or a server without web pages, the desktop dialog offers

- **Address you want, like kim@example.org**.
- **Password**.
- **Confirm password**.
- **Invite code or link (optional)**: an invite code, or a whole invite
  link. Pasting an invite link fills in the server and the domain.
- **Note to the Admins (if sign-ups need approval)**.
- **Server, only if it cannot be found from your address**.
- **Create account** and **Cancel**.

The app checks what you typed before anything is sent, and says what is
wrong, such as "Type the address you want, such as kim@example.org.", "A
password needs 8 to 256 characters. A long phrase works best." or "The
passwords do not match. Type the password again."

When you choose **Create account**, read any server rules and check
**I agree to the server's rules**. If asked, enter your email address.
An invite skips approval only. Enter or paste the six-digit code within
15 minutes. Five wrong tries end the code. Use **Send again** after a
minute. Unverified accounts expire after 24 hours. Updated rules appear
once at the next login.

After any required verification, one of three things happens:

- You are logged in. The app says "Your account" and your address, "is
  created, and you are logged in."
- The account waits for an Admin to approve it. The app says "Your
  account" and your address, "is created and is waiting for an Admin to
  approve it. Log in once they have."
- The server says why not, such as sign-ups being closed, the name being
  taken, or the invite being used up. The dialog opens again, with the
  reason and the box it is about.

In the terminal clients, use `hermod-cli account signup`, or F2 on the
`hermod-tui` login screen. See
[the terminal clients](terminal-clients.md#logging-in).

A new account makes your account's keys and a recovery key. See
[your recovery key](keys-and-devices.md#your-recovery-key).

## Hermod links

Shareable links use your server's HTTPS page when available. Tapping
one opens **Open in Hermod**. For a portable copy, use **Copy link**
and paste it into Hermod. Apps read pasted web links locally and confirm
the destination named after the hash. They never fetch the page.
Opening a page in a browser reveals the visitor's IP address to that
server and may put the link in browser history.

All four kinds also have app links. Login links are always app links.

| Link | What it does |
|------|--------------|
| A login link, `hermod://login?...` | Logs the app in as its account. It works once, for a few minutes. It works like a password. |
| An invite link, `hermod://invite?...` | Opens account creation with the server and the invite code filled in. It works like a password until it is used up. |
| A channel link, `hermod://channel/...` or `hermod://local-channel/...` | Joins the channel. For a private channel, it lets you join. The app asks first, and says what the channel is and who made it. |
| A contact link, `hermod://contact/...` | Sends a contact request to whoever made it. The app asks first. See [contact links](other-servers.md#contact-links). |

Login links are made on the server's account web page, or by **File** >
**Log in on a phone...** in the desktop app (see
[logging in on a phone](#logging-in-on-a-phone)). Invite links come from
the server's staff, or from members if the server lets them invite. See
[channels and staff](channels-and-staff.md).

Login links and invite links are never shown, saved in history or
written to the log, and never taken on a shell's command line, where the
shell's history and other programs would see them. A contact link, and a
link to a private channel, carries a ticket. It is shown, since it
is made to be shared, but the terminal clients do not take it on a
shell's command line either.

### Opening a link in the desktop app

- An installed copy opens `hermod://` links from your browser and other
  programs. If the app is already running, the link goes to it. On
  macOS, Hermod takes them once it is in Applications and has been
  opened once.
- A portable copy does not register itself for `hermod://` links, so
  nothing opens it when you follow one. If an installed copy has
  registered itself on the computer, a link you follow opens that copy
  instead. Paste the link into the portable copy in one of the ways
  below. See [links opened from a browser or another
  program](desktop-app.md#links-opened-from-a-browser-or-another-program).
- To open a link you copied, choose **File** > **Paste a link**
  (Ctrl+Shift+K), which reads the clipboard. If the clipboard has no link,
  it says "The clipboard has no Hermod link. Copy one first."
- You can also paste a link into **Address, like kim@example.org** in the
  login window, or into the **Create an account** dialog. The link is
  taken out of the box and opened.

What happens next depends on the link:

- **A login link** never logs you in by itself. The app first asks, in a
  dialog named **Login link**: "Log in as" the link's address, "on the
  server at" its host, "from a login link? Say yes only if you just asked
  for this link on your own account page." If you are logged in, it adds
  that this ends that login. If this computer already stays logged in as
  that address, it adds that logging in from the link replaces that.
  **Yes** logs in. **No** says "Did not use the login link." **Stay logged
  in on this computer** decides whether the link's login is kept.
- **An invite link** opens **Create an account** with the invite filled
  in, and says "An invite to sign up on" the server's domain, "Type the
  name you want, and a password." If you are logged in, the app first asks
  whether to log out and create a new account with it. This computer keeps
  its saved login.
- **A channel link** first asks whether to join, and says what the
  channel is and who made it. Before you are logged in, the app says "Got
  a link to the channel" with its name and server, "You will join the
  channel once you are logged in." It asks once you are logged in.
- **A contact link** first asks whether to send a contact request to
  whoever made it. Before you are logged in, the app says "Got a contact
  link for" their address, "You are asked about it once you are logged
  in."

### Opening a link in the terminal clients

- Paste a link wherever `hermod-cli` asks for your address, or use
  `hermod-cli login --link`, which asks for it without showing it.
- Once logged in, type `account paste`, which asks for a link without
  showing it.
- In `hermod-tui`, paste a link at the address on the login screen.

A login link or invite link typed or pasted on the input line shows as
stars and is kept out of its history. See
[questions and secrets](terminal-clients.md#questions-and-secrets).

A channel link pasted before you are logged in is saved, and the channel
joined once you are.

### Links that are refused

A login link that would connect without encryption to anything but this
computer is refused: "The link would connect to" its host "without
encryption, so it was not used." A link this version does not know says
"That Hermod link is incomplete or not supported by this version, so it
was ignored."

## Logging in through the browser

Desktop opens the default browser. Android opens a Custom Tab or the
ordinary browser. Use a password, a passkey or a password manager. Complete
any two-step check and read the access warning before choosing **Allow**.
Hermod opens the profile of the account you approved and speaks the address.

While waiting, choose **Open the page again** or **Cancel**. An answer
for a canceled request cannot complete a later one. To use a different
device, choose **Use a code on another device** and follow its instructions.

In the terminal clients, use `hermod-cli --browser login`, or F3 on the
`hermod-tui` login screen. Both show the address and the code. See
[the terminal clients](terminal-clients.md#logging-in).

The app then shows in your devices list, and on the server's account web
page, where you can log it out.

The other way round, the app can log a browser in to your account: see
**Approve a browser's login...** in
[login security](keys-and-devices.md#login-security).

## Logging in on a phone

In the desktop app, choose **File** > **Log in on a phone...**. The app
asks the server for a login link and shows the **Log in on a phone**
dialog, with:

- a QR code of the login link, to scan with Hermod on your phone, from
  its login page;
- **Login link, to send to your phone**, with **Copy link**;
- **Close**.

The link works once, for the number of minutes the dialog says. Anyone
who has it can log in as you, so do not show it to anyone else. Then link
the phone, as on any new device: see [on a new device](#on-a-new-device).

## Two-step verification

If your account has an authenticator app or passkeys turned on, logging
in with your password then asks for a second step. Logging in through
the browser asks for it on the server's page instead.

- With an authenticator app, type the 6-digit code it shows now, or one of
  your backup codes.
- With passkeys only, type one of your backup codes, or cancel and log in
  through the browser, where the passkey works.

In the desktop app, a dialog named **Two-step verification** asks, with
**Code**, **Log in** and **Cancel**. If the code is wrong, it opens again
with the server's reason above. **Cancel** ends the login, and the app
says "Login canceled."

In the terminal clients, the prompt asks for the code. See
[the terminal clients](terminal-clients.md#logging-in).

Turning two-step verification on and off, and new backup codes, are in
[login security](keys-and-devices.md#login-security).

## On a new device

The first device you log in on makes your account's keys. Every device
after that needs those keys before it can open your lists and
conversations. The first time you log in on it, a new device says "This
device is not linked to your account yet." and shows an 8-digit code.
Echo, the test contact, works meanwhile.

You have three choices:

1. **Link it** from a device you already use: type the code there.
   - In the desktop app, choose **File** > **Link a device...**
     (Ctrl+Shift+L), type the code, and choose **OK**.
   - In the terminal clients, type `account link CODE`.
   - In the Android app, choose to link a device and type the code.

   The keys go across encrypted with the code, so the server cannot read
   them. The new device then says "This device is linked to your
   account."
2. **Restore with your recovery key**, the 12 words you kept when you
   made the account.
3. **Start over** with new keys, if you have neither another device nor
   your recovery key.

In the desktop app, the new device shows a dialog named **Link this
device**, with the code, **Restore with recovery key**, **Start over** and
**Cancel**. Once you have typed the code on your other device, choose
**Cancel**. **Restore with recovery key** asks you to "Type your recovery
key: the twelve words, in order, with spaces between them."

In the terminal clients, type `account recover` or `account startover`.

More on each choice is in [keys and devices](keys-and-devices.md).

## When a login ends

The app says why a session ended. In the desktop app, the login window
comes back, with the reason under the buttons. In the terminal clients,
see [when the connection drops](terminal-clients.md#when-the-connection-drops).

- A login that is no longer good, because the password was changed, this
  device was logged out, or the account's keys were changed, is
  forgotten. Log in again with your password.
- A disabled account, or one waiting for an Admin to approve it, keeps
  its saved login. Ask the server's Admins.
- When there have been too many attempts, or the server is busy, the
  login fails and says why, and a saved login is kept. Try again later.
  `hermod-cli daemon`, and `hermod-tui` logging in with a saved
  login, try again by themselves, waiting longer each time.

If your server's staff suspend your account, every app is logged out
at once and says "Your account on example.org is suspended until 19
December 14:00. The Admins said: REASON." The time is in your device's
own time zone, and the last sentence is there only if the staff gave a
reason. Until then every login is refused with the same message. Your
saved login is kept, so after that time you start the app, or choose
**Log in**, and you are logged in without your password. The terminal
UI and `hermod-cli daemon` do not try again by themselves while the
account is suspended.

Once you are logged in, every app keeps the session through a lost
connection or a server restart, and logs in again by itself. See
[connection lost](troubleshooting.md#connection-lost-reconnecting).

## Forgot password

Enter the Hermod address and choose **Forgot password**. On a server that offers email reset, enter your verified email address again. Paste the emailed code, enter your authenticator or backup code if asked, and confirm the new password. A logged-in device can stop the reset or approve it early. Otherwise it takes effect after the server's wait, normally one hour, and other sessions end.

The server keeps a keyed hash and verification time. Staff never see the address. A reset recovers the login only. To recover keys, link another device or use the recovery words. Without either, starting over changes the keys and contacts must accept them again. Passkeys and two-step verification stay in place.
