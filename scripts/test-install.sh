#!/usr/bin/env bash
# Tests scripts/install.sh with made-up releases, a key made for the test, and a home of its own.
# Nothing is downloaded or installed for real. Needs minisign.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
releases="$work/releases"
home="$work/home"
arch="$(uname -m)"

fail() {
    printf 'FAILED: %s\n%s\n' "$1" "$(cat "$work/said" 2>/dev/null)" >&2
    exit 1
}

# A release whose program only tells its version, and notes what else it is asked to do.
release() { # VERSION
    local bundle="fubako-$1-$arch-linux" folder="$releases/v$1"
    mkdir -p "$folder/$bundle"
    cp -R "$root/packaging" "$folder/$bundle/packaging"
    cat >"$folder/$bundle/fubako" <<EOF
#!/bin/sh
[ "\$1" = --version ] && echo "fubako $1" && exit 0
echo "$1 \$* \${FUBAKO_VERSION-}\${FUBAKO_SHA256-}" >>"\$HOME/asked"
[ ! -e "\$HOME/stuck" ]
EOF
    chmod +x "$folder/$bundle/fubako"
    tar -C "$folder" -czf "$folder/$bundle.tar.gz" "$bundle"
    rm -r -- "${folder:?}/$bundle"
    (cd "$folder" && sha256sum -- *.tar.gz >SHA256SUMS)
    sign "$1" "fubako $1"
}

# Older versions of minisign only make this kind of key, and do not know -E.
new_key() { # NAME
    minisign -G -E -W -p "$work/$1.pub" -s "$work/$1" >/dev/null 2>&1 ||
        minisign -G -W -p "$work/$1.pub" -s "$work/$1" >/dev/null
}

sign() { # VERSION COMMENT
    minisign -S -s "$work/key" -m "$releases/v$1/SHA256SUMS" -t "$2" >/dev/null
}

# Only what the installer may use. `curl` serves the made-up releases.
tools() { # FOLDER TOOL...
    local folder="$1" tool
    shift
    mkdir -p "$folder"
    for tool in sh awk cat chmod cp flock grep gzip head mkdir mktemp mv rm sed sha256sum sort tar uname "$@"; do
        ln -s "$(command -v "$tool")" "$folder/$tool"
    done
    cat >"$folder/curl" <<EOF
#!/bin/sh
for last; do url="\$last"; done
while [ \$# -gt 0 ]; do [ "\$1" = -o ] && out="\$2"; shift; done
case "\$url" in
    https://github.com/samuelba/fubako/releases/latest) printf '%s' "\${url%latest}tag/v\$(cat "$work/latest")" ;;
    https://github.com/samuelba/fubako/releases/download/*) cp "$releases/\${url#*/download/}" "\$out" 2>/dev/null ;;
    *) exit 22 ;;
esac
EOF
    chmod +x "$folder/curl"
}

