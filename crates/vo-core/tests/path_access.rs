//! Whether QEMU (running as its own user under qemu:///system) can reach
//! a disc or disk image, and the error that says it couldn't.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use vo_core::path_access::{Account, blocked_dirs, denied_path, searchable};

fn qemu() -> Account {
    Account {
        name: "qemu".into(),
        uid: 107,
        gids: vec![107, 36],
    }
}

#[test]
fn search_permission_follows_owner_group_and_other_bits() {
    let q = qemu();
    // Owned by someone else, other has x.
    assert!(searchable(0o755, 1000, 1000, None, &q));
    // A private home: 0700.
    assert!(!searchable(0o700, 1000, 1000, None, &q));
    // Group-searchable, and qemu is in the group.
    assert!(searchable(0o710, 1000, 36, None, &q));
    assert!(!searchable(0o710, 1000, 1000, None, &q));
    // qemu's own directory.
    assert!(searchable(0o700, 107, 107, None, &q));
    // Owner bits decide for the owner, even if other has x.
    assert!(!searchable(0o601, 107, 107, None, &q));
}

#[test]
fn an_acl_entry_for_qemu_counts() {
    let q = qemu();
    let acl = "user::rwx\nuser:107:--x\ngroup::---\nmask::--x\nother::---\n";
    assert!(searchable(0o700, 1000, 1000, Some(acl), &q));
    // A mask without x cancels it.
    let masked = "user::rwx\nuser:107:--x\ngroup::---\nmask::r--\nother::---\n";
    assert!(!searchable(0o700, 1000, 1000, Some(masked), &q));
    // Named by name, as getfacl prints without -n.
    let by_name = "user::rwx\nuser:qemu:--x\nmask::rwx\nother::---\n";
    assert!(searchable(0o700, 1000, 1000, Some(by_name), &q));
}

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vo-access-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_directories_in_the_way_are_listed_outermost_first() {
    let root = temp("blocked");
    let home = root.join("home");
    let iso_dir = home.join("Downloads/iso");
    std::fs::create_dir_all(&iso_dir).unwrap();
    let iso = iso_dir.join("arch.iso");
    std::fs::write(&iso, b"iso").unwrap();
    for d in [&root, &home.join("Downloads"), &iso_dir] {
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    // Someone who owns none of it.
    let nobody = Account {
        name: "vo-nobody".into(),
        uid: 64_999,
        gids: vec![64_999],
    };
    // Only what's under the test's own folder: macOS keeps the temp dir
    // itself in a 0700 per-user folder, which is in the way too.
    let ours = |dirs: Vec<std::path::PathBuf>| -> Vec<std::path::PathBuf> {
        dirs.into_iter().filter(|d| d.starts_with(&root)).collect()
    };
    assert_eq!(
        ours(blocked_dirs(&iso, &nobody)),
        std::slice::from_ref(&home)
    );
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o711)).unwrap();
    assert!(ours(blocked_dirs(&iso, &nobody)).is_empty());
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn qemus_permission_error_names_the_file() {
    let e = "internal error: process exited while connecting to monitor: 2026-12-20T16:30:54.444005Z qemu-system-x86_64: -blockdev {\"driver\":\"file\",\"filename\":\"/home/aaron/Downloads/iso/arch.iso\",\"node-name\":\"libvirt-1-storage\",\"read-only\":true}: Could not open '/home/aaron/Downloads/iso/arch.iso': Permission denied";
    assert_eq!(
        denied_path(e).as_deref(),
        Some(Path::new("/home/aaron/Downloads/iso/arch.iso"))
    );
    assert_eq!(denied_path("Could not open '/x': No such file"), None);
    assert_eq!(
        denied_path(
            "Cannot access storage file '/srv/a b.qcow2' (as uid:107, gid:107): Permission denied"
        )
        .as_deref(),
        Some(Path::new("/srv/a b.qcow2"))
    );
}
