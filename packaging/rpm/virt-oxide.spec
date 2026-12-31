# virt-oxide for Fedora. Crates are vendored into a second tarball, so the
# build needs no network (as on Copr and koji). Make both tarballs and build
# with packaging/rpm/build.sh.

%global app_id io.github.justawhitebloodcell.VirtOxide

Name:           virt-oxide
Version:        31
Release:        1%{?dist}
Summary:        Libvirt virtual machine manager that feels like VMware Workstation

# virt-oxide is GPL-3.0-or-later; the Inter and JetBrains Mono fonts built
# into the binary are OFL-1.1 and its Lucide icons ISC; the vendored crates
# are under their own licenses, listed in LICENSE.dependencies.
License:        GPL-3.0-or-later AND OFL-1.1 AND ISC
URL:            https://github.com/JustAWhiteBloodCell/virt-oxide
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.gz

ExclusiveArch:  x86_64 aarch64

BuildRequires:  cargo >= 1.100
BuildRequires:  rust >= 1.100
BuildRequires:  gcc
BuildRequires:  clang-devel
BuildRequires:  pkgconfig(libvirt)
BuildRequires:  pkgconfig(alsa)
BuildRequires:  pkgconfig(xkbcommon)
BuildRequires:  pkgconfig(xkbcommon-x11)
BuildRequires:  pkgconfig(xcb)
BuildRequires:  pkgconfig(wayland-client)
BuildRequires:  pkgconfig(fontconfig)
BuildRequires:  pkgconfig(freetype2)
BuildRequires:  pkgconfig(vulkan)
BuildRequires:  desktop-file-utils
BuildRequires:  libappstream-glib

# wgpu opens Vulkan at run time, so nothing links it.
Requires:       vulkan-loader
Requires:       hicolor-icon-theme
Recommends:     mesa-vulkan-drivers
# Local VMs: libvirt's QEMU driver and its default network.
Recommends:     libvirt-daemon-kvm
Recommends:     libvirt-daemon-config-network
# qemu+ssh:// hosts and their consoles go through ssh.
Recommends:     openssh-clients
# Guest OS names in the New VM wizard.
Recommends:     osinfo-db

%description
virt-oxide is a fast, native manager for libvirt virtual machines that aims
to feel like VMware Workstation: VMs open in tabs on their live VNC or SPICE
console, with snapshots, networks, storage, GPU passthrough and hardware
settings a click away, on this computer or on qemu+ssh:// hosts.

%prep
%autosetup -a1
# Build with the distribution's Rust, not the toolchain the file pins.
rm -f rust-toolchain.toml
mkdir -p .cargo
cat >> .cargo/config.toml <<'CFG'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
CFG

%build
# Fedora's flags ask for full debug info, which for GPUI and wgpu runs to
# many GB of objects; line tables keep backtraces readable at a fraction.
export RUSTFLAGS="%{?build_rustflags} -Cdebuginfo=line-tables-only"
cargo build --release --frozen -p virt-oxide
# Name the licenses of everything linked in.
( cd vendor && for d in */; do
    lic=$(sed -n 's/^license = "\(.*\)"/\1/p' "$d/Cargo.toml" | head -n1)
    echo "${d%/}: ${lic:-see crate}"
  done ) > LICENSE.dependencies

%install
install -Dpm 0755 target/release/virt-oxide %{buildroot}%{_bindir}/virt-oxide
install -Dpm 0644 packaging/%{app_id}.desktop \
    %{buildroot}%{_datadir}/applications/%{app_id}.desktop
install -Dpm 0644 packaging/%{app_id}.metainfo.xml \
    %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml
install -Dpm 0644 packaging/%{app_id}.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
install -Dpm 0644 packaging/%{app_id}-symbolic.svg \
    %{buildroot}%{_datadir}/icons/hicolor/symbolic/apps/%{app_id}-symbolic.svg

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/%{app_id}.desktop
appstream-util validate-relax --nonet %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml
# The test suite renders with GPUI and needs a GPU-less Vulkan driver and
# fonts; CI runs it. Here, check the binary starts and links.
%{buildroot}%{_bindir}/virt-oxide --version

