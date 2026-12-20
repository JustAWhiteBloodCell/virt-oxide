//! What the Virtual Storage Manager checks before it touches a disk.

use vo_core::storage::{
    DiskUser, add_snapshot_files, check_compact, check_copy, check_delete, check_expand, check_new,
    converted_name, disk_users, human_bytes, parse_size,
};
use vo_libvirt::{PoolInfo, VolumeInfo};
use vo_model::Domain;

const GIB: u64 = 1 << 30;

fn vm(name: &str, disks: &str) -> Domain {
    Domain::parse(&format!(
        "<domain type='kvm'><name>{name}</name><devices>{disks}</devices></domain>"
    ))
    .unwrap()
}

fn vol(name: &str, format: &str, capacity: u64) -> VolumeInfo {
    VolumeInfo {
        name: name.into(),
        path: format!("/img/{name}"),
        format: format.into(),
        capacity,
        allocation: capacity / 4,
    }
}

fn pool(free: u64) -> PoolInfo {
    PoolInfo {
        name: "default".into(),
        active: true,
        path: Some("/img".into()),
        available: free,
        capacity: 500 * GIB,
        allocation: 500 * GIB - free,
        kind: "dir".into(),
    }
}

fn user(vm: &str, running: bool, backing: bool) -> DiskUser {
    DiskUser {
        vm: vm.into(),
        running,
        backing,
    }
}

#[test]
fn each_file_lists_the_vms_that_use_it() {
    let win = vm(
        "win11",
        "<disk type='file' device='disk'><source file='/img/win11.snap.qcow2'/>\
         <backingStore type='file'><source file='/img/win11.qcow2'/></backingStore>\
         <target dev='sda'/></disk>\
         <disk type='file' device='cdrom'><source file='/isos/a.iso'/><target dev='sdb'/></disk>",
    );
    let arch = vm(
        "arch",
        "<disk type='file' device='cdrom'><source file='/isos/a.iso'/><target dev='sdb'/></disk>",
    );
    let users = disk_users([("win11", true, &win), ("arch", false, &arch)]);
    assert_eq!(users["/img/win11.snap.qcow2"], [user("win11", true, false)]);
    assert_eq!(users["/img/win11.qcow2"], [user("win11", true, true)]);
    assert_eq!(
        users["/isos/a.iso"],
        [user("win11", true, false), user("arch", false, false)]
    );
}

#[test]
fn a_new_disk_needs_a_free_name_and_a_size() {
    let existing = [vol("win11.qcow2", "qcow2", 64 * GIB)];
    let p = pool(100 * GIB);
    assert_eq!(
        check_new("data.qcow2", 20 * GIB, "qcow2", &existing, &p),
        Ok(())
    );
    assert_eq!(
        check_new(" ", 20 * GIB, "qcow2", &existing, &p),
        Err("Give the disk a name.".into())
    );
    assert_eq!(
        check_new("a/b", 20 * GIB, "qcow2", &existing, &p),
        Err("A disk name can't contain “/”.".into())
    );
    assert_eq!(
        check_new("win11.qcow2", 20 * GIB, "qcow2", &existing, &p),
        Err("There is already a disk named win11.qcow2 in default.".into())
    );
    assert_eq!(
        check_new("x.qcow2", 0, "qcow2", &existing, &p),
        Err("Give the disk a size.".into())
    );
    // qcow2 grows as it fills; raw takes its whole size at once.
    assert_eq!(
        check_new("big.qcow2", 400 * GIB, "qcow2", &existing, &p),
        Ok(())
    );
    assert_eq!(
        check_new("big.raw", 400 * GIB, "raw", &existing, &p),
        Err("A raw disk takes all 400 GiB at once, and default has 100 GiB free.".into())
    );
}

#[test]
fn disks_only_grow_and_never_under_a_running_vm_or_a_snapshot() {
    let v = vol("win11.qcow2", "qcow2", 64 * GIB);
    assert_eq!(check_expand(&v, 80 * GIB, &[]), Ok(()));
    assert_eq!(
        check_expand(&v, 64 * GIB, &[]),
        Err("Pick a size bigger than 64 GiB. Disks can grow, not shrink.".into())
    );
    assert_eq!(
        check_expand(&v, 80 * GIB, &[user("win11", true, false)]),
        Err("Shut down win11 first: it is using this disk.".into())
    );
    assert_eq!(
        check_expand(&v, 80 * GIB, &[user("win11", false, true)]),
        Err("This disk is under a snapshot of win11, so it can't change. Delete win11's snapshots first.".into())
    );
}

