# Hermod client

The apps for Hermod, a privacy-first push-to-talk app: channels and
contacts, live voice with talk tones, end-to-end encrypted, on a server you
can host yourself that cannot hear what is said.

## Very experimental

Hermod is very experimental. Its encryption and login code have not
had an independent security audit. Do not rely on it yet to keep
anything private or to reach anyone when it matters. It is written with
AI help; see [How Hermod is made](#how-hermod-is-made).

## Layout

- `crates/hermod-core`: what every client shares: the engine
  (connections, encryption, talking, moderation), audio, saved logins
  and the diagnostic log.
- `crates/hermod-gui`: the desktop app for Windows, macOS and Linux, made with
  native controls (wxWidgets, through wxDragon). The program is called `hermod`.
- `crates/hermod-cli`: the terminal client for Linux, `hermod-cli`.
- `crates/hermod-tui`: the terminal UI for Linux, a full-screen app,
  `hermod-tui`.
- `crates/hermod-mobile`: the engine for the Android app
  (hermod-android), made callable from Kotlin with UniFFI.
- `crates/hermod-bindgen` builds the Kotlin generator for the build
  computer. It reads the Android library without compiling the engine again.
- `scripts/`: building and packaging on Windows, macOS and Linux, installing
  build dependencies, running the tests.
- `packaging/`: the Windows installer, the macOS icon and `Info.plist`
  additions, and the Linux menu entry. The Arch
  packages are in their own repository,
  [hermod-pkgbuilds](https://github.com/CatsAreCool710/hermod-pkgbuilds).
- `protocol/`: the wire protocol and encryption shared with the server, a
  git submodule (the hermod-protocol repository).
- `docs/`: the documentation.

## Getting it

- **Windows:** the installer, or the portable zip, made by
  `scripts\package-windows.ps1`.
- **Linux:** a download for x86_64 and 64-bit ARM (aarch64, such as a
  Raspberry Pi) with each release, made by `scripts/package-linux.sh`.
- **Arch Linux:** the packages in
  [hermod-pkgbuilds](https://github.com/CatsAreCool710/hermod-pkgbuilds):
  `hermod` for the desktop app and `hermod-cli` for the terminal clients,
  each built from source or from the download.
- **From source,** with Rust 1.95 or later: clone with `git clone --recursive`, then
  `scripts\build-windows.ps1` on Windows, or `scripts/install-deps.sh` and
  `cargo build --release -p hermod-gui` on Linux.

The [installation guide](docs/install.md) has the details, including the
tools Windows builds need.

## Using it

Log in with your address, such as `kim@example.org`, and password; the
app finds the server from the address. The main window has the sections
on the left: **Contacts**, **Private channels**, **Public channels**,
**Local channels**, **Requests** and **Reports**. Beside them are the
list of the section shown, the history of the selected conversation, its
buttons, and **Activity**, a log of everything the app announced. Echo, a test contact, is in your list to
start with: talk to it and it plays back what you said. Remove it when you
are done with it; adding a contact named echo brings it back.

- Hold the push-to-talk key, the backtick (`` ` ``), to talk to the
  selected conversation, and let it go to stop. Ctrl+T starts talking,
  and Ctrl+T again stops.
- Ctrl+M writes a message. Enter on a message in the history list replies
  to it, and Enter on a voice message plays it.
- Ctrl+N creates a channel, Ctrl+Shift+A joins one, and Ctrl+K adds a
  contact.
- **File** > **Account...** holds what goes with your account to every
  device; **File** > **Settings...** (Ctrl+,) holds what this computer
  does.
- F1 lists the keys.

[The desktop app](docs/desktop-app.md) describes the window, every menu
and dialog, and every setting. `hermod-cli` and `hermod-tui` have
[the terminal clients](docs/terminal-clients.md).

## Documentation

Start at the [documentation index](docs/index.md). In it:

- [Installing and building](docs/install.md)
- [The desktop app](docs/desktop-app.md)
- [The terminal clients](docs/terminal-clients.md)
- [Logging in](docs/logging-in.md)
- [Keys and devices](docs/keys-and-devices.md)
- [Settings, profiles and who can hear](docs/settings.md)
- [Channels and staff](docs/channels-and-staff.md)
- [Sounds and sound packs](docs/sounds.md)
- [Making a sound pack](docs/making-sound-packs.md)
- [Scripting and the control socket](docs/scripting.md)
- [Troubleshooting](docs/troubleshooting.md)

How the encryption works and what the server can see are in the protocol
repository: [encryption](protocol/docs/encryption.md) and
[privacy](protocol/docs/privacy.md).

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
See [reporting a problem](docs/troubleshooting.md#reporting-a-problem)
for what to include.

## License

The desktop app, the terminal client, the terminal UI and the engine
(`crates/hermod-core` and `crates/hermod-mobile`) are free software
under the GNU General Public License, version 3 or later
([LICENSE](LICENSE)). You may use, change and share them. If you share
a changed version, or an app built on the engine, you must offer its
source code under the same license. They come with no warranty of any
kind.

The protocol crates are under the MIT license or the Apache License,
version 2.0, at your choice. Codec2, used for the Ultra low voice
quality, is under the GNU Lesser General Public License, version 2.1. The
screen reader libraries shipped for Windows keep their own licenses, in
the `licenses` folder.

The documentation, in `docs/`, is under the Creative Commons Attribution
4.0 International license ([docs/LICENSE](docs/LICENSE)): anyone may share and adapt it,
crediting Jeremiah Ticket and the Hermod contributors. Code examples in
it, such as commands and scripts, may also be used under the license of
the code they work with.

Copyright 2026 Jeremiah Ticket and the Hermod contributors.

## Contributing

See `CONTRIBUTING.md`: setting up (`scripts/setup-dev.sh`), the `dev` and
`main` branches, commit messages, the checks that run before each push and
in CI, versions, the changelog and releases.
