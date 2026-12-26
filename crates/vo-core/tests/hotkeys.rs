//! Preferences > Hot Keys: shortcuts can be changed, are saved as only
//! what differs from VMware's, and the keys that release a grabbed
//! console can be other than Ctrl+Alt.

use vo_core::hotkeys::{Hotkey, Hotkeys, ReleaseKeys, keys_label, normalize};
use vo_core::menu::{MenuContext, menus};
use vo_core::palette::{Command, PaletteAction, items_with};

#[test]
fn the_defaults_are_vmwares_shortcuts() {
    let k = Hotkeys::default();
    assert_eq!(k.label(Hotkey::PowerOn).as_deref(), Some("Ctrl+B"));
    assert_eq!(k.label(Hotkey::PowerOff).as_deref(), Some("Ctrl+Alt+E"));
    assert_eq!(k.label(Hotkey::Pause).as_deref(), Some("Ctrl+Shift+P"));
    assert_eq!(k.label(Hotkey::GrabInput).as_deref(), Some("Ctrl+G"));
    assert_eq!(
        k.label(Hotkey::SendCtrlAltDel).as_deref(),
        Some("Ctrl+Alt+Ins")
    );
    assert_eq!(
        k.label(Hotkey::FullScreen).as_deref(),
        Some("Ctrl+Alt+Enter")
    );
    assert_eq!(k.label(Hotkey::Library).as_deref(), Some("F9"));
    assert_eq!(k.label(Hotkey::NextTab).as_deref(), Some("Ctrl+Tab"));
    assert_eq!(
        k.label(Hotkey::PreviousTab).as_deref(),
        Some("Ctrl+Shift+Tab")
    );
    assert_eq!(k.label(Hotkey::NextVm).as_deref(), Some("Ctrl+Alt+Right"));
    assert_eq!(
        k.label(Hotkey::PreviousVm).as_deref(),
        Some("Ctrl+Alt+Left")
    );
    assert_eq!(k.label(Hotkey::Preferences).as_deref(), Some("Ctrl+P"));
    assert_eq!(k.label(Hotkey::Reset), None);
    assert_eq!(k.release.label(), "Ctrl+Alt");
    assert!(k.is_default());
    assert_eq!(k.encode_keys(), "");
}

#[test]
fn no_two_actions_share_a_default_shortcut() {
    let k = Hotkeys::default();
    let mut seen = std::collections::HashSet::new();
    for h in Hotkey::all() {
        if let Some(keys) = k.keys(h) {
            assert_eq!(
                normalize(keys).as_deref(),
                Some(keys),
                "{h:?} is normalized"
            );
            assert!(seen.insert(keys.to_owned()), "{keys} is used twice");
        }
    }
}

#[test]
fn a_shortcut_can_be_changed_and_is_saved_as_only_the_change() {
    let mut k = Hotkeys::default();
    assert_eq!(k.set(Hotkey::PowerOff, Some("ctrl-shift-f4")), None);
    assert_eq!(k.set(Hotkey::Reset, Some("shift-ctrl-r")), None);
    assert_eq!(k.set(Hotkey::Quit, None), None);
    assert_eq!(k.label(Hotkey::PowerOff).as_deref(), Some("Ctrl+Shift+F4"));
    assert_eq!(k.label(Hotkey::Reset).as_deref(), Some("Ctrl+Shift+R"));
    assert_eq!(k.label(Hotkey::Quit), None);
    let saved = k.encode_keys();
    assert_eq!(
        saved,
        "power-off=ctrl-shift-f4 reset=ctrl-shift-r quit=none"
    );
    assert_eq!(Hotkeys::decode(Some(&saved), None), k);
    // Back to the default, it isn't saved at all.
    k.set(Hotkey::PowerOff, Some("ctrl-alt-e"));
    assert_eq!(k.encode_keys(), "reset=ctrl-shift-r quit=none");
}

#[test]
fn giving_an_action_anothers_shortcut_takes_it_from_the_other() {
    let mut k = Hotkeys::default();
    assert_eq!(k.set(Hotkey::Reset, Some("ctrl-b")), Some(Hotkey::PowerOn));
    assert_eq!(k.label(Hotkey::Reset).as_deref(), Some("Ctrl+B"));
    assert_eq!(k.label(Hotkey::PowerOn), None);
    assert_eq!(k.action_for("ctrl-b"), Some(Hotkey::Reset));
    // Setting its own shortcut again takes nothing.
    assert_eq!(k.set(Hotkey::Reset, Some("ctrl-b")), None);
}

