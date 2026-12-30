//! The menu bar: what each menu lists, and which items the open VM's
//! state allows.

use vo_core::menu::{Menu, MenuContext, menus};
use vo_core::palette::Command;
use vo_core::scaling::{Scaling, Stretch};
use vo_model::PowerState;

fn ctx(state: Option<PowerState>) -> MenuContext {
    MenuContext {
        vm_state: state,
        tabs: if state.is_some() {
            vec!["win11-dev".into()]
        } else {
            vec![]
        },
        active_tab: state.map(|_| 0),
        library_open: true,
        toolbar_labels: false,
        serial: true,
        serial_shown: false,
        popped_out: false,
        autostart: false,
        tray: false,
        system_keys: true,
        scaling: Default::default(),
        guest_resizes: true,
        hotkeys: Default::default(),
    }
}

fn menu<'a>(all: &'a [Menu], title: &str) -> &'a Menu {
    all.iter().find(|m| m.title == title).expect(title)
}

fn enabled(m: &Menu) -> Vec<&str> {
    m.items
        .iter()
        .filter(|i| i.enabled)
        .map(|i| i.label.as_str())
        .collect()
}

#[test]
fn the_bar_has_six_menus_in_vmware_order() {
    let all = menus(&ctx(None));
    let titles: Vec<&str> = all.iter().map(|m| m.title).collect();
    assert_eq!(titles, ["File", "Edit", "View", "VM", "Tabs", "Help"]);
}

#[test]
fn file_and_edit_hold_the_app_commands() {
    let all = menus(&ctx(None));
    let file = menu(&all, "File");
    assert_eq!(
        enabled(file),
        [
            "New Virtual Machine…",
            "Open…",
            "Connect to Host…",
            "Connection Manager…",
            "Quit"
        ]
    );
    assert_eq!(file.items[0].shortcut.as_deref(), Some("Ctrl+N"));
    assert_eq!(file.items[0].command, Command::NewVm);
    assert_eq!(file.items[1].shortcut.as_deref(), Some("Ctrl+O"));
    assert_eq!(file.items[1].command, Command::OpenVm);
    let edit = menu(&all, "Edit");
    assert_eq!(
        enabled(edit),
        [
            "Command Palette…",
            "Virtual Network Editor",
            "Virtual Storage Manager",
            "Set Up 3D Acceleration…",
            "Send System Keys to the VM",
            "Preferences…"
        ]
    );
}

#[test]
fn with_no_vm_open_its_commands_are_greyed_out_not_hidden() {
    let all = menus(&ctx(None));
    let vm = menu(&all, "VM");
    assert!(vm.items.len() >= 8);
    assert!(enabled(vm).is_empty());
    assert!(
        menu(&all, "File")
            .items
            .iter()
            .any(|i| i.label == "Close Tab" && !i.enabled)
    );
}

#[test]
fn the_vm_menu_follows_the_power_state() {
    let all = menus(&ctx(Some(PowerState::Running)));
    assert_eq!(
        enabled(menu(&all, "VM")),
        [
            "Pause",
            "Shut Down",
            "Power Off",
            "Restart Guest",
            "Reset",
            "Send Ctrl+Alt+Del",
            "Send Key",
            "Type Text…",
            "Serial Console",
            "Settings…",
            "Start with Host",
            "Snapshot Manager…",
            "Configuration History…"
        ]
    );
    let off = menus(&ctx(Some(PowerState::ShutOff)));
    assert_eq!(
        enabled(menu(&off, "VM")),
        [
            "Power On",
            "Settings…",
            "Start with Host",
            "Snapshot Manager…",
            "Configuration History…",
            "Clone…",
            "Save to Folder…",
            "Delete…"
        ]
    );
    let paused = menus(&ctx(Some(PowerState::Paused)));
    assert!(enabled(menu(&paused, "VM")).contains(&"Resume"));
}

