//! VM Settings: hard disks, CD/DVD drives and network adapters.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_model::{DiskBus, Domain, NetSource};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsPage};
use vo_ui::{fixtures, theme::UI_FONT};

fn dialog(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
    });
    cx.run_until_parked();
    (view, cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn saved(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> Domain {
    let xml = view
        .read_with(cx, |d, _| d.pending_xml())
        .expect("there are changes to save");
    Domain::parse(&xml).unwrap()
}

#[gpui::test]
fn disks_and_adapters_are_in_the_hardware_list(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    // arch-gpu: a virtio disk, an IDE CD drive, one NAT adapter.
    click(cx, "hardware-disk-1");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Disk(1));
    assert!(
        cx.debug_bounds("cd-iso").is_some(),
        "CD page has the ISO field"
    );
    click(cx, "hardware-network-0");
    assert_eq!(
        view.read_with(cx, |d, _| d.page()),
        SettingsPage::Network(0)
    );
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[gpui::test]
fn ejecting_and_inserting_an_iso(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-disk-1");
    click(cx, "cd-eject");
    assert_eq!(saved(&view, cx).disks()[1].source, None);
    click(cx, "cd-iso");
    cx.simulate_input("/isos/fedora-41.iso");
    cx.run_until_parked();
    assert_eq!(
        saved(&view, cx).disks()[1].source.as_deref(),
        Some("/isos/fedora-41.iso")
    );
}

#[gpui::test]
fn moving_a_disk_to_sata(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-disk-0");
    click(cx, "disk-bus-sata");
    let d = saved(&view, cx);
    assert_eq!(d.disks()[0].bus, DiskBus::Sata);
    assert_eq!(d.disks()[0].target, "sda");
}

#[gpui::test]
fn adding_and_removing_hardware(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "add-network");
    assert_eq!(
        view.read_with(cx, |d, _| d.page()),
        SettingsPage::Network(1)
    );
    click(cx, "add-cdrom");
    let d = saved(&view, cx);
    assert_eq!(d.interfaces().len(), 2);
    assert_eq!(d.disks().len(), 3);
    assert_eq!(d.disks()[2].target, "hda", "i440fx: next free IDE slot");

    click(cx, "device-remove");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Memory);
    assert_eq!(saved(&view, cx).disks().len(), 2);
    click(cx, "hardware-network-0");
    click(cx, "device-remove");
    assert_eq!(view.read_with(cx, |d, _| d.interfaces().len()), 1);
    // What's left equals the original adapter: nothing to save.
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[gpui::test]
fn bridging_an_adapter_and_naming_the_bridge(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-network-0");
    click(cx, "net-bridge");
    assert_eq!(
        saved(&view, cx).interfaces()[0].source,
        NetSource::Bridge("br0".into())
    );
    click(cx, "nic-name");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("virbr-lan");
    cx.run_until_parked();
    assert_eq!(
        saved(&view, cx).interfaces()[0].source,
        NetSource::Bridge("virbr-lan".into())
    );
    click(cx, "nic-model-e1000e");
    click(cx, "nic-connected");
    let nic = saved(&view, cx).interfaces()[0].clone();
    assert_eq!(nic.model.as_deref(), Some("e1000e"));
    assert!(!nic.link_up);
    click(cx, "net-nat");
    assert_eq!(
        saved(&view, cx).interfaces()[0].source,
        NetSource::Network("default".into())
    );
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

#[test]
fn settings_network_page() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Network(0), cx);
        d
    });
    assert_snapshot!("settings_network_page", image);
}

#[test]
fn settings_cd_page() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Disk(1), cx);
        d
    });
    assert_snapshot!("settings_cd_page", image);
}
