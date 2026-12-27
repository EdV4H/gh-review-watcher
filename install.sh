#!/usr/bin/env bash
# Installs gh-review-watcher for Linux under ~/.local, without root.
#
#   curl -fsSL https://raw.githubusercontent.com/EdV4H/gh-review-watcher/master/install.sh | bash
#   ./install.sh                 # from an unpacked release: installs that one
#
# Options (after `bash -s --` when piping):
#   --with-tools    also put gh and jq in ~/.local/bin when they are missing
#   --version X.Y.Z install that release instead of the latest
#   --no-service    do not start the daemon or run it at login
#   --uninstall     stop the daemon and remove what this script installed
#                   (settings and records stay)
#
# Nothing outside the home directory changes, so it stays when an image-based
# OS such as SteamOS is updated.
set -euo pipefail

REPO=EdV4H/gh-review-watcher
PREFIX="${PREFIX:-$HOME/.local}"
BIN="$PREFIX/bin"
SHARE="$PREFIX/share/gh-review-watcher"

# The window, and its entry in the desktop's menu.
GUI="$BIN/gh-review-watcher-gui"
APP=io.github.edv4h.gh-review-watcher
ENTRY="$PREFIX/share/applications/$APP.desktop"
ICON="$PREFIX/share/icons/hicolor/scalable/apps/$APP.svg"
AUTOSTART="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/$APP.desktop"

WITH_TOOLS=0
SERVICE=1
UNINSTALL=0
VERSION=

say() { printf '%s\n' "$*"; }
die() {
  printf 'エラー: %s\n' "$*" >&2
  exit 1
}

fetch() { curl -fsSL --retry 3 -o "$2" "$1" || die "ダウンロードできませんでした: $1"; }

# The tag of a repository's latest release, from where /releases/latest leads.
latest_tag() {
  local url
  url="$(curl -fsSLI --retry 3 -o /dev/null -w '%{url_effective}' "https://github.com/$1/releases/latest")" ||
    die "$1 の最新版を調べられませんでした"
  case "$url" in
  */tag/*) printf '%s\n' "${url##*/tag/}" ;;
  *) die "$1 のリリースが見つかりません" ;;
  esac
}

# verify <file> <name> <sums file>: the line for <name> must match <file>.
verify() {
  local want got
  want="$(awk -v n="$2" '$2 == n || $2 == "*" n { print $1; exit }' "$3")"
  [ -n "$want" ] || die "$2 のチェックサムがありません"
  got="$(sha256sum "$1" | cut -d' ' -f1)"
  [ "$want" = "$got" ] || die "$2 のチェックサムが合いません"
}

# Replace a file even while the old one runs.
put() { # put <mode> <from> <to>
  install -m "$1" "$2" "$3.new"
  mv -f "$3.new" "$3"
}

has() { command -v "$1" >/dev/null 2>&1 || [ -x "$BIN/$1" ]; }

install_gh() {
  local tag v name
  tag="$(latest_tag cli/cli)"
  v="${tag#v}"
  name="gh_${v}_linux_amd64"
  fetch "https://github.com/cli/cli/releases/download/$tag/$name.tar.gz" "$TMP/gh.tar.gz"
  fetch "https://github.com/cli/cli/releases/download/$tag/gh_${v}_checksums.txt" "$TMP/gh.sums"
  verify "$TMP/gh.tar.gz" "$name.tar.gz" "$TMP/gh.sums"
  tar -C "$TMP" -xzf "$TMP/gh.tar.gz"
  put 755 "$TMP/$name/bin/gh" "$BIN/gh"
  say "gh $v を入れました"
}

install_jq() {
  local tag
  tag="$(latest_tag jqlang/jq)"
  fetch "https://github.com/jqlang/jq/releases/download/$tag/jq-linux-amd64" "$TMP/jq"
  fetch "https://github.com/jqlang/jq/releases/download/$tag/sha256sum.txt" "$TMP/jq.sums"
  verify "$TMP/jq" jq-linux-amd64 "$TMP/jq.sums"
  put 755 "$TMP/jq" "$BIN/jq"
  say "$tag を入れました"
}

install_gui() { # install_gui <unpacked release>
  local updated=0
  [ ! -e "$GUI" ] || updated=1
  put 755 "$1/gh-review-watcher-gui" "$GUI"
  mkdir -p "$(dirname "$ENTRY")" "$(dirname "$ICON")"
  put 644 "$1/desktop/$APP.svg" "$ICON"
  # The full path: ~/.local/bin is not on every desktop session's PATH.
  awk -v gui="$GUI" '/^Exec=/ { sub(/gh-review-watcher-gui/, "\"" gui "\"") } { print }' \
    "$1/desktop/$APP.desktop" >"$TMP/entry"
  put 644 "$TMP/entry" "$ENTRY"
  say "$GUI を入れました（アプリのメニューの「gh-review-watcher」）"
  if [ "$updated" = 1 ]; then
    say "画面アプリを開いている場合は、終了して開き直すと新しい版になります"
  fi
}

