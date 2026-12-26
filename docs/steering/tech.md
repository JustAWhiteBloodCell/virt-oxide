---
inclusion: always
---

# Tech

- Rust (see `rust-toolchain.toml`), GPUI for the UI, libvirt through the
  `virt` crate, own VNC and SPICE clients.
- Linux is the main platform. CI builds only the AppImage for now; the macOS,
  Windows and RPM scripts in `packaging/` are kept but not run in CI.
- Checks before every push:

  ```
  cargo fmt --all
  cargo clippy -q --workspace --all-features --all-targets -- -D warnings
  cargo test -q --workspace --all-features --no-fail-fast
  scripts/review
  ```

- The real stack: `crates/vo-core/tests/real_stack.rs` runs the app's own
  code against a real libvirtd and QEMU when `VO_REAL_LIBVIRT` is set: libvirt
  must accept what we define, and consoles must show the guest. Locally:

  ```
  VO_REAL_LIBVIRT=qemu:///system cargo test -p vo-core --test real_stack -- --test-threads=1
  ```

- Real hosts: `crates/vo-ui/tests/real_new_vm.rs` clicks New VM through in
  the real main window for several OSes on every pool in `VO_REAL_POOLS` (a
  folder, ZFS and LVM on CI), boots each VM to a picture, then checks what
  libvirt resolved against what was asked for: flash firmware that keeps
  its variables (not SEV, TDX or stateless), Secure Boot as asked, and each
  disk's type and format matching its volume. CI's `real-host` jobs run it
  and the real stack on Ubuntu 24.04 (libvirt 10), Ubuntu 26.04 (libvirt
  12) and, in a nested VM, Fedora (SELinux); `ci/real-host.sh setup` makes
  any of those a host the same way.
- Real sessions: `crates/virt-oxide/tests/session.rs` runs the real app in
  a real X11 (`VO_REAL_SESSION=x11`: Xvfb, a window manager, xdotool) or
  Wayland (`wayland`: headless sway) session against real VMs
  (`ci/real-host.sh guest` gets the kernel they boot), and checks what the
  desktop did with the pointer. CI's `console-session` job runs it. The
  rules it checks are `docs/console-input.md`.

- Work on Will's machines (including reaching the vm-bhyve host) runs on
  vm-reverse-engineering, never on the framework/MINIX dev box (W8).
