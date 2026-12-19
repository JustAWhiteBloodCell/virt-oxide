use gpui::{Modifiers, TestAppContext, px, size};
use vo_model::Firmware;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::{firmware_page::FirmwarePage, fixtures, theme::UI_FONT};

fn page(cx: &mut gpui::Context<FirmwarePage>) -> FirmwarePage {
    FirmwarePage::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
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
