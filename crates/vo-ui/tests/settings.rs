//! VM Settings dialog: VMware's hardware list on the left, one page per item.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Modifiers, TestAppContext, px, size};
use vo_model::{Domain, Firmware};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsEvent, SettingsPage};
use vo_ui::{fixtures, theme::UI_FONT};

const GIB: u64 = 1024 * 1024;

fn page(cx: &mut gpui::Context<SettingsDialog>) -> SettingsDialog {
    let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
    d.show(SettingsPage::Firmware, cx);
    d
}

/// Mockup artboard "Settings: firmware (BIOS to UEFI)".
#[test]
fn firmware_page_bios_to_uefi_preview() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut p = page(cx);
        p.select(Firmware::Uefi { secure_boot: false }, cx);
        p
    });
    assert_snapshot!("firmware_page_bios_to_uefi", image);
}

#[test]
fn firmware_page_unchanged_has_no_preview() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| page(cx));
    assert_snapshot!("firmware_page_unchanged", image);
}

#[gpui::test]
fn choosing_uefi_then_secure_boot_updates_the_plan(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| page(cx));
    cx.run_until_parked();
    view.read_with(cx, |p, _| assert!(p.plan().is_empty()));
    view.read_with(cx, |p, _| assert_eq!(p.pending_xml(), None));

    let uefi = cx
        .debug_bounds("firmware-option-uefi")
        .expect("UEFI option drawn");
    cx.simulate_click(uefi.center(), Modifiers::none());
    view.read_with(cx, |p, _| {
        assert_eq!(p.selected(), Firmware::Uefi { secure_boot: false });
        assert_eq!(p.plan().changes.len(), 5);
    });

    let sb = cx
        .debug_bounds("firmware-secure-boot")
        .expect("Secure Boot checkbox drawn");
    cx.simulate_click(sb.center(), Modifiers::none());
    view.read_with(cx, |p, _| {
        assert_eq!(p.selected(), Firmware::Uefi { secure_boot: true })
    });

    let bios = cx
        .debug_bounds("firmware-option-bios")
        .expect("BIOS option drawn");
    cx.simulate_click(bios.center(), Modifiers::none());
    view.read_with(cx, |p, _| {
        assert!(p.plan().is_empty(), "back to where we started")
    });
}

/// bhyve has no plain BIOS: the option says so and choosing it explains why.
#[test]
fn firmware_page_bhyve_explains_no_bios() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(fixtures::bhyve_vm(), fixtures::bhyve_caps(), cx);
        d.show(SettingsPage::Firmware, cx);
        d.select(Firmware::Bios, cx);
        assert_eq!(d.pending_xml(), None, "nothing to save");
        d
    });
    assert_snapshot!("firmware_page_bhyve_no_bios", image);
}

/// QEMU's aarch64 virt machine has no BIOS: the option says so and choosing
/// it changes nothing.
#[test]
fn firmware_page_aarch64_explains_no_bios() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(fixtures::aarch64_vm(), fixtures::aarch64_caps(), cx);
        d.show(SettingsPage::Firmware, cx);
        d.select(Firmware::Bios, cx);
        assert_eq!(d.pending_xml(), None, "nothing to save");
        d
    });
    assert_snapshot!("firmware_page_aarch64_no_bios", image);
}

/// Mockup-style Memory page, with the change from 16 to 8 GiB pending.
#[test]
fn settings_memory_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.set_memory_kib(8 * GIB, cx);
        d
    });
    assert_snapshot!("settings_memory_page", image);
}

#[test]
fn settings_processors_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Processors, cx);
        d
    });
    assert_snapshot!("settings_processors_page", image);
}

/// The Name page of a powered-off VM: its name in a field to edit.
#[test]
fn settings_name_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_rename(true, vec!["arch-gpu".into(), "debian-13-build".into()]);
        d.show(SettingsPage::Name, cx);
        d
    });
    assert_snapshot!("settings_name_page", image);
}

/// A running VM's name is greyed out: libvirt renames only a powered-off VM.
#[test]
fn settings_name_page_running() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_rename(false, vec!["arch-gpu".into()]);
        d.show(SettingsPage::Name, cx);
        d
    });
    assert_snapshot!("settings_name_page_running", image);
}

