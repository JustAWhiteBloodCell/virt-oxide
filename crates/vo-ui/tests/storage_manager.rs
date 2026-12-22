//! The Virtual Storage Manager: pools on the left, their disks on the
//! right, and the disk tools (new, expand, convert, compact, delete).

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::{HostCommand, HostEvent};
use vo_core::storage::StorageOp;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::storage::{StorageEvent, StorageManager, Tool};
use vo_ui::{fixtures, theme::UI_FONT};

const SIZE: (f32, f32) = (980., 660.);
const GIB: u64 = 1 << 30;

fn manager(
    cx: &mut TestAppContext,
) -> (
    Entity<StorageManager>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<StorageEvent>>>,
) {
    cx.update(vo_ui::init_components);
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut m = StorageManager::new("This computer", window, cx);
        m.set_storage(fixtures::demo_storage(), cx);
        cx.subscribe_self(move |_, ev: &StorageEvent, _| log.borrow_mut().push(ev.clone()))
            .detach();
        m
    });
    cx.run_until_parked();
    (view, cx, events)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn ran(events: &Rc<RefCell<Vec<StorageEvent>>>) -> Option<StorageOp> {
    match events.borrow().last() {
        Some(StorageEvent::Run(op)) => Some(op.clone()),
        _ => None,
    }
}

#[gpui::test]
fn opens_on_the_first_pool_with_its_disks(cx: &mut TestAppContext) {
    let (view, cx, _) = manager(cx);
    view.read_with(cx, |m, _| {
        assert_eq!(m.pool(), Some("default"));
        assert_eq!(m.volume(), None);
    });
    click(cx, "sto-vol-fedora-41.qcow2");
    view.read_with(cx, |m, _| assert_eq!(m.volume(), Some("fedora-41.qcow2")));
    click(cx, "sto-pool-nvme");
    view.read_with(cx, |m, _| {
        assert_eq!(m.pool(), Some("nvme"));
        assert_eq!(m.volume(), None, "a new pool starts with nothing picked");
    });
}

#[gpui::test]
fn a_new_disk_goes_to_the_host(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "sto-new");
    view.update(cx, |m, cx| {
        m.set_name_text("scratch.qcow2", cx);
        m.set_size_text("20", cx);
    });
    click(cx, "sto-go");
    assert_eq!(
        ran(&events),
        Some(StorageOp::Create {
            pool: "default".into(),
            name: "scratch.qcow2".into(),
            capacity: 20 * GIB,
            format: "qcow2".into(),
        })
    );
    view.read_with(cx, |m, _| assert!(m.is_busy()));
}

#[gpui::test]
fn picking_raw_renames_the_new_disk(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "sto-new");
    view.update(cx, |m, cx| m.set_size_text("8G", cx));
    click(cx, "sto-fmt-raw");
    click(cx, "sto-go");
    let Some(StorageOp::Create { name, format, .. }) = ran(&events) else {
        panic!("expected create")
    };
    assert_eq!((name.as_str(), format.as_str()), ("disk1.raw", "raw"));
}

/// A ZFS or LVM pool holds raw volumes only: qcow2 isn't offered there,
/// and new disks get plain names.
#[gpui::test]
fn a_zfs_pool_makes_raw_volumes_only(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    let mut storage = fixtures::demo_storage();
    storage.pools.push(vo_libvirt::PoolInfo {
        name: "tank".into(),
        active: true,
        path: Some("/dev/zvol/tank".into()),
        available: 500 * GIB,
        capacity: 1000 * GIB,
        allocation: 0,
        kind: "zfs".into(),
    });
    view.update(cx, |m, cx| m.set_storage(storage, cx));
    click(cx, "sto-pool-tank");
    click(cx, "sto-new");
    assert!(
        cx.debug_bounds("sto-fmt-qcow2").is_none(),
        "no qcow2 on ZFS"
    );
    view.update(cx, |m, cx| m.set_size_text("8G", cx));
    click(cx, "sto-go");
    assert_eq!(
        ran(&events),
        Some(StorageOp::Create {
            pool: "tank".into(),
            name: "disk1".into(),
            capacity: 8 * GIB,
            format: "raw".into(),
        })
    );
}

#[gpui::test]
fn expanding_a_disk_in_use_is_refused_with_the_reason(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "sto-vol-fedora-41.qcow2");
    click(cx, "sto-expand");
    view.update(cx, |m, cx| m.set_size_text("64", cx));
    view.read_with(cx, |m, _| {
        assert_eq!(
            m.error(),
            Some("Shut down fedora-41 first: it is using this disk.".into())
        )
    });
    click(cx, "sto-go");
    assert_eq!(ran(&events), None);

    click(cx, "sto-vol-debian-13-build.qcow2");
    click(cx, "sto-expand");
    view.update(cx, |m, cx| m.set_size_text("60", cx));
    click(cx, "sto-go");
    assert_eq!(
        ran(&events),
        Some(StorageOp::Expand {
            pool: "default".into(),
            name: "debian-13-build.qcow2".into(),
            capacity: 60 * GIB,
        })
    );
}

