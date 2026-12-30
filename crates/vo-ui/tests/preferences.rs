//! Edit > Preferences (Ctrl+P), VMware's layout: Workspace (light, dark or
//! the desktop's look), Input (system keys) and Hot Keys (every shortcut,
//! and the keys that release a grabbed console). OK applies and saves;
//! Cancel changes nothing.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::HostCommand;
use vo_core::hotkeys::Hotkey;
use vo_core::prefs::Prefs;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::fixtures;
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::preferences::{PrefValues, Preferences, PrefsPage};
use vo_ui::theme::{Appearance, ThemeChoice, UI_FONT};

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

struct Fixture<'a> {
    view: Entity<MainWindow>,
    cx: &'a mut VisualTestContext,
    sent: Recorder,
    prefs: Prefs,
    dir: std::path::PathBuf,
}

impl Drop for Fixture<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn window<'a>(cx: &'a mut TestAppContext, tag: &str) -> Fixture<'a> {
    cx.update(vo_ui::init_components);
    cx.update(vo_ui::bind_keys);
    let dir = std::env::temp_dir().join(format!("vo-prefs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = Prefs::at(dir.join("settings"));
    let sent = Recorder::default();
    let link = sent.clone();
    let p = prefs.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w.set_prefs(p);
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
    Fixture {
        view,
        cx,
        sent,
        prefs,
        dir,
    }
}

fn click(cx: &mut VisualTestContext, id: &str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(Box::leak(id.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Scrolls the open page down by `by` pixels, with the wheel over `over`.
fn scroll_down(cx: &mut VisualTestContext, over: &str, by: f32) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(Box::leak(over.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{over} is drawn"));
    cx.simulate_event(gpui::ScrollEvent {
        position: b.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-by))),
        ..Default::default()
    });
    cx.run_until_parked();
}

fn is_open(f: &mut Fixture) -> bool {
    f.view.read_with(f.cx, |w, _| w.preferences().is_some())
}

fn open(f: &mut Fixture) {
    click(f.cx, "menu-edit");
    click(f.cx, "menu-item-preferences");
    assert!(is_open(f), "Edit > Preferences opens it");
}

#[gpui::test]
fn preferences_opens_from_the_edit_menu_and_ctrl_p(cx: &mut TestAppContext) {
    let mut f = window(cx, "open");
    open(&mut f);
    // Cancel closes it; so does Esc.
    click(f.cx, "prefs-cancel");
    assert!(!is_open(&mut f));
    f.cx.simulate_keystrokes("ctrl-p");
    assert!(is_open(&mut f), "Ctrl+P, as in VMware");
    f.cx.simulate_keystrokes("escape");
    assert!(!is_open(&mut f));
}

#[gpui::test]
fn light_dark_or_the_desktops_look_is_chosen_and_remembered(cx: &mut TestAppContext) {
    let mut f = window(cx, "theme");
    assert_eq!(
        f.cx.update(|_, cx| vo_ui::theme::appearance(cx)),
        Appearance::Dark
    );
    open(&mut f);
    click(f.cx, "prefs-theme-light");
    assert_eq!(
        f.cx.update(|_, cx| vo_ui::theme::appearance(cx)),
        Appearance::Dark,
        "nothing changes until OK"
    );
    click(f.cx, "prefs-ok");
    assert!(!is_open(&mut f));
    assert_eq!(
        f.cx.update(|_, cx| vo_ui::theme::appearance(cx)),
        Appearance::Light
    );
    assert_eq!(f.prefs.get("theme").as_deref(), Some("light"));

    // Following the desktop takes its look (the test platform's is light).
    open(&mut f);
    click(f.cx, "prefs-theme-system");
    click(f.cx, "prefs-ok");
    assert_eq!(
        f.cx.update(|_, cx| vo_ui::theme::choice(cx)),
        ThemeChoice::System
    );
    assert_eq!(
        f.cx.update(|_, cx| vo_ui::theme::appearance(cx)),
        f.cx.update(|_, cx| vo_ui::theme::system_appearance(cx))
    );
    assert_eq!(f.prefs.get("theme").as_deref(), Some("system"));

    // View > Switch Light/Dark Theme still flips it, leaving the desktop's.
    click(f.cx, "menu-view");
    click(f.cx, "menu-item-switch-light-dark-theme");
    assert_eq!(
        f.cx.update(|_, cx| vo_ui::theme::choice(cx)),
        ThemeChoice::Dark
    );
    assert_eq!(f.prefs.get("theme").as_deref(), Some("dark"));
}

#[gpui::test]
fn cancel_changes_nothing(cx: &mut TestAppContext) {
    let mut f = window(cx, "cancel");
    open(&mut f);
    click(f.cx, "prefs-theme-light");
    click(f.cx, "prefs-toolbar-labels");
    click(f.cx, "prefs-page-hot-keys");
    click(f.cx, "prefs-clear-power-on");
    click(f.cx, "prefs-cancel");
    assert_eq!(
        f.cx.update(|_, cx| vo_ui::theme::appearance(cx)),
        Appearance::Dark
    );
    assert!(!f.view.read_with(f.cx, |w, _| w.toolbar_labels()));
    assert!(
        f.cx.update(|_, cx| vo_ui::hotkeys::current(cx))
            .is_default()
    );
    assert_eq!(f.prefs.get("theme"), None);
}

#[gpui::test]
fn toolbar_labels_and_system_keys_are_set_in_preferences(cx: &mut TestAppContext) {
    let mut f = window(cx, "workspace");
    open(&mut f);
    click(f.cx, "prefs-toolbar-labels");
    click(f.cx, "prefs-page-input");
    // Edit > Send System Keys to the VM, here too.
    click(f.cx, "prefs-system-keys");
    click(f.cx, "prefs-ok");
    assert!(f.view.read_with(f.cx, |w, _| w.toolbar_labels()));
    assert!(!f.view.read_with(f.cx, |w, _| w.system_keys()));
    assert_eq!(f.prefs.get("toolbar_labels").as_deref(), Some("true"));
    assert_eq!(f.prefs.get("system_keys").as_deref(), Some("false"));
}

#[gpui::test]
fn leaving_the_console_releases_the_keyboard_only_when_ticked(cx: &mut TestAppContext) {
    // VMware's "Ungrab when cursor leaves window". Will wants the keyboard
    // to stay with the VM, so it is off unless ticked.
    let mut f = window(cx, "leave");
    assert!(!f.view.read_with(f.cx, |w, _| w.release_on_leave()));
    open(&mut f);
    click(f.cx, "prefs-page-input");
    click(f.cx, "prefs-release-on-leave");
    click(f.cx, "prefs-ok");
    assert!(f.view.read_with(f.cx, |w, _| w.release_on_leave()));
    assert_eq!(f.prefs.get("release_on_leave").as_deref(), Some("true"));
    open(&mut f);
    click(f.cx, "prefs-page-input");
    click(f.cx, "prefs-release-on-leave");
    click(f.cx, "prefs-ok");
    assert!(!f.view.read_with(f.cx, |w, _| w.release_on_leave()));
    assert_eq!(f.prefs.get("release_on_leave").as_deref(), Some("false"));
}

#[gpui::test]
fn hiding_the_host_pointer_over_a_vm_is_off_until_ticked_and_remembered(cx: &mut TestAppContext) {
    // Will: "an option to suppress host cursor icon when sending usb
    // touchscreen position". Off unless ticked.
    let mut f = window(cx, "hide-pointer");
    assert!(!f.view.read_with(f.cx, |w, _| w.hide_host_pointer()));
    open(&mut f);
    click(f.cx, "prefs-page-input");
    click(f.cx, "prefs-hide-pointer");
    click(f.cx, "prefs-ok");
    assert!(f.view.read_with(f.cx, |w, _| w.hide_host_pointer()));
    assert_eq!(f.prefs.get("hide_host_pointer").as_deref(), Some("true"));
    open(&mut f);
    click(f.cx, "prefs-page-input");
    click(f.cx, "prefs-hide-pointer");
    click(f.cx, "prefs-ok");
    assert!(!f.view.read_with(f.cx, |w, _| w.hide_host_pointer()));
    assert_eq!(f.prefs.get("hide_host_pointer").as_deref(), Some("false"));
}

#[gpui::test]
fn a_shortcut_is_changed_by_pressing_the_new_keys(cx: &mut TestAppContext) {
    let mut f = window(cx, "record");
    f.view
        .update(f.cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    f.cx.run_until_parked();
    f.sent.0.borrow_mut().clear();
    open(&mut f);
    click(f.cx, "prefs-page-hot-keys");
    // Power is below the console's shortcuts.
    scroll_down(f.cx, "prefs-change-full-screen", 200.);
    click(f.cx, "prefs-change-power-on");
    let dialog = f.view.read_with(f.cx, |w, _| w.preferences()).unwrap();
    assert_eq!(
        dialog.read_with(f.cx, |d, _| d.recording()),
        Some(Hotkey::PowerOn)
    );
    // Ctrl+N is New Virtual Machine's: recording it doesn't open the
    // wizard, and New Virtual Machine gives it up.
    f.cx.simulate_keystrokes("ctrl-n");
    assert!(
        f.view.read_with(f.cx, |w, _| w.new_vm_wizard().is_none()),
        "the shortcut was recorded, not run"
    );
    assert_eq!(dialog.read_with(f.cx, |d, _| d.recording()), None);
    let note = dialog.read_with(f.cx, |d, _| d.note().map(str::to_owned));
    assert!(
        note.as_deref()
            .is_some_and(|n| n.contains("New virtual machine")),
        "{note:?}"
    );
    // A letter alone isn't taken.
    click(f.cx, "prefs-change-pause");
    f.cx.simulate_keystrokes("p");
    assert_eq!(
        dialog.read_with(f.cx, |d, _| d.recording()),
        Some(Hotkey::Pause),
        "still waiting for a real shortcut"
    );
    f.cx.simulate_keystrokes("escape");
    assert_eq!(dialog.read_with(f.cx, |d, _| d.recording()), None);
    assert!(is_open(&mut f), "Esc while recording stops recording only");
    click(f.cx, "prefs-ok");

    // Saved for the next start.
    let saved = vo_ui::preferences::saved_hotkeys(&f.prefs);
    assert_eq!(saved.label(Hotkey::PowerOn).as_deref(), Some("Ctrl+N"));
    assert_eq!(saved.label(Hotkey::NewVm), None);
    assert_eq!(f.cx.update(|_, cx| vo_ui::hotkeys::current(cx)), saved);

    // The menus show it, and the keys do it.
    let menus = f.view.read_with(f.cx, |w, cx| w.menus(cx));
    let label = |l: &str| {
        menus
            .iter()
            .flat_map(|m| m.items.iter())
            .find(|i| i.label == l)
            .unwrap()
            .shortcut
            .clone()
    };
    assert_eq!(label("Power On").as_deref(), Some("Ctrl+N"));
    assert_eq!(label("New Virtual Machine…"), None);
    f.cx.simulate_keystrokes("ctrl-n");
    assert_eq!(
        *f.sent.0.borrow(),
        vec![HostCommand::Start("arch-gpu".into())],
        "Ctrl+N powers on now"
    );
    f.cx.simulate_keystrokes("ctrl-b");
    assert_eq!(f.sent.0.borrow().len(), 1, "Ctrl+B no longer does");
    assert!(f.view.read_with(f.cx, |w, _| w.new_vm_wizard().is_none()));
}

#[gpui::test]
fn menus_show_the_shortcuts_set_in_preferences(cx: &mut TestAppContext) {
    let f = window(cx, "menus");
    let mut keys = vo_core::hotkeys::Hotkeys::default();
    keys.set(Hotkey::NewVm, Some("ctrl-shift-n"));
    f.cx.update(|_, cx| vo_ui::hotkeys::set(keys, cx));
    click(f.cx, "menu-file");
    assert!(f.cx.debug_bounds("menu-item-new-virtual-machine").is_some());
    let menus = f.view.read_with(f.cx, |w, cx| w.menus(cx));
    let new_vm = menus
        .iter()
        .flat_map(|m| m.items.iter())
        .find(|i| i.label == "New Virtual Machine…")
        .unwrap();
    assert_eq!(new_vm.shortcut.as_deref(), Some("Ctrl+Shift+N"));
}

#[gpui::test]
fn the_release_keys_are_picked_and_need_at_least_two(cx: &mut TestAppContext) {
    let mut f = window(cx, "release");
    open(&mut f);
    click(f.cx, "prefs-page-hot-keys");
    click(f.cx, "prefs-release-shift");
    // Ctrl+Alt+Shift; taking Ctrl and Alt off leaves Shift alone, which
    // would release at every capital letter: refused.
    click(f.cx, "prefs-release-ctrl");
    click(f.cx, "prefs-release-alt");
    let dialog = f.view.read_with(f.cx, |w, _| w.preferences()).unwrap();
    let r = dialog.read_with(f.cx, |d, _| d.values().hotkeys.release);
    assert_eq!(r.label(), "Alt+Shift");
    assert!(dialog.read_with(f.cx, |d, _| d.note().is_some()));
    click(f.cx, "prefs-ok");
    assert_eq!(f.prefs.get("release_keys").as_deref(), Some("alt-shift"));
    assert_eq!(
        f.cx.update(|_, cx| vo_ui::hotkeys::current(cx))
            .release
            .label(),
        "Alt+Shift"
    );
}

#[gpui::test]
fn restore_defaults_brings_back_vmwares_keys(cx: &mut TestAppContext) {
    let mut f = window(cx, "restore");
    let mut keys = vo_core::hotkeys::Hotkeys::default();
    keys.set(Hotkey::Quit, None);
    keys.release.shift = true;
    f.cx.update(|_, cx| vo_ui::hotkeys::set(keys, cx));
    open(&mut f);
    click(f.cx, "prefs-page-hot-keys");
    click(f.cx, "prefs-restore-defaults");
    click(f.cx, "prefs-ok");
    assert!(
        f.cx.update(|_, cx| vo_ui::hotkeys::current(cx))
            .is_default()
    );
    assert_eq!(f.prefs.get("hotkeys").as_deref(), Some(""));
    assert_eq!(f.prefs.get("release_keys").as_deref(), Some("ctrl-alt"));
}

fn snap(page: PrefsPage, appearance: Appearance) -> image::RgbaImage {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    s.update(vo_ui::init_components);
    s.update(|cx| vo_ui::theme::set_appearance(appearance, cx));
    s.render_view(size(px(820.), px(620.)), move |_, cx| {
        let mut values = PrefValues::default();
        values.hotkeys.set(Hotkey::Reset, Some("ctrl-alt-r"));
        let mut p = Preferences::new(values, cx);
        p.show(page, cx);
        p
    })
}

#[test]
fn preferences_workspace() {
    assert_snapshot!(
        "preferences_workspace",
        snap(PrefsPage::Workspace, Appearance::Dark)
    );
}

#[test]
fn preferences_hot_keys() {
    assert_snapshot!(
        "preferences_hot_keys",
        snap(PrefsPage::HotKeys, Appearance::Dark)
    );
}

#[test]
fn preferences_input_light() {
    assert_snapshot!(
        "preferences_input_light",
        snap(PrefsPage::Input, Appearance::Light)
    );
}

#[gpui::test]
fn the_tray_icon_and_closing_the_window_are_set_in_preferences(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    use vo_core::tray::{CloseAction, TrayIcon};
    let mut f = window(cx, "tray");
    f.view.update(f.cx, |w, cx| w.set_tray(true, cx));
    assert_eq!(
        f.view.read_with(f.cx, |w, _| w.tray_icon()),
        TrayIcon::Always
    );
    assert_eq!(
        f.view.read_with(f.cx, |w, _| w.close_action()),
        CloseAction::Hide
    );
    open(&mut f);
    click(f.cx, "prefs-tray-icon-while-hidden");
    click(f.cx, "prefs-close-quit");
    click(f.cx, "prefs-ok");
    assert_eq!(
        f.view.read_with(f.cx, |w, _| w.tray_icon()),
        TrayIcon::WhileHidden
    );
    assert_eq!(
        f.view.read_with(f.cx, |w, _| w.close_action()),
        CloseAction::Quit
    );
    assert_eq!(f.prefs.get("tray_icon").as_deref(), Some("while_hidden"));
    assert_eq!(f.prefs.get("close_window").as_deref(), Some("quit"));
    // Kept for the next start.
    let p = f.prefs.clone();
    let again = f.cx.new(|cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_prefs(p);
        w
    });
    assert_eq!(
        again.read_with(f.cx, |w, _| (w.tray_icon(), w.close_action())),
        (TrayIcon::WhileHidden, CloseAction::Quit)
    );
}

#[gpui::test]
fn without_a_tray_its_choices_are_greyed_out_and_closing_shows_quit(cx: &mut TestAppContext) {
    use vo_core::tray::{CloseAction, TrayIcon};
    // The fixture's window has no tray, as on a desktop without one.
    let mut f = window(cx, "no-tray");
    open(&mut f);
    click(f.cx, "prefs-tray-icon-while-hidden");
    click(f.cx, "prefs-close-quit");
    click(f.cx, "prefs-ok");
    assert_eq!(
        f.view
            .read_with(f.cx, |w, _| (w.tray_icon(), w.close_action())),
        (TrayIcon::Always, CloseAction::Hide),
        "the choices can't be changed"
    );
    assert_eq!(f.prefs.get("close_window"), None);
}

#[test]
fn preferences_workspace_no_tray() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    s.update(vo_ui::init_components);
    s.update(|cx| vo_ui::theme::set_appearance(Appearance::Dark, cx));
    let image = s.render_view(size(px(820.), px(620.)), move |_, cx| {
        let mut p = Preferences::new(PrefValues::default(), cx);
        p.set_tray(false);
        p
    });
    assert_snapshot!("preferences_workspace_no_tray", image);
}

/// Tinting VM Settings by when a running VM takes each setting is on
/// until unticked in Preferences, and kept off for the next start.
#[gpui::test]
fn settings_tints_are_on_until_unticked_and_remembered(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    let mut f = window(cx, "tints");
    assert!(f.view.read_with(f.cx, |w, _| w.settings_tints()));
    open(&mut f);
    scroll_down(f.cx, "prefs-toolbar-labels", 600.);
    click(f.cx, "prefs-settings-tints");
    click(f.cx, "prefs-ok");
    assert!(!f.view.read_with(f.cx, |w, _| w.settings_tints()));
    assert_eq!(f.prefs.get("settings_tints").as_deref(), Some("false"));
    let p = f.prefs.clone();
    let again = f.cx.new(|cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_prefs(p);
        w
    });
    assert!(!again.read_with(f.cx, |w, _| w.settings_tints()));
}

