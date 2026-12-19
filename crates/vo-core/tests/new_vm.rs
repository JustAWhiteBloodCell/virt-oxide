//! Turning an OS profile into a domain definition for a new VM.

use vo_core::firmware::FirmwareCaps;
use vo_core::host::NewVolume;
use vo_core::new_vm::{NewVm, NewVmError, StorageChoice};
use vo_core::osinfo::OsDb;
use vo_model::{DiskBus, DiskDevice, Domain, Firmware, NetSource};

fn caps() -> FirmwareCaps {
    FirmwareCaps {
        uefi: true,
        secure_boot: true,
        q35_machine: "pc-q35-10.1".into(),
        efi_code: Some("/usr/share/edk2/x64/OVMF_CODE.4m.fd".into()),
        efi_vars_template: None,
        kvm: true,
        driver: vo_core::connection::Driver::Qemu,
    }
}

fn pool() -> StorageChoice {
    StorageChoice {
        pool: "default".into(),
        dir: "/var/lib/libvirt/images".into(),
    }
}

fn win11() -> NewVm {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("win11").unwrap(), &caps(), &[]);
    vm.iso = Some("/isos/Win11_24H2.iso".into());
    vm.storage = Some(pool());
    vm
}

#[test]
fn names_come_from_the_os_and_avoid_existing_vms() {
    let db = OsDb::builtin();
    let p = db.profile("win11").unwrap();
    assert_eq!(NewVm::new(&p, &caps(), &[]).name, "win11");
    assert_eq!(NewVm::new(&p, &caps(), &["win11"]).name, "win11-2");
    assert_eq!(
        NewVm::new(&p, &caps(), &["win11", "win11-2"]).name,
        "win11-3"
    );
}

#[test]
fn windows_11_definition() {
    let vm = win11();
    let xml = vm.to_xml();
    let dom = Domain::parse(&xml).unwrap();
    assert_eq!(dom.name(), "win11");
    assert_eq!(dom.memory_kib(), 4096 * 1024);
    assert_eq!(dom.vcpus(), 2);
    assert_eq!(dom.machine(), Some("pc-q35-10.1"));
    assert_eq!(dom.firmware(), Firmware::Uefi { secure_boot: true });
    assert!(xml.contains("<smm state=\"on\""), "{xml}");
    assert!(xml.contains("<tpm model=\"tpm-crb\">"), "{xml}");
    assert!(
        xml.contains("<backend type=\"emulator\" version=\"2.0\""),
        "{xml}"
    );
    // Windows keeps local time and gets Hyper-V enlightenments.
    assert!(xml.contains("<clock offset=\"localtime\""), "{xml}");
    assert!(xml.contains("<hyperv"), "{xml}");
    // libosinfo metadata, as virt-manager writes it.
    assert!(xml.contains("http://microsoft.com/win/11"), "{xml}");

    let disks = dom.disks();
    assert_eq!(disks.len(), 2);
    assert_eq!(disks[0].device, DiskDevice::Disk);
    assert_eq!(disks[0].bus, DiskBus::Sata);
    assert_eq!(
        disks[0].source.as_deref(),
        Some("/var/lib/libvirt/images/win11.qcow2")
    );
    assert_eq!(disks[1].device, DiskDevice::Cdrom);
    assert_eq!(disks[1].source.as_deref(), Some("/isos/Win11_24H2.iso"));

    let nics = dom.interfaces();
    assert_eq!(nics.len(), 1);
    assert_eq!(nics[0].source, NetSource::Network("default".into()));
    assert_eq!(nics[0].model.as_deref(), Some("e1000e"));
    // Guest agent channel and a console we can open.
    assert!(xml.contains("org.qemu.guest_agent.0"), "{xml}");
    assert!(xml.contains("<graphics type=\"vnc\""), "{xml}");
    // Boots the installer first.
    let cd = xml.find("<boot dev=\"cdrom\"").expect("cdrom boot");
    let hd = xml.find("<boot dev=\"hd\"").expect("hd boot");
    assert!(cd < hd);
}

#[test]
fn the_disk_is_created_in_the_pool() {
    let vm = win11();
    assert_eq!(
        vm.volumes(),
        [NewVolume {
            pool: "default".into(),
            name: "win11.qcow2".into(),
            capacity: 64 * 1024 * 1024 * 1024,
            format: "qcow2".into(),
            source: None,
        }]
    );
    let mut diskless = win11();
    diskless.disk_gib = 0;
    assert!(diskless.volumes().is_empty());
    assert_eq!(Domain::parse(&diskless.to_xml()).unwrap().disks().len(), 1);
}

