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
        machine: "pc-q35-10.1".into(),
        arch: "x86_64".into(),
        efi_code: Some("/usr/share/edk2/x64/OVMF_CODE.4m.fd".into()),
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
    // Guest agent channel and a console we can open: SPICE, with its
    // agent's channel on so clipboard and resizing work.
    assert!(xml.contains("org.qemu.guest_agent.0"), "{xml}");
    assert!(xml.contains("<graphics type=\"spice\""), "{xml}");
    assert!(dom.has_extra(vo_model::Extra::SpiceAgent), "{xml}");
    // The disk first: empty, it falls through to the installer; installed,
    // it boots without going back into setup.
    let cd = xml.find("<boot dev=\"cdrom\"").expect("cdrom boot");
    let hd = xml.find("<boot dev=\"hd\"").expect("hd boot");
    assert!(hd < cd);
    // Windows setup reboots several times and needs its disc throughout.
    assert_eq!(dom.install_media(), None);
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
            pool_dir: Some("/var/lib/libvirt/images".into()),
        }]
    );
    let mut diskless = win11();
    diskless.disk_gib = 0;
    assert!(diskless.volumes().is_empty());
    assert_eq!(Domain::parse(&diskless.to_xml()).unwrap().disks().len(), 1);
}

#[test]
fn new_vms_have_a_serial_console() {
    // As virt-manager makes them: VM > Serial Console has something to
    // open.
    let db = OsDb::builtin();
    for os in ["fedora41", "win11"] {
        let mut vm = NewVm::new(&db.profile(os).unwrap(), &caps(), &[]);
        vm.storage = Some(pool());
        let dom = Domain::parse(&vm.to_xml()).unwrap();
        assert_eq!(dom.serial_port(), Some(vo_model::SerialPort::Isa), "{os}");
    }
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
        // libvirt keeps virt-oxide's install mark.
        assert_eq!(stored.install_media().is_some(), os != "win11", "{os}");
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

fn bhyve_caps() -> FirmwareCaps {
    FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-bhyve.xml")).unwrap()
}

fn bhyve_pool() -> StorageChoice {
    StorageChoice {
        pool: "vms".into(),
        dir: "/vm-images/vms".into(),
    }
}

#[test]
fn bhyve_linux_definition() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &bhyve_caps(), &[]);
    vm.iso = Some("/vm-images/iso/Fedora.iso".into());
    vm.storage = Some(bhyve_pool());
    assert!(vm.warnings().is_empty(), "{:?}", vm.warnings());
    let xml = vm.to_xml();
    let dom = Domain::parse(&xml).unwrap();
    assert!(xml.starts_with("<domain type=\"bhyve\">"), "{xml}");
    assert_eq!(dom.machine(), None, "bhyve has no machine types");
    assert_eq!(dom.firmware(), Firmware::Uefi { secure_boot: false });
    // bhyve reads raw images only.
    assert_eq!(
        vm.volumes(),
        vec![NewVolume {
            pool: "vms".into(),
            name: "fedora41.img".into(),
            capacity: 20 * 1024 * 1024 * 1024,
            format: "raw".into(),
            source: None,
            pool_dir: Some("/vm-images/vms".into()),
        }]
    );
    let disks = dom.disks();
    assert_eq!(
        disks[0].source.as_deref(),
        Some("/vm-images/vms/fedora41.img")
    );
    assert_eq!(disks[0].bus, DiskBus::Virtio);
    assert_eq!(disks[1].device, DiskDevice::Cdrom);
    assert_eq!(disks[1].bus, DiskBus::Sata);
    assert!(xml.contains("type=\"raw\""), "{xml}");
    // The USB tablet needs its controller spelled out, and the console is
    // bhyve's UEFI framebuffer over VNC.
    assert!(
        xml.contains("<controller type=\"usb\" model=\"nec-xhci\""),
        "{xml}"
    );
    assert!(xml.contains("<input type=\"tablet\" bus=\"usb\""), "{xml}");
    assert!(xml.contains("<model type=\"gop\""), "{xml}");
    assert!(xml.contains("<graphics type=\"vnc\""), "{xml}");
    assert_eq!(dom.interfaces()[0].model.as_deref(), Some("virtio"));
    // Nothing the bhyve driver rejects or silently drops.
    for qemu_only in [
        "qemu-xhci",
        "guest_agent",
        "<cpu",
        "<sound",
        "<tpm",
        "<pm>",
        "memballoon",
        "<timer",
        "machine=",
    ] {
        assert!(!xml.contains(qemu_only), "{qemu_only} in {xml}");
    }
}

