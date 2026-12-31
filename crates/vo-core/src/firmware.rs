//! Plans a firmware switch (BIOS to UEFI and back) as a list of concrete
//! changes. The Settings dialog shows the plan as its preview; applying it
//! edits the domain definition.

use vo_model::{DiskBus, DiskDevice, Domain, Firmware, ModelError};

use crate::connection::Driver;

/// What the host can boot, from `virConnectGetDomainCapabilities`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirmwareCaps {
    pub uefi: bool,
    pub secure_boot: bool,
    /// Machine type for new VMs: the newest q35 (`pc-q35-10.1`) on x86,
    /// the newest `virt` (`virt-10.0`) on aarch64.
    pub machine: String,
    /// The host's architecture the capabilities are for: `x86_64` or
    /// `aarch64`.
    pub arch: String,
    /// Loader libvirt's autoselection will pick, for the preview.
    pub efi_code: Option<String>,
    /// NVRAM template that will be copied for the guest.
    pub efi_vars_template: Option<String>,
    /// Hardware acceleration (`<domain>kvm</domain>`). Without it new VMs
    /// are `type='qemu'` (emulated, slow). Always true on bhyve.
    pub kvm: bool,
    /// The host's QEMU has SPICE (Ubuntu ships it as a separate module);
    /// without it new VMs get VNC.
    pub spice: bool,
    /// The host's QEMU has VNC.
    pub vnc: bool,
    /// Video card models the host's QEMU offers (`virtio`, `qxl`, `vga`,
    /// `none`, …); empty when libvirt doesn't say.
    pub video_models: Vec<String>,
    /// Named CPU models the host's QEMU has (`neoverse-n1`, …); empty when
    /// libvirt doesn't say.
    pub cpu_models: Vec<String>,
    /// The host's QEMU takes `migratable='on'` on a host-passthrough CPU.
    /// QEMU has the switch on x86 only: libvirt refuses a definition with
    /// it on an aarch64 KVM host, whose capabilities list only `off`.
    pub passthrough_migratable: bool,
    /// The libvirt driver the capabilities came from.
    pub driver: Driver,
}

impl FirmwareCaps {
    /// For a host that couldn't report its capabilities: BIOS only.
    pub fn unknown() -> Self {
        Self {
            uefi: false,
            secure_boot: false,
            machine: "q35".into(),
            arch: "x86_64".into(),
            efi_code: None,
            efi_vars_template: None,
            kvm: true,
            spice: true,
            vnc: true,
            video_models: Vec::new(),
            cpu_models: Vec::new(),
            passthrough_migratable: true,
            driver: Driver::Qemu,
        }
    }

