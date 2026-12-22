//! VM Settings > Hard disk: the image's format (qcow2, raw), whether it is a
//! file or a block device, and a new image picked with Browse…. Will asked
//! for all three on his screenshot of the page. Only how the VM opens its
//! image changes: nothing here converts or rewrites what's in it, and a
//! combination that can't work is explained and not saved.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::StorageView;
use vo_libvirt::{PoolInfo, VolumeInfo};
use vo_model::{DiskKind, Domain};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsEvent, SettingsPage};
use vo_ui::{fixtures, theme::UI_FONT};

const IMAGE: &str = "/var/lib/libvirt/images/arch-gpu.qcow2";
const ZVOL: &str = "/dev/zvol/tank0/vms/minix";

/// The host's pools as libvirt lists them: arch-gpu's image read as
/// `format`, and a ZFS pool of block devices.
fn storage(format: &str) -> StorageView {
    let mut s = fixtures::demo_storage();
    for v in s.volumes.get_mut("default").unwrap() {
        if v.path == IMAGE {
            v.format = format.into();
        }
    }
    s.pools.push(PoolInfo {
        name: "tank0".into(),
        active: true,
        path: Some("/dev/zvol/tank0/vms".into()),
        kind: "zfs".into(),
        ..Default::default()
    });
    s.volumes.insert(
        "tank0".into(),
        vec![VolumeInfo {
            name: "minix".into(),
            path: ZVOL.into(),
            format: String::new(),
            capacity: 20 << 30,
            allocation: 20 << 30,
        }],
    );
    s
}

type Events = Rc<RefCell<Vec<SettingsEvent>>>;

fn dialog(
    cx: &mut TestAppContext,
    storage: StorageView,
) -> (Entity<SettingsDialog>, &mut VisualTestContext, Events) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_storage(storage);
        d.show(SettingsPage::Disk(0), cx);
        d
    });
    let events: Events = Rc::default();
    let seen = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    cx.run_until_parked();
    (view, cx, events)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn pending(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> Option<Domain> {
    view.read_with(cx, |d, _| d.pending_xml())
        .map(|x| Domain::parse(&x).unwrap())
}

fn saved(events: &Events) -> bool {
    events
        .borrow()
        .iter()
        .any(|e| matches!(e, SettingsEvent::Save { .. }))
}

#[gpui::test]
fn the_format_is_changed_to_what_libvirt_reads_in_the_image(cx: &mut TestAppContext) {
    // The definition says qcow2, but the file is raw (named .qcow2 by
    // mistake): libvirt reads it as raw.
    let (view, cx, events) = dialog(cx, storage("raw"));
    assert!(
        cx.debug_bounds("disk-format-read").is_some(),
        "the page says what libvirt reads in the image"
    );
    click(cx, "disk-format-raw");
    let d = pending(&view, cx).expect("a change");
    assert_eq!(d.disk_format("vda").as_deref(), Some("raw"));
    assert_eq!(d.disks()[0].source.as_deref(), Some(IMAGE), "same image");
    assert!(cx.debug_bounds("disk-problem").is_none());
    click(cx, "settings-ok");
    assert!(saved(&events));
}

#[gpui::test]
fn a_format_that_isnt_whats_in_the_image_is_explained_and_not_saved(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx, storage("qcow2"));
    click(cx, "disk-format-raw");
    let why = view
        .read_with(cx, |d, _| d.disk_problem(0))
        .expect("raw isn't what's in a qcow2 image");
    assert!(why.contains("qcow2"), "{why}");
    assert!(why.contains("Convert"), "says how to really convert: {why}");
    assert!(
        cx.debug_bounds("disk-problem").is_some(),
        "the reason shows"
    );
    click(cx, "settings-ok");
    assert!(!saved(&events), "OK doesn't save it");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Disk(0));
    // Back to qcow2 and OK saves nothing, since nothing changed.
    click(cx, "disk-format-qcow2");
    assert_eq!(view.read_with(cx, |d, _| d.disk_problem(0)), None);
    assert_eq!(pending(&view, cx), None);
}

#[gpui::test]
fn a_format_libvirt_cant_read_is_cautioned_but_allowed(cx: &mut TestAppContext) {
    // The image isn't in any of the host's pools.
    let (view, cx, events) = dialog(cx, StorageView::default());
    click(cx, "disk-format-raw");
    assert!(cx.debug_bounds("disk-format-caution").is_some());
    assert_eq!(view.read_with(cx, |d, _| d.disk_problem(0)), None);
    click(cx, "settings-ok");
    assert!(saved(&events));
}

