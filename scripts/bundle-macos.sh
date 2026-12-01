#!/usr/bin/env bash
# Build a self-contained, code-signed PortalFrame.app (Apple Silicon or Intel,
# matching the machine and Homebrew it's built on).
#
#   ./scripts/bundle-macos.sh                 # signs with your "Developer ID Application" certificate
#   SIGN_IDENTITY="Apple Development: …" ./scripts/bundle-macos.sh
#   SIGN_IDENTITY=- ./scripts/bundle-macos.sh # ad-hoc (local use only)
#
# Needs: brew install libgphoto2, Xcode command line tools (codesign, iconutil).
# Run ./scripts/build-libgphoto2.sh first to ship the patched libgphoto2 (Canon EOS level).
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The patched libgphoto2 (scripts/build-libgphoto2.sh) when built, else Homebrew's.
# cargo build links the same one (build.rs), so the app and its drivers match.
if [[ -d target/libgphoto2/lib/libgphoto2 ]]; then
  GP_PREFIX=$PWD/target/libgphoto2
  echo "Bundling patched libgphoto2 from $GP_PREFIX"
else
  GP_PREFIX=$(brew --prefix libgphoto2)
fi
if [[ -z "${SIGN_IDENTITY:-}" ]]; then
  SIGN_IDENTITY=$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)
  SIGN_IDENTITY=${SIGN_IDENTITY:--}
fi

cargo build --release
APP=dist/PortalFrame.app
rm -rf "$APP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks"
cp target/release/portalframe "$APP/Contents/MacOS/PortalFrame"

# App icon: render the macOS-template icon at every size, pack it into AppIcon.icns
TMP=$(mktemp -d)
target/release/portalframe --export-icon "$TMP/AppIcon.iconset" >/dev/null
iconutil -c icns "$TMP/AppIcon.iconset" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$TMP"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>PortalFrame</string>
  <key>CFBundleDisplayName</key><string>PortalFrame</string>
  <key>CFBundleIdentifier</key><string>app.portalframe</string>
  <key>CFBundleExecutable</key><string>PortalFrame</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.photography</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>PortalFrame connects to cameras over Wi-Fi (PTP/IP).</string>
</dict></plist>
PLIST

# Copy libgphoto2, its drivers and all their libraries into the app
python3 scripts/macos_bundle_libs.py "$APP" "$GP_PREFIX"

# Sign inside-out: drivers and libraries first, the app last. Hardened runtime +
# secure timestamp are what Apple's notarization requires.
echo "Signing with: $SIGN_IDENTITY"
SIGN=(codesign --force --sign "$SIGN_IDENTITY")
[[ "$SIGN_IDENTITY" != "-" ]] && SIGN+=(--options runtime --timestamp)
find "$APP/Contents/Frameworks" "$APP/Contents/Resources" -type f \( -name "*.dylib" -o -name "*.so" \) -print0 |
  xargs -0 "${SIGN[@]}"
"${SIGN[@]}" "$APP"

codesign --verify --deep --strict "$APP"
echo "Done: $APP (signed, verified)"