#[gpui::test]
fn dialog_opens_on_memory_like_vmware(cx: &mut TestAppContext) {
    let (view, _cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
    });
    view.read_with(_cx, |d, _| assert_eq!(d.page(), SettingsPage::Memory));
}

#[gpui::test]
fn hardware_list_switches_pages(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
    });
    cx.run_until_parked();
    for (id, page) in [
        ("hardware-processors", SettingsPage::Processors),
        ("hardware-firmware", SettingsPage::Firmware),
        ("hardware-memory", SettingsPage::Memory),
    ] {
        let row = cx.debug_bounds(id).expect("hardware row drawn");
        cx.simulate_click(row.center(), Modifiers::none());
        view.read_with(cx, |d, _| assert_eq!(d.page(), page, "{id}"));
    }
}

#[gpui::test]
fn memory_and_cpu_steppers_and_presets(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
    });
    cx.run_until_parked();
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let b = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} drawn"));
        cx.simulate_click(b.center(), Modifiers::none());
    };
    click(cx, "memory-preset-4");
    view.read_with(cx, |d, _| assert_eq!(d.memory_kib(), 4 * GIB));
    click(cx, "memory-plus");
    view.read_with(cx, |d, _| assert_eq!(d.memory_kib(), 4 * GIB + 512 * 1024));
    click(cx, "memory-minus");
    click(cx, "memory-minus");
    view.read_with(cx, |d, _| assert_eq!(d.memory_kib(), 3 * GIB + 512 * 1024));

    view.update(cx, |d, cx| d.show(SettingsPage::Processors, cx));
    cx.run_until_parked();
    click(cx, "cpu-preset-2");
    click(cx, "cpu-plus");
    view.read_with(cx, |d, _| assert_eq!(d.vcpus(), 3));
    for _ in 0..5 {
        click(cx, "cpu-minus");
    }
    view.read_with(cx, |d, _| assert_eq!(d.vcpus(), 1, "never below one"));
}

#[gpui::test]
fn ok_emits_the_new_definition_and_cancel_emits_nothing(cx: &mut TestAppContext) {
    let events: Rc<RefCell<Vec<SettingsEvent>>> = Rc::default();
    let seen = events.clone();
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
    });
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    cx.run_until_parked();
    view.update(cx, |d, cx| {
        d.set_memory_kib(8 * GIB, cx);
        d.set_vcpus(4, cx);
        d.show(SettingsPage::Firmware, cx);
        d.select(Firmware::Uefi { secure_boot: true }, cx);
    });
    cx.run_until_parked();
    let ok = cx.debug_bounds("settings-ok").expect("OK drawn");
    cx.simulate_click(ok.center(), Modifiers::none());
    let evs = events.borrow().clone();
    let [
        SettingsEvent::Save {
            xml,
            snapshot_first,
            ..
        },
    ] = evs.as_slice()
    else {
        panic!("expected one Save, got {evs:?}")
    };
    let saved = Domain::parse(xml).unwrap();
    assert_eq!(saved.memory_kib(), 8 * GIB);
    assert_eq!(saved.vcpus(), 4);
    assert_eq!(saved.firmware(), Firmware::Uefi { secure_boot: true });
    assert!(saved.is_q35());
    assert_eq!(snapshot_first.as_deref(), Some("before-uefi-switch"));

    events.borrow_mut().clear();
    let cancel = cx.debug_bounds("settings-cancel").expect("Cancel drawn");
    cx.simulate_click(cancel.center(), Modifiers::none());
    assert_eq!(events.borrow().as_slice(), [SettingsEvent::Close]);
}

#[gpui::test]
fn ok_with_no_changes_just_closes(cx: &mut TestAppContext) {
    let events: Rc<RefCell<Vec<SettingsEvent>>> = Rc::default();
    let seen = events.clone();
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
    });
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    cx.run_until_parked();
    let ok = cx.debug_bounds("settings-ok").expect("OK drawn");
    cx.simulate_click(ok.center(), Modifiers::none());
    assert_eq!(events.borrow().as_slice(), [SettingsEvent::Close]);
}