/// Once unticked, tinting is off until ticked again in Preferences, and
/// kept for the next start.
#[gpui::test]
fn settings_tints_are_off_until_ticked_and_remembered(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    let mut f = window(cx, "tints-off");
    f.view.update(f.cx, |w, cx| w.set_settings_tints(false, cx));
    assert!(!f.view.read_with(f.cx, |w, _| w.settings_tints()));
    open(&mut f);
    scroll_down(f.cx, "prefs-toolbar-labels", 600.);
    click(f.cx, "prefs-settings-tints");
    click(f.cx, "prefs-ok");
    assert!(f.view.read_with(f.cx, |w, _| w.settings_tints()));
    assert_eq!(f.prefs.get("settings_tints").as_deref(), Some("true"));
    let p = f.prefs.clone();
    let again = f.cx.new(|cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_prefs(p);
        w
    });
    assert!(again.read_with(f.cx, |w, _| w.settings_tints()));
}

/// Someone who never touched the box gets the tints, and someone who
/// ticked it before they were on by default keeps them.
#[gpui::test]
fn settings_tints_are_on_for_prefs_that_never_unticked_them(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    let f = window(cx, "tints-default");
    for kept in [None, Some("true")] {
        let p = f.prefs.clone();
        if let Some(v) = kept {
            p.set("settings_tints", v);
        }
        let w = f.cx.new(|cx| {
            let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
            w.set_prefs(p);
            w
        });
        assert!(w.read_with(f.cx, |w, _| w.settings_tints()), "{kept:?}");
    }
}

/// The whole Workspace page, VM Settings' tints ticked.
#[test]
fn preferences_workspace_settings_tints() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    s.update(vo_ui::init_components);
    let image = s.render_view(size(px(820.), px(860.)), |_, cx| {
        let values = PrefValues {
            settings_tints: true,
            ..PrefValues::default()
        };
        Preferences::new(values, cx)
    });
    assert_snapshot!("preferences_workspace_settings_tints", image);
}
