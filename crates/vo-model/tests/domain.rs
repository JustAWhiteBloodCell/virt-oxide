use vo_model::{DiskBus, DiskDevice, Domain, Firmware, ModelError};

const ARCH_BIOS: &str = include_str!("fixtures/arch-gpu-bios.xml");
const WIN11_UEFI: &str = include_str!("fixtures/win11-uefi.xml");
const LEGACY_LOADER: &str = include_str!("fixtures/legacy-loader-uefi.xml");

#[test]
fn reads_identity_and_resources() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    assert_eq!(d.name(), "arch-gpu");
    assert_eq!(d.uuid(), Some("4b1e0c52-7d1a-4f0e-9a51-2c6f0d9b9c2a"));
    assert_eq!(
        d.description(),
        Some("Arch with a passed-through RX 7800 XT")
    );
    assert_eq!(d.memory_kib(), 16 * 1024 * 1024);
    assert_eq!(d.vcpus(), 8);
}

#[test]
fn memory_units_are_normalised_to_kib() {
    let win = Domain::parse(WIN11_UEFI).unwrap();
    assert_eq!(win.memory_kib(), 8 * 1024 * 1024);
    // No unit attribute means KiB.
    let fed = Domain::parse(LEGACY_LOADER).unwrap();
    assert_eq!(fed.memory_kib(), 4 * 1024 * 1024);
}

#[test]
fn reads_machine_type() {
    assert_eq!(
        Domain::parse(ARCH_BIOS).unwrap().machine(),
        Some("pc-i440fx-10.1")
    );
    assert_eq!(
        Domain::parse(WIN11_UEFI).unwrap().machine(),
        Some("pc-q35-10.1")
    );
}

#[test]
fn detects_firmware_in_all_three_spellings() {
    assert_eq!(Domain::parse(ARCH_BIOS).unwrap().firmware(), Firmware::Bios);
    assert_eq!(
        Domain::parse(WIN11_UEFI).unwrap().firmware(),
        Firmware::Uefi { secure_boot: true }
    );
    // Older guests carry an explicit pflash loader instead of firmware='efi'.
    assert_eq!(
        Domain::parse(LEGACY_LOADER).unwrap().firmware(),
        Firmware::Uefi { secure_boot: false }
    );
}

#[test]
fn lists_disks_with_device_and_bus() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let disks = d.disks();
    assert_eq!(disks.len(), 2);
    assert_eq!(disks[0].device, DiskDevice::Disk);
    assert_eq!(disks[0].bus, DiskBus::Virtio);
    assert_eq!(disks[0].target, "vda");
    assert_eq!(
        disks[0].source.as_deref(),
        Some("/var/lib/libvirt/images/arch-gpu.qcow2")
    );
    assert_eq!(disks[1].device, DiskDevice::Cdrom);
    assert_eq!(disks[1].bus, DiskBus::Ide);
    assert_eq!(disks[1].target, "hdc");
}

#[test]
fn round_trip_keeps_everything_we_do_not_model() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let again = Domain::parse(&d.to_xml()).unwrap();
    assert_eq!(d, again);
    let xml = again.to_xml();
    assert!(xml.contains("name=opt/custom,string=keep-me"), "{xml}");
    assert!(xml.contains("host-passthrough"), "{xml}");
    assert!(
        xml.contains("http://libvirt.org/schemas/domain/qemu/1.0"),
        "{xml}"
    );
}

#[test]
fn setters_change_only_their_target() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    d.set_machine("pc-q35-10.1");
    d.set_disk_bus("hdc", DiskBus::Sata).unwrap();
    assert_eq!(d.machine(), Some("pc-q35-10.1"));
    let disks = d.disks();
    assert_eq!(disks[1].bus, DiskBus::Sata);
    assert_eq!(
        disks[1].target, "sdc",
        "target renamed to the new bus prefix"
    );
    assert_eq!(disks[0].bus, DiskBus::Virtio);
    assert!(d.to_xml().contains("keep-me"));
}

#[test]
fn set_firmware_uses_libvirt_autoselection() {
    let mut d = Domain::parse(LEGACY_LOADER).unwrap();
    d.set_firmware(Firmware::Uefi { secure_boot: true });
    assert_eq!(d.firmware(), Firmware::Uefi { secure_boot: true });
    let xml = d.to_xml();
    assert!(xml.contains("firmware=\"efi\""), "{xml}");
    assert!(
        !xml.contains("OVMF_CODE.fd"),
        "hard-coded loader removed: {xml}"
    );
    assert!(!xml.contains("<nvram"), "stale nvram path removed: {xml}");

    d.set_firmware(Firmware::Bios);
    assert_eq!(d.firmware(), Firmware::Bios);
    assert!(!d.to_xml().contains("efi"));
}

/// libvirt 12 takes a stateless image (Ubuntu's AMD SEV build,
/// OVMF.amdsev.fd, which sorts first) for UEFI without Secure Boot unless
/// asked for flash firmware that keeps its variables. AppArmor then
/// refuses the VM. QEMU VMs ask for that; bhyve has its own firmware.
#[test]
fn uefi_asks_for_flash_firmware_that_keeps_its_variables() {
    for secure_boot in [false, true] {
        let mut d = Domain::parse(LEGACY_LOADER).unwrap();
        d.set_firmware(Firmware::Uefi { secure_boot });
        let xml = d.to_xml();
        assert!(
            xml.contains("<loader type=\"pflash\" stateless=\"no\" />")
                || xml.contains("<loader type=\"pflash\" stateless=\"no\"/>"),
            "{xml}"
        );
        assert_eq!(d.firmware(), Firmware::Uefi { secure_boot });
        d.set_firmware(Firmware::Bios);
        assert!(!d.to_xml().contains("<loader"), "{}", d.to_xml());
    }
    let mut bhyve =
        Domain::parse("<domain type='bhyve'><name>b</name><os><type>hvm</type></os></domain>")
            .unwrap();
    bhyve.set_firmware(Firmware::Uefi { secure_boot: false });
    assert!(!bhyve.to_xml().contains("<loader"), "{}", bhyve.to_xml());
}

