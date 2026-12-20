//! The library's hosts: adding one keeps the others (This computer
//! included), and hosts can be moved and removed, all remembered.

use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::connection::HostsFile;
use vo_libvirt::Hypervisor;
use vo_model::PowerState;
use vo_ui::main_window::MainWindow;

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
    let dir = std::env::temp_dir().join(format!("vo-hosts-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("hosts");
    let path = file.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(Vec::new(), cx);
        w.set_connector(connector());
        // As at first start: nothing saved, so the local host.
        w.add_host("qemu:///system", false, cx);
        w.set_hosts_file(HostsFile::at(path));
        w
    });
    cx.run_until_parked();
    (view, cx, file)
}

fn saved(file: &std::path::Path) -> Vec<String> {
    HostsFile::at(file).load().unwrap()
}

fn labels(view: &Entity<MainWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |w, _| {
        w.host_order()
            .into_iter()
            .map(|i| w.hosts()[i].label.clone())
            .collect()
    })
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    // The controls show while the pointer is over the host's row.
    let row = id.rsplit('-').next().unwrap();
    let row = cx
        .debug_bounds(Box::leak(format!("library-host-{row}").into_boxed_str()))
        .expect("the host row is drawn");
    cx.simulate_mouse_move(row.center(), None, Modifiers::none());
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn adding_a_remote_keeps_this_computer(cx: &mut TestAppContext) {
    let (view, cx, file) = window(cx, "keep");
    view.update(cx, |w, cx| {
        w.add_host("qemu+ssh://will@nas/system", true, cx)
    });
    assert_eq!(
        saved(&file),
        ["qemu:///system", "qemu+ssh://will@nas/system"],
        "the local host is saved too, first"
    );
    assert_eq!(labels(&view, cx), ["This computer", "nas"]);
}

#[gpui::test]
fn hosts_move_and_go_and_that_is_remembered(cx: &mut TestAppContext) {
    let (view, cx, file) = window(cx, "order");
    view.update(cx, |w, cx| {
        w.add_host("qemu+ssh://will@nas/system", true, cx)
    });
    cx.run_until_parked();
    click(cx, "host-up-1");
    assert_eq!(labels(&view, cx), ["nas", "This computer"]);
    assert_eq!(
        saved(&file),
        ["qemu+ssh://will@nas/system", "qemu:///system"]
    );
    click(cx, "host-down-1");
    assert_eq!(labels(&view, cx), ["This computer", "nas"]);
    // Removing a host closes its tabs and forgets it.
    view.update(cx, |w, cx| w.request_open(1, "nas-vm", cx));
    click(cx, "host-remove-1");
    assert_eq!(labels(&view, cx), ["This computer"]);
    assert_eq!(saved(&file), ["qemu:///system"]);
    assert!(
        view.read_with(cx, |w, _| w.tab_titles().len() == 1),
        "only Home"
    );
    assert!(cx.debug_bounds("library-vm-nas-vm").is_none());
    // It can be added back.
    view.update(cx, |w, cx| {
        w.add_host("qemu+ssh://will@nas/system", true, cx)
    });
    assert_eq!(labels(&view, cx), ["This computer", "nas"]);
}

#[gpui::test]
fn the_new_vm_wizard_starts_on_this_computer(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx, "wizard");
    view.update(cx, |w, cx| {
        w.add_host("qemu+ssh://will@nas/system", true, cx)
    });
    cx.run_until_parked();
    click(cx, "host-up-1");
    // Remote first in the library; no tab open.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while view.read_with(cx, |w, _| {
        w.hosts()
            .iter()
            .any(|h| h.status != vo_core::library::HostStatus::Connected)
    }) {
        assert!(std::time::Instant::now() < deadline);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    view.update(cx, |w, cx| w.open_new_vm(cx));
    let wizard = view.read_with(cx, |w, _| w.new_vm_wizard()).unwrap();
    assert_eq!(
        wizard.read_with(cx, |w, _| w.host().label.clone()),
        "This computer (qemu:///system)"
    );
    // And the host is picked on the first step.
    assert!(cx.debug_bounds("wizard-host-1").is_some());
}

fn wait_connected(view: &Entity<MainWindow>, cx: &mut VisualTestContext) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while view.read_with(cx, |w, _| {
        w.hosts()
            .iter()
            .any(|h| h.status != vo_core::library::HostStatus::Connected)
    }) {
        assert!(std::time::Instant::now() < deadline);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[gpui::test]
fn a_host_folds_shut_and_stays_that_way(cx: &mut TestAppContext) {
    let (view, cx, file) = window(cx, "fold");
    let prefs = vo_core::prefs::Prefs::at(file.with_file_name("settings"));
    view.update(cx, |w, _| w.set_prefs(prefs.clone()));
    view.update(cx, |w, cx| {
        w.add_host("qemu+ssh://will@nas/system", true, cx)
    });
    wait_connected(&view, cx);
    assert!(cx.debug_bounds("library-vm-nas-vm").is_some());
    let label = cx.debug_bounds("library-host-fold-1").unwrap();
    cx.simulate_click(label.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("library-vm-nas-vm").is_none(), "folded");
    assert!(cx.debug_bounds("library-vm-local-vm").is_some());
    assert_eq!(
        prefs.get("library_collapsed").as_deref(),
        Some("qemu+ssh://will@nas/system")
    );
    // A new window (the next start) reads it back.
    view.update(cx, |w, cx| {
        w.set_prefs(prefs.clone());
        cx.notify()
    });
    assert!(view.read_with(cx, |w, _| w.host_collapsed(1)));
    let label = cx.debug_bounds("library-host-fold-1").unwrap();
    cx.simulate_click(label.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("library-vm-nas-vm").is_some(), "open again");
}

#[gpui::test]
fn rows_keep_their_height_in_a_short_window(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx, "short");
    view.update(cx, |w, cx| {
        w.add_host("qemu+ssh://will@nas/system", true, cx)
    });
    wait_connected(&view, cx);
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(140.)));
    cx.run_until_parked();
    let row = cx.debug_bounds("library-vm-nas-vm").expect("drawn");
    assert_eq!(row.size.height, gpui::px(30.), "not squashed");
}
