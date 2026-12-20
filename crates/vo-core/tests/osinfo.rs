//! The OS database: reads osinfo-db, follows `derives-from`, detects an OS
//! from an installer ISO and turns it into the defaults a new VM gets.

use std::io::Cursor;
use std::path::PathBuf;

use vo_core::osinfo::{OsDb, iso_volume_id};
use vo_model::{DiskBus, Firmware};

fn db() -> OsDb {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/osinfo");
    OsDb::load_dir(&dir).expect("fixtures load")
}

#[test]
fn reads_names_and_ids() {
    let db = db();
    let win11 = db.get("win11").expect("win11 by short id");
    assert_eq!(win11.id, "http://microsoft.com/win/11");
    assert_eq!(win11.name, "Microsoft Windows 11");
    assert_eq!(win11.family, "winnt");
    assert_eq!(win11.vendor, "Microsoft Corporation");
    assert_eq!(win11.release_date.as_deref(), Some("2021-10-05"));
    // Lookup by the full id works too, and every short id is an alias.
    assert!(db.get("http://microsoft.com/win/11").is_some());
    assert_eq!(db.get("debiantrixie").unwrap().short_id, "debian13");
}

#[test]
fn detects_windows_11_from_its_volume_id() {
    let db = db();
    // Windows 10 and 11 ISOs share the CCCOMA pattern: the newer one wins.
    let os = db.detect("CCCOMA_X64FRE_EN-US_DV9").expect("detected");
    assert_eq!(os.short_id, "win11");
}

#[test]
fn detects_linux_installers() {
    let db = db();
    assert_eq!(
        db.detect("Fedora-WS-Live-41-1-4").unwrap().short_id,
        "fedora41"
    );
    assert_eq!(db.detect("ARCH_202412").unwrap().short_id, "archlinux");
    assert!(db.detect("MY_BACKUP_DISC").is_none());
}

#[test]
fn guesses_from_a_file_name_when_the_iso_cannot_be_read() {
    let db = db();
    let guess = |name| db.guess_from_file_name(name).map(|o| o.short_id.clone());
    assert_eq!(
        guess("Win11_24H2_English_x64.iso").as_deref(),
        Some("win11")
    );
    assert_eq!(
        guess("Win10_22H2_EnglishInternational_x64v1.iso").as_deref(),
        Some("win10")
    );
    assert_eq!(
        guess("Fedora-Workstation-Live-x86_64-41-1.4.iso").as_deref(),
        Some("fedora41")
    );
    assert_eq!(
        guess("archlinux-2024.12.01-x86_64.iso").as_deref(),
        Some("archlinux")
    );
    assert_eq!(
        guess("debian-13.1.0-amd64-netinst.iso").as_deref(),
        Some("debian13")
    );
    assert_eq!(guess("backup.iso"), None);
}

#[test]
fn windows_11_gets_secure_boot_tpm_and_sata() {
    let p = db().profile("win11").unwrap();
    assert_eq!(p.firmware, Firmware::Uefi { secure_boot: true });
    assert!(p.tpm);
    // Windows has no in-box virtio drivers.
    assert_eq!(p.disk_bus, DiskBus::Sata);
    assert_eq!(p.nic_model, "e1000e");
    assert_eq!(p.memory_mib, 4096);
    assert_eq!(p.vcpus, 2);
    assert_eq!(p.disk_gib, 64);
}

#[test]
fn windows_10_gets_uefi_without_tpm() {
    let p = db().profile("win10").unwrap();
    assert_eq!(p.firmware, Firmware::Uefi { secure_boot: false });
    assert!(!p.tpm);
    assert_eq!(p.disk_bus, DiskBus::Sata);
    assert!(p.memory_mib >= 4096);
    assert!(p.disk_gib >= 64);
}

#[test]
fn linux_gets_virtio_and_uefi() {
    let db = db();
    let fedora = db.profile("fedora41").unwrap();
    assert_eq!(fedora.firmware, Firmware::Uefi { secure_boot: false });
    assert!(!fedora.tpm);
    assert_eq!(fedora.disk_bus, DiskBus::Virtio);
    assert_eq!(fedora.nic_model, "virtio");
    // Recommended values come from fedora-41 itself.
    assert_eq!(fedora.memory_mib, 4096);
    assert_eq!(fedora.disk_gib, 20);
    assert_eq!(fedora.vcpus, 2);

    let arch = db.profile("archlinux").unwrap();
    assert_eq!(arch.firmware, Firmware::Uefi { secure_boot: false });
    assert_eq!(arch.disk_bus, DiskBus::Virtio);
    assert_eq!(arch.memory_mib, 2048, "minimum 512 MiB rounds up to 2 GiB");
}

#[test]
fn resources_are_inherited() {
    let db = db();
    // fedora-40 has no <resources> of its own for x86_64 recommended...
    let f40 = db.profile("fedora40").unwrap();
    assert!(f40.memory_mib >= 2048);
    // ...and win-10's 20 GiB minimum is raised to a usable Windows disk.
    assert_eq!(db.profile("win10").unwrap().disk_gib, 64);
}

