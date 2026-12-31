//! Importing OVF packages (.ova), as VMware, VirtualBox and appliance
//! vendors export them.

use std::path::{Path, PathBuf};

use vo_core::firmware::FirmwareCaps;
use vo_core::new_vm::{NewVm, StorageChoice};
use vo_core::osinfo::OsDb;
use vo_core::ova;
use vo_core::vmx::VmxConfig;
use vo_model::{DiskBus, Domain, Firmware};

const OVF: &str = include_str!("fixtures/ovf/debian12.ovf");

fn caps() -> FirmwareCaps {
    FirmwareCaps {
        uefi: true,
        secure_boot: true,
        machine: "pc-q35-10.1".into(),
        arch: "x86_64".into(),
        efi_code: None,
        efi_vars_template: None,
        kvm: true,
        spice: true,
        vnc: true,
        video_models: Vec::new(),
        cpu_models: Vec::new(),
        passthrough_migratable: true,
        driver: vo_core::connection::Driver::Qemu,
    }
}

/// An .ova: a tar with the .ovf first, then the disks.
fn make_ova(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join("Debian 12.ova");
    let mut b = tar::Builder::new(std::fs::File::create(&path).unwrap());
    let mut add = |name: &str, data: &[u8]| {
        let mut h = tar::Header::new_ustar();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, name, data).unwrap();
    };
    add("Debian 12.ovf", OVF.as_bytes());
    add("Debian 12.mf", b"SHA256(Debian 12.ovf)= 00\n");
    add("Debian 12-disk1.vmdk", b"KDMV disk one");
    add("Debian 12-disk2.vmdk", b"KDMV disk two");
    b.finish().unwrap();
    path
}

#[test]
fn reads_an_ovf_descriptor() {
    let c = VmxConfig::from_ovf(OVF, "/cache/debian").unwrap();
    assert_eq!(c.name, "Debian 12");
    assert_eq!(c.guest_os, "debian12-64");
    assert_eq!(c.vcpus, 2);
    assert_eq!(c.memory_mib, 4096);
    assert!(c.efi);
    assert!(!c.secure_boot);
    assert_eq!(
        c.disks,
        [
            "/cache/debian/Debian 12-disk1.vmdk",
            "/cache/debian/Debian 12-disk2.vmdk"
        ]
    );
    assert_eq!(c.nics.len(), 1);
    assert_eq!(c.nics[0].model, "vmxnet3");
}

#[test]
fn rejects_xml_that_is_not_ovf() {
    assert!(VmxConfig::from_ovf("<domain/>", "/x").is_err());
    assert!(VmxConfig::from_ovf("not xml", "/x").is_err());
}