#[test]
fn linux_definition_uses_virtio() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps(), &[]);
    vm.storage = Some(pool());
    let xml = vm.to_xml();
    let dom = Domain::parse(&xml).unwrap();
    assert_eq!(dom.firmware(), Firmware::Uefi { secure_boot: false });
    assert!(!xml.contains("<tpm"), "{xml}");
    assert!(!xml.contains("<smm"), "{xml}");
    assert!(xml.contains("<clock offset=\"utc\""), "{xml}");
    assert_eq!(dom.disks()[0].bus, DiskBus::Virtio);
    assert_eq!(dom.disks()[0].target, "vda");
    assert_eq!(dom.interfaces()[0].model.as_deref(), Some("virtio"));
    assert!(xml.contains("<rng model=\"virtio\""), "{xml}");
    // No ISO: an empty drive is still there to insert one later.
    assert_eq!(dom.disks()[1].device, DiskDevice::Cdrom);
    assert_eq!(dom.disks()[1].source, None);
}

#[test]
fn a_host_without_ovmf_falls_back_to_bios() {
    let db = OsDb::builtin();
    let vm = NewVm::new(
        &db.profile("fedora41").unwrap(),
        &FirmwareCaps::unknown(),
        &[],
    );
    assert_eq!(vm.firmware, Firmware::Bios);
    // Windows 11 can't boot without UEFI: the wizard says so.
    let vm = NewVm::new(&db.profile("win11").unwrap(), &FirmwareCaps::unknown(), &[]);
    assert_eq!(vm.firmware, Firmware::Bios);
    assert!(vm.warnings().iter().any(|w| w.contains("UEFI")));
}

#[test]
fn secure_boot_needs_host_support() {
    let db = OsDb::builtin();
    let no_sb = FirmwareCaps {
        secure_boot: false,
        ..caps()
    };
    let vm = NewVm::new(&db.profile("win11").unwrap(), &no_sb, &[]);
    assert_eq!(vm.firmware, Firmware::Uefi { secure_boot: false });
    assert!(vm.tpm);
    assert!(vm.warnings().iter().any(|w| w.contains("Secure Boot")));
}

#[test]
fn validation() {
    let mut vm = win11();
    assert_eq!(vm.validate(&[]), Ok(()));
    assert_eq!(vm.validate(&["win11"]), Err(NewVmError::NameTaken));
    vm.name = "  ".into();
    assert_eq!(vm.validate(&[]), Err(NewVmError::NameEmpty));
    vm.name = "a/b".into();
    assert_eq!(vm.validate(&[]), Err(NewVmError::NameInvalid));
    let mut vm = win11();
    vm.storage = None;
    assert_eq!(vm.validate(&[]), Err(NewVmError::NoStorage));
    vm.disk_gib = 0;
    assert_eq!(vm.validate(&[]), Ok(()), "no disk needs no pool");
}

/// libvirt itself accepts what we generate.
#[cfg(feature = "libvirt")]
#[test]
fn libvirt_accepts_the_definition() {
    use vo_libvirt::Hypervisor;
    let mut hv = vo_libvirt::LibvirtHypervisor::open("test:///default").unwrap();
    for os in ["win11", "fedora41", "archlinux"] {
        let db = OsDb::builtin();
        let mut vm = NewVm::new(&db.profile(os).unwrap(), &caps(), &[]);
        vm.storage = Some(pool());
        vm.iso = Some("/isos/x.iso".into());
        hv.define_xml(&vm.to_xml())
            .unwrap_or_else(|e| panic!("{os}: {e}\n{}", vm.to_xml()));
        let stored = Domain::parse(&hv.domain_xml(&vm.name).unwrap()).unwrap();
        assert_eq!(stored.disks().len(), 2, "{os}");
    }
}

#[test]
fn booting_an_existing_disk_image() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps(), &[]);
    vm.storage = Some(pool());
    vm.existing_disk = Some("/vms/Fedora 41.vmdk".into());
    assert!(vm.volumes().is_empty(), "nothing to create");
    assert_eq!(vm.disk_path().as_deref(), Some("/vms/Fedora 41.vmdk"));
    let xml = vm.to_xml();
    let dom = Domain::parse(&xml).unwrap();
    assert_eq!(
        dom.disks()[0].source.as_deref(),
        Some("/vms/Fedora 41.vmdk")
    );
    assert!(xml.contains("type=\"vmdk\""), "{xml}");
    // Boots the disk; the CD drive stays, empty.
    assert!(!xml.contains("<boot dev=\"cdrom\""), "{xml}");
    assert_eq!(dom.disks()[1].source, None);
    // No pool needed.
    vm.storage = None;
    assert_eq!(vm.validate(&[]), Ok(()));
}

#[test]
fn a_host_without_kvm_gets_emulated_vms() {
    let xml = include_str!("fixtures/domcaps-ubuntu-tcg.xml");
    let caps = FirmwareCaps::from_domcaps_xml(xml).unwrap();
    assert!(!caps.kvm);
    assert!(caps.uefi);
    let db = OsDb::builtin();
    let vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps, &[]);
    assert_eq!(vm.domain_type, "qemu");
    let xml = vm.to_xml();
    assert!(xml.starts_with("<domain type=\"qemu\""));
    assert!(xml.contains("<cpu mode=\"maximum\""), "{xml}");
    assert!(vm.warnings().iter().any(|w| w.contains("KVM")));
    assert!(caps_with_kvm().kvm);
}

fn caps_with_kvm() -> FirmwareCaps {
    FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-arch-q35.xml")).unwrap()
}