#[test]
fn unknown_os_gets_safe_defaults() {
    let p = OsDb::generic();
    assert_eq!(p.firmware, Firmware::Uefi { secure_boot: false });
    assert_eq!(p.disk_bus, DiskBus::Sata);
    assert_eq!(p.memory_mib, 2048);
    assert_eq!(p.disk_gib, 20);
}

#[test]
fn builtin_database_knows_the_common_installers() {
    let db = OsDb::builtin();
    assert_eq!(
        db.detect("CCCOMA_X64FRE_EN-US_DV9").unwrap().short_id,
        "win11"
    );
    assert!(db.profile("win11").unwrap().tpm);
    assert_eq!(db.profile("fedora41").unwrap().disk_bus, DiskBus::Virtio);
    assert!(db.search("ubuntu").next().is_some());
}

#[test]
fn search_matches_names_and_short_ids() {
    let db = db();
    let hits: Vec<_> = db.search("windows").map(|o| o.short_id.as_str()).collect();
    assert_eq!(hits, ["win11", "win10", "win8.1"], "newest first");
    let hits: Vec<_> = db
        .search("fedora 41")
        .map(|o| o.short_id.as_str())
        .collect();
    assert_eq!(hits, ["fedora41"]);
}

/// A minimal ISO 9660 image: 16 empty sectors, then the primary volume
/// descriptor.
fn iso_with_volume_id(id: &str) -> Vec<u8> {
    let mut data = vec![0u8; 0x8000 + 2048];
    let pvd = &mut data[0x8000..];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[40..72].fill(b' ');
    pvd[40..40 + id.len()].copy_from_slice(id.as_bytes());
    data
}

#[test]
fn reads_the_volume_id_of_an_iso() {
    let iso = iso_with_volume_id("CCCOMA_X64FRE_EN-US_DV9");
    assert_eq!(
        iso_volume_id(Cursor::new(iso)).unwrap().as_deref(),
        Some("CCCOMA_X64FRE_EN-US_DV9")
    );
    assert_eq!(iso_volume_id(Cursor::new(vec![0u8; 0x9000])).unwrap(), None);
    assert_eq!(iso_volume_id(Cursor::new(vec![0u8; 10])).unwrap(), None);
}

#[test]
fn detects_an_iso_file_on_disk() {
    let dir = std::env::temp_dir().join(format!("vo-osinfo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The contents win over the name.
    let path = dir.join("installer.iso");
    std::fs::write(&path, iso_with_volume_id("Fedora-WS-Live-41-1-4")).unwrap();
    let db = db();
    assert_eq!(db.detect_iso(&path).unwrap().short_id, "fedora41");
    // A missing file falls back to its name.
    assert_eq!(
        db.detect_iso(&dir.join("Win11_24H2.iso")).unwrap().short_id,
        "win11"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// The host's full osinfo-db (when installed) loads and detects.
#[test]
fn system_database_loads() {
    let started = std::time::Instant::now();
    let db = OsDb::system();
    eprintln!("{} OSes in {:?}", db.len(), started.elapsed());
    assert!(!db.is_empty());
    assert_eq!(
        db.detect("CCCOMA_X64FRE_EN-US_DV9").unwrap().short_id,
        "win11"
    );
    assert!(db.profile("win11").unwrap().tpm);
}

/// Will: "i do not believe haiku supports virtio blk". osinfo-db lists the
/// driver, but Haiku doesn't boot from it, so it gets SATA and e1000.
#[test]
fn haiku_gets_a_disk_and_adapter_it_can_boot_and_use() {
    let db = db();
    for id in ["haikur1beta1", "haikur1beta4"] {
        let p = db.profile(id).unwrap();
        assert_eq!(p.disk_bus, DiskBus::Sata, "{id}");
        assert_eq!(p.nic_model, "e1000", "{id}");
        assert_eq!(p.firmware, Firmware::Bios, "{id}");
    }
}

/// The uncommon OSes: virtio only where osinfo-db says the OS has the
/// driver, otherwise SATA and the e1000 nearly everything has a driver for.
#[test]
fn uncommon_oses_get_buses_they_have_drivers_for() {
    let db = db();
    let oi = db.profile("openindiana").unwrap();
    assert_eq!(
        (oi.disk_bus, oi.nic_model.as_str()),
        (DiskBus::Virtio, "virtio")
    );
    let nb = db.profile("netbsd10.0").unwrap();
    assert_eq!(
        (nb.disk_bus, nb.nic_model.as_str()),
        (DiskBus::Sata, "e1000")
    );
    // Modern Windows keeps e1000e, which it has a driver for out of the box.
    assert_eq!(db.profile("win10").unwrap().nic_model, "e1000e");
    assert_eq!(db.profile("win11").unwrap().nic_model, "e1000e");
}
