//! DOS, Windows 3.x and Windows 9x: Will asked for them to run the best
//! way QEMU can, which is emulated (TCG) on a PC of their time, with the
//! choice of KVM, architecture and CPU kept for the wizard's Advanced.

use vo_core::firmware::FirmwareCaps;
use vo_core::new_vm::{NewVm, StorageChoice, is_floppy_image};
use vo_core::osinfo::{OsDb, RetroPc};
use vo_model::{DiskBus, DiskDevice, Domain, Firmware};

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

fn db() -> OsDb {
    OsDb::load_dir(
        &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/osinfo-db"),
    )
    .unwrap()
}

fn new_vm(id: &str) -> NewVm {
    let p = db().profile(id).unwrap_or_else(|| panic!("{id} in the db"));
    let mut vm = NewVm::new(&p, &caps(), &[]);
    vm.iso = Some("/isos/installer.iso".into());
    vm.storage = Some(StorageChoice {
        pool: "default".into(),
        dir: "/var/lib/libvirt/images".into(),
    });
    vm
}

const RETRO: [(&str, RetroPc); 7] = [
    ("msdos6.22", RetroPc::Dos),
    ("freedos1.3", RetroPc::Dos),
    ("win3.1", RetroPc::Win16),
    ("win1.0", RetroPc::Win16),
    ("win95", RetroPc::Win95),
    ("win98", RetroPc::Win98),
    ("winme", RetroPc::Win98),
];

#[test]
fn dos_and_windows_9x_run_emulated_on_a_pc_of_their_time() {
    for (id, era) in RETRO {
        let vm = new_vm(id);
        assert_eq!(vm.os.retro, Some(era), "{id}");
        // Emulated though this host has KVM.
        assert!(vm.kvm_available, "{id}");
        assert_eq!(vm.domain_type, "qemu", "{id}");
        assert_eq!(vm.vcpus, 1, "{id}");
        assert_eq!(vm.firmware, Firmware::Bios, "{id}");
        let xml = vm.to_xml();
        let dom = Domain::parse(&xml).unwrap();
        assert_eq!(dom.machine(), Some("pc"), "{id}");
        assert!(
            xml.contains(&format!(
                "<model fallback=\"forbid\">{}</model>",
                era.cpu_model()
            )),
            "{id}: a {} CPU\n{xml}",
            era.cpu_model()
        );
        assert!(xml.contains("mode=\"custom\""), "{id}");
        assert!(!xml.contains("host-passthrough"), "{id}");
        assert!(xml.contains("<sound model=\"sb16\""), "{id}");
        assert!(xml.contains("<sound model=\"pcspk\""), "{id}");
        assert!(!xml.contains("type=\"tablet\""), "{id}: no tablet");
        assert!(!xml.contains("virtio"), "{id}: nothing virtio\n{xml}");
        assert!(xml.contains("<memballoon model=\"none\""), "{id}");
        assert!(xml.contains("piix3-uhci"), "{id}: the chipset's own USB 1");
        assert!(dom.disks().iter().all(|d| d.bus != DiskBus::Sata), "{id}");
        let floppy = dom
            .disks()
            .into_iter()
            .find(|d| d.device == DiskDevice::Floppy)
            .unwrap_or_else(|| panic!("{id}: a floppy drive"));
        assert_eq!(floppy.bus, DiskBus::Fdc);
        assert_eq!(floppy.source, None);
        let fd = xml.find("<boot dev=\"fd\"").expect("boots from floppy");
        let hd = xml.find("<boot dev=\"hd\"").unwrap();
        assert!(fd < hd, "{id}: floppy first, as a PC of the time");
        assert_eq!(xml.contains("<acpi"), era.acpi(), "{id}: ACPI");
        assert!(vm.warnings().is_empty(), "{id}: {:?}", vm.warnings());
    }
}

#[test]
fn windows_9x_gets_the_drivers_it_ships_with() {
    for id in ["win95", "win98", "winme"] {
        let xml = new_vm(id).to_xml();
        assert!(xml.contains("<model type=\"cirrus\""), "{id}");
        assert!(xml.contains("<model type=\"pcnet\""), "{id}");
    }
    for id in ["msdos6.22", "win3.1"] {
        let xml = new_vm(id).to_xml();
        assert!(xml.contains("<model type=\"vga\""), "{id}");
        assert!(xml.contains("<model type=\"ne2k_pci\""), "{id}");
    }
    // Windows 98 has ACPI; 95 and DOS power off over APM.
    assert!(new_vm("win98").to_xml().contains("<acpi"));
    assert!(!new_vm("win95").to_xml().contains("<acpi"));
}

