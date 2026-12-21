//! The Library sidebar: hosts and the VMs on them.

use vo_libvirt::{Hypervisor, HypervisorError};
use vo_model::PowerState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    /// `qemu:///system` on this machine.
    System,
    /// `qemu:///session` on this machine.
    Session,
    /// A remote host over SSH.
    Ssh,
    /// `bhyve:///system` on this machine (FreeBSD).
    Bhyve,
}

impl HostKind {
    pub fn from_uri(uri: &str) -> Self {
        if uri.contains("+ssh://") {
            Self::Ssh
        } else if uri.starts_with("bhyve:") {
            Self::Bhyve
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
            Self::Bhyve => "bhyve",
        }
    }
}

/// What the Library calls a host given only its URI: "This computer" for
/// local QEMU or bhyve, the host name for remote ones.
pub fn host_label_for_uri(uri: &str) -> String {
    if matches!(
        uri,
        "qemu:///system" | "qemu:///session" | "bhyve:///system"
    ) {
        return "This computer".to_owned();
    }
    match uri.split_once("://") {
        Some((_, rest)) if !rest.starts_with('/') => {
            let authority = rest.split(['/', '?']).next().unwrap_or(rest);
            let host = authority.rsplit('@').next().unwrap_or(authority);
            host.split(':').next().unwrap_or(host).to_owned()
        }
        _ => uri.to_owned(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostStatus {
    Connecting,
    Connected,
    /// Couldn't connect, or the connection dropped.
    Offline,
    /// Waiting to be connected by hand (a remote host, at start).
    Disconnected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmNode {
    pub name: String,
    pub state: PowerState,
    /// Has a PCI device passed through (shown as a GPU badge).
    pub gpu: bool,
    /// libvirt starts it when the host boots.
    pub autostart: bool,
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
        Ok(Self {
            label: label.to_owned(),
            kind,
            status: HostStatus::Connected,
            vms: crate::host::list_vms(h, &mut Default::default())?,
        })
    }

    /// A host whose worker is still opening the connection.
    pub fn connecting(label: &str, kind: HostKind) -> Self {
        Self {
            status: HostStatus::Connecting,
            ..Self::offline(label, kind)
        }
    }

    /// A host that isn't connected and won't be until asked.
    pub fn disconnected(label: &str, kind: HostKind) -> Self {
        Self {
            status: HostStatus::Disconnected,
            ..Self::offline(label, kind)
        }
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
