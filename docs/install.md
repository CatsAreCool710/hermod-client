# Installing and building

Hermod has a desktop app, `hermod`, for Windows and Linux, and two
terminal clients, `hermod-cli` and `hermod-tui`, for Linux only. This
page covers getting each one onto your computer, where each keeps what it
saves, and building them yourself.

Hermod never checks for updates, downloads them or installs them by
itself, on any system.

## Windows

There are two downloads:

- `hermod-VERSION-windows-setup.exe`, an installer;
- `hermod-VERSION-windows-portable.zip`, a portable copy, which runs
  from any folder and keeps everything beside itself.

Both hold `hermod.exe`, the two libraries that let the app speak through
your screen reader (`nvdaControllerClient64.dll` and `SAAPI64.dll`), and a
`licenses` folder with Hermod's license and the licenses of those two
libraries. [Making the Windows downloads](#making-the-windows-downloads)
says how they are made.

### The installer

The installer installs Hermod for your Windows user only. It needs no
administrator rights.

1. Run `hermod-VERSION-windows-setup.exe`. The first page is **Set up
   Hermod VERSION**. Choose **Next**.
2. Choose the folder. It is `%LOCALAPPDATA%\Programs\Hermod` to start
   with. Choose **Next**.
3. Choose the parts to install:
   - **Hermod (required)**: the app, a Start menu shortcut, and an entry
     in Windows' list of installed apps. It cannot be turned off.
   - **Desktop shortcut**: off to start with.
   - **Start Hermod when I log in to Windows**: off to start with. You
     can change it later in the app, in **File** > **Settings** >
     **Window**, or in Windows' own list of startup apps. See
     [settings](settings.md).
4. Choose **Install**.
5. The last page has **Start Hermod now**. Choose **Finish**.

Each time an installed copy starts, it makes `hermod://` links open it,
for your Windows user. See [Hermod links](logging-in.md#hermod-links).

### Updating

To update, download the newer `hermod-VERSION-windows-setup.exe` and run
it. There is no need to uninstall first.

- The first page is **Update Hermod from** the installed version **to**
  the new one, and names the folder Hermod is in.
- It does not ask for a folder or about shortcuts. It updates Hermod
  where it is, and leaves your shortcuts as they are: a shortcut you
  removed is not put back.
- If Hermod is running, Setup asks first: "Hermod is running and has
  to close before it can be updated. If you are talking, talking stops.
  Your login, settings, keys and history are kept." **OK** closes
  Hermod, the same as **File** > **Quit**. **Cancel** leaves it running
  and stops Setup.
- If Hermod has not closed after 15 seconds, perhaps because a dialog is
  open in it, Setup says "Hermod is still running. Close it (File,
  Quit), then choose Retry." Close Hermod yourself, then choose
  **Retry**.
- Only the program files are replaced. Your settings, encryption keys,
  history, sound packs, logs and saved login are not touched, so you stay
  logged in as the same device.

Running the installer of the version that is already installed says
**Install Hermod VERSION again**, and installs it again, which repairs
the program files.

Running an older installer over a newer Hermod asks first whether to
replace the newer version with the older one anyway. **No** is the
default answer and stops Setup. Going back to an older version is not
supported: it may not be able to open the settings, keys and history the
newer one saved. See
[files from another version](troubleshooting.md#files-from-another-version).

A silent install (`/S`) updates in the same way, but stops instead of
asking when Hermod is running or when the installed version is newer.

### Uninstalling

Uninstall Hermod from Windows' list of installed apps. The uninstaller
asks before it closes a running Hermod, as Setup does. It removes the
program, its shortcuts, the `hermod://` link handler and the startup
entry. It keeps your data in `%APPDATA%\Hermod` and your saved login in
Windows Credential Manager, so installing again picks up where you left
off. To remove your data too, delete that folder after uninstalling.

### The portable copy

The zip holds a `Hermod` folder that runs from anywhere, such as a USB
drive. Unpack it and run `hermod.exe`.

What makes it portable is the `data` folder beside `hermod.exe`:

- Everything is saved in `data`: settings, keys, history, sound packs,
  logs, and the saved login, which is a file there instead of an entry in
  Windows Credential Manager.
- It writes nothing to the registry, and does not register itself for
  `hermod://` links. When you follow a link in a browser or another
  program, nothing opens the portable copy. If an installed copy has
  registered itself on the computer, the link opens that copy. Otherwise,
  nothing opens the link. To use a link, copy it, then choose **File** >
  **Paste a link** (Ctrl+Shift+K) in the portable copy. See
  [Hermod links](logging-in.md#hermod-links) and [links opened from a
  browser or another
  program](desktop-app.md#links-opened-from-a-browser-or-another-program).
- It runs alongside an installed copy, or another portable copy, without
  the two getting in each other's way.

Keep the folder private: anyone who copies it can use your account. Any
copy of `hermod.exe` with a `data` folder beside it is portable. Remove
or rename the folder and it saves its data where an installed copy does.

To update a portable copy, unpack the new zip, then move your `data`
folder into the new `Hermod` folder, in place of its empty one.

### Where things are saved on Windows

| What | Where |
|------|-------|
| The program | `%LOCALAPPDATA%\Programs\Hermod\hermod.exe` |
| Settings (`settings.ini`), encryption keys and history (`keys`), sound packs and logs (`logs`) | `%APPDATA%\Hermod` |
| The saved login, and the key that encrypts the key and history files | Windows Credential Manager |
| Everything, in a portable copy | The `data` folder beside `hermod.exe` |

## Linux

### Arch Linux packages

The Arch packages live in their own repository,
[hermod-pkgbuilds](https://github.com/CatsAreCool710/hermod-pkgbuilds),
for x86_64 and 64-bit ARM (aarch64, such as a Raspberry Pi). Each comes
four ways:

| Package | What it installs |
|---------|------------------|
| `hermod`, `hermod-cli` | built from the source of the newest stable release |
| `hermod-git`, `hermod-cli-git` | built from the newest commit on the dev branch |
| `hermod-bin`, `hermod-cli-bin` | the newest stable release's Linux download |
| `hermod-dev-bin`, `hermod-cli-dev-bin` | the newest dev pre-release's Linux download |

`hermod` is the desktop app, with a menu entry that opens `hermod://`
links. `hermod-cli` is the terminal clients, `hermod-cli` and
`hermod-tui`, with the systemd user units, and needs no desktop. Install
either or both. To build and install one:

```sh
git clone https://github.com/CatsAreCool710/hermod-pkgbuilds.git
cd hermod-pkgbuilds/hermod-cli-dev-bin
makepkg -si
```

There is no stable release yet, so for now use the `-git` or `-dev-bin`
packages. Building the desktop app from source compiles wxWidgets and
takes a while. The repository's README has the details, including how
to check where a download was built.

Optional packages:

- `openal`: sound through PipeWire or PulseAudio, in a text console as
  well as on a desktop. See [sound on Linux](#sound-on-linux).
- `gnome-keyring`, or any other Secret Service provider: keeps the saved
  login in a keyring instead of a private file.
- `orca`: a screen reader for the desktop.

The systemd user units are installed but not turned on. See
[running in the background](terminal-clients.md#running-in-the-background).

### The Linux archive

`scripts/package-linux.sh` builds
`dist/hermod-VERSION-linux-ARCH.tar.gz`, and a `.sha256` file to check
it against; ARCH is `x86_64` or `aarch64`. It holds `hermod`,
`hermod-cli`, `hermod-tui`, a menu entry (`hermod.desktop`), the systemd
user units (`systemd/`), the protocol's privacy and encryption documents
(`docs/`) and a short README. Each release on GitHub has one for both,
built by CI with a build attestation you can check:
`gh attestation verify FILE --repo CatsAreCool710/hermod-client`.

1. Unpack it.
2. Run the programs from the unpacked folder, or copy them to a folder on
   your `PATH`, such as `~/.local/bin`.
3. For a menu entry, copy `hermod.desktop` to
   `~/.local/share/applications`. The entry runs `hermod`, so it must be
   on your `PATH`.
4. To start the app when you log in, put it where it will stay, then turn
   on **File** > **Settings** > **Window** > **Start Hermod when I log
   in**. See [settings](settings.md).

The desktop app needs GTK 3, ALSA (or the ALSA support of PipeWire),
Speech Dispatcher, OpenSSL, libjpeg, libtiff and Ayatana AppIndicator,
for its icon in the notification area. On Arch:

```sh
sudo pacman -S --needed gtk3 alsa-lib speech-dispatcher openssl \
    libjpeg-turbo libtiff libayatana-appindicator
```

On Debian and Ubuntu:

```sh
sudo apt install libgtk-3-0 libasound2 libspeechd2 libssl3 \
    libjpeg-turbo8 libtiff6 libayatana-appindicator3-1
```

On Debian, install `libjpeg62-turbo` in place of `libjpeg-turbo8`.

Each time the desktop app starts, it makes `hermod://` links open it,
with a file in `~/.local/share/applications`.

### Where things are saved on Linux

| What | Where |
|------|-------|
| Settings, encryption keys and history (`keys`), sound packs and logs (`logs`) | `~/.local/share/hermod`, or `$XDG_DATA_HOME/hermod` |
| The saved login | The Secret Service keyring, or, where there is none, a file only you can read in `~/.local/share/hermod/tokens/` |
| The key that encrypts the key and history files | The Secret Service keyring, or, where there is none, a file only you can read beside them |
| The terminal clients' last address and settings | `~/.local/share/hermod/cli.json` |
| The control socket | `$XDG_RUNTIME_DIR/hermod/control.sock` |

### Sound on Linux

The terminal clients and the desktop app play and record sound through
OpenAL Soft when it is installed (`openal` on Arch, `libopenal1` on Debian
and Ubuntu). It reaches PipeWire, PulseAudio, ALSA or OSS, in a text
console as well as on a desktop. Without it, they use ALSA directly.

- `--audio-driver pipewire` (or `pulse`, `alsa`, `oss`) on the terminal
  clients, or the `HERMOD_AUDIO_DRIVER` environment variable, chooses
  the sound system OpenAL Soft uses. Without it, the first that works is
  used.
- The `HERMOD_AUDIO=alsa` environment variable skips OpenAL Soft and
  uses ALSA directly.

## Building from source

The protocol is a git submodule, so clone with it:

```sh
git clone --recursive https://git.example.org/hermod-client.git
```

Use the repository's own address in place of `git.example.org`. In a
clone made without `--recursive`, run `git submodule update --init`.

You need Rust 1.95 or newer.

The apps keep each account's keys and history in database files encrypted
with SQLCipher. On Windows, building SQLCipher compiles OpenSSL from
source. On Linux, it uses the system's OpenSSL.

### On Windows

You need:

- Rust: `winget install Rustlang.Rustup`
- Visual Studio 2022 or newer, or its Build Tools, with **Desktop
  development with C++**, which brings CMake and Ninja
- LLVM, for libclang: `winget install LLVM.LLVM`
- Strawberry Perl and NASM, for OpenSSL:
  `winget install StrawberryPerl.StrawberryPerl` and
  `winget install NASM.NASM`

The Perl that comes with Git Bash cannot build OpenSSL. Point the build at
Strawberry Perl with `OPENSSL_SRC_PERL`, and put the folder NASM was
installed to on `PATH`, for example:

```powershell
$env:OPENSSL_SRC_PERL = 'C:/Strawberry/perl/bin/perl.exe'
$env:PATH = "C:\path\to\NASM;$env:PATH"
```

Then build:

```powershell
scripts\build-windows.ps1
```

The script finds the Visual Studio tools, CMake, Ninja and libclang. For
each one that is missing, it names it with the `winget` command that
installs it. It fetches the protocol submodule if it is missing, then
builds `target\release\hermod.exe`.

- `-Debug` builds faster, and the app runs slower.
- `-Run` starts the app once it is built.

The first build compiles wxWidgets and takes a while. Keep
`nvdaControllerClient64.dll` and `SAAPI64.dll` beside the program for
screen reader speech. The build puts them there.

To run `cargo` yourself, set up a PowerShell session the same way first:

```powershell
. scripts\windows-env.ps1
```

The terminal clients run on Linux only.

### Faster rebuilds

Every new build folder (a worktree, a fresh clone) compiles everything
again, including OpenSSL and wxWidgets where they are built from source.
These save most of that on any system. They go in Cargo's own config,
`~/.cargo/config.toml` (`%USERPROFILE%\.cargo\config.toml` on Windows),
not in this repository:

- **A compiler cache.** Install sccache (`cargo install sccache`) and set
  `rustc-wrapper = "sccache"` under `[build]`. Two systems that share
  `localhost`, such as Windows and WSL, each need their own port: set
  `SCCACHE_SERVER_PORT` in one of them, or they meet on the default port
  4226 and refuse each other.
- **A faster linker:** mold on Linux (`linker = "clang"` with
  `rustflags = ["-C", "link-arg=-fuse-ld=mold"]` under
  `[target.x86_64-unknown-linux-gnu]`), and `linker = "rust-lld.exe"`
  under `[target.x86_64-pc-windows-msvc]` on Windows.
- **One OpenSSL.** On Linux, SQLCipher uses the system's OpenSSL already.
  Windows and Android builds compile their own: build once, copy
  `target/<profile>/build/openssl-sys/<hash>/out/openssl-build/install` to
  a folder of its own, and point later builds for that target at it under
  `[env]`, with the target's name in capitals and underscores, for example
  `X86_64_PC_WINDOWS_MSVC_OPENSSL_NO_VENDOR = "1"`,
  `X86_64_PC_WINDOWS_MSVC_OPENSSL_STATIC = "1"` and
  `X86_64_PC_WINDOWS_MSVC_OPENSSL_DIR` set to that folder
  (`AARCH64_LINUX_ANDROID_...` for Android). Perl and NASM are then needed
  only for that first build. Build it again when the `openssl-src` version
  in `Cargo.lock` changes.
- **One copy of wxWidgets' source:** `WXWIDGETS_DIR` under `[env]`,
  instead of a download in each build folder.
- **A disk that is quick for many small files.** Keep the repositories and
  the caches on a disk that antivirus software does not scan on every
  write, such as a Windows Dev Drive.

### Making the Windows downloads

With NSIS 3 installed (`winget install NSIS.NSIS`):

```powershell
scripts\package-windows.ps1
```

It builds the release app, then writes the installer and the portable zip
to `dist\`. `-SkipBuild` packs the release build that is already there
instead of building it again.

### On Linux

`scripts/install-deps.sh` installs what the build needs with pacman, apt,
dnf or zypper: GTK 3, ALSA, OpenAL Soft, Speech Dispatcher, OpenSSL,
OpenGL, libjpeg, libtiff, Ayatana AppIndicator, clang, cmake, ninja and
pkg-config, and Rust if there is none. Only the Arch package names are
tested. Then:

```sh
cargo build --release -p hermod-gui
```

The program is `target/release/hermod`. For the terminal clients:

```sh
cargo build --release -p hermod-cli -p hermod-tui
```

This makes `target/release/hermod-cli` and `target/release/hermod-tui`.
Of the dependencies above, the terminal clients need only ALSA and
OpenSSL, and OpenAL Soft if you want it. They need no desktop.

## Running the tests

On Linux:

```sh
scripts/test.sh
```

On Windows:

```powershell
scripts\test.ps1
```

The engine tests run the client engine against a real server program from
the hermod-server repository, with a fake microphone and speaker. The
scripts build that program from a clone of hermod-server beside this
repository. To use a server program you already have, set
`HERMOD_SERVER` to it.
