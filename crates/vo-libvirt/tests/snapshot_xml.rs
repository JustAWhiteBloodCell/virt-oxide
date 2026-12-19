//! Snapshot XML both ways, without a host.

use vo_libvirt::{SnapshotInfo, external_snapshot_xml};
use vo_model::PowerState;

const UEFI_VM: &str = "<domain type='kvm'><name>win11</name><memory>4194304</memory>\
<os firmware='efi'><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
<disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
<source file='/var/lib/libvirt/images/win11.qcow2'/><target dev='sda' bus='sata'/></disk>\
<disk type='file' device='cdrom'><source file='/isos/win11.iso'/><target dev='sdb' bus='sata'/>\
<readonly/></disk></devices></domain>";

#[test]
fn external_snapshots_overlay_disks_and_skip_cdroms() {
    let xml = external_snapshot_xml(UEFI_VM, "Before update", "patch Tuesday", true).unwrap();
    assert_eq!(
        xml,
        "<domainsnapshot><name>Before update</name><description>patch Tuesday</description>\
<memory snapshot='external' file='/var/lib/libvirt/images/win11.Before-update.mem'/>\
<disks><disk name='sda' snapshot='external'>\
<source file='/var/lib/libvirt/images/win11.Before-update.qcow2'/></disk>\
<disk name='sdb' snapshot='no'/></disks>\
</domainsnapshot>"
    );
}

#[test]
fn overlay_names_are_safe_file_names() {
    let xml = external_snapshot_xml(UEFI_VM, "a/b: ü?", "", false).unwrap();
    assert!(
        xml.contains("file='/var/lib/libvirt/images/win11.a-b----.qcow2'"),
        "{xml}"
    );
}

#[test]
fn a_stopped_vm_has_no_memory_to_save() {
    let xml = external_snapshot_xml(UEFI_VM, "off", "", false).unwrap();
    assert!(xml.contains("<memory snapshot='no'/>"), "{xml}");
}

#[test]
fn snapshot_xml_from_libvirt_reads_back() {
    let xml = "<domainsnapshot><name>s2</name><description>after &amp; before</description>\
<state>running</state><parent><name>s1</name></parent><creationTime>1766102400</creationTime>\
<memory snapshot='external' file='/x.mem'/><disks><disk name='sda' snapshot='external'>\
<source file='/img/win11.s2.qcow2'/></disk><disk name='sdb' snapshot='no'/></disks>\
<domain type='kvm'><name>win11</name><devices>\
<disk type='file' device='disk'><source file='/img/win11.qcow2'/></disk>\
<disk type='file' device='cdrom'><source file='/isos/a.iso'/></disk>\
</devices></domain></domainsnapshot>";
    let s = SnapshotInfo::from_xml(xml).unwrap();
    assert_eq!(
        s,
        SnapshotInfo {
            name: "s2".into(),
            description: "after & before".into(),
            parent: Some("s1".into()),
            created: 1_766_102_400,
            state: PowerState::Running,
            external: true,
            // What going back needs: memory, overlay, and the disk under it.
            files: vec![
                "/x.mem".into(),
                "/img/win11.s2.qcow2".into(),
                "/img/win11.qcow2".into()
            ],
        }
    );
    let internal = SnapshotInfo::from_xml(
        "<domainsnapshot><name>a</name><state>shutoff</state><memory snapshot='no'/>\
<disks><disk name='vda' snapshot='internal'/></disks></domainsnapshot>",
    )
    .unwrap();
    assert!(!internal.external);
    assert_eq!(internal.state, PowerState::ShutOff);
    assert_eq!(internal.parent, None);
}
