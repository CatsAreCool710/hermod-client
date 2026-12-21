#!/bin/sh
# Use the Git objects checked out by CI, even when a branch has advanced.
set -eu
client=$(git rev-parse --verify 'HEAD^{commit}')
server=$(git -C "$1" rev-parse --verify 'HEAD^{commit}')
protocol=$(git rev-parse --verify HEAD:protocol)
printf 'client %s\nserver %s\nprotocol %s\n' "$client" "$server" "$protocol"
