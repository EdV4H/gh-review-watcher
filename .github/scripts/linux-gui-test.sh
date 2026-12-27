#!/usr/bin/env bash
# linux-gui-test.sh <gh-review-watcher-gui>
#
# The window opens, and a second start closes it. Needs Xvfb and xdotool.
set -euo pipefail

gui="$(realpath "$1")"
work="$(mktemp -d)"
export HOME="$work" XDG_STATE_HOME="$work/state" DISPLAY=:93
unset WAYLAND_DISPLAY
pids=()
trap 'kill "${pids[@]}" 2>/dev/null || true; rm -rf "$work"' EXIT

fail() {
  echo "FAILED: $1" >&2
  cat "$work/gui.log" >&2
  exit 1
}

Xvfb "$DISPLAY" -screen 0 1000x800x24 >/dev/null 2>&1 &
pids+=($!)
for _ in $(seq 50); do xdotool getdisplaygeometry >/dev/null 2>&1 && break; sleep 0.1; done

"$gui" >"$work/gui.log" 2>&1 &
app=$!
pids+=("$app")
window() { xdotool search --name '^gh-review-watcher$' 2>/dev/null; }
for _ in $(seq 100); do window >/dev/null && break; sleep 0.1; done
window >/dev/null || fail "no window"
# Long enough to draw, which is where missing libraries show.
sleep 2
kill -0 "$app" 2>/dev/null || fail "it did not stay up"

"$gui" || fail "a second start"
kill -0 "$app" 2>/dev/null || fail "a second start ended the first"
[ "$(window | wc -l)" = 1 ] || fail "a second window"

# There is no tray here, so closing the window ends the program.
"$gui" --toggle || fail "--toggle"
for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
kill -0 "$app" 2>/dev/null && fail "still running after the window closed"
wait "$app" || fail "exit code $?"
echo OK
