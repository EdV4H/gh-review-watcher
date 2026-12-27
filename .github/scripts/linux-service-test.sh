#!/usr/bin/env bash
# linux-service-test.sh <gh-review-watcher>
#
# Runs `gh-review-watcher service` against a real systemd user manager, with a
# fake `gh` that returns one PR. CI only: it changes the user's services.
set -euo pipefail

BIN="$(readlink -f "$1")"
UNIT=gh-review-watcher.service
STATE="${XDG_STATE_HOME:-$HOME/.local/state}/gh-review-watcher"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}/gh-review-watcher"
OUT="$(mktemp -d)"

fail() {
  echo "FAILED: $*" >&2
  systemctl --user status "$UNIT" --no-pager >&2 || true
  journalctl --user -u "$UNIT" --no-pager -n 30 >&2 || true
  cat "$STATE/gh-review-watcher.log" >&2 || true
  exit 1
}

# wait_for <description> <command...>
wait_for() {
  local what="$1"
  shift
  for _ in $(seq 50); do
    if "$@" >/dev/null 2>&1; then return 0; fi
    sleep 0.2
  done
  fail "$what"
}

# send <json line>: one request to the daemon
send() {
  python3 - "$STATE/daemon.sock" "$1" <<'PY'
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(5)
s.connect(sys.argv[1])
s.sendall((sys.argv[2] + "\n").encode())
for line in s.makefile():
    if '"type":"ack"' in line:
        print(line.strip())
        sys.exit(0 if '"ok":true' in line else 1)
PY
}

main_pid() { systemctl --user show -p MainPID --value "$UNIT"; }
# A new daemon, not the one with pid $1, answers.
replaced() { [ "$(main_pid)" != 0 ] && [ "$(main_pid)" != "$1" ] && "$BIN" service status | grep -q "pid $(main_pid)"; }
polled() { "$BIN" service status | grep -q '最後の取得: 2'; }

# The service must find this gh through the login shell's PATH.
mkdir -p "$HOME/.local/bin" "$CONFIG"
cat >"$HOME/.local/bin/gh" <<'SH'
#!/bin/sh
if [ "$2" = user ]; then
  echo me
  exit
fi
case "$*" in
*review-requested:*) count=1 nodes='{"number":1,"title":"PR 1","url":"https://github.com/o/r/pull/1","updatedAt":"2026-12-20T00:00:00Z","isDraft":false,"headRefOid":"aaa","mergeable":"MERGEABLE","author":{"login":"alice"},"repository":{"nameWithOwner":"o/r"}}' ;;
*) count=0 nodes='' ;;
esac
printf '{"data":{"search":{"issueCount":%s,"nodes":[%s]}}}\n' "$count" "$nodes"
SH
chmod +x "$HOME/.local/bin/gh"
cat >"$CONFIG/config.toml" <<TOML
[[actions]]
name = "env"
command = "echo \"\$DISPLAY\" > '$OUT/env'"
[[actions]]
name = "slow"
command = "touch '$OUT/slow'; sleep 60"
TOML

echo "== install"
"$BIN" service install
systemctl --user is-enabled --quiet "$UNIT" || fail "not enabled"
wait_for "no poll" polled
"$BIN" service status

echo "== hooks see the display that is there now"
systemctl --user set-environment DISPLAY=:42
send '{"type":"run_action","repo":"o/r","number":1,"action":"env"}'
wait_for "DISPLAY did not reach the action" grep -qx ':42' "$OUT/env"
systemctl --user unset-environment DISPLAY

echo "== comes back after a crash"
pid="$(main_pid)"
kill -9 "$pid"
sleep 10
wait_for "did not restart" replaced "$pid"
wait_for "no poll after the restart" polled

echo "== refuses to stop while an action runs"
send '{"type":"run_action","repo":"o/r","number":1,"action":"slow"}'
wait_for "the action did not start" test -e "$OUT/slow"
if "$BIN" service stop 2>"$OUT/err"; then fail "stopped a running action"; fi
grep -q 'o/r#1 slow' "$OUT/err" || fail "did not name the action: $(cat "$OUT/err")"

echo "== install again replaces the daemon"
pid="$(main_pid)"
"$BIN" service install --force
wait_for "still the old daemon" replaced "$pid"

echo "== uninstall"
"$BIN" service uninstall
if systemctl --user is-active --quiet "$UNIT"; then fail "still running"; fi
[ ! -e "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/$UNIT" ] || fail "the unit file is still there"
[ -e "$STATE/state.db" ] || fail "the state is gone"

echo "== leaves another daemon alone"
PATH="$HOME/.local/bin:$PATH" "$BIN" daemon &
other=$!
wait_for "the other daemon did not start" polled
if "$BIN" service install 2>"$OUT/err"; then fail "installed next to another daemon"; fi
grep -q "pid $other" "$OUT/err" || fail "did not name the other daemon: $(cat "$OUT/err")"
kill "$other"
echo OK
