---
inclusion: fileMatch
fileMatchPattern: ["crates/vo-ui/**"]
---

# UI behaviour (B)

| ID | Rule | Check |
| --- | --- | --- |
| B1 | Every button gives hover and press feedback, and every button does something. Use the shared buttons in `widgets.rs`. | Model |
| B2 | Long lists scroll and show a scrollbar. Rows keep their height in a short window. Nothing runs off the side of a small window. | Model |
| B3 | App shortcuts are bound only by `vo_ui::hotkeys::bind`. A new shortcut is a `vo_core::hotkeys::Hotkey` plus its action. | Test: `KeyBinding::new` anywhere else |
| B4 | A control the VM's state or hardware can't use is greyed out, not hidden and not live. | Model |
| B5 | The GPUI traps below each have a test. Keep them passing. | Tests |

## GPUI traps

- GPUI's `on_hover` treats a key press as the pointer leaving unless the
  element sets `HoverListenerMode::InputModalityIndependent`. (The console
  no longer grabs on hover; typing keeping the grab is still tested in
  `tests/console.rs`.)
- An element's `on_mouse_move` only fires while the pointer is over it. A
  grabbed console listens with `window.on_mouse_event`, so it sees the
  pointer leave (an absolute pointer then lets go).
- Rows in a flex column shrink unless they are `flex_none()` (library,
  `tests/hosts.rs`).
- A flex child that holds long text needs `min_w_0()` or it widens the
  layout (notices, library names).
- `hover` can only be set once per element: shared buttons in
  `widgets.rs` take their hover colours as arguments.
- GPUI on Linux reports Shift+1 as the key `!` with no Shift (it keeps
  Shift only for letters). The console never takes a key press as a
  modifier release (`tests/console.rs`).
- App shortcuts are bound only by `vo_ui::hotkeys::bind`, from the user's
  Preferences > Hot Keys: rebinding replaces every `virt_oxide::` binding,
  so one made elsewhere with `KeyBinding::new` is lost. A new shortcut is a
  `vo_core::hotkeys::Hotkey` plus its action; menus, the palette and tooltips
  read its label from there (`tests/preferences.rs`).
- Controls drawn with `.invisible()` + `group_hover` have no bounds until
  the pointer is over their group; tests move the pointer there first.
