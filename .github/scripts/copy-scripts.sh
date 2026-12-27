#!/usr/bin/env bash
# copy-scripts.sh <dir>
#
# Puts examples/scripts into <dir> the way packages ship them: commands
# without `.sh`, next to the files they read.
set -euo pipefail

from="$(cd "$(dirname "$0")/../.." && pwd)/examples/scripts"
mkdir -p "$1"
for f in "$from"/*.sh; do
  cp "$f" "$1/$(basename "$f" .sh)"
done
cp "$from"/*.jq "$from"/auto-review-prompt.md "$1/"
