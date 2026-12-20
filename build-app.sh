#!/bin/sh
# Builds a universal Twofold.app (with Unison inside) and Twofold-<version>.zip in dist/.
#   SIGN_ID="Developer ID Application: ..."  sign for distribution (default: ad-hoc)
#   NOTARY_PROFILE=name                      also notarize and staple (xcrun notarytool store-credentials name)
set -e
cd "$(dirname "$0")"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
UNISON_VERSION=2.54.0
APP=dist/Twofold.app

for t in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --release --target "$t"
done

# Unison's own macOS builds; they link only libSystem, so they run from inside the bundle.
U=target/unison-$UNISON_VERSION
for a in arm64 x86-64; do
  if [ ! -f "$U/$a/bin/unison" ]; then
    mkdir -p "$U/$a"
    curl -fsSL "https://github.com/bcpierce00/unison/releases/download/v$UNISON_VERSION/unison-$UNISON_VERSION-macos-$a.tar.gz" |
      tar -xz -C "$U/$a" --strip-components 1
  fi
done

rm -rf dist && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/twofold" \
  target/aarch64-apple-darwin/release/twofold target/x86_64-apple-darwin/release/twofold
lipo -create -output "$APP/Contents/MacOS/unison" "$U/arm64/bin/unison" "$U/x86-64/bin/unison"
cp "$U/arm64/LICENSE" "$APP/Contents/Resources/unison-LICENSE.txt"
cp LICENSE "$APP/Contents/Resources/LICENSE.txt"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Twofold</string>
  <key>CFBundleDisplayName</key><string>Twofold</string>
  <key>CFBundleIdentifier</key><string>com.sethhorsley.twofold</string>
  <key>CFBundleExecutable</key><string>twofold</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST

ZIP="dist/Twofold-$VERSION.zip"
if [ -n "$SIGN_ID" ]; then
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$APP/Contents/MacOS/unison"
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$APP"
else
  codesign --force --sign - "$APP/Contents/MacOS/unison"
  codesign --force --sign - "$APP"
fi
ditto -c -k --keepParent "$APP" "$ZIP"
if [ -n "$NOTARY_PROFILE" ]; then
  xcrun notarytool submit "$ZIP" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$APP"
  rm "$ZIP" && ditto -c -k --keepParent "$APP" "$ZIP" # re-zip with the stapled ticket
fi
shasum -a 256 "$ZIP"
