#!/usr/bin/env bash
# Assembles Braceray.app from a built binary and ad-hoc signs it (no Apple account needed).
# Usage: packaging/macos/make-app.sh <path/to/braceray binary> <version> <output dir>
set -euo pipefail
bin="$1"; version="$2"; out="$3"
root="$(cd "$(dirname "$0")/../.." && pwd)"
app="$out/Braceray.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/braceray"
chmod +x "$app/Contents/MacOS/braceray"
sed "s/__VERSION__/$version/g" "$root/packaging/macos/Info.plist" > "$app/Contents/Info.plist"
cp "$root/crates/braceray-app/assets/icon/braceray.icns" "$app/Contents/Resources/Braceray.icns"
plutil -lint "$app/Contents/Info.plist" >/dev/null
codesign --force --deep --sign - "$app"
echo "$app"
