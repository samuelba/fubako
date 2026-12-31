#!/bin/sh
# Runs the tests of pinned files and favorites with a D-Bus session, a GVfs and settings of their
# own, so that those of the user stay as they are. Needs gvfs and dbus-run-session.
set -eu
cd "$(dirname "$0")/.."

cargo test -q -p fubako-core --test pins --test favorites --no-run
own=$(mktemp -d)
trap 'rm -rf --one-file-system "$own"' EXIT

run() {
    mkdir "$own/$1"
    mkdir -m 700 "$own/$1/runtime"
    env -u DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR="$own/$1/runtime" \
        XDG_DATA_HOME="$own/$1/data" XDG_CONFIG_HOME="$own/$1/config" GVFS_DISABLE_FUSE=1 \
        GSETTINGS_BACKEND="$1" timeout 20 dbus-run-session -- \
        cargo test -q -p fubako-core --test pins --test favorites -- --ignored
}

# With settings that last, which programs share if XApp is installed, and without.
run dconf
run memory
