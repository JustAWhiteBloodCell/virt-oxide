//! Demo data matching the mockups. Used by screenshot tests, the gallery,
//! and `virt-oxide --demo`.

use vo_core::firmware::FirmwareCaps;
use vo_core::library::{HostKind, HostNode};
use vo_libvirt::FakeHypervisor;
use vo_model::{Domain, PowerState};

pub const ARCH_GPU_XML: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");
pub const DOMCAPS_XML: &str = include_str!("../../vo-core/tests/fixtures/domcaps-arch-q35.xml");
pub const WIN11_XML: &str = include_str!("../../vo-model/tests/fixtures/win11-uefi.xml");
pub const BHYVE_DOMCAPS_XML: &str = include_str!("../../vo-core/tests/fixtures/domcaps-bhyve.xml");
pub const BHYVE_UEFI_XML: &str = include_str!("../../vo-model/tests/fixtures/bhyve-uefi.xml");
pub const AARCH64_DOMCAPS_XML: &str =
    include_str!("../../vo-core/tests/fixtures/domcaps-debian-aarch64-tcg.xml");
pub const AARCH64_UEFI_XML: &str = include_str!("../../vo-model/tests/fixtures/aarch64-uefi.xml");

/// A small but valid domain, for library rows we never open.
pub fn minimal_domain(name: &str) -> String {
    format!(
        "<domain type='kvm'><name>{name}</name><memory unit='GiB'>2</memory><vcpu>2</vcpu>\
         <os><type arch='x86_64' machine='pc-q35-10.1'>hvm</type></os></domain>"
    )
}

pub fn local_system() -> FakeHypervisor {
    let h = FakeHypervisor::new("qemu:///system")
        .with_domcaps(DOMCAPS_XML)
        .with_network("default", true)
        .with_network("isolated", true)
        .with_pool("default", "/var/lib/libvirt/images", 412 << 30)
        .with_host_memory_kib(32 << 20)
        .with_domain(WIN11_XML, PowerState::Running)
        .with_domain(ARCH_GPU_XML, PowerState::ShutOff)
        .with_domain(&minimal_domain("fedora-41"), PowerState::Paused)
        .with_domain(&minimal_domain("debian-13-build"), PowerState::ShutOff);
    host_pci().into_iter().fold(h, |h, d| h.with_pci_device(d))
}

pub fn local_session() -> FakeHypervisor {
    FakeHypervisor::new("qemu:///session")
        .with_domcaps(DOMCAPS_XML)
        .with_domain(&minimal_domain("scratch-alpine"), PowerState::ShutOff)
}

pub fn homelab() -> FakeHypervisor {
    FakeHypervisor::new("qemu+ssh://will@homelab.lan/system")
        .with_domcaps(DOMCAPS_XML)
        .with_domain(&minimal_domain("truenas"), PowerState::Running)
        .with_domain(&minimal_domain("k3s-node-1"), PowerState::Running)
        .with_domain(&minimal_domain("k3s-node-2"), PowerState::Running)
}

/// The four hosts shown in the main-window mockup.
pub fn demo_hosts() -> Vec<HostNode> {
    vec![
        HostNode::from_hypervisor("This computer", HostKind::System, &local_system()).unwrap(),
        HostNode::from_hypervisor("This computer", HostKind::Session, &local_session()).unwrap(),
        HostNode::from_hypervisor("homelab", HostKind::Ssh, &homelab()).unwrap(),
        HostNode::offline("nas-box", HostKind::Ssh),
    ]
}

pub fn win11() -> Domain {
    Domain::parse(WIN11_XML).expect("fixture parses")
}

pub fn arch_gpu() -> Domain {
    Domain::parse(ARCH_GPU_XML).unwrap()
}

