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
    /// Newest q35 machine type, such as `pc-q35-10.1`.
    pub q35_machine: String,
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
    /// The libvirt driver the capabilities came from.
    pub driver: Driver,
}

impl FirmwareCaps {
    /// For a host that couldn't report its capabilities: BIOS only.
    pub fn unknown() -> Self {
        Self {
            uefi: false,
            secure_boot: false,
            q35_machine: "q35".into(),
            efi_code: None,
            efi_vars_template: None,
            kvm: true,
            spice: true,
            vnc: true,
            video_models: Vec::new(),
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

    /// Reads `virConnectGetDomainCapabilities` output (asked for machine
    /// `q35`, so `<machine>` is the host's newest q35 type).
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
                let code = loaders
                    .iter()
                    .find(|p| !is_confidential(p) && !p.contains("secboot") && !p.contains(".ms."))
                    .or_else(|| loaders.iter().find(|p| !is_confidential(p)))
                    .cloned();
                let vars = code.as_ref().map(|c| c.replace("OVMF_CODE", "OVMF_VARS"));
                (code, vars)
            }
        };
        let uefi = enum_values(os, "firmware").iter().any(|v| v == "efi") || efi_code.is_some();
        let secure_boot = uefi && enum_values(loader, "secure").iter().any(|v| v == "yes");
        Ok(Self {
            uefi,
            secure_boot,
            q35_machine: root
                .get_child("machine")
                .and_then(text)
                .unwrap_or_else(|| "q35".into()),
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
    #[error("this host's UEFI firmware has no Secure Boot build")]
    SecureBootUnavailable,
    #[error(
        "bhyve VMs boot with UEFI: without it there is no console, only bhyveload or grub-bhyve"
    )]
    NoBiosOnBhyve,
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
    if let Firmware::Uefi { secure_boot } = target {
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
            if let Some(path) = &caps.efi_code {
                plan.changes.push(Change::Loader { path: path.clone() });
            }
            if let Some(template) = &caps.efi_vars_template {
                let dir = if bhyve { BHYVE_NVRAM_DIR } else { NVRAM_DIR };
                plan.changes.push(Change::Nvram {
                    vars: format!("{dir}/{}_VARS.fd", domain.name()),
                    template: template.clone(),
                });
            }
            // bhyve has one machine type and no IDE.
            if !bhyve && !domain.is_q35() {
                if let Some(from) = domain.machine() {
                    plan.changes.push(Change::MachineType {
                        from: from.to_owned(),
                        to: caps.q35_machine.clone(),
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
