#!/usr/bin/env bash
# Builds target/windows/virt-oxide-<version>-windows-x86_64.zip: the
# release .exe with libvirt and the DLLs it needs, from MSYS2's MINGW64
# environment (pacman -S mingw-w64-x86_64-libvirt mingw-w64-x86_64-gcc
# mingw-w64-x86_64-pkgconf). Run it from a MINGW64 shell.
set -euo pipefail
cd "$(dirname "$0")/../.."

target=x86_64-pc-windows-gnu
version=$(cargo metadata --no-deps --format-version 1 |
    sed -n 's/.*"name":"virt-oxide","version":"\([^"]*\)".*/\1/p')
cargo build --release --locked --target $target -p virt-oxide

name=virt-oxide-${version}-windows-x86_64
out=target/windows/$name
rm -rf target/windows
mkdir -p "$out"
cp target/$target/release/virt-oxide.exe "$out/"

# Every DLL it loads from MINGW64, and theirs in turn.
ldd "$out/virt-oxide.exe" | awk '$3 ~ /^\/mingw64\// { print $3 }' | sort -u |
    while read -r dll; do cp -n "$dll" "$out/"; done

(cd target/windows && zip -qr "$name.zip" "$name")
echo "built target/windows/$name.zip"
