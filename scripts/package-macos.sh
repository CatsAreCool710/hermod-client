#!/bin/sh
# Builds the desktop app for macOS on Apple silicon and packs it:
#
#   dist/hermod-VERSION-macos.dmg   (and a .sha256)
#
# The disk image holds Hermod.app and a link to Applications. cargo-bundle
# makes the app bundle and its icon from crates/hermod-gui/Cargo.toml's
# [package.metadata.bundle]; this script sets the bundle's version, signs
# it ad hoc and makes the disk image with hdiutil.
#
# The app is not notarized: there is no Apple Developer membership behind
# it. The ad hoc signature (codesign --sign -) is what Apple silicon needs
# to run it at all, and macOS asks the person to allow it once, in
# System Settings > Privacy & Security (docs/install.md).
#
# Needs Xcode's command line tools, and cargo-bundle
# (cargo install cargo-bundle --locked).
set -eu
cd "$(dirname "$0")/.."

if [ "$(uname -s)" != Darwin ]; then
    echo "The macOS app is built on macOS." >&2
    exit 1
fi
if [ "$(uname -m)" != arm64 ]; then
    echo "Hermod for macOS is built for Apple silicon only." >&2
    exit 1
fi
[ -f protocol/Cargo.toml ] || git submodule update --init
target=${CARGO_TARGET_DIR:-target}

cargo build --locked --release -p hermod-gui
# The version the build was named, such as 0.1.1-dev.57 (hermod-build).
version=$("$target/release/hermod" -V | cut -d' ' -f2)
name=hermod-$version-macos

# cargo-bundle reads the icon and Info.plist paths from the crate's folder.
# The program is built already, so it only bundles.
(cd crates/hermod-gui && cargo bundle --release --format osx)
app=$target/release/bundle/osx/Hermod.app
[ -d "$app" ] || {
    echo "cargo-bundle made no $app" >&2
    exit 1
}

# macOS takes up to three numbers as a bundle version: 0.1.1 for
# 0.1.1-dev.57, whose full name is in the download's name and in Help >
# About Hermod.
plist=$app/Contents/Info.plist
short=${version%%-*}
plutil -replace CFBundleShortVersionString -string "$short" "$plist"
plutil -replace CFBundleVersion -string "$short" "$plist"
plutil -lint "$plist"

# Ad hoc: signed by no one, but whole, which Apple silicon requires.
codesign --force --deep --sign - "$app"
codesign --verify --strict --verbose=2 "$app"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
mkdir -p dist
rm -f "dist/$name.dmg"
hdiutil create -volname Hermod -srcfolder "$stage" -fs HFS+ -format UDZO -ov "dist/$name.dmg"
hdiutil verify "dist/$name.dmg"
(cd dist && shasum -a 256 "$name.dmg" >"$name.dmg.sha256")
echo "Made dist/$name.dmg"
