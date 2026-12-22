#!/usr/bin/env bash
# Builds target/windows/virt-oxide-<version>-windows-x86_64.zip: the
# release .exe with libvirt and the DLLs it needs, in MSYS2's UCRT64
# environment (the one MSYS2 builds libvirt for):
#   pacman -S mingw-w64-ucrt-x86_64-{rust,libvirt,pkgconf} zip
# Run it from a UCRT64 shell.
set -euo pipefail
cd "$(dirname "$0")/../.."

prefix=${MINGW_PREFIX:-/ucrt64}
version=$(cargo metadata --no-deps --format-version 1 |
    sed -n 's/.*"name":"virt-oxide","version":"\([0-9]*\)\..*/\1/p')
cargo build --release --locked -p virt-oxide

name=virt-oxide-${version}-windows-x86_64
out=target/windows/$name
rm -rf target/windows
mkdir -p "$out"
cp target/release/virt-oxide.exe "$out/"

# Every DLL it loads from the environment, and theirs in turn.
ldd "$out/virt-oxide.exe" | awk -v p="$prefix/" 'index($3, p) == 1 { print $3 }' | sort -u |
    while read -r dll; do cp -n "$dll" "$out/"; done

(cd target/windows && zip -qr "$name.zip" "$name")
echo "built target/windows/$name.zip"
