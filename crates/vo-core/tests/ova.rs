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
        q35_machine: "pc-q35-10.1".into(),
        efi_code: None,
        efi_vars_template: None,
        kvm: true,
        spice: true,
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
