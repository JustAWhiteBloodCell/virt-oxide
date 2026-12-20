# virt-oxide

A libvirt manager in Rust that feels like VMware Workstation: library of hosts
and VMs on the left, a tab per VM, and settings that do the plumbing for you
(BIOS to UEFI, GPU passthrough, render nodes) instead of sending you to XML.

Status: **Power features, in progress** (Daily driver and Creation done). Each host has its own worker thread
that owns the libvirt connection, so the UI never blocks on libvirt. Opening a
VM tab reads its real definition, the library follows power state live
(libvirt lifecycle events, so `virsh` changes show up at once, with a slow
poll as a backstop; SSH hosts use keepalives to notice when they drop), and
power on, pause/resume, shut down
and power off work from the toolbar, the Summary page and VMware's shortcuts.
A running VM's tab opens on its live console, over VNC or SPICE (VMs that
virt-manager made, such as Fedora's defaults, have only SPICE). Click in it or press
Ctrl+G to send keyboard and mouse to the VM; Ctrl+Alt gives them back. The
toolbar's Summary/Console button switches views, and Ctrl+Alt+Del (or
Ctrl+Alt+Insert) sends that to the guest. On this computer libvirt hands over
the display directly; on `qemu+ssh://` hosts the console runs through
`ssh -W` to the VM's VNC or SPICE port, with the same user, port and key as
the host connection (keys or an agent: there is no password prompt). The
SPICE client draws the screen, video streams and the guest cursor, and sends
keys as PC scancodes for a US layout. With spice-vdagent running in the
guest it also tells the guest its screen layout and shares text on the
clipboard both ways (host text is offered to the guest when you click into
the console). SPICE's TLS-only ports, OpenGL scanout (`gl enable='yes'`),
audio and USB redirection are not supported yet. A VM whose display is something else (or that has none) gets
an "Add a VNC display" button on its Summary page.

Running VMs show a live screenshot on their Summary page, refreshed every few
seconds, over local and SSH connections alike. VM Settings (Ctrl+D) edits memory, processors and firmware against the host's
real capabilities, takes a snapshot before a firmware switch, and saves
through the host's worker. It also adds and removes hard disks (new qcow2
images are created in a storage pool), CD/DVD drives with an ISO, and network
adapters on NAT, a virtual network, a bridge or macvtap.

**Create a New Virtual Machine** (Home tab, or Ctrl+N) follows VMware's
Typical path: pick the installer ISO, and virt-oxide reads its volume ID and
looks it up in libosinfo's osinfo-db (a built-in list of common installers
when the host has none) to pick the defaults: UEFI where the OS supports it,
Secure Boot and TPM 2.0 for Windows 11, virtio disk and network where the
guest has drivers (SATA and e1000e for Windows), the guest agent channel, and
the recommended memory, CPUs and disk size. Name it, choose the host and
storage pool, set the disk size, and Finish creates the disk image, defines
the VM and powers it on into its console tab. Browse… opens the host's
storage pools and lists their ISO images, like virt-manager's volume
browser, and works on SSH hosts too; Browse Local… falls back to a file
picker on this computer. ISOs on SSH hosts are detected by file name. The
CD/DVD page in VM settings has the same Browse… button.

The wizard can also boot an **existing disk image** (qcow2, raw, vmdk, vdi,
vhd/vhdx) in place, or **import a VMware Workstation VM** from its `.vmx`:
name, CPUs, memory, firmware (BIOS or UEFI, Secure Boot), vTPM and network
adapters carry over, and each VMDK is copied into the storage pool as qcow2
through libvirt (the VMware files are left alone). OVF appliances (`.ova`)
work the same way: the appliance is unpacked to a cache folder, its disks are
converted into the pool, and the unpacked copy is removed afterwards.

The VM menu (or right-clicking a VM in the library) also restarts, resets,
renames, deletes and **clones** VMs. A clone copies each hard disk image in
its storage pool, shares CD/DVD images, and gets its own UUID, MAC
addresses and UEFI variables. If a copy fails, it is cleaned up. **Start with
Host** (also on the Summary page) sets libvirt's autostart.

VM Settings has a **USB devices** page that lists what's plugged into the
host. Tick a device to pass it through. It's matched by vendor and product,
so it follows the device to any port. The change takes effect at the next
power on. To plug a device into a running VM right away (and keep it in
its definition), use the USB button in the toolbar.

**Guest integration** (VM Settings) adds or removes the USB tablet (it
fixes a drifting pointer), the QEMU and SPICE agent channels, a virtio RNG
and a sound card.

**Shared folders** (VM Settings) share host folders with the guest over
virtiofs. virt-oxide turns on the shared memory virtiofs needs. Mount a
folder in a Linux guest with `mount -t virtiofs <tag> /mnt/<tag>`.

A running VM's **serial console** (toolbar terminal button, or View >
Serial Console) shows the guest's first serial port as text. It's handy for
servers without graphics, or when the display won't come up. Click in it
to type.

