#!/usr/bin/env bash
# diag-stress.sh <gh-review-watcher> <scripts dir> <runs>: temporary
set -uo pipefail
export B=$1 S=$2
one() {
  H=$(mktemp -d)
  mkdir -p "$H/.local/bin" "$H/.local/share/gh-review-watcher"
  cp "$B" "$H/.local/bin/gh-review-watcher"
  cp -R "$S" "$H/.local/share/gh-review-watcher/scripts"
  cp /tools/gh /tools/jq "$H/.local/bin/" 2>/dev/null
  cd "$H" || exit
  env -i HOME="$H" PATH=/usr/local/sbin:/usr/local/bin:/usr/bin timeout -s TERM 3 "$H/.local/bin/gh-review-watcher" daemon >/dev/null 2>&1
  r=$?
  [ $r = 124 ] || { echo "exit $r"; tail -n 2 "$H/.local/state/gh-review-watcher/gh-review-watcher.log" | cut -c12-60; }
  rm -rf "$H"
}
export -f one
ulimit -c unlimited
seq "$3" | xargs -P 24 -I{} bash -c one | sort | uniq -c
echo "stress done"