#[test]
fn period_pcs_get_sizes_they_can_use() {
    let dos = new_vm("msdos6.22");
    assert_eq!((dos.memory_mib, dos.disk_gib), (64, 2), "FAT16");
    let w95 = new_vm("win95");
    assert_eq!((w95.memory_mib, w95.disk_gib), (128, 2));
    let w98 = new_vm("win98");
    assert_eq!((w98.memory_mib, w98.disk_gib), (256, 8));
}

#[test]
fn kvm_can_still_be_picked_and_windows_9x_is_warned() {
    let mut vm = new_vm("win98");
    vm.set_kvm(true);
    assert_eq!(vm.domain_type, "kvm");
    let xml = vm.to_xml();
    assert!(xml.starts_with("<domain type=\"kvm\""));
    assert!(xml.contains("pentium3"), "keeps its CPU model under KVM");
    assert!(
        vm.warnings()
            .iter()
            .any(|w| w.contains("Windows protection error")),
        "{:?}",
        vm.warnings()
    );
    vm.set_kvm(false);
    assert_eq!(vm.domain_type, "qemu");
    assert!(vm.warnings().is_empty());
    // DOS under KVM is fine.
    let mut dos = new_vm("msdos6.22");
    dos.set_kvm(true);
    assert!(dos.warnings().is_empty());
    // No KVM to pick on a host without it.
    let mut no_kvm = caps();
    no_kvm.kvm = false;
    let mut vm = NewVm::new(&db().profile("win98").unwrap(), &no_kvm, &[]);
    vm.set_kvm(true);
    assert_eq!(vm.domain_type, "qemu");
    assert!(!vm.kvm_available);
    assert!(vm.warnings().is_empty(), "emulated is what it wants");
}

#[test]
fn modern_guests_keep_kvm_and_can_be_emulated_by_choice() {
    let mut vm = new_vm("win11");
    assert_eq!(vm.domain_type, "kvm");
    assert_eq!(vm.cpu_model, None);
    let xml = vm.to_xml();
    assert!(xml.contains("host-passthrough"));
    assert!(xml.contains("type=\"tablet\""));
    assert!(xml.contains("<sound model=\"ich9\""));
    assert!(!xml.contains("floppy"));
    assert!(!xml.contains("<boot dev=\"fd\""));
    assert!(vm.warnings().is_empty());
    vm.set_kvm(false);
    assert!(vm.to_xml().contains("<cpu mode=\"maximum\""));
    assert!(
        vm.warnings().iter().any(|w| w.contains("very slow")),
        "{:?}",
        vm.warnings()
    );
}

#[test]
fn windows_9x_is_cautioned_past_the_memory_it_can_start_with() {
    let mut vm = new_vm("win98");
    vm.memory_mib = 512;
    assert!(vm.warnings().is_empty());
    vm.memory_mib = 1024;
    assert!(
        vm.warnings().iter().any(|w| w.contains("512 MiB")),
        "{:?}",
        vm.warnings()
    );
    let mut vm = new_vm("win95");
    vm.memory_mib = 512;
    assert!(vm.warnings().iter().any(|w| w.contains("480 MiB")));
}

#[test]
fn a_32_bit_pc_and_any_cpu_model_can_be_picked() {
    let mut vm = new_vm("win95");
    vm.arch = "i686".into();
    vm.cpu_model = Some("486".into());
    let xml = vm.to_xml();
    assert!(xml.contains("<type arch=\"i686\" machine=\"pc\">"), "{xml}");
    assert!(xml.contains(">486</model>"));
    assert_eq!(
        vm.processor_summary(),
        "1 · 486 · 32-bit PC · emulated (TCG)"
    );
    vm.cpu_model = None;
    assert!(vm.to_xml().contains("<cpu mode=\"maximum\""));
}