    /// `<domain type>` for new VMs: `kvm`, `qemu` (emulated) or `bhyve`.
    pub fn domain_type(&self) -> &'static str {
        match (self.driver, self.kvm) {
            (Driver::Bhyve, _) => "bhyve",
            (Driver::Qemu, true) => "kvm",
            (Driver::Qemu, false) => "qemu",
        }
    }

    /// Whether this is an ARM host, whose `virt` machine boots UEFI only.
    pub fn is_aarch64(&self) -> bool {
        self.arch == "aarch64"
    }

    /// Reads `virConnectGetDomainCapabilities` output (asked for q35 on x86
    /// and the default machine elsewhere, so `<machine>` is the host's
    /// newest of that type).
    pub fn from_domcaps_xml(xml: &str) -> Result<Self, ModelError> {
        use xmltree::{Element, XMLNode};
        let root = Element::parse(xml.as_bytes()).map_err(|e| ModelError::Xml(e.to_string()))?;
        let text = |e: &Element| {
            e.children
                .iter()
                .find_map(XMLNode::as_text)
                .map(|t| t.trim().to_owned())
        };
        let values = |e: &Element| -> Vec<String> {
            e.children
                .iter()
                .filter_map(XMLNode::as_element)
                .filter(|c| c.name == "value")
                .filter_map(text)
                .collect()
        };
        let enum_values = |parent: Option<&Element>, name: &str| -> Vec<String> {
            parent
                .into_iter()
                .flat_map(|p| p.children.iter().filter_map(XMLNode::as_element))
                .find(|c| c.name == "enum" && c.attributes.get("name").is_some_and(|n| n == name))
                .map(values)
                .unwrap_or_default()
        };
        let domain = root.get_child("domain").and_then(text);
        let driver = if domain.as_deref() == Some("bhyve") {
            Driver::Bhyve
        } else {
            Driver::Qemu
        };
        let os = root.get_child("os");
        let loader = os.and_then(|o| o.get_child("loader"));
        let loaders = loader.map(values).unwrap_or_default();
        let (efi_code, efi_vars_template) = match driver {
            // bhyve lists BHYVE_UEFI.fd (code and vars in one, what
            // autoselection picks), BHYVE_UEFI_CODE.fd and BHYVE_UEFI_VARS.fd.
            Driver::Bhyve => {
                let file = |p: &&String| file_name(p).to_owned();
                let code = loaders
                    .iter()
                    .find(|p| !file(p).contains("_CODE") && !file(p).contains("_VARS"))
                    .or_else(|| loaders.iter().find(|p| file(p).contains("_CODE")))
                    .cloned();
                let vars = loaders.iter().find(|p| file(p).contains("_VARS")).cloned();
                (code, vars)
            }
            Driver::Qemu => {
                // Debian's aarch64 build without Secure Boot is
                // `AAVMF_CODE.no-secboot.fd`.
                let secboot = |p: &str| p.replace("no-secboot", "").contains("secboot");
                let code = loaders
                    .iter()
                    .find(|p| !is_confidential(p) && !secboot(p) && !p.contains(".ms."))
                    .or_else(|| loaders.iter().find(|p| !is_confidential(p)))
                    .cloned();
                let vars = code.as_ref().and_then(|c| vars_template(c));
                (code, vars)
            }
        };
        let uefi = enum_values(os, "firmware").iter().any(|v| v == "efi") || efi_code.is_some();
        let arch = root
            .get_child("arch")
            .and_then(text)
            .unwrap_or_else(|| "x86_64".into());
        // On aarch64 `secure` (SMM, x86's) is always `no`: Secure Boot is a
        // build with keys, listed by newer libvirt as the secureBoot
        // firmware feature and by Debian's names (`AAVMF_CODE.ms.fd`).
        let aarch64_secure_boot = arch == "aarch64"
            && (os
                .into_iter()
                .flat_map(|o| o.children.iter().filter_map(XMLNode::as_element))
                .flat_map(|c| {
                    std::iter::once(c).chain(c.children.iter().filter_map(XMLNode::as_element))
                })
                .filter(|e| {
                    e.name == "enum" && e.attributes.get("name").is_some_and(|n| n == "secureBoot")
                })
                .any(|e| values(e).iter().any(|v| v == "yes"))
                || loaders.iter().any(|p| {
                    let name = file_name(p);
                    name.contains(".ms.") || name.replace("no-secboot", "").contains("secboot")
                }));
        let secure_boot = uefi
            && (enum_values(loader, "secure").iter().any(|v| v == "yes") || aarch64_secure_boot);
        Ok(Self {
            uefi,
            secure_boot,
            machine: root
                .get_child("machine")
                .and_then(text)
                .unwrap_or_else(|| "q35".into()),
            arch,
            efi_code,
            efi_vars_template,
            kvm: domain.is_none_or(|d| d == "kvm" || d == "bhyve"),
            // Capabilities that don't list display types (older libvirt)
            // say nothing against SPICE.
            spice: {
                let types = graphics_types(&root);
                types.is_empty() || types.iter().any(|t| t == "spice")
            },
            vnc: {
                let types = graphics_types(&root);
                types.is_empty() || types.iter().any(|t| t == "vnc")
            },
            video_models: enum_values(
                root.get_child("devices").and_then(|d| d.get_child("video")),
                "modelType",
            ),
            cpu_models: root
                .get_child("cpu")
                .into_iter()
                .flat_map(|c| c.children.iter().filter_map(XMLNode::as_element))
                .filter(|m| {
                    m.name == "mode" && m.attributes.get("name").is_some_and(|n| n == "custom")
                })
                .flat_map(|m| m.children.iter().filter_map(XMLNode::as_element))
                .filter(|e| e.name == "model")
                .filter_map(text)
                .collect(),
            // Capabilities that don't list the switch (libvirt before 6.5)
            // say nothing against it.
            passthrough_migratable: root
                .get_child("cpu")
                .into_iter()
                .flat_map(|c| c.children.iter().filter_map(XMLNode::as_element))
                .find(|m| {
                    m.name == "mode"
                        && m.attributes
                            .get("name")
                            .is_some_and(|n| n == "host-passthrough")
                })
                .map(|m| {
                    m.attributes.get("supported").is_none_or(|s| s != "no")
                        && m.children
                            .iter()
                            .filter_map(XMLNode::as_element)
                            .find(|e| {
                                e.name == "enum"
                                    && e.attributes
                                        .get("name")
                                        .is_some_and(|n| n == "hostPassthroughMigratable")
                            })
                            .is_none_or(|e| values(e).iter().any(|v| v == "on"))
                })
                .unwrap_or(true),
            driver,
        })
    }
}

