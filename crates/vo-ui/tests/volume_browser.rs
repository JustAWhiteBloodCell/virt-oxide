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

/// The `isos` pool holding `n` ISOs.
fn many_isos(n: usize) -> StorageView {
    isos_in("isos", n)
}

fn isos_in(pool: &str, n: usize) -> StorageView {
    let mut s = storage();
    s.volumes.insert(
        pool.to_owned(),
        (0..n)
            .map(|i| VolumeInfo {
                name: format!("disc-{i:02}.iso"),
                path: format!("/srv/isos/disc-{i:02}.iso"),
                format: "iso".into(),
                capacity: 1 << 30,
                allocation: 1 << 30,
            })
            .collect(),
    );
    s
}

/// Will: "need scrollbar when relevant (particularly in image selection
/// screen)". A pool with more ISOs than fit has a scrollbar down the
/// list's right edge, and dragging its thumb brings the last ones into view.
#[gpui::test]
fn a_long_iso_list_has_a_scrollbar_to_drag(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point, px};
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| w.open_new_vm(cx));
    click(cx, "iso-browse");
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Storage(many_isos(40)), cx)
    });
    click(cx, "browse-pool-isos");
    let list = cx.debug_bounds("browse-volumes").expect("the list");
    let last = cx.debug_bounds("browse-vol-39").expect("listed");
    assert!(last.top() > list.bottom(), "40 ISOs run past the list");

    // The thumb sits at the top of the track along the right edge.
    let x = list.right() - px(8.);
    cx.simulate_mouse_move(point(x, list.top() + px(10.)), None, Modifiers::none());
    cx.simulate_mouse_down(
        point(x, list.top() + px(10.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(
        point(x, list.bottom() + px(200.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        point(x, list.bottom() + px(200.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    let last = cx.debug_bounds("browse-vol-39").expect("listed");
    assert!(
        last.bottom() <= list.bottom() && last.top() >= list.top(),
        "dragged to the end: {last:?} in {list:?}"
    );
    let b = view
        .read_with(cx, |w, _| w.volume_browser())
        .expect("browser");
    assert_eq!(
        b.read_with(cx, |b, _| b.selected_path()),
        None,
        "dragging the scrollbar picks no ISO"
    );
}

/// A list that fits has no scrollbar: the right end of a row, where the
/// scrollbar's track would be, still picks the row.
#[gpui::test]
fn a_short_iso_list_has_no_scrollbar(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| w.open_new_vm(cx));
    click(cx, "iso-browse");
    view.update(cx, |w, cx| w.apply(0, HostEvent::Storage(many_isos(3)), cx));
    click(cx, "browse-pool-isos");
    let row = cx.debug_bounds("browse-vol-0").expect("listed");
    cx.simulate_click(
        gpui::point(row.right() - gpui::px(4.), row.center().y),
        Modifiers::none(),
    );
    cx.run_until_parked();
    let b = view
        .read_with(cx, |w, _| w.volume_browser())
        .expect("browser");
    assert_eq!(
        b.read_with(cx, |b, _| b.selected_path()),
        Some("/srv/isos/disc-00.iso".to_owned())
    );
}

#[test]
fn volume_browser_scrollbar() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.browse_for_test(0, cx);
        w.apply(0, HostEvent::Storage(isos_in("default", 40)), cx);
        w
    });
    vo_snap::assert_snapshot!("volume_browser_scrollbar", image);
}

/// Will's screenshot: the hard disk's image is changed with a picker.
#[gpui::test]
fn settings_browses_the_hosts_disk_images_for_a_hard_disk(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.open_settings(cx);
    });
    click(cx, "hardware-disk-0");
    sent.0.borrow_mut().clear();
    click(cx, "disk-browse");
    assert!(sent.0.borrow().contains(&HostCommand::FetchStorage));
    view.update(cx, |w, cx| w.apply(0, HostEvent::Storage(storage()), cx));
    let b = view.read_with(cx, |w, _| w.volume_browser()).expect("open");
    let listed: Vec<String> =
        b.read_with(cx, |b, _| b.listed().into_iter().map(|v| v.name).collect());
    assert_eq!(listed, ["win11.qcow2"], "disk images, not ISOs");
    click(cx, "browse-vol-0");
    click(cx, "browse-choose");
    let d = view
        .read_with(cx, |w, _| w.settings_dialog())
        .expect("settings stays");
    let xml = d.read_with(cx, |d, _| d.pending_xml()).expect("a change");
    assert!(
        xml.contains("<source file=\"/var/lib/libvirt/images/win11.qcow2\""),
        "{xml}"
    );
}

/// The format libvirt reads in each image is what the Hard disk page
/// checks a change against, so Settings asks the host for its storage.
#[gpui::test]
fn settings_reads_the_disks_formats_from_the_host(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
    });
    sent.0.borrow_mut().clear();
    view.update(cx, |w, cx| w.open_settings(cx));
    assert!(
        sent.0.borrow().is_empty(),
        "nothing asked until a disk shows"
    );
    click(cx, "hardware-disk-0");
    assert!(sent.0.borrow().contains(&HostCommand::FetchStorage));
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Storage(fixtures::demo_storage()), cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("disk-format-read").is_some());
    // Once is enough.
    sent.0.borrow_mut().clear();
    click(cx, "hardware-disk-1");
    click(cx, "hardware-disk-0");
    assert!(sent.0.borrow().is_empty());
}

/// On a host reached over SSH the picker lists the host's own paths and
/// offers nothing from this computer.
#[gpui::test]
fn a_remote_hosts_disk_is_picked_from_the_hosts_paths(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    let remote = Recorder::default();
    let link = remote.clone();
    view.update(cx, |w, _| w.set_link(2, Rc::new(link)));
    let xml = fixtures::ARCH_GPU_XML.replace("<name>arch-gpu</name>", "<name>truenas</name>");
    view.update(cx, |w, cx| {
        w.open_vm("truenas", &xml, cx);
        w.open_settings(cx);
    });
    click(cx, "hardware-disk-0");
    click(cx, "disk-browse");
    assert!(remote.0.borrow().contains(&HostCommand::FetchStorage));
    view.update(cx, |w, cx| w.apply(2, HostEvent::Storage(storage()), cx));
    assert!(cx.debug_bounds("browse-local").is_none());
    click(cx, "browse-vol-0");
    click(cx, "browse-choose");
    let d = view.read_with(cx, |w, _| w.settings_dialog()).unwrap();
    let xml = d.read_with(cx, |d, _| d.pending_xml()).expect("a change");
    assert!(xml.contains("/var/lib/libvirt/images/win11.qcow2"), "{xml}");
}

#[gpui::test]
fn esc_closes_the_browser_and_leaves_settings_open(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    cx.update(|window, cx| window.focus(&view.read(cx).focus_handle(), cx));
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.open_settings(cx);
    });
    click(cx, "hardware-disk-1");
    click(cx, "cd-browse");
    assert!(view.read_with(cx, |w, _| w.volume_browser()).is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.volume_browser()).is_none());
    let d = view
        .read_with(cx, |w, _| w.settings_dialog())
        .expect("settings stays");
    assert_eq!(d.read_with(cx, |d, _| d.pending_xml()), None);
}
