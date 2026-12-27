#!/usr/bin/env bash
# arch-install-test.sh <release tar.gz>
#
# Installs a release in a plain Arch Linux container, SteamOS's base, as a user
# without root or systemd. Run inside the container, as root.
set -euo pipefail

TAR="$(readlink -f "$1")"
here="$(cd "$(dirname "$0")" && pwd)"
# For the window: a screen to open it on, and what X11 programs load. SteamOS's
# desktop has the libraries.
pacman -Syu --noconfirm --needed xorg-server-xvfb xdotool libxkbcommon-x11 libxcursor libxi \
  ttf-dejavu desktop-file-utils >/dev/null
useradd -m deck
su - deck -s /bin/bash -c "TAR='$TAR' HERE='$here' bash -euo pipefail -s" <<'SH'
fail() { echo "FAILED: $*" >&2; exit 1; }
mkdir unpacked
tar -C unpacked -xzf "$TAR"

echo "== install from the unpacked release, with the tools"
unpacked/*/install.sh --no-service --with-tools | tee out
grep -q 'PATH にありません' out || fail "no hint about PATH"
grep -q 'gh auth login' out || fail "no hint about logging in"
bin="$HOME/.local/bin"
"$bin/gh" --version
"$bin/jq" --version
[ -x "$HOME/.local/share/gh-review-watcher/scripts/auto-review" ] || fail "no scripts"

echo "== the window opens, and is in the desktop's menu"
app=io.github.edv4h.gh-review-watcher
entry="$HOME/.local/share/applications/$app.desktop"
cat "$entry"
desktop-file-validate "$entry"
grep -qx "Exec=\"$bin/gh-review-watcher-gui\" --toggle" "$entry" || fail "the entry's command"
[ -s "$HOME/.local/share/icons/hicolor/scalable/apps/$app.svg" ] || fail "no icon"
"$HERE/linux-gui-test.sh" "$bin/gh-review-watcher-gui"

echo "== the daemon runs, finds its tools and has the starter buttons"
"$bin/gh-review-watcher" daemon &
sleep 3
"$bin/gh-review-watcher" service print | grep -q "ExecStart=\"$bin/gh-review-watcher\" daemon" || fail "unit"
kill %1
log="$HOME/.local/state/gh-review-watcher/gh-review-watcher.log"
cat "$log"
grep -q 'using the starter config' "$log" || fail "no starter config"
grep -q 'gh がログインしていません' "$log" || fail "gh was not found or not asked"

echo "== installing again replaces, uninstall removes"
unpacked/*/install.sh --no-service >/dev/null
unpacked/*/install.sh --uninstall
[ ! -e "$bin/gh-review-watcher-gui" ] && [ ! -e "$entry" ] || fail "the window is left"
[ ! -e "$bin/gh-review-watcher" ] && [ ! -e "$HOME/.local/share/gh-review-watcher" ] || fail "files left"
[ -e "$log" ] || fail "the records are gone"
echo OK
SH
