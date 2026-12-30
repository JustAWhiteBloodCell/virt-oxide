# Troubleshooting

Start with the error itself. When an error is too long for the bar it
appears in, **Details** shows all of it and **Copy** puts it on the clipboard
for an issue.

## Connecting to a host

**"Permission denied" or a polkit password prompt on `qemu:///system`.**
Your user isn't in the `libvirt` group, or hasn't logged in again since
joining it. See [Preparing a host](Preparing-a-host#let-your-user-manage-vms).

**"Failed to connect socket" on this computer.** libvirt isn't running:
`sudo systemctl enable --now libvirtd`.

**A remote host fails to connect, or the test hangs.** virt-oxide can't
answer password or host-key prompts. Run the same thing in a terminal and fix
whatever it asks:

```sh
virsh -c qemu+ssh://you@server/system list
```

Load your key with `ssh-add` if it has a passphrase, and accept the host key
once with plain `ssh you@server`.

## Creating and starting VMs

**"Permission denied" on an ISO or disk image.** QEMU's user can't reach the
file, usually because it's in your home folder. Accept virt-oxide's offer to
grant access, or move the file into a storage pool. See
[Where to keep ISOs](Preparing-a-host#where-to-keep-isos).

**"Network 'default' is not active".** Start it:
`sudo virsh net-start default` (and `net-autostart` to keep it on).

**The OS wasn't detected.** Install `osinfo-db` on the host that holds the
ISO. On SSH hosts, ISOs are detected by file name, so a renamed ISO may not
be recognised; pick the settings by hand.

**Windows 11 says the PC doesn't meet the requirements.** It needs UEFI,
Secure Boot and TPM 2.0, which new VMs get when the ISO is detected as
Windows 11. They need `edk2-ovmf` (or `ovmf`) and `swtpm` on the host; see
[Preparing a host](Preparing-a-host#install-libvirt-and-qemu). bhyve hosts
have no TPM, so Windows 11's checks have to be bypassed there.

**The installer boots again after installing.** virt-oxide ejects the disc
when the install finishes. If you installed another way, remove the ISO in
**VM Settings > CD/DVD**, or move the disk first in **Boot order**.

## The console

**Black console, or "connecting" forever.** Check the VM has a VNC or SPICE
display; if not, its Summary page offers **Add a VNC display**. On remote
hosts the console uses `ssh -W`, so `ssh server` must work without a
prompt.

**SPICE won't connect.** virt-oxide's SPICE client doesn't do TLS-only ports
or OpenGL scanout (`gl enable='yes'`) yet. Turn off `gl` in the VM's
display, or switch it to VNC.

**The guest doesn't resize, or copy and paste doesn't work.** Check that
**View > Autofit Guest** is ticked for the VM. On SPICE, install and run
`spice-vdagent` in the guest (on Windows, the virtio-win guest tools), and
make sure **VM Settings > Guest integration** has the SPICE agent channel on.
On VNC, QEMU 6.0 and later pass the size on only to a display that can take
it, such as Virtio (virtio-gpu), and the guest's graphics driver has to
follow it. Otherwise, use **View > Stretch Guest** to scale the picture
instead.

**The pointer drifts or lags behind.** Turn on the USB tablet in
**VM Settings > Guest integration**.

**Some keys type the wrong character.** Keys are sent as a US layout. Set
the guest's keyboard layout to US for now.

## Networking

**A VM on a bhyve host's NAT network has an address but no internet.** pf
is off, or `/etc/pf.conf` doesn't include libvirt's anchors. The Virtual
Network Editor says which; the fix is in
[Networking on bhyve](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#networking-on-bhyve).

**A VM on a bridged network won't start.** Check the bridge exists on the
host. The Virtual Network Editor warns when it doesn't.

## Snapshots

**Going to an external snapshot fails with an error about an ISO.** On
libvirt 10.0, reverting a UEFI VM's snapshot puts an overlay next to any
inserted ISO. Eject the ISO first, or keep ISOs in a folder QEMU can write
to.

## Still stuck?

[Open an issue](https://github.com/justawhitebloodcell/virt-oxide/issues) with the copied error, your distribution, and
`virsh --version` and `qemu-system-x86_64 --version` on the host.
