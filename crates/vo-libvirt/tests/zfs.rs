//! ZFS volumes: which dataset a zvol is, and the snapshots a failed
//! `zfs destroy` names.

use vo_libvirt::{zfs_children_in_error, zvol_dataset};

#[test]
fn a_zvol_path_names_its_dataset() {
    assert_eq!(
        zvol_dataset("/dev/zvol/tank0/tank0/win10-malware-research"),
        Some("tank0/tank0/win10-malware-research")
    );
    assert_eq!(zvol_dataset("/var/lib/libvirt/images/a.qcow2"), None);
    assert_eq!(zvol_dataset("/dev/zvol/"), None);
}

/// The error Will got deleting a VM whose zvol had a snapshot.
const VOLUME_HAS_CHILDREN: &str = "internal error: Child process (zfs destroy \
tank0/tank0/win10-malware-research) unexpected exit status 1: cannot destroy \
'tank0/tank0/win10-malware-research': volume has children\n\
use '-r' to destroy the following datasets:\n\
tank0/tank0/win10-malware-research@2025-12-30\n";

#[test]
fn a_zfs_destroy_refused_for_snapshots_names_them() {
    assert_eq!(zfs_children_in_error(VOLUME_HAS_CHILDREN), ["2025-12-30"]);
    assert!(zfs_children_in_error("no storage volume at /dev/zvol/tank0/a@b").is_empty());
}
