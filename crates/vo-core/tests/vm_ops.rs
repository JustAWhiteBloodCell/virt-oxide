//! Deleting and renaming a VM: which disks to offer for deletion, and
//! which new names to accept.

use vo_core::vm_ops::{DiskChoice, delete_choices, rename_problem};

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