#[test]
fn copies_need_the_vm_off_and_a_free_name() {
    let v = vol("win11.qcow2", "qcow2", 64 * GIB);
    let existing = [v.clone(), vol("win11.raw", "raw", 64 * GIB)];
    let p = pool(100 * GIB);
    assert_eq!(converted_name("win11.qcow2", "raw"), "win11.raw");
    assert_eq!(converted_name("disk", "qcow2"), "disk.qcow2");
    assert_eq!(converted_name("my.disk.img", "qcow2"), "my.disk.qcow2");
    assert_eq!(
        check_copy(&v, "win11.raw", "raw", &existing, &p, &[]),
        Err("There is already a disk named win11.raw in default.".into())
    );
    assert_eq!(
        check_copy(
            &v,
            "win11-2.qcow2",
            "qcow2",
            &existing,
            &p,
            &[user("win11", true, false)]
        ),
        Err("Shut down win11 first: a copy of a disk in use comes out broken.".into())
    );
    // Copying needs room for the data (raw: the full size).
    assert_eq!(
        check_copy(&v, "w.qcow2", "qcow2", &existing, &p, &[]),
        Ok(())
    );
    assert_eq!(
        check_copy(&v, "w.raw", "raw", &existing, &pool(10 * GIB), &[]),
        Err("The copy needs 64 GiB, and default has 10 GiB free.".into())
    );
}

#[test]
fn disks_in_use_are_not_deleted() {
    let v = vol("win11.qcow2", "qcow2", 64 * GIB);
    assert_eq!(check_delete(&v, &[]), Ok(()));
    assert_eq!(
        check_delete(&v, &[user("win11", false, false)]),
        Err("win11 uses this disk. Remove it from win11's settings first.".into())
    );
    assert_eq!(
        check_delete(&v, &[user("win11", false, true)]),
        Err("This disk is under a snapshot of win11. Delete win11's snapshots first.".into())
    );
}

#[test]
fn sizes_read_and_print_like_people_write_them() {
    assert_eq!(human_bytes(64 * GIB), "64 GiB");
    assert_eq!(human_bytes(GIB + GIB / 2), "1.5 GiB");
    assert_eq!(human_bytes(196 << 10), "196 KiB");
    assert_eq!(human_bytes(300 << 20), "300 MiB");
    assert_eq!(human_bytes(2 << 40), "2 TiB");
    assert_eq!(human_bytes(0), "0 B");
    assert_eq!(parse_size("80"), Some(80 * GIB), "plain numbers are GiB");
    assert_eq!(parse_size("80G"), Some(80 * GIB));
    assert_eq!(parse_size(" 1.5 GiB "), Some(GIB + GIB / 2));
    assert_eq!(parse_size("512M"), Some(512 << 20));
    assert_eq!(parse_size("2T"), Some(2 << 40));
    assert_eq!(parse_size("lots"), None);
    assert_eq!(parse_size("-1"), None);
}

#[test]
fn compacting_needs_the_vm_off_no_snapshot_on_top_and_room_for_a_copy() {
    let v = vol("debian.qcow2", "qcow2", 40 * GIB); // 10 GiB on disk
    assert_eq!(check_compact(&v, &pool(100 * GIB), &[]), Ok(()));
    assert_eq!(
        check_compact(&v, &pool(100 * GIB), &[user("debian", true, false)]),
        Err("Shut down debian first: it is using this disk.".into())
    );
    assert_eq!(
        check_compact(&v, &pool(100 * GIB), &[user("debian", false, true)]),
        Err("This disk is under a snapshot of debian, so it can't change. Delete debian's snapshots first.".into())
    );
    assert_eq!(
        check_compact(&v, &pool(5 * GIB), &[]),
        Err("Compacting needs room for a copy (10 GiB), and default has 5 GiB free.".into())
    );
}

#[test]
fn files_kept_by_snapshots_count_as_used() {
    let win = vm(
        "win11",
        "<disk type='file' device='disk'><source file='/img/win11.qcow2'/><target dev='sda'/></disk>",
    );
    let mut users = disk_users([("win11", false, &win)]);
    add_snapshot_files(
        &mut users,
        "win11",
        false,
        &[
            "/img/win11.s1.mem".to_owned(),
            "/img/win11.qcow2".to_owned(),
        ],
    );
    assert_eq!(users["/img/win11.s1.mem"], [user("win11", false, true)]);
    assert_eq!(
        users["/img/win11.qcow2"],
        [user("win11", false, false)],
        "the VM's own use is the one shown"
    );
}

#[test]
fn browse_offers_isos_for_cd_drives_and_the_rest_for_disks() {
    use vo_core::storage::{BrowseKind, browsable};
    let vol = |name: &str, format: &str| vo_libvirt::VolumeInfo {
        name: name.into(),
        path: format!("/images/{name}"),
        format: format.into(),
        capacity: 1,
        allocation: 1,
    };
    let vols = [
        vol("win11.qcow2", "qcow2"),
        vol("Fedora-41.iso", "raw"),
        vol("arch.iso", "iso"),
        vol("data.img", "raw"),
    ];
    let names = |k| -> Vec<String> { browsable(&vols, k).into_iter().map(|v| v.name).collect() };
    assert_eq!(names(BrowseKind::Iso), ["arch.iso", "Fedora-41.iso"]);
    assert_eq!(names(BrowseKind::Disk), ["data.img", "win11.qcow2"]);
}
