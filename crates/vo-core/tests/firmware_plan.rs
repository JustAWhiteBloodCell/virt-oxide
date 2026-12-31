use vo_core::connection::Driver;
use vo_core::firmware::{Change, FirmwareCaps, PlanError, Warning, plan_firmware_switch};
use vo_model::{DiskBus, Domain, Firmware};

const ARCH_BIOS: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");
const WIN11_UEFI: &str = include_str!("../../vo-model/tests/fixtures/win11-uefi.xml");

fn caps() -> FirmwareCaps {
    FirmwareCaps {
        uefi: true,
        secure_boot: true,
        machine: "pc-q35-10.1".into(),
        arch: "x86_64".into(),
        efi_code: Some("/usr/share/edk2/x64/OVMF_CODE.4m.fd".into()),
        efi_vars_template: Some("/usr/share/edk2/x64/OVMF_VARS.4m.fd".into()),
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
fn bios_to_uefi_on_i440fx_plans_everything_the_mockup_shows() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let plan = plan_firmware_switch(&d, Firmware::Uefi { secure_boot: false }, &caps()).unwrap();

    assert_eq!(
        plan.changes,
        vec![
            Change::Firmware {
                from: Firmware::Bios,
                to: Firmware::Uefi { secure_boot: false }
            },
            Change::Loader {
                path: "/usr/share/edk2/x64/OVMF_CODE.4m.fd".into()
            },
            Change::Nvram {
                vars: "/var/lib/libvirt/qemu/nvram/arch-gpu_VARS.fd".into(),
                template: "/usr/share/edk2/x64/OVMF_VARS.4m.fd".into(),
            },
            Change::MachineType {
                from: "pc-i440fx-10.1".into(),
                to: "pc-q35-10.1".into()
            },
            Change::DiskBus {
                target: "hdc".into(),
                from: DiskBus::Ide,
                to: DiskBus::Sata
            },
        ]
    );
    assert_eq!(plan.snapshot_first.as_deref(), Some("before-uefi-switch"));
    assert_eq!(plan.warnings, vec![Warning::GuestMayNeedGpt]);
}

#[test]
fn applying_the_plan_produces_a_bootable_uefi_definition() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    let plan = plan_firmware_switch(&d, Firmware::Uefi { secure_boot: true }, &caps()).unwrap();
    plan.apply(&mut d).unwrap();

    assert_eq!(d.firmware(), Firmware::Uefi { secure_boot: true });
    assert!(d.is_q35());
    assert!(
        d.disks().iter().all(|disk| disk.bus != DiskBus::Ide),
        "q35 has no IDE"
    );
    let xml = d.to_xml();
    assert!(
        xml.contains("<smm state=\"on\""),
        "Secure Boot needs SMM: {xml}"
    );
    assert!(xml.contains("keep-me"), "unrelated settings survive: {xml}");
}

#[test]
fn uefi_to_bios_keeps_machine_type_and_drops_secure_boot() {
    let d = Domain::parse(WIN11_UEFI).unwrap();
    let plan = plan_firmware_switch(&d, Firmware::Bios, &caps()).unwrap();
    assert_eq!(
        plan.changes,
        vec![Change::Firmware {
            from: Firmware::Uefi { secure_boot: true },
            to: Firmware::Bios
        }]
    );
    assert_eq!(plan.warnings, vec![Warning::GuestMayNotBootWithBios]);
}

#[test]
fn toggling_only_secure_boot_is_a_small_plan() {
    let d = Domain::parse(WIN11_UEFI).unwrap();
    let plan = plan_firmware_switch(&d, Firmware::Uefi { secure_boot: false }, &caps()).unwrap();
    assert_eq!(
        plan.changes,
        vec![Change::Firmware {
            from: Firmware::Uefi { secure_boot: true },
            to: Firmware::Uefi { secure_boot: false },
        }]
    );
    assert_eq!(
        plan.snapshot_first, None,
        "no snapshot for a reversible toggle"
    );
}

