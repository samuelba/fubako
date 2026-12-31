#!/bin/sh
# Runs the test of pinned files with a D-Bus session and a GVfs of its own, so that nothing is
# kept about the files of the user. Needs gvfs and dbus-run-session.
set -eu
cd "$(dirname "$0")/.."

cargo test -q -p fubako-core --test pins --no-run
own=$(mktemp -d)
trap 'rm -rf --one-file-system "$own"' EXIT
mkdir -m 700 "$own/runtime"
env -u DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR="$own/runtime" XDG_DATA_HOME="$own/data" \
    GVFS_DISABLE_FUSE=1 timeout 60 \
    dbus-run-session -- cargo test -q -p fubako-core --test pins -- --ignored