A running VM's Summary page graphs its CPU, memory, disk and network use
over the last minute, read from libvirt every second. Memory shows what the
guest uses when it has a balloon driver, otherwise what it has.

The **Snapshot Manager** (toolbar, or Ctrl+M) draws a VM's snapshots as a
tree with "You are here", like VMware's. Take a snapshot (a running VM's
memory is saved too), go to any snapshot, or delete one (its data is merged
into what came after it) or a whole branch. Going to or deleting a snapshot
asks first. BIOS VMs get internal snapshots inside their qcow2 files; UEFI VMs,
which QEMU can't snapshot internally, get external ones: `<disk>.<snapshot>.qcow2`
overlays and a `.mem` file beside the disk, which libvirt 10 can revert and
merge back. On libvirt 10.0, going to an external snapshot also puts an overlay
next to an inserted ISO, so keep ISOs in a folder QEMU can write to, or eject
them first.

**Display and GPU** in VM Settings turns on 3D acceleration and passes
GPUs through. Pick Basic 2D, virgl (OpenGL) or Venus (Vulkan, needs QEMU 9.2+,
host Vulkan drivers and Mesa 24.2+ in the guest). virt-oxide picks the host
GPU to render on, preferring an integrated GPU the VM doesn't take, and you can
pick another. Under PCI passthrough, ticking a card passes it through with its
other functions (its HDMI audio) as managed hostdevs, so libvirt binds them to
vfio-pci at power on and gives them back afterwards. Host checks below say
whether the IOMMU is on, whether the card is alone in its IOMMU group (naming
whatever shares it), which driver holds it now, and when it is the host's only
GPU.

The **command palette** (Ctrl+K, or the search box in the toolbar) finds any
VM on any connected host and any command: type a few letters, pick with the
arrows, Enter. With a VM open it offers that VM's power actions (only those its
state allows), Settings, Snapshot Manager and Configuration history. It also
switches between the dark and **light theme**; the choice is remembered as
`theme = light` in `~/.config/virt-oxide/settings`.

**Configuration history** (on a VM's Summary) keeps every definition
virt-oxide saves for a VM: the one before and after each settings change,
snapshot revert or restore, plus changes made outside virt-oxide that it
notices on the next save. Pick a version to see what restoring it would change
as a line diff, then Restore This Version; the restore is kept too, so it can
be undone the same way. A running VM picks it up at its next start. Versions
live on this computer in `~/.local/share/virt-oxide/xml-history/` (100 per VM,
found by UUID so renames keep their history). It is on by default; the switch
in the dialog turns it off for every VM and is remembered as
`xml-history = off` in `~/.config/virt-oxide/settings`.

The **Virtual Network Editor** (Home) lists the host's libvirt networks like
VMware's: type, external and host connection, DHCP and subnet. Add, remove
or change one: NAT, Routed, Host-only, Bridged (onto a host bridge such as
`br0`) or Macvtap (straight onto a network card), its subnet, DHCP range and
reserved addresses, and whether it runs now and starts with the host. Clashes
(same name, bridge or overlapping subnet, a range outside the subnet) are
caught before saving. Reservations change live; any other change to a
running network restarts it, and the editor says so first, because libvirt
doesn't put running VMs back on a restarted network until they're powered
off and on. NAT and host-only networks need `dnsmasq` on the host.

The **Virtual Storage Manager** (Home) shows the host's storage pools and
their disk images, with the VMs that use each one, including the files a
snapshot keeps. From there: make a new disk (qcow2 or raw), expand one,
convert it to the other format (as a copy), compact it (rewrite it without
its unused space, in place), or delete it. A disk that a running VM uses,
or that a snapshot needs, is left alone, and the reason is shown. Expanding
grows the disk, not the guest's partition.

**bhyve hosts** (FreeBSD) connect the same way: pick bhyve in Connect to a
Host for `bhyve:///system` or `bhyve+ssh://user@host/system`. New VMs get what
libvirt's bhyve driver supports: UEFI (bhyve's own firmware, no Secure Boot),
raw disk images or zvols, a SATA CD/DVD, virtio or e1000 NICs and the UEFI
framebuffer over VNC, which the console reaches over TCP or `ssh -W`. bhyve
has no TPM (Windows 11 needs its checks bypassed), no pause and no libvirt
snapshots, so those tools are greyed out. On the FreeBSD host:

```sh
pkg install libvirt bhyve-firmware
sysrc libvirtd_enable=YES kld_list+="vmm nmdm if_bridge pf"
# let your ssh user reach libvirt: in /usr/local/etc/libvirt/libvirtd.conf
#   unix_sock_group = "wheel"   and   unix_sock_rw_perms = "0770"
service libvirtd start
```

## Build and run

Needs Rust 1.100+ (pinned in `rust-toolchain.toml`) and, on Debian/Ubuntu:

