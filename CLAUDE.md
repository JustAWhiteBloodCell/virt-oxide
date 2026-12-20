# virt-oxide

A Rust/GPUI libvirt manager that should feel like VMware Workstation and
cover more of libvirt than virt-manager.

## UX is the top priority

- Every UX bug that gets reported gets a regression test **before** the fix:
  write the test, watch it fail for the reported reason, then fix it. Name
  the test after the behaviour the user expects, not the bug
  (`typing_keeps_the_console_grabbed`, not `fix_focus_bug`).
- Visual changes get a screenshot test (`vo_snap::assert_snapshot!`).
  Review every changed PNG before accepting it.
- Interaction bugs get a GPUI test that drives the real view: find elements
  with `debug_selector` + `cx.debug_bounds(id)`, then `simulate_click`,
  `simulate_mouse_move`, `simulate_keystrokes` or `simulate_resize`.
- Never delete or weaken an existing regression test to get green.

Known traps, each covered by a test:

- GPUI's `on_hover` treats a key press as the pointer leaving unless the
  element sets `HoverListenerMode::InputModalityIndependent` (console grab,
  `tests/console.rs`).
- Rows in a flex column shrink unless they are `flex_none()` (library,
  `tests/hosts.rs`).
- A flex child that holds long text needs `min_w_0()` or it widens the
  layout (notices, library names).
- `hover` can only be set once per element: shared buttons in
  `widgets.rs` take their hover colours as arguments.
- Controls drawn with `.invisible()` + `group_hover` have no bounds until
  the pointer is over their group; tests move the pointer there first.

## Checks

```
cargo fmt --all
cargo clippy -q --workspace --all-features --all-targets -- -D warnings
cargo test -q --workspace --all-features --no-fail-fast
```

Accepting snapshots: run the tests with `UPDATE_SNAPSHOTS=1`, delete
`crates/vo-ui/tests/snapshots/*.new.png` and `*.diff.png`, and restore
`connect_dialog_*.png` with `git checkout` (they re-encode spuriously).

## Git

Push straight to `main`; no pull requests.
