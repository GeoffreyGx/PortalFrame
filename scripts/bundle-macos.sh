#!/usr/bin/env bash
# Wrap the release binary in a PortalFrame.app (links against Homebrew's libgphoto2).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release
APP=dist/PortalFrame.app
rm -rf "$APP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/portalframe "$APP/Contents/MacOS/PortalFrame"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>PortalFrame</string>
  <key>CFBundleIdentifier</key><string>app.portalframe</string>
  <key>CFBundleExecutable</key><string>PortalFrame</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>PortalFrame connects to cameras over Wi-Fi (PTP/IP).</string>
</dict></plist>
PLIST
echo "Done: $APP"
