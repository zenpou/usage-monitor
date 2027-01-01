#!/bin/sh
# Builds a universal "Usage Monitor.app" and zips it. Run on macOS from the repository root.
set -eu
version=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
export MACOSX_DEPLOYMENT_TARGET=11.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --release --locked --target "$target"
done

app="target/bundle/Usage Monitor.app"
rm -rf target/bundle
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" target/bundle/icon.iconset
lipo -create -output "$app/Contents/MacOS/usage-monitor" \
  target/aarch64-apple-darwin/release/usage-monitor \
  target/x86_64-apple-darwin/release/usage-monitor
for size in 16 32 128 256 512; do
  sips -z $size $size UsageMonitor.png --out "target/bundle/icon.iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z $double $double UsageMonitor.png --out "target/bundle/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns target/bundle/icon.iconset -o "$app/Contents/Resources/UsageMonitor.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>usage-monitor</string>
  <key>CFBundleIconFile</key><string>UsageMonitor</string>
  <key>CFBundleIdentifier</key><string>io.github.zenpou.usage-monitor</string>
  <key>CFBundleName</key><string>Usage Monitor</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
# Ad-hoc signature: required on Apple silicon, but not a notarized Developer ID.
codesign --force --sign - "$app"
codesign --verify --strict "$app"

mkdir target/bundle/zip
cp -R "$app" README.md LICENSE THIRD-PARTY-NOTICES.txt target/bundle/zip/
ditto -c -k --norsrc target/bundle/zip usage-monitor-macos-universal.zip
