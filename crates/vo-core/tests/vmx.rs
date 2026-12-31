//! Importing VMware Workstation virtual machines (.vmx).

use std::path::PathBuf;

use vo_core::firmware::FirmwareCaps;
use vo_core::new_vm::{NewVm, StorageChoice};
use vo_core::osinfo::OsDb;
use vo_core::vmx::{VmxConfig, VmxError};
use vo_model::{DiskBus, Domain, Firmware, NetSource};

fn fixture(name: &str) -> String {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vmx");
    std::fs::read_to_string(dir.join(name)).unwrap()
}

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

#[test]
fn reads_a_windows_11_vm() {
    let c = VmxConfig::parse(&fixture("win11.vmx"), "/home/will/vmware/Windows 11 x64").unwrap();
    assert_eq!(c.name, "Windows 11 x64");
    assert_eq!(c.guest_os, "windows11-64");
    assert_eq!(c.memory_mib, 8192);
    assert_eq!(c.vcpus, 4);
    assert!(c.efi);
    assert!(c.secure_boot);
    assert!(c.tpm);
    // Relative to the .vmx's folder.
    assert_eq!(
        c.disks,
        ["/home/will/vmware/Windows 11 x64/Windows 11 x64.vmdk"]
    );
    // A Windows path to the ISO means nothing on this host.
    assert_eq!(c.iso, None);
    assert_eq!(c.nics.len(), 1);
    assert_eq!(c.nics[0].model, "e1000e");
    assert_eq!(c.nics[0].connection, "nat");
}

#[test]
fn reads_a_linux_vm() {
    let c = VmxConfig::parse(&fixture("ubuntu.vmx"), "/vms/Ubuntu").unwrap();
    assert_eq!(c.memory_mib, 4096);
    assert!(!c.efi);
    assert!(!c.tpm);
    // Absolute paths stay; disks marked not present are left out.
    assert_eq!(
        c.disks,
        [
            "/vms/Ubuntu/Ubuntu 64-bit.vmdk",
            "/data/vms/shared/scratch.vmdk"
        ]
    );
    assert_eq!(c.nics.len(), 2, "ethernet2 is not present");
    assert_eq!(c.nics[0].model, "vmxnet3");
    assert_eq!(c.nics[1].connection, "hostonly");
}

#[test]
fn rejects_files_that_are_not_vmx() {
    assert_eq!(
        VmxConfig::parse("hello world", "/x").unwrap_err(),
        VmxError::NotVmx
    );
}

#[test]
fn maps_guest_os_to_libosinfo() {
    let db = OsDb::system();
    let id = |g: &str| VmxConfig::osinfo_id(&db, g);
    assert_eq!(id("windows11-64").as_deref(), Some("win11"));
    assert_eq!(id("windows9-64").as_deref(), Some("win10"));
    assert!(id("ubuntu-64").unwrap().starts_with("ubuntu"));
    assert!(id("other6xlinux-64").is_some(), "generic Linux");
    assert_eq!(id("netware6"), None);
}

#[test]
fn becomes_a_new_vm_with_converted_disks() {
    let db = OsDb::builtin();
    let c = VmxConfig::parse(&fixture("win11.vmx"), "/vms/win").unwrap();
    let mut vm = NewVm::from_vmx(&c, &db, &caps(), &[]);
    assert_eq!(vm.name, "Windows 11 x64");
    assert_eq!(vm.os.short_id, "win11");
    assert_eq!(vm.memory_mib, 8192);
    assert_eq!(vm.vcpus, 4);
    assert_eq!(vm.firmware, Firmware::Uefi { secure_boot: true });
    assert!(vm.tpm);
    assert_eq!(vm.nic_model, "e1000e");
    vm.storage = Some(StorageChoice {
        pool: "default".into(),
        dir: "/var/lib/libvirt/images".into(),
    });
    let vols = vm.volumes();
    assert_eq!(vols.len(), 1);
    assert_eq!(vols[0].name, "Windows 11 x64.qcow2");
    assert_eq!(vols[0].format, "qcow2");
    assert_eq!(
        vols[0].source.as_deref(),
        Some("/vms/win/Windows 11 x64.vmdk")
    );
    let xml = vm.to_xml();
    let d = Domain::parse(&xml).unwrap();
    assert_eq!(
        d.disks()[0].source.as_deref(),
        Some("/var/lib/libvirt/images/Windows 11 x64.qcow2")
    );
    assert_eq!(d.disks()[0].bus, DiskBus::Sata);
    assert!(!xml.contains("<boot dev=\"cdrom\""), "boots its disk");
}

#[test]
fn linux_vm_gets_virtio_and_keeps_every_disk() {
    let db = OsDb::builtin();
    let c = VmxConfig::parse(&fixture("ubuntu.vmx"), "/vms/Ubuntu").unwrap();
    let mut vm = NewVm::from_vmx(&c, &db, &caps(), &["Ubuntu 64-bit"]);
    assert_eq!(vm.name, "Ubuntu 64-bit-2", "name taken");
    assert_eq!(vm.firmware, Firmware::Bios, "it was installed for BIOS");
    assert_eq!(vm.nic_model, "virtio", "vmxnet3 becomes virtio on Linux");
    vm.storage = Some(StorageChoice {
        pool: "default".into(),
        dir: "/pool".into(),
    });
    let names: Vec<_> = vm.volumes().into_iter().map(|v| v.name).collect();
    assert_eq!(names, ["Ubuntu 64-bit-2.qcow2", "Ubuntu 64-bit-2-2.qcow2"]);
    let d = Domain::parse(&vm.to_xml()).unwrap();
    let disks = d.disks();
    assert_eq!(disks[0].target, "vda");
    assert_eq!(disks[1].target, "vdb");
    assert_eq!(
        disks[1].source.as_deref(),
        Some("/pool/Ubuntu 64-bit-2-2.qcow2")
    );
    // One NIC per VMware adapter, all on NAT.
    let nics = d.interfaces();
    assert_eq!(nics.len(), 2);
    assert!(
        nics.iter()
            .all(|n| n.source == NetSource::Network("default".into()))
    );
    assert_eq!(nics[1].model.as_deref(), Some("e1000"));
}

/// On an aarch64 host the import is an aarch64 virt VM, which has no BIOS,
/// and the user is told the disks boot only if they're an ARM VM's.
#[test]
fn a_bios_vm_imported_on_an_aarch64_host_boots_uefi_and_is_warned() {
    let db = OsDb::builtin();
    let caps =
        FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-debian-aarch64-tcg.xml"))
            .unwrap();
    let c = VmxConfig::parse(&fixture("ubuntu.vmx"), "/vms/Ubuntu").unwrap();
    let vm = NewVm::from_vmx(&c, &db, &caps, &[]);
    assert_eq!(vm.arch, "aarch64");
    assert_eq!(vm.firmware, Firmware::Uefi { secure_boot: false });
    assert!(
        vm.warnings().iter().any(|w| w.contains("ARM VM")),
        "{:?}",
        vm.warnings()
    );
}
