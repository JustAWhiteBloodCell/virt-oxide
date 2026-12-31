//! "Could not save the settings of default-fedora: libvirt: unsupported
//! configuration: Migratable attribute for host-passthrough CPU is not
//! supported by this QEMU binary": on an aarch64 KVM host, saving a VM
//! whose CPU says `migratable='on'` takes the attribute out.

use gpui::{Entity, TestAppContext, VisualTestContext};
use vo_core::firmware::FirmwareCaps;
use vo_model::Domain;
use vo_ui::fixtures;
use vo_ui::settings::SettingsDialog;

const AARCH64_KVM: &str = "<domainCapabilities><domain>kvm</domain>\
     <machine>virt-11.1</machine><arch>aarch64</arch>\
     <cpu><mode name='host-passthrough' supported='yes'>\
     <enum name='hostPassthroughMigratable'><value>off</value></enum>\
     </mode></cpu></domainCapabilities>";

fn vm() -> Domain {
    let xml = fixtures::AARCH64_UEFI_XML
        .replace("<domain type='qemu'>", "<domain type='kvm'>")
        .replace(
            "<cpu mode='maximum' check='none'/>",
            "<cpu mode='host-passthrough' check='none' migratable='on'/>",
        );
    assert!(xml.contains("migratable='on'"), "the fixture has the CPU");
    Domain::parse(&xml).unwrap()
}

fn dialog(
    caps: FirmwareCaps,
    cx: &mut TestAppContext,
) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| SettingsDialog::new(vm(), caps, cx));
    cx.run_until_parked();
    (view, cx)
}

fn saved(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> Option<String> {
    view.update(cx, |d, cx| d.set_memory_kib(2 * 1024 * 1024, cx));
    view.read_with(cx, |d, _| d.pending_xml())
}

#[gpui::test]
fn an_aarch64_kvm_host_saves_without_migratable(cx: &mut TestAppContext) {
    let caps = FirmwareCaps::from_domcaps_xml(AARCH64_KVM).unwrap();
    let (view, cx) = dialog(caps, cx);
    assert_eq!(
        view.read_with(cx, |d, _| d.pending_xml()),
        None,
        "nothing changed, nothing saved"
    );
    let xml = saved(&view, cx).expect("a change");
    assert!(!xml.contains("migratable"), "{xml}");
    assert!(xml.contains("host-passthrough"), "{xml}");
}

#[gpui::test]
fn an_x86_host_keeps_migratable(cx: &mut TestAppContext) {
    let (view, cx) = dialog(fixtures::modern_caps(), cx);
    let xml = saved(&view, cx).expect("a change");
    assert!(xml.contains("migratable=\"on\""), "{xml}");
}
