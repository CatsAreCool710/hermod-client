#!/bin/sh
# Runs the client tests. The engine tests need the server program, so this
# builds it in the hermod-server repository next to this one first.
# Or set HERMOD_SERVER to a server program you already have.
set -eu
cd "$(dirname "$0")/.."
if [ -z "${HERMOD_SERVER:-}" ]; then
    server=../hermod-server
    if [ ! -f "$server/Cargo.toml" ]; then
        echo "Clone hermod-server next to this repository, or set HERMOD_SERVER." >&2
        exit 1
    fi
    (cd "$server" && cargo build --locked --profile test-server -p hermod-server-bin)
    target=${CARGO_TARGET_DIR:-$server/target}
    HERMOD_SERVER="$(cd "$target/test-server" && pwd)/hermod-server"
    export HERMOD_SERVER
fi
cargo test --locked --workspace "$@"