uninstall() {
  rm -f "$GUI" "$ENTRY" "$ICON" "$AUTOSTART"
  if [ -x "$BIN/gh-review-watcher" ]; then
    if command -v systemctl >/dev/null 2>&1; then
      "$BIN/gh-review-watcher" service uninstall
    fi
    rm -f "$BIN/gh-review-watcher"
  fi
  rm -rf "$SHARE/scripts"
  rmdir "$SHARE" 2>/dev/null || true
  say "gh-review-watcher を消しました。設定（~/.config/gh-review-watcher）と記録（~/.local/state/gh-review-watcher）は残しています"
}

main() {
  while [ $# -gt 0 ]; do
    case "$1" in
    --with-tools) WITH_TOOLS=1 ;;
    --no-service) SERVICE=0 ;;
    --uninstall) UNINSTALL=1 ;;
    --version)
      [ $# -ge 2 ] || die "--version には版が要ります"
      VERSION="${2#v}"
      shift
      ;;
    *) die "知らないオプション: $1" ;;
    esac
    shift
  done

  [ "$(uname -s)" = Linux ] || die "このスクリプトは Linux 用です。macOS は README の手順で入れてください"
  if [ "$UNINSTALL" = 1 ]; then
    uninstall
    return
  fi
  [ "$(uname -m)" = x86_64 ] || die "配布しているのは x86_64 だけです。cargo か Nix で入れてください"

  TMP="$(mktemp -d)"
  trap 'rm -rf "$TMP"' EXIT

  # Next to an unpacked release's files, install those. Piped from curl there
  # is no script file, and BASH_SOURCE is empty.
  local from=
  if [ -z "$VERSION" ] && [ -f "${BASH_SOURCE[0]:-}" ]; then
    from="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    [ -f "$from/gh-review-watcher" ] || from=
  fi
  if [ -z "$from" ]; then
    [ -n "$VERSION" ] || VERSION="$(latest_tag "$REPO" | sed 's/^v//')"
    local name="gh-review-watcher-$VERSION-linux-x86_64"
    local base="https://github.com/$REPO/releases/download/v$VERSION"
    say "gh-review-watcher $VERSION をダウンロードしています"
    fetch "$base/$name.tar.gz" "$TMP/$name.tar.gz"
    fetch "$base/SHA256SUMS.txt" "$TMP/SHA256SUMS.txt"
    verify "$TMP/$name.tar.gz" "$name.tar.gz" "$TMP/SHA256SUMS.txt"
    tar -C "$TMP" -xzf "$TMP/$name.tar.gz"
    from="$TMP/$name"
  fi
  [ -d "$from/scripts" ] || die "この版は install.sh に対応していません（v0.2.0 以降が必要です）"

  mkdir -p "$BIN" "$SHARE"
  put 755 "$from/gh-review-watcher" "$BIN/gh-review-watcher"
  rm -rf "$SHARE/scripts.new"
  cp -R "$from/scripts" "$SHARE/scripts.new"
  rm -rf "$SHARE/scripts"
  mv "$SHARE/scripts.new" "$SHARE/scripts"
  say "$BIN/gh-review-watcher を入れました"

  # Releases before the window have none.
  [ ! -f "$from/gh-review-watcher-gui" ] || install_gui "$from"

  if [ "$WITH_TOOLS" = 1 ]; then
    has gh || install_gh
    has jq || install_jq
  fi

  if [ "$SERVICE" = 1 ]; then
    if command -v systemctl >/dev/null 2>&1; then
      "$BIN/gh-review-watcher" service install
    else
      say "systemd が無いので、自動では起動しません。gh-review-watcher daemon を自分で動かしてください"
    fi
  fi

  say
  has gh || say "- gh がありません。--with-tools を付けてもう一度実行すると入ります"
  has jq || say "- jq がありません（まとめと判定に使います）。--with-tools を付けてもう一度実行すると入ります"
  has claude || say "- まとめを作るには Claude Code が要ります: https://code.claude.com/docs/en/setup"
  if has gh && ! PATH="$PATH:$BIN" gh auth status >/dev/null 2>&1; then
    say "- GitHub にログインしてください: gh auth login"
  fi
  case ":$PATH:" in
  *":$BIN:"*) ;;
  *) say "- $BIN が PATH にありません。~/.bashrc に次の行を足してください: export PATH=\"$BIN:\$PATH\"" ;;
  esac
  say "アプリのメニューの「gh-review-watcher」か、端末の gh-review-watcher で一覧が開きます"
}

# Called last, so a download that breaks off runs nothing.
main "$@"
