//! The library sidebar: collapse and expand it, drag its edge to resize
//! it, and both are remembered.

use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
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
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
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

fn prefs(name: &str) -> vo_core::prefs::Prefs {
    let dir = std::env::temp_dir().join(format!("vo-sidebar-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    vo_core::prefs::Prefs::at(dir.join("settings"))
}

#[gpui::test]
fn the_library_collapses_to_a_strip_and_comes_back(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, None);
    click(cx, "library-collapse");
    assert!(!view.read_with(cx, |w, _| w.library_open()));
    assert!(cx.debug_bounds("library-vm-arch-gpu").is_none());
    click(cx, "library-expand");
    assert!(view.read_with(cx, |w, _| w.library_open()));
    assert!(cx.debug_bounds("library-vm-arch-gpu").is_some());
}

#[gpui::test]
fn f9_and_the_view_menu_toggle_it_too(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, None);
    cx.simulate_keystrokes("f9");
    cx.run_until_parked();
    assert!(!view.read_with(cx, |w, _| w.library_open()));
    click(cx, "menu-view");
    click(cx, "menu-item-library");
    assert!(view.read_with(cx, |w, _| w.library_open()));
}

#[gpui::test]
fn dragging_its_edge_resizes_it_within_limits(cx: &mut TestAppContext) {
    let p = prefs("drag");
    let (view, cx) = window(cx, Some(p.clone()));
    assert_eq!(view.read_with(cx, |w, _| w.library_width()), 260.);
    let edge = cx.debug_bounds("library-resize").expect("handle").center();
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        point(px(400.), edge.y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        point(px(400.), edge.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |w, _| w.library_width()), 400.);
    assert_eq!(p.get("library_width").as_deref(), Some("400"));
    // Too narrow to read: it stops at the minimum.
    let edge = cx.debug_bounds("library-resize").expect("handle").center();
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        point(px(20.), edge.y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    cx.simulate_mouse_up(point(px(20.), edge.y), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |w, _| w.library_width()), 180.);
}

#[gpui::test]
fn width_and_collapsed_state_come_back_next_time(cx: &mut TestAppContext) {
    let p = prefs("remember");
    p.set("library_width", "333");
    p.set("library_open", "false");
    let (view, cx) = window(cx, Some(p.clone()));
    view.read_with(cx, |w, _| {
        assert_eq!(w.library_width(), 333.);
        assert!(!w.library_open());
    });
    click(cx, "library-expand");
    assert_eq!(p.get("library_open").as_deref(), Some("true"));
}

#[gpui::test]
fn a_long_library_scrolls(cx: &mut TestAppContext) {
    use vo_core::library::{HostKind, HostNode, HostStatus, VmNode};
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
    let vms = (0..60)
        .map(|i| VmNode {
            name: format!("vm-{i:02}"),
            state: vo_model::PowerState::ShutOff,
            gpu: false,
            autostart: false,
        })
        .collect();
    let hosts = vec![HostNode {
        label: "big".into(),
        kind: HostKind::System,
        status: HostStatus::Connected,
        vms,
    }];
    let (_view, cx) = cx.add_window_view(move |_, cx| MainWindow::new(hosts, cx));
    cx.run_until_parked();
    let first = cx.debug_bounds("library-vm-vm-00").expect("listed");
    let window_h = cx.update(|w, _| w.viewport_size().height);
    let last = cx.debug_bounds("library-vm-vm-59").expect("listed");
    assert!(last.top() > window_h, "the list runs past the window");
    cx.simulate_event(gpui::ScrollEvent {
        position: first.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-3000.))),
        modifiers: Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
    cx.run_until_parked();
    let last = cx.debug_bounds("library-vm-vm-59").expect("listed");
    assert!(last.bottom() <= window_h, "scrolled to the end: {last:?}");
}

#[gpui::test]
fn a_long_name_is_cut_short_and_its_state_stays_inside(cx: &mut TestAppContext) {
    use vo_core::library::{HostKind, HostNode, HostStatus, VmNode};
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
    let name = "default-arch-playground-with-a-really-long-name";
    let hosts = vec![HostNode {
        label: "This computer with a long host name too".into(),
        kind: HostKind::System,
        status: HostStatus::Connected,
        vms: vec![VmNode {
            name: name.into(),
            state: vo_model::PowerState::Running,
            gpu: false,
            autostart: false,
        }],
    }];
    let (_view, cx) = cx.add_window_view(move |_, cx| MainWindow::new(hosts, cx));
    cx.run_until_parked();
    let row = cx
        .debug_bounds(Box::leak(format!("library-vm-{name}").into_boxed_str()))
        .expect("listed");
    let state = cx
        .debug_bounds(Box::leak(
            format!("library-vm-state-{name}").into_boxed_str(),
        ))
        .expect("state shown");
    let label = cx
        .debug_bounds(Box::leak(
            format!("library-vm-name-{name}").into_boxed_str(),
        ))
        .expect("name shown");
    assert!(state.right() <= row.right(), "{state:?} inside {row:?}");
    assert!(
        label.right() <= state.left(),
        "{label:?} ends before {state:?}"
    );
    let tag = cx.debug_bounds("library-host-tag-0").expect("host tag");
    assert!(
        tag.right() <= row.right() + px(1.),
        "{tag:?} inside the sidebar"
    );
}

#[gpui::test]
fn a_vm_named_like_one_on_another_host_opens_on_a_left_click(cx: &mut TestAppContext) {
    use vo_core::library::{HostKind, HostNode, HostStatus, VmNode};
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
    let vm = |name: &str| VmNode {
        name: name.into(),
        state: vo_model::PowerState::ShutOff,
        gpu: false,
        autostart: false,
    };
    let hosts = vec![
        HostNode {
            label: "first".into(),
            kind: HostKind::System,
            status: HostStatus::Connected,
            vms: vec![vm("vm-psp"), vm("other")],
        },
        HostNode {
            label: "second".into(),
            kind: HostKind::Ssh,
            status: HostStatus::Connected,
            vms: vec![vm("vm-psp"), vm("next")],
        },
    ];
    let (view, cx) = cx.add_window_view(move |_, cx| MainWindow::new(hosts, cx));
    cx.run_until_parked();
    // The second host's first VM sits right under its row.
    let host = cx.debug_bounds("library-host-1").expect("second host");
    let row = point(host.center().x, host.bottom() + px(17.));
    cx.simulate_click(row, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |w, _| w.tab_titles().len()),
        2,
        "the click opened it"
    );
}
