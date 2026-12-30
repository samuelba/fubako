#!/usr/bin/env bash
# Runs a command inside a throwaway headless GNOME Shell, with input to script it. Its D-Bus
# session, settings, home and runtime folder all live under target/gnome, so the real session is
# never touched.
#
#   scripts/gnome-session.sh COMMAND [ARG…]
#
# The command finds these helpers on its PATH:
#   gnome-js CODE        evaluates JavaScript in the shell
#   gnome-shot FILE      writes a screenshot
#   gnome-input STEP…    move:X,Y  press  release  rpress  rrelease  key:NAME  keydown:NAME
#                        keyup:NAME  type:TEXT  wait:MS
#
# Needs gnome-shell.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dev="${GNOME_SESSION_DIR:-$root/target/gnome}"
devtools="devtools@fubako.local"

if [[ "${1:-}" != "--session" ]]; then
    if [[ -e "$dev" ]]; then
        [[ -f "$dev/.fubako-gnome-session" ]] || { echo "$dev is not a session folder" >&2; exit 1; }
        rm -rf -- "$dev"
    fi
    mkdir -p "$dev"/{bin,config,state,cache,home} "$dev/data/gnome-shell/extensions/$devtools"
    touch "$dev/.fubako-gnome-session"
    install -d -m 0700 "$dev/runtime"
    cat >"$dev/data/gnome-shell/extensions/$devtools/metadata.json" <<JSON
{"uuid": "$devtools", "name": "Fubako devtools", "description": "Test-only: unsafe mode.", "shell-version": ["46", "47", "48", "49", "50", "51", "52"]}
JSON
    cat >"$dev/data/gnome-shell/extensions/$devtools/extension.js" <<'JS'
import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
export default class DevtoolsExtension extends Extension {
    enable() {
        global.context.unsafe_mode = true;
        Main.sessionMode.hasOverview = false;
        Main.messageTray.bannerBlocked = true;
        const seat = global.stage.get_context
            ? global.stage.get_context().get_backend().get_default_seat()
            : Clutter.get_default_backend().get_default_seat();
        const pointer = seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
        const keyboard = seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        const now = () => GLib.get_monotonic_time();
        global.fubako = {
            move: (x, y) => pointer.notify_absolute_motion(now(), x, y),
            button: (name, down) => pointer.notify_button(now(), Clutter[`BUTTON_${name}`],
                down ? Clutter.ButtonState.PRESSED : Clutter.ButtonState.RELEASED),
            key: (name, down) => keyboard.notify_keyval(now(), Clutter[`KEY_${name}`],
                down ? Clutter.KeyState.PRESSED : Clutter.KeyState.RELEASED),
            char: text => { const value = Clutter.unicode_to_keysym(text.codePointAt(0));
                keyboard.notify_keyval(now(), value, Clutter.KeyState.PRESSED);
                keyboard.notify_keyval(now(), value, Clutter.KeyState.RELEASED); },
        };
    }
    disable() { global.context.unsafe_mode = false; delete global.fubako; }
}
JS
    cat >"$dev/bin/gnome-js" <<'SH'
#!/usr/bin/env bash
exec gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
    --method org.gnome.Shell.Eval "$1"
SH
    cat >"$dev/bin/gnome-shot" <<'SH'
#!/usr/bin/env bash
exec gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell/Screenshot \
    --method org.gnome.Shell.Screenshot.Screenshot true false "$(realpath -m "$1")" >/dev/null
SH
    cat >"$dev/bin/gnome-input" <<'SH'
#!/usr/bin/env bash
# Each step is given a moment, so the app sees it as separate input.
set -euo pipefail
js() {
    [[ "$(gnome-js "$1; 0")" == "(true"* ]] || { echo "input failed: $1" >&2; exit 1; }
    sleep 0.03
}
for step in "$@"; do
    value="${step#*:}"
    case "$step" in
        move:*) js "global.fubako.move(${value/,/, })" ;;
        press) js "global.fubako.button('PRIMARY', true)" ;;
        release) js "global.fubako.button('PRIMARY', false)" ;;
        rpress) js "global.fubako.button('SECONDARY', true)" ;;
        rrelease) js "global.fubako.button('SECONDARY', false)" ;;
        key:*) js "global.fubako.key('$value', true)"; js "global.fubako.key('$value', false)" ;;
        keydown:*) js "global.fubako.key('$value', true)" ;;
        keyup:*) js "global.fubako.key('$value', false)" ;;
        type:*) for ((i = 0; i < ${#value}; i++)); do js "global.fubako.char(String.fromCodePoint($(printf '%d' "'${value:i:1}")))"; done ;;
        wait:*) sleep "$(awk "BEGIN { print $value / 1000 }")" ;;
        *) echo "unknown step $step" >&2; exit 2 ;;
    esac
done
SH
    chmod +x "$dev"/bin/*
    export HOME="$dev/home" PATH="$dev/bin:$PATH"
    export XDG_CONFIG_HOME="$dev/config" XDG_DATA_HOME="$dev/data" XDG_STATE_HOME="$dev/state"
    export XDG_CACHE_HOME="$dev/cache" XDG_RUNTIME_DIR="$dev/runtime" XDG_CURRENT_DESKTOP=GNOME
    unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET
    # The services the bus starts are noisy.
    exec dbus-run-session -- bash "$0" --session "$@" 3>&2 2>"$dev/bus.log"
fi
exec 2>&3
shift

gsettings set org.gnome.shell disable-user-extensions false
gsettings set org.gnome.shell welcome-dialog-last-shown-version '999'
gsettings set org.gnome.shell enabled-extensions "['$devtools']"
gsettings set org.gnome.desktop.interface enable-animations false
# The pointer starts in the corner that would open the overview.
gsettings set org.gnome.desktop.interface enable-hot-corners false

gnome-shell --headless --virtual-monitor 1280x800 --wayland --no-x11 \
    --wayland-display wayland-fubako >"$dev/shell.log" 2>&1 &
shell_pid=$!
trap 'kill "$shell_pid" 2>/dev/null; wait "$shell_pid" 2>/dev/null || true' EXIT
ready=
for _ in $(seq 60); do
    answer="$(gnome-js 'Boolean(global.fubako) && !Main.layoutManager._startingUp' 2>/dev/null || true)"
    if [[ "$answer" == *"'true'"* ]]; then ready=1; break; fi
    sleep 0.25
done
[[ -n "$ready" ]] || { tail -20 "$dev/shell.log" >&2; echo "GNOME Shell did not start" >&2; exit 1; }
# The session may still begin with the overview, which would take the keyboard.
for _ in $(seq 20); do
    sleep 0.25
    answer="$(gnome-js 'Main.overview.hide(); !Main.overview.visible && !Main.overview.animationInProgress')"
    if [[ "$answer" == *"'true'"* ]]; then break; fi
done
export WAYLAND_DISPLAY=wayland-fubako
"$@"