#[test]
fn same_firmware_is_no_change() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    assert!(
        plan_firmware_switch(&d, Firmware::Bios, &caps())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn refuses_what_the_host_cannot_do() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let no_uefi = FirmwareCaps {
        uefi: false,
        ..caps()
    };
    assert_eq!(
        plan_firmware_switch(&d, Firmware::Uefi { secure_boot: false }, &no_uefi),
        Err(PlanError::UefiUnavailable)
    );
    let no_sb = FirmwareCaps {
        secure_boot: false,
        ..caps()
    };
    assert_eq!(
        plan_firmware_switch(&d, Firmware::Uefi { secure_boot: true }, &no_sb),
        Err(PlanError::SecureBootUnavailable)
    );
}

#[test]
fn every_change_has_a_one_line_description_for_the_preview() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let plan = plan_firmware_switch(&d, Firmware::Uefi { secure_boot: false }, &caps()).unwrap();
    let lines: Vec<String> = plan
        .preview_rows()
        .into_iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    insta::assert_snapshot!(lines.join("\n"));
}

#[test]
fn caps_from_a_modern_hosts_domain_capabilities() {
    let caps = vo_core::firmware::FirmwareCaps::from_domcaps_xml(include_str!(
        "fixtures/domcaps-arch-q35.xml"
    ))
    .unwrap();
    assert_eq!(
        caps,
        vo_core::firmware::FirmwareCaps {
            uefi: true,
            secure_boot: true,
            machine: "pc-q35-10.1".into(),
            arch: "x86_64".into(),
            efi_code: Some("/usr/share/edk2/x64/OVMF_CODE.4m.fd".into()),
            efi_vars_template: Some("/usr/share/edk2/x64/OVMF_VARS.4m.fd".into()),
            kvm: true,
            spice: true,
            vnc: true,
            video_models: Vec::new(),
            cpu_models: Vec::new(),
            passthrough_migratable: true,
            driver: vo_core::connection::Driver::Qemu,
        }
    );
}

#[test]
fn caps_from_a_host_without_ovmf() {
    let caps = vo_core::firmware::FirmwareCaps::from_domcaps_xml(include_str!(
        "fixtures/domcaps-no-ovmf.xml"
    ))
    .unwrap();
    assert!(!caps.uefi);
    assert!(!caps.secure_boot);
    assert_eq!(caps.machine, "pc-q35-8.2");
    assert_eq!(caps.efi_code, None);
}

const BHYVE_UEFI: &str = include_str!("../../vo-model/tests/fixtures/bhyve-uefi.xml");
const BHYVE_BHYVELOAD: &str = include_str!("../../vo-model/tests/fixtures/bhyve-bhyveload.xml");

fn bhyve_caps() -> FirmwareCaps {
    FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-bhyve.xml")).unwrap()
}

#[test]
fn bhyve_domcaps_are_recognised() {
    let bhyve = bhyve_caps();
    assert_eq!(bhyve.driver, Driver::Bhyve);
    assert!(bhyve.uefi);
    assert!(!bhyve.secure_boot, "bhyve's UEFI has no Secure Boot build");
    // What libvirt's autoselection picks, and the template it copies.
    assert_eq!(
        bhyve.efi_code.as_deref(),
        Some("/usr/local/share/uefi-firmware/BHYVE_UEFI.fd")
    );
    assert_eq!(
        bhyve.efi_vars_template.as_deref(),
        Some("/usr/local/share/uefi-firmware/BHYVE_UEFI_VARS.fd")
    );
    assert_eq!(bhyve.domain_type(), "bhyve");
    assert_eq!(caps().driver, Driver::Qemu);
    assert_eq!(caps().domain_type(), "kvm");
}

