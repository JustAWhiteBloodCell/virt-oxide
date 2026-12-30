# virt-oxide user guide

The [README](../README.md) gets you installed and running. This guide covers
each part of the app in detail. If you know VMware Workstation, most things
are where you'd expect them.

The numbers in the screenshots match the numbered lists under them.

- [The main window](#the-main-window)
- [Hosts](#hosts)
- [The library and tabs](#the-library-and-tabs)
- [Power](#power)
- [The console](#the-console)
- [Creating a VM](#creating-a-vm)
- [VM Settings](#vm-settings)
- [Snapshots](#snapshots)
- [Cloning and deleting](#cloning-and-deleting)
- [Configuration history](#configuration-history)
- [Virtual Network Editor](#virtual-network-editor)
- [Virtual Storage Manager](#virtual-storage-manager)
- [Command palette and theme](#command-palette-and-theme)
- [Preferences](#preferences)
- [bhyve hosts (FreeBSD)](#bhyve-hosts-freebsd)
- [Files virt-oxide keeps](#files-virt-oxide-keeps)
- [The screenshots](#the-screenshots)

## The main window

![The main window, numbered 1 to 10](images/main_window.png)

1. **Menu bar**: File, Edit, View, VM, Tabs and Help, as in VMware.
2. **Toolbar**: power, snapshots, USB and pop-out for the open VM. Hover a
   button for its name.
3. **Search**: finds any VM, host or command (Ctrl+K). See
   [Command palette](#command-palette-and-theme).
4. **+ Host** adds a host to the library.
5. **The library**: every host and its VMs. Click a VM to open it.
6. **Tabs**: one per open VM, beside Home.
7. **Power on** the VM.
8. **Edit virtual machine settings** (Ctrl+D).
9. **Configuration history**: every definition saved for this VM.
10. **Start when the host boots** (libvirt's autostart).

### Home

![The Home tab, numbered 1 to 6](images/home.png)

1. **Create a New Virtual Machine** (Ctrl+N).
2. **Open a Virtual Machine**: import a VMware `.vmx` (Ctrl+O).
3. **Virtual Network Editor**.
4. **Virtual Storage Manager**.
5. **Connect to a Host**.
6. **Connection Manager**.

## Hosts

Add hosts with **+ Host** in the library or **Connect to a Host** on the Home
tab: pick this computer or a remote host over SSH, test the connection, and
connect. Remote hosts use your normal ssh setup (`~/.ssh/config`, ssh-agent,
known_hosts). There is no password prompt, so use keys or an agent.

Hosts can be reordered, removed and folded shut in the library, and
virt-oxide remembers all of that. Right-click a host in the library to
Connect or Disconnect it, tick Connect at Start, move it up or down, or
remove it.

![The Connection Manager, numbered 1 to 3](images/connection_manager.png)

The **Connection Manager** (Home) lists the saved hosts. This computer
connects when virt-oxide starts; remote hosts wait until you connect them,
so an unreachable one never holds anything up.

1. **Connect** a host now (or click it in the library). A connected host
   has **Disconnect** here instead, which closes its tabs and leaves it
   waiting to be connected again.
2. **Connect at start**: connect this host whenever virt-oxide starts.
3. **Add Connection…** opens Connect to a Host.

If a host's connection drops, or it can't be reached, virt-oxide says so
once in the status bar and keeps trying it: after a second, then waiting
twice as long each time, up to a minute. Its VM tabs stay open and say the
connection was lost; once the host is back, they show the VMs again and
reopen running VMs' consoles. **Reconnect** tries at once, and
**Disconnect** stops trying.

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
tab. Bring Back to Tab opens the main window again if it was closed to the
tray.

Right-click a VM tab for Open in New Window (or Bring Back to Tab), Close Tab,
Close Other Tabs, and Close Tabs to the Left or Right. Home always stays.

virt-oxide remembers the window size, the open tabs and each pop-out's size
for the next start. **File > Minimize to Tray** hides the window to the
system tray, where supported.

**Edit > Preferences > Workspace** sets when the tray icon shows (always, or
only while the window is closed) and what closing the window does (keep
running in the tray, or quit virt-oxide). Starting virt-oxide again while it
runs shows its window instead of opening a second one; `--uri` and `--demo`
still open a window of their own.

The toolbar shows icons; hover one for what it does, or turn on
**View > Show Toolbar Labels** to see names beside them.

## Power

Power on, pause/resume, shut down (ACPI) and power off (pull the plug) work
from the toolbar, the Summary page, the VM menu and VMware's shortcuts. The VM
menu (or right-clicking a VM in the library) also restarts and resets.

![The VM menu, numbered 1 to 5](images/vm_menu.png)

1. **Restart Guest** asks the guest to reboot; **Reset** is the reset button.
2. **Send Key**: Ctrl+Alt+F1 to F12 and other combinations.
3. **Type Text…** types text into the guest as key presses.
4. **Serial Console** (greyed out when the VM has no serial port).
5. **Settings…**, then Snapshot Manager and Configuration History. Clone,
   Save to Folder and Delete need the VM powered off.

## The console

The console speaks VNC and SPICE. VMs that virt-manager made, such as
Fedora's defaults, have only SPICE.

![A running VM's console, numbered 1 to 6](images/console.png)

1. **Shut down** (ACPI), beside power on, pause and power off.
2. **Summary**: switch to the VM's Summary page and back.
3. **Ctrl+Alt+Del** (or Ctrl+Alt+Insert).
4. **Full screen** (Ctrl+Alt+Enter).
5. **Pop out** into a window of its own.
6. **The console**: click in it, or type with the pointer over it, to type into the VM.

- Click in the console (or press Ctrl+G) to send keyboard and mouse to the VM.
  Typing with the pointer over the console does the same, and the key you
  typed reaches the VM, shortcuts such as Ctrl+W included (VMware's "grab on
  key press"). Ctrl+Alt gives them back. With a tablet pointer (a USB tablet, or VNC)
  the pointer is never held: it moves in and out freely, and the keyboard
  stays with the VM until you press Ctrl+Alt, click outside the VM or switch
  to another window. (Preferences > Input can make moving the pointer out
  give the keyboard back instead.) Preferences > Input can also hide your
  pointer over a VM with a tablet pointer while it has input, so only the
  guest's pointer shows; it comes back as soon as you move out of the VM's
  screen or take input back. The status bar says what the
  VM has right now: the keyboard, or mouse and keyboard, and Super and Alt+Tab
  while Edit > Send System Keys to the VM is on.
- The toolbar's Summary/Console button switches views. Double-clicking the
  live screenshot on the Summary page opens the console too.
- Ctrl+Alt+Insert sends Ctrl+Alt+Del to the guest. VM > Send Key has the
  other combinations, such as Ctrl+Alt+F1 to F12.
- Ctrl+Alt+Enter toggles full screen. In full screen, Ctrl+Alt+Right and
  Ctrl+Alt+Left switch to the next and previous open tab of a powered-on VM
  showing its console.
- Ctrl+Tab and Ctrl+Shift+Tab move to the next and previous tab, Home
  included. While the VM has input they go to the VM instead.

On this computer libvirt hands over the display directly. On `qemu+ssh://`
hosts the console runs through `ssh -W` to the VM's VNC or SPICE port, with
the same user, port and key as the host connection.

With **spice-vdagent** running in the guest, text on the clipboard is shared
both ways (host text is offered to the guest when you click into the
console). To keep a VM's clipboard to itself, untick **Share the clipboard**
under Guest integration in VM Settings.

The View menu sets how the console fits the guest's screen, and each VM keeps
its own choices:

- **Autofit Guest** (on to start with) asks the guest for a screen the
  console's size whenever the console changes size. A SPICE guest needs
  spice-vdagent. On VNC, QEMU 6.0 and later pass the size on to a display
  that can take it, such as Virtio (virtio-gpu), and the guest's graphics
  driver decides whether to follow. With it off, **Fit Guest Now** asks
  once.
- **Stretch Guest** scales the picture without changing the guest's
  resolution: **Keep Aspect Ratio** fills the console as far as the screen's
  shape allows, **Free Stretch** fills all of it, and **Off** shows the
  guest's pixels one to one, shrinking only a screen bigger than the console.
- **Sharp Pixels** grows the picture by whole numbers only, with no
  smoothing, so text mode, BIOS and old guests' screens stay crisp. What's
  left of the console stays black. A screen bigger than the console still
  shrinks smoothly.

Autofit Guest and Fit Guest Now are greyed out while the guest can't be
asked for a size. Scaling runs on the GPU. For Sharp Pixels, each guest
pixel is copied before upload, so the GPU draws the copies one to one.

Keys are sent as PC scancodes for a US layout.

A VM whose display is something else (or that has none) gets an **Add a VNC
display** button on its Summary page.

### Serial console

A running VM's serial console (VM > Serial Console) shows the guest's first
serial port as text. It's handy for servers without graphics, or when the
display won't come up. Click in it to type. Pick the menu item again, or the
toolbar's **Console** button, to go back to the display.

### Sound

A SPICE console plays the guest's sound on this computer when the VM has a
sound card (Guest integration in VM Settings).

### Not supported yet

SPICE's TLS-only ports and USB redirection, sound over VNC, the guest's
microphone, and zero-copy OpenGL scanout (`gl enable='yes'`). VMs set up
with SPICE OpenGL are offered a switch to off-screen 3D, which the console
can show.

## Creating a VM

**Create a New Virtual Machine** (Home tab, or Ctrl+N) follows VMware's
Typical path:

![The New Virtual Machine wizard, numbered 1 to 7](images/new_vm.png)

1. **Installer disc image (ISO)**.
2. **Browse…** the host's storage pools for ISOs.
3. **Existing disk image**, to boot a disk you already have.
4. **Import a VMware VM or appliance** (`.vmx`, `.ova`, `.ovf`).
5. **What was detected** from the ISO, and the defaults that follow.
6. **Help** explains the step you're on.
7. **Next** step.

The steps:

1. **Pick the installer ISO.** virt-oxide reads its volume ID and looks it up
   in libosinfo's osinfo-db (a built-in list of common installers when the
   host has none) to choose the defaults: UEFI where the OS supports it,
   Secure Boot and TPM 2.0 for Windows 11, virtio disk and network where the
   guest has drivers (SATA and e1000e for Windows), the guest agent channel,
   and the recommended memory, CPUs and disk size. **Browse…** lists the ISO
   images in the host's storage pools and works on SSH hosts too (ISOs there
   are detected by file name); **Browse Local…** opens a file picker on this
   computer. To choose the guest OS yourself, pick one of the common ones,
   or **Other** to pick its type (Windows, Linux, BSD or Other) and then any
   version osinfo-db has, with a search box. **Not listed** gives generic
   defaults.
2. **Name it**, and choose the host and storage pool.
3. **Disk**: set the size. Advanced options pick the bus and format.
4. **Network**: choose what the adapter joins. Tick **Use for new VMs on
   this host** to make it the host's default network.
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
- import an **OVF appliance**: an `.ova`, or an `.ovf` with its files beside
  it, from VMware, VirtualBox, vSphere or an appliance vendor. Its disks are
  checked against the package's manifest (`.mf`) when it has one, unpacked
  (and uncompressed, if the exporter gzipped them) to a cache folder,
  converted into the pool, and the unpacked copy is removed afterwards. Name,
  CPUs, memory, firmware (VirtualBox's EFI setting too), guest OS and network
  adapters carry over.

### Exporting to OVF

File > Export to OVF… saves the open powered-off VM as an OVF package, as
VMware Workstation does. Name the file `something.ova` for one file (the
default) or `something.ovf` for a descriptor with its disks and manifest
beside it. The package has an OVF 1.0 descriptor that VMware Workstation,
vSphere and VirtualBox import, each hard disk as a stream-optimized `.vmdk`,
and a SHA-256 manifest. CPUs, memory, firmware (UEFI and Secure Boot), the
guest OS and network adapters go with it; virtio adapters are written as
vmxnet3 for Linux guests and e1000e for others, which a re-import into
virt-oxide turns back into virtio. Disks are SATA in the package.

The disks are converted with `qemu-img`, which must be installed on the
computer running virt-oxide (it comes with QEMU, in the `qemu-utils` or
`qemu-img` package). Disks virt-oxide can't read itself, such as those on a
remote host, are downloaded through libvirt first. A disk with snapshots
layered on it can only be exported from the computer that has it.

## VM Settings

VM Settings (Ctrl+D) edits a VM against the host's real capabilities and saves
through the host's worker.

![VM Settings on the Display and GPU page, numbered 1 to 9](images/settings.png)

1. **The hardware list**: click a device for its page. Each row shows its
   current setting.
2. **Firmware**: BIOS or UEFI.
3. **Display protocol**: VNC or SPICE.
4. **Video card**: the VM's graphics adapter, or None.
5. **Virtual display**: Basic 2D, virgl or Venus.
6. **PCI passthrough**: tick a card to pass it through.
7. **Help** explains the page that's open.
8. **XML** edits the VM's libvirt XML directly.
9. **OK** saves.

On a running VM, OK also changes it at once where libvirt can: CD/DVD media,
USB devices, disks (VirtIO or SCSI) and network adapters added or removed, a
network adapter's connection, the clipboard, and less memory. The rest waits
for its next power on. With **Color code
hotpluggable settings** ticked in Preferences > Workspace, a running VM's
settings are tinted orange if they change it at once and blue if they wait.

Pages:

- **Name**: rename the VM. libvirt renames only a powered-off VM; its disk
  images keep their file names.
- **Memory** and **Processors.**
- **Firmware**: switch between BIOS and UEFI. virt-oxide takes a snapshot
  before the switch.
- **Boot order.**
- **Hard disks**: add (new qcow2 images are created in a storage pool, raw
  block devices on ZFS and LVM) and remove. Change a disk's image by typing
  its path or with Browse… (the host's own pools, also on a remote host), its
  type (file or block device) and its format (qcow2 or raw). These change
  how the VM opens the image, never what's in it: the page shows the format
  libvirt reads in the image and won't save one that doesn't match, and
  qcow2 isn't offered for a block device. To really change a format, use
  Convert in the Storage Manager, which makes a copy.
- **CD/DVD**: add drives with an ISO; the same Browse… button as the wizard.
- **Network adapters** on NAT, a virtual network, a bridge or macvtap.
- **USB devices**: lists what's plugged into the host, and keeps up as
  devices are plugged in and pulled out. Tick a device to pass it through.
  It's matched by vendor and product, so it follows the device to any port.
  On a running VM, OK plugs it in or unplugs it at once as well.
- **Guest integration**: the USB tablet (it fixes a drifting pointer), the
  QEMU and SPICE agent channels, a virtio RNG and a sound card. **Share the
  clipboard** (VMware's *Enable copy and paste*) stops copy and paste between
  host and guest when unticked: at once in virt-oxide's console, and from the
  next power on in any other SPICE viewer.
- **Shared folders**: share host folders with the guest over virtiofs or
  9p (pick which before Add). A folder is mounted by its name, which is the
  folder's own unless you type one beside the path; Rename on its row
  changes it later. virtiofs is faster; virt-oxide turns on the
  shared memory it needs (the Memory page's Shared memory box, held on
  while a virtiofs folder is there; a VM made elsewhere without it is put
  right when its Settings open), and the host needs `virtiofsd`. 9p needs nothing
  on the host, is the only kind bhyve has, and suits older or non-Linux
  guests. Each folder shows its mount command, such as
  `mount -t virtiofs <tag> /mnt/<tag>` or
  `mount -t 9p -o trans=virtio,version=9p2000.L <tag> /mnt/<tag>`.
- **Display and GPU**, below.

### Display and GPU

**Display protocol** picks how the console reaches the VM's screen: **VNC**
or **SPICE** (SPICE adds clipboard sharing, sound and SPICE OpenGL). Only
what the host's QEMU was built with can be picked; the page says when one is
missing. The display keeps where it listens, and the change takes effect at
the next power on. Moving to VNC removes what only SPICE carries (the SPICE
agent channel, USB redirection, SPICE audio), as QEMU won't start a VM that
has them without a SPICE display.

**Video card** is the VM's graphics adapter: Virtio, QXL, VGA, Bochs, ramfb
or None, as the host's QEMU offers them. 3D needs Virtio, so another card
turns 3D off. With **None** the VM has no screen: its console is the serial
console, which opens by itself in its place (and the Summary says so, with
**Add a video card**).

Pick **Basic 2D**, **virgl** (OpenGL) or **Venus** (Vulkan; needs QEMU 9.2+,
host Vulkan drivers and Mesa 24.2+ in the guest). virt-oxide picks the host
GPU to render on, preferring an integrated GPU the VM doesn't take, and you
can pick another.

> **Venus lowers the VM's security, for now.** To start Venus's render
> server, the VM's QEMU runs with libvirt's seccomp sandbox loosened
> (`spawn` and `elevateprivileges` allowed; see Set Up 3D Acceleration
> below), and the render server runs the host's GPU driver on what the guest
> sends it. Don't use Venus for security research or with guests you don't
> trust: use Basic 2D there. Why the sandbox matters and exactly what Venus
> gives up: [Venus and the QEMU sandbox](https://github.com/justawhitebloodcell/virt-oxide/wiki/Venus-and-the-QEMU-sandbox)
> on the wiki. Settings and Set Up 3D say the same where Venus is turned on,
> with a **Why This Matters** button to that page.

Under **PCI passthrough**, ticking a card passes it through with its other
functions (its HDMI audio) as managed hostdevs, so libvirt binds them to
vfio-pci at power on and gives them back afterwards. Host checks below say
whether the IOMMU is on, whether the card is alone in its IOMMU group (naming
whatever shares it), which driver holds it now, and when it is the host's
only GPU.

### Set Up 3D Acceleration

Out of the box most distributions can't run Venus under libvirt, and some
can't run virgl either. **Set Up 3D on Host…** under the host checks (also
Edit > Set Up 3D Acceleration…, and it opens by itself when a VM's 3D stops
it powering on) checks the host and fixes what it can, in three steps:
Check, Review (the commands, which run as root through a password prompt, or
`sudo` over ssh for a remote host; Copy Commands to run them yourself) and
Done (the host read again). **Help** opens the wiki's
[Set Up 3D Acceleration](https://github.com/justawhitebloodcell/virt-oxide/wiki/Set-Up-3D-Acceleration)
page, which also covers running it by hand when sudo on a remote host wants
a password. It sees to:

- QEMU's OpenGL display devices (`virtio-vga-gl`), a package of their own
  (`qemu-device-display-*-gl` on Fedora, `qemu-system-modules-opengl` on
  Debian and Ubuntu). Without them libvirt gives a 3D VM a 2D `virtio-vga`,
  and QEMU refuses Venus ("Property 'virtio-vga.venus' not found").
- Venus in QEMU (9.2+), virglrenderer's render server and a Vulkan driver.
- The GPU's render node for QEMU's user (it joins the `render` group).
- libvirt's seccomp sandbox is left on. Its `spawn=deny` and
  `elevateprivileges=deny` rules would stop QEMU starting the render
  server (QEMU counts the `setpgid` it makes as elevating privileges), so setup installs a small wrapper,
  `/usr/local/libexec/virt-oxide/usr/bin/qemu-system-x86_64` (one for each
  QEMU on the host), that runs the real QEMU with libvirt's arguments. A
  Venus VM runs QEMU through it and sets
  `<qemu:env name='VIRT_OXIDE_SANDBOX_SPAWN' value='allow'/>`; for that VM
  alone the wrapper turns those two in libvirt's `-sandbox` to `allow`,
  and every other rule (`obsolete`, `resourcecontrol` and QEMU's defaults)
  stays. The host's setting isn't
  changed and other VMs aren't affected (libvirt marks Venus VMs tainted for
  using `qemu:commandline`). Switching Venus off puts the VM back on the
  real QEMU.
- SELinux: a module (`virt_oxide_qemu`) letting `svirt_t` give the render
  server its own process group (`setpgid`), labelling the wrapper as QEMU
  (`qemu_exec_t`) and letting it run the real QEMU.
- AppArmor: rules in libvirt's QEMU profile for the wrapper, the render
  server, Vulkan drivers and `/dev/dri` (`abstractions/libvirt-qemu.d/virt-oxide-venus`).

## Snapshots

![The Snapshot Manager, numbered 1 to 5](images/snapshot_manager.png)

1. **The snapshot tree**. Click a snapshot to select it.
2. **You are here**: the state the VM is in now.
3. **Go To** the selected snapshot.
4. **Take Snapshot…**
5. **Delete** the selected snapshot (or **Delete with children**).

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

## Cloning and deleting

The VM menu (or right-clicking a VM in the library) clones and deletes
VMs. A clone copies each hard disk image in its storage pool, shares
CD/DVD images, and gets its own UUID, MAC addresses and UEFI variables. If a
copy fails, it is cleaned up.

Delete asks which disk images go with the VM. A ZFS volume that has ZFS
snapshots can't be deleted (libvirt won't destroy them with it), so it is
shown unticked and kept, and the button reads Delete Anyway: the VM goes,
that volume and its snapshots stay.

## Saving a VM to a folder

VM > Save to Folder… copies the open powered-off VM to a folder you pick, such
as a backup drive. It makes a folder named after the VM there (a new one each
time, so an earlier save is never overwritten) holding its settings (`.xml`),
its hard disks in their own formats, and its UEFI variables. The VM itself
stays where it is.

To bring it back, on this computer or another one, use File > Open… and pick
the `.xml` in that folder. virt-oxide copies the disks into this computer's
storage pool and leaves the folder alone. The VM keeps its UUID and MAC
addresses, unless the VM it was saved from is still there: then it opens as a
copy, with its own.

Not saved: snapshots (you get the VM as it is now), CD/DVD images, and a
virtual TPM's contents, so a Windows VM with BitLocker asks for its recovery
key. If the UEFI variables can't be read, virt-oxide says so and the saved VM
starts with new ones.

A VM on a remote host is downloaded to this computer. Merging a disk's
snapshot layers takes `qemu-img` and a disk virt-oxide can read itself; if it
can't, delete the VM's snapshots first.

Which one to use:

- **Clone** makes a second VM on the same host.
- **Save to Folder** keeps everything, for virt-oxide to open later.
- **Export to OVF** makes a package for VMware or VirtualBox, with only the
  settings they understand.

## Configuration history

**Configuration history** (on a VM's Summary) keeps every definition
virt-oxide saves for a VM: the one before and after each settings change,
snapshot revert or restore, plus changes made outside virt-oxide that it
notices on the next save.

![Configuration history, numbered 1 to 4](images/xml_history.png)

1. **Saved versions**, newest first.
2. **What restoring changes**, as a line diff.
3. **Restore This Version**.
4. **Keep a history** of configuration changes (for every VM).

Pick a version to see what restoring it would change as a line diff, then
**Restore This Version**. The restore is kept too, so it can be undone the same
way. A running VM picks it up at its next start.

History is on by default; the switch in the dialog turns it off for every VM.

## Virtual Network Editor

![The Virtual Network Editor, numbered 1 to 7](images/network_editor.png)

1. **The host's networks**. Click one to edit it.
2. **Add Network**.
3. **Remove Network**.
4. **Connection**: NAT, routed, host-only, bridged or macvtap.
5. **Subnet**.
6. **DHCP**, its range and reserved addresses.
7. **OK** applies the changes and closes (Apply keeps it open).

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

![The Virtual Storage Manager, numbered 1 to 7](images/storage_manager.png)

1. **Storage pools**, with their free space.
2. **The pool's disk images**, and the VMs that use them.
3. **New Disk**.
4. **Expand…**
5. **Convert…** to qcow2 or raw.
6. **Compact…**
7. **Delete…**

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

![The command palette, numbered 1 and 2](images/palette.png)

1. **Type** a few letters of a VM, host or command.
2. **Pick** with the arrows and press Enter.

The **command palette** (Ctrl+K, or the search box in the toolbar) finds any
VM on any connected host and any command: type a few letters, pick with the
arrows, Enter. With a VM open it offers that VM's power actions (only those its
state allows), Settings, Snapshot Manager and Configuration history.

It also switches between the dark and **light theme**.

## Preferences

![Preferences on its Hot Keys page, numbered 1 to 4](images/preferences.png)

1. **Pages**: Workspace (light, dark, or your desktop's setting; toolbar
   labels), Input (whether Super and Alt+Tab go to the VM while it has input,
   and whether the pointer leaving the console gives the keyboard back), Hot
   Keys and Networking.
2. **Release input**: tick the keys that, held together, take the keyboard
   and mouse back from a VM. Ctrl+Alt unless you change it; at least two.
3. **Change** a shortcut, then press the new keys. Esc stops without
   changing it, Clear leaves the action without one. Giving an action a
   shortcut another had takes it from the other, and says so.
4. **OK** applies everything at once and keeps it for the next start; Cancel
   changes nothing.

Edit > Preferences (Ctrl+P) opens it, as in VMware Workstation. Restore
Defaults puts VMware's shortcuts back.

**Networking** sets each host's default network: what a new VM's network
adapter joins, and what Add Hardware's network adapter starts on. It can be a
virtual network, a bridge, macvtap, user mode or no adapter. Automatic, the
starting choice, is libvirt's `default` network, else the host's first running
network, else user mode. A saved virtual network the host no longer runs falls
back to Automatic.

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
| `~/.config/virt-oxide/settings` | Preferences, such as `theme = system`, `hotkeys = new-vm=ctrl-shift-n`, `release_keys = ctrl-alt` and `xml-history = off`. |
| `~/.local/share/virt-oxide/xml-history/` | Configuration history: 100 versions per VM, found by UUID so renames keep their history. |

## The screenshots

The screenshots in this guide are made by the test suite
(`crates/vo-ui/tests/guide.rs`) from the app's own views, and the numbers are
placed on the buttons they name. When the app changes, those tests fail until
the pictures are redrawn, so the guide can't fall behind the app.
