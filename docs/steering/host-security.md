---
inclusion: fileMatch
fileMatchPattern: ["crates/vo-core/**", "crates/vo-libvirt/**", "crates/vo-model/**", "packaging/**", "docs/**"]
---

# Host defaults and security (H)

| ID | Rule | Check |
| --- | --- | --- |
| H1 | Defaults fit what the host actually has: its storage (raw block devices on ZFS and LVM), its QEMU's devices (VNC when there's no SPICE), its firmware (ordinary UEFI, never confidential-computing builds). Never offer a choice the host can't use. | Model, plus a real stack test for each |
| H2 | Never lower the host's security to make a feature work. A trade-off is per VM, opt-in, and says plainly what it costs, with a link to the wiki page that explains it (as Venus does for seccomp). | Model |
| H3 | Uncommon guest OSes get buses and devices they have drivers for (Haiku: SATA and e1000; old Windows: the `pc` machine with IDE). | Model |