#[test]
fn bhyveload_to_uefi_on_bhyve() {
    let mut d = Domain::parse(BHYVE_BHYVELOAD).unwrap();
    assert_eq!(d.firmware(), Firmware::Bios);
    let plan =
        plan_firmware_switch(&d, Firmware::Uefi { secure_boot: false }, &bhyve_caps()).unwrap();
    assert_eq!(
        plan.changes,
        vec![
            Change::Firmware {
                from: Firmware::Bios,
                to: Firmware::Uefi { secure_boot: false }
            },
            Change::Loader {
                path: "/usr/local/share/uefi-firmware/BHYVE_UEFI.fd".into()
            },
            Change::Nvram {
                vars: "/var/lib/libvirt/bhyve/nvram/fbsd_VARS.fd".into(),
                template: "/usr/local/share/uefi-firmware/BHYVE_UEFI_VARS.fd".into(),
            },
        ],
        "bhyve has no machine types or IDE to change"
    );
    // libvirt's bhyve driver has no snapshots to take first.
    assert_eq!(plan.snapshot_first, None);
    plan.apply(&mut d).unwrap();
    assert_eq!(d.firmware(), Firmware::Uefi { secure_boot: false });
    let xml = d.to_xml();
    assert!(
        !xml.contains("bhyveload"),
        "the bhyveload loader goes: {xml}"
    );
    assert!(!xml.contains("bootloader_args"));
}

#[test]
fn bhyve_refuses_secure_boot_and_bios() {
    let d = Domain::parse(BHYVE_UEFI).unwrap();
    assert_eq!(
        plan_firmware_switch(&d, Firmware::Uefi { secure_boot: true }, &bhyve_caps()),
        Err(PlanError::SecureBootUnavailable)
    );
    // Without UEFI bhyve has no graphics and needs a per-OS loader
    // (bhyveload, grub-bhyve), so there is no plain "BIOS" to switch to.
    let err = plan_firmware_switch(&d, Firmware::Bios, &bhyve_caps()).unwrap_err();
    assert_eq!(err, PlanError::NoBiosOnBhyve);
    assert!(err.to_string().contains("bhyve"));
}

#[test]
fn the_firmware_preview_never_names_confidential_builds() {
    let caps =
        FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-ubuntu-tcg.xml")).unwrap();
    assert_eq!(
        caps.efi_code.as_deref(),
        Some("/usr/share/OVMF/OVMF_CODE_4M.fd")
    );
    assert_eq!(
        caps.efi_vars_template.as_deref(),
        Some("/usr/share/OVMF/OVMF_VARS_4M.fd")
    );
}

/// Debian 13's qemu-system-arm with qemu-efi-aarch64, asked the way an
/// aarch64 host is: its own arch and default machine.
fn aarch64_caps() -> FirmwareCaps {
    FirmwareCaps::from_domcaps_xml(include_str!("fixtures/domcaps-debian-aarch64-tcg.xml")).unwrap()
}

#[test]
fn an_aarch64_host_has_uefi_from_its_aavmf_build() {
    let caps = aarch64_caps();
    assert!(caps.uefi, "AAVMF is UEFI firmware");
    assert!(caps.is_aarch64());
    assert_eq!(caps.arch, "aarch64");
    assert_eq!(caps.machine, "virt-10.0");
    assert_eq!(
        caps.efi_code.as_deref(),
        Some("/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd"),
        "the build without Secure Boot, not the Microsoft-keys one"
    );
    // libvirt's `secure` (SMM) is `no` on aarch64, but Debian ships
    // Microsoft-keys and Secure Boot builds.
    assert!(caps.secure_boot);
    assert_eq!(
        caps.efi_vars_template.as_deref(),
        Some("/usr/share/AAVMF/AAVMF_VARS.fd")
    );
}

const AARCH64_UEFI: &str = "<domain type='kvm'><name>arm</name><memory>1048576</memory>\
    <os firmware='efi'><type arch='aarch64' machine='virt-10.0'>hvm</type></os></domain>";

