//! Tab and Shift+Tab move between the controls of the dialog on top, round
//! from the last to the first; Enter or Space presses the one reached.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext};
use vo_core::host::HostCommand;
use vo_ui::fixtures;
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::settings::SettingsPage;

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder) {
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx)
    });
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    (view, cx, sent)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Presses and lets go of each key, as a keyboard does (a control is
/// pressed when Enter or Space comes back up).
fn keys(cx: &mut VisualTestContext, keys: &'static str) {
    for k in keys.split(' ') {
        cx.simulate_keystrokes(k);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(k).unwrap(),
        });
        cx.run_until_parked();
    }
}

fn in_dialog(view: &Entity<MainWindow>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| view.read(cx).dialog_has_focus(window, cx))
}

/// Will: "we should be able to use tab to navigate within modals".
#[gpui::test]
fn tab_reaches_the_delete_dialogs_controls_and_space_ticks_one(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    let d = view.read_with(cx, |w, _| w.delete_dialog()).expect("open");
    assert_eq!(d.read_with(cx, |d, _| d.checked()), vec![true, false]);
    // The first control: the first disk's box.
    keys(cx, "tab");
    assert!(in_dialog(&view, cx));
    keys(cx, "space");
    assert_eq!(d.read_with(cx, |d, _| d.checked()), vec![false, false]);
    // Then the second disk, then Cancel, which Enter presses.
    keys(cx, "tab tab enter");
    assert!(view.read_with(cx, |w, _| w.delete_dialog()).is_none());
    assert!(sent.0.borrow().is_empty(), "{:?}", sent.0.borrow());
}

#[gpui::test]
fn tab_never_leaves_the_dialog_and_comes_round(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    let d = view.read_with(cx, |w, _| w.delete_dialog()).expect("open");
    // Two disks, Cancel and Delete: twelve Tabs go round three times.
    for _ in 0..12 {
        keys(cx, "tab");
        assert!(in_dialog(&view, cx), "Tab stays in the dialog");
    }
    // On Delete; one more is the first disk again.
    keys(cx, "tab space");
    assert_eq!(d.read_with(cx, |d, _| d.checked()), vec![false, false]);
    // Shift+Tab from the first control goes round to the last (Delete),
    // then back to Cancel.
    keys(cx, "shift-tab shift-tab");
    assert!(in_dialog(&view, cx));
    keys(cx, "enter");
    assert!(view.read_with(cx, |w, _| w.delete_dialog()).is_none());
    assert!(sent.0.borrow().is_empty(), "{:?}", sent.0.borrow());
}

#[gpui::test]
fn tab_leaves_a_text_field_for_the_next_control(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    click(cx, "menu-vm");
    click(cx, "menu-item-clone");
    click(cx, "rename-input");
    assert!(in_dialog(&view, cx));
    // The name field, then Cancel.
    keys(cx, "tab enter");
    assert!(view.read_with(cx, |w, _| w.rename_dialog()).is_none());
    assert!(sent.0.borrow().is_empty(), "{:?}", sent.0.borrow());
}

#[gpui::test]
fn with_no_dialog_tab_moves_nothing(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    keys(cx, "tab");
    let main = cx.update(|window, cx| view.read(cx).focus_handle().is_focused(window));
    assert!(main, "focus stays where it was");
}

#[gpui::test]
fn tab_walks_vm_settings_hardware_list_and_enter_opens_a_page(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_settings(cx));
    cx.run_until_parked();
    let d = view
        .read_with(cx, |w, _| w.settings_dialog())
        .expect("open");
    assert_eq!(d.read_with(cx, |d, _| d.page()), SettingsPage::Memory);
    // The hardware list starts Name, Memory, Processors.
    keys(cx, "tab tab tab enter");
    assert_eq!(d.read_with(cx, |d, _| d.page()), SettingsPage::Processors);
    for _ in 0..40 {
        keys(cx, "tab");
        assert!(in_dialog(&view, cx), "Tab stays in VM Settings");
    }
    for _ in 0..40 {
        keys(cx, "shift-tab");
        assert!(in_dialog(&view, cx), "so does Shift+Tab");
    }
    keys(cx, "escape");
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_none());
    assert!(sent.0.borrow().is_empty(), "{:?}", sent.0.borrow());
}

/// A control pressed with Enter can go away (the dialog closes, Rename
/// becomes a field); the keyboard comes back to the window, so shortcuts,
/// Tab and Esc still work.
#[gpui::test]
fn the_keyboard_comes_back_when_the_pressed_control_goes(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    // The disks, then Cancel.
    keys(cx, "tab tab tab enter");
    assert!(view.read_with(cx, |w, _| w.delete_dialog()).is_none());
    keys(cx, "ctrl-d");
    assert!(
        view.read_with(cx, |w, _| w.settings_dialog()).is_some(),
        "Ctrl+D still opens Settings"
    );
    keys(cx, "tab");
    assert!(in_dialog(&view, cx));
    keys(cx, "escape");
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_none());
}
