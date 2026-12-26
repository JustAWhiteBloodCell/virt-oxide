//! Esc closes the menu or dialog on top, as its Cancel or Close button
//! would: nothing changed in a dialog is saved or carried out.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::host::HostCommand;
use vo_ui::fixtures;
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::snapshots::Mode;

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
    (view, cx, sent)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn esc(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
}

fn open_arch(view: &Entity<MainWindow>, cx: &mut VisualTestContext, sent: &Recorder) {
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx)
    });
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
}

/// Will: "I should be able to press escape to close the various modals,
/// especially configuration".
#[gpui::test]
fn esc_cancels_vm_settings_without_saving_what_was_typed(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    view.update(cx, |w, cx| w.open_settings(cx));
    cx.run_until_parked();
    click(cx, "hardware-name");
    // Typing in a text field: Esc still reaches the dialog.
    click(cx, "vm-name");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("arch-renamed");
    cx.run_until_parked();
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_none());
    assert!(sent.0.borrow().is_empty(), "{:?}", sent.0.borrow());
}

#[gpui::test]
fn esc_closes_the_settings_adapter_list_before_settings(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    view.update(cx, |w, cx| w.open_settings(cx));
    cx.run_until_parked();
    click(cx, "hardware-network-0");
    click(cx, "nic-model");
    assert!(cx.debug_bounds("nic-model-e1000e").is_some(), "list open");
    esc(cx);
    assert!(cx.debug_bounds("nic-model-e1000e").is_none(), "list closed");
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_some());
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_none());
    assert!(sent.0.borrow().is_empty());
}

#[gpui::test]
fn esc_closes_an_open_menu(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    click(cx, "menu-file");
    assert!(view.read_with(cx, |w, _| w.open_menu()).is_some());
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.open_menu()).is_none());
}

#[gpui::test]
fn esc_cancels_delete_and_clone(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    assert!(view.read_with(cx, |w, _| w.delete_dialog()).is_some());
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.delete_dialog()).is_none());

    click(cx, "menu-vm");
    click(cx, "menu-item-clone");
    assert!(view.read_with(cx, |w, _| w.rename_dialog()).is_some());
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.rename_dialog()).is_none());
    assert!(sent.0.borrow().is_empty(), "{:?}", sent.0.borrow());
}

#[gpui::test]
fn esc_backs_out_of_take_snapshot_then_closes_the_manager(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    view.update_in(cx, |w, window, cx| w.open_snapshots(true, window, cx));
    cx.run_until_parked();
    let m = view
        .read_with(cx, |w, _| w.snapshot_manager())
        .expect("open");
    assert_eq!(m.read_with(cx, |m, _| m.mode().clone()), Mode::Take);
    esc(cx);
    assert_eq!(m.read_with(cx, |m, _| m.mode().clone()), Mode::Browse);
    assert!(view.read_with(cx, |w, _| w.snapshot_manager()).is_some());
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.snapshot_manager()).is_none());
    assert!(
        !sent
            .0
            .borrow()
            .iter()
            .any(|c| matches!(c, HostCommand::TakeSnapshot { .. })),
        "{:?}",
        sent.0.borrow()
    );
}

#[gpui::test]
fn esc_cancels_type_text(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_vm("win11-dev", fixtures::WIN11_XML, cx));
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    view.update_in(cx, |w, window, cx| w.open_type_text(window, cx));
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.type_text_dialog()).is_some());
    cx.simulate_input("hello");
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.type_text_dialog()).is_none());
    assert!(sent.0.borrow().is_empty(), "{:?}", sent.0.borrow());
}

#[gpui::test]
fn esc_closes_every_other_dialog(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    type Open = fn(&mut MainWindow, &mut gpui::Window, &mut gpui::Context<MainWindow>);
    type IsOpen = fn(&MainWindow) -> bool;
    let dialogs: [(&str, Open, IsOpen); 10] = [
        (
            "New VM",
            |w, _, cx| w.open_new_vm(cx),
            |w| w.new_vm_wizard().is_some(),
        ),
        (
            "Network Editor",
            |w, win, cx| w.open_networks(win, cx),
            |w| w.network_editor().is_some(),
        ),
        (
            "Storage Manager",
            |w, win, cx| w.open_storage(win, cx),
            |w| w.storage_manager().is_some(),
        ),
        (
            "Configuration History",
            |w, _, cx| w.open_xml_history(cx),
            |w| w.xml_history_dialog().is_some(),
        ),
        (
            "Connect to Host",
            |w, win, cx| w.open_connect(win, cx),
            |w| w.connect_dialog().is_some(),
        ),
        (
            "Connection Manager",
            |w, win, cx| w.open_connections(win, cx),
            |w| w.connection_manager().is_some(),
        ),
        (
            "Preferences",
            |w, win, cx| w.open_preferences(win, cx),
            |w| w.preferences().is_some(),
        ),
        (
            "About",
            |w, _, cx| w.open_about(cx),
            |w| w.about_dialog().is_some(),
        ),
        (
            "Set Up 3D",
            |w, _, cx| w.open_host_3d(0, None, cx),
            |w| w.host_3d_dialog().is_some(),
        ),
        (
            "Snapshot Manager",
            |w, win, cx| w.open_snapshots(false, win, cx),
            |w| w.snapshot_manager().is_some(),
        ),
    ];
    for (name, open, is_open) in dialogs {
        view.update_in(cx, open);
        cx.run_until_parked();
        assert!(view.read_with(cx, |w, _| is_open(w)), "{name} opens");
        esc(cx);
        assert!(!view.read_with(cx, |w, _| is_open(w)), "Esc closes {name}");
    }
}

#[gpui::test]
fn esc_stops_a_folder_rename_before_closing_settings(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    view.update(cx, |w, cx| w.open_settings(cx));
    cx.run_until_parked();
    click(cx, "hardware-folders");
    let d = view
        .read_with(cx, |w, _| w.settings_dialog())
        .expect("open");
    d.update(cx, |d, cx| d.set_new_folder("/home/will/projects", cx));
    click(cx, "folder-add");
    click(cx, "folder-rename-projects");
    assert!(cx.debug_bounds("folder-rename-field").is_some());
    esc(cx);
    assert!(cx.debug_bounds("folder-rename-field").is_none());
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_some());
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_none());
    assert!(sent.0.borrow().is_empty(), "the added folder isn't saved");
}

#[gpui::test]
fn esc_closes_a_storage_manager_tool_before_the_manager(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update_in(cx, |w, window, cx| w.open_storage(window, cx));
    cx.run_until_parked();
    let m = view
        .read_with(cx, |w, _| w.storage_manager())
        .expect("open");
    m.update_in(cx, |m, window, cx| {
        m.start(vo_ui::storage::Tool::New, window, cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("sto-go").is_some(), "New disk form open");
    esc(cx);
    assert!(cx.debug_bounds("sto-go").is_none());
    assert!(view.read_with(cx, |w, _| w.storage_manager()).is_some());
    esc(cx);
    assert!(view.read_with(cx, |w, _| w.storage_manager()).is_none());
    assert!(
        !sent
            .0
            .borrow()
            .iter()
            .any(|c| matches!(c, HostCommand::Storage(_))),
        "{:?}",
        sent.0.borrow()
    );
}
