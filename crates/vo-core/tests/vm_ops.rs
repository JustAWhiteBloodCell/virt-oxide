//! Deleting and renaming a VM: which disks to offer for deletion, and
//! which new names to accept.

use vo_core::vm_ops::{
    DiskChoice, clone_copies, clone_disk_name, clone_name, clone_xml, delete_choices,
    rename_problem,
};
use vo_model::Domain;

const ARCH_BIOS: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");
const WIN11_UEFI: &str = include_str!("../../vo-model/tests/fixtures/win11-uefi.xml");

#[test]
fn hard_disks_are_offered_ticked_and_cd_images_unticked() {
    let choices = delete_choices(ARCH_BIOS);
    assert_eq!(choices.len(), 2);
    for c in &choices {
        if c.cdrom {
            assert!(!c.checked, "{} is an ISO others may use", c.path);
        } else {
            assert!(c.checked, "{} belongs to the VM", c.path);
        }
    }
    assert!(choices.iter().any(|c| !c.cdrom), "{choices:?}");
}

#[test]
fn drives_with_nothing_in_them_are_not_offered() {
    // win11-dev's disk has no image yet.
    assert!(delete_choices(WIN11_UEFI).is_empty());
}

#[test]
fn a_choice_reads_as_its_file_and_kind() {
    let c = DiskChoice {
        path: "/var/lib/libvirt/images/win11.qcow2".into(),
        target: "sda".into(),
        cdrom: false,
        checked: true,
    };
    assert_eq!(c.label(), "win11.qcow2");
    assert_eq!(c.detail(), "Hard disk sda · /var/lib/libvirt/images");
}

#[test]
fn new_names_must_be_new_non_empty_and_path_free() {
    let taken = ["win11-dev", "arch-gpu"];
    assert_eq!(
        rename_problem("arch-gpu", "arch-gpu", &taken),
        Some("That's its name already".into())
    );
    assert_eq!(
        rename_problem("arch-gpu", "  ", &taken),
        Some("Type a name".into())
    );
    assert_eq!(
        rename_problem("arch-gpu", "win11-dev", &taken),
        Some("There's already a VM called win11-dev".into())
    );
    assert_eq!(
        rename_problem("arch-gpu", "a/b", &taken),
        Some("A name can't contain /".into())
    );
    assert_eq!(rename_problem("arch-gpu", "arch-workstation", &taken), None);
}

#[test]
fn a_clone_is_named_after_its_source_without_clashing() {
    assert_eq!(clone_name("arch-gpu", &["arch-gpu"]), "arch-gpu-clone");
    assert_eq!(
        clone_name("arch-gpu", &["arch-gpu", "arch-gpu-clone"]),
        "arch-gpu-clone-2"
    );
}

#[test]
fn cloned_disk_files_take_the_new_name() {
    assert_eq!(
        clone_disk_name("/var/lib/libvirt/images/arch-gpu.qcow2", "arch-gpu", "web"),
        "web.qcow2"
    );
    assert_eq!(
        clone_disk_name("/srv/data-disk.img", "arch-gpu", "web"),
        "web-data-disk.img"
    );
}

#[test]
fn only_hard_disk_images_are_copied() {
    assert_eq!(
        clone_copies(ARCH_BIOS, "arch-gpu-clone"),
        [(
            "/var/lib/libvirt/images/arch-gpu.qcow2".to_owned(),
            "arch-gpu-clone.qcow2".to_owned()
        )]
    );
    // A disk without an image has nothing to copy.
    assert!(clone_copies(WIN11_UEFI, "w").is_empty());
}

#[test]
fn the_clone_gets_a_new_identity_and_its_own_disks() {
    let with_mac = ARCH_BIOS.replace(
        "</devices>",
        "<interface type='network'><mac address='52:54:00:aa:bb:cc'/>\
         <source network='default'/></interface></devices>",
    );
    let with_nvram = with_mac.replace(
        "</os>",
        "<nvram>/var/lib/libvirt/qemu/nvram/arch-gpu_VARS.fd</nvram></os>",
    );
    let xml = clone_xml(
        &with_nvram,
        "web",
        &[(
            "/var/lib/libvirt/images/arch-gpu.qcow2".into(),
            "/var/lib/libvirt/images/web.qcow2".into(),
        )],
    )
    .unwrap();
    let d = Domain::parse(&xml).unwrap();
    assert_eq!(d.name(), "web");
    assert_eq!(d.uuid(), None, "libvirt makes a new one");
    assert!(!xml.contains("52:54:00:aa:bb:cc"), "a new MAC too");
    assert!(!xml.contains("arch-gpu_VARS.fd"), "its own UEFI variables");
    let sources: Vec<String> = d.disks().into_iter().filter_map(|d| d.source).collect();
    assert_eq!(
        sources,
        [
            "/var/lib/libvirt/images/web.qcow2",
            "/var/lib/libvirt/images/archlinux-2026.12.01-x86_64.iso"
        ]
    );
}

/// A clone of a VM on a block device must not share the original's disk.
#[test]
fn a_clone_gets_its_own_copy_of_a_block_device() {
    let xml = "<domain type='kvm'><name>a</name><devices><disk type='block' device='disk'>\
        <source dev='/dev/vg0/a'/><target dev='vda' bus='virtio'/></disk></devices></domain>";
    assert_eq!(
        clone_copies(xml, "b"),
        [("/dev/vg0/a".to_owned(), "b".to_owned())]
    );
    let out = clone_xml(xml, "b", &[("/dev/vg0/a".into(), "/dev/vg0/b".into())]).unwrap();
    assert!(out.contains("dev=\"/dev/vg0/b\""), "{out}");
    assert!(!out.contains("/dev/vg0/a"), "{out}");
}
