use vo_core::connection::Driver;
use vo_core::firmware::{Change, FirmwareCaps, PlanError, Warning, plan_firmware_switch};
use vo_model::{DiskBus, Domain, Firmware};

const ARCH_BIOS: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");
const WIN11_UEFI: &str = include_str!("../../vo-model/tests/fixtures/win11-uefi.xml");

fn caps() -> FirmwareCaps {
    FirmwareCaps {
        uefi: true,
        secure_boot: true,
        q35_machine: "pc-q35-10.1".into(),
        efi_code: Some("/usr/share/edk2/x64/OVMF_CODE.4m.fd".into()),
        efi_vars_template: Some("/usr/share/edk2/x64/OVMF_VARS.4m.fd".into()),
        kvm: true,
        spice: true,
        vnc: true,
        video_models: Vec::new(),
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
            q35_machine: "pc-q35-10.1".into(),
            efi_code: Some("/usr/share/edk2/x64/OVMF_CODE.4m.fd".into()),
            efi_vars_template: Some("/usr/share/edk2/x64/OVMF_VARS.4m.fd".into()),
            kvm: true,
            spice: true,
            vnc: true,
            video_models: Vec::new(),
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
    assert_eq!(caps.q35_machine, "pc-q35-8.2");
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