#[test]
fn an_aarch64_vm_has_no_bios_to_switch_to() {
    let d = Domain::parse(AARCH64_UEFI).unwrap();
    let err = plan_firmware_switch(&d, Firmware::Bios, &aarch64_caps()).unwrap_err();
    assert_eq!(err, PlanError::NoBiosOnAarch64);
    assert!(err.to_string().contains("UEFI"), "{err}");
}

#[test]
fn an_aarch64_host_without_firmware_names_the_aarch64_package() {
    let mut d = Domain::parse(AARCH64_UEFI).unwrap();
    d.set_firmware(Firmware::Bios);
    let caps = FirmwareCaps {
        uefi: false,
        efi_code: None,
        efi_vars_template: None,
        ..aarch64_caps()
    };
    let err = plan_firmware_switch(&d, Firmware::Uefi { secure_boot: false }, &caps).unwrap_err();
    assert_eq!(err, PlanError::UefiUnavailableOnAarch64);
    assert!(err.to_string().contains("edk2-aarch64"), "{err}");
}

/// The parts that matter of what Will's Fedora Asahi laptop reports (KVM,
/// Fedora's edk2-aarch64 paths, no SMM-style `secure` loader).
#[test]
fn a_fedora_aarch64_kvm_host_has_uefi() {
    let caps = FirmwareCaps::from_domcaps_xml(
        "<domainCapabilities><path>/usr/bin/qemu-system-aarch64</path><domain>kvm</domain>\
         <machine>virt-11.1</machine><arch>aarch64</arch><os supported='yes'>\
         <enum name='firmware'><value>efi</value></enum><loader supported='yes'>\
         <value>/usr/share/edk2/aarch64/QEMU_EFI-silent-pflash.qcow2</value>\
         <value>/usr/share/edk2/aarch64/QEMU_EFI-silent-pflash.raw</value>\
         <value>/usr/share/edk2/aarch64/QEMU_EFI-pflash.qcow2</value>\
         <value>/usr/share/edk2/aarch64/QEMU_EFI-pflash.raw</value>\
         <value>/usr/share/edk2/aarch64/QEMU_EFI.qemuvars.fd</value>\
         <enum name='secure'><value>no</value></enum></loader>\
         <firmwareFeatures><enum name='secureBoot'><value>yes</value><value>no</value></enum>\
         </firmwareFeatures></os></domainCapabilities>",
    )
    .unwrap();
    assert!(caps.uefi);
    assert!(caps.kvm);
    assert!(caps.is_aarch64());
    assert_eq!(caps.machine, "virt-11.1");
    assert_eq!(caps.domain_type(), "kvm");
    assert!(caps.secure_boot, "secureBoot: yes");
}

#[test]
fn secure_boot_on_aarch64_takes_no_smm() {
    let mut d = Domain::parse(AARCH64_UEFI).unwrap();
    d.set_firmware(Firmware::Uefi { secure_boot: true });
    assert!(!d.to_xml().contains("smm"), "{}", d.to_xml());
}

/// An emulated x86 VM on an aarch64 host still has a BIOS to switch to.
#[test]
fn an_x86_vm_on_an_aarch64_host_can_switch_to_bios() {
    let d = Domain::parse(WIN11_UEFI).unwrap();
    assert!(plan_firmware_switch(&d, Firmware::Bios, &aarch64_caps()).is_ok());
}

/// An emulated x86 PC on an aarch64 host goes to UEFI on q35, not the
/// host's ARM machine and firmware.
#[test]
fn an_x86_vm_on_an_aarch64_host_switches_to_uefi_on_q35() {
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let plan =
        plan_firmware_switch(&d, Firmware::Uefi { secure_boot: false }, &aarch64_caps()).unwrap();
    assert!(
        plan.changes
            .iter()
            .any(|c| matches!(c, Change::MachineType { to, .. } if to == "q35"))
    );
    assert!(
        !plan
            .changes
            .iter()
            .any(|c| matches!(c, Change::Loader { .. } | Change::Nvram { .. }))
    );
}
