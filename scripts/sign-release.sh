#!/bin/sh
# Signs a draft release with the release keys, which stay on this machine, and publishes it:
#
#   scripts/sign-release.sh v0.1.0
#
# CI builds the files and attaches them to the draft. This script downloads them, checks that the
# tag is on main, that every file is there and that install.sh is the one of the tag. It then writes
# SHA256SUMS over all files, signs it as SHA256SUMS.minisig (trusted comment "fubako <version>"),
# uploads both and publishes the release. Fubako only updates itself to releases signed this way.
#
# Needs gh (logged in), git, sha256sum and minisign. The key is read from $FUBAKO_SIGNING_KEY, or
# else ~/.minisign/fubako.key, and asks for its password.
set -eu
export LC_ALL=C

repo="samuelba/fubako"
root="$(cd "$(dirname "$0")/.." && pwd)"
public_key="$root/packaging/minisign.pub"
key="${FUBAKO_SIGNING_KEY:-$HOME/.minisign/fubako.key}"

die() {
    printf 'sign-release: %s\n' "$*" >&2
    exit 1
}
has() { command -v "$1" >/dev/null 2>&1; }

[ $# -eq 1 ] || die "usage: sign-release.sh <tag>, e.g. v0.1.0"
version="${1#v}"
tag="v$version"
[ -f "$key" ] || die "no secret key at $key"
! head -n 1 "$public_key" | grep -q placeholder ||
    die "packaging/minisign.pub is still the placeholder. Make the key with: minisign -G -E -p packaging/minisign.pub -s $key"
sed -n 2p "$public_key" | grep -q '^RW' ||
    die "packaging/minisign.pub is not an Ed25519 key, which older minisign and rsign need (minisign -G -E)"
for tool in gh git sha256sum minisign; do
    has "$tool" || die "needs $tool"
done

[ "$(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft)" = true ] ||
    die "$tag is not a draft release"

git -C "$root" fetch --quiet origin main "refs/tags/$tag:refs/tags/$tag"
git -C "$root" merge-base --is-ancestor "$tag" FETCH_HEAD ||
    die "$tag is not on origin/main"

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
trap 'exit 130' INT TERM

gh release download "$tag" --repo "$repo" --dir "$work"
# An earlier run that stopped halfway leaves its files.
rm -f -- "$work/SHA256SUMS" "$work/SHA256SUMS.minisig"
expected="$(printf '%s\n' "fubako-$version-aarch64-linux.tar.gz" "fubako-$version-x86_64-linux.tar.gz" install.sh)"
found="$(find "$work" -mindepth 1 -printf '%P\n' | sort)"
[ "$found" = "$expected" ] ||
    die "the draft must hold the installer and the two tarballs, but has: $(echo "$found" | tr '\n' ' '). Has the release workflow finished?"

git -C "$root" show "$tag:scripts/install.sh" | cmp -s - "$work/install.sh" ||
    die "install.sh is not the one of $tag"
git -C "$root" show "$tag:packaging/minisign.pub" | cmp -s - "$public_key" ||
    die "$tag trusts another key than packaging/minisign.pub"

(cd "$work" && sha256sum -- *)
printf 'Sign and publish %s with these files? [y/N] ' "$tag"
read -r answer
[ "$answer" = y ] || die "nothing was signed"

(cd "$work" && sha256sum -- * >SHA256SUMS)
signature="$work/SHA256SUMS.minisig"
# -H, as Fubako does not accept the older kind of signature.
minisign -S -H -s "$key" -m "$work/SHA256SUMS" -x "$signature" -t "fubako $version"
minisign -V -H -p "$public_key" -m "$work/SHA256SUMS" -x "$signature"

gh release upload "$tag" "$work/SHA256SUMS" "$signature" --clobber --repo "$repo"
gh release edit "$tag" --draft=false --latest --repo "$repo"
printf 'Published %s.\n' "$tag"
