#!/usr/bin/env bash
# package-linux.sh <version>
#
# Builds dist/gh-review-watcher-<version>-linux-x86_64.tar.gz and its
# checksum. The binary is static (musl), so it does not depend on the glibc of
# the distribution. Needs the x86_64-unknown-linux-musl target and musl-gcc.
set -euo pipefail

VERSION="$1"
TARGET=x86_64-unknown-linux-musl
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

cargo build --release --locked --bin gh-review-watcher --target "$TARGET"

name="gh-review-watcher-$VERSION-linux-x86_64"
out="dist/$name"
rm -rf "$out"
mkdir -p "$out"
cp "target/$TARGET/release/gh-review-watcher" install.sh README.md "$out/"
cp -R examples "$out/"
# LICENSE, or LICENSE-MIT and LICENSE-APACHE.
find . -maxdepth 1 -name 'LICENSE*' -exec cp {} "$out/" \;
.github/scripts/copy-scripts.sh "$out/scripts"
tar -C dist -czf "dist/$name.tar.gz" "$name"
(cd dist && sha256sum "$name.tar.gz" >SHA256SUMS-linux.txt)
