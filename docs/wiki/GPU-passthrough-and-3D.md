# GPU passthrough and 3D

A VM can get graphics acceleration two ways, both under
**VM Settings > Display and GPU**:

- **virgl** (OpenGL) or **Venus** (Vulkan): the VM draws through a GPU the
  host keeps using. Good for a Linux desktop guest; needs no spare GPU.
- **PCI passthrough**: a whole GPU is handed to the VM. The VM gets native
  drivers and full speed; the host loses that GPU while the VM runs.

![Display and GPU settings](https://raw.githubusercontent.com/justawhitebloodcell/virt-oxide/main/crates/vo-ui/tests/snapshots/settings_display_page.png)

The guide's [Display and GPU](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#display-and-gpu) section covers the
settings themselves. This page is about getting the host and guest ready.

## virgl and Venus

What's needed:

- A host GPU with a render node under `/dev/dri/` (`renderD128` and up).
  virt-oxide prefers an integrated GPU the VM isn't taking, and you can pick
  another.
- **virgl**: a Linux guest with Mesa. Windows has no stable virgl driver;
  give Windows guests Basic 2D or passthrough.
- **Venus**: QEMU 9.2 or newer and Vulkan drivers on the host, and Mesa 24.2
  or newer in the guest. Venus lowers the VM's security for now; read
  [Venus and the QEMU sandbox](Venus-and-the-QEMU-sandbox) before using it.

The VM renders off screen and the console shows the result over VNC or
SPICE as usual, so it works on remote hosts too.

### Why not SPICE OpenGL?

virt-manager can make VMs whose SPICE display has OpenGL on
(`<gl enable='yes'/>`). That display hands the client the guest's GPU
buffers (dmabufs) instead of a picture, and virt-oxide's console, drawn with
GPUI, can't show those on Linux yet. Opened in virt-oxide, such a VM shows a
note over its console with a **Draw 3D off-screen** link. It keeps the VM's
3D and render node and switches it to egl-headless at the next power on.

To try it anyway (in virt-viewer, or to run `--probe-gl`), tick **Draw 3D with
SPICE OpenGL** under VM Settings > Display and GPU. It is off by default,
needs virgl or Venus and a SPICE display, and only works for VMs on this
computer: SPICE then listens on a local socket, since GPU buffers can't cross
a network. virt-oxide's console is black while it is on. Unticking it goes
back to egl-headless and a port on 127.0.0.1.

The cost: QEMU reads each frame back from the GPU and the console copies the
parts that changed, so a busy 3D guest uses some CPU that true zero-copy
scanout wouldn't. This is a known gap. Closing it needs dmabuf import in
GPUI's Linux renderer.

To see what your host's QEMU hands over (it changes nothing), start the VM
with SPICE OpenGL on and run:

```sh
virt-oxide --probe-gl VM-NAME          # add --uri URI for another host
```

It prints each scanout's size, pixel format and layout, which driver made
the buffer, and whether your Vulkan driver can import dmabufs (with
`vulkaninfo` from vulkan-tools installed).

Check from inside a Linux guest:

```sh
glxinfo -B | grep renderer      # virgl: "virgl (...)"
vulkaninfo --summary            # Venus: "Virtio-GPU Venus (...)"
```

## PCI passthrough

### 1. Turn on the IOMMU

In the host's firmware settings, turn on **VT-d** (Intel) or **AMD-Vi** /
**IOMMU** (AMD). Intel hosts also need `intel_iommu=on` on the kernel
command line; `iommu=pt` is a common addition that keeps the host's own
devices fast.

Fedora:

```sh
sudo grubby --update-kernel=ALL --args="intel_iommu=on iommu=pt"
```

Debian and Ubuntu: add them to `GRUB_CMDLINE_LINUX_DEFAULT` in
`/etc/default/grub`, then `sudo update-grub`.

Reboot, and check that groups appear:

```sh
ls /sys/kernel/iommu_groups/
```

### 2. Read the host checks

Tick the card under **PCI passthrough**. The checks under it say:

| Check | What to do |
| --- | --- |
| The IOMMU is off | Step 1 above. |
| Alone in IOMMU group *n* | Nothing; this is what you want. |
| IOMMU group *n* also holds … | Everything in a group goes to the VM together. Move the card to another PCIe slot, usually one wired to the CPU rather than the chipset. |
| The host uses it now (*driver*) | Nothing: virt-oxide adds the card as a managed device, so libvirt moves it to `vfio-pci` at power on and gives it back after shutdown. |
| Bound to vfio-pci | Ready. |
| This is the host's only GPU | The host's screen goes dark while the VM runs. Manage the host from another machine (a remote host in virt-oxide works well), or add a second GPU. |

The card's other functions, such as its HDMI audio, go with it
automatically.

### 3. In the guest

Install the GPU vendor's normal driver, as on a real PC. Connect a monitor to
the passed-through card, or keep using the console for setup.

### Not handled by virt-oxide

ACS override patches, vendor-reset for cards that don't reset cleanly, ROM
files, and Looking Glass are outside what virt-oxide sets up. For anything
libvirt supports that has no setting yet, the **XML** button in VM Settings
edits the VM's definition directly (Configuration history keeps every
version).