%files
%license LICENSE LICENSE.dependencies assets/fonts/OFL-Inter.txt assets/fonts/OFL-JetBrainsMono.txt assets/icons/LICENSE-LUCIDE
%doc README.md
%{_bindir}/virt-oxide
%{_datadir}/applications/%{app_id}.desktop
%{_metainfodir}/%{app_id}.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
%{_datadir}/icons/hicolor/symbolic/apps/%{app_id}-symbolic.svg

%changelog
* Thu Dec 31 2026 virt-oxide contributors - 31-1
- New VM on an aarch64 (ARM) KVM host no longer fails with "Migratable attribute for host-passthrough CPU is not supported by this QEMU binary", and VM Settings saves such a VM there.

* Wed Dec 30 2026 virt-oxide contributors - 30-1
- Each host can have a default network for new VMs: set it in Preferences > Networking (a virtual network, a bridge, macvtap, user mode or no adapter) or tick Use for new VMs on this host in New VM. Add Hardware's network adapter starts on it too.

* Wed Dec 30 2026 virt-oxide contributors - 29-1
- VM Settings color codes hotpluggable settings by default: orange for what changes a running VM at once, blue for its next power on. Anyone who turned it off in Preferences keeps it off.

* Wed Dec 30 2026 virt-oxide contributors - 28-1
- The console can be scaled from the View menu, for SPICE and VNC: Autofit Guest (VNC guests on virtio-gpu now resize too), Fit Guest Now, Stretch Guest (Off, Keep Aspect Ratio, Free Stretch) and Sharp Pixels, kept for each VM.

* Wed Dec 30 2026 virt-oxide contributors - 27-1
- virt-oxide finds UEFI firmware on aarch64 (ARM) hosts, and New VM there makes ARM VMs that boot UEFI, with a virtio display, USB keyboard and Secure Boot where the host has it.

* Mon Dec 28 2026 virt-oxide contributors - 26-1
- VM Settings color codes only while the VM is on: a powered-off VM's Network adapter page is no longer tinted, and the colors come and go as the VM starts and stops with Settings open.

* Mon Dec 28 2026 virt-oxide contributors - 25-1
- VM Settings' color coding is tidier: no doubled tints, nothing cut off at the sides, radios with one tint share a panel, and cards take the tint themselves.

* Mon Dec 28 2026 virt-oxide contributors - 24-1
- VM Settings color codes every page when Color code hotpluggable settings is ticked in Preferences, and OK now changes a running VM at once where libvirt can: CD/DVD media, USB devices, disks and network adapters added or removed, and less memory.

* Mon Dec 28 2026 virt-oxide contributors - 23-1
- VM Settings can tint the Network adapter page's settings orange if a running VM takes them at once and blue if they wait for its next power on; turn it on in Preferences > Workspace.

* Sat Dec 26 2026 virt-oxide contributors - 22-1
- Pressing OK in VM Settings with a shared folder typed but not added goes to the Shared folders page and warns that it hasn't been added, instead of saving without it.

* Sat Dec 26 2026 virt-oxide contributors - 21-1
- Tab and Shift+Tab move between the controls of a dialog, round from the last to the first, and Enter or Space presses the one reached; a blue ring shows which has the keyboard. A console that has the keyboard still gets Tab.

* Sat Dec 26 2026 virt-oxide contributors - 20-1
- Ctrl+Tab and Ctrl+Shift+Tab move to the next and previous tab, and in full screen Ctrl+Alt+Right and Ctrl+Alt+Left switch between powered-on VMs, as in VMware Workstation. All four can be changed in Preferences > Hot Keys.

