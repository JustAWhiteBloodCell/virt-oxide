# FAQ

**Does it replace virt-manager?**
It covers the same ground and more (configuration history, the Virtual
Storage Manager, BIOS to UEFI switching, GPU passthrough checks). Both talk to
the same libvirt, so you can run them side by side and switch whenever you
like.

**Does it work with GNOME Boxes VMs?**
Boxes uses your user's own libvirt (`qemu:///session`). Add it with
**+ Host > This computer, my user**.

**Windows or macOS hosts?**
No. virt-oxide manages Linux hosts running KVM/QEMU and FreeBSD hosts running
bhyve. The app itself runs on Linux (X11 or Wayland), and there are builds
for Windows and Apple silicon Macs to manage those hosts from.

**Is there a release I can download?**
Look on the [Releases page](https://github.com/justawhitebloodcell/virt-oxide/releases);
[Install](https://github.com/justawhitebloodcell/virt-oxide#install) says which file you need. For
the newest build, CI makes the same packages on every push to `main`; they're
attached to each run on the
[Actions page](https://github.com/justawhitebloodcell/virt-oxide/actions/workflows/ci.yml).

**Can I try it without libvirt?**
`cargo run -p virt-oxide -- --demo` opens demo hosts with fake VMs and
consoles.

**Where does it keep its settings?**
In plain text files under `~/.config/virt-oxide/` and
`~/.local/share/virt-oxide/`; see [Files virt-oxide keeps](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#files-virt-oxide-keeps).

**Why GPUI?**
It's the GPU-rendered UI toolkit behind the Zed editor: fast, native Rust,
and testable headless, which lets every screen have a screenshot test.

**Why does a change I made with `virsh` show up straight away?**
virt-oxide follows libvirt's events, so it sees what other tools do.
Changes made outside it also land in
[Configuration history](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#configuration-history) at the next save.

**How do I report a bug?**
[Open an issue](https://github.com/justawhitebloodcell/virt-oxide/issues). Every fixed bug gets a test that keeps it fixed,
so a clear "I did this, expected that, got this" goes a long way.
