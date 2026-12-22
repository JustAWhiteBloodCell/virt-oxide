---
inclusion: always
---

# Product

virt-oxide is a libvirt manager written in Rust with GPUI. It should feel
like VMware Workstation to someone who knows VMware, and cover more of
libvirt than virt-manager. It is for power users, not for first-time users:
GNOME Boxes looks good but hides too much.

- VMware Workstation is the reference for how things look and behave, but
  only as its documentation describes it (R1, R2).
- Connecting to remote hosts is first-class, and so is bhyve.
- Things just work on the host they run on: UEFI by default for OSes that
  support it, BIOS to UEFI without breaking the VM, GPU render nodes set up
  correctly, defaults that fit the host's storage, QEMU and firmware (H1).
- UX is the top priority. Every complaint gets a regression test (T1).
