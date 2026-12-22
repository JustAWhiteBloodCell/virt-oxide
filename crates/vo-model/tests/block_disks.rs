//! Disks on block devices (ZFS volumes, LVM, partitions). QEMU's file
//! driver refuses a device ("requires … to be a regular file"), and a
//! device holds a raw disk whatever its name says.

use vo_model::{DiskBus, DiskKind, Domain, NewDisk};

const ZVOL: &str = "/dev/zvol/tank0/vms/minix.qcow2";

fn domain(ty: &str) -> Domain {
    Domain::parse(&format!(
        "<domain type='{ty}'><name>v</name><os><type>hvm</type></os><devices/></domain>"
    ))
    .unwrap()
}

#[test]
fn a_disk_on_a_block_device_is_attached_as_one() {
    for path in [ZVOL, "/dev/vg0/minix", "/dev/disk/by-id/nvme-1"] {
        let mut d = domain("kvm");
        d.add_disk(&NewDisk::file(path, DiskBus::Virtio));
        let xml = d.to_xml();
        assert!(xml.contains("<disk type=\"block\""), "{xml}");
        assert!(xml.contains(&format!("<source dev=\"{path}\"")), "{xml}");
        assert!(xml.contains("type=\"raw\""), "{xml}");
        assert_eq!(d.disks()[0].source.as_deref(), Some(path));
    }
    // A file stays one, in the format its name says.
    let mut d = domain("kvm");
    d.add_disk(&NewDisk::file("/vms/a.qcow2", DiskBus::Virtio));
    let xml = d.to_xml();
    assert!(xml.contains("<disk type=\"file\""), "{xml}");
    assert!(xml.contains("<source file=\"/vms/a.qcow2\""), "{xml}");
    assert!(xml.contains("type=\"qcow2\""), "{xml}");
}

#[test]
fn a_disk_moved_between_a_file_and_a_block_device_changes_kind() {
    let mut d = domain("kvm");
    let target = d.add_disk(&NewDisk::file("/vms/a.qcow2", DiskBus::Virtio));
    d.set_media(&target, Some(ZVOL)).unwrap();
    let xml = d.to_xml();
    assert!(xml.contains("<disk type=\"block\""), "{xml}");
    assert!(xml.contains(&format!("<source dev=\"{ZVOL}\"")), "{xml}");
    assert!(!xml.contains("type=\"qcow2\""), "{xml}");
    d.set_media(&target, Some("/vms/a.qcow2")).unwrap();
    let xml = d.to_xml();
    assert!(xml.contains("<disk type=\"file\""), "{xml}");
    assert!(xml.contains("<source file=\"/vms/a.qcow2\""), "{xml}");
    assert!(xml.contains("type=\"qcow2\""), "{xml}");
}

/// libvirt's bhyve driver takes only file and volume disks; bhyve opens a
/// device given as a file.
#[test]
fn bhyve_keeps_a_zvol_as_a_file() {
    let mut d = domain("bhyve");
    d.add_disk(&NewDisk::file(ZVOL, DiskBus::Virtio));
    let xml = d.to_xml();
    assert!(xml.contains("<disk type=\"file\""), "{xml}");
    assert!(xml.contains(&format!("<source file=\"{ZVOL}\"")), "{xml}");
    assert!(xml.contains("type=\"raw\""), "{xml}");
}

/// Will's screenshot: the Hard disk page needs the format (qcow2, raw) and
/// the kind of source (file, block device) changeable. Changing them edits
/// only how the VM opens the image; the image itself is never touched.
#[test]
fn a_disks_format_changes_without_moving_its_image() {
    let mut d = domain("kvm");
    let target = d.add_disk(&NewDisk::file("/vms/minix.qcow2", DiskBus::Virtio));
    assert_eq!(d.disk_format(&target).as_deref(), Some("qcow2"));
    d.set_disk_format(&target, "raw").unwrap();
    assert_eq!(d.disk_format(&target).as_deref(), Some("raw"));
    let xml = d.to_xml();
    assert!(xml.contains("<source file=\"/vms/minix.qcow2\""), "{xml}");
    assert!(
        !xml.contains("qcow2\"/>") && !xml.contains("type=\"qcow2\""),
        "{xml}"
    );
    assert!(d.set_disk_format("vdz", "raw").is_err());
}

#[test]
fn a_disk_switched_between_file_and_block_keeps_its_path() {
    let mut d = domain("kvm");
    let target = d.add_disk(&NewDisk::file("/vms/a.img", DiskBus::Virtio));
    assert_eq!(d.disk_kind(&target), Some(DiskKind::File));
    d.set_disk_kind(&target, DiskKind::Block).unwrap();
    assert_eq!(d.disk_kind(&target), Some(DiskKind::Block));
    let xml = d.to_xml();
    assert!(xml.contains("<disk type=\"block\""), "{xml}");
    assert!(xml.contains("<source dev=\"/vms/a.img\""), "{xml}");
    assert_eq!(d.disks()[0].source.as_deref(), Some("/vms/a.img"));
    d.set_disk_kind(&target, DiskKind::File).unwrap();
    let xml = d.to_xml();
    assert!(xml.contains("<disk type=\"file\""), "{xml}");
    assert!(xml.contains("<source file=\"/vms/a.img\""), "{xml}");
    // The format is left as it was.
    assert_eq!(d.disk_format(&target).as_deref(), Some("raw"));
}

#[test]
fn a_disk_from_a_pool_volume_is_neither_file_nor_block() {
    let d = Domain::parse(
        "<domain type='kvm'><name>v</name><devices><disk type='volume' device='disk'>\
         <driver name='qemu' type='qcow2'/><source pool='default' volume='a.qcow2'/>\
         <target dev='vda' bus='virtio'/></disk></devices></domain>",
    )
    .unwrap();
    assert_eq!(d.disk_kind("vda"), Some(DiskKind::Other("volume".into())));
    assert_eq!(d.disk_format("vda").as_deref(), Some("qcow2"));
    assert!(!d.is_bhyve());
}