#[test]
fn reads_the_ovf_inside_an_ova_and_unpacks_its_disks() {
    let dir = std::env::temp_dir().join(format!("vo-ova-{}", std::process::id()));
    let ova_path = make_ova(&dir);
    let package = ova::read(&ova_path).unwrap();
    assert_eq!(package.ovf, OVF);
    assert_eq!(
        package.disks,
        ["Debian 12-disk1.vmdk", "Debian 12-disk2.vmdk"]
    );

    let out = dir.join("unpacked");
    ova::unpack(&ova_path, &package.disks, &out).unwrap();
    assert_eq!(
        std::fs::read(out.join("Debian 12-disk2.vmdk")).unwrap(),
        b"KDMV disk two"
    );
    assert!(!out.join("Debian 12.mf").exists(), "only the disks");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_ova_never_writes_outside_its_folder() {
    let dir = std::env::temp_dir().join(format!("vo-ova-evil-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("evil.ova");
    {
        let mut b = tar::Builder::new(std::fs::File::create(&path).unwrap());
        let data = b"x";
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_cksum();
        b.append_data(&mut h, "a.ovf", &data[..]).unwrap();
        b.finish().unwrap();
    }
    let out = dir.join("out");
    assert!(ova::unpack(&path, &["../escape.vmdk".to_owned()], &out).is_err());
    assert!(!dir.join("escape.vmdk").exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_ova_becomes_a_new_vm() {
    let db = OsDb::builtin();
    let c = VmxConfig::from_ovf(OVF, "/cache/debian").unwrap();
    let mut vm = NewVm::from_vmx(&c, &db, &caps(), &[]);
    assert_eq!(
        vm.os.short_id, "debian13",
        "builtin has no debian12: newest debian"
    );
    assert_eq!(vm.firmware, Firmware::Uefi { secure_boot: false });
    assert_eq!(vm.nic_model, "virtio");
    vm.storage = Some(StorageChoice {
        pool: "default".into(),
        dir: "/pool".into(),
    });
    assert_eq!(vm.volumes().len(), 2);
    let d = Domain::parse(&vm.to_xml()).unwrap();
    assert_eq!(d.disks()[0].bus, DiskBus::Virtio);
}

fn sha(algo: &str, data: &[u8]) -> String {
    let bytes: Vec<u8> = match algo {
        "SHA1" => {
            use sha1::Digest;
            sha1::Sha1::digest(data).to_vec()
        }
        _ => {
            use sha2::Digest;
            sha2::Sha256::digest(data).to_vec()
        }
    };
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An .ova with these members, in order.
fn tar_of(dir: &Path, name: &str, members: &[(&str, &[u8])]) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    let mut b = tar::Builder::new(std::fs::File::create(&path).unwrap());
    for (n, data) in members {
        let mut h = tar::Header::new_ustar();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, n, *data).unwrap();
    }
    b.finish().unwrap();
    path
}

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vo-ova-{tag}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    dir
}

#[test]
fn a_package_that_matches_its_manifest_unpacks() {
    let dir = temp("mf-ok");
    // VMware writes SHA256(name)= ; VirtualBox SHA1 (name) = .
    let mf = format!(
        "SHA256(Debian 12.ovf)= {}\nSHA1 (Debian 12-disk1.vmdk) = {}\nSHA256(Debian 12-disk2.vmdk)= {}\n",
        sha("SHA256", OVF.as_bytes()),
        sha("SHA1", b"KDMV disk one"),
        sha("SHA256", b"KDMV disk two"),
    );
    let ova = tar_of(
        &dir,
        "ok.ova",
        &[
            ("Debian 12.ovf", OVF.as_bytes()),
            ("Debian 12.mf", mf.as_bytes()),
            ("Debian 12-disk1.vmdk", b"KDMV disk one"),
            ("Debian 12-disk2.vmdk", b"KDMV disk two"),
        ],
    );
    let pkg = ova::read(&ova).unwrap();
    assert_eq!(pkg.files, ["Debian 12-disk1.vmdk", "Debian 12-disk2.vmdk"]);
    ova::unpack(&ova, &pkg.files, &dir.join("out")).unwrap();
    assert_eq!(
        std::fs::read(dir.join("out/Debian 12-disk1.vmdk")).unwrap(),
        b"KDMV disk one"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_damaged_package_is_caught_by_its_manifest() {
    let dir = temp("mf-bad");
    let mf = format!(
        "SHA256(Debian 12.ovf)= {}\nSHA256(Debian 12-disk1.vmdk)= {}\n",
        sha("SHA256", OVF.as_bytes()),
        sha("SHA256", b"KDMV disk one"),
    );
    let ova = tar_of(
        &dir,
        "bad-disk.ova",
        &[
            ("Debian 12.ovf", OVF.as_bytes()),
            ("Debian 12.mf", mf.as_bytes()),
            ("Debian 12-disk1.vmdk", b"KDMV disk 0ne"),
            ("Debian 12-disk2.vmdk", b"KDMV disk two"),
        ],
    );
    let pkg = ova::read(&ova).unwrap();
    let err = ova::unpack(&ova, &pkg.files, &dir.join("out")).unwrap_err();
    assert!(err.to_string().contains("Debian 12-disk1.vmdk"), "{err}");
    assert!(err.to_string().contains("damaged"), "{err}");

    // The manifest can come last, after the disks, too.
    let late = tar_of(
        &dir,
        "late.ova",
        &[
            ("Debian 12.ovf", OVF.as_bytes()),
            ("Debian 12-disk1.vmdk", b"KDMV disk 0ne"),
            ("Debian 12-disk2.vmdk", b"KDMV disk two"),
            ("Debian 12.mf", mf.as_bytes()),
        ],
    );
    assert!(ova::unpack(&late, &pkg.files, &dir.join("out2")).is_err());

    // A changed descriptor is caught when it's read.
    let edited = OVF.replace("4096", "8192");
    let ova = tar_of(
        &dir,
        "bad-ovf.ova",
        &[
            ("Debian 12.ovf", edited.as_bytes()),
            ("Debian 12.mf", mf.as_bytes()),
        ],
    );
    let err = ova::read(&ova).unwrap_err();
    assert!(err.to_string().contains("Debian 12.ovf"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_ovf_is_read_with_the_files_beside_it() {
    let dir = temp("folder");
    std::fs::create_dir_all(&dir).unwrap();
    let ovf = dir.join("Debian 12.ovf");
    std::fs::write(&ovf, OVF).unwrap();
    std::fs::write(dir.join("Debian 12-disk1.vmdk"), b"KDMV disk one").unwrap();
    std::fs::write(dir.join("Debian 12-disk2.vmdk"), b"KDMV disk two").unwrap();
    std::fs::write(
        dir.join("Debian 12.mf"),
        format!(
            "SHA256(Debian 12.ovf)= {}\nSHA256(Debian 12-disk2.vmdk)= {}\n",
            sha("SHA256", OVF.as_bytes()),
            sha("SHA256", b"KDMV disk two")
        ),
    )
    .unwrap();
    let pkg = ova::read(&ovf).unwrap();
    assert_eq!(pkg.ovf, OVF);
    assert_eq!(pkg.files, ["Debian 12-disk1.vmdk", "Debian 12-disk2.vmdk"]);
    let out = dir.join("unpacked");
    ova::unpack(&ovf, &pkg.files, &out).unwrap();
    assert_eq!(
        std::fs::read(out.join("Debian 12-disk2.vmdk")).unwrap(),
        b"KDMV disk two"
    );
    // The originals stay.
    assert!(dir.join("Debian 12-disk2.vmdk").exists());

    std::fs::write(dir.join("Debian 12-disk2.vmdk"), b"KDMV disk 2").unwrap();
    assert!(ova::unpack(&ovf, &pkg.files, &dir.join("again")).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn gzipped_disks_are_unpacked_uncompressed() {
    use std::io::Write;
    let dir = temp("gzip");
    let ovf = OVF.replace(
        r#"<File ovf:href="Debian 12-disk1.vmdk" ovf:id="file1""#,
        r#"<File ovf:compression="gzip" ovf:href="Debian 12-disk1.vmdk" ovf:id="file1""#,
    );
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(b"KDMV disk one").unwrap();
    let gz = gz.finish().unwrap();
    let mf = format!("SHA256(Debian 12-disk1.vmdk)= {}\n", sha("SHA256", &gz));
    let ova = tar_of(
        &dir,
        "gz.ova",
        &[
            ("Debian 12.ovf", ovf.as_bytes()),
            ("Debian 12.mf", mf.as_bytes()),
            ("Debian 12-disk1.vmdk", &gz),
            ("Debian 12-disk2.vmdk", b"KDMV disk two"),
        ],
    );
    let pkg = ova::read(&ova).unwrap();
    assert_eq!(pkg.gzipped, ["Debian 12-disk1.vmdk"]);
    let job = ova::Unpack {
        ova: ova.to_string_lossy().into_owned(),
        files: pkg.files,
        gzipped: pkg.gzipped,
        dest: dir.join("out").to_string_lossy().into_owned(),
    };
    job.run().unwrap();
    assert_eq!(
        std::fs::read(dir.join("out/Debian 12-disk1.vmdk")).unwrap(),
        b"KDMV disk one"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_failed_unpack_leaves_nothing_in_the_cache() {
    let dir = temp("cleanup");
    let ova = tar_of(&dir, "short.ova", &[("Debian 12.ovf", OVF.as_bytes())]);
    let dest = dir.join("cache");
    let job = ova::Unpack {
        ova: ova.to_string_lossy().into_owned(),
        files: vec!["Debian 12-disk1.vmdk".into()],
        gzipped: vec![],
        dest: dest.to_string_lossy().into_owned(),
    };
    let err = job.run().unwrap_err();
    assert!(err.to_string().contains("not in the package"), "{err}");
    assert!(!dest.exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_disk_split_into_chunks_is_refused_with_a_reason() {
    let ovf = OVF.replace(
        r#"ovf:id="file1" ovf:size="2147483""#,
        r#"ovf:id="file1" ovf:size="2147483" ovf:chunkSize="1048576""#,
    );
    let dir = temp("chunks");
    let ova = tar_of(&dir, "chunks.ova", &[("Debian 12.ovf", ovf.as_bytes())]);
    let err = ova::read(&ova).unwrap_err();
    assert!(err.to_string().contains("chunks"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_virtualbox_appliance_keeps_its_os_firmware_and_adapter() {
    let ovf = include_str!("fixtures/ovf/virtualbox-ubuntu.ovf");
    let c = VmxConfig::from_ovf(ovf, "/cache/ubuntu").unwrap();
    assert_eq!(c.name, "Ubuntu 24.04");
    assert_eq!(c.vcpus, 2);
    assert_eq!(c.memory_mib, 3072);
    assert!(c.efi, "VirtualBox says EFI in its own section");
    assert_eq!(c.disks, ["/cache/ubuntu/Ubuntu 24.04-disk001.vmdk"]);
    let db = OsDb::builtin();
    let vm = NewVm::from_vmx(&c, &db, &caps(), &[]);
    assert!(vm.os.short_id.starts_with("ubuntu"), "{}", vm.os.short_id);
    assert_eq!(vm.firmware, Firmware::Uefi { secure_boot: false });
    assert_eq!(vm.nic_model, "virtio");
}

#[test]
fn virtualbox_os_names_are_understood() {
    // The builtin database has win11 and win10; the rest need osinfo-db.
    let db = OsDb::builtin();
    assert_eq!(
        VmxConfig::osinfo_id(&db, "windows11-64").as_deref(),
        Some("win11")
    );
    assert_eq!(
        VmxConfig::osinfo_id(&db, "windows10-64").as_deref(),
        Some("win10")
    );
    let db = OsDb::load_dir(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/osinfo-db"
    )))
    .unwrap();
    for (vbox, want) in [
        ("windows2019-64", "win2k19"),
        ("windows2022-64", "win2k22"),
        ("windows2016-64", "win2k16"),
        ("windowsxp", "winxp"),
        ("windows7-64", "win7"),
        ("windows81-64", "win8.1"),
        ("windows98", "win98"),
        // vSphere's ids, as exports write them.
        ("windows9server64", "win2k16"),
        ("windows8server64", "win2k12r2"),
        ("winxppro", "winxp"),
    ] {
        assert_eq!(
            VmxConfig::osinfo_id(&db, vbox).as_deref(),
            Some(want),
            "{vbox}"
        );
    }
}

#[test]
fn an_ovf_naming_its_os_only_by_cim_id_is_known_by_it() {
    let ovf = OVF.replace(r#" vmw:osType="debian12_64Guest""#, "");
    let c = VmxConfig::from_ovf(&ovf, "/x").unwrap();
    assert!(c.guest_os.starts_with("debian"), "{}", c.guest_os);
    assert!(c.is_linux());
}