path="$work/signed"
install() { # [VARIABLE=VALUE...] [-- OPTION...]
    local variables=()
    while [ $# -gt 0 ] && [ "$1" != -- ]; do
        variables+=("$1")
        shift
    done
    [ $# -eq 0 ] || shift
    env -i HOME="$home" PATH="$path" "${variables[@]}" sh -s -- "$@" <"$work/install.sh" >"$work/said" 2>&1
}

installed() {
    [ ! -e "$home/.local/bin/fubako" ] || "$home/.local/bin/fubako" --version
}

expect() { # WHAT VERSION TEXT
    [ "$(installed)" = "${2:+fubako $2}" ] || fail "$1: installed is \"$(installed)\""
    grep -qF -- "$3" "$work/said" || fail "$1: it does not say \"$3\""
}

new_key key
sed "s|^public_key=.*|public_key=\"$(sed -n 2p "$work/key.pub")\"|" "$root/scripts/install.sh" >"$work/install.sh"
tools "$work/signed" minisign
tools "$work/plain"
mkdir -p "$home"
release 0.1.0
release 0.2.0
release 0.3.0

echo 0.1.0 >"$work/latest"
install || fail "a first install"
expect "a first install" 0.1.0 "Installed Fubako 0.1.0"
expect "a first install" 0.1.0 "The signature is right."
data="$home/.local/share"
grep -qx "Exec=$home/.local/bin/fubako.*" "$data/applications/dev.samuelba.Fubako.desktop" ||
    fail "the desktop entry does not name the program"
[ "$(cat "$data/fubako/install-method")" = "$(printf 'method=script\nversion=0.1.0')" ] || fail "the marker"

install || fail "the same version"
expect "the same version" 0.1.0 "installed already"

echo 0.2.0 >"$work/latest"
install || fail "an update"
expect "an update" 0.2.0 "Updated Fubako to 0.2.0"
[ -r "$data/icons/hicolor/scalable/apps/dev.samuelba.Fubako.svg" ] || fail "it has no icon"

head -c "$(($(wc -c <"$work/install.sh") - 20))" "$work/install.sh" >"$work/half"
env -i HOME="$home" PATH="$path" FUBAKO_VERSION=0.3.0 sh <"$work/half" >"$work/said" 2>&1 || true
[ "$(installed)" = "fubako 0.2.0" ] && [ ! -s "$work/said" ] || fail "half a script does something"

refused() { # WHAT TEXT [VARIABLE=VALUE...]
    local what="$1" text="$2"
    shift 2
    ! install "$@" || fail "$what was installed"
    expect "$what" 0.2.0 "$text"
}
sign 0.3.0 "fubako 0.2.0"
refused "a signature for another version" 'signed for "fubako 0.2.0"' FUBAKO_VERSION=0.3.0
new_key other
minisign -S -s "$work/other" -m "$releases/v0.3.0/SHA256SUMS" -t "fubako 0.3.0" >/dev/null
refused "a foreign signature" "not signed by its release key" FUBAKO_VERSION=0.3.0
sign 0.3.0 "fubako 0.3.0"
refused "a wrong checksum" "does not match its checksum" FUBAKO_VERSION=0.3.0 FUBAKO_SHA256=abc
mv "$releases/v0.3.0/SHA256SUMS.minisig" "$work/aside"
refused "a missing signature" "cannot download the signature" FUBAKO_VERSION=0.3.0
mv "$work/aside" "$releases/v0.3.0/SHA256SUMS.minisig"
refused "a missing release" "cannot download Fubako 9.9.9" FUBAKO_VERSION=9.9.9
refused "an odd version" "is not a version" FUBAKO_VERSION=../0.3.0

chmod a-w "$data/applications"
if [ ! -w "$data/applications" ]; then
    refused "an install that cannot finish" "ermission denied" FUBAKO_VERSION=0.3.0
fi
chmod u+w "$data/applications"
[ -z "$(find "$home/.local/bin" -name '.fubako.*')" ] || fail "a failed install leaves files"
sum="$(cut -d ' ' -f 1 "$releases/v0.2.0/SHA256SUMS")"
install FUBAKO_VERSION=0.2.0 FUBAKO_SHA256="$sum" -- --force || fail "the updater's way"
sum="$(cut -d ' ' -f 1 "$releases/v0.1.0/SHA256SUMS")"
install FUBAKO_VERSION=0.1.0 FUBAKO_SHA256="$sum" || fail "an updater that comes late"
expect "an updater that comes late" 0.2.0 "A later Fubako is installed already."

path="$work/plain"
echo "changed" >>"$releases/v0.3.0/fubako-0.3.0-$arch-linux.tar.gz"
refused "a changed archive" "does not match its checksum" FUBAKO_VERSION=0.3.0
install FUBAKO_VERSION=v0.1.0 || fail "an older version without minisign"
expect "an older version without minisign" 0.1.0 "Only the checksum is checked."

mkdir "$home/stuck"
! install -- --uninstall || fail "it is removed while folders still open with it"
expect "a default that stays" 0.1.0 "Nothing was removed."
rmdir "$home/stuck"
install -- --uninstall || fail "uninstalling"
[ "$(tail -n 1 "$home/asked")" = "0.1.0 default unset " ] || fail "folders are not given back"
expect "uninstalling" "" "Removed Fubako."
[ -z "$(find "$home/.local" -type f)" ] || fail "uninstalling leaves $(find "$home/.local" -type f)"
echo "The installer works."
