#!/bin/sh
# Runs the tests that change files as root, in a container of their own. Needs podman.
set -eu
cd "$(dirname "$0")/.."

image=localhost/fubako-root-test
# shellcheck source=/dev/null
release=$(. /etc/os-release && echo "$VERSION_ID")
podman build -q -t "$image" - <<EOF
FROM registry.fedoraproject.org/fedora:$release
RUN dnf -y install --setopt=install_weak_deps=False gvfs polkit dbus-daemon shared-mime-info \
    && dnf clean all && useradd tester
RUN echo 'polkit.addRule(function() { return "yes"; });' > /etc/polkit-1/rules.d/00-all.rules
EOF

tests=$(cargo test -p fubako-core --lib --no-run --message-format=json 2>/dev/null \
    | sed -n 's/.*"executable":"\([^"]*fubako_core[^"]*\)".*/\1/p')
exec podman run --rm --network none --cap-add DAC_READ_SEARCH \
    --security-opt label=disable \
    -v "$tests:/tests:ro" "$image" sh -euc '
        mkdir -p /run/dbus /srv/t/other
        echo old > /srv/t/theirs
        echo x > /srv/t/other/x
        chmod 640 /srv/t/theirs
        chown -R 33:33 /srv/t/theirs /srv/t/other
        dbus-daemon --system --fork
        /usr/lib/polkit-1/polkitd --no-debug &
        sleep 1
        install -d -m 700 -o tester -g tester /run/user/1000
        exec timeout 60 su tester -c "XDG_RUNTIME_DIR=/run/user/1000 \
            dbus-run-session /tests --ignored root_keeps --nocapture"
    '
