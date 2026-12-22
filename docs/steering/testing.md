---
inclusion: always
---

# Tests (T)

The tests are how this project knows it works: every feature has tests, and
everything a user has complained about has a regression test that would have
caught it. A change isn't done until the suite covers it and passes. If a
feature has no test, adding one comes before changing it.

| ID | Rule | Check |
| --- | --- | --- |
| T1 | Every reported UX bug gets a regression test **before** the fix: write the test, watch it fail for the reported reason, then fix it. Every feature has tests. | Model: a fix with no new or changed test |
| T2 | Name a test after the behaviour the user expects (`typing_keeps_the_console_grabbed`), not the bug (`fix_focus_bug`). | Model |
| T3 | Never delete or weaken an existing regression test to get green. | Test: every test named in `regressions.md` exists. Script: a removed test function or a new `#[ignore]`. Model: a weakened assertion |
| T4 | Each complaint adds a row to [regressions.md](regressions.md). | Model |
| T5 | A visual change gets a screenshot test (`vo_snap::assert_snapshot!`), and every changed PNG is looked at before it's accepted. | Script: a warning when `crates/vo-ui/src` changes and no snapshot does |
| T6 | Anything the fakes can't prove belongs in the real stack (`crates/vo-core/tests/real_stack.rs`), or the real-host and real-session tests; [tech.md](tech.md) says what each runs. | Model |
| T7 | An interaction bug gets a GPUI test that drives the real view: find elements with `debug_selector` + `cx.debug_bounds(id)`, then `simulate_click`, `simulate_mouse_move`, `simulate_keystrokes` or `simulate_resize`. | Model |

## Snapshots

Accepting snapshots: run the tests with `UPDATE_SNAPSHOTS=1`, delete
`crates/vo-ui/tests/snapshots/*.new.png` and `*.diff.png`, and restore
`connect_dialog_*.png` with `git checkout` (they re-encode spuriously).

The user guide's pictures (`docs/images/`) are screenshot tests too
(`crates/vo-ui/tests/guide.rs`): numbered markers are drawn on elements by
`debug_selector`, in the order of the guide's numbered list under each
picture. When a UI change moves them, accept the new images the same way and
check the guide's lists still match.
