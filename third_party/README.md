# Patched dependencies

- `virt/`: the `virt` crate 0.5.0 from crates.io (LGPL-2.1, see
  `virt/COPYING`), with `src/event.rs` defining `RawFd` as a C int off
  unix so it builds on Windows. Search for "virt-oxide patch". Drop it
  once upstream builds on Windows.
