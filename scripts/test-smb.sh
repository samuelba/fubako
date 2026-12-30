#!/bin/sh
# Runs the tests of network shares against a Samba server in a container, which only this computer
# can reach, and in a D-Bus session of their own. Needs podman, gvfs-smb and dbus-run-session.
#
#   scripts/test-smb.sh [COMMAND [ARG…]]
#
# With a command, runs that instead, with the server's address in FUBAKO_SMB. Its share "private"
# is for the user "tester" with the password "secret", and "open" is for guests.
set -eu
cd "$(dirname "$0")/.."

image=localhost/fubako-smb-test
# shellcheck source=/dev/null
release=$(. /etc/os-release && echo "$VERSION_ID")
podman build -q -t "$image" - >/dev/null <<EOT
FROM registry.fedoraproject.org/fedora:$release
RUN dnf -y install --setopt=install_weak_deps=False samba && dnf clean all \
    && useradd -M tester && printf 'secret\nsecret\n' | smbpasswd -a -s tester
RUN mkdir -p /srv/private /srv/open && echo hello > /srv/private/hello.txt \
    && echo open > /srv/open/open.txt && chown -R tester /srv/private && chmod 777 /srv/open
RUN printf '%s\n' '[global]' 'server role = standalone server' 'map to guest = Bad User' \
    'disable netbios = yes' 'load printers = no' \
    '[private]' 'path = /srv/private' 'valid users = tester' 'read only = no' \
    '[open]' 'path = /srv/open' 'guest ok = yes' 'read only = no' > /etc/samba/smb.conf
CMD ["smbd", "--foreground", "--no-process-group", "--debug-stdout"]
EOT

[ $# -gt 0 ] || cargo test -q -p fubako-core --test smb --no-run

server=$(podman run -d --rm -p 127.0.0.1::445 "$image")
runtime=$(mktemp -d)
trap 'podman kill "$server" >/dev/null; rm -rf --one-file-system "$runtime"' EXIT
FUBAKO_SMB=smb://$(podman port "$server" 445)
export FUBAKO_SMB
sleep 2

if [ $# -gt 0 ]; then
    "$@"
else
    env -u DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR="$runtime" timeout 90 \
        dbus-run-session -- cargo test -q -p fubako-core --test smb -- --ignored
fi
