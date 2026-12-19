use vo_core::library::{HostKind, HostNode, HostStatus};
use vo_libvirt::FakeHypervisor;
use vo_model::PowerState;

const ARCH_BIOS: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");
const WIN11_UEFI: &str = include_str!("../../vo-model/tests/fixtures/win11-uefi.xml");

#[test]
fn host_node_lists_vms_with_state_and_gpu_badge() {
    let h = FakeHypervisor::new("qemu:///system")
        .with_domain(WIN11_UEFI, PowerState::Running)
        .with_domain(ARCH_BIOS, PowerState::ShutOff);
    let node = HostNode::from_hypervisor("This computer", HostKind::System, &h).unwrap();
    assert_eq!(node.status, HostStatus::Connected);
    let rows: Vec<_> = node
        .vms
        .iter()
        .map(|v| (v.name.as_str(), v.state, v.gpu))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("arch-gpu", PowerState::ShutOff, true),
            ("win11-dev", PowerState::Running, false)
        ]
    );
}

#[test]
fn host_kind_labels_match_the_mockup() {
    assert_eq!(HostKind::System.tag(), "system");
    assert_eq!(HostKind::Session.tag(), "session");
    assert_eq!(HostKind::Ssh.tag(), "ssh");
    assert_eq!(HostKind::from_uri("qemu:///system"), HostKind::System);
    assert_eq!(HostKind::from_uri("qemu:///session"), HostKind::Session);
    assert_eq!(
        HostKind::from_uri("qemu+ssh://will@homelab/system"),
        HostKind::Ssh
    );
}