/// One concrete change, in the order it is shown and applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Firmware {
        from: Firmware,
        to: Firmware,
    },
    Loader {
        path: String,
    },
    Nvram {
        vars: String,
        template: String,
    },
    MachineType {
        from: String,
        to: String,
    },
    DiskBus {
        target: String,
        from: DiskBus,
        to: DiskBus,
    },
}

/// Something the user should know before clicking OK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Warning {
    /// An installed guest that booted with BIOS is likely on an MBR disk
    /// without an EFI system partition.
    GuestMayNeedGpt,
    /// A guest installed for UEFI will not boot with BIOS.
    GuestMayNotBootWithBios,
}

impl Warning {
    pub fn message(self) -> &'static str {
        match self {
            Self::GuestMayNeedGpt => {
                "If the guest was installed in BIOS mode on an MBR disk, it will not boot under UEFI until it has a GPT disk and an EFI system partition."
            }
            Self::GuestMayNotBootWithBios => {
                "A guest installed for UEFI usually will not boot with BIOS. Switch back if it fails."
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    #[error("this host has no UEFI firmware for QEMU (install edk2-ovmf)")]
    UefiUnavailable,
    #[error(
        "this host has no UEFI firmware for aarch64 QEMU (install edk2-aarch64, or qemu-efi-aarch64 on Debian and Ubuntu)"
    )]
    UefiUnavailableOnAarch64,
    #[error("this host's UEFI firmware has no Secure Boot build")]
    SecureBootUnavailable,
    #[error(
        "bhyve VMs boot with UEFI: without it there is no console, only bhyveload or grub-bhyve"
    )]
    NoBiosOnBhyve,
    #[error("aarch64 VMs boot with UEFI: QEMU's virt machine has no BIOS")]
    NoBiosOnAarch64,
}

/// The full set of changes for one firmware switch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FirmwarePlan {
    pub changes: Vec<Change>,
    pub warnings: Vec<Warning>,
    /// Snapshot to take before applying, when the change is hard to undo.
    pub snapshot_first: Option<String>,
}

const NVRAM_DIR: &str = "/var/lib/libvirt/qemu/nvram";
const BHYVE_NVRAM_DIR: &str = "/var/lib/libvirt/bhyve/nvram";

pub fn plan_firmware_switch(
    domain: &Domain,
    target: Firmware,
    caps: &FirmwareCaps,
) -> Result<FirmwarePlan, PlanError> {
    let current = domain.firmware();
    if current == target {
        return Ok(FirmwarePlan::default());
    }
    let bhyve = caps.driver == Driver::Bhyve;
    if bhyve && target == Firmware::Bios {
        return Err(PlanError::NoBiosOnBhyve);
    }
    let aarch64 = domain.is_aarch64();
    if aarch64 && target == Firmware::Bios {
        return Err(PlanError::NoBiosOnAarch64);
    }
    // The host's capabilities are for its own arch; an emulated VM of the
    // other arch (x86 on an aarch64 host) is left to libvirt's
    // autoselection.
    let host_arch = aarch64 == caps.is_aarch64();
    if let Firmware::Uefi { secure_boot } = target
        && host_arch
    {
        if !caps.uefi && aarch64 {
            return Err(PlanError::UefiUnavailableOnAarch64);
        }
        if !caps.uefi {
            return Err(PlanError::UefiUnavailable);
        }
        if secure_boot && !caps.secure_boot {
            return Err(PlanError::SecureBootUnavailable);
        }
    }

    let mut plan = FirmwarePlan {
        changes: vec![Change::Firmware {
            from: current,
            to: target,
        }],
        ..Default::default()
    };

    match (current, target) {
        (Firmware::Bios, Firmware::Uefi { .. }) => {
            if let Some(path) = caps.efi_code.as_ref().filter(|_| host_arch) {
                plan.changes.push(Change::Loader { path: path.clone() });
            }
            if let Some(template) = caps.efi_vars_template.as_ref().filter(|_| host_arch) {
                let dir = if bhyve { BHYVE_NVRAM_DIR } else { NVRAM_DIR };
                plan.changes.push(Change::Nvram {
                    vars: format!("{dir}/{}_VARS.fd", domain.name()),
                    template: template.clone(),
                });
            }
            // bhyve has one machine type and no IDE; aarch64's virt
            // machine boots UEFI already.
            if !bhyve && !aarch64 && !domain.is_q35() {
                if let Some(from) = domain.machine() {
                    plan.changes.push(Change::MachineType {
                        from: from.to_owned(),
                        to: if host_arch {
                            caps.machine.clone()
                        } else {
                            "q35".into()
                        },
                    });
                }
                // q35 has no IDE controller.
                for disk in domain.disks().into_iter().filter(|d| d.bus == DiskBus::Ide) {
                    plan.changes.push(Change::DiskBus {
                        target: disk.target,
                        from: DiskBus::Ide,
                        to: DiskBus::Sata,
                    });
                }
            }
            let has_installed_disk = domain.disks().iter().any(|d| d.device == DiskDevice::Disk);
            if has_installed_disk {
                plan.warnings.push(Warning::GuestMayNeedGpt);
            }
            // libvirt's bhyve driver has no snapshots.
            if !bhyve {
                plan.snapshot_first = Some("before-uefi-switch".into());
            }
        }
        (Firmware::Uefi { .. }, Firmware::Bios) => {
            plan.warnings.push(Warning::GuestMayNotBootWithBios);
            plan.snapshot_first = Some("before-bios-switch".into());
        }
        // Only Secure Boot changes: reversible, no snapshot needed.
        _ => {}
    }
    Ok(plan)
}

