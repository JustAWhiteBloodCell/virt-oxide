use gpui::{Modifiers, TestAppContext, px, size};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::{fixtures, main_window::MainWindow, theme::UI_FONT};

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

/// Mockup artboard "Main window: library + VM summary".
#[test]
fn main_window_arch_gpu_powered_off() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w
    });
    assert_snapshot!("main_window_arch_gpu_powered_off", image);
}

#[test]
fn main_window_empty_shows_home() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        MainWindow::new(fixtures::demo_hosts(), cx)
    });
    assert_snapshot!("main_window_home", image);
}

#[gpui::test]
fn clicking_a_vm_in_the_library_opens_its_tab(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| MainWindow::new(fixtures::demo_hosts(), cx));
    cx.run_until_parked();
    let row = cx
        .debug_bounds("library-vm-fedora-41")
        .expect("library row is drawn");
    cx.simulate_click(row.center(), Modifiers::none());
    view.read_with(cx, |w, _| {
        assert_eq!(w.tab_titles(), vec!["Home", "fedora-41"]);
        assert_eq!(w.active_tab_title(), "fedora-41");
        assert_eq!(w.selected_vm(), Some("fedora-41"));
    });

    // Clicking it again focuses the existing tab instead of opening another.
    cx.simulate_click(row.center(), Modifiers::none());
    view.read_with(cx, |w, _| {
        assert_eq!(w.tab_titles(), vec!["Home", "fedora-41"])
    });
}

#[gpui::test]
fn ctrl_w_closes_the_active_vm_tab(cx: &mut TestAppContext) {
    cx.update(vo_ui::bind_keys);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    cx.simulate_keystrokes("ctrl-w");
    view.read_with(cx, |w, _| {
        assert_eq!(w.tab_titles(), vec!["Home"]);
        assert_eq!(w.active_tab_title(), "Home");
    });
    // Home cannot be closed.
    cx.simulate_keystrokes("ctrl-w");
    view.read_with(cx, |w, _| assert_eq!(w.tab_titles(), vec!["Home"]));
}
