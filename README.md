# virt-oxide

**A libvirt manager for Linux that works like VMware Workstation.**

[![CI](https://github.com/justawhitebloodcell/virt-oxide/actions/workflows/ci.yml/badge.svg)](https://github.com/justawhitebloodcell/virt-oxide/actions/workflows/ci.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

![The virt-oxide main window: a library of hosts and VMs on the left, a tab per VM, and a VM's summary with GPU passthrough](crates/vo-ui/tests/snapshots/main_window_arch_gpu_powered_off.png)

virt-oxide manages KVM/QEMU (and FreeBSD bhyve) virtual machines on your
computer and on remote hosts over SSH. It's for people who like VMware
Workstation's library-and-tabs layout and want more of libvirt than
virt-manager offers, without hand-editing XML.

> **Status: early and moving fast.** It's usable day to day, but expect rough
> edges, and please [report them](https://github.com/justawhitebloodcell/virt-oxide/issues).

## Contents

- [Why virt-oxide](#why-virt-oxide)
- [Features](#features)
- [Install](#install)
- [Build it yourself](#build-it-yourself)
- [Getting started](#getting-started)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [Known limitations](#known-limitations)
- [Getting help](#getting-help)
- [Contributing](#contributing)
- [License](#license)

## Why virt-oxide

- **It does the plumbing for you.** Switching a VM from BIOS to UEFI, passing
  a GPU through with its audio function, or picking the right render node for
  3D are settings, not XML edits. virt-oxide takes a snapshot before risky
  changes and keeps every past configuration so you can roll back.
- **Sensible defaults.** New VMs detect the OS from the ISO and get UEFI,
  Secure Boot, TPM 2.0 and virtio where the guest supports them.
- **Remote hosts are first class.** Every host, local or `qemu+ssh://`, sits in
  one library, and consoles tunnel over the same SSH connection.
- **VMware muscle memory works.** The same layout, names and shortcuts:
  Snapshot Manager, Virtual Network Editor, Ctrl+B to power on, Ctrl+Alt to
  release the mouse.

## Features

| | |
| --- | --- |
| ![New VM wizard detecting Windows 11 from its ISO](crates/vo-ui/tests/snapshots/wizard_install_detected.png) | ![Switching a VM's firmware from BIOS to UEFI](crates/vo-ui/tests/snapshots/firmware_page_bios_to_uefi.png) |
| ![Snapshot Manager showing a snapshot tree](crates/vo-ui/tests/snapshots/snapshot_manager.png) | ![Display and GPU settings with virgl, Venus and PCI passthrough](crates/vo-ui/tests/snapshots/settings_display_page.png) |

- **New VM wizard** that reads the ISO and picks firmware, disk bus, network
  model, memory and CPUs for that OS. It also imports VMware `.vmx` VMs, OVF
  appliances (`.ova`/`.ovf`) and existing disk images, and File > Export to
  OVF writes an `.ova` VMware and VirtualBox open.
- **Console** over VNC and SPICE, locally or through SSH, with clipboard
  sharing and automatic guest resizing (with spice-vdagent), full screen,
  pop-out windows and a serial console.
- **VM Settings** for memory, CPUs, firmware, boot order, disks, CD/DVD,
  network adapters, USB passthrough, shared folders (virtiofs or 9p) and guest
  integration.
- **3D and GPU**: virgl (OpenGL), Venus (Vulkan) and PCI passthrough, with
  checks for the IOMMU, IOMMU groups and the current driver.
- **Snapshot Manager** with VMware's tree view, for BIOS and UEFI VMs alike.
- **Configuration history**: every saved definition, with a diff and one-click
  restore.
- **Virtual Network Editor** for NAT, routed, host-only, bridged and macvtap
  networks, with DHCP reservations.
- **Virtual Storage Manager** to create, expand, convert, compact and delete
  disk images.
- **Clone, rename and delete** VMs, or **save one to a folder** and open it
  again later or on another computer; start VMs with the host.
- **Live usage graphs** and screenshots on each VM's Summary page.
- **Command palette** (Ctrl+K) to jump to any VM or command; dark and light
  themes, or the desktop's.
- **Preferences** (Edit > Preferences, Ctrl+P), laid out as VMware's:
  appearance, input, and every shortcut, including the keys that release
  the console.

The [user guide](docs/guide.md) covers each of these in detail.

## Install

Packages are on the
[Releases page](https://github.com/justawhitebloodcell/virt-oxide/releases).
If there's nothing there for you yet, [build it yourself](#build-it-yourself).
The machine that runs your VMs needs libvirt; it can be this one or a remote
host.

On Fedora 44 or newer (x86_64), install it from
[Copr](https://copr.fedorainfracloud.org/coprs/whitebloodcell/virt-oxide/) and
new versions arrive with your system updates:

```sh
sudo dnf copr enable whitebloodcell/virt-oxide
sudo dnf install virt-oxide
```

For everything else, or a single version without updates:

| System | Download | To run it |
| --- | --- | --- |
| Fedora (x86_64) | `virt-oxide-*.x86_64.rpm` | `sudo dnf install ./virt-oxide-*.x86_64.rpm` |
| Other Linux (x86_64, glibc 2.35 or newer) | `virt-oxide-*-x86_64.AppImage` | `chmod +x virt-oxide-*.AppImage`, then open it |
| Windows (x86_64) | `virt-oxide-*-windows-x86_64.zip` | Unzip it and open `virt-oxide.exe` |
| macOS (Apple silicon) | `virt-oxide-*-macos-arm64.zip` | `brew install libvirt`, unzip it and open `virt-oxide.app` |

The Windows and macOS builds aren't signed, so the first time you open them:

- **Windows** says it protected your PC. Click **More info**, then
  **Run anyway**.
- **macOS** refuses to open it. Go to **System Settings > Privacy &
  Security** and click **Open Anyway**.

To check a download on Linux, put `SHA256SUMS` from the same release beside it
and run `sha256sum --check --ignore-missing SHA256SUMS`.

## Build it yourself

You need **Rust 1.100 or newer** (the version is pinned in
`rust-toolchain.toml`, so [rustup](https://rustup.rs) picks it up).

### Fedora (RPM)

```sh
git clone https://github.com/justawhitebloodcell/virt-oxide
cd virt-oxide
sudo dnf install git rpm-build dnf-plugins-core
sudo dnf builddep packaging/rpm/virt-oxide.spec
packaging/rpm/build.sh
sudo dnf install target/rpm/RPMS/x86_64/virt-oxide-*.rpm
```

The package adds a desktop entry and icon, and recommends libvirt's KVM daemon
and default network. If Fedora's Rust is too old, the script uses rustup's
instead.

### Debian, Ubuntu and others (from source)

```sh
sudo apt install libvirt-dev libasound2-dev pkg-config clang libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev libvulkan-dev mesa-vulkan-drivers libfontconfig-dev
git clone https://github.com/justawhitebloodcell/virt-oxide
cd virt-oxide
cargo run --release -p virt-oxide
```

On other distributions, install the equivalents of those packages.

## Getting started

1. **Start virt-oxide.** The first time, it connects to this computer's
   system libvirt (`qemu:///system`). Your user needs access to it, usually by
   being in the `libvirt` group.
2. **Add more hosts** with **+ Host** in the library. Pick a remote host over
   SSH, test the connection, and connect. SSH uses your normal setup
   (`~/.ssh/config`, ssh-agent, known_hosts); there's no password prompt, so
   use keys or an agent.
3. **Make a VM** with **Ctrl+N**. Pick an installer ISO (**Browse…** lists the
   ISOs in the host's storage pools), give it a name, and press **Finish**. It
   powers on straight into its console.
4. **Use the console.** Point at it and type; the VM gets your keyboard and
   mouse. Press **Ctrl+Alt** to take them back.

Just looking? Try the demo, which needs no libvirt:

```sh
cargo run -p virt-oxide -- --demo
```

To open only specific hosts, without saving them:

```sh
cargo run -p virt-oxide -- --uri qemu+ssh://you@homelab/system
```

For FreeBSD bhyve hosts, see [bhyve hosts](docs/guide.md#bhyve-hosts-freebsd)
in the guide.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+N | New virtual machine |
| Ctrl+B | Power on |
| Ctrl+E | Shut down (ACPI) |
| Ctrl+Alt+E | Power off (pull the plug) |
| Ctrl+Shift+P | Pause / resume |
| Ctrl+D | VM Settings |
| Ctrl+M | Snapshot Manager |
| Ctrl+K | Command palette |
| Ctrl+G | Send input to the VM console |
| Ctrl+Alt | Release input from the console |
| Ctrl+Alt+Insert | Send Ctrl+Alt+Del to the VM |
| Ctrl+Alt+Enter | Full screen console (and back) |
| Ctrl+W | Close tab |
| F9 | Show or hide the library |
| Ctrl+Q | Quit |
| Ctrl+P | Preferences |

Every shortcut, and Ctrl+Alt itself, can be changed in Edit > Preferences >
Hot Keys.

## Known limitations

- The Windows and macOS builds aren't signed, and there is no Intel Mac build.
- The SPICE client doesn't do TLS-only ports or USB redirection yet. Sound
  plays only from SPICE displays (not VNC), and only the guest's output, not
  its microphone.
- No zero-copy OpenGL scanout. With SPICE OpenGL (on by default for 3D VMs on
  this computer) the console reads each frame back through the GPU and
  copies it, which costs some CPU at high frame rates; drawing the guest's
  GPU buffers directly needs GPUI to import Linux dmabufs, which it can't
  yet. Remote 3D VMs render off screen (egl-headless)
  ([details](docs/wiki/GPU-passthrough-and-3D.md#spice-opengl-and-the-console)).
- Console keys are sent for a US keyboard layout.
- SSH hosts need key or agent authentication.
- bhyve hosts have no TPM, pause or snapshots (libvirt's bhyve driver doesn't
  support them), and FreeBSD has no macvtap. NAT on bhyve needs pf set up
  ([how](docs/guide.md#networking-on-bhyve)).

## Getting help

- Read the [user guide](docs/guide.md).
- The [wiki](https://github.com/justawhitebloodcell/virt-oxide/wiki) covers
  host setup, moving from VMware, GPU passthrough and troubleshooting.
- In the New VM wizard and VM Settings, the **Help** button explains the
  page you're on.
- [Open an issue](https://github.com/justawhitebloodcell/virt-oxide/issues)
  for bugs and feature requests.

## Contributing

Contributions are welcome. Every feature and every fixed bug has a test, and
new ones need one too. See [CONTRIBUTING.md](CONTRIBUTING.md) for how to build,
run the tests and find your way around the code.

## License

virt-oxide is licensed under the [GPL-3.0-or-later](LICENSE).

Bundled fonts (Inter, JetBrains Mono) are under the SIL Open Font License; see
`assets/fonts/`. Toolbar icons are from [Lucide](https://lucide.dev), under the
ISC license; see `assets/icons/`.
