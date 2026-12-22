---
inclusion: always
---

# Tech

- Rust (see `rust-toolchain.toml`), GPUI for the UI, libvirt through the
  `virt` crate, own VNC and SPICE clients.
- Linux is the main platform. CI also builds macOS and Windows.
- Checks before every push:

  ```
  cargo fmt --all
  cargo clippy -q --workspace --all-features --all-targets -- -D warnings
  cargo test -q --workspace --all-features --no-fail-fast
  scripts/review
  ```

- The real stack: `crates/vo-core/tests/real_stack.rs` runs the app's own
  code against a real libvirtd and QEMU when `VO_REAL_LIBVIRT` is set. CI's
  `real-stack` job sets it. Locally:

  ```
  VO_REAL_LIBVIRT=qemu:///system cargo test -p vo-core --test real_stack -- --test-threads=1
  ```

- Work on Will's machines (including reaching the vm-bhyve host) runs on
  vm-reverse-engineering, never on the framework/MINIX dev box (W8).