#[test]
fn bhyve_windows_11_has_no_tpm_and_says_so() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("win11").unwrap(), &bhyve_caps(), &[]);
    vm.storage = Some(bhyve_pool());
    assert!(!vm.tpm);
    let warnings = vm.warnings().join("\n");
    assert!(warnings.contains("TPM"), "{warnings}");
    assert!(warnings.contains("Secure Boot"), "{warnings}");
    let xml = vm.to_xml();
    assert!(!xml.contains("<tpm"), "{xml}");
    assert!(!xml.contains("<hyperv"), "{xml}");
    assert!(
        !xml.contains("e1000e"),
        "bhyve emulates e1000, not e1000e: {xml}"
    );
    let dom = Domain::parse(&xml).unwrap();
    assert_eq!(dom.interfaces()[0].model.as_deref(), Some("e1000"));
    assert!(xml.contains("<clock offset=\"localtime\""), "{xml}");
}

#[test]
fn bhyve_refuses_to_boot_qcow2_in_place() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &bhyve_caps(), &[]);
    vm.existing_disk = Some("/vm-images/old.qcow2".into());
    assert!(
        vm.warnings().iter().any(|w| w.contains("raw")),
        "{:?}",
        vm.warnings()
    );
    vm.existing_disk = Some("/dev/zvol/vm-images/old".into());
    assert!(vm.warnings().is_empty(), "{:?}", vm.warnings());
    // bhyve can't have an empty CD/DVD drive, so there is none without an ISO.
    let dom = Domain::parse(&vm.to_xml()).unwrap();
    assert!(dom.disks().iter().all(|d| d.device == DiskDevice::Disk));
    assert!(
        vm.to_xml()
            .contains("<backend model=\"random\">/dev/random<")
    );
}

#[test]
fn a_raw_disk_is_an_img_file_in_raw_format() {
    let mut vm = win11();
    vm.disk_format = vo_core::new_vm::DiskFormat::Raw;
    let v = &vm.volumes()[0];
    assert_eq!((v.name.as_str(), v.format.as_str()), ("win11.img", "raw"));
    let xml = vm.to_xml();
    assert!(
        xml.contains("<driver name=\"qemu\" type=\"raw\" />\n      <source file=\"/var/lib/libvirt/images/win11.img\""),
        "{xml}"
    );
}

#[test]
fn a_scsi_disk_gets_a_virtio_scsi_controller() {
    let mut vm = win11();
    vm.disk_bus = DiskBus::Scsi;
    let xml = vm.to_xml();
    let dom = Domain::parse(&xml).unwrap();
    assert_eq!(dom.disks()[0].bus, DiskBus::Scsi);
    assert!(
        xml.contains("<controller type=\"scsi\" model=\"virtio-scsi\" />"),
        "{xml}"
    );
    // Other buses don't need one.
    assert!(!win11().to_xml().contains("virtio-scsi"));
}

#[test]
fn no_network_means_no_adapter() {
    let mut vm = win11();
    vm.network = None;
    assert!(Domain::parse(&vm.to_xml()).unwrap().interfaces().is_empty());
    vm.network = Some(NetSource::Bridge("br0".into()));
    let dom = Domain::parse(&vm.to_xml()).unwrap();
    assert_eq!(dom.interfaces()[0].source, NetSource::Bridge("br0".into()));
}

