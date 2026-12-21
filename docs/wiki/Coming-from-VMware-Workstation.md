# Coming from VMware Workstation

virt-oxide copies VMware Workstation's layout, names and shortcuts, so most
things are where you'd look for them. This page maps the rest.

## Names

| VMware Workstation | virt-oxide | Underneath (libvirt / QEMU) |
| --- | --- | --- |
| Library | Library (F9) | Connections and their domains |
| Connect to Server (ESXi, vCenter) | **+ Host** / Connect to a Host | A `qemu+ssh://` or `bhyve+ssh://` connection |
| Virtual Machine Settings (Ctrl+D) | VM Settings (Ctrl+D) | The domain XML |
| Snapshot Manager (Ctrl+M) | Snapshot Manager (Ctrl+M) | Internal (BIOS) or external (UEFI) snapshots |
| Virtual Network Editor | Virtual Network Editor | libvirt networks |
| VMnet8 (NAT) | A **NAT** network, such as `default` | `<forward mode='nat'/>` |
| VMnet1 (Host-only) | A **Host-only** network | An isolated network |
| VMnet0 (Bridged) | **Bridged** onto a host bridge, or **Macvtap** | `<forward mode='bridge'/>` or a direct interface |
| VMware Tools | `qemu-guest-agent` and `spice-vdagent` in the guest, plus virtio drivers on Windows | Guest agent and SPICE agent channels |
| Shared Folders | Shared folders | virtiofs or 9p |
| Accelerate 3D graphics | Display and GPU: **virgl** or **Venus** | virglrenderer on a host render node |
| PCI passthrough (ESXi) | Display and GPU: **PCI passthrough** | Managed hostdevs on vfio-pci |
| Connect USB device | USB button in the toolbar, or VM Settings > USB devices | USB hostdevs |
| `.vmdk` | `.qcow2` (or raw) | QEMU disk images |
| A VM's `.vmx` file | The VM's definition, kept by libvirt | Domain XML in `/etc/libvirt/qemu` |

## Shortcuts that carry over

Ctrl+B to power on, Ctrl+G to grab input, Ctrl+Alt to release it,
Ctrl+Alt+Insert for Ctrl+Alt+Del, Ctrl+Alt+Enter for full screen, and the
rest. The full list is in the [README](https://github.com/justawhitebloodcell/virt-oxide#keyboard-shortcuts).

## Bringing VMs over

The New VM wizard imports a VMware VM from its `.vmx`: name, CPUs, memory,
firmware, vTPM and network adapters carry over, and each VMDK is copied into a
storage pool as qcow2. The VMware files are left alone, so you can go back.
OVF appliances (`.ova`, or an `.ovf` with its files) import the same way, and
File > Export to OVF… goes the other way: it writes an `.ova` that VMware
Workstation, vSphere and VirtualBox open. See
[Existing disks and imports](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#existing-disks-and-imports).

After importing a Windows VM:

1. Boot it and uninstall VMware Tools.
2. Install the [virtio-win drivers](https://github.com/virtio-win/virtio-win-pkg-scripts/blob/master/README.md)
   and their guest tools, which bring the guest agent and SPICE agent.
3. Imported disks keep the bus they had, so they boot without virtio drivers.
   Once the drivers are in, you can move a disk to VirtIO in
   **VM Settings > Hard disks** for speed.

Linux guests usually only need `open-vm-tools` swapped for
`qemu-guest-agent` and `spice-vdagent`.

## Things that work differently

- **Pause is not Suspend.** Pause stops the VM's CPUs but keeps it in the
  host's memory; it doesn't survive a host reboot.
- **No Unity mode** or drag-and-drop files. Use shared folders, and the
  shared clipboard with spice-vdagent.
- **The host decides.** VMs belong to libvirt on the host, not to files in a
  folder you open. `virsh` and virt-manager see the same VMs, and changes made
  there show up in virt-oxide at once.
