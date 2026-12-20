#!/usr/bin/env bash
# Build GhReviewWatcherBar.app (menu bar app) into gui/macos/build/.
# Notifications and "launch at login" need the bundle; `swift run` has none.
#
#   gui/macos/scripts/bundle.sh            # release build
#   CONFIG=debug gui/macos/scripts/bundle.sh
set -euo pipefail

cd "$(dirname "$0")/.."
config="${CONFIG:-release}"
name="GhReviewWatcherBar"
app="build/${name}.app"

swift build -c "$config" --product "$name"
bin="$(swift build -c "$config" --show-bin-path)/${name}"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$bin" "$app/Contents/MacOS/$name"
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
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST

# Ad-hoc signature so macOS lets it post notifications and register as a
# login item on this machine.
codesign --force --sign - "$app"
echo "$app"
