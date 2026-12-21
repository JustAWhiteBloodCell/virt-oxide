//! Remote hosts are optional: a saved remote host waits until it's
//! connected (by clicking it, or in the Connection Manager), can be
//! disconnected again, and each host remembers whether it connects at start.

use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::connection::{HostsFile, SavedHost};
use vo_core::library::HostStatus;
use vo_libvirt::Hypervisor;
use vo_model::PowerState;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::connections::{ConnRow, ConnectionManager, ConnectionsEvent};
use vo_ui::main_window::MainWindow;
use vo_ui::theme::UI_FONT;

fn connector() -> vo_ui::main_window::Connector {
    Rc::new(|uri: &str| {
        let uri = uri.to_owned();
        Box::new(move || {
            Ok(
                Box::new(vo_libvirt::FakeHypervisor::new(uri.clone()).with_domain(
                    &vo_ui::fixtures::minimal_domain(if uri.contains("ssh") {
                        "nas-vm"
                    } else {
                        "local-vm"
                    }),
                    PowerState::ShutOff,
                )) as Box<dyn Hypervisor>,
            )
        })
    })
}

/// A window started from a hosts file holding this computer and a remote.
fn window<'a>(
    cx: &'a mut TestAppContext,
    tag: &str,
) -> (
    Entity<MainWindow>,
    &'a mut VisualTestContext,
    std::path::PathBuf,
) {
    cx.executor().allow_parking();
    cx.update(vo_ui::init_components);
    let dir = std::env::temp_dir().join(format!("vo-conns-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("hosts");
    std::fs::write(&file, "qemu:///system\nqemu+ssh://will@nas/system\n").unwrap();
    let path = file.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(Vec::new(), cx);
        w.set_connector(connector());
        let file = HostsFile::at(path);
        for h in file.entries().unwrap() {
            w.add_saved_host(&h, cx);
        }
        w.set_hosts_file(file);
        w
    });
    wait(&view, cx, 0, HostStatus::Connected);
    (view, cx, file)
}

fn status(view: &Entity<MainWindow>, cx: &mut VisualTestContext, host: usize) -> HostStatus {
    view.read_with(cx, |w, _| w.hosts()[host].status)
}

