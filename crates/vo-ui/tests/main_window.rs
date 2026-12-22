use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AppContext, Modifiers, TestAppContext, px, size};
use vo_core::host::HostCommand;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::HostLink;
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
    let sent = Recorder::default();
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(sent.clone()));
        w
    });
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
    // The tab asks the host's worker for the VM's XML, and (it is paused,
    // so it has a screen) for a screenshot and its console.
    assert_eq!(
        sent.take(),
        vec![
            HostCommand::FetchXml("fedora-41".into()),
            HostCommand::Screenshot("fedora-41".into()),
            HostCommand::OpenConsole("fedora-41".into())
        ]
    );

    // Clicking it again focuses the existing tab instead of opening another.
    cx.simulate_click(row.center(), Modifiers::none());
    view.read_with(cx, |w, _| {
        assert_eq!(w.tab_titles(), vec!["Home", "fedora-41"])
    });
    assert_eq!(sent.take(), vec![]);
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

/// A host link that records what the window sent.
#[derive(Clone, Default)]
pub struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl Recorder {
    pub fn take(&self) -> Vec<HostCommand> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

#[gpui::test]
fn tabs_switch_and_close_by_clicking(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(Recorder::default()));
        w
    });
    view.update(cx, |w, cx| {
        w.request_open(0, "arch-gpu", cx);
        w.request_open(0, "debian-13-build", cx);
    });
    cx.run_until_parked();
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let b = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} is drawn"));
        cx.simulate_click(b.center(), Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "tab-home");
    view.read_with(cx, |w, _| assert_eq!(w.active_tab_title(), "Home"));
    click(cx, "tab-0");
    view.read_with(cx, |w, _| assert_eq!(w.active_tab_title(), "arch-gpu"));
    // Closing a tab that isn't the active one keeps the active one.
    click(cx, "tab-close-1");
    view.read_with(cx, |w, _| {
        assert_eq!(w.tab_titles(), vec!["Home", "arch-gpu"]);
        assert_eq!(w.active_tab_title(), "arch-gpu");
    });
    click(cx, "tab-close-0");
    view.read_with(cx, |w, _| {
        assert_eq!(w.tab_titles(), vec!["Home"]);
        assert_eq!(w.active_tab_title(), "Home");
    });
}

/// Opens four VM tabs (arch-gpu, fedora-41, debian-13-build,
/// scratch-alpine) on a window whose host records what it's sent.
fn four_tabs(cx: &mut TestAppContext) -> (gpui::Entity<MainWindow>, &mut gpui::VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(Recorder::default()));
        w
    });
    view.update(cx, |w, cx| {
        for vm in ["arch-gpu", "fedora-41", "debian-13-build", "scratch-alpine"] {
            w.request_open(0, vm, cx);
        }
    });
    cx.run_until_parked();
    (view, cx)
}