#[gpui::test]
fn convert_suggests_a_name_in_the_new_format(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "sto-vol-old-backup.raw");
    click(cx, "sto-convert");
    view.read_with(cx, |m, _| assert_eq!(m.name_text(), "old-backup.qcow2"));
    click(cx, "sto-go");
    assert_eq!(
        ran(&events),
        Some(StorageOp::Copy {
            pool: "default".into(),
            name: "old-backup.raw".into(),
            new_name: "old-backup.qcow2".into(),
            format: "qcow2".into(),
        })
    );
}

#[gpui::test]
fn compact_and_delete_ask_first(cx: &mut TestAppContext) {
    let (_, cx, events) = manager(cx);
    click(cx, "sto-vol-debian-13-build.qcow2");
    click(cx, "sto-compact");
    assert_eq!(ran(&events), None, "nothing until confirmed");
    click(cx, "sto-go");
    assert_eq!(
        ran(&events),
        Some(StorageOp::Compact {
            pool: "default".into(),
            name: "debian-13-build.qcow2".into(),
        })
    );
}

#[gpui::test]
fn disks_in_use_or_under_snapshots_are_not_deleted(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "sto-vol-win11-dev.qcow2");
    click(cx, "sto-delete");
    view.read_with(cx, |m, _| {
        assert_eq!(
            m.error(),
            Some(
                "This disk is under a snapshot of win11-dev. Delete win11-dev's snapshots first."
                    .into()
            )
        )
    });
    click(cx, "sto-go");
    assert_eq!(ran(&events), None);

    click(cx, "sto-vol-old-backup.raw");
    click(cx, "sto-delete");
    click(cx, "sto-go");
    assert_eq!(
        ran(&events),
        Some(StorageOp::Delete {
            pool: "default".into(),
            name: "old-backup.raw".into(),
        })
    );
}

#[gpui::test]
fn the_host_answer_ends_the_wait_and_errors_stay_visible(cx: &mut TestAppContext) {
    let (view, cx, _) = manager(cx);
    click(cx, "sto-vol-old-backup.raw");
    click(cx, "sto-delete");
    click(cx, "sto-go");
    view.update(cx, |m, cx| {
        m.set_host_error(
            "Could not delete the disk old-backup.raw: permission denied".into(),
            cx,
        );
        m.set_storage(fixtures::demo_storage(), cx);
    });
    view.read_with(cx, |m, _| {
        assert!(!m.is_busy());
        assert!(m.error().unwrap().contains("permission denied"));
        assert_eq!(m.volume(), Some("old-backup.raw"), "selection kept");
    });
}

// Screenshots.

fn render(
    f: impl FnOnce(&mut StorageManager, &mut gpui::Window, &mut gpui::Context<StorageManager>) + 'static,
) -> image::RgbaImage {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    s.render_view(size(px(SIZE.0), px(SIZE.1)), move |window, cx| {
        vo_ui::init_components(cx);
        let mut m = StorageManager::new("This computer", window, cx);
        m.set_storage(fixtures::demo_storage(), cx);
        f(&mut m, window, cx);
        m
    })
}

#[test]
fn storage_manager() {
    assert_snapshot!(
        "storage_manager",
        render(|m, _, cx| m.select_volume("win11-dev.qcow2", cx))
    );
}

#[test]
fn storage_manager_expand() {
    assert_snapshot!(
        "storage_manager_expand",
        render(|m, window, cx| {
            m.select_volume("debian-13-build.qcow2", cx);
            m.start(Tool::Expand, window, cx);
            m.set_size_text("60", cx);
        })
    );
}

#[test]
fn storage_manager_new_disk() {
    assert_snapshot!(
        "storage_manager_new_disk",
        render(|m, window, cx| m.start(Tool::New, window, cx))
    );
}

// The main window side.

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

#[gpui::test]
fn home_opens_the_manager_and_tools_go_through_the_host(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w
    });
    click(cx, "home-storage");
    assert_eq!(*sent.0.borrow(), [HostCommand::FetchStorage]);
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Storage(fixtures::demo_storage()), cx)
    });
    click(cx, "sto-vol-old-backup.raw");
    click(cx, "sto-delete");
    click(cx, "sto-go");
    assert_eq!(
        sent.0.borrow()[1..],
        [HostCommand::Storage(StorageOp::Delete {
            pool: "default".into(),
            name: "old-backup.raw".into(),
        })]
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Failed {
                name: "old-backup.raw".into(),
                action: "delete the disk",
                error: "permission denied".into(),
            },
            cx,
        )
    });
    let m = view
        .read_with(cx, |w, _| w.storage_manager())
        .expect("still open");
    m.read_with(cx, |m, _| {
        assert_eq!(
            m.error(),
            Some("Could not delete the disk old-backup.raw: permission denied".into())
        )
    });
    click(cx, "sto-close");
    assert!(view.read_with(cx, |w, _| w.storage_manager()).is_none());
}
