#!/bin/sh
# The Mac app (docs/adr/0064), signed for this Mac only: mac/out/Yonder.app.
# --install: into ~/Applications.
set -eu
cd "$(dirname "$0")"
app=out/Yonder.app
rm -rf out
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" out/icon.iconset
swiftc -O -o "$app/Contents/MacOS/Yonder" main.swift
for size in 16 32 128 256 512; do
  sips -z $size $size ../app/icon.png --out out/icon.iconset/icon_${size}x${size}.png >/dev/null
  sips -z $((size * 2)) $((size * 2)) ../app/icon.png --out out/icon.iconset/icon_${size}x${size}@2x.png >/dev/null
done
iconutil -c icns -o "$app/Contents/Resources/icon.icns" out/icon.iconset
rm -r out/icon.iconset
cat > "$app/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>dev.yonder.mac</string>
  <key>CFBundleName</key><string>Yonder</string>
  <key>CFBundleExecutable</key><string>Yonder</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <!-- The page is http, on the tailnet (docs/adr/0040). -->
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoadsInWebContent</key><true/></dict>
</dict></plist>
P
codesign --force --sign - "$app"
if [ "${1:-}" = --install ]; then
  mkdir -p "$HOME/Applications"
  rm -rf "$HOME/Applications/Yonder.app"
  cp -R "$app" "$HOME/Applications/Yonder.app"
fi
echo "$app"