#[test]
fn rejects_non_domain_xml() {
    assert!(matches!(
        Domain::parse("<network/>"),
        Err(ModelError::NotADomain(_))
    ));
    assert!(matches!(Domain::parse("<domain"), Err(ModelError::Xml(_))));
    assert!(matches!(
        Domain::parse("<domain/>"),
        Err(ModelError::Missing("name"))
    ));
}

#[test]
fn lists_pci_passthrough_devices() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    assert_eq!(
        d.pci_hostdevs(),
        vec!["0000:03:00.0".to_owned(), "0000:03:00.1".to_owned()]
    );
    assert!(Domain::parse(WIN11_UEFI).unwrap().pci_hostdevs().is_empty());
}

#[test]
fn set_memory_updates_memory_and_current_memory_in_kib() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    d.set_memory_kib(8 * 1024 * 1024);
    assert_eq!(d.memory_kib(), 8 * 1024 * 1024);
    let xml = d.to_xml();
    assert!(
        xml.contains("<memory unit=\"KiB\">8388608</memory>"),
        "{xml}"
    );
    assert!(
        xml.contains("<currentMemory unit=\"KiB\">8388608</currentMemory>"),
        "{xml}"
    );
}

#[test]
fn set_memory_replaces_other_units_and_adds_missing_elements() {
    let mut d = Domain::parse(
        "<domain type='kvm'><name>x</name><memory unit='GiB'>2</memory><vcpu>1</vcpu></domain>",
    )
    .unwrap();
    d.set_memory_kib(4 * 1024 * 1024);
    assert_eq!(d.memory_kib(), 4 * 1024 * 1024);
    assert!(!d.to_xml().contains("GiB"));
}

#[test]
fn set_vcpus_keeps_placement_and_everything_else() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    let before = d.to_xml();
    d.set_vcpus(4);
    assert_eq!(d.vcpus(), 4);
    let after = d.to_xml();
    assert!(
        after.contains("<vcpu placement=\"static\">4</vcpu>"),
        "{after}"
    );
    // Only that one line changed.
    let changed: Vec<_> = before
        .lines()
        .zip(after.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(changed.len(), 1);
}

/// Will moved a Haiku disk from virtio to SATA and libvirt refused: the
/// disk became `sda`, which the installer CD already had.
#[test]
fn changing_a_disks_bus_gives_it_a_free_name_on_that_bus() {
    let xml = r#"<domain type="kvm"><name>default-haiku</name><devices>
      <disk type="file" device="disk"><source file="/i/haiku.qcow2"/>
        <target dev="vda" bus="virtio"/>
        <address type="pci" domain="0x0000" bus="0x04" slot="0x00" function="0x0"/></disk>
      <disk type="file" device="cdrom"><source file="/i/haiku.iso"/>
        <target dev="sda" bus="sata"/><readonly/></disk>
    </devices></domain>"#;
    let mut d = Domain::parse(xml).unwrap();
    d.set_disk_bus("vda", DiskBus::Sata).unwrap();
    let disks = d.disks();
    assert_eq!(disks[0].bus, DiskBus::Sata);
    assert_eq!(disks[0].target, "sdb", "sda belongs to the CD");
    assert_eq!(disks[1].target, "sda", "the CD keeps its name");
    let out = d.to_xml();
    assert!(
        !out.contains("type=\"pci\""),
        "the old PCI address is dropped: {out}"
    );

    // And back to virtio: its letter is free there, so it keeps it.
    d.set_disk_bus("sdb", DiskBus::Virtio).unwrap();
    assert_eq!(d.disks()[0].target, "vdb");
    assert_eq!(d.disks()[1].target, "sda");
}

/// The XML editor shows one device's XML and puts the edited text back in
/// its place, refusing text that isn't that kind of device.
#[test]
fn a_devices_xml_can_be_read_and_replaced() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    let cd = d.device_xml("disk", 1).unwrap();
    assert!(cd.starts_with("<disk"), "{cd}");
    assert!(cd.contains("hdc"), "{cd}");
    assert!(!cd.starts_with("<?xml"), "no declaration: {cd}");
    assert!(
        !cd.contains("xmlns"),
        "the domain's namespaces stay on it: {cd}"
    );
    assert!(
        d.to_xml()
            .contains("http://libvirt.org/schemas/domain/qemu/1.0"),
        "and the domain keeps them"
    );

    let edited = cd
        .replace("hdc", "sdc")
        .replace("bus=\"ide\"", "bus=\"sata\"");
    d.replace_device_xml("disk", 1, &edited).unwrap();
    assert_eq!(d.disks()[1].target, "sdc");
    assert_eq!(d.disks()[1].bus, DiskBus::Sata);
    assert_eq!(d.disks().len(), 2, "replaced, not added");

    assert!(matches!(
        d.replace_device_xml("disk", 1, "<interface type='network'/>"),
        Err(ModelError::WrongDevice { .. })
    ));
    assert!(matches!(
        d.replace_device_xml("disk", 1, "<disk type='file'>"),
        Err(ModelError::Xml(_))
    ));
    assert!(d.device_xml("disk", 9).is_none());
    assert!(
        d.device_xml("interface", 0)
            .unwrap()
            .starts_with("<interface")
    );
}