#[test]
fn a_linux_install_ejects_its_disc_on_the_first_shutdown() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps(), &[]);
    vm.storage = Some(pool());
    vm.iso = Some("/isos/Fedora.iso".into());
    let dom = Domain::parse(&vm.to_xml()).unwrap();
    let cd = dom
        .disks()
        .into_iter()
        .find(|d| d.device == DiskDevice::Cdrom)
        .unwrap();
    assert_eq!(dom.install_media().as_deref(), Some(cd.target.as_str()));
    // Nothing to eject without a disc.
    vm.iso = None;
    assert_eq!(Domain::parse(&vm.to_xml()).unwrap().install_media(), None);
}

/// XP, 2000, NT and 9x have no SATA (AHCI) driver, and q35 has no IDE, so
/// they get the i440fx `pc` machine with IDE disks and BIOS, as
/// virt-manager gives them.
#[test]
fn old_windows_gets_the_pc_machine_with_ide() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/osinfo");
    let db = OsDb::load_dir(&dir).unwrap();
    for id in ["winxp", "win2k", "win2k3", "winnt4.0", "win98", "win95"] {
        let p = db.profile(id).unwrap();
        assert!(p.legacy_pc, "{id}");
        assert_eq!(p.disk_bus, DiskBus::Ide, "{id}");
        let mut vm = NewVm::new(&p, &caps(), &[]);
        vm.iso = Some("/isos/old.iso".into());
        vm.storage = Some(pool());
        let xml = vm.to_xml();
        let dom = Domain::parse(&xml).unwrap();
        assert_eq!(dom.machine(), Some("pc"), "{id}");
        assert_eq!(dom.firmware(), Firmware::Bios, "{id}");
        // Hard disks and CD drives on IDE; DOS and 9x also get a floppy
        // drive, which can only be on the floppy controller.
        assert!(
            dom.disks().iter().all(|d| d.bus == DiskBus::Ide
                || (d.device == vo_model::DiskDevice::Floppy && d.bus == DiskBus::Fdc)),
            "{id}: {xml}"
        );
        assert!(
            dom.disks().iter().any(|d| d.bus == DiskBus::Ide),
            "{id}: {xml}"
        );
        assert!(
            xml.contains("piix3-uhci"),
            "USB 1 for the tablet, {id}: {xml}"
        );
        assert!(!xml.contains("qemu-xhci"), "{id}");
    }
    // Vista and later have AHCI: they stay on q35.
    for id in ["win2k12", "win11"] {
        let p = db.profile(id).unwrap();
        assert!(!p.legacy_pc, "{id}");
        assert_eq!(NewVm::new(&p, &caps(), &[]).machine, "pc-q35-10.1", "{id}");
    }
}

/// Ubuntu's QEMU has no SPICE unless qemu-system-modules-spice is
/// installed, and libvirt refuses a SPICE VM there ("spice graphics are
/// not supported with this QEMU"). Such a host gets a VNC console.
#[test]
fn a_host_without_spice_gets_a_vnc_console() {
    let caps =
        FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-ubuntu-tcg.xml")).unwrap();
    assert!(!caps.spice);
    let vm = NewVm::new(&OsDb::builtin().profile("fedora41").unwrap(), &caps, &[]);
    let xml = vm.to_xml();
    assert!(xml.contains("<graphics type=\"vnc\""), "{xml}");
    assert!(!xml.contains("spice"), "no SPICE channel or display: {xml}");

    assert!(caps_with_kvm().spice, "the Arch host has SPICE");
    let xml = NewVm::new(
        &OsDb::builtin().profile("fedora41").unwrap(),
        &caps_with_kvm(),
        &[],
    )
    .to_xml();
    assert!(xml.contains("<graphics type=\"spice\""), "{xml}");
}

