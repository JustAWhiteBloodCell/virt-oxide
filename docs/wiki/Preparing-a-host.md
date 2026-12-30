# Preparing a host

virt-oxide drives libvirt; it doesn't install it. This page gets a Linux
machine ready to run VMs, either the computer you sit at or a server you reach
over SSH. For FreeBSD, see [bhyve hosts](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#bhyve-hosts-freebsd) in the guide.

## Check the CPU can do it

```sh
ls -l /dev/kvm
```

If it's missing, turn on virtualization (Intel VT-x or AMD-V, sometimes called
"SVM") in the machine's firmware settings.

## Install libvirt and QEMU

Fedora:

```sh
sudo dnf install @virtualization edk2-ovmf swtpm osinfo-db virtiofsd
sudo systemctl enable --now libvirtd
```

Debian and Ubuntu:

```sh
sudo apt install qemu-system-x86 libvirt-daemon-system ovmf swtpm swtpm-tools \
  osinfo-db virtiofsd
```

On an aarch64 (ARM) host, install `edk2-aarch64` instead of `edk2-ovmf` on
Fedora, and `qemu-system-arm qemu-efi-aarch64` instead of `qemu-system-x86
ovmf` on Debian and Ubuntu. New VMs there are aarch64 VMs, which boot with
UEFI only.

What each extra package is for:

| Package | Needed for |
| --- | --- |
| `edk2-ovmf` / `ovmf` (`edk2-aarch64` / `qemu-efi-aarch64` on ARM) | UEFI and Secure Boot, which new VMs get by default for OSes that support them |
| `swtpm` | TPM 2.0, which Windows 11 needs |
| `osinfo-db` | Detecting the OS from its ISO (virt-oxide falls back to a short built-in list without it) |
| `virtiofsd` | Shared folders over virtiofs (9p needs nothing) |

## Let your user manage VMs

```sh
sudo usermod -aG libvirt $USER
```

Log out and back in for the group to apply. Without it, connecting to
`qemu:///system` asks for a password through polkit or fails.

## Turn on the default network

New VMs join libvirt's `default` NAT network unless you pick another. Some
distributions leave it off:

```sh
sudo virsh net-autostart default
sudo virsh net-start default
```

The [Virtual Network Editor](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#virtual-network-editor) can do the same once
virt-oxide is running, and make bridged, host-only and other networks. NAT and
host-only networks need `dnsmasq`, which the packages above pull in.

## Where to keep ISOs

Under `qemu:///system`, QEMU runs as its own user (`qemu` on Fedora,
`libvirt-qemu` on Debian), which can't read inside your home folder. Either:

- keep ISOs in a storage pool, such as `/var/lib/libvirt/images`, where
  **Browse…** in the wizard lists them (on remote hosts too); or
- pick them from anywhere with **Browse Local…**. If QEMU can't reach the
  file, virt-oxide offers to let QEMU's user pass through the folders on the
  way (search permission only, with an ACL, as virt-manager does) or to copy
  the image into a pool.

## Remote hosts over SSH

Do the steps above on the server, then from the computer running virt-oxide:

1. Set up key login, and load the key into your agent if it has a passphrase.
   virt-oxide never asks for a password.

   ```sh
   ssh-copy-id you@server
   ```

2. Check libvirt answers over SSH:

   ```sh
   virsh -c qemu+ssh://you@server/system list --all
   ```

3. In virt-oxide, press **+ Host**, pick the remote host, **Test**, then
   connect.

Host aliases, ports and keys in `~/.ssh/config` are used, both for libvirt
and for the console, which runs through `ssh -W` to the VM's display port.
So if `ssh server` works without a prompt, virt-oxide will too.
