#!/usr/bin/env bash
# Builds target/macos/virt-oxide.app (release) and a zip of it.
# Needs Homebrew's libvirt (`brew install libvirt pkg-config`); the app
# links it from there, so users install it the same way.
set -euo pipefail
cd "$(dirname "$0")/../.."

version=$(cargo metadata --no-deps --format-version 1 |
    sed -n 's/.*"name":"virt-oxide","version":"\([0-9]*\)\..*/\1/p')
cargo build --release --locked -p virt-oxide

out=target/macos
app=$out/virt-oxide.app
rm -rf "$out"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/virt-oxide "$app/Contents/MacOS/virt-oxide"

# The icon, from the same SVG as Linux's, when the tools to draw it are here.
svg=packaging/io.github.justawhitebloodcell.VirtOxide.svg
if command -v rsvg-convert >/dev/null && command -v iconutil >/dev/null; then
    set_dir=$out/icon.iconset
    mkdir -p "$set_dir"
    for s in 16 32 128 256 512; do
        rsvg-convert -w $s -h $s "$svg" -o "$set_dir/icon_${s}x${s}.png"
        rsvg-convert -w $((s * 2)) -h $((s * 2)) "$svg" -o "$set_dir/icon_${s}x${s}@2x.png"
    done
    iconutil -c icns "$set_dir" -o "$app/Contents/Resources/virt-oxide.icns"
    rm -rf "$set_dir"
fi

cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>virt-oxide</string>
    <key>CFBundleDisplayName</key><string>virt-oxide</string>
    <key>CFBundleIdentifier</key><string>io.github.justawhitebloodcell.VirtOxide</string>
    <key>CFBundleVersion</key><string>${version}</string>
    <key>CFBundleShortVersionString</key><string>${version}</string>
    <key>CFBundleExecutable</key><string>virt-oxide</string>
    <key>CFBundleIconFile</key><string>virt-oxide</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# An ad-hoc signature over the whole bundle. Without it a downloaded copy is
# called "damaged" instead of just coming from an unknown developer.
codesign --force --sign - "$app"
codesign --verify --strict "$app"

(cd "$out" && ditto -c -k --keepParent virt-oxide.app "virt-oxide-${version}-macos-$(uname -m).zip")
echo "built $app"