/// ZFS and LVM pools hold raw volumes that are block devices: no qcow2,
/// no `.qcow2` in the name, and not attached as a file.
#[test]
fn a_new_disk_on_zfs_or_lvm_is_a_raw_block_device() {
    for dir in ["/dev/zvol/tank0/vms", "/dev/vg0"] {
        let mut vm = win11();
        vm.storage = Some(StorageChoice {
            pool: "tank".into(),
            dir: dir.into(),
        });
        // Even if qcow2 was picked for another pool before.
        vm.disk_format = vo_core::new_vm::DiskFormat::Qcow2;
        let v = &vm.volumes()[0];
        assert_eq!((v.name.as_str(), v.format.as_str()), ("win11", "raw"));
        let xml = vm.to_xml();
        assert!(
            xml.contains("<disk type=\"block\" device=\"disk\""),
            "{xml}"
        );
        assert!(
            xml.contains(&format!("<source dev=\"{dir}/win11\"")),
            "{xml}"
        );
        assert!(!xml.contains("qcow2"), "{xml}");
    }
}

/// Debian 13's qemu-system-arm with qemu-efi-aarch64 (emulated: the test
/// host is x86), asked the way an aarch64 host is.
fn aarch64_caps() -> FirmwareCaps {
    FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-debian-aarch64-tcg.xml")).unwrap()
}

#[test]
fn an_aarch64_host_makes_arm_vms_that_boot_uefi() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &aarch64_caps(), &[]);
    vm.iso = Some("/isos/Fedora-aarch64.iso".into());
    vm.storage = Some(pool());
    let xml = vm.to_xml();
    let dom = Domain::parse(&xml).unwrap();
    assert!(xml.contains("<type arch=\"aarch64\""), "{xml}");
    assert_eq!(dom.machine(), Some("virt-10.0"));
    assert_eq!(dom.firmware(), Firmware::Uefi { secure_boot: false });
    // AAVMF draws only on virtio-gpu, and virt has no PS/2 keyboard.
    assert!(xml.contains("<model type=\"virtio\""), "{xml}");
    assert!(
        xml.contains("<input type=\"keyboard\" bus=\"usb\""),
        "{xml}"
    );
    // Nothing x86.
    for x86 in [
        "<apic",
        "name=\"pit\"",
        "name=\"hpet\"",
        "isa-serial",
        "<smm",
    ] {
        assert!(!xml.contains(x86), "{x86} in {xml}");
    }
    assert_eq!(dom.serial_port(), Some(vo_model::SerialPort::System));
    assert!(
        vm.warnings().iter().all(|w| !w.contains("UEFI")),
        "{:?}",
        vm.warnings()
    );
}

/// A SATA disc didn't boot under AAVMF on an aarch64 host, so an ARM VM's CD/DVD drive is on SCSI, with a virtio-scsi controller.
#[test]
fn an_aarch64_vm_has_its_cd_dvd_drive_on_scsi() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &aarch64_caps(), &[]);
    vm.iso = Some("/isos/Fedora-aarch64.iso".into());
    vm.storage = Some(pool());
    assert_ne!(vm.disk_bus, DiskBus::Scsi);
    let xml = vm.to_xml();
    let dom = Domain::parse(&xml).unwrap();
    let cd = dom
        .disks()
        .into_iter()
        .find(|d| d.device == vo_model::DiskDevice::Cdrom)
        .expect("a CD/DVD drive");
    assert_eq!(cd.bus, DiskBus::Scsi);
    assert!(cd.target.starts_with("sd"), "{}", cd.target);
    assert!(
        xml.contains("<controller type=\"scsi\" model=\"virtio-scsi\" />"),
        "{xml}"
    );
    // x86 keeps SATA.
    let mut x86 = NewVm::new(&db.profile("fedora41").unwrap(), &caps(), &[]);
    x86.iso = Some("/isos/Fedora.iso".into());
    assert_eq!(x86.cd_bus(), DiskBus::Sata);
    assert!(!x86.to_xml().contains("virtio-scsi"));
}

