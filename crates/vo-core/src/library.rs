//! The Library sidebar: hosts and the VMs on them.

use vo_libvirt::{Hypervisor, HypervisorError};
use vo_model::{Domain, PowerState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    /// `qemu:///system` on this machine.
    System,
    /// `qemu:///session` on this machine.
    Session,
    /// A remote host over SSH.
    Ssh,
}

impl HostKind {
    pub fn from_uri(uri: &str) -> Self {
        if uri.contains("+ssh://") {
            Self::Ssh
        } else if uri.ends_with("/session") {
            Self::Session
        } else {
            Self::System
        }
    }

    /// Short tag shown at the right of the host row.
    pub fn tag(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Session => "session",
            Self::Ssh => "ssh",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostStatus {
    Connected,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmNode {
    pub name: String,
    pub state: PowerState,
    /// Has a PCI device passed through (shown as a GPU badge).
    pub gpu: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostNode {
    pub label: String,
    pub kind: HostKind,
    pub status: HostStatus,
    pub vms: Vec<VmNode>,
}

impl HostNode {
    pub fn from_hypervisor(
        label: &str,
        kind: HostKind,
        h: &dyn Hypervisor,
    ) -> Result<Self, HypervisorError> {
        let mut vms = Vec::new();
        for info in h.list_domains()? {
            let gpu = h
                .domain_xml(&info.name)
                .ok()
                .and_then(|xml| Domain::parse(&xml).ok())
                .is_some_and(|d| !d.pci_hostdevs().is_empty());
            vms.push(VmNode {
                name: info.name,
                state: info.state,
                gpu,
            });
        }
        vms.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self {
            label: label.to_owned(),
            kind,
            status: HostStatus::Connected,
            vms,
        })
    }

    pub fn offline(label: &str, kind: HostKind) -> Self {
        Self {
            label: label.to_owned(),
            kind,
            status: HostStatus::Offline,
            vms: Vec::new(),
        }
    }
}
