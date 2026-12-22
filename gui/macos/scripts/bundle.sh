#!/usr/bin/env bash
# Build GhReviewWatcherBar.app (menu bar app) into gui/macos/build/.
# Notifications and "launch at login" need the bundle; `swift run` has none.
#
# The app also carries the daemon and the example scripts, so opening it is
# enough (the "daemon を動かす" toggle registers a launchd agent):
#   Contents/MacOS/gh-review-watcher                     the Rust binary
#   Contents/Library/LaunchAgents/<label>.plist          runs `gh-review-watcher daemon`
#   Contents/Resources/scripts/auto-review, ...          examples/scripts without .sh
#
#   gui/macos/scripts/bundle.sh            # release build
#   CONFIG=debug gui/macos/scripts/bundle.sh
#   DAEMON_BIN=/path/to/gh-review-watcher gui/macos/scripts/bundle.sh   # use a prebuilt binary
#   NO_DAEMON=1 gui/macos/scripts/bundle.sh                              # app only
#   UNIVERSAL=1 ...        # Apple Silicon + Intel (the release workflow)
#   SIGN_IDENTITY="Developer ID Application: ..." ...   # sign for distribution
#                          # (hardened runtime + timestamp); default is ad-hoc
set -euo pipefail

cd "$(dirname "$0")/.."
root="$(cd ../.. && pwd)"
config="${CONFIG:-release}"
name="GhReviewWatcherBar"
app="build/${name}.app"
agent_label="io.github.edv4h.gh-review-watcher.agent"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"

swift_flags=(-c "$config")
if [ "${UNIVERSAL:-0}" = 1 ]; then
  swift_flags+=(--arch arm64 --arch x86_64)
fi
swift build "${swift_flags[@]}" --product "$name"
bin="$(swift build "${swift_flags[@]}" --show-bin-path)/${name}"

daemon_bin=""
if [ "${NO_DAEMON:-0}" != 1 ]; then
  if [ -n "${DAEMON_BIN:-}" ]; then
    daemon_bin="$DAEMON_BIN"
  else
    if ! command -v cargo >/dev/null; then
      echo "cargo が見つかりません。mise なら: mise exec rust@stable -- $0（NO_DAEMON=1 でアプリだけ）" >&2
      exit 1
    fi
    cargo_flags=()
    [ "$config" = release ] && cargo_flags=(--release)
    (cd "$root" && cargo build ${cargo_flags[@]+"${cargo_flags[@]}"} --bin gh-review-watcher)
    daemon_bin="$root/target/$([ "$config" = release ] && echo release || echo debug)/gh-review-watcher"
  fi
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$bin" "$app/Contents/MacOS/$name"

mkdir -p "$app/Contents/Resources"
find "$root" -maxdepth 1 -name 'LICENSE*' -exec cp {} "$app/Contents/Resources/" \;

if [ -n "$daemon_bin" ]; then
  cp "$daemon_bin" "$app/Contents/MacOS/gh-review-watcher"

  scripts="$app/Contents/Resources/scripts"
  mkdir -p "$scripts"
  for f in "$root"/examples/scripts/*.sh; do
    cp "$f" "$scripts/$(basename "$f" .sh)"
  done
  cp "$root"/examples/scripts/*.jq "$root"/examples/scripts/auto-review-prompt.md "$scripts/"

  mkdir -p "$app/Contents/Library/LaunchAgents"
  cat > "$app/Contents/Library/LaunchAgents/${agent_label}.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>${agent_label}</string>
  <key>BundleProgram</key><string>Contents/MacOS/gh-review-watcher</string>
  <key>ProgramArguments</key>
  <array>
    <string>gh-review-watcher</string>
    <string>daemon</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <!-- read PATH from the login shell so hooks find gh / claude / jq -->
    <key>GHRW_LOGIN_PATH</key><string>1</string>
  </dict>
  <key>AssociatedBundleIdentifiers</key>
  <array><string>io.github.edv4h.gh-review-watcher.bar</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ProcessType</key><string>Background</string>
  <key>StandardOutPath</key><string>/tmp/gh-review-watcher-daemon.out.log</string>
  <key>StandardErrorPath</key><string>/tmp/gh-review-watcher-daemon.err.log</string>
</dict>
</plist>
PLIST
fi
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>io.github.edv4h.gh-review-watcher.bar</string>
  <key>CFBundleName</key><string>gh-review-watcher</string>
  <key>CFBundleDisplayName</key><string>gh-review-watcher</string>
  <key>CFBundleExecutable</key><string>${name}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST

# Ad-hoc signature so macOS lets it post notifications and register as a
# login item on this machine.
# Inner binary first, then the bundle.
if [ -n "${SIGN_IDENTITY:-}" ]; then
  sign=(codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY")
else
  sign=(codesign --force --sign -)
fi
if [ -n "$daemon_bin" ]; then
  "${sign[@]}" "$app/Contents/MacOS/gh-review-watcher"
fi
"${sign[@]}" "$app"
echo "$app"
