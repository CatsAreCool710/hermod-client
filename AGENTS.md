# Notes for AI coding agents: Hermod client

Read [README.md](README.md) and [CONTRIBUTING.md](CONTRIBUTING.md) first.
This file adds what an agent needs most often. Hermod is a privacy-first,
end-to-end encrypted push-to-talk system, and very experimental.

## Layout

- `crates/hermod-core`: the engine every app shares: connection, MLS
  and SFrame, audio, history (SQLCipher), the control socket, links.
- `crates/hermod-gui`: the desktop app (`hermod`, wxDragon), for
  Windows, macOS (Apple silicon, built and tested only in CI) and Linux.
  macOS code stays behind `cfg(target_os = "macos")`.
- `crates/hermod-cli` and `crates/hermod-tui`: the terminal client
  and the terminal UI, Linux only.
- `crates/hermod-mobile`: the engine for hermod-android through
  UniFFI. Commands and events cross as the control socket's
  JSON; voice as Opus frames through Kotlin's Mic and Speaker. Built with
  cargo-ndk; on Windows its OpenSSL needs MSYS2's perl and make.
- `protocol/`: the hermod-protocol repository as a submodule, pinned to
  one commit. Change the protocol there first, then move the pin here.
- `docs/`: user docs, including `desktop-app.md` (every menu and key).

## Commands

| What | Command |
|------|---------|
| Set up a clone | `scripts/setup-dev.sh` (Linux packages: `scripts/install-deps.sh`) |
| Everything CI checks | `scripts/check.sh` (on Windows it runs `check.ps1`) |
| Tests only | `scripts/test.sh`; the engine tests build hermod-server next to this repository |
| The apps as test people | `scripts/dev.sh gui NAME`, `tui NAME`, `cli NAME` |

Each test person is a portable copy in `dev/NAME/` (ignored by git) with
its own keys. Log in as `NAME@hermod.test` against the test server from
hermod-server's `scripts/dev.sh`.

Windows builds need Strawberry Perl and NASM for SQLCipher's OpenSSL (see
the README), or a prebuilt OpenSSL; `docs/install.md`, "Faster rebuilds",
says how to make rebuilds faster on any system. Agents build and test; do not start the desktop app unless the
maintainer asks.

Terminal commands go in subject groups (`channel`, `contact`, `history`,
`account`, `server`, `sounds`, `settings`), not at the top level. Login
links, invitation links and recovery words are never taken on the command
line or kept in shell history.

## Rules that hold for every change

- **Privacy.** The server must never be able to hear or read what people
  say, or see their lists or keys. It knows who talks to whom and when;
  content stays end-to-end encrypted (MLS for groups, SFrame for audio).
  Staff can't read or hear your conversations. If someone reports a message,
  staff see what that person chose to send them. Never log conversation
  content, keys, passwords, tokens or login links.
- **Deniability.** Voice is deniable; text and notes are signed. Add
  nothing that proves who said what to a third party, and never put
  signatures in abuse reports.
- **Accessibility, both ways.** Everything works with a screen reader
  (native controls with labels, announcements spoken) and looks right to
  sighted people (clear layout, visible focus, visible text for anything
  spoken or played as a sound, contrast at WCAG 2.2 AA or better).
- **Libraries, not hand-rolled code.** Use well-known, maintained crates,
  above all for cryptography, formats and protocols. Write code by hand
  only where no library fits, and say why in the commit. sqlx stays on
  0.8.
- Keep protocol version 1 until the owner declares the freeze. Change
  all implementations together without compatibility shims. After the
  freeze, bump the version for every incompatible change.
- **Names in examples and tests.** Only `example.org`, `example.net`,
  `*.example`, `hermod.test` and other reserved names, and test people
  such as Kim, Sam and Ana. Never real domains, real people, personal
  details or local paths. Do not name other push-to-talk, voice or chat
  products, and do not compare Hermod with them.
- **Never commit local data.** `dev/`, databases, `.env` files, keys and
  passwords stay out; the pre-commit hook refuses them.

## Tests and failures

- A failing test is a finding. Trace it to its real cause in the code or
  the test, and fix that. Do not rerun until it passes, loosen what it
  checks, or call it flaky without saying why it fails.
- Tests wait for the event they expect, with a deadline; they never sleep
  a fixed time and hope. Allow for a busy machine: timing that holds on an
  idle one may not hold while other builds run.
- Run one heavy build or full check at a time on a machine. Two at once
  make each other's timing tests fail.

## How to work here

- Conventional Commits (`feat(rooms): ...`, `fix: ...`, `!` for breaking).
  The hooks check formatting, secrets and commit messages before each
  commit and run the full check before each push. Never bypass them
  (`--no-verify` is not allowed); fix what they report.
- Commit locally on `dev`. Do not push, tag or open pull requests unless
  the maintainer asks.
- Run `scripts/check.sh` before saying something is done. It is what CI
  runs: formatting, clippy with warnings as errors, every test, and
  `scripts/lint-repo.sh` (gitleaks, shellcheck, actionlint).
- Say plainly what you ran and what you did not.
- Docs are for people who already use their tools: do not explain how to
  use a screen reader, a terminal or git. Describe what is on screen as
  well as the keys and what is spoken.
- AI-assisted work follows CONTRIBUTING.md, "Using AI tools".