/// What a current Arch or Fedora host with edk2-ovmf reports.
pub fn modern_caps() -> FirmwareCaps {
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

/// What FreeBSD 15 with libvirt and edk2-bhyve reports.
pub fn bhyve_caps() -> FirmwareCaps {
    FirmwareCaps::from_domcaps_xml(BHYVE_DOMCAPS_XML).expect("bhyve domcaps parse")
}

/// What an aarch64 host with qemu-efi-aarch64 reports (Debian 13).
pub fn aarch64_caps() -> FirmwareCaps {
    FirmwareCaps::from_domcaps_xml(AARCH64_DOMCAPS_XML).expect("aarch64 domcaps parse")
}

/// An aarch64 UEFI VM as libvirt stores it.
pub fn aarch64_vm() -> Domain {
    Domain::parse(AARCH64_UEFI_XML).unwrap()
}

/// A UEFI VM as libvirt's bhyve driver stores it.
pub fn bhyve_vm() -> Domain {
    Domain::parse(BHYVE_UEFI_XML).unwrap()
}

/// What [`local_system`] reports for VM Settings and the New VM wizard.
pub fn local_resources() -> vo_core::host::HostResources {
    vo_core::host::HostResources {
        networks: vec![
            vo_libvirt::NetworkInfo {
                name: "default".into(),
                active: true,
            },
            vo_libvirt::NetworkInfo {
                name: "isolated".into(),
                active: true,
            },
        ],
        pools: vec![vo_libvirt::PoolInfo {
            name: "default".into(),
            active: true,
            path: Some("/var/lib/libvirt/images".into()),
            available: 412 << 30,
            ..Default::default()
        }],
        pci: host_pci(),
        usb: host_usb(),
        hypervisor_version: Some(10_001_000),
        nic_models: Vec::new(),
        qemu_devices: Vec::new(),
        qemu_3d: Some(vo_core::host::Qemu3d {
            gl: vec!["virtio-gpu-gl-pci".into(), "virtio-vga-gl".into()],
            venus: true,
            wrapper: true,
        }),
        vulkan: Some(vec!["radeon".into()]),
        memory_kib: Some(32 << 20),
        remote: false,
    }
}

/// A Logitech receiver and a YubiKey plugged into the host.
pub fn host_usb() -> Vec<vo_libvirt::UsbDevice> {
    vec![
        vo_libvirt::UsbDevice {
            vendor_id: 0x046d,
            product_id: 0xc52b,
            vendor: "Logitech, Inc.".into(),
            product: "Unifying Receiver".into(),
            bus: 1,
            device: 3,
        },
        vo_libvirt::UsbDevice {
            vendor_id: 0x1050,
            product_id: 0x0407,
            vendor: "Yubico.com".into(),
            product: "Yubikey 4/5 OTP+U2F+CCID".into(),
            bus: 3,
            device: 7,
        },
    ]
}

/// A desktop with Intel integrated graphics and an AMD card (with its HDMI
/// audio) alone in IOMMU group 14: the card arch-gpu passes through.
pub fn host_pci() -> Vec<vo_libvirt::PciDevice> {
    use vo_libvirt::PciDevice;
    let group = |n: u32, members: &[&str]| -> (Option<u32>, Vec<String>) {
        (Some(n), members.iter().map(|s| s.to_string()).collect())
    };
    let dev = |address: &str,
               class: u32,
               vendor: &str,
               product: &str,
               driver: &str,
               g: (Option<u32>, Vec<String>),
               node: Option<&str>| PciDevice {
        address: address.into(),
        class,
        vendor: vendor.into(),
        product: product.into(),
        driver: Some(driver.into()),
        iommu_group: g.0,
        group: g.1,
        render_node: node.map(Into::into),
    };
    let dgpu = ["0000:03:00.0", "0000:03:00.1"];
    vec![
        dev(
            "0000:00:02.0",
            0x030000,
            "Intel Corporation",
            "Raptor Lake-S GT1 [UHD Graphics 770]",
            "i915",
            group(0, &["0000:00:02.0"]),
            Some("/dev/dri/renderD128"),
        ),
        dev(
            "0000:00:14.0",
            0x0c0330,
            "Intel Corporation",
            "Raptor Lake USB 3.2 Gen 2x2 XHCI Host Controller",
            "xhci_hcd",
            group(5, &["0000:00:14.0"]),
            None,
        ),
        dev(
            "0000:03:00.0",
            0x030000,
            "Advanced Micro Devices, Inc. [AMD/ATI]",
            "Navi 32 [Radeon RX 7700 XT / 7800 XT]",
            "amdgpu",
            group(14, &dgpu),
            Some("/dev/dri/renderD129"),
        ),
        dev(
            "0000:03:00.1",
            0x040300,
            "Advanced Micro Devices, Inc. [AMD/ATI]",
            "Navi 31 HDMI/DP Audio",
            "snd_hda_intel",
            group(14, &dgpu),
            None,
        ),
    ]
}

/// win11-dev's snapshots as the Snapshot Manager mockup shows them: a
/// chain from a clean install, a branch for GPU testing, and "You are here"
/// after the snapshot Settings took before switching to UEFI.
pub fn win11_snapshots() -> vo_core::snapshots::SnapshotTree {
    use vo_libvirt::SnapshotInfo;
    let snap = |name: &str, parent: Option<&str>, day: i64, state, description: &str| {
        SnapshotInfo {
            name: name.into(),
            description: description.into(),
            parent: parent.map(Into::into),
            // 1 Dec 2026 10:00 UTC, plus `day` days.
            created: 1_796_119_200 + day * 86_400,
            state,
            external: true,
            files: Vec::new(),
        }
    };
    vo_core::snapshots::SnapshotTree::new(
        vec![
            snap(
                "Clean install",
                None,
                0,
                PowerState::ShutOff,
                "Windows 11 24H2, local account, no updates",
            ),
            snap(
                "Drivers installed",
                Some("Clean install"),
                1,
                PowerState::ShutOff,
                "virtio-win 0.1.266, guest agent, SPICE tools",
            ),
            snap(
                "Testing GPU",
                Some("Drivers installed"),
                3,
                PowerState::Running,
                "RX 7800 XT passed through, Adrenalin 25.12",
            ),
            snap(
                "before-uefi-switch",
                Some("Drivers installed"),
                6,
                PowerState::ShutOff,
                "Taken by virt-oxide before changing settings",
            ),
        ],
        Some("before-uefi-switch".into()),
    )
}

/// The networks the Virtual Network Editor mockup shows: libvirt's NAT
/// `default` with a reservation, a host-only lab network, and a bridge to
/// the LAN.
pub fn demo_networks() -> Vec<vo_libvirt::NetworkDef> {
    let def = |xml: &str, active: bool| vo_libvirt::NetworkDef {
        xml: xml.into(),
        active,
        autostart: active,
    };
    vec![
        def(
            include_str!("../../vo-model/tests/fixtures/networks/default.xml"),
            true,
        ),
        def(
            include_str!("../../vo-model/tests/fixtures/networks/isolated.xml"),
            false,
        ),
        def(
            include_str!("../../vo-model/tests/fixtures/networks/host-bridge.xml"),
            true,
        ),
    ]
}

/// Will's NICs: one wired card, the LAN bridge on it, and libvirt's own.
pub fn demo_nics() -> Vec<vo_libvirt::HostNic> {
    let nic = |name: &str, physical: bool| vo_libvirt::HostNic {
        name: name.into(),
        mac: None,
        physical,
    };
    vec![
        nic("br0", false),
        nic("enp5s0", true),
        nic("virbr0", false),
        nic("vnet3", false),
        nic("wlp6s0", true),
    ]
}

/// The Virtual Storage Manager's demo host: two directory pools, VM disks,
/// an ISO, a snapshot overlay and a stray backup.
pub fn demo_storage() -> vo_core::host::StorageView {
    use vo_core::storage::DiskUser;
    use vo_libvirt::{PoolInfo, VolumeInfo};
    const GIB: u64 = 1 << 30;
    let images = "/var/lib/libvirt/images";
    let vol = |name: &str, format: &str, capacity: u64, allocation: u64| VolumeInfo {
        name: name.into(),
        path: format!("{images}/{name}"),
        format: format.into(),
        capacity,
        allocation,
    };
    let user = |vm: &str, running: bool, backing: bool| DiskUser {
        vm: vm.into(),
        running,
        backing,
    };
    let volumes = vec![
        vol("arch-gpu.qcow2", "qcow2", 64 * GIB, 38 * GIB),
        vol(
            "archlinux-2026.12.01-x86_64.iso",
            "iso",
            1288 << 20,
            1288 << 20,
        ),
        vol("debian-13-build.qcow2", "qcow2", 40 * GIB, 12 * GIB),
        vol("fedora-41.qcow2", "qcow2", 48 * GIB, 21 * GIB),
        vol("old-backup.raw", "raw", 20 * GIB, 20 * GIB),
        vol("win11-dev.Before-update.qcow2", "qcow2", 128 * GIB, 3 * GIB),
        vol("win11-dev.qcow2", "qcow2", 128 * GIB, 71 * GIB),
    ];
    let mut users = std::collections::BTreeMap::new();
    for (file, list) in [
        ("arch-gpu.qcow2", vec![user("arch-gpu", false, false)]),
        (
            "archlinux-2026.12.01-x86_64.iso",
            vec![user("arch-gpu", false, false)],
        ),
        (
            "debian-13-build.qcow2",
            vec![user("debian-13-build", false, false)],
        ),
        ("fedora-41.qcow2", vec![user("fedora-41", true, false)]),
        (
            "win11-dev.Before-update.qcow2",
            vec![user("win11-dev", true, false)],
        ),
        ("win11-dev.qcow2", vec![user("win11-dev", true, true)]),
    ] {
        users.insert(format!("{images}/{file}"), list);
    }
    vo_core::host::StorageView {
        pools: vec![
            PoolInfo {
                name: "default".into(),
                active: true,
                path: Some(images.into()),
                available: 412 * GIB,
                capacity: 931 * GIB,
                allocation: 519 * GIB,
                kind: "dir".into(),
            },
            PoolInfo {
                name: "nvme".into(),
                active: true,
                path: Some("/mnt/nvme/vms".into()),
                available: 1650 * GIB,
                capacity: 1863 * GIB,
                allocation: 213 * GIB,
                kind: "dir".into(),
            },
        ],
        volumes: [("default".to_owned(), volumes), ("nvme".to_owned(), vec![])]
            .into_iter()
            .collect(),
        users,
    }
}
