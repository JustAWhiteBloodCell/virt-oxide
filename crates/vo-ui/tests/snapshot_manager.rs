//! The Snapshot Manager (VMware's Ctrl+M): the tree, Take Snapshot, Go To
//! and Delete, and how the main window drives it through the host.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::{HostCommand, HostEvent};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::snapshots::{Mode, SnapshotEvent, SnapshotManager};
use vo_ui::{fixtures, theme::UI_FONT};

const SIZE: (f32, f32) = (920., 600.);

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

fn manager(
    cx: &mut TestAppContext,
) -> (
    Entity<SnapshotManager>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<SnapshotEvent>>>,
) {
    cx.update(vo_ui::init_components);
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut m = SnapshotManager::new("win11-dev", true, window, cx);
        m.set_tree(fixtures::win11_snapshots(), cx);
        cx.subscribe_self(move |_, ev: &SnapshotEvent, _| log.borrow_mut().push(ev.clone()))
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

#[gpui::test]
fn opens_on_you_are_here(cx: &mut TestAppContext) {
    let (view, cx, _) = manager(cx);
    view.read_with(cx, |m, _| {
        assert_eq!(m.selected(), None);
        assert_eq!(m.mode(), &Mode::Browse);
    });
    assert!(cx.debug_bounds("snap-here").is_some());
    assert!(
        cx.debug_bounds("snap-goto").is_none(),
        "nothing to go to until a snapshot is picked"
    );
}

#[gpui::test]
fn go_to_asks_first_then_reverts(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "snap-node-Drivers installed");
    view.read_with(cx, |m, _| {
        assert_eq!(m.selected(), Some("Drivers installed"))
    });
    click(cx, "snap-goto");
    view.read_with(cx, |m, _| {
        assert_eq!(m.mode(), &Mode::ConfirmRevert("Drivers installed".into()))
    });
    assert!(events.borrow().is_empty(), "nothing happens before OK");
    click(cx, "snap-confirm");
    assert_eq!(
        *events.borrow(),
        [SnapshotEvent::Revert("Drivers installed".into())]
    );
    view.read_with(cx, |m, _| {
        assert!(m.busy());
        assert_eq!(m.mode(), &Mode::Browse);
    });
    // The host's answer ends the wait.
    view.update(cx, |m, cx| m.set_tree(fixtures::win11_snapshots(), cx));
    view.read_with(cx, |m, _| assert!(!m.busy()));
}

#[gpui::test]
fn cancel_backs_out_of_a_confirmation(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "snap-node-Clean install");
    click(cx, "snap-delete");
    click(cx, "snap-cancel");
    view.read_with(cx, |m, _| assert_eq!(m.mode(), &Mode::Browse));
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn delete_keeps_or_takes_the_children(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "snap-node-Drivers installed");
    click(cx, "snap-delete-children");
    click(cx, "snap-confirm");
    view.update(cx, |m, cx| m.set_tree(fixtures::win11_snapshots(), cx));
    click(cx, "snap-node-Testing GPU");
    assert!(
        cx.debug_bounds("snap-delete-children").is_none(),
        "a leaf has no children to delete"
    );
    click(cx, "snap-delete");
    click(cx, "snap-confirm");
    assert_eq!(
        *events.borrow(),
        [
            SnapshotEvent::Delete {
                snapshot: "Drivers installed".into(),
                children: true
            },
            SnapshotEvent::Delete {
                snapshot: "Testing GPU".into(),
                children: false
            },
        ]
    );
}

#[gpui::test]
fn take_snapshot_suggests_a_name(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "snap-take");
    view.read_with(cx, |m, cx| {
        assert_eq!(m.mode(), &Mode::Take);
        assert_eq!(m.take_name(cx), "Snapshot 1");
    });
    view.update_in(cx, |m, window, cx| {
        m.set_take_fields("Before 25H2", "feature update", window, cx)
    });
    click(cx, "snap-take-confirm");
    assert_eq!(
        *events.borrow(),
        [SnapshotEvent::Take {
            snapshot: "Before 25H2".into(),
            description: "feature update".into()
        }]
    );
}

#[gpui::test]
fn a_taken_name_is_refused(cx: &mut TestAppContext) {
    let (view, cx, events) = manager(cx);
    click(cx, "snap-take");
    view.update_in(cx, |m, window, cx| {
        m.set_take_fields("Clean install", "", window, cx)
    });
    click(cx, "snap-take-confirm");
    assert!(events.borrow().is_empty());
    view.read_with(cx, |m, _| {
        assert_eq!(
            m.error(),
            Some("There is already a snapshot named “Clean install”.")
        )
    });
}

