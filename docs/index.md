# Hermod apps documentation

Hermod is a privacy-first push-to-talk app: channels and contacts, live
voice with talk tones, text messages and missed voice, all end-to-end
encrypted, on a server that cannot hear or read what is said. This is the
guide to the apps for computers:

- `hermod`, the desktop app for Windows, macOS and Linux;
- `hermod-cli`, the line-by-line terminal client for Linux;
- `hermod-tui`, the full-screen terminal app for Linux.

The Android app has its own guide, in the hermod-android repository's
`docs` folder. Accounts, servers and channels work the same in every
Hermod app.

Hermod is very experimental. Its encryption and login code have not had
an independent security audit. Read
[Very experimental](../README.md#very-experimental) in the README before
relying on it.

## Guides

- [Installing and building](install.md): the Windows installer and
  portable copy, the Linux packages, and building from source.
- [The desktop app](desktop-app.md): the login window, the main window,
  talking, the history list and replies, every menu, and every setting
  in the Account and Settings dialogs.
- [The terminal clients](terminal-clients.md): `hermod-cli` and
  `hermod-tui`, every command group and command, every key, one-shot
  commands, and running Hermod in the background.
- [Logging in](logging-in.md): addresses and servers, passwords, creating
  an account, Hermod links, logging in through the browser or on a
  phone, two-step verification, and new devices.
- [Keys and devices](keys-and-devices.md): verifying contacts, the
  recovery key, linking devices, changing keys, starting over, and
  logging devices out.
- [Settings, profiles and who can hear](settings.md): what each setting
  does, the terminal clients' settings, being invisible, who can hear,
  audio, voice activity, voice quality, pinning, mute and volume.
- [Channels and staff](channels-and-staff.md): creating and joining
  channels, channel levels and channel settings, reporting, and the
  server's staff roles and tools.
- [People on other servers](other-servers.md): contacts, talking,
  messages and channels on other servers, contact requests and invites
  from other servers, blocking, what happens when a server cannot be
  reached, and what other servers learn. It is off unless your server's
  operators turn it on.
- [Reporting to your server's Admins](reporting.md): what a report
  holds, choosing what is sent and reading it first, taking a report
  back, passing a report on to another server, and what the server's
  staff do with reports.
- [Sounds and sound packs](sounds.md): every sound, the sound styles, and
  choosing and changing sounds.
- [Making a sound pack](making-sound-packs.md): the files, their names
  and formats, and theme.txt, for every Hermod app.
- [Scripting and the control socket](scripting.md): controlling Hermod
  from scripts and other programs.
- [Troubleshooting](troubleshooting.md): logging in, connecting, sound,
  logs, and reporting a problem.

## Elsewhere

- The design documents are in the protocol repository, a git submodule at
  `protocol/`: [how the encryption works](../protocol/docs/encryption.md),
  [what the server can and cannot see](../protocol/docs/privacy.md) and
  [logging in](../protocol/docs/login.md).
- Running a server is documented in the hermod-server repository.
- Working on the apps: [CONTRIBUTING.md](../CONTRIBUTING.md).

## How Hermod is made

Much of Hermod's code and documentation is written with AI coding
tools, directed by its maintainer, a programmer who uses a screen reader
every day. The maintainer reviews the AI's changes before they go in, and
changes are formatted, linted and tested on Windows and Linux before they
are committed. Security-sensitive parts are built on established
libraries instead of being written from scratch, and AI reviews of the
design and code are run along the way, but none of that replaces an
independent audit.

AI can get things wrong in ways that are not obvious, including in
security code. If something looks wrong, reads oddly or does not work
with your screen reader, please report it.

If software made with AI is not for you, that is completely fine, and no
hard feelings.

## Getting help

[Report problems on GitHub](https://github.com/CatsAreCool710/hermod-client/issues).
See [reporting a problem](troubleshooting.md#reporting-a-problem) for
what to include. If something does not work with your screen reader, say
which screen reader and which system you use.

## License

The desktop app, the terminal client, the terminal UI and the engine
(`crates/hermod-core` and `crates/hermod-mobile`) are free software
under the GNU General Public License, version 3 or later
([LICENSE](../LICENSE)). You may use, change and share them. If you share
a changed version, or an app built on the engine, you must offer its
source code under the same license. They come with no warranty of any
kind.

The protocol crates are under the MIT license or the Apache License,
version 2.0, at your choice. Codec2, used for the Ultra low voice
quality, is under the GNU Lesser General Public License, version 2.1. The
screen reader libraries shipped for Windows keep their own licenses, in
the `licenses` folder.

The documentation, in `docs/`, is under the Creative Commons Attribution
4.0 International license ([LICENSE](LICENSE)): anyone may share and adapt it,
crediting Jeremiah Ticket and the Hermod contributors. Code examples in
it, such as commands and scripts, may also be used under the license of
the code they work with.

Copyright 2026 Jeremiah Ticket and the Hermod contributors.
