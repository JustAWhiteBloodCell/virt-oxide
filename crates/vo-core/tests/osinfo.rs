//! The OS database: reads osinfo-db, follows `derives-from`, detects an OS
//! from an installer ISO and turns it into the defaults a new VM gets.

use std::io::Cursor;
use std::path::PathBuf;

use vo_core::osinfo::{OsDb, OsKind, iso_volume_id};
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
    assert_eq!(
        hits,
        [
            "win11",
            "win10",
            "win2k12r2",
            "win8.1",
            "win2k12",
            "win2k3",
            "winxp",
            "win2k",
            "win98",
            "winnt4.0",
            "win95",
            "win3.1"
        ],
        "newest first"
    );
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

/// An ISO 9660 image whose root directory holds `files` (empty files, as
/// `NAME;1` like a real disc).
fn iso_with_files(volume_id: &str, files: &[&str]) -> Vec<u8> {
    let mut data = iso_with_volume_id(volume_id);
    data.resize(0x8000 + 2048 * 3, 0);
    // The root directory at sector 18.
    let root_lba: u32 = 18;
    let mut dir = Vec::new();
    let mut record = |name: &[u8], flags: u8| {
        let len = 33 + name.len() + (1 - name.len() % 2);
        let mut r = vec![0u8; len];
        r[0] = len as u8;
        r[2..6].copy_from_slice(&root_lba.to_le_bytes());
        r[25] = flags;
        r[32] = name.len() as u8;
        r[33..33 + name.len()].copy_from_slice(name);
        dir.extend(r);
    };
    record(&[0], 2);
    record(&[1], 2);
    for f in files {
        if let Some(d) = f.strip_suffix('/') {
            record(d.as_bytes(), 2);
        } else {
            record(format!("{f};1").as_bytes(), 0);
        }
    }
    data.resize(root_lba as usize * 2048 + 2048, 0);
    data[root_lba as usize * 2048..][..dir.len()].copy_from_slice(&dir);
    // The primary volume descriptor's root record points there.
    let root = &mut data[0x8000 + 156..0x8000 + 190];
    root[0] = 34;
    root[2..6].copy_from_slice(&root_lba.to_le_bytes());
    root[10..14].copy_from_slice(&2048u32.to_le_bytes());
    root[25] = 2;
    root[32] = 1;
    data
}