#[test]
fn view_switches_console_and_summary_only_for_a_running_vm() {
    let running = menus(&ctx(Some(PowerState::Running)));
    assert_eq!(
        enabled(menu(&running, "View")),
        [
            "Library",
            "Show Toolbar Labels",
            "Console",
            "Summary",
            "Full Screen",
            "Open in New Window",
            "Autofit Guest",
            "Stretch Guest",
            "Sharp Pixels",
            "Switch Light/Dark Theme"
        ]
    );
    let off = menus(&ctx(Some(PowerState::ShutOff)));
    assert_eq!(
        enabled(menu(&off, "View")),
        [
            "Library",
            "Show Toolbar Labels",
            "Open in New Window",
            "Switch Light/Dark Theme"
        ]
    );
}

#[test]
fn a_vm_tab_pops_out_into_its_own_window_and_back() {
    let home = menus(&ctx(None));
    let item = |all: &[Menu], c| {
        menu(all, "View")
            .items
            .iter()
            .find(|i| i.command == c)
            .cloned()
            .unwrap()
    };
    assert!(!item(&home, Command::PopOut).enabled, "Home stays put");
    let mut popped = ctx(Some(PowerState::Running));
    popped.popped_out = true;
    let back = item(&menus(&popped), Command::PopOut);
    assert_eq!(back.label, "Bring Back to Tab");
    assert!(back.enabled);
}

#[test]
fn tabs_lists_home_and_every_open_tab_with_the_current_one_checked() {
    let c = MenuContext {
        vm_state: Some(PowerState::Running),
        tabs: vec!["win11-dev".into(), "arch-gpu".into()],
        active_tab: Some(1),
        library_open: true,
        toolbar_labels: false,
        serial: true,
        serial_shown: false,
        popped_out: false,
        autostart: false,
        tray: false,
        system_keys: true,
        scaling: Default::default(),
        guest_resizes: true,
        hotkeys: Default::default(),
    };
    let all = menus(&c);
    let tabs = menu(&all, "Tabs");
    let labels: Vec<&str> = tabs.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Home", "win11-dev", "arch-gpu", "Close Tab"]);
    let checked: Vec<bool> = tabs.items.iter().map(|i| i.checked).collect();
    assert_eq!(checked, [false, false, true, false]);
    assert_eq!(tabs.items[0].command, Command::SelectTab(None));
    assert_eq!(tabs.items[2].command, Command::SelectTab(Some(1)));
    assert!(tabs.items[3].separator_before);
}

#[test]
fn help_has_about_and_a_way_to_report_problems() {
    let all = menus(&ctx(None));
    assert_eq!(
        enabled(menu(&all, "Help")),
        ["Report a Problem…", "About virt-oxide"]
    );
}

#[test]
fn start_with_host_is_ticked_when_autostart_is_on() {
    let item = |c: &MenuContext| {
        menus(c)
            .into_iter()
            .find(|m| m.title == "VM")
            .unwrap()
            .items
            .into_iter()
            .find(|i| i.command == Command::ToggleAutostart)
            .unwrap()
    };
    assert!(!item(&ctx(None)).enabled, "no VM open");
    let mut c = ctx(Some(PowerState::ShutOff));
    let off = item(&c);
    assert_eq!(off.label, "Start with Host");
    assert!(off.enabled && !off.checked);
    c.autostart = true;
    assert!(item(&c).checked);
}

#[test]
fn send_key_holds_the_combinations_the_host_would_keep() {
    use vo_core::palette::SendKey;
    let all = menus(&ctx(Some(PowerState::Running)));
    let send = menu(&all, "VM")
        .items
        .iter()
        .find(|i| i.label == "Send Key")
        .expect("Send Key");
    let labels: Vec<&str> = send.submenu.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels.len(), 15);
    assert_eq!(
        &labels[..3],
        ["Ctrl+Alt+Backspace", "Ctrl+Alt+Del", "Ctrl+Alt+F1"]
    );
    assert_eq!(labels[13], "Ctrl+Alt+F12");
    assert_eq!(labels[14], "Print Screen");
    assert!(send.submenu.iter().all(|i| i.enabled));
    assert_eq!(
        send.submenu[4].command, // F3
        Command::SendKey(SendKey::CtrlAltF(3))
    );
    // Greyed out, with its keys, when the VM isn't running.
    let off = menus(&ctx(Some(PowerState::ShutOff)));
    let send = menu(&off, "VM")
        .items
        .iter()
        .find(|i| i.label == "Send Key")
        .unwrap();
    assert!(!send.enabled);
    assert_eq!(send.submenu.len(), 15);
}

