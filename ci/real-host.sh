#!/bin/sh
# Makes this machine a virtualization host the way people run them, for the
# real-host tests: libvirt with KVM, UEFI firmware (with the distro's SEV
# and Secure Boot builds), a TPM emulator, the default NAT network, and
# storage pools of each kind people put VMs on: a folder, ZFS and LVM.
#
#   ci/real-host.sh setup     # as root; prints the pools it made
#   ci/real-host.sh libs BIN… # as root: installs the libraries BIN… lack
#   ci/real-host.sh guest     # as root: a small Linux guest (Ubuntu's cloud
#                             # kernel and initrd) in /var/lib/libvirt/boot
#
# CI runs it on Ubuntu runners and inside a Fedora VM (.github/workflows/
# ci.yml, "real-host" jobs). The pools are on sparse loop files, so they
# take no real space until written.
set -eu

pools=default

have() { command -v "$1" >/dev/null 2>&1; }

install() {
    if have apt-get; then
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -q
        # Packages only some releases split out: SPICE for QEMU, and the
        # LVM storage driver (part of the storage driver before 26.04).
        optional=
        for p in qemu-system-modules-spice libvirt-daemon-driver-storage-logical; do
            apt-cache show "$p" >/dev/null 2>&1 && optional="$optional $p"
        done
        # qemu-system-arm and its UEFI build: what an aarch64 host has,
        # emulated, for the aarch64 real-stack test.
        # shellcheck disable=SC2086
        apt-get install -y -q --no-install-recommends \
            libvirt-daemon-system libvirt-clients qemu-system-x86 qemu-utils ovmf \
            qemu-system-arm qemu-efi-aarch64 \
            swtpm swtpm-tools dnsmasq-base lvm2 \
            zfsutils-linux libvirt-daemon-driver-storage-zfs $optional
    else
        dnf install -y -q --setopt=install_weak_deps=False \
            libvirt-daemon-kvm libvirt-daemon-driver-storage-logical \
            libvirt-daemon-driver-nodedev libvirt-client \
            qemu-kvm edk2-ovmf swtpm swtpm-tools lvm2 \
            qemu-system-aarch64 edk2-aarch64
    fi
}

start_libvirt() {
    [ -e /dev/kvm ] && chmod 666 /dev/kvm || echo "no KVM: QEMU emulates"
    if systemctl list-unit-files virtqemud.socket >/dev/null 2>&1 &&
        systemctl list-unit-files virtqemud.socket | grep -q virtqemud; then
        for d in virtqemud virtstoraged virtnetworkd virtnodedevd virtlogd; do
            systemctl start "$d.socket" 2>/dev/null || true
        done
    fi
    systemctl start libvirtd 2>/dev/null || true
    sleep 1
    virsh -c qemu:///system version
}

loop() { # <file> <size>: a loop device on a sparse file
    truncate -s "$2" "$1"
    losetup -f --show "$1"
}

default_pool() {
    virsh pool-info default >/dev/null 2>&1 ||
        virsh pool-define-as default dir --target /var/lib/libvirt/images
    virsh pool-build default 2>/dev/null || true
    virsh pool-start default 2>/dev/null || true
    virsh net-start default 2>/dev/null || true
}

zfs_pool() {
    have zpool && modprobe zfs 2>/dev/null || {
        echo "no ZFS here"
        return 0
    }
    zpool create -f votank "$(loop /var/tmp/votank.img 200G)"
    virsh pool-define-as votank zfs --source-name votank
    virsh pool-start votank
    pools="$pools,votank"
}

lvm_pool() {
    have vgcreate || return 0
    vgcreate vovg "$(loop /var/tmp/vovg.img 200G)"
    virsh pool-define-as vovg logical --source-name vovg --target /dev/vovg
    virsh pool-start vovg
    pools="$pools,vovg"
}

case "${1:-}" in
setup)
    install
    start_libvirt
    export LIBVIRT_DEFAULT_URI=qemu:///system
    default_pool
    zfs_pool
    lvm_pool
    chmod 666 /var/run/libvirt/libvirt-sock 2>/dev/null || true
    virsh pool-list --all
    ls /usr/share/qemu/firmware/
    if have aa-status; then aa-status --enabled && echo "AppArmor: enforcing"; fi
    if have getenforce; then echo "SELinux: $(getenforce)"; fi
    echo "VO_REAL_POOLS=$pools"
    ;;
guest)
    # Boots to the initrd's shell with no disk, and drives a USB tablet.
    dir=/var/lib/libvirt/boot
    mkdir -p "$dir"
    base=https://cloud-images.ubuntu.com/noble/current/unpacked/noble-server-cloudimg-amd64
    curl -sSfL -o "$dir/vmlinuz" "$base-vmlinuz-generic"
    curl -sSfL -o "$dir/initrd" "$base-initrd-generic"
    chmod 644 "$dir/vmlinuz" "$dir/initrd"
    ls -l "$dir"
    ;;
libs)
    shift
    # Test binaries built on another distro: whatever shared library they
    # don't find here, by file name (dnf finds the package from that).
    missing=$(for b in "$@"; do ldd "$b"; done | awk '/not found/ { print $1 }' | sort -u)
    for lib in $missing; do
        dnf install -y -q --setopt=install_weak_deps=False "*/$lib"
    done
    for b in "$@"; do
        if ldd "$b" | grep 'not found'; then exit 1; fi
    done
    ;;
*)
    echo "usage: $0 setup | guest | libs BIN..." >&2
    exit 2
    ;;
esac
