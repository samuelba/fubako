#!/usr/bin/env bash
# Builds what there is to install into dist/, as a folder and a tarball.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
bundle="fubako-$version-$(uname -m)-linux"

cargo build --release --locked -p fubako
mkdir -p "dist/$bundle/packaging"
cp "${CARGO_TARGET_DIR:-target}/release/fubako" README.md LICENSE "dist/$bundle/"
scripts/notices.py >"dist/$bundle/THIRD-PARTY.md"
cp -R packaging/. "dist/$bundle/packaging/"
tar -C dist -czf "dist/$bundle.tar.gz" "$bundle"
rm -r -- "dist/${bundle:?}"
ls -lh dist
