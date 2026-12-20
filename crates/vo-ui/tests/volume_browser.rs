//! Browse… for an ISO or disk image: the host's storage pools and their
//! volumes, like virt-manager, for the New VM wizard and VM Settings.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::host::{HostCommand, HostEvent, StorageView};
use vo_libvirt::{PoolInfo, VolumeInfo};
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
    cx.run_until_parked();
    (view, cx, sent)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn storage() -> StorageView {
    let pool = |name: &str, path: &str| PoolInfo {
        name: name.into(),
        active: true,
        path: Some(path.into()),
        available: 1 << 40,
        capacity: 2 << 40,
        allocation: 1 << 40,
        kind: "dir".into(),
    };
    let vol = |dir: &str, name: &str, format: &str| VolumeInfo {
        name: name.into(),
        path: format!("{dir}/{name}"),
        format: format.into(),
        capacity: 5 << 30,
        allocation: 5 << 30,
    };
    let mut volumes = BTreeMap::new();
    volumes.insert(
        "default".to_owned(),
        vec![
            vol("/var/lib/libvirt/images", "win11.qcow2", "qcow2"),
            vol("/var/lib/libvirt/images", "fedora-41.iso", "iso"),
        ],
    );
    volumes.insert(
        "isos".to_owned(),
        vec![vol("/srv/isos", "debian-13.iso", "iso")],
    );
    StorageView {
        pools: vec![
            pool("default", "/var/lib/libvirt/images"),
            pool("isos", "/srv/isos"),
        ],
        volumes,
        users: BTreeMap::new(),
    }
}

#[gpui::test]
fn the_wizard_browses_the_hosts_isos(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_new_vm(cx));
    click(cx, "iso-browse");
    assert!(sent.0.borrow().contains(&HostCommand::FetchStorage));
    let b = view
        .read_with(cx, |w, _| w.volume_browser())
        .expect("browser");
    view.update(cx, |w, cx| w.apply(0, HostEvent::Storage(storage()), cx));
    cx.run_until_parked();
    b.read_with(cx, |b, _| {
        let names: Vec<String> = b.listed().into_iter().map(|v| v.name).collect();
        assert_eq!(names, ["fedora-41.iso"], "only ISOs, default pool first");
    });
    click(cx, "browse-pool-isos");
    click(cx, "browse-vol-0");
    click(cx, "browse-choose");
    assert!(view.read_with(cx, |w, _| w.volume_browser()).is_none());
    let wiz = view
        .read_with(cx, |w, _| w.new_vm_wizard())
        .expect("wizard stays");
    assert_eq!(
        wiz.read_with(cx, |w, _| w.path().to_owned()),
        "/srv/isos/debian-13.iso"
    );
}

/// Will: "file listing needs a refresh button". An ISO copied into a
/// pool's folder while the browser is open shows up after Refresh, which
/// asks the host to re-read its pools; the pool being looked at stays.
#[gpui::test]
fn refresh_lists_isos_added_since_the_browser_opened(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_new_vm(cx));
    click(cx, "iso-browse");
    view.update(cx, |w, cx| w.apply(0, HostEvent::Storage(storage()), cx));
    click(cx, "browse-pool-isos");
    let fetches = || {
        sent.0
            .borrow()
            .iter()
            .filter(|c| **c == HostCommand::FetchStorage)
            .count()
    };
    assert_eq!(fetches(), 1);
    click(cx, "browse-refresh");
    assert_eq!(fetches(), 2, "Refresh asks the host again");

    let mut newer = storage();
    newer.volumes.get_mut("isos").unwrap().push(VolumeInfo {
        name: "haiku-r1beta6-x86_64-anyboot.iso".into(),
        path: "/srv/isos/haiku-r1beta6-x86_64-anyboot.iso".into(),
        format: "iso".into(),
        capacity: 1 << 30,
        allocation: 1 << 30,
    });
    view.update(cx, |w, cx| w.apply(0, HostEvent::Storage(newer), cx));
    cx.run_until_parked();
    let b = view
        .read_with(cx, |w, _| w.volume_browser())
        .expect("browser");
    b.read_with(cx, |b, _| {
        let names: Vec<String> = b.listed().into_iter().map(|v| v.name).collect();
        assert_eq!(names, ["debian-13.iso", "haiku-r1beta6-x86_64-anyboot.iso"]);
    });
}

#[gpui::test]
fn settings_puts_a_browsed_iso_in_the_cd_drive(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.open_settings(cx);
    });
    click(cx, "hardware-disk-1");
    click(cx, "cd-browse");
    view.update(cx, |w, cx| w.apply(0, HostEvent::Storage(storage()), cx));
    click(cx, "browse-vol-0");
    click(cx, "browse-choose");
    let d = view
        .read_with(cx, |w, _| w.settings_dialog())
        .expect("settings stays");
    let xml = d.read_with(cx, |d, _| d.pending_xml()).expect("a change");
    assert!(
        xml.contains("/var/lib/libvirt/images/fedora-41.iso"),
        "{xml}"
    );
}

#[gpui::test]
fn cancel_leaves_the_field_alone(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| w.open_new_vm(cx));
    click(cx, "iso-browse");
    click(cx, "browse-cancel");
    assert!(view.read_with(cx, |w, _| w.volume_browser()).is_none());
    let wiz = view.read_with(cx, |w, _| w.new_vm_wizard()).unwrap();
    assert_eq!(wiz.read_with(cx, |w, _| w.path().to_owned()), "");
}

#[test]
fn main_window_volume_browser() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.browse_for_test(0, cx);
        w.apply(0, HostEvent::Storage(storage()), cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_volume_browser", image);
}