#[test]
fn send_key_presses_x11_keysyms_in_order() {
    use vo_core::palette::SendKey;
    assert_eq!(SendKey::CtrlAltDel.keysyms(), [0xffe3, 0xffe9, 0xffff]);
    assert_eq!(
        SendKey::CtrlAltBackspace.keysyms(),
        [0xffe3, 0xffe9, 0xff08]
    );
    assert_eq!(SendKey::CtrlAltF(1).keysyms(), [0xffe3, 0xffe9, 0xffbe]);
    assert_eq!(SendKey::CtrlAltF(12).keysyms(), [0xffe3, 0xffe9, 0xffc9]);
    assert_eq!(SendKey::PrintScreen.keysyms(), [0xff61]);
}

#[test]
fn file_offers_minimize_to_tray_when_there_is_a_tray() {
    let label = |c: &MenuContext| {
        let all = menus(c);
        menu(&all, "File")
            .items
            .iter()
            .find(|i| i.command == Command::HideToTray)
            .map(|i| (i.label.clone(), i.enabled))
    };
    assert_eq!(
        label(&ctx(None)),
        Some(("Minimize to Tray".into(), false)),
        "greyed out with no tray to go to"
    );
    let with_tray = MenuContext {
        tray: true,
        ..ctx(None)
    };
    assert_eq!(label(&with_tray), Some(("Minimize to Tray".into(), true)));
}

#[test]
fn pasted_text_is_typed_from_the_vm_menu() {
    // Will: "i should be able to paste misc text (some menu item to send
    // text, allow me to paste, and type it all in 4 me)".
    let all = menus(&ctx(Some(PowerState::Running)));
    let item = menu(&all, "VM")
        .items
        .iter()
        .find(|i| i.label == "Type Text…")
        .expect("VM > Type Text…");
    assert_eq!(item.command, Command::TypeText);
    assert!(item.enabled);
    let off = menus(&ctx(Some(PowerState::ShutOff)));
    assert!(!enabled(menu(&off, "VM")).contains(&"Type Text…"));
}

#[test]
fn serial_console_is_greyed_out_for_a_vm_without_a_serial_port() {
    // Will: "the button should be grayed out if we have no console".
    let without = MenuContext {
        serial: false,
        ..ctx(Some(PowerState::Running))
    };
    let all = menus(&without);
    assert!(!enabled(menu(&all, "VM")).contains(&"Serial Console"));
    let with = menus(&ctx(Some(PowerState::Running)));
    assert!(enabled(menu(&with, "VM")).contains(&"Serial Console"));
}

#[test]
fn the_serial_console_is_tucked_in_the_vm_menu_not_the_view_menu() {
    // Will: "i would never use serial console outside of debugging so
    // maybe hide it in the VM tab".
    let all = menus(&ctx(Some(PowerState::Running)));
    assert!(
        !menu(&all, "View")
            .items
            .iter()
            .any(|i| i.command == Command::SerialConsole)
    );
    let item = |all: &[Menu]| {
        menu(all, "VM")
            .items
            .iter()
            .find(|i| i.command == Command::SerialConsole)
            .cloned()
            .expect("VM > Serial Console")
    };
    let serial = item(&all);
    assert_eq!(serial.label, "Serial Console");
    assert!(serial.enabled);
    assert!(!serial.checked);
    // Ticked while it shows, and picking it again goes back.
    let shown = MenuContext {
        serial_shown: true,
        ..ctx(Some(PowerState::Running))
    };
    assert!(item(&menus(&shown)).checked);
}

