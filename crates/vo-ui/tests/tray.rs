//! Minimize to Tray: the window goes, the app keeps running (consoles,
//! open tabs), and the tray brings the same window back.

use gpui::{Modifiers, TestAppContext, WindowOptions};
use vo_ui::fixtures;
use vo_ui::main_window::MainWindow;

#[gpui::test]
fn the_window_hides_to_the_tray_and_comes_back_as_it_was(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(vo_ui::init_components);
    let (view, vcx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_tray(true, cx);
        w
    });
    view.update(vcx, |w, cx| w.request_open(0, "win11-dev", cx));
    vcx.run_until_parked();
    // File > Minimize to Tray.
    let file = vcx.debug_bounds("menu-file").expect("menu bar");
    vcx.simulate_click(file.center(), Modifiers::none());
    vcx.run_until_parked();
    let item = vcx
        .debug_bounds("menu-item-minimize-to-tray")
        .expect("the item is in File");
    vcx.simulate_click(item.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.windows().is_empty(), "the window is gone");
    // Its state lives on, and the tray opens it again.
    let tabs = view.read_with(cx, |w, _| w.tab_titles().join(","));
    assert_eq!(tabs, "Home,win11-dev");
    let back = view.clone();
    let opened = cx.update(|cx| cx.open_window(WindowOptions::default(), |_, _| back));
    cx.run_until_parked();
    drop(opened);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(view.read_with(cx, |w, _| w.tab_titles().join(",")), tabs);
}

#[gpui::test]
fn without_a_tray_the_window_stays(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, vcx) = cx.add_window_view(|_, cx| MainWindow::new(fixtures::demo_hosts(), cx));
    view.update_in(vcx, |w, window, _| w.hide_to_tray(window));
    vcx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "nowhere to bring it back from");
}
