#!/bin/sh
# Runs the client tests. The engine tests need the server program, so this
# builds it in the hermod-server repository next to this one first.
# Or set HEIMDALL_SERVER to a server program you already have.
set -eu
cd "$(dirname "$0")/.."
if [ -z "${HEIMDALL_SERVER:-}" ]; then
    server=../hermod-server
    if [ ! -f "$server/Cargo.toml" ]; then
        echo "Clone hermod-server next to this repository, or set HEIMDALL_SERVER." >&2
        exit 1
    fi
    (cd "$server" && cargo build --locked -p hermod-server-bin)
    target=${CARGO_TARGET_DIR:-$server/target}
    HEIMDALL_SERVER="$(cd "$target/debug" && pwd)/hermod-server"
    export HEIMDALL_SERVER
fi
cargo test --locked --workspace "$@"