fn right_click(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_mouse_down(b.center(), gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(b.center(), gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

fn click_on(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn right_clicking_a_tab_closes_the_other_tabs(cx: &mut TestAppContext) {
    let (view, cx) = four_tabs(cx);
    right_click(cx, "tab-1");
    assert!(view.read_with(cx, |w, _| w.tab_menu_open()));
    click_on(cx, "tab-menu-close-others");
    view.read_with(cx, |w, _| {
        assert!(!w.tab_menu_open());
        assert_eq!(w.tab_titles(), vec!["Home", "fedora-41"]);
        // The tab that was right-clicked is the one left showing.
        assert_eq!(w.active_tab_title(), "fedora-41");
    });
}

#[gpui::test]
fn right_clicking_a_tab_closes_the_tabs_to_its_left(cx: &mut TestAppContext) {
    let (view, cx) = four_tabs(cx);
    // scratch-alpine, opened last, is showing and stays showing.
    right_click(cx, "tab-2");
    click_on(cx, "tab-menu-close-left");
    view.read_with(cx, |w, _| {
        assert_eq!(
            w.tab_titles(),
            vec!["Home", "debian-13-build", "scratch-alpine"]
        );
        assert_eq!(w.active_tab_title(), "scratch-alpine");
    });
    // Home is never closed.
    right_click(cx, "tab-1");
    click_on(cx, "tab-menu-close-left");
    view.read_with(cx, |w, _| {
        assert_eq!(w.tab_titles(), vec!["Home", "scratch-alpine"]);
    });
}

#[gpui::test]
fn right_clicking_a_tab_closes_the_tabs_to_its_right(cx: &mut TestAppContext) {
    let (view, cx) = four_tabs(cx);
    right_click(cx, "tab-1");
    click_on(cx, "tab-menu-close-right");
    view.read_with(cx, |w, _| {
        assert_eq!(w.tab_titles(), vec!["Home", "arch-gpu", "fedora-41"]);
        // scratch-alpine was showing and closed: the right-clicked tab
        // takes its place.
        assert_eq!(w.active_tab_title(), "fedora-41");
    });
}

#[gpui::test]
fn right_clicking_a_tab_can_close_just_that_tab(cx: &mut TestAppContext) {
    let (view, cx) = four_tabs(cx);
    right_click(cx, "tab-0");
    click_on(cx, "tab-menu-close");
    view.read_with(cx, |w, _| {
        assert_eq!(
            w.tab_titles(),
            vec!["Home", "fedora-41", "debian-13-build", "scratch-alpine"]
        );
        assert_eq!(w.active_tab_title(), "scratch-alpine");
    });
}

#[gpui::test]
fn the_tab_menu_greys_out_closing_tabs_that_are_not_there(cx: &mut TestAppContext) {
    let (view, cx) = four_tabs(cx);
    right_click(cx, "tab-0");
    view.read_with(cx, |w, _| {
        let m = w.tab_menu_items();
        let enabled = |id: &str| m.iter().find(|(i, _)| *i == id).unwrap().1;
        assert!(!enabled("close-left"), "nothing left of the first tab");
        assert!(enabled("close-right"));
        assert!(enabled("close-others"));
    });
    // A greyed item does nothing, and the menu stays.
    click_on(cx, "tab-menu-close-left");
    view.read_with(cx, |w, _| {
        assert!(w.tab_menu_open());
        assert_eq!(w.tab_titles().len(), 5);
    });
    click_on(cx, "tab-home");
    assert!(
        !view.read_with(cx, |w, _| w.tab_menu_open()),
        "clicking elsewhere closes it"
    );
    right_click(cx, "tab-3");
    view.read_with(cx, |w, _| {
        let m = w.tab_menu_items();
        let enabled = |id: &str| m.iter().find(|(i, _)| *i == id).unwrap().1;
        assert!(enabled("close-left"));
        assert!(!enabled("close-right"), "nothing right of the last tab");
    });
}

#[gpui::test]
fn home_has_no_tab_menu(cx: &mut TestAppContext) {
    let (view, cx) = four_tabs(cx);
    right_click(cx, "tab-home");
    assert!(!view.read_with(cx, |w, _| w.tab_menu_open()));
}

#[test]
fn main_window_tab_menu() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.open_tab_menu(0, gpui::point(px(350.), px(112.)), cx);
        w
    });
    assert_snapshot!("main_window_tab_menu", image);
}

/// The pointer on a remote host that isn't connected ("nas"): its
/// controls take the place of "not connected" instead of sitting on it.
#[test]
fn library_host_controls_under_the_pointer() {
    let mut s = snap();
    let over = gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
        position: gpui::point(px(130.), px(545.)),
        pressed_button: None,
        modifiers: Modifiers::none(),
    });
    let image = s.render_after(
        size(px(1280.), px(800.)),
        |_, cx| {
            cx.new(|cx| {
                let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
                w.add_saved_host(
                    &vo_core::connection::SavedHost {
                        uri: "qemu+ssh://will@nas/system".into(),
                        autoconnect: false,
                    },
                    cx,
                );
                w
            })
        },
        vec![over],
    );
    assert_snapshot!("library_host_controls_hovered", image);
}