#[test]
fn edit_says_whether_system_keys_go_to_the_vm() {
    // Will: "when we are inside the console we should optionally
    // (preference) suppress input into the host so that i dont open the
    // start menu".
    let item = |system_keys| {
        let all = menus(&MenuContext {
            system_keys,
            ..ctx(Some(PowerState::Running))
        });
        menu(&all, "Edit")
            .items
            .iter()
            .find(|i| i.label == "Send System Keys to the VM")
            .cloned()
            .expect("Edit > Send System Keys to the VM")
    };
    let on = item(true);
    assert!(on.checked && on.enabled && on.separator_before);
    assert_eq!(on.command, Command::ToggleSystemKeys);
    assert!(!item(false).checked);
}

#[test]
fn file_exports_a_powered_off_vm_to_ovf() {
    let item = |state| {
        menus(&ctx(state))
            .into_iter()
            .find(|m| m.title == "File")
            .unwrap()
            .items
            .into_iter()
            .find(|i| i.command == Command::ExportOvf)
            .expect("File > Export to OVF…")
    };
    let off = item(Some(PowerState::ShutOff));
    assert_eq!(off.label, "Export to OVF…");
    assert!(off.enabled);
    assert!(
        !item(Some(PowerState::Running)).enabled,
        "its disks would change"
    );
    assert!(!item(None).enabled, "no VM open");
}

#[test]
fn view_sets_how_the_console_scales_the_guest_as_vmware_does() {
    let item = |all: &[Menu], label: &str| {
        menu(all, "View")
            .items
            .iter()
            .find(|i| i.label == label)
            .cloned()
            .expect(label)
    };
    let all = menus(&ctx(Some(PowerState::Running)));
    let fit = item(&all, "Autofit Guest");
    assert!(fit.checked && fit.separator_before);
    assert_eq!(fit.command, Command::ToggleAutofitGuest);
    // Redundant while the guest follows the console anyway.
    assert!(!item(&all, "Fit Guest Now").enabled);
    let stretch = item(&all, "Stretch Guest");
    let choices: Vec<(&str, bool)> = stretch
        .submenu
        .iter()
        .map(|i| (i.label.as_str(), i.checked))
        .collect();
    assert_eq!(
        choices,
        [
            ("Off", false),
            ("Keep Aspect Ratio", true),
            ("Free Stretch", false)
        ]
    );
    assert_eq!(
        stretch.submenu[2].command,
        Command::StretchGuest(Stretch::Free)
    );
    assert!(!item(&all, "Sharp Pixels").checked);

    let mine = Scaling {
        autofit: false,
        stretch: Stretch::Off,
        sharp: true,
    };
    let all = menus(&MenuContext {
        scaling: mine,
        ..ctx(Some(PowerState::Running))
    });
    assert!(!item(&all, "Autofit Guest").checked);
    let now = item(&all, "Fit Guest Now");
    assert!(now.enabled);
    assert_eq!(now.command, Command::FitGuestNow);
    assert!(item(&all, "Stretch Guest").submenu[0].checked);
    assert!(item(&all, "Sharp Pixels").checked);

    // A display that can't take a size: the picture can still be
    // stretched.
    let fixed = menus(&MenuContext {
        guest_resizes: false,
        scaling: mine,
        ..ctx(Some(PowerState::Running))
    });
    assert!(!item(&fixed, "Autofit Guest").enabled);
    assert!(!item(&fixed, "Fit Guest Now").enabled);
    assert!(item(&fixed, "Stretch Guest").enabled);
    assert!(item(&fixed, "Sharp Pixels").enabled);

    // Nothing to scale without a console.
    let off = menus(&ctx(Some(PowerState::ShutOff)));
    for label in [
        "Autofit Guest",
        "Fit Guest Now",
        "Stretch Guest",
        "Sharp Pixels",
    ] {
        assert!(!item(&off, label).enabled, "{label}");
    }
}
