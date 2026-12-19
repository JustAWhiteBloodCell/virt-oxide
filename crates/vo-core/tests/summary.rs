use vo_core::summary::{VmSummary, device_rows};
use vo_model::{Domain, PowerState};

const ARCH_BIOS: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");

#[test]
fn device_rows_read_like_vmware_summary() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let rows: Vec<String> = device_rows(&d)
        .into_iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    insta::assert_snapshot!(rows.join("\n"));
}

#[test]
fn summary_subtitle_names_state_and_host() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let s = VmSummary::new(&d, PowerState::ShutOff, "This computer (qemu:///system)");
    assert_eq!(s.title, "arch-gpu");
    assert_eq!(s.subtitle, "powered off · This computer (qemu:///system)");
    assert_eq!(s.primary_action, "Power on this virtual machine");
    let running = VmSummary::new(&d, PowerState::Running, "homelab");
    assert_eq!(running.primary_action, "Open console");
    let paused = VmSummary::new(&d, PowerState::Paused, "homelab");
    assert_eq!(paused.primary_action, "Resume this virtual machine");
}
