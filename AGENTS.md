# virt-oxide

A Rust/GPUI libvirt manager that should feel like VMware Workstation and
cover more of libvirt than virt-manager.

## Check before answering

When something breaks, find the cause with read-only checks first: read
the code, the logs, the config, the actual state. Only then suggest a fix.
Never present a guess as a fix or as the cause; if something is a guess,
say so and say what would confirm it.

## The test suite is the harness

The tests are how this project knows it works: every feature has tests,
and everything a user has complained about has a regression test that
would have caught it. A change isn't done until the suite covers it and
passes. If a feature has no test, adding one comes before changing it.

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
  element sets `HoverListenerMode::InputModalityIndependent`; likewise
  `Hitbox::is_hovered` is false after a key press, so the console's grab
  on key press uses `is_hovered_at(window.mouse_position())`. Keys reach an
  ungrabbed console only through `cx.intercept_keystrokes` (they go to the
  main window's focus, and shortcuts run before key listeners). (The console
  no longer grabs on hover; typing keeping the grab is still tested in
  `tests/console.rs`.)
- An element's `on_mouse_move` only fires while the pointer is over it. A
  grabbed console listens with `window.on_mouse_event`, so it sees the
  pointer leave (an absolute pointer then stops moving the guest's, but
  the keyboard stays grabbed). Likewise `capture_any_mouse_up` only fires
  over the element, so the console takes button releases from
  `window.on_mouse_event` and a drag that strays out still ends.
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
- Leaving the window sends no mouse move outside it, only a
  `MouseExitEvent`. A grabbed tablet console listens for that too, for
  Preferences' "leaving lets go"
  (`leaving_the_window_from_the_console_lets_go_only_when_preferences_say_so`).