```sh
sudo apt install libvirt-dev pkg-config clang libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev libvulkan-dev mesa-vulkan-drivers libfontconfig-dev
```

```sh
cargo run -p virt-oxide                         # your saved hosts (qemu:///system the first time)
cargo run -p virt-oxide -- --demo               # in-memory demo hosts from the mockups
cargo run -p virt-oxide -- --uri qemu+ssh://you@homelab/system   # just these, nothing saved
```

### Fedora package

`packaging/rpm/build.sh` builds an RPM from the checked-in tree, with every
crate vendored so `rpmbuild` itself needs no network (the same sources work
on Copr; `build.sh --srpm` makes just the source RPM). It needs `git`,
`rpm-build` and the spec's build dependencies:

```sh
sudo dnf install git rpm-build dnf-plugins-core
sudo dnf builddep packaging/rpm/virt-oxide.spec
packaging/rpm/build.sh
sudo dnf install target/rpm/RPMS/x86_64/virt-oxide-*.rpm
```

If Fedora's Rust is older than 1.100, the script builds with rustup's 1.100
instead. The package installs `virt-oxide` with a desktop entry, icon and
AppStream metadata, and recommends libvirt's KVM daemon and default network.
CI builds the RPM on every push (the `fedora-rpm` artifact).

Add hosts with **+ Host** in the library or **Connect to a Host** on the Home
tab: pick this computer or a remote host over SSH, test the connection, and
connect. Saved hosts live in `~/.config/virt-oxide/hosts`, one libvirt URI per
line, so you can also edit that file by hand. Remote hosts use your normal ssh
setup (`~/.ssh/config`, ssh-agent, known_hosts).

| Shortcut | Action |
| --- | --- |
| Ctrl+N | New virtual machine |
| Ctrl+B | Power on |
| Ctrl+D | VM Settings |
| Ctrl+M | Snapshot Manager |
| Ctrl+E | Shut down (ACPI) |
| Ctrl+Alt+E | Power off (pull the plug) |
| Ctrl+Shift+P | Pause / resume |
| Ctrl+W | Close tab |
| Ctrl+G | Send input to the VM console |
| Ctrl+Alt | Release input from the console |
| Ctrl+Alt+Insert | Send Ctrl+Alt+Del to the VM |
| Ctrl+Alt+Enter | Full screen console (and back) |
| Ctrl+K | Command palette |
| Ctrl+Q | Quit |
| F9 | Show or hide the library (drag its edge to resize) |

To give a VM a window of its own, press the pop-out button in the toolbar
(or View > Open in New Window). The pop-out has the console with power,
Ctrl+Alt+Del and full screen buttons. Its tab stays in the main window and
points to it. Closing the pop-out, or Bring Back to Tab, returns the VM to
its tab.

The toolbar shows icons; hover one for what it does, or turn on
**View > Show Toolbar Labels** to see names beside them.

## Crates

| Crate | Purpose |
| --- | --- |
| `vo-model` | Typed, lossless view over domain XML. Unknown settings survive a round trip. |
| `vo-core` | View models and change planners (BIOS to UEFI, Summary rows, Library). No GUI. |
| `vo-libvirt` | `Hypervisor` trait, libvirt backend (`virt` crate) and an in-memory fake. |
| `vo-snap` | Screenshot tests for GPUI views. |
| `vo-vnc` | Small VNC (RFB 3.8) client for VM consoles, plus a fake VNC desktop for tests and demo mode. |
| `vo-spice` | Small SPICE client for VM consoles (wire types and image codecs from the Apache-2.0 `shakenfist-spice-*` crates), plus a fake SPICE server for tests. |
| `vo-ui` | GPUI views. |
| `virt-oxide` | The binary. |

## Tests: TDD and mockup-driven development

```sh
cargo test --workspace
```

- Logic is tested with plain unit tests and [insta](https://insta.rs) snapshots.
- `vo-libvirt`'s contract test runs against both the fake and libvirt's
  built-in `test:///default` driver (no daemon, no root).
- Every view has screenshot tests in `crates/vo-ui/tests/`. They render with
  GPUI's headless renderer on Mesa's lavapipe (software Vulkan), so they need no
  display or GPU and give the same pixels on every machine.

Adding a screen:

1. Pick an artboard from the mockups and write its state as a fixture.
2. Write a screenshot test with `vo_snap::assert_snapshot!`. It fails with
   "no approved snapshot" and writes `<name>.new.png`.
3. Build the view until the `.new.png` matches the mockup.
4. Accept it with `UPDATE_SNAPSHOTS=1 cargo test -p vo-ui` and commit the PNG.

When a view changes by accident, the test fails and writes `<name>.new.png`
and `<name>.diff.png` (changed pixels in red) next to the baseline.

## Licence

GPL-3.0-or-later. Bundled fonts (Inter, JetBrains Mono) are under the SIL Open
Font License; see `assets/fonts/`. Toolbar icons are from
[Lucide](https://lucide.dev), under the ISC license; see `assets/icons/`.
