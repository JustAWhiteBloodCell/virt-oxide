# virt-oxide user guide

The [README](../README.md) gets you installed and running. This guide covers
each part of the app in detail. If you know VMware Workstation, most things
are where you'd expect them.

- [Hosts](#hosts)
- [The library and tabs](#the-library-and-tabs)
- [Power](#power)
- [The console](#the-console)
- [Creating a VM](#creating-a-vm)
- [VM Settings](#vm-settings)
- [Snapshots](#snapshots)
- [Cloning, renaming and deleting](#cloning-renaming-and-deleting)
- [Configuration history](#configuration-history)
- [Virtual Network Editor](#virtual-network-editor)
- [Virtual Storage Manager](#virtual-storage-manager)
- [Command palette and theme](#command-palette-and-theme)
- [bhyve hosts (FreeBSD)](#bhyve-hosts-freebsd)
- [Files virt-oxide keeps](#files-virt-oxide-keeps)

## Hosts

Add hosts with **+ Host** in the library or **Connect to a Host** on the Home
tab: pick this computer or a remote host over SSH, test the connection, and
connect. Remote hosts use your normal ssh setup (`~/.ssh/config`, ssh-agent,
known_hosts). There is no password prompt, so use keys or an agent.

Hosts can be reordered, removed and folded shut in the library, and
virt-oxide remembers all of that.

Each host has its own worker thread that owns the libvirt connection, so the
UI never blocks on a slow or dead host. The library follows power state live
through libvirt's lifecycle events, so a change made with `virsh` shows up at
once (with a slow poll as a backstop). SSH hosts use keepalives to notice when
they drop.

## The library and tabs

The library on the left lists every host and its VMs. Press F9 to hide or
show it, and drag its edge to resize it.

Opening a VM gives it a tab. A running VM's tab opens on its console; a
powered-off VM's tab opens on its Summary page, which shows its devices, a
live screenshot (refreshed every few seconds) while it runs, and graphs of its
CPU, memory, disk and network use over the last minute. Memory shows what the
guest uses when it has a balloon driver, otherwise what it has.

**Start with Host** (on the Summary page, or the VM menu) sets libvirt's
autostart.

To give a VM a window of its own, press the pop-out button in the toolbar (or
View > Open in New Window). The pop-out has the console with power,
Ctrl+Alt+Del and full screen buttons. Its tab stays in the main window and
points to it. Closing the pop-out, or Bring Back to Tab, returns the VM to its
tab.

virt-oxide remembers the window size, the open tabs and each pop-out's size
for the next start. **File > Minimize to Tray** hides the window to the
system tray, where supported.

The toolbar shows icons; hover one for what it does, or turn on
**View > Show Toolbar Labels** to see names beside them.

## Power

Power on, pause/resume, shut down (ACPI) and power off (pull the plug) work
from the toolbar, the Summary page, the VM menu and VMware's shortcuts. The VM
menu (or right-clicking a VM in the library) also restarts and resets.

## The console

The console speaks VNC and SPICE. VMs that virt-manager made, such as
Fedora's defaults, have only SPICE.

- Point at the console (or click in it, or press Ctrl+G) to send keyboard and
  mouse to the VM. Ctrl+Alt gives them back.
- The toolbar's Summary/Console button switches views.
- Ctrl+Alt+Insert sends Ctrl+Alt+Del to the guest. VM > Send Key has the
  other combinations, such as Ctrl+Alt+F1 to F12.
- Ctrl+Alt+Enter toggles full screen.

On this computer libvirt hands over the display directly. On `qemu+ssh://`
hosts the console runs through `ssh -W` to the VM's VNC or SPICE port, with
the same user, port and key as the host connection.

With **spice-vdagent** running in the guest, the guest resizes to fit the
console and text on the clipboard is shared both ways (host text is offered to
the guest when you click into the console).

Keys are sent as PC scancodes for a US layout.

A VM whose display is something else (or that has none) gets an **Add a VNC
display** button on its Summary page.

### Serial console

A running VM's serial console (VM > Serial Console) shows the guest's first
serial port as text. It's handy for servers without graphics, or when the
display won't come up. Click in it to type. Pick the menu item again, or the
toolbar's **Console** button, to go back to the display.

### Not supported yet

SPICE's TLS-only ports, OpenGL scanout (`gl enable='yes'`), audio and USB
redirection over SPICE.

## Creating a VM

**Create a New Virtual Machine** (Home tab, or Ctrl+N) follows VMware's
Typical path:

1. **Pick the installer ISO.** virt-oxide reads its volume ID and looks it up
   in libosinfo's osinfo-db (a built-in list of common installers when the
   host has none) to choose the defaults: UEFI where the OS supports it,
   Secure Boot and TPM 2.0 for Windows 11, virtio disk and network where the
   guest has drivers (SATA and e1000e for Windows), the guest agent channel,
   and the recommended memory, CPUs and disk size. **Browse…** lists the ISO
   images in the host's storage pools and works on SSH hosts too (ISOs there
   are detected by file name); **Browse Local…** opens a file picker on this
   computer.
2. **Name it**, and choose the host and storage pool.
3. **Disk**: set the size. Advanced options pick the bus and format.
4. **Network**: choose what the adapter joins.
5. **Finish** creates the disk image, defines the VM and powers it on into its
   console tab. Tick **Edit configuration before starting** to open VM
   Settings first; the VM starts after you save them.

When the installer finishes, the install disc is ejected and the VM boots
from its disk.

If an ISO lives somewhere QEMU can't read (such as your home folder),
virt-oxide offers to grant access.

### Existing disks and imports

The wizard can also:

- boot an **existing disk image** (qcow2, raw, vmdk, vdi, vhd/vhdx) in place;
- **import a VMware Workstation VM** from its `.vmx`. Name, CPUs, memory,
  firmware (BIOS or UEFI, Secure Boot), vTPM and network adapters carry over,
  and each VMDK is copied into the storage pool as qcow2 through libvirt. The
  VMware files are left alone;
- import an **OVF appliance** (`.ova`). The appliance is unpacked to a cache
  folder, its disks are converted into the pool, and the unpacked copy is
  removed afterwards.

## VM Settings

VM Settings (Ctrl+D) edits a VM against the host's real capabilities and saves
through the host's worker. Pages:

- **Memory** and **Processors.**
- **Firmware**: switch between BIOS and UEFI. virt-oxide takes a snapshot
  before the switch.
- **Boot order.**
- **Hard disks**: add (new qcow2 images are created in a storage pool) and
  remove.
- **CD/DVD**: add drives with an ISO; the same Browse… button as the wizard.
- **Network adapters** on NAT, a virtual network, a bridge or macvtap.
- **USB devices**: lists what's plugged into the host. Tick a device to pass
  it through. It's matched by vendor and product, so it follows the device to
  any port, and takes effect at the next power on. To plug a device into a
  running VM right away (and keep it in its definition), use the USB button
  in the toolbar.
- **Guest integration**: the USB tablet (it fixes a drifting pointer), the
  QEMU and SPICE agent channels, a virtio RNG and a sound card.
- **Shared folders**: share host folders with the guest over virtiofs or
  9p (pick which before Add). virtiofs is faster; virt-oxide turns on the
  shared memory it needs, and the host needs `virtiofsd`. 9p needs nothing
  on the host, is the only kind bhyve has, and suits older or non-Linux
  guests. Each folder shows its mount command, such as
  `mount -t virtiofs <tag> /mnt/<tag>` or
  `mount -t 9p -o trans=virtio,version=9p2000.L <tag> /mnt/<tag>`.
- **Display and GPU**, below.

### Display and GPU

Pick **Basic 2D**, **virgl** (OpenGL) or **Venus** (Vulkan; needs QEMU 9.2+,
host Vulkan drivers and Mesa 24.2+ in the guest). virt-oxide picks the host
GPU to render on, preferring an integrated GPU the VM doesn't take, and you
can pick another.

Under **PCI passthrough**, ticking a card passes it through with its other
functions (its HDMI audio) as managed hostdevs, so libvirt binds them to
vfio-pci at power on and gives them back afterwards. Host checks below say
whether the IOMMU is on, whether the card is alone in its IOMMU group (naming
whatever shares it), which driver holds it now, and when it is the host's
only GPU.

## Snapshots

The **Snapshot Manager** (toolbar, or Ctrl+M) draws a VM's snapshots as a tree
with "You are here", like VMware's. Take a snapshot (a running VM's memory is
saved too), go to any snapshot, or delete one (its data is merged into what
came after it) or a whole branch. Going to or deleting a snapshot asks first.

BIOS VMs get internal snapshots inside their qcow2 files. UEFI VMs, which QEMU
can't snapshot internally, get external ones: `<disk>.<snapshot>.qcow2`
overlays and a `.mem` file beside the disk, which libvirt 10 can revert and
merge back.

On libvirt 10.0, going to an external snapshot also puts an overlay next to an
inserted ISO, so keep ISOs in a folder QEMU can write to, or eject them first.

## Cloning, renaming and deleting

The VM menu (or right-clicking a VM in the library) renames, deletes and
clones VMs. A clone copies each hard disk image in its storage pool, shares
CD/DVD images, and gets its own UUID, MAC addresses and UEFI variables. If a
copy fails, it is cleaned up.

## Configuration history

**Configuration history** (on a VM's Summary) keeps every definition
virt-oxide saves for a VM: the one before and after each settings change,
snapshot revert or restore, plus changes made outside virt-oxide that it
notices on the next save.

Pick a version to see what restoring it would change as a line diff, then
**Restore This Version**. The restore is kept too, so it can be undone the same
way. A running VM picks it up at its next start.

History is on by default; the switch in the dialog turns it off for every VM.

## Virtual Network Editor

The **Virtual Network Editor** (Home) lists the host's libvirt networks like
VMware's: type, external and host connection, DHCP and subnet. Add, remove or
change one: NAT, Routed, Host-only, Bridged (onto a host bridge such as
`br0`) or Macvtap (straight onto a network card), its subnet, DHCP range and
reserved addresses, and whether it runs now and starts with the host.

Clashes (same name, bridge or overlapping subnet, a range outside the subnet)
are caught before saving. Reservations change live; any other change to a
running network restarts it, and the editor says so first, because libvirt
doesn't put running VMs back on a restarted network until they're powered off
and on. NAT and host-only networks need `dnsmasq` on the host.

## Virtual Storage Manager

The **Virtual Storage Manager** (Home) shows the host's storage pools and
their disk images, with the VMs that use each one, including the files a
snapshot keeps. From there you can:

- make a new disk (qcow2 or raw);
- expand one (this grows the disk, not the guest's partition);
- convert it to the other format (as a copy);
- compact it (rewrite it without its unused space, in place);
- delete it.

A disk that a running VM uses, or that a snapshot needs, is left alone, and the
reason is shown.

## Command palette and theme

The **command palette** (Ctrl+K, or the search box in the toolbar) finds any
VM on any connected host and any command: type a few letters, pick with the
arrows, Enter. With a VM open it offers that VM's power actions (only those its
state allows), Settings, Snapshot Manager and Configuration history.

It also switches between the dark and **light theme**.

## bhyve hosts (FreeBSD)

Pick **bhyve** in Connect to a Host for `bhyve:///system` or
`bhyve+ssh://user@host/system`.

New VMs get what libvirt's bhyve driver supports: UEFI (bhyve's own firmware,
no Secure Boot), raw disk images or zvols, a SATA CD/DVD, virtio or e1000 NICs
and the UEFI framebuffer over VNC, which the console reaches over TCP or
`ssh -W`. bhyve has no TPM (Windows 11 needs its checks bypassed), no pause
and no libvirt snapshots, so those tools are greyed out.

On the FreeBSD host:

```sh
pkg install libvirt bhyve-firmware
sysrc libvirtd_enable=YES kld_list+="vmm nmdm if_bridge pf"
# let your ssh user reach libvirt: in /usr/local/etc/libvirt/libvirtd.conf
#   unix_sock_group = "wheel"   and   unix_sock_rw_perms = "0770"
service libvirtd start
```

### Networking on bhyve

libvirt's NAT on FreeBSD is pf rules, which do nothing until pf is on and
`/etc/pf.conf` includes libvirt's anchors. Without them NAT guests get an
address and reach the host, but not the internet. As root:

```sh
cat >> /etc/pf.conf <<'PF'
nat-anchor "libvirt/*"
anchor "libvirt/*"
pass all
PF
sysrc pf_enable=YES
service pf start
```

Put the anchors before your own rules, and leave out `pass all` if you
have a ruleset. (libvirt's docs write `libvirt\*`, which pf takes as a
literal anchor name; use `libvirt/*`.) The Virtual Network Editor checks
this and says what's missing.

For bridged networking, make a bridge with your wired card in it:

```sh
sysrc cloned_interfaces+="bridge0" ifconfig_bridge0="addm em0 up"
```

The editor and VM Settings list the host's cards and bridges (read with
`ifconfig` over the same ssh connection, as bhyve has no libvirt API for
them). FreeBSD has no macvtap, so that mode and the Direct adapter aren't
offered. NAT, routed, host-only, bridged and user-mode adapters all work.

## Files virt-oxide keeps

All of these are plain text or plain files you can edit or delete.

| Path | What's in it |
| --- | --- |
| `~/.config/virt-oxide/hosts` | Saved hosts, one libvirt URI per line. |
| `~/.config/virt-oxide/settings` | Preferences, such as `theme = light` and `xml-history = off`. |
| `~/.local/share/virt-oxide/xml-history/` | Configuration history: 100 versions per VM, found by UUID so renames keep their history. |