fn detect_bytes(db: &OsDb, iso: Vec<u8>, name: &str) -> Option<String> {
    let dir = std::env::temp_dir().join(format!("vo-osinfo-old-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, iso).unwrap();
    let found = db.detect_iso(&path).map(|o| o.short_id.clone());
    std::fs::remove_dir_all(&dir).ok();
    found
}

/// Will: "it detected windows xp as win3.1". XP discs are 32-bit, and only
/// 64-bit media were looked at; a 64-bit host runs them all the same.
#[test]
fn windows_xp_is_detected_from_its_volume_id() {
    let db = db();
    assert_eq!(
        db.detect("GRTMPVOL_EN").map(|o| o.short_id.as_str()),
        Some("winxp")
    );
    assert_eq!(
        db.detect("WXPFPP_EN").map(|o| o.short_id.as_str()),
        Some("winxp")
    );
}

/// Will: "windows nt 4 as server 2012". Old Windows discs carry tag files
/// in their root that say what they are, whatever the volume is called.
#[test]
fn old_windows_discs_are_known_by_their_tag_files() {
    let db = db();
    let cases: [(&str, &[&str], &str); 5] = [
        ("NTSRV40", &["CDROM_S.40", "I386/"], "winnt4.0"),
        ("NTWKS40", &["CDROM_W.40", "I386/"], "winnt4.0"),
        ("W2PFPP_EN", &["CDROM_NT.5", "CDROM_IP.5", "I386/"], "win2k"),
        (
            "XPSP3",
            &["WIN51", "WIN51IP", "WIN51IP.SP3", "I386/"],
            "winxp",
        ),
        ("SRV2003", &["WIN52", "WIN52IS", "I386/"], "win2k3"),
    ];
    for (volume, files, want) in cases {
        let iso = iso_with_files(volume, files);
        assert_eq!(
            detect_bytes(&db, iso, &format!("{want}.iso")).as_deref(),
            Some(want),
            "{volume} with {files:?}"
        );
    }
    // A disc without tag files still goes by its volume ID.
    let fedora = iso_with_files("Fedora-WS-Live-41-1-4", &["EFI/"]);
    assert_eq!(
        detect_bytes(&db, fedora, "f.iso").as_deref(),
        Some("fedora41")
    );
}

/// Windows' internal version numbers (NT 4.0 is 4.0 and so is Windows 95)
/// say nothing in a file name; the product name does.
#[test]
fn old_windows_is_guessed_from_its_product_name() {
    let db = db();
    let guess = |n: &str| db.guess_from_file_name(n).map(|o| o.short_id.clone());
    for (file, want) in [
        ("Windows XP Professional SP3.iso", "winxp"),
        (
            "en_windows_xp_professional_with_service_pack_3_x86_cd_x14-80428.iso",
            "winxp",
        ),
        ("Windows NT 4.0 Server.iso", "winnt4.0"),
        ("Microsoft Windows NT Server 4.0 (x86).iso", "winnt4.0"),
        ("Windows 2000 Professional.iso", "win2k"),
        ("Windows 98 SE.iso", "win98"),
        ("Windows Server 2012 R2.iso", "win2k12r2"),
        ("Windows Server 2012.iso", "win2k12"),
    ] {
        assert_eq!(guess(file).as_deref(), Some(want), "{file}");
    }
}

/// Will: "opensuse is picked up as mageia". Mageia 1's discs are called
/// `1-x86_64`, and that pattern was matched anywhere in a volume ID, so
/// any openSUSE release ending in .1 was Mageia. Patterns match from the
/// start of the volume ID.
#[test]
fn opensuse_is_not_mistaken_for_mageia() {
    let db = db();
    let detect = |v: &str| db.detect(v).map(|o| o.short_id.clone());
    assert_eq!(
        detect("openSUSE-Leap-15.6-DVD-x86_64").as_deref(),
        Some("opensuse15.6")
    );
    assert_eq!(
        detect("openSUSE-Leap-15.6-NET-x86_64-Build710.3").as_deref(),
        Some("opensuse15.6")
    );
    for other in [
        "openSUSE-Leap-Micro-6.1-x86_64",
        "openSUSE-Leap-16.1-x86_64",
        "Install-Tumbleweed-1-x86_64",
    ] {
        assert_ne!(detect(other).as_deref(), Some("mageia1"), "{other}");
    }
    assert_eq!(
        detect("1-x86_64").as_deref(),
        Some("mageia1"),
        "Mageia 1 itself"
    );
}

/// A pattern that names more of the volume ID beats a vaguer one: CentOS
/// 6.10 claims every ID starting `CentOS`.
#[test]
fn the_most_specific_volume_pattern_wins() {
    let dir = std::env::temp_dir().join(format!("vo-osinfo-centos-{}", std::process::id()));
    let os = dir.join("os/centos.org");
    std::fs::create_dir_all(&os).unwrap();
    let media = |id: &str, vol: &str, date: &str| {
        format!(
            "<libosinfo version='0.0.1'><os id='http://centos.org/{id}'><short-id>{id}</short-id>\
             <name>{id}</name><family>linux</family><distro>centos</distro><release-date>{date}</release-date>\
             <media arch='x86_64'><iso><volume-id>{vol}</volume-id></iso></media></os></libosinfo>"
        )
    };
    std::fs::write(
        os.join("a.xml"),
        media("centos6.10", "CentOS", "2018-07-03"),
    )
    .unwrap();
    std::fs::write(
        os.join("b.xml"),
        media(
            "centos-stream9",
            "CentOS-Stream-9-BaseOS-x86_64",
            "2017-01-01",
        ),
    )
    .unwrap();
    std::fs::write(
        os.join("c.xml"),
        media("centos-old", "CentOS", "2001-01-01"),
    )
    .unwrap();
    let db = OsDb::load_dir(&dir).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(
        db.detect("CentOS-Stream-9-BaseOS-x86_64").unwrap().short_id,
        "centos-stream9"
    );
    assert_eq!(
        db.detect("CentOS_6.10_Final").unwrap().short_id,
        "centos6.10",
        "equal: newest"
    );
}

/// The whole osinfo-db, as a host with it installed has.
fn full_db() -> OsDb {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/osinfo-db");
    OsDb::load_dir(&dir).expect("osinfo-db snapshot loads")
}

#[test]
fn each_os_type_lists_its_versions_by_distribution_newest_first() {
    let db = full_db();
    let windows = db.versions(OsKind::Windows, "");
    assert!(windows.iter().any(|o| o.short_id == "win11"));
    assert!(windows.iter().any(|o| o.short_id == "win98"));
    assert!(windows.iter().all(|o| o.family.starts_with("win")));
    let bsd: Vec<&str> = db
        .versions(OsKind::Bsd, "")
        .into_iter()
        .map(|o| o.distro.as_str())
        .collect();
    for distro in ["dragonflybsd", "freebsd", "netbsd", "openbsd"] {
        assert!(bsd.contains(&distro), "{distro} in {bsd:?}");
    }
    // Grouped by distribution, in name order.
    let mut sorted = bsd.clone();
    sorted.sort();
    assert_eq!(bsd, sorted);
    let other = db.versions(OsKind::Other, "");
    assert!(other.iter().any(|o| o.distro == "haiku"));
    assert!(other.iter().all(|o| o.family != "linux"));
    // Newest first within a distribution.
    let ubuntu = db.versions(OsKind::Linux, "ubuntu");
    let dates: Vec<&str> = ubuntu
        .iter()
        .filter_map(|o| o.release_date.as_deref())
        .collect();
    assert!(dates.len() > 10);
    assert!(dates.windows(2).all(|w| w[0] >= w[1]), "{dates:?}");
}

#[test]
fn searching_an_os_type_narrows_it_by_every_word() {
    let db = full_db();
    let hits = db.versions(OsKind::Linux, "fedora 41");
    assert!(hits.iter().any(|o| o.short_id == "fedora41"));
    assert!(hits.iter().all(|o| o.name.contains("Fedora")));
    assert!(db.versions(OsKind::Windows, "fedora").is_empty());
}
