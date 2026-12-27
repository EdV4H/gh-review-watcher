#!/usr/bin/env bash
# package-linux.sh <version>
#
# Builds dist/gh-review-watcher-<version>-linux-x86_64.tar.gz and its
# checksum. gh-review-watcher is static (musl), so it does not depend on the
# glibc of the distribution. The window cannot be: it loads the desktop's
# libraries as it starts, so it needs a glibc that is not older than GLIBC_MAX.
# Needs the x86_64-unknown-linux-musl target and musl-gcc.
set -euo pipefail

VERSION="$1"
TARGET=x86_64-unknown-linux-musl
GLIBC_MAX=2.35
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

cargo build --release --locked --bin gh-review-watcher --target "$TARGET"
gui=target/release/gh-review-watcher-gui
CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --release --locked -p ghrw-gui
# Weak symbols (the "w") may be missing.
glibc="$(objdump -T "$gui" | awk '$2 != "w"' | grep -o 'GLIBC_[0-9.]*' | cut -d_ -f2 | sort -Vu | tail -1)"
if [ "$(printf '%s\n' "$glibc" "$GLIBC_MAX" | sort -V | tail -1)" != "$GLIBC_MAX" ]; then
  echo "$gui needs glibc $glibc; build on an older system" >&2
  exit 1
fi

name="gh-review-watcher-$VERSION-linux-x86_64"
out="dist/$name"
rm -rf "$out"
mkdir -p "$out"
cp "target/$TARGET/release/gh-review-watcher" "$gui" install.sh README.md "$out/"
cp -R packaging/linux "$out/desktop"
cp -R examples "$out/"
# LICENSE, or LICENSE-MIT and LICENSE-APACHE.
find . -maxdepth 1 -name 'LICENSE*' -exec cp {} "$out/" \;
.github/scripts/copy-scripts.sh "$out/scripts"
tar -C dist -czf "dist/$name.tar.gz" "$name"
(cd dist && sha256sum "$name.tar.gz" >SHA256SUMS-linux.txt)
