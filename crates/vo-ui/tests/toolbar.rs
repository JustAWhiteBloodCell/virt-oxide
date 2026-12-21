//! The toolbar: icons by default, names on request, and a tooltip on
//! hover saying what each button does.

use std::time::Duration;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_ui::fixtures;
use vo_ui::main_window::MainWindow;

fn window(
    cx: &mut TestAppContext,
    prefs: Option<vo_core::prefs::Prefs>,
) -> (Entity<MainWindow>, &mut VisualTestContext) {
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        if let Some(p) = prefs {
            w.set_prefs(p);
        }
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w
    });
    cx.run_until_parked();
    (view, cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn icons_only_until_labels_are_asked_for_and_that_is_remembered(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("vo-toolbar-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = vo_core::prefs::Prefs::at(dir.join("settings"));
    let (view, cx) = window(cx, Some(prefs.clone()));
    let narrow = cx.debug_bounds("tool-power-on").unwrap().size.width;
    assert!(narrow < gpui::px(40.), "just an icon: {narrow:?}");
    click(cx, "menu-view");
    click(cx, "menu-item-show-toolbar-labels");
    assert!(view.read_with(cx, |w, _| w.toolbar_labels()));
    let wide = cx.debug_bounds("tool-power-on").unwrap().size.width;
    assert!(wide > narrow + gpui::px(30.), "icon and name: {wide:?}");
    assert_eq!(prefs.get("toolbar_labels").as_deref(), Some("true"));
}

#[gpui::test]
fn hovering_a_button_says_what_it_does(cx: &mut TestAppContext) {
    let (_, cx) = window(cx, None);
    assert!(cx.debug_bounds("tooltip").is_none());
    let b = cx.debug_bounds("tool-power-on").unwrap();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds("tooltip").is_some(), "tooltip shown");
}

#[test]
fn main_window_toolbar_icons() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_toolbar_icons", image);
}

const TOOLS: &[&str] = &[
    "tool-power-on",
    "tool-pause",
    "tool-resume",
    "tool-shut-down",
    "tool-power-off",
    "tool-snapshot",
    "tool-snapshot-manager",
    "tool-usb",
    "tool-summary",
    "tool-console",
    "tool-serial",
    "tool-ctrl-alt-del",
    "tool-fullscreen",
    "tool-pop-out",
    "tool-search",
];

#[gpui::test]
fn toolbar_labels_stay_inside_a_small_window(cx: &mut TestAppContext) {
    // Will: "text for show toolbar labels should be smaller because
    // otherwise on my ... screen it goes off the side".
    let (view, cx) = window(cx, None);
    view.update(cx, |w, cx| {
        if !w.toolbar_labels() {
            w.toggle_toolbar_labels(cx)
        }
    });
    for width in [1366., 1024., 800.] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        cx.run_until_parked();
        let mut drawn = 0;
        for id in TOOLS {
            let Some(b) = cx.debug_bounds(id) else {
                continue;
            };
            drawn += 1;
            assert!(
                b.right() <= gpui::px(width),
                "{id} ends at {:?} in a {width}px window",
                b.right()
            );
        }
        assert!(drawn >= 9, "the toolbar is drawn");
    }
    // Labels are small 11px type (18px lines), not 13px body text (19.5px).
    let label = cx.debug_bounds("tool-power-on-label").expect("labelled");
    assert!(label.size.height <= gpui::px(18.), "{label:?}");
}

#[test]
fn main_window_toolbar_labels() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1024.), gpui::px(640.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.toggle_toolbar_labels(cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_toolbar_labels", image);
}