impl FirmwarePlan {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Applies the plan to a domain definition. Loader and NVRAM paths are
    /// left to libvirt's firmware autoselection, so they need no edit here.
    pub fn apply(&self, domain: &mut Domain) -> Result<(), ModelError> {
        for change in &self.changes {
            match change {
                Change::Firmware { to, .. } => domain.set_firmware(*to),
                Change::MachineType { to, .. } => domain.set_machine(to),
                Change::DiskBus { target, to, .. } => domain.set_disk_bus(target, to.clone())?,
                Change::Loader { .. } | Change::Nvram { .. } => {}
            }
        }
        Ok(())
    }

    /// Label and value pairs for the "virt-oxide will make these changes" box.
    pub fn preview_rows(&self) -> Vec<(&'static str, String)> {
        let mut rows: Vec<(&'static str, String)> = self
            .changes
            .iter()
            .map(|c| match c {
                Change::Firmware { from, to } => ("Firmware", format!("{from} → {to}")),
                Change::Loader { path } => ("Loader", format!("{path} (read-only, pflash)")),
                Change::Nvram { vars, template } => (
                    "NVRAM",
                    format!("create {vars} from {}", file_name(template)),
                ),
                Change::MachineType { from, to } => {
                    ("Machine type", format!("{from} → {to} (UEFI needs q35)"))
                }
                Change::DiskBus { target, from, to } => {
                    ("Disk bus", format!("{target}: {from} → {to}"))
                }
            })
            .collect();
        if let Some(name) = &self.snapshot_first {
            rows.push((
                "Snapshot",
                format!("\"{name}\" taken first, so you can roll back"),
            ));
        }
        rows
    }
}

/// UEFI builds for confidential VMs (`OVMF.amdsev.fd`,
/// `OVMF.inteltdx.ms.fd`), which ordinary VMs don't get.
fn is_confidential(path: &str) -> bool {
    let name = file_name(path).to_ascii_lowercase();
    name.contains("amdsev") || name.contains("inteltdx") || name.contains(".sev")
}

/// The variables template that goes with a loader, by the naming OVMF
/// (x86) and AAVMF (aarch64) builds share: `OVMF_CODE_4M.fd` and
/// `OVMF_VARS_4M.fd`, `AAVMF_CODE.no-secboot.fd` and `AAVMF_VARS.fd`.
fn vars_template(code: &str) -> Option<String> {
    let (dir, name) = code.rsplit_once('/').unwrap_or(("", code));
    let vars = name
        .replace("OVMF_CODE", "OVMF_VARS")
        .replace("AAVMF_CODE", "AAVMF_VARS")
        .replace(".no-secboot", "");
    (vars != name).then(|| {
        if dir.is_empty() && !code.contains('/') {
            vars
        } else {
            format!("{dir}/{vars}")
        }
    })
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The `<graphics>` types domain capabilities list.
fn graphics_types(root: &xmltree::Element) -> Vec<String> {
    root.get_child("devices")
        .and_then(|d| d.get_child("graphics"))
        .and_then(|g| g.get_child("enum"))
        .map(|e| {
            e.children
                .iter()
                .filter_map(xmltree::XMLNode::as_element)
                .filter(|v| v.name == "value")
                .filter_map(|v| v.get_text().map(|t| t.trim().to_owned()))
                .collect()
        })
        .unwrap_or_default()
}