fn wait(view: &Entity<MainWindow>, cx: &mut VisualTestContext, host: usize, want: HostStatus) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while status(view, cx, host) != want {
        assert!(
            std::time::Instant::now() < deadline,
            "host {host} never became {want:?}"
        );
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, id: &str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(Box::leak(id.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Points at host `hi`'s row, so its controls show, and clicks `id`.
fn click_host_control(cx: &mut VisualTestContext, hi: usize, id: &str) {
    cx.run_until_parked();
    let row = cx
        .debug_bounds(Box::leak(format!("library-host-{hi}").into_boxed_str()))
        .expect("the host row is drawn");
    cx.simulate_mouse_move(row.center(), None, Modifiers::none());
    cx.run_until_parked();
    click(cx, id);
}

fn tag(cx: &mut VisualTestContext, hi: usize) -> bool {
    cx.debug_bounds(Box::leak(format!("library-host-tag-{hi}").into_boxed_str()))
        .is_some()
}

#[gpui::test]
fn a_saved_remote_host_waits_to_be_connected(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx, "wait");
    assert_eq!(status(&view, cx, 1), HostStatus::Disconnected);
    assert!(tag(cx, 1));
    assert!(cx.debug_bounds("library-vm-local-vm").is_some());
    assert!(cx.debug_bounds("library-vm-nas-vm").is_none());
    // Clicking it connects it.
    click(cx, "library-host-1");
    wait(&view, cx, 1, HostStatus::Connected);
    assert!(cx.debug_bounds("library-vm-nas-vm").is_some());
}

#[gpui::test]
fn a_host_disconnects_and_its_tabs_close(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx, "disconnect");
    click_host_control(cx, 1, "host-connect-1");
    wait(&view, cx, 1, HostStatus::Connected);
    view.update(cx, |w, cx| w.request_open(1, "nas-vm", cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |w, _| w.tab_titles().len()), 2);
    click_host_control(cx, 1, "host-disconnect-1");
    assert_eq!(status(&view, cx, 1), HostStatus::Disconnected);
    assert_eq!(
        view.read_with(cx, |w, _| w.tab_titles().len()),
        1,
        "only Home"
    );
    // The old connection's last words don't bring it back.
    std::thread::sleep(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(status(&view, cx, 1), HostStatus::Disconnected);
    assert!(cx.debug_bounds("library-vm-nas-vm").is_none());
    // This computer stays connected.
    assert_eq!(status(&view, cx, 0), HostStatus::Connected);
}

#[gpui::test]
fn the_connection_manager_connects_and_remembers_autoconnect(cx: &mut TestAppContext) {
    let (view, cx, file) = window(cx, "manager");
    view.update_in(cx, |w, window, cx| w.open_connections(window, cx));
    assert!(cx.debug_bounds("conn-row-0").is_some());
    assert!(cx.debug_bounds("conn-row-1").is_some());
    click(cx, "conn-connect-1");
    wait(&view, cx, 1, HostStatus::Connected);
    assert!(
        cx.debug_bounds("conn-disconnect-1").is_some(),
        "the row follows"
    );
    click(cx, "conn-auto-1");
    let saved = HostsFile::at(&file).entries().unwrap();
    assert!(saved[1].autoconnect, "nas now connects at start");
    assert!(saved[0].autoconnect);
    click(cx, "conn-disconnect-1");
    assert_eq!(status(&view, cx, 1), HostStatus::Disconnected);
    // Add opens Connect to Host over it.
    click(cx, "conn-add");
    assert!(view.read_with(cx, |w, _| w.connect_dialog().is_some()));
    click(cx, "connect-cancel");
    click(cx, "conn-close");
    assert!(view.read_with(cx, |w, _| w.connection_manager().is_none()));
}

#[gpui::test]
fn the_file_menu_opens_the_connection_manager(cx: &mut TestAppContext) {
    let (_, cx, _) = window(cx, "menu");
    let file = vo_core::menu::menus(&vo_core::menu::MenuContext::default())
        .into_iter()
        .find(|m| m.title == "File")
        .unwrap();
    assert!(file.items.iter().any(|i| i.label == "Connection Manager…"
        && i.command == vo_core::palette::Command::ConnectionManager));
    click(cx, "home-connections");
    assert!(cx.debug_bounds("conn-row-1").is_some());
}

#[gpui::test]
fn adding_a_remote_host_by_hand_connects_it_now(cx: &mut TestAppContext) {
    let (view, cx, file) = window(cx, "add");
    view.update(cx, |w, cx| {
        w.add_host("qemu+ssh://will@lab/system", true, cx)
    });
    wait(&view, cx, 2, HostStatus::Connected);
    let saved = HostsFile::at(&file).entries().unwrap();
    assert_eq!(saved[2], SavedHost::new("qemu+ssh://will@lab/system"));
    assert!(!saved[2].autoconnect, "but waits at the next start");
}

fn rows() -> Vec<ConnRow> {
    vec![
        ConnRow {
            host: 0,
            label: "This computer".into(),
            uri: "qemu:///system".into(),
            status: HostStatus::Connected,
            autoconnect: true,
        },
        ConnRow {
            host: 1,
            label: "nas".into(),
            uri: "qemu+ssh://will@nas/system".into(),
            status: HostStatus::Disconnected,
            autoconnect: false,
        },
        ConnRow {
            host: 2,
            label: "freebsd".into(),
            uri: "bhyve+ssh://root@freebsd.lan/system".into(),
            status: HostStatus::Offline,
            autoconnect: true,
        },
    ]
}

#[test]
fn connection_manager() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    s.update(vo_ui::init_components);
    let image = s.render_view(size(px(720.), px(420.)), |_, _| {
        ConnectionManager::new(rows())
    });
    assert_snapshot!("connection_manager", image);
}

#[gpui::test]
fn every_row_has_its_buttons(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = events.clone();
    let (_, cx) = cx.add_window_view(move |_, cx| {
        cx.subscribe_self(move |_, ev: &ConnectionsEvent, _| log.borrow_mut().push(ev.clone()))
            .detach();
        ConnectionManager::new(rows())
    });
    click(cx, "conn-disconnect-0");
    click(cx, "conn-connect-1");
    click(cx, "conn-connect-2");
    click(cx, "conn-auto-2");
    click(cx, "conn-remove-1");
    assert_eq!(
        events.borrow().as_slice(),
        [
            ConnectionsEvent::Disconnect(0),
            ConnectionsEvent::Connect(1),
            ConnectionsEvent::Connect(2),
            ConnectionsEvent::SetAutoconnect(2, false),
            ConnectionsEvent::Remove(1),
        ]
    );
}

#[gpui::test]
fn home_buttons_stay_inside_the_window(cx: &mut TestAppContext) {
    let (_, cx, _) = window(cx, "fit");
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    let b = cx.debug_bounds("home-connections").expect("drawn");
    assert!(
        b.right() <= px(1280.),
        "Connection Manager ends at {:?}",
        b.right()
    );
}

/// Points at host `hi`'s row and checks that its controls don't sit on
/// its status ("not connected", "local", ...): the status makes way.
fn controls_clear_the_status(cx: &mut VisualTestContext, hi: usize, controls: &[&str]) {
    cx.run_until_parked();
    let row = cx
        .debug_bounds(Box::leak(format!("library-host-{hi}").into_boxed_str()))
        .expect("the host row is drawn");
    cx.simulate_mouse_move(row.center(), None, Modifiers::none());
    cx.run_until_parked();
    let tag = cx.debug_bounds(Box::leak(format!("library-host-tag-{hi}").into_boxed_str()));
    for id in controls {
        let c = cx
            .debug_bounds(Box::leak(id.to_string().into_boxed_str()))
            .unwrap_or_else(|| panic!("{id} shows under the pointer"));
        assert!(
            c.right() <= row.right() && c.left() >= row.left(),
            "{id} {c:?} inside {row:?}"
        );
        if let Some(tag) = tag {
            assert!(
                !c.intersects(&tag),
                "host {hi}: {id} {c:?} is drawn over its status {tag:?}"
            );
        }
    }
}

#[gpui::test]
fn a_hosts_controls_never_sit_on_its_status(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx, "overlap");
    // "not connected", with Move up, Connect and Remove.
    controls_clear_the_status(cx, 1, &["host-up-1", "host-connect-1", "host-remove-1"]);
    // Off the row, the status is back.
    cx.simulate_mouse_move(gpui::point(px(900.), px(700.)), None, Modifiers::none());
    cx.run_until_parked();
    assert!(tag(cx, 1), "the status shows when the pointer leaves");
    // Connected: "local", with Move down, Disconnect and Remove.
    controls_clear_the_status(
        cx,
        0,
        &["host-down-0", "host-disconnect-0", "host-remove-0"],
    );
    click_host_control(cx, 1, "host-connect-1");
    wait(&view, cx, 1, HostStatus::Connected);
    controls_clear_the_status(cx, 1, &["host-up-1", "host-disconnect-1", "host-remove-1"]);
}