#[test]
fn a_key_alone_is_not_a_shortcut_except_function_keys() {
    assert_eq!(normalize("x"), None);
    assert_eq!(normalize("ctrl"), None);
    assert_eq!(normalize("ctrl-shift"), None);
    assert_eq!(normalize("f9").as_deref(), Some("f9"));
    assert_eq!(normalize("alt-ctrl-x").as_deref(), Some("ctrl-alt-x"));
    assert_eq!(normalize("ctrl--").as_deref(), Some("ctrl--"));
    let mut k = Hotkeys::default();
    k.set(Hotkey::Reset, Some("r"));
    assert_eq!(k.label(Hotkey::Reset), None, "a lone letter is refused");
}

#[test]
fn shortcuts_are_shown_as_menus_show_them() {
    assert_eq!(keys_label("ctrl-alt-insert"), "Ctrl+Alt+Ins");
    assert_eq!(keys_label("ctrl-shift-p"), "Ctrl+Shift+P");
    assert_eq!(keys_label("super-f12"), "Super+F12");
    assert_eq!(keys_label("ctrl-alt-delete"), "Ctrl+Alt+Del");
    assert_eq!(keys_label("ctrl-pageup"), "Ctrl+Page Up");
}

#[test]
fn a_hand_edited_settings_file_keeps_what_it_can() {
    let k = Hotkeys::decode(
        Some("power-on=ctrl-alt-b nonsense=ctrl-x reset=x quit"),
        Some("ctrl"),
    );
    assert_eq!(k.label(Hotkey::PowerOn).as_deref(), Some("Ctrl+Alt+B"));
    assert_eq!(k.label(Hotkey::Reset), None);
    assert_eq!(k.label(Hotkey::Quit).as_deref(), Some("Ctrl+Q"));
    // One modifier would let go of the console at every Ctrl+C.
    assert_eq!(k.release, ReleaseKeys::default());
}

#[test]
fn the_release_keys_can_be_any_two_or_more_modifiers() {
    let r = ReleaseKeys::decode("ctrl-alt-shift").unwrap();
    assert_eq!(r.label(), "Ctrl+Alt+Shift");
    assert_eq!(r.encode(), "ctrl-alt-shift");
    assert!(
        !r.held(true, true, false, false),
        "Ctrl+Alt alone isn't enough"
    );
    assert!(r.held(true, true, true, false));
    let d = ReleaseKeys::default();
    assert!(d.held(true, true, false, false));
    assert!(
        d.held(true, true, true, false),
        "extra modifiers still release"
    );
    assert!(!d.held(true, false, false, false));
    assert_eq!(ReleaseKeys::decode("ctrl"), None);
    assert_eq!(ReleaseKeys::decode("ctrl-hyper"), None);
    let mut one = d;
    one.alt = false;
    assert!(!one.is_valid());
    assert!(
        !one.held(true, true, true, true),
        "an invalid set never releases"
    );
}

#[test]
fn menus_and_the_palette_show_the_shortcuts_that_are_set() {
    let mut keys = Hotkeys::default();
    keys.set(Hotkey::NewVm, Some("ctrl-shift-n"));
    keys.set(Hotkey::Preferences, None);
    let all = menus(&MenuContext {
        hotkeys: keys.clone(),
        ..Default::default()
    });
    let find = |label: &str| {
        all.iter()
            .flat_map(|m| m.items.iter())
            .find(|i| i.label == label)
            .unwrap_or_else(|| panic!("{label}"))
            .clone()
    };
    assert_eq!(
        find("New Virtual Machine…").shortcut.as_deref(),
        Some("Ctrl+Shift+N")
    );
    assert_eq!(find("Preferences…").shortcut, None);
    assert_eq!(find("Open…").shortcut.as_deref(), Some("Ctrl+O"));
    // Send Key opens a submenu: no shortcut of its own.
    assert_eq!(find("Send Key").shortcut, None);
    let items = items_with(&[], None, &keys);
    let new_vm = items
        .iter()
        .find(|i| i.action == PaletteAction::Run(Command::NewVm))
        .unwrap();
    assert_eq!(new_vm.shortcut.as_deref(), Some("Ctrl+Shift+N"));
}
