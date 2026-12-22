---
inclusion: always
---

# Structure

The crates and what each one holds are in
[CONTRIBUTING.md](../../CONTRIBUTING.md#how-the-code-is-laid-out). In short:
`vo-model` (domain XML), `vo-core` (view models and planners, no GUI),
`vo-libvirt` (libvirt and a fake), `vo-vnc` and `vo-spice` (console clients
and fake servers), `vo-ui` (GPUI views), `vo-snap` (screenshot tests),
`virt-oxide` (the binary).

- Tests live in each crate's `tests/`. Screenshots are in
  `crates/vo-ui/tests/snapshots/`, the guide's pictures in `docs/images/`.
- User docs: `README.md`, `docs/guide.md`, and the wiki in `docs/wiki/`.
- Behaviour copied from VMware or virt-manager is logged, with its source, in
  `docs/reference-log.md` (R2).
