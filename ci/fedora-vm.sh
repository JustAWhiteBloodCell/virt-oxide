#!/bin/sh
# A Fedora VM on a CI runner (nested KVM), for testing on Fedora's libvirt
# with SELinux enforcing.
#
#   ci/fedora-vm.sh boot          # download Fedora Cloud, boot it, wait for ssh
#   ci/fedora-vm.sh copy          # this checkout (no target/) to the same path in the VM
#   ci/fedora-vm.sh run "command" # run a command there, as the user "ci"
set -eu
cd "$(dirname "$0")/.."
work=${FEDORA_VM_DIR:-$HOME/fedora-vm}
releases="${FEDORA_RELEASES:-44 43}"

ssh_() {
    ssh -i "$work/key" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o ConnectTimeout=5 -o LogLevel=ERROR -p 2222 ci@127.0.0.1 "$@"
}

boot() {
    mkdir -p "$work"
    for r in $releases; do
        base=https://download.fedoraproject.org/pub/fedora/linux/releases/$r/Cloud/x86_64/images/
        image=$(curl -sfL "$base" | grep -o "Fedora-Cloud-Base-Generic-$r[^\"<>]*x86_64.qcow2" | head -n1) || true
        [ -n "$image" ] && break
    done
    [ -n "$image" ] || {
        echo "no Fedora Cloud image found for $releases" >&2
        exit 1
    }
    echo "Fedora: $image"
    curl -sSfL -o "$work/disk.qcow2" "$base$image"
    qemu-img resize "$work/disk.qcow2" 60G
    rm -f "$work/key" "$work/key.pub"
    ssh-keygen -q -t ed25519 -N '' -f "$work/key"
    printf '#cloud-config\nusers:\n  - name: ci\n    sudo: ALL=(ALL) NOPASSWD:ALL\n    ssh_authorized_keys: ["%s"]\npackages: [rsync]\n' \
        "$(cat "$work/key.pub")" >"$work/user-data"
    cloud-localds "$work/seed.img" "$work/user-data"
    sudo chmod 666 /dev/kvm
    qemu-system-x86_64 -enable-kvm -cpu host -smp "$(nproc)" -m 10G \
        -drive file="$work/disk.qcow2",if=virtio -drive file="$work/seed.img",if=virtio,format=raw \
        -nic user,model=virtio,hostfwd=tcp::2222-:22 -display none -daemonize
    i=0
    until ssh_ true 2>/dev/null; do
        i=$((i + 1))
        [ $i -lt 100 ] || {
            echo "Fedora never answered ssh" >&2
            exit 1
        }
        sleep 3
    done
    # cloud-init installs rsync after ssh is up.
    ssh_ 'cloud-init status --wait >/dev/null 2>&1 || true; cat /etc/fedora-release; getenforce'
}

copy() {
    here=$(pwd)
    ssh_ "sudo mkdir -p '$here' && sudo chown ci '$here'"
    rsync -a --exclude /target -e "ssh -i $work/key -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -p 2222" \
        ./ "ci@127.0.0.1:$here/"
}

case "${1:-}" in
boot) boot ;;
copy) copy ;;
run)
    shift
    ssh_ "$@"
    ;;
*)
    echo "usage: $0 boot | copy | run \"command\"" >&2
    exit 2
    ;;
esac
