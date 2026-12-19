//! Runtime state of a domain.

/// Power state as virt-oxide shows it. Maps libvirt's `virDomainState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PowerState {
    Running,
    Paused,
    Suspended,
    ShutOff,
    Crashed,
}

impl PowerState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Suspended => "suspended",
            Self::ShutOff => "powered off",
            Self::Crashed => "crashed",
        }
    }
}