#[gpui::test]
fn a_file_is_not_opened_as_a_block_device(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx, storage("qcow2"));
    click(cx, "disk-type-block-device");
    let d = pending(&view, cx).expect("a change");
    assert_eq!(d.disk_kind("vda"), Some(DiskKind::Block));
    let why = view
        .read_with(cx, |d, _| d.disk_problem(0))
        .expect("a problem");
    assert!(why.contains("not a block device"), "{why}");
    click(cx, "settings-ok");
    assert!(!saved(&events));
    click(cx, "disk-type-file");
    assert_eq!(pending(&view, cx), None);
}

#[gpui::test]
fn a_block_device_is_raw_and_says_why_qcow2_is_not_offered(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx, storage("qcow2"));
    view.update(cx, |d, cx| d.choose_disk_image(ZVOL.into(), cx));
    cx.run_until_parked();
    let d = pending(&view, cx).expect("a change");
    assert_eq!(d.disks()[0].source.as_deref(), Some(ZVOL));
    assert_eq!(d.disk_kind("vda"), Some(DiskKind::Block));
    assert_eq!(d.disk_format("vda").as_deref(), Some("raw"));
    // qcow2 is still shown, greyed, with the reason beside it.
    assert!(cx.debug_bounds("disk-format-qcow2").is_some());
    assert!(cx.debug_bounds("disk-format-block-note").is_some());
    click(cx, "disk-format-qcow2");
    assert_eq!(
        pending(&view, cx).unwrap().disk_format("vda").as_deref(),
        Some("raw"),
        "a greyed choice does nothing"
    );
    assert_eq!(view.read_with(cx, |d, _| d.disk_problem(0)), None);
    // A zvol given as a file is put right by picking Block device.
    click(cx, "disk-type-file");
    assert!(view.read_with(cx, |d, _| d.disk_problem(0)).is_some());
    click(cx, "disk-type-block-device");
    assert_eq!(view.read_with(cx, |d, _| d.disk_problem(0)), None);
    click(cx, "settings-ok");
    assert!(saved(&events));
}

#[gpui::test]
fn a_picked_image_is_opened_as_the_format_libvirt_reads(cx: &mut TestAppContext) {
    let (view, cx, _) = dialog(cx, storage("qcow2"));
    // Named .raw but holding a qcow2 image, as libvirt reads it.
    let mut s = storage("qcow2");
    for v in s.volumes.get_mut("default").unwrap() {
        if v.name == "old-backup.raw" {
            v.format = "qcow2".into();
        }
    }
    view.update(cx, |d, cx| d.set_storage(s, cx));
    view.update(cx, |d, cx| {
        d.choose_disk_image("/var/lib/libvirt/images/old-backup.raw".into(), cx)
    });
    cx.run_until_parked();
    let d = pending(&view, cx).unwrap();
    assert_eq!(d.disk_format("vda").as_deref(), Some("qcow2"));
    assert_eq!(d.disk_kind("vda"), Some(DiskKind::File));
}

#[gpui::test]
fn the_image_is_typed_or_browsed_for(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx, storage("qcow2"));
    click(cx, "disk-browse");
    assert!(events.borrow().contains(&SettingsEvent::BrowseDisk));
    click(cx, "disk-image");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input("/var/lib/libvirt/images/fedora-41.qcow2");
    cx.run_until_parked();
    assert_eq!(
        pending(&view, cx).unwrap().disks()[0].source.as_deref(),
        Some("/var/lib/libvirt/images/fedora-41.qcow2")
    );
}

#[gpui::test]
fn bhyve_takes_devices_only_as_files(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let xml = "<domain type='bhyve'><name>minix</name><memory unit='GiB'>2</memory>\
               <vcpu>2</vcpu><os><type>hvm</type></os><devices>\
               <disk type='file' device='disk'><driver name='file' type='raw'/>\
               <source file='/dev/zvol/tank0/minix'/><target dev='vda' bus='virtio'/></disk>\
               </devices></domain>";
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut d = SettingsDialog::new(
            Domain::parse(xml).unwrap(),
            vo_core::firmware::FirmwareCaps::unknown(),
            cx,
        );
        d.show(SettingsPage::Disk(0), cx);
        d
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("disk-type-bhyve-note").is_some());
    click(cx, "disk-type-block-device");
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
    assert_eq!(view.read_with(cx, |d, _| d.disk_problem(0)), None);
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

#[test]
fn settings_disk_page() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_storage(storage("qcow2"));
        d.show(SettingsPage::Disk(0), cx);
        d
    });
    assert_snapshot!("settings_disk_page", image);
}

#[test]
fn settings_disk_block_device() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_storage(storage("qcow2"));
        d.show(SettingsPage::Disk(0), cx);
        d.choose_disk_image(ZVOL.into(), cx);
        d
    });
    assert_snapshot!("settings_disk_block_device", image);
}

#[test]
fn settings_disk_wrong_format() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_storage(storage("qcow2"));
        d.show(SettingsPage::Disk(0), cx);
        d.set_disk_format("raw".into(), cx);
        d
    });
    assert_snapshot!("settings_disk_wrong_format", image);
}
