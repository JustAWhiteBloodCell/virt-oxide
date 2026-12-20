#!/bin/sh
# Builds the virt-oxide RPM (and source RPM) from this checkout.
#
#   packaging/rpm/build.sh           # binary and source RPMs
#   packaging/rpm/build.sh --srpm    # source RPM only, e.g. for Copr
#
# Anything after that goes to rpmbuild, e.g. --define 'dist .fc45'.
#
# Needs git, cargo and rpmbuild (dnf install rpm-build). Output lands in
# target/rpm/. If the system's Rust is older than the spec asks for, the
# toolchain from rust-toolchain.toml is used and that BuildRequires is
# skipped.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
spec=packaging/rpm/virt-oxide.spec
version=$(sed -n 's/^Version: *//p' "$spec")
out=$root/target/rpm
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"/SOURCES

mode=-ba
if [ "${1:-}" = "--srpm" ]; then
    mode=-bs
    shift
fi

# Cargo vendors the crates, and builds them for a binary RPM.
extra=
need=$(sed -n 's/^BuildRequires: *rust >= *//p' "$spec")
have=$(cd /tmp && rustc --version 2>/dev/null | cut -d' ' -f2)
if [ "$(printf '%s\n%s\n' "$need" "${have:-0}" | sort -V | head -n1)" != "$need" ]; then
    echo "System Rust ${have:-(none)} is older than $need: using rustup's $need instead." >&2
    rustup=$(command -v rustup || echo "$HOME/.cargo/bin/rustup")
    "$rustup" toolchain install "$need" --profile minimal >/dev/null
    PATH="$(dirname "$("$rustup" which --toolchain "$need" cargo)"):$PATH"
    export PATH
    [ "$mode" = -ba ] && extra=--nodeps
fi

# Source: the committed tree (uncommitted changes are left out).
git archive --format=tar.gz --prefix="virt-oxide-$version/" -o "$out/SOURCES/virt-oxide-$version.tar.gz" HEAD

# Vendored crates, unpacked over the source tree as vendor/.
cargo vendor --locked --versioned-dirs "$work/vendor" >/dev/null
tar -C "$work" -czf "$out/SOURCES/virt-oxide-$version-vendor.tar.gz" vendor

rpmbuild $mode $extra "$@" \
    --define "_topdir $out" \
    --define "_sourcedir $out/SOURCES" \
    "$spec"
find "$out/RPMS" "$out/SRPMS" -name '*.rpm' 2>/dev/null
