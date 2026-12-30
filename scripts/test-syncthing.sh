#!/bin/sh
# Runs a command beside two Syncthings that know only each other, talk only within this computer
# and keep all they have in a folder that is removed afterwards. Needs syncthing and curl.
#
#   scripts/test-syncthing.sh COMMAND [ARG…]
#
# The command, and Fubako in it, finds the first one through STHOMEDIR. Its synced folder is
# $FUBAKO_SYNC/here, and that of the other one is $FUBAKO_SYNC/there.
set -eu
[ $# -gt 0 ] || { echo "usage: $0 COMMAND [ARG…]" >&2; exit 2; }

root=$(mktemp -d)
pids=
clean() {
    # shellcheck disable=SC2086
    [ -z "$pids" ] || { kill $pids 2>/dev/null; wait $pids 2>/dev/null; } || true
    chmod -R u+rwX "$root"
    rm -rf --one-file-system "$root"
}
trap clean EXIT

# A bug must not reach a Syncthing the user has.
unset STHOMEDIR STCONFDIR STDATADIR STGUIADDRESS STGUIAPIKEY
export STNOUPGRADE=1

id_of() {
    syncthing generate --home "$root/$1" --no-port-probing >/dev/null 2>&1
    syncthing device-id --home "$root/$1"
}
here=$(id_of home-here)
there=$(id_of home-there)

# config NAME GUI_PORT SYNC_PORT
config() {
    mkdir -p "$root/$1/.stfolder"
    cat >"$root/home-$1/config.xml" <<XML
<configuration version="37">
    <folder id="test-docs" label="Documents" path="$root/$1" type="sendreceive" rescanIntervalS="3600" fsWatcherEnabled="true" fsWatcherDelayS="1">
        <device id="$here"></device><device id="$there"></device>
    </folder>
    <device id="$here" name="here"><address>tcp://127.0.0.1:28521</address></device>
    <device id="$there" name="there"><address>tcp://127.0.0.1:28522</address></device>
    <gui enabled="true" tls="false"><address>127.0.0.1:$2</address><apikey>test-key</apikey></gui>
    <options>
        <listenAddress>tcp://127.0.0.1:$3</listenAddress>
        <globalAnnounceEnabled>false</globalAnnounceEnabled>
        <localAnnounceEnabled>false</localAnnounceEnabled>
        <relaysEnabled>false</relaysEnabled>
        <natEnabled>false</natEnabled>
        <urAccepted>-1</urAccepted>
        <autoUpgradeIntervalH>0</autoUpgradeIntervalH>
        <crashReportingEnabled>false</crashReportingEnabled>
        <startBrowser>false</startBrowser>
        <reconnectionIntervalS>2</reconnectionIntervalS>
    </options>
</configuration>
XML
}
config here 28384 28521
config there 28385 28522
for name in here there; do
    syncthing serve --home "$root/home-$name" --no-browser --no-restart >"$root/$name.log" 2>&1 &
    pids="$pids $!"
done
for port in 28384 28385; do
    tries=0
    until curl -fsS "http://127.0.0.1:$port/rest/noauth/health" >/dev/null 2>&1; do
        tries=$((tries + 1))
        [ $tries -lt 100 ] || { tail -20 "$root"/*.log >&2; exit 1; }
        sleep 0.2
    done
done

STHOMEDIR="$root/home-here" FUBAKO_SYNC="$root" "$@"
