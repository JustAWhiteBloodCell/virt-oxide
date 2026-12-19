//! Plans a firmware switch (BIOS to UEFI and back) as a list of concrete
//! changes. The Settings dialog shows the plan as its preview; applying it
//! edits the domain definition.

use vo_model::{DiskBus, DiskDevice, Domain, Firmware, ModelError};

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

pub fn plan_firmware_switch(
    domain: &Domain,
    target: Firmware,
    caps: &FirmwareCaps,
) -> Result<FirmwarePlan, PlanError> {
    let current = domain.firmware();
    if current == target {
        return Ok(FirmwarePlan::default());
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
                plan.changes.push(Change::Nvram {
                    vars: format!("{NVRAM_DIR}/{}_VARS.fd", domain.name()),
                    template: template.clone(),
                });
            }
            if !domain.is_q35() {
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
            plan.snapshot_first = Some("before-uefi-switch".into());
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

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