* Sat Dec 26 2026 virt-oxide contributors - 19-1
- Esc closes VM Settings and the other dialogs as Cancel would, so nothing changed is saved; an open list or form inside a dialog closes first, and menus close too. A console that has the keyboard still gets Esc.

* Sat Dec 26 2026 virt-oxide contributors - 18-1
- Deleting a VM whose ZFS volume has ZFS snapshots no longer half-fails: the Delete dialog shows that volume unticked and kept, Delete Anyway removes the VM and leaves the volume and its snapshots, and an error names the snapshots that kept a disk.

* Sat Dec 26 2026 virt-oxide contributors - 17-1
- Network changes saved in VM Settings now reach a running VM: Connected, and moving between NAT, virtual networks and bridges. The Network adapter page marks settings that change while the VM runs in orange and those that wait for the next power on in blue.

* Fri Dec 25 2026 virt-oxide contributors - 16-1
- USB devices plugged into the host or pulled out show up in VM > USB and Settings > USB while the app is open, the USB menu opens under its button, and launching virt-oxide again shows the window that's already running, with Preferences setting the tray icon and what closing the window does.

* Thu Dec 24 2026 virt-oxide contributors - 15-1
- Bring Back to Tab in a pop-out reopens the main window when it was closed to the tray, and quitting no longer crashes on Wayland.

* Thu Dec 24 2026 virt-oxide contributors - 14-1
- VM Settings › Display and GPU picks the display protocol (VNC or SPICE, as the host offers) and the video card; a VM with no video card opens on its serial console.

* Wed Dec 23 2026 virt-oxide contributors - 13-1
- Double-clicking a running VM's screenshot on its Summary page opens its console.

* Wed Dec 23 2026 virt-oxide contributors - 12-1
- The Processors page has an Advanced section for processors, cores per processor and threads per core, and changing the processor count on a VM with a CPU topology keeps the two matching, so libvirt no longer refuses the save.

* Wed Dec 23 2026 virt-oxide contributors - 11-1
- Right-click a host to connect, disconnect or reconnect it, and a host whose connection drops keeps its VM tabs, is tried again by itself and can be told to stop.

* Tue Dec 22 2026 virt-oxide contributors - 10-1
- Typing with the pointer over a VM's console now gives it the keyboard and mouse, as VMware's grab on key press does, and the key you typed reaches the VM.

* Tue Dec 22 2026 virt-oxide contributors - 9-1
- New VMs are checked on real Ubuntu 24.04, 26.04 and Fedora hosts before each version, and New VM uses the host's UEFI firmware even when opened right after connecting.

* Tue Dec 22 2026 virt-oxide contributors - 8-1
- After you click in a VM, the keyboard stays with it when the pointer leaves the console, until Ctrl+Alt, a click elsewhere or switching windows; Preferences > Input can make leaving let go instead.

* Tue Dec 22 2026 virt-oxide contributors - 7-1
- Change a hard disk's format (qcow2 or raw), type (file or block device) and image, picked from the host's storage, in VM Settings.

* Tue Dec 22 2026 virt-oxide contributors - 6-1
- Edit > Preferences (Ctrl+P) sets light, dark or your desktop's look, and lets you change every shortcut, including the Ctrl+Alt that releases the console.

* Tue Dec 22 2026 virt-oxide contributors - 5-1
- Right-click a VM tab to pop it out, or close it, the other tabs, or the tabs to its left or right.

* Tue Dec 22 2026 virt-oxide contributors - 4-1
- New UEFI VMs get ordinary firmware that powers on under AppArmor, and new disks on ZFS or LVM are raw block devices instead of qcow2.

* Tue Dec 22 2026 virt-oxide contributors - 3-1
- Save a VM to a folder from the VM menu, and bring it back on this or another computer with File > Open.

* Tue Dec 22 2026 virt-oxide contributors - 2-1
- The console shows 3D VMs through SPICE OpenGL, on by default for virgl and Venus VMs on this computer.

* Sun Dec 20 2026 virt-oxide contributors - 1-1
- First package
