#!/bin/sh
# Builds target/appimage/virt-oxide-<version>-x86_64.AppImage from a
# release build. linuxdeploy copies in the shared libraries the binary
# needs (libvirt's client library among them) so it runs on distros that
# don't ship them; graphics drivers and glibc come from the host.
#
#   packaging/appimage/build.sh [--skip-build]
set -eu
cd "$(dirname "$0")/../.."
ID=io.github.justawhitebloodcell.VirtOxide
VERSION=$(sed -n 's/^version = "\([0-9]*\)\..*/\1/p' Cargo.toml | head -n1)
OUT=target/appimage
APPDIR=$OUT/AppDir
TOOLS=$OUT/tools

if [ "${1:-}" != --skip-build ]; then
    cargo build --release --locked -p virt-oxide
fi

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps" "$APPDIR/usr/share/metainfo" "$TOOLS"
install -m755 target/release/virt-oxide "$APPDIR/usr/bin/virt-oxide"
install -m644 "packaging/$ID.desktop" "$APPDIR/usr/share/applications/$ID.desktop"
install -m644 "packaging/$ID.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/$ID.svg"
install -Dm644 "packaging/$ID-symbolic.svg" "$APPDIR/usr/share/icons/hicolor/symbolic/apps/$ID-symbolic.svg"
install -m644 "packaging/$ID.metainfo.xml" "$APPDIR/usr/share/metainfo/$ID.appdata.xml"

LINUXDEPLOY=$TOOLS/linuxdeploy-x86_64.AppImage
if [ ! -x "$LINUXDEPLOY" ]; then
    curl -fsSL -o "$LINUXDEPLOY" \
        https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
    chmod +x "$LINUXDEPLOY"
fi

# No FUSE in containers and CI: the tool unpacks itself instead.
export APPIMAGE_EXTRACT_AND_RUN=1
# appstreamcli checks the metainfo URLs online; a private repo or an offline
# build fails that check even though the file itself is fine.
export NO_APPSTREAM=1
export VERSION LDAI_OUTPUT="$OUT/virt-oxide-$VERSION-x86_64.AppImage"
"$LINUXDEPLOY" --appdir "$APPDIR" \
    --desktop-file "$APPDIR/usr/share/applications/$ID.desktop" \
    --icon-file "$APPDIR/usr/share/icons/hicolor/scalable/apps/$ID.svg" \
    --output appimage
echo "$LDAI_OUTPUT"