- A USB tablet is only absolute once the guest drives it (QEMU's `info
  mice`). Before that, and in guests without a driver, the pointer is
  relative and the console locks it (`docs/console-input.md`).

## The real stack

`crates/vo-core/tests/real_stack.rs` runs the app's own code against a real
libvirtd and QEMU when `VO_REAL_LIBVIRT` is set: libvirt must accept what we
define, and consoles must show the guest. Anything the fakes can't prove
belongs there. Locally:

```
VO_REAL_LIBVIRT=qemu:///system cargo test -p vo-core --test real_stack -- --test-threads=1
```

`crates/vo-ui/tests/real_new_vm.rs` clicks New VM through in the real main
window for several OSes on every pool in `VO_REAL_POOLS` (a folder, ZFS and
LVM on CI), boots each VM to a picture, then checks what libvirt resolved
against what was asked for: flash firmware that keeps its variables (not
SEV, TDX or stateless), Secure Boot as asked, and each disk's type and
format matching its volume. Mistakes that only show on a distro's own
firmware files or storage are caught here, not by Will.

CI's `real-host` jobs run both on Ubuntu 24.04 (libvirt 10), Ubuntu 26.04
(libvirt 12) and, in a nested VM, Fedora (SELinux). `ci/real-host.sh setup`
makes any of those a host the same way.

`crates/virt-oxide/tests/session.rs` runs the real app in a real X11
(`VO_REAL_SESSION=x11`: Xvfb, a window manager, xdotool) or Wayland
(`wayland`: headless sway) session against real VMs (`ci/real-host.sh
guest` gets the kernel they boot), and checks what the desktop did with the
pointer. CI's `console-session` job runs it. The rules it checks are
`docs/console-input.md`.

## Regression index

Every complaint so far, and the test that keeps it fixed. Add a row with
each new one.

| Complaint | Test |
|---|---|
| SPICE console didn't work on Fedora | `vo-spice` tests, `console.rs` SPICE tests |
| `screendump` errors spammed for headless VMs | `a_headless_vm_is_not_asked_for_screenshots` |
| Pointer way off on SPICE with scaling | `clicking_in_the_console_grabs_and_clicks_in_the_guest` |
| Tabs didn't work | `tabs_switch_and_close_by_clicking`, `the_tabs_menu_switches_tabs` |
| Menu bar did nothing | `tests/menu_bar.rs`, `vo-core/tests/menu.rs` |
| Library couldn't collapse, resize or scroll | `a_long_library_scrolls`, library sidebar tests |
| Summary flashed before the console | `a_running_vm_opens_on_a_connecting_console_not_its_summary` |
| ISO fields needed a picker | `tests/volume_browser.rs`, `the_wizard_browses_the_hosts_isos` |
| "running" crowded long VM names | `a_long_name_is_cut_short_and_its_state_stays_inside` |
| No Ctrl+Alt+Fn submenu | `vm_send_key_opens_beside_the_item_and_sends_ctrl_alt_f3` |
| Blurry icons | `icons_are_rasterized_at_the_size_they_are_shown` |
| No app icon | `tests/desktop_entry.rs` |
| Disk bus/format hidden, AI-sounding text | `advanced_disk_options_pick_the_bus_and_format`, `wizard_disk` |
| Checkbox didn't look checked | `wizard_ready` snapshot |
| No "edit before starting"; it didn't start the VM | `customizing_opens_settings_and_starts_the_vm_after` |
| No network choice in New VM | `the_network_step_picks_what_the_adapter_joins` |
| SPICE agent channel off by default | `vo-core/tests/new_vm.rs` (`SpiceAgent`) |
| Long errors cut off | `a_long_error_opens_in_full_and_copies` |
| ISO in home folder: Permission denied | `tests/path_access.rs` (vo-core and vo-ui) |
| Installer disc stayed in, CD booted first | `finishing_an_install_ejects_the_installer_once`, `tests/boot.rs` |
| Adding a remote lost This computer; no reorder/remove | `adding_a_remote_keeps_this_computer`, `hosts_move_and_go_and_that_is_remembered` |
| New VM defaulted to a remote host | `the_new_vm_wizard_starts_on_this_computer` |
| Keys needed a click first (later reversed by Will: a click captures, see below) | `the_console_takes_nothing_until_a_click_captures_it` |
| Typing dropped console focus | `the_console_takes_nothing_until_a_click_captures_it`, `a_relative_mouse_is_captured_by_a_click_and_moves_by_what_the_hand_moves` (they type and check the grab holds) |
| `\|` typed `\\`; bhyve Backspace | `sends_scancodes_once_the_server_offers_extended_key_events`, `backspace_and_shifted_symbols_have_scancodes` |
| Help did nothing | `help_explains_each_step`, `help_explains_the_page_that_is_open` |
| Buttons gave no hover/press feedback | `buttons_lighten_under_the_pointer_and_dim_when_pressed` |
| Crosshair over a grabbed console | `the_console_takes_nothing_until_a_click_captures_it` |
| Guest didn't resize with the window (spice-vdagent) | `the_guest_is_asked_to_fit_the_console`, `the_guest_resizes_to_fit_the_console` |
| Library rows squashed in a short window | `rows_keep_their_height_in_a_short_window` |
| Window size not remembered (VMware remembers) | `resizing_the_window_is_remembered`, `open_tabs_come_back_at_the_next_start`, `a_vms_window_comes_back_at_its_last_size` |
| Hosts couldn't fold; no tray | `a_host_folds_shut_and_stays_that_way`, `tests/tray.rs` |
| Wanted an AppImage (release build) | `an_appimage_launches_the_appimage_not_its_mount`, CI `appimage` job |
| Haiku got a virtio disk it can't boot | `haiku_gets_a_disk_and_adapter_it_can_boot_and_use`, `uncommon_oses_get_buses_they_have_drivers_for` |
| Disk moved to SATA clashed with the CD's `sda` | `changing_a_disks_bus_gives_it_a_free_name_on_that_bus`, real stack `libvirt_accepts_a_disk_moved_to_the_cds_bus` |
| Wanted an XML editor (advanced) | `tests/xml_editor.rs`, `a_devices_xml_can_be_read_and_replaced` |
| XP detected as Windows 3.1, NT 4 as Server 2012 | `windows_xp_is_detected_from_its_volume_id`, `old_windows_discs_are_known_by_their_tag_files`, `old_windows_is_guessed_from_its_product_name` |
| XP/2000/9x had no IDE (q35) | `old_windows_gets_the_pc_machine_with_ide` |
| Image chooser had no refresh | `refresh_lists_isos_added_since_the_browser_opened` |
| openSUSE detected as Mageia | `opensuse_is_not_mistaken_for_mageia`, `the_most_specific_volume_pattern_wins` |
| Detection checked on Will's 77-disc ISO collection | `tests/iso_collection.rs` (disc metadata in `tests/common/iso_corpus.rs`, osinfo-db snapshot in `tests/fixtures/osinfo-db`) |
| (CI) Ubuntu QEMU without SPICE refused new VMs | `a_host_without_spice_gets_a_vnc_console`, real stack `libvirt_accepts_every_kind_of_new_vm` |
| "Open a Virtual Machine" did nothing | `tests/open_vm.rs` (`open_a_virtual_machine_imports_the_vmx_you_pick`, `ctrl_o_and_the_file_menu_open_a_vm_too`) |
| Remote hosts had to connect at start; wanted a connection manager | `tests/connections.rs` (`a_saved_remote_host_waits_to_be_connected`, `the_connection_manager_connects_and_remembers_autoconnect`), `remote_hosts_wait_to_be_connected_unless_told_otherwise` |
| Home buttons ran off the window | `home_buttons_stay_inside_the_window` |
| Wanted Windows and macOS builds | CI `macos` and `windows` jobs (build, `--version`, portable crates' tests), `a_socket_pair_carries_bytes_both_ways` |
| MINIX fork (xorriso's `ISOIMAGE` label) detected as ALT 8.2 | `a_disc_nobody_named_is_not_guessed`, `a_named_disc_with_a_default_label_goes_by_its_name` |
| Wizard said "no storage pool, use virsh" though `default` existed | `storage_that_arrives_after_the_wizard_opens_is_offered`, `an_inactive_default_pool_is_started_for_the_disk`, `a_host_without_pools_gets_a_default_one`, real stack `libvirt_starts_and_makes_the_pool_a_new_disk_goes_in` |
| Shifted symbols (`!@#`, `_+`, `\|`, `~`) typed unshifted | `shifted_symbols_keep_shift_held_in_the_guest`, `shift_typed_on_a_real_keyboard_reaches_the_guest` |
| Wanted every network adapter the host's QEMU has | `every_pci_adapter_the_host_qemu_has_is_offered`, `every_adapter_the_hosts_qemu_has_can_be_picked`, `an_adapter_can_be_any_model_the_hosts_qemu_has`, `wizard_network_all_adapters`, real stack `every_adapter_the_host_qemu_offers_is_one_libvirt_takes` |
| Adapter model should be an alphabetical dropdown | `the_adapter_is_picked_from_an_alphabetical_dropdown`, `the_adapter_model_is_an_alphabetical_dropdown`, `adapters_are_listed_in_alphabetical_order`, `wizard_network_adapter_dropdown` |
| Wanted to paste text and have it typed into the guest | `pasted_text_is_typed_into_the_guest`, `a_long_paste_is_typed_in_full_and_in_order`, `pasted_text_is_typed_from_the_vm_menu`, `vo-vnc/tests/typing.rs`, `type_text_dialog` |
| Toolbar labels ran off the side of the window | `toolbar_labels_stay_inside_a_small_window`, `main_window_toolbar_labels` |
| Serial console page stayed after power off; button live with no serial port; no serial settings | `powering_off_leaves_the_serial_console_for_the_summary`, `a_vm_without_a_serial_port_has_its_serial_console_greyed_out`, `serial_console_is_greyed_out_for_a_vm_without_a_serial_port`, `a_serial_console_is_added_and_configured_in_settings`, `vo-model/tests/serial.rs`, `new_vms_have_a_serial_console`, `settings_serial_page`, real stack `a_serial_console_from_settings_opens_on_the_real_vm` |
| Console felt sluggish, "very cpu" (whole screen copied and uploaded per frame) | `a_small_change_in_the_guest_uploads_only_what_changed`, `a_moving_guest_cursor_updates_only_where_it_was_and_is`, `vo-vnc/tests/damage.rs` (incl. `tiles_carry_a_pixel_of_their_neighbours_so_scaling_shows_no_seams`), `main_window_console` and `pop_out_window` snapshots |
| Wanted the guest's sound (SPICE) | `the_guests_sound_is_played_on_the_host`, `without_a_speaker_the_sound_is_not_fetched`, `vo-audio/tests/buffer.rs`, `a_vm_with_a_sound_card_has_sound_to_play`, real stack `a_new_vms_sound_reaches_the_console` |
| "OpenGL scanout": SPICE OpenGL VMs show a black console | `a_spice_opengl_vm_is_offered_off_screen_3d_the_console_can_show` (remote host), `a_spice_opengl_vm_on_this_computer_opens_on_its_console_with_no_note`, `main_window_console_spice_gl_note`, `virgl_on_spice_with_gl_renders_off_screen_so_the_console_shows_it`, `a_spice_gl_vm_is_switched_to_off_screen_3d_keeping_its_render_node`, real stack `libvirt_accepts_a_spice_gl_vm_switched_to_off_screen_3d` |
| Couldn't find a SPICE OpenGL switch ("VM Settings -> Display ??"); wanted it on for virgl/Venus once the console can draw it | `spice_opengl_comes_on_with_3d_and_can_be_unticked`, `a_spice_opengl_vm_opens_ticked_and_can_be_switched_off`, `spice_opengl_cannot_be_ticked_for_a_remote_host`, `spice_opengl_draws_3d_on_spices_own_local_socket_and_switches_back`, `spice_opengl_needs_3d_and_a_spice_display`, `changing_the_render_node_keeps_spice_opengl_on_the_new_node`, `settings_display_spice_gl` snapshot, real stack `libvirt_accepts_spice_opengl_switched_on_and_off_in_settings` |
| SPICE OpenGL console was black (Will's AMD buffer is tiled, no modifier sent) | `a_spice_opengl_display_is_shown_from_its_gpu_buffer`, `vo-spice/tests/gl.rs` (`a_bottom_up_rgbx_buffer_with_padding_is_shown_upright_in_bgra`, `only_the_drawn_part_is_copied`, `a_padded_buffer_is_not_read_from_memory`); the EGL read-back needs a GPU, so it's checked on Will's host |
| SPICE OpenGL console stuck on "Connecting…", "SPICE sent no GPU buffer" (spice-server passes the buffer after the message, with a filler byte) | `a_spice_opengl_display_is_shown_from_its_gpu_buffer` and `the_gl_probe_reports_the_scanout_and_its_buffer` (the fake sends it as spice-server does), `a_gpu_buffer_the_console_cant_show_says_why_and_how_to_get_a_picture` |
| SPICE OpenGL picture upside down (we read SPICE's Y0TOP flag the opposite way to spice-gtk) | `a_buffer_flagged_y0top_is_shown_with_its_first_row_at_the_bottom`, `a_buffer_without_the_y0top_flag_is_shown_with_its_first_row_at_the_top` |
| `--probe-gl` said llvmpipe though the host had a GPU (it printed only the last Vulkan device) | `the_gl_probe_reports_every_vulkan_device` |
| Host row's controls sat on top of "not connected" | `a_hosts_controls_never_sit_on_its_status`, `library_host_controls_hovered` snapshot |
| Wanted to know what QEMU sends for SPICE OpenGL before zero-copy (`--probe-gl`) | `the_gl_probe_reports_the_scanout_and_its_buffer`, `a_display_without_opengl_says_no_scanout_arrived`, `the_gl_probe_reports_a_spice_opengl_vms_scanout`, real stack `the_gl_probe_runs_against_real_qemu` |
| Shared folders needed 9p too | `folders_can_be_shared_over_9p_without_shared_memory`, `a_bhyve_vm_shares_folders_over_9p_passthrough`, `nine_p_folders_made_elsewhere_are_listed`, `a_folder_can_be_shared_over_9p`, `bhyve_shares_folders_over_9p`, `settings_folders_page` snapshot, real stack `libvirt_accepts_shared_folders_over_9p_and_virtiofs` |
| Memory couldn't be typed; wanted MiB/GiB/TiB, MB/GB/TB and sanity checks | `vo-core/tests/memory.rs`, `tests/settings_memory.rs` (`memory_can_be_typed_in_gib_mib_or_gb`, `what_isnt_memory_is_explained_and_not_saved`, `more_memory_than_the_host_has_is_cautioned_but_allowed`), `settings_memory_typed_error` and `settings_memory_over_host` snapshots, `resources_say_how_much_memory_the_host_has`, real stack `the_host_says_how_much_memory_it_has_and_typed_memory_is_taken` |
| Console and Serial console buttons side by side; serial is for debugging, wanted it in the VM menu | `the_toolbar_has_one_button_to_switch_views_and_none_for_serial`, `the_serial_console_is_tucked_in_the_vm_menu_not_the_view_menu`, `main_window_vm_menu` snapshot |
| Tray icon was the full-colour app icon; wanted a monochrome glyph | `the_tray_icon_is_a_monochrome_glyph_the_panel_can_recolour`, `the_tray_shows_the_monochrome_glyph`, `a_build_outside_a_package_gets_an_entry_and_icon`, `tray_glyph` snapshot |
| User guide had no screenshots (wanted markers on them) | `tests/guide.rs` (`docs/images/`, numbered markers via `SnapContext::render_marked`), `a_marker_on_something_not_drawn_fails` |
| Super/Alt+Tab went to the host while the console had the grab (wanted it optional) | `the_desktops_shortcuts_go_to_the_guest_while_the_console_has_the_grab`, `system_keys_can_be_left_with_the_desktop_and_that_is_remembered`, `edit_says_whether_system_keys_go_to_the_vm` |
| Pointing at the console captured it and forwarded moves "like a touchscreen"; mouse capture didn't hold the pointer | `the_console_takes_nothing_until_a_click_captures_it`, `a_relative_mouse_is_captured_by_a_click_and_moves_by_what_the_hand_moves` |
| Captured mouse: host pointer still showed, frozen | `a_relative_mouse_is_captured_by_a_click_and_moves_by_what_the_hand_moves`, `a_tablet_guests_cursor_is_drawn_where_the_pointer_is_once_asked` |
| A USB tablet trapped the mouse in the console (a click confined every pointer) | `a_usb_tablet_never_traps_the_host_pointer`, `the_console_takes_nothing_until_a_click_captures_it` |
| Wanted OVF/OVA import and export working | `tests/ovf_export.rs` (`an_exported_vm_reads_back_as_the_same_vm`, `export_writes_an_ova_with_the_descriptor_first_and_a_manifest_that_checks_out`, `export_to_an_ovf_puts_the_files_beside_it`), `tests/ova.rs` (`an_ovf_is_read_with_the_files_beside_it`, `a_damaged_package_is_caught_by_its_manifest`, `gzipped_disks_are_unpacked_uncompressed`, `a_virtualbox_appliance_keeps_its_os_firmware_and_adapter`), `vo-ui/tests/export_ovf.rs`, `open_a_virtual_machine_imports_an_ovf_you_pick`, real stack `a_vm_exported_to_ova_comes_back_in` |
| Wanted DOS and Windows 9x run the best way QEMU can (emulated), with the engine/architecture picked in an advanced mode | `vo-core/tests/retro_pc.rs` (`dos_and_windows_9x_run_emulated_on_a_pc_of_their_time`, `kvm_can_still_be_picked_and_windows_9x_is_warned`, `a_qemu_without_period_devices_gets_ones_it_has`), `windows_98_is_emulated_and_advanced_picks_the_engine_arch_and_cpu`, `a_dos_boot_floppy_goes_in_the_floppy_drive`, `a_floppy_drive_takes_and_ejects_a_disk_image`, `wizard_ready_windows_98_advanced` and `settings_floppy_page` snapshots, real stack `dos_and_windows_9x_start_as_period_pcs` |
| Wanted to choose the name shared folders are mounted by | `a_folder_is_named_when_it_is_added`, `a_shared_folder_is_renamed_from_its_row`, `a_shared_folder_can_be_renamed`, `a_folder_name_the_guest_cant_use_is_explained`, `a_long_folder_name_is_cut_to_a_tag_virtiofs_takes`, `settings_folders_page` and `settings_folders_renaming` snapshots |
| Wanted clipboard sharing switched off per VM (VMware's Enable copy and paste) | `clipboard_sharing_is_turned_off_on_the_spice_display`, `a_vm_without_spice_has_no_clipboard_to_share`, `with_clipboard_sharing_off_nothing_crosses_either_way`, `clipboard_sharing_is_switched_off_for_this_vm`, `a_vm_without_spice_cannot_switch_clipboard_sharing`, `a_vm_with_clipboard_sharing_off_keeps_its_clipboard_to_itself`, `switching_clipboard_sharing_off_in_settings_stops_it_at_once`, `settings_integration_page` snapshot, real stack `libvirt_keeps_clipboard_sharing_off_and_the_vm_starts` |
| Venus didn't work on SELinux or AppArmor hosts, "not even close"; wanted a setup wizard | `vo-core/tests/host_3d.rs` (made-up Fedora and Ubuntu hosts, the fix script run against them, `apparmor_takes_the_rules_in_libvirts_qemu_profile`), `vo-ui/tests/host_3d.rs`, `host_3d_check` and `host_3d_review` snapshots, real stack `setting_up_3d_on_the_real_host_leaves_it_ready_and_vms_starting` |
| Venus VM refused: "Property 'virtio-vga.venus' not found" (QEMU had no GL display) | `switching_3d_lets_libvirt_pick_the_3d_display_device_again`, `venus_on_a_qemu_without_its_3d_display_says_so_and_offers_setup`, `a_vm_whose_3d_stops_it_powering_on_opens_3d_setup`, `power_on_errors_about_3d_are_recognised` |
| 3D setup turned libvirt's seccomp sandbox off for the whole host ("we CANNOT"); wanted it per VM | `venus_keeps_qemus_sandbox_except_starting_the_render_server`, `venus_leaves_hand_made_qemu_arguments_alone`, `setup_fixes_fedora_and_reads_the_host_back` (qemu.conf untouched), real stack `a_venus_vm_runs_with_libvirts_sandbox_except_spawn` |
| Per-VM seccomp should come from a QEMU wrapper that overrides libvirt's `-sandbox` from a flag in the VM's XML | `the_qemu_wrapper_lets_only_flagged_vms_start_the_render_server`, `venus_vms_from_before_the_wrapper_move_to_it`, `venus_on_a_host_without_the_qemu_wrapper_says_so_and_offers_setup`, `setup_fixes_fedora_and_reads_the_host_back` (wrapper installed), real stack `a_venus_vm_runs_with_libvirts_sandbox_except_spawn` |
| Venus VM booted but `vulkaninfo` said ERROR_OUT_OF_HOST_MEMORY: the render server was killed for `setpgid` (QEMU's `elevateprivileges`) | `the_qemu_wrapper_lets_only_flagged_vms_start_the_render_server`, `a_changed_qemu_wrapper_is_installed_again`, real stack `a_venus_vm_runs_with_libvirts_sandbox_except_spawn` |
| Venus should say plainly it lowers security, link seccomp docs (our wiki page on why it matters), not for security research | `the_venus_warning_links_to_the_wikis_page_on_the_sandbox`, `choosing_venus_says_it_lowers_the_vms_security`, `setting_up_venus_says_it_lowers_the_vms_security`, `the_guide_says_venus_lowers_a_vms_security`, `settings_display_venus` and `host_3d_review` snapshots |
| An out-of-date wrapper (version 1) let a Venus VM start with Venus silently broken | `powering_on_a_venus_vm_without_the_current_wrapper_opens_3d_setup`, `a_changed_qemu_wrapper_is_installed_again` |
| (CI) 3D setup tests failed on macOS (GNU `stat -c`, `sed -i`) | `vo-core/tests/host_3d.rs` on the `macos` job |
| Shared memory wasn't turned on for shared folders; wanted it done intuitively | `a_virtiofs_folder_switches_private_memory_to_shared`, `shared_memory_is_needed_by_virtiofs_and_can_be_switched`, `numa_cells_that_share_memory_count_as_shared`, `a_virtiofs_folder_turns_on_shared_memory_and_says_so`, `a_vm_whose_virtiofs_folder_lacks_shared_memory_gets_it`, `shared_memory_is_ticked_on_the_memory_page`, `settings_memory_shared_for_folders` and `settings_folders_page` snapshots |
| No scrollbars on long lists (ISO chooser especially) | `a_long_iso_list_has_a_scrollbar_to_drag`, `a_short_iso_list_has_no_scrollbar`, `volume_browser_scrollbar` and `wizard_network_adapter_dropdown` snapshots |
| (CI) RPM stopped building when the tray's symbolic icon was added | `every_file_the_rpm_installs_is_listed_in_it` |
| (CI) Windows tests hung for six hours; a handshake time limit stayed on there and ended idle consoles | `an_idle_guest_keeps_its_console_after_the_handshake` (vo-spice and vo-vnc), `a_display_without_opengl_says_no_scanout_arrived`, CI `windows` job |
| Threads can't push tags (HTTP 403); wanted a button that does | `every_version_without_a_tag_is_offered_for_tagging`, `.github/workflows/release.yml` |
| Wanted to save a VM somewhere, from the VM menu | `vo-core/tests/saved_vm.rs` (`a_saved_vm_opens_elsewhere_exactly_as_it_was`, `a_saved_vm_opened_beside_the_original_is_a_copy_with_its_own_identity`, `saving_again_never_writes_over_an_earlier_save`), `a_vm_is_saved_to_a_folder_and_opened_again`, `vo-ui/tests/save_to_folder.rs`, real stack `a_vm_saved_to_a_folder_opens_again_and_starts` |
| Wanted releases on GitHub, with whole-number versions (v1, v2, v3) per feature | `this_version_can_be_tagged_and_has_release_notes`, `a_tag_that_is_not_this_version_is_refused`, `cutting_a_version_bumps_and_pushes_it`, `losing_the_race_to_a_version_leaves_nothing_behind`, `.github/workflows/release.yml` |
| Tag versions button failed: "refusing to allow a GitHub App to create or update workflow ... without `workflows` permission" (GITHUB_TOKEN can't tag v1) | `the_tag_versions_button_pushes_tags_with_the_release_token`, `only_the_newest_tag_is_the_one_released` |
| Wanted it published somewhere that updates by itself (Copr) | `copr_can_make_the_source_rpm`, CI `rpm` job (runs `.copr/Makefile` on Fedora) |
| New UEFI VM got Ubuntu's AMD SEV firmware (a ROM), which AppArmor refused at power on | `uefi_asks_for_firmware_that_keeps_its_variables`, `the_firmware_preview_never_names_confidential_builds`, real stack `libvirt_gives_a_new_uefi_vm_ordinary_firmware`, real host `new_vms_made_in_the_wizard_boot_on_this_hosts_firmware_and_storage` (CI `real-host` on Ubuntu 24.04, 26.04 and Fedora) |
| qcow2 offered on a ZFS zvol ("if it's a zvol you shouldn't let me choose qcow2") | `a_new_disk_on_zfs_or_lvm_is_a_raw_block_device`, `vo-model/tests/block_disks.rs`, `a_zfs_pool_offers_no_qcow2_and_gets_a_block_device`, `a_new_disk_on_zfs_is_raw_without_a_choice`, `a_disk_added_on_zfs_is_a_raw_block_device`, `pools_that_cant_make_disks_are_not_offered`, `a_clone_gets_its_own_copy_of_a_block_device`, real host `new_vms_made_in_the_wizard_boot_on_this_hosts_firmware_and_storage` (ZFS and LVM pools) |
| Grabbed tablet console said "Ctrl+Alt to release input" though the pointer wasn't held | `the_status_bar_says_only_what_the_vm_really_has_of_a_tablet_console`, `a_held_mouse_is_named_in_the_status_bar_with_the_way_out` |
| Wanted a tab right-click menu: close others / left / right, pop out | `right_clicking_a_tab_closes_the_other_tabs`, `right_clicking_a_tab_closes_the_tabs_to_its_left`, `right_clicking_a_tab_closes_the_tabs_to_its_right`, `right_clicking_a_tab_can_close_just_that_tab`, `the_tab_menu_greys_out_closing_tabs_that_are_not_there`, `home_has_no_tab_menu`, `right_clicking_a_tab_pops_it_out_and_brings_it_back`, `main_window_tab_menu` snapshot |
| Wanted Preferences: light/dark (or the desktop's) and changeable hot keys, release keys included | `tests/preferences.rs` (`preferences_opens_from_the_edit_menu_and_ctrl_p`, `light_dark_or_the_desktops_look_is_chosen_and_remembered`, `a_shortcut_is_changed_by_pressing_the_new_keys`, `the_release_keys_are_picked_and_need_at_least_two`, `cancel_changes_nothing`), `the_release_keys_set_in_preferences_take_input_back`, `vo-core/tests/hotkeys.rs`, `preferences_workspace`, `preferences_hot_keys` and `preferences_input_light` snapshots, guide `preferences` |
| Hard disk page couldn't change the format (qcow2/raw), the type (file/block device) or the image (wanted a picker) | `tests/settings_disk.rs` (`the_format_is_changed_to_what_libvirt_reads_in_the_image`, `a_format_that_isnt_whats_in_the_image_is_explained_and_not_saved`, `a_block_device_is_raw_and_says_why_qcow2_is_not_offered`, `a_file_is_not_opened_as_a_block_device`, `the_image_is_typed_or_browsed_for`), `settings_browses_the_hosts_disk_images_for_a_hard_disk`, `a_remote_hosts_disk_is_picked_from_the_hosts_paths`, `vo-model/tests/block_disks.rs`, `settings_disk_page`, `settings_disk_block_device` and `settings_disk_wrong_format` snapshots, real stack `libvirt_reads_an_images_format_from_its_contents_and_takes_the_switch` |
| Keyboard left the VM as soon as the pointer left the console (wanted VMware's focus; leaving letting go is now an off-by-default preference) | `the_keyboard_stays_with_the_vm_when_the_pointer_leaves`, `leaving_the_console_lets_go_when_preferences_say_so`, `leaving_the_console_releases_the_keyboard_only_when_ticked`, `preferences_input_light` snapshot |
| A VM libvirt refused to define said only that it couldn't power on | `a_vm_the_host_could_not_make_says_why_not_that_it_cant_power_on` |
| Mouse stayed locked in the console with a USB tablet | `leaving_the_window_from_the_console_lets_go_only_when_preferences_say_so`, real sessions `the_console_holds_the_pointer_only_for_a_relative_mouse_and_lets_go_as_vmware_does` (X11 and Wayland, CI `console-session`), `docs/console-input.md` |
| Versions were numbered before real hosts had checked them | `a_version_waits_for_ci_to_pass_on_its_commit` |
| (Real-host CI) New VM opened before the host reported its firmware made Windows 11 a BIOS VM | `firmware_the_host_reports_after_the_wizard_opens_is_used`, real host `new_vms_made_in_the_wizard_boot_on_this_hosts_firmware_and_storage` |
| Typing with the pointer over the VM didn't take focus (wanted VMware's grab on key press; the first key reaches the VM, shortcuts included) | `typing_with_the_pointer_over_the_console_sends_the_keys_to_the_vm`, `the_grab_shortcut_over_the_console_grabs_without_typing_it`, `typing_in_a_dialog_over_the_console_stays_in_the_dialog`, `the_console_takes_nothing_until_a_click_captures_it` (pointing alone still takes nothing), `preferences_input_light` snapshot, real sessions `the_console_holds_the_pointer_only_for_a_relative_mouse_and_lets_go_as_vmware_does`, `docs/console-input.md` rule 3 |
| Wanted the host pointer hidden over a tablet guest (both cursors showed with Haiku) | `with_the_option_on_a_tablet_console_hides_the_host_pointer_while_over_it`, `the_option_doesnt_hide_the_pointer_for_a_console_without_a_tablet_cursor`, `hiding_the_host_pointer_over_a_vm_is_off_until_ticked_and_remembered`, `preferences_input_light` snapshot, `docs/console-input.md` rule 8 |
| Disconnecting/reconnecting a host on purpose: wanted it on a host's right-click and in the Connection Manager; a dropped host should be handled better (a lost host couldn't be told to stop trying, its retries brought the notice back, its tabs showed the VM powered off, consoles didn't come back, and it wasn't retried for 15 s after a drop or was retried every 2 s if never reached) | `right_clicking_a_host_connects_and_disconnects_it`, `the_host_menu_sets_connect_at_start_moves_and_removes`, `clicking_elsewhere_closes_the_host_menu`, `a_lost_host_keeps_its_tabs_and_says_it_is_reconnecting`, `a_lost_host_is_reconnected_and_its_tabs_come_back`, `a_lost_host_can_be_disconnected_so_it_stops_trying`, `the_lost_page_disconnects_too`, `losing_a_host_is_said_once_not_at_every_retry`, `a_lost_host_can_be_reconnected_or_disconnected_in_the_manager`, `an_unreachable_host_is_tried_again_less_and_less_often`, `a_lost_host_reconnects_by_itself_when_it_comes_back`, `library_host_menu`, `main_window_host_lost` and `connection_manager` snapshots |
| Saving a VM with a CPU topology failed: "CPU topology doesn't match maximum vcpu count"; wanted cores/threads under Advanced, idiot-proofed | `vo-model/tests/cpu.rs` (`changing_only_the_vcpu_count_keeps_the_topology_matching_it`), `tests/settings_processors.rs` (`changing_only_the_count_keeps_the_topology_matching_it`, `advanced_sets_processors_cores_and_threads_and_the_count_follows`), `settings_processors_advanced` snapshot, real stack `libvirt_accepts_a_new_processor_count_on_a_vm_with_a_topology` |

## Checks

```
cargo fmt --all
cargo clippy -q --workspace --all-features --all-targets -- -D warnings
cargo test -q --workspace --all-features --no-fail-fast
```

Accepting snapshots: run the tests with `UPDATE_SNAPSHOTS=1`, delete
`crates/vo-ui/tests/snapshots/*.new.png` and `*.diff.png`, and restore
`connect_dialog_*.png` with `git checkout` (they re-encode spuriously).

The user guide's pictures (`docs/images/`) are screenshot tests too
(`crates/vo-ui/tests/guide.rs`): numbered markers are drawn on elements by
`debug_selector`, in the order of the guide's numbered list under each
picture. When a UI change moves them, accept the new images the same way and
check the guide's lists still match.

## Git

Push straight to `main`; no pull requests.

Every meaningful feature change gets the next whole-number version (v1, v2,
v3). After committing the feature with its tests passing, push it, wait for
CI to pass on that commit, then number it:

```
git pull --rebase origin main
git push origin HEAD:main
# CI passes on GitHub (real-host and console-session jobs included)
packaging/release.sh cut "What people can do now, in a sentence."
```

`cut` refuses to number a commit CI hasn't passed on. It bumps, commits and
pushes `main`. Fixes, tests, docs and refactoring alone
get no version: push those as usual. Don't create or push tags, and don't
start the "Tag versions" workflow: Will does that, and publishes the draft
release it makes. Details: "Versions and releases" in CONTRIBUTING.md.