#[test]
fn snapshot_manager() {
    let mut s = snap();
    let image = s.render_view(size(px(SIZE.0), px(SIZE.1)), |window, cx| {
        vo_ui::init_components(cx);
        let mut m = SnapshotManager::new("win11-dev", true, window, cx);
        m.set_tree(fixtures::win11_snapshots(), cx);
        m.select(Some("Drivers installed".into()), cx);
        m
    });
    assert_snapshot!("snapshot_manager", image);
}

#[test]
fn snapshot_manager_take() {
    let mut s = snap();
    let image = s.render_view(size(px(SIZE.0), px(SIZE.1)), |window, cx| {
        vo_ui::init_components(cx);
        let mut m = SnapshotManager::new("win11-dev", true, window, cx);
        m.set_tree(fixtures::win11_snapshots(), cx);
        m.start_take(window, cx);
        m
    });
    assert_snapshot!("snapshot_manager_take", image);
}

#[test]
fn snapshot_manager_confirm_revert() {
    let mut s = snap();
    let image = s.render_view(size(px(SIZE.0), px(SIZE.1)), |window, cx| {
        vo_ui::init_components(cx);
        let mut m = SnapshotManager::new("win11-dev", true, window, cx);
        m.set_tree(fixtures::win11_snapshots(), cx);
        m.select(Some("Clean install".into()), cx);
        m.ask_revert(cx);
        m
    });
    assert_snapshot!("snapshot_manager_confirm_revert", image);
}

#[test]
fn snapshot_manager_empty() {
    let mut s = snap();
    let image = s.render_view(size(px(SIZE.0), px(SIZE.1)), |window, cx| {
        vo_ui::init_components(cx);
        let mut m = SnapshotManager::new("arch-gpu", false, window, cx);
        m.set_tree(vo_core::snapshots::SnapshotTree::new(vec![], None), cx);
        m
    });
    assert_snapshot!("snapshot_manager_empty", image);
}

// The main window side.

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl Recorder {
    fn take(&self) -> Vec<HostCommand> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

fn main_window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder) {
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
    view.update(cx, |w, cx| {
        w.request_open(0, "arch-gpu", cx);
        w.apply(
            0,
            HostEvent::Xml {
                name: "arch-gpu".into(),
                xml: fixtures::ARCH_GPU_XML.into(),
            },
            cx,
        );
    });
    sent.take();
    (view, cx, sent)
}

#[gpui::test]
fn ctrl_m_opens_the_manager_and_asks_for_the_tree(cx: &mut TestAppContext) {
    let (view, cx, sent) = main_window(cx);
    cx.simulate_keystrokes("ctrl-m");
    cx.run_until_parked();
    assert_eq!(
        sent.take(),
        [HostCommand::FetchSnapshots("arch-gpu".into())]
    );
    let m = view
        .read_with(cx, |w, _| w.snapshot_manager())
        .expect("manager open");
    m.read_with(cx, |m, _| assert!(m.tree().is_none(), "loading"));

    let tree = fixtures::win11_snapshots();
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Snapshots {
                name: "arch-gpu".into(),
                list: tree.snapshots().to_vec(),
                current: tree.current().map(Into::into),
            },
            cx,
        )
    });
    m.read_with(cx, |m, _| assert_eq!(m.tree(), Some(&tree)));

    // Actions go to the host; failures come back to the manager.
    click(cx, "snap-node-Clean install");
    click(cx, "snap-goto");
    click(cx, "snap-confirm");
    assert_eq!(
        sent.take(),
        [HostCommand::RevertSnapshot {
            name: "arch-gpu".into(),
            snapshot: "Clean install".into()
        }]
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "revert to a snapshot of",
                error: "boom".into(),
            },
            cx,
        )
    });
    m.read_with(cx, |m, _| {
        assert!(!m.busy());
        assert_eq!(
            m.error(),
            Some("Could not revert to a snapshot of arch-gpu: boom")
        );
    });

    click(cx, "snap-close");
    assert!(view.read_with(cx, |w, _| w.snapshot_manager()).is_none());
}

#[gpui::test]
fn toolbar_snapshot_opens_take_snapshot(cx: &mut TestAppContext) {
    let (view, cx, sent) = main_window(cx);
    click(cx, "tool-snapshot");
    let m = view
        .read_with(cx, |w, _| w.snapshot_manager())
        .expect("manager open");
    m.read_with(cx, |m, _| assert_eq!(m.mode(), &Mode::Take));
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Snapshots {
                name: "arch-gpu".into(),
                list: vec![],
                current: None,
            },
            cx,
        )
    });
    m.read_with(cx, |m, cx| assert_eq!(m.take_name(cx), "Snapshot 1"));
    click(cx, "snap-take-confirm");
    assert_eq!(
        sent.take(),
        [
            HostCommand::FetchSnapshots("arch-gpu".into()),
            HostCommand::TakeSnapshot {
                name: "arch-gpu".into(),
                snapshot: "Snapshot 1".into(),
                description: String::new()
            }
        ]
    );
}