#[test]
fn a_boot_floppy_goes_in_the_floppy_drive() {
    let mut vm = new_vm("msdos6.22");
    vm.iso = None;
    vm.floppy = Some("/isos/dos622-disk1.img".into());
    let dom = Domain::parse(&vm.to_xml()).unwrap();
    let fd = dom
        .disks()
        .into_iter()
        .find(|d| d.device == DiskDevice::Floppy)
        .unwrap();
    assert_eq!(fd.source.as_deref(), Some("/isos/dos622-disk1.img"));
    assert!(is_floppy_image("/a/DISK1.IMA", false));
    assert!(is_floppy_image("/a/boot.vfd", false));
    assert!(is_floppy_image("/a/boot.img", true));
    assert!(
        !is_floppy_image("/a/disk.img", false),
        "a raw disk elsewhere"
    );
    assert!(!is_floppy_image("/a/win98.iso", true));
}

/// RHEL's QEMU has no Sound Blaster, Cirrus or PCnet: the VM gets what
/// that QEMU has instead of one it can't start.
#[test]
fn a_qemu_without_period_devices_gets_ones_it_has() {
    let help = "Network devices:\nname \"e1000\", bus PCI\nname \"rtl8139\", bus PCI\n\n\
        Sound devices:\nname \"AC97\", bus PCI, alias \"ac97\"\nname \"ich9-intel-hda\", bus PCI\n\n\
        Display devices:\nname \"VGA\", bus PCI\nname \"virtio-vga\", bus PCI\n";
    let devices = vo_core::nic::parse_device_names(help);
    assert!(devices.contains(&"ac97".to_owned()));
    assert!(devices.contains(&"vga".to_owned()));
    let mut vm = new_vm("win98");
    vm.fit_to_qemu(&devices);
    assert_eq!(vm.video, "vga");
    assert_eq!(vm.sounds, ["ac97"]);
    assert_eq!(vm.nic_model, "rtl8139");
    // A full QEMU keeps the period devices.
    let full = "name \"cirrus-vga\", bus PCI\nname \"sb16\", bus ISA\nname \"pcnet\", bus PCI\n";
    let mut vm = new_vm("win98");
    vm.fit_to_qemu(&vo_core::nic::parse_device_names(full));
    assert_eq!(vm.video, "cirrus");
    assert_eq!(vm.sounds, ["sb16", "pcspk"]);
    assert_eq!(vm.nic_model, "pcnet");
    // Unknown: unchanged.
    let mut vm = new_vm("win98");
    vm.fit_to_qemu(&[]);
    assert_eq!(vm.video, "cirrus");
}

#[test]
fn bhyve_says_it_cant_boot_dos() {
    let caps = FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-bhyve.xml")).unwrap();
    let vm = NewVm::new(&db().profile("win98").unwrap(), &caps, &[]);
    assert_eq!(vm.domain_type, "bhyve");
    assert!(
        vm.warnings().iter().any(|w| w.contains("needs a PC BIOS")),
        "{:?}",
        vm.warnings()
    );
}

#[test]
fn the_builtin_database_knows_dos_and_windows_9x() {
    let db = OsDb::builtin();
    for (id, era) in [
        ("freedos1.3", RetroPc::Dos),
        ("msdos6.22", RetroPc::Dos),
        ("win3.1", RetroPc::Win16),
        ("win95", RetroPc::Win95),
        ("win98", RetroPc::Win98),
        ("winme", RetroPc::Win98),
    ] {
        assert_eq!(db.profile(id).unwrap().retro, Some(era), "{id}");
    }
}

#[test]
fn an_aarch64_host_makes_an_ordinary_uefi_vm_for_a_period_pc_os() {
    let caps =
        FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-debian-aarch64-tcg.xml"))
            .unwrap();
    let p = db().profile("win98").unwrap();
    let vm = NewVm::new(&p, &caps, &[]);
    assert_eq!(vm.retro(), None, "period PCs are x86");
    assert_eq!(vm.arch, "aarch64");
    assert_ne!(vm.machine, "pc", "the virt machine, not an i440fx PC");
    assert_eq!(vm.firmware, vo_model::Firmware::Uefi { secure_boot: false });
    assert_ne!(vm.disk_bus, vo_model::DiskBus::Ide, "virt has no IDE");
}