#[test]
fn windows_on_an_aarch64_host_has_secure_boot_a_tis_tpm_and_no_hyper_v() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("win11").unwrap(), &aarch64_caps(), &[]);
    vm.storage = Some(pool());
    let xml = vm.to_xml();
    // QEMU won't start an ARM VM with Hyper-V enlightenments, and has
    // the CRB TPM on x86 only.
    assert!(!xml.contains("hyperv"), "{xml}");
    assert!(xml.contains("<tpm model=\"tpm-tis\">"), "{xml}");
    // Debian's AAVMF has a Microsoft-keys build; SMM is x86's.
    assert_eq!(
        Domain::parse(&xml).unwrap().firmware(),
        Firmware::Uefi { secure_boot: true }
    );
    assert!(!xml.contains("<smm"), "{xml}");
    assert!(
        vm.warnings().iter().all(|w| !w.contains("Secure Boot")),
        "{:?}",
        vm.warnings()
    );
}

#[test]
fn an_aarch64_host_without_firmware_says_which_package_to_install() {
    let caps = FirmwareCaps {
        uefi: false,
        efi_code: None,
        efi_vars_template: None,
        ..aarch64_caps()
    };
    let db = OsDb::builtin();
    let vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps, &[]);
    assert_eq!(vm.firmware, Firmware::Uefi { secure_boot: false });
    assert!(
        vm.warnings().iter().any(|w| w.contains("edk2-aarch64")),
        "{:?}",
        vm.warnings()
    );
}

/// Emulated (no KVM), an aarch64 VM gets a named CPU: Ubuntu 26.04's AAVMF
/// hangs on QEMU's `max`. Under KVM it's the host's own.
#[test]
fn an_emulated_aarch64_vm_gets_a_cpu_its_firmware_boots_on() {
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &aarch64_caps(), &[]);
    assert_eq!(vm.domain_type, "qemu");
    let xml = vm.to_xml();
    assert!(xml.contains(">neoverse-n1</model>"), "{xml}");
    assert!(!xml.contains("mode=\"maximum\""), "{xml}");
    vm.kvm_available = true;
    vm.set_kvm(true);
    assert!(vm.to_xml().contains("host-passthrough"));
    // A QEMU without it gets everything it can emulate.
    let caps = FirmwareCaps {
        cpu_models: Vec::new(),
        passthrough_migratable: true,
        ..aarch64_caps()
    };
    let vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps, &[]);
    assert!(vm.to_xml().contains("mode=\"maximum\""));
}

/// What Will's Fedora Asahi laptop (aarch64, KVM) reports for the host's
/// own CPU: QEMU has no `migratable` switch on ARM, and libvirt refuses a
/// definition that sets it ("Migratable attribute for host-passthrough CPU
/// is not supported by this QEMU binary").
const AARCH64_KVM_CPU: &str = "<domainCapabilities><domain>kvm</domain>\
     <machine>virt-11.1</machine><arch>aarch64</arch>\
     <cpu><mode name='host-passthrough' supported='yes'>\
     <enum name='hostPassthroughMigratable'><value>off</value></enum>\
     </mode></cpu></domainCapabilities>";

#[test]
fn an_aarch64_kvm_host_gets_its_own_cpu_without_migratable() {
    let caps = FirmwareCaps::from_domcaps_xml(AARCH64_KVM_CPU).unwrap();
    assert!(!caps.passthrough_migratable);
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps, &[]);
    vm.storage = Some(pool());
    let xml = vm.to_xml();
    assert!(xml.contains("mode=\"host-passthrough\""), "{xml}");
    assert!(!xml.contains("migratable"), "{xml}");
}

#[test]
fn an_x86_kvm_host_keeps_migratable_on() {
    let caps = FirmwareCaps::from_domcaps_xml(
        "<domainCapabilities><domain>kvm</domain><machine>pc-q35-10.0</machine>\
         <arch>x86_64</arch><cpu><mode name='host-passthrough' supported='yes'>\
         <enum name='hostPassthroughMigratable'><value>on</value><value>off</value></enum>\
         </mode></cpu></domainCapabilities>",
    )
    .unwrap();
    assert!(caps.passthrough_migratable);
    let db = OsDb::builtin();
    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps, &[]);
    vm.storage = Some(pool());
    assert!(vm.to_xml().contains("migratable=\"on\""), "{}", vm.to_xml());
}
