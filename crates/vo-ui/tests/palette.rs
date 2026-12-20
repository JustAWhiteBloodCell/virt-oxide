//! The command palette in the main window: Ctrl+K, type, Enter.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::host::HostCommand;
use vo_ui::fixtures;
use vo_ui::main_window::{HostLink, MainWindow};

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

#[gpui::test]
fn ctrl_k_type_enter_opens_a_vm(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    let p = view
        .read_with(cx, |w, _| w.palette())
        .expect("palette open");
    cx.simulate_input("debian");
    cx.run_until_parked();
    p.read_with(cx, |p, _| assert_eq!(p.shown(), vec!["debian-13-build"]));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |w, _| {
        assert!(w.palette().is_none(), "closes after running");
        assert_eq!(w.active_tab_title(), "debian-13-build");
    });
}

#[gpui::test]
fn arrows_pick_and_escape_closes(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    sent.0.borrow_mut().clear();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    let p = view.read_with(cx, |w, _| w.palette()).unwrap();
    // arch-gpu is open and off: "Power on arch-gpu" leads.
    p.read_with(cx, |p, _| {
        assert_eq!(p.selected_label(), Some("Power on arch-gpu"))
    });
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    p.read_with(cx, |p, _| {
        assert_eq!(p.selected_label(), Some("Settings of arch-gpu"))
    });
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::Start("arch-gpu".into())]
    );

    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.palette()).is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.palette()).is_none());
}

#[gpui::test]
fn the_toolbar_search_box_opens_it(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    let b = cx.debug_bounds("tool-search").expect("drawn");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.palette()).is_some());
}

#[test]
fn main_window_palette() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.open_palette(window, cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_palette", image);
}
