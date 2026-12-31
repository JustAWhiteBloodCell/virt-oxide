# Changelog

Each meaningful feature change gets the next whole number, newest first.
`packaging/release.sh cut` adds the section, which becomes the release notes.

## v31

- New VM on an aarch64 (ARM) KVM host no longer fails with "Migratable attribute for host-passthrough CPU is not supported by this QEMU binary", and VM Settings saves such a VM there.

## v30

- Each host can have a default network for new VMs: set it in Preferences > Networking (a virtual network, a bridge, macvtap, user mode or no adapter) or tick Use for new VMs on this host in New VM. Add Hardware's network adapter starts on it too.

## v29

- VM Settings color codes hotpluggable settings by default: orange for what changes a running VM at once, blue for its next power on. Anyone who turned it off in Preferences keeps it off.

## v28

- The console can be scaled from the View menu, for SPICE and VNC: Autofit Guest (VNC guests on virtio-gpu now resize too), Fit Guest Now, Stretch Guest (Off, Keep Aspect Ratio, Free Stretch) and Sharp Pixels, kept for each VM.

## v27

- virt-oxide finds UEFI firmware on aarch64 (ARM) hosts, and New VM there makes ARM VMs that boot UEFI, with a virtio display, USB keyboard and Secure Boot where the host has it.

## v26

- VM Settings color codes only while the VM is on: a powered-off VM's Network adapter page is no longer tinted, and the colors come and go as the VM starts and stops with Settings open.

## v25

- VM Settings' color coding is tidier: no doubled tints, nothing cut off at the sides, radios with one tint share a panel, and cards take the tint themselves.

## v24

- VM Settings color codes every page when Color code hotpluggable settings is ticked in Preferences, and OK now changes a running VM at once where libvirt can: CD/DVD media, USB devices, disks and network adapters added or removed, and less memory.

## v23

- VM Settings can tint the Network adapter page's settings orange if a running VM takes them at once and blue if they wait for its next power on; turn it on in Preferences > Workspace.

## v22

- Pressing OK in VM Settings with a shared folder typed but not added goes to the Shared folders page and warns that it hasn't been added, instead of saving without it.

## v21

- Tab and Shift+Tab move between the controls of a dialog, round from the last to the first, and Enter or Space presses the one reached; a blue ring shows which has the keyboard. A console that has the keyboard still gets Tab.

## v20

- Ctrl+Tab and Ctrl+Shift+Tab move to the next and previous tab, and in full screen Ctrl+Alt+Right and Ctrl+Alt+Left switch between powered-on VMs, as in VMware Workstation. All four can be changed in Preferences > Hot Keys.

## v19

- Esc closes VM Settings and the other dialogs as Cancel would, so nothing changed is saved; an open list or form inside a dialog closes first, and menus close too. A console that has the keyboard still gets Esc.

## v18

- Deleting a VM whose ZFS volume has ZFS snapshots no longer half-fails: the Delete dialog shows that volume unticked and kept, Delete Anyway removes the VM and leaves the volume and its snapshots, and an error names the snapshots that kept a disk.

## v17

- Network changes saved in VM Settings now reach a running VM: Connected, and moving between NAT, virtual networks and bridges. The Network adapter page marks settings that change while the VM runs in orange and those that wait for the next power on in blue.

## v16

- USB devices plugged into the host or pulled out show up in VM > USB and Settings > USB while the app is open, the USB menu opens under its button, and launching virt-oxide again shows the window that's already running, with Preferences setting the tray icon and what closing the window does.

## v15

- Bring Back to Tab in a pop-out reopens the main window when it was closed to the tray, and quitting no longer crashes on Wayland.

## v14

- VM Settings › Display and GPU picks the display protocol (VNC or SPICE, as the host offers) and the video card; a VM with no video card opens on its serial console.

## v13

- Double-clicking a running VM's screenshot on its Summary page opens its console.

## v12

- The Processors page has an Advanced section for processors, cores per processor and threads per core, and changing the processor count on a VM with a CPU topology keeps the two matching, so libvirt no longer refuses the save.

## v11

- Right-click a host to connect, disconnect or reconnect it, and a host whose connection drops keeps its VM tabs, is tried again by itself and can be told to stop.

## v10

- Typing with the pointer over a VM's console now gives it the keyboard and mouse, as VMware's grab on key press does, and the key you typed reaches the VM.

## v9

- New VMs are checked on real Ubuntu 24.04, 26.04 and Fedora hosts before each version, and New VM uses the host's UEFI firmware even when opened right after connecting.

## v8

- After you click in a VM, the keyboard stays with it when the pointer leaves the console, until Ctrl+Alt, a click elsewhere or switching windows; Preferences > Input can make leaving let go instead.

## v7

- Change a hard disk's format (qcow2 or raw), type (file or block device) and image, picked from the host's storage, in VM Settings.

## v6

- Edit > Preferences (Ctrl+P) sets light, dark or your desktop's look, and lets you change every shortcut, including the Ctrl+Alt that releases the console.

## v5

- Right-click a VM tab to pop it out, or close it, the other tabs, or the tabs to its left or right.

## v4

- New UEFI VMs get ordinary firmware that powers on under AppArmor, and new disks on ZFS or LVM are raw block devices instead of qcow2.

## v3

- Save a VM to a folder from the VM menu, and bring it back on this or another computer with File > Open.

## v2

- The console shows 3D VMs through SPICE OpenGL, on by default for virgl and Venus VMs on this computer.

## v1

The first version. It's early: usable day to day, but expect rough edges, and
please [report them](https://github.com/justawhitebloodcell/virt-oxide/issues).

- A library of hosts and VMs with a tab per VM, laid out like VMware
  Workstation, for this computer and for remote hosts over SSH.
- Built-in VNC and SPICE consoles, with clipboard sharing, sound (SPICE) and
  typing pasted text into the guest.
- A New VM wizard that detects the OS from its ISO and picks firmware and
  devices to suit, from DOS to Windows 11.
- Hardware settings for firmware, disks, network adapters, shared folders,
  3D and GPU passthrough, with an XML editor for the rest.
- Snapshots, networks, storage, and a history of every change with one-click
  restore.
- VMware `.vmx` import, and OVF/OVA import and export.
