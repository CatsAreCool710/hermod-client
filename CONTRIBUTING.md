# Working on Hermod client

## Android bindings

The phone library and its generator share UniFFI in the workspace manifest.
Keep `hermod-bindgen` independent of the engine. Gradle reads the compiled
Android library with this host tool. To check its dependencies, run
`cargo tree --locked -p hermod-bindgen --features bindgen`. It should
include UniFFI and no Hermod engine, database or audio libraries.

## Setting up

Clone, then run the setup script once (on Windows, in Git Bash):

```
git clone --recursive <url>
scripts/setup-dev.sh
```

It turns on the git hooks in `.githooks`, fetches the protocol submodule and switches to `dev`.

For the lint checks, install [gitleaks](https://github.com/gitleaks/gitleaks),
[shellcheck](https://www.shellcheck.net) and
[actionlint](https://github.com/rhysd/actionlint) if you can; the hooks and
`scripts/check.sh` use them when they are there.

## Trying the apps

Start the local test server from hermod-server (`scripts/dev.sh setup`
and `scripts/dev.sh run` there). Then run the apps as test people, each a
portable copy in `dev/NAME/` (ignored by git) with its own keys and
history:

```
scripts/dev.sh gui kim     # the desktop app as Kim
scripts/dev.sh gui sam     # a second window, as Sam
scripts/dev.sh tui ana     # the terminal UI as Ana (Linux)
scripts/dev.sh cli ana     # the terminal client as Ana (Linux)
scripts/dev.sh reset kim --yes
```

Log in as `kim@hermod.test` with the password from
`../hermod-server/scripts/dev.sh accounts`. Each run rebuilds the
program and copies it in, keeping the data folder.

## License

Contributions are under the license of what they change: the Creative
Commons Attribution 4.0 International license in `docs/`, and the GNU
General Public License, version 3 or later, everywhere else. See the README.

## Branches

- `dev` is where work happens. Branch from it, and open pull requests into
  it.
- `main` only ever holds releases: `dev` is merged into it by pull request
  when it is time for one.
- On GitHub, protect both: pull requests only, CI must pass, no force
  pushes.

## Commits

Commit messages are [Conventional Commits](https://www.conventionalcommits.org):
`TYPE(SCOPE): what changed`, such as `feat(rooms): let channel admins take
the floor` or `fix: keep the push-to-talk key working after reconnecting`. Types:
`feat` `fix` `perf` `refactor` `docs` `test` `build` `ci` `chore` `style`
`revert`. A `!` after the type marks a breaking change. Dev builds' notes
list these, so the commit-msg hook and CI check them.

## Checks

Nothing broken or private should get pushed, so the same checks run in
three places:

- **Before each commit** (`.githooks/pre-commit`): nothing that looks like
  local data or a secret is staged (`dev/`, databases, keys, `.env`
  files), gitleaks finds no secret in the staged changes (when gitleaks is
  installed), and the code is formatted (`cargo fmt --all` fixes it).
- **Before each push:** `scripts/check.sh` (on Windows it runs `scripts\check.ps1`): formatting, clippy with
  warnings as errors, every test, and `scripts/lint-repo.sh`: gitleaks
  over the whole history, shellcheck on the scripts and hooks, and
  actionlint on the workflows. A lint tool that is not installed is
  skipped with a note; CI always runs it.
- **CI** (GitHub Actions, `.github/workflows/ci.yml`): the same check on
  Linux and Windows, a build with the oldest supported Rust, `cargo deny`
  (security advisories, licenses, where crates come from), the secrets,
  scripts and workflows check, and the commit messages of each pull
  request.

`git push --no-verify` skips the hook, for emergencies only: CI still runs.

In engine tests, wait for the event on the device being checked. Posting a
message locally gives it sequence zero. A positive sequence on the same
item acknowledges storage. `leave_voice` waits for both the stop and the
numbered turn. Use `close` before reopening a store so the engine has
finished saving and released the file.

A sender's local confirmation does not tell you when another device has
processed an invitation. For a silent drop, wait for the receiving device's
`InboxAck` before changing its preferences. To test two possible orders of
delivery, use `RogueHub::hold_next` and `tell` to delay the real reply
until the other event has happened. For example, hold the first voice
download until the listener takes the floor.

## Measuring first sound

Use a release build of the server in `HERMOD_SERVER`. Run the test
alone on an otherwise quiet machine.

```sh
cargo test --locked --release -p hermod-core --test delay left_to_the_app -- --nocapture
```

The two test devices use a single monotonic clock. Each turn shows
the time from the press to the grant and the synthetic microphone,
the first packet's journey to the listener, and the time from the
first decoded samples to the callback that took them. The queue and
its target are in milliseconds of sound at that callback. The first
audible burst can come later because a decoded frame can start with
silence. A dash means that no matching observation was available.

Compare like routes and packet lengths. Check lost bursts and times
playback ran dry alongside first sound. A mid-turn underrun precedes
another frame. A queue that drained after the final frame and before
the end signal needs no extra buffering on the next turn.
The test uses the real encoder, relay, decoder and playback queue.
It never opens a microphone. Physical device and driver delays are
excluded.

## Versions

The owner declares the protocol freeze. Until then keep protocol
version 1 and update all implementations together without compatibility
shims. After the freeze, raise `PROTOCOL_VERSION` for every incompatible
wire change. Record the protocol revision with each release.

Versions follow [Semantic Versioning](https://semver.org). The repository
has one version, in `[workspace.package]` in `Cargo.toml`, which every crate
inherits; release tags are `vX.Y.Z`. Before 1.0, a breaking change or a new
feature raises the minor version and a fix the patch version.
`rust-version` there is the oldest Rust it builds with; CI checks it.

A build names itself from git, with `hermod-build` from the protocol
repository. A dev build is `X.Y.Z-dev.N`: N, the build number, is the
number of commits, and X.Y.Z is the version in `Cargo.toml`, or the next
patch version once that one is released. Only `HERMOD_RELEASE=1` makes a
release build, named `X.Y.Z`. Every build also records its commit, that
commit's date, whether files had changes on top, and the protocol commit:
`hermod --version` and **Help > About Hermod** show them, and crash
reports, the log and diagnostic reports include them.

`protocol/` is the hermod-protocol repository, pinned to one commit.
Change the protocol there first, then move the pin here
(`git -C protocol pull`, commit `protocol` as `build(protocol): ...`).
Pushing refuses a pin to a protocol commit that is not pushed yet.

For the order of proof lookups, follow the
[private restart state machine](protocol/docs/encryption.md#private-restart-state-machine).
Its reviewer table covers the approvals checked by the host and returning devices.

## Changelog and releases

Two channels, from two branches: `main` holds only
released versions; everything else happens on `dev`.

| Channel | Branch | How it is published |
| --- | --- | --- |
| Dev | `dev` | Every push to `dev` that passes CI publishes a pre-release, `vX.Y.Z-dev.N` (the `dev-build` job in `ci.yml`) |
| Stable | `main` | A push to `main` with a version not released yet publishes a release, `vX.Y.Z` (the `release` job in `ci.yml`) |

Both channels publish the Windows installer and portable zip, the Linux
archives for x86_64 and aarch64, and the Apple silicon macOS disk image.
Each build includes `SHA256SUMS`. The application downloads have build
attestations. The newest three dev builds keep their own tags.

CI resolves the server's `dev` commit once per run. Linux, Windows and
macOS test the same revision. Download `hermod-tested-revisions` from the
run or `TESTED-REVISIONS.txt` from the release for the exact client,
server and protocol commits. To reproduce the tests, check out those
client and server commits in sibling repositories and initialize their
submodules recursively.

The Arch packages are in
[hermod-pkgbuilds](https://github.com/CatsAreCool710/hermod-pkgbuilds),
where a scheduled workflow follows these releases: it checks the
attestations, pins the checksums and test-installs each package. Keep
the Linux download's layout (the three programs, `hermod.desktop`,
`systemd/`, `docs/` and `README.md`) or change the `-bin` packages there
with it.

### The changelog

`CHANGELOG.md` on `dev` keeps the next version's notes under
`## [X.Y.Z] Unreleased`, grouped as Added, Changed, Removed, Fixed and
Security, in the style of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/):
one line for each change someone using Hermod would notice, in the
words the apps use, with defaults stated ("off by default"). The user
guide in `docs/` holds the details. Add the line in the same commit as
the change; a change nobody would notice, such as a refactor, needs none. Put what stops working with older apps,
servers or protocol users under Breaking changes, and what someone
has to do on moving to the version (a setting to change, an order to
update in, a step before or after) under Upgrading. Both come first in
the section, and only when the version has any.

A dev build's notes list each commit since the dev build before, then
the Unreleased section under "Changes since" the latest release, then a
link to every commit since that release.

### A stable release

1. On `dev` (by the usual pull request), run
   `python scripts/release.py X.Y.Z` (`--date YYYY-MM-DD` for another day
   than today). In one commit, it sets the version in `[workspace.package]`
   in `Cargo.toml`, which every crate inherits, and in `Cargo.lock`, and
   turns `## [X.Y.Z] Unreleased` into `## [X.Y.Z] <date>`. It refuses
   uncommitted changes, a version already tagged here or on `origin`, a
   version older than the current one, and an empty Unreleased section. It
   sets the version with `cargo set-version` when cargo-edit is installed,
   or else with tomlkit (`pip install tomlkit`).
2. Merge `dev` into `main` by pull request.
3. CI on `main` sees a version with no tag and a dated changelog section,
   runs every check, builds the downloads with `HERMOD_RELEASE=1`, and
   publishes tag `vX.Y.Z` with them and that section as its notes. A push
   to `main` whose version has no tag and no dated section fails, so
   nothing half-ready is published.
4. Check the five application downloads and `TESTED-REVISIONS.txt`.
   For the Apple silicon disk image, verify the checksum against
   `SHA256SUMS`, the disk image and its build attestation on macOS.
   Set `VERSION` and `GITHUB_REPOSITORY` for the release and run these
   checks in the directory containing all release files.

   ```sh
   image="hermod-$VERSION-macos.dmg"
   shasum -a 256 -c SHA256SUMS
   hdiutil verify "$image"
   gh attestation verify "$image" --repo "$GITHUB_REPOSITORY"
   ```

   CI also runs `codesign --verify --strict` on the app before creating
   the disk image. The app has an ad hoc signature and is not notarized.
5. Bring `dev` up to `main` (`git switch dev && git merge main`), then
   start the next version's notes: `python scripts/release.py --next`
   adds `## [X.Y.Z+1] Unreleased` in a commit of its own. Push `dev`.

Once `vX.Y.Z` is tagged, dev builds are named for the next patch,
`X.Y.Z+1-dev.N`, so they never look older than the release.

## Dependencies

Use well-known, maintained crates rather than writing our own, above all
for cryptography. `cargo deny check` vets new ones; Dependabot proposes
updates as pull requests into `dev` each week.

## Using AI tools

Hermod itself is written with a lot of help from AI coding tools; see the
[README](README.md#how-hermod-is-made). Contributions made with them are
welcome too, on the same terms as any other:

- Say in the pull request that you used one, and which.
- You are responsible for the change: read all of it, build it, test it, and
  be ready to explain it.
- Changes to encryption, login or what the server can see need a clear
  explanation of why they are safe, whoever or whatever wrote them.
- Coding agents: see [AGENTS.md](AGENTS.md) for the layout, commands and
  rules they most often need.

## Words in the apps and the docs

- A string that an app or the server shows or speaks names a place in the
  apps with commas between its steps: "Choose File, Settings, Voice." A
  screen reader reads " > " aloud as "greater than".
- The docs name the same place with " > ", in bold, exactly as the apps
  show it: **File > Settings > Voice**.

## Privacy and accessibility

Two rules hold for every change:

- The server must not be able to hear or read what is said, or anyone's
  lists or keys: those stay end-to-end encrypted. It must not log
  conversations. Staff can't read or hear your conversations. If someone
  reports a message, staff see what that person chose to send them.
- The apps must work fully with a screen reader: native controls with
  labels, and announcements spoken through it.
- The apps must also be clear to sighted people: a tidy layout, visible
  focus, and visible text for anything spoken or played as a sound.
