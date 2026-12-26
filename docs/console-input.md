# Console input

How a VM's console takes and gives back the keyboard and mouse. It follows
VMware Workstation. Each rule below has a test that drives it, named beside
it. Tests in `crates/vo-ui/tests/console.rs` drive the real view with GPUI's
simulated input. `crates/virt-oxide/tests/session.rs` runs the real app in a
real X11 session (Xvfb with openbox) and a real Wayland session (headless
sway) against real VMs, and checks what the desktop did with the pointer.
CI's `console-session` job runs it.

## Words

- **Grab**: the console has the keyboard and mouse. Keys and clicks go to
  the guest.
- **Absolute pointer**: the guest takes positions, so its cursor goes where
  the host's is. A USB tablet the guest drives, QEMU's VMware mouse
  (vmmouse, which Linux guests drive on KVM hosts), a VNC console, or SPICE
  in client mouse mode.
- **Relative pointer**: the guest takes motion, so its cursor moves by what
  the hand moves. A PS/2 mouse, or a USB tablet the guest has no driver for.

## Rules

1. **Pointing captures nothing.** Moving the pointer over the console sends
   the guest nothing and grabs nothing. No crosshair is shown.
   (`the_console_takes_nothing_until_a_click_captures_it`)
2. **A click, or Ctrl+G, grabs.** The click also reaches the guest, where
   it was made. (`clicking_in_the_console_grabs_and_clicks_in_the_guest`)
3. **A key pressed with the pointer over the console grabs**, and that key
   reaches the guest with the modifiers held with it (VMware's "Grab
   keyboard and mouse input on key press"). The app's shortcuts go to the
   guest too, except Ctrl+G, Send Ctrl+Alt+Del, Full Screen and the
   full-screen switch between powered-on VM tabs, which work as they do
   while grabbed. Modifiers alone grab nothing, so letting go of
   Ctrl+Alt over the console doesn't grab again. A dialog or the palette
   over the console keeps its keys.
   (`typing_with_the_pointer_over_the_console_sends_the_keys_to_the_vm`,
   `the_grab_shortcut_over_the_console_grabs_without_typing_it`,
   `typing_in_a_dialog_over_the_console_stays_in_the_dialog`; real
   sessions: the session test)
4. **Ctrl+Alt lets go**, whatever the pointer is. Typing never lets go,
   including Shift and keys GPUI reports oddly, such as Shift+1 as `!`.
   (`the_console_takes_nothing_until_a_click_captures_it`,
   `shifted_symbols_keep_shift_held_in_the_guest`)
5. **While grabbed, every key goes to the guest**, the app's shortcuts
   included. The desktop's own shortcuts, such as Super and Alt+Tab, go
   too, unless Edit > Send System Keys to the VM is off.
   (`the_desktops_shortcuts_go_to_the_guest_while_the_console_has_the_grab`,
   `system_keys_can_be_left_with_the_desktop_and_that_is_remembered`)
6. **An absolute pointer is never held.** The host pointer is neither
   locked nor confined, and leaves the console freely. It moves the
   guest's cursor while it is over the console. Leaving keeps the keyboard
   with the VM until Ctrl+Alt, a click elsewhere or switching windows.
   Preferences > Input can make leaving the console, or the window, let go
   instead (VMware's "Ungrab when cursor leaves window"), unless a button
   is held: a drag keeps going at the edge.
   (`a_usb_tablet_never_traps_the_host_pointer`,
   `the_keyboard_stays_with_the_vm_when_the_pointer_leaves`,
   `leaving_the_console_lets_go_when_preferences_say_so`,
   `leaving_the_window_from_the_console_lets_go_only_when_preferences_say_so`;
   real sessions:
   `the_console_holds_the_pointer_only_for_a_relative_mouse_and_lets_go_as_vmware_does`)
7. **A relative pointer is locked in the console while grabbed**, and only
   while the window is in front. Its motion goes to the guest, and the
   host's cursor is hidden while the guest draws its own. It stays until
   Ctrl+Alt.
   (`a_relative_mouse_is_captured_by_a_click_and_moves_by_what_the_hand_moves`;
   real sessions: the same session test)
8. **Hiding the host pointer is an option, off by default.** With
   Preferences > Input's "Hide the host pointer over a virtual machine that
   has input" ticked, a grabbed console with an absolute pointer hides the
   host's cursor while it is over the guest's screen, so only the guest's
   shows. Nothing is locked or confined. The cursor comes back on leaving
   the screen, Ctrl+Alt, a click elsewhere, switching windows or the
   console closing. It stays shown when the guest's cursor isn't in the
   picture (a SPICE guest that hasn't sent its cursor shape).
   (`with_the_option_on_a_tablet_console_hides_the_host_pointer_while_over_it`,
   `the_option_doesnt_hide_the_pointer_for_a_console_without_a_tablet_cursor`,
   `hiding_the_host_pointer_over_a_vm_is_off_until_ticked_and_remembered`)
9. **A tablet (or vmmouse) counts as absolute only once the guest drives it.** QEMU
   makes a USB tablet the active mouse only when the guest's USB driver
   polls it. Until then (the BIOS, firmware menus, an installer's early
   boot, or a guest with no USB tablet driver, such as MINIX) QEMU uses the
   PS/2 mouse, so the pointer is relative and rule 7 applies. The console
   goes by what QEMU says, not by whether the VM has a tablet. The session
   test waits for QEMU's `info mice` to show the tablet active before it
   checks rule 6.

## What can't be faked

GPUI's simulated input can't show what the desktop does with the host
pointer: whether a lock or confine was asked for, whether the compositor
granted it, and whether the pointer can leave. Only the session test sees
that:

- On X11 it reads the host pointer's position with `xdotool` after trying
  to move it out of the window.
- On Wayland it watches the app's own protocol traffic (`WAYLAND_DEBUG`)
  for `lock_pointer` and `confine_pointer`, and drives the seat with a
  virtual pointer and keyboard that last the whole test.

A window that isn't in front holds nothing (rule 7). Under X11 that needs a
window manager, and on Wayland a keyboard on the seat. The session test
provides both.
