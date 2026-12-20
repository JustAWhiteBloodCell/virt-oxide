//! The VM tab's Summary page, as data.

use vo_model::{DiskDevice, Domain, PowerState};

/// What the Summary page shows for one VM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmSummary {
    pub title: String,
    pub subtitle: String,
    pub primary_action: &'static str,
    pub devices: Vec<(String, String)>,
}

impl VmSummary {
    pub fn new(domain: &Domain, state: PowerState, host_label: &str) -> Self {
        Self {
            title: domain.name().to_owned(),
            subtitle: format!("{} · {host_label}", state.label()),
            primary_action: Self::primary_action_for(state),
            devices: device_rows(domain),
        }
    }

    /// The big link under the title, as VMware words it.
    pub fn primary_action_for(state: PowerState) -> &'static str {
        match state {
            PowerState::Running => "Open console",
            PowerState::Paused | PowerState::Suspended => "Resume this virtual machine",
            PowerState::ShutOff | PowerState::Crashed => "Power on this virtual machine",
        }
    }
}

/// Device list rows, labelled the way VMware's Summary page labels them.
pub fn device_rows(domain: &Domain) -> Vec<(String, String)> {
    let mut rows = vec![
        ("Memory".to_owned(), format_kib(domain.memory_kib())),
        ("Processors".to_owned(), domain.vcpus().to_string()),
    ];
    for disk in domain.disks() {
        let source = disk
            .source
            .as_deref()
            .map(|s| s.rsplit('/').next().unwrap_or(s).to_owned())
            .unwrap_or_else(|| "empty".to_owned());
        let label = match disk.device {
            DiskDevice::Cdrom => format!("CD/DVD ({})", disk.bus),
            DiskDevice::Floppy => "Floppy".to_owned(),
            _ => format!("Hard disk ({})", disk.bus),
        };
        rows.push((label, source));
    }
    for nic in domain.interfaces() {
        rows.push(("Network adapter".to_owned(), nic.source.to_string()));
    }
    let pci = domain.pci_hostdevs();
    if !pci.is_empty() {
        rows.push(("PCI passthrough".to_owned(), pci.join(", ")));
    }
    let folders = domain.shared_folders();
    if !folders.is_empty() {
        let tags: Vec<&str> = folders.iter().map(|f| f.tag.as_str()).collect();
        rows.push(("Shared folders".to_owned(), tags.join(", ")));
    }
    let usb = domain.usb_hostdevs();
    if !usb.is_empty() {
        let ids: Vec<String> = usb
            .iter()
            .map(|(v, p)| format!("{v:04x}:{p:04x}"))
            .collect();
        rows.push(("USB passthrough".to_owned(), ids.join(", ")));
    }
    rows.push(("Firmware".to_owned(), domain.firmware().to_string()));
    if let Some(machine) = domain.machine() {
        rows.push(("Machine".to_owned(), machine.to_owned()));
    }
    rows
}

pub fn format_kib(kib: u64) -> String {
    const GIB: u64 = 1024 * 1024;
    if kib >= GIB && kib.is_multiple_of(GIB) {
        format!("{} GiB", kib / GIB)
    } else if kib >= GIB {
        format!("{:.1} GiB", kib as f64 / GIB as f64)
    } else {
        format!("{} MiB", kib / 1024)
    }
}
