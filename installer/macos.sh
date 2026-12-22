#!/bin/sh
# Kta macOS installer: a Kta.app bundle in a DMG, built by .github/workflows/macos.yml.
# Keep the bundle id and version in step with Cargo.toml.
# shortcut: host arch only (no universal binary), ad-hoc signed — add lipo/universal
# and a Developer ID identity when distributing to other people's Macs.
set -eu

cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' Cargo.toml | head -n1)
APP=target/release/Kta.app
DMG="target/release/kta-$VERSION-macos-$(uname -m).dmg"

# KTA_SKIP_BUILD=1 reuses an existing release binary (CI/tests).
if [ "${KTA_SKIP_BUILD:-0}" != 1 ]; then
    cargo build --release
fi
test -x target/release/kta

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/kta "$APP/Contents/MacOS/kta"
# The bundled XML renderer (Python + lxml + XSLT data in one binary), built by
# installer/build_itax_helper.py in CI, so no Python is needed on the user's Mac.
test -x target/release/itax-transform || {
    echo "missing target/release/itax-transform — run: python3 installer/build_itax_helper.py" >&2
    exit 1
}
cp target/release/itax-transform "$APP/Contents/MacOS/itax-transform"
cp assets/kta.icns "$APP/Contents/Resources/kta.icns"

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key><string>Kta</string>
	<key>CFBundleDisplayName</key><string>Kta</string>
	<key>CFBundleIdentifier</key><string>com.kta.app</string>
	<key>CFBundleExecutable</key><string>kta</string>
	<key>CFBundleIconFile</key><string>kta</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>$VERSION</string>
	<key>CFBundleVersion</key><string>$VERSION</string>
	<key>LSMinimumSystemVersion</key><string>12.0</string>
	<key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

plutil -lint "$APP/Contents/Info.plist" >/dev/null
codesign --force --deep --sign - "$APP"

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/Kta.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname Kta -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null

test -x "$APP/Contents/MacOS/kta" && test -s "$DMG"
codesign --verify "$APP"
echo "$APP"
echo "$DMG"
