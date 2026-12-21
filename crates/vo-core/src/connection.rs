//! Connect to Host: turns form fields into a libvirt URI (and back), and
//! keeps the list of saved hosts.
//!
//! Saved hosts live in `$XDG_CONFIG_HOME/virt-oxide/hosts`, one URI per line,
//! so they are easy to edit, diff and copy between machines.

use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transport {
    /// The system instance on this machine (`qemu:///system`, `bhyve:///system`).
    #[default]
    LocalSystem,
    /// `qemu:///session` on this machine.
    LocalSession,
    /// A remote host over SSH (`qemu+ssh://`, `bhyve+ssh://`).
    Ssh,
}

/// Which libvirt driver a host runs: QEMU/KVM on Linux, bhyve on FreeBSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Driver {
    #[default]
    Qemu,
    Bhyve,
}

impl Driver {
    /// The URI scheme, as in `qemu:///system` and `qemu+ssh://`.
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Qemu => "qemu",
            Self::Bhyve => "bhyve",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Qemu => "QEMU/KVM",
            Self::Bhyve => "bhyve",
        }
    }

    /// Pause and resume (`virDomainSuspend`); bhyve's driver has neither.
    pub fn can_pause(self) -> bool {
        self == Self::Qemu
    }

    /// libvirt snapshots; bhyve's driver has none.
    pub fn has_snapshots(self) -> bool {
        self == Self::Qemu
    }

    /// macvtap (`<interface type='direct'>`, `<forward mode='bridge'>` on a
    /// NIC): Linux only. libvirt's bhyve driver refuses it.
    pub fn has_macvtap(self) -> bool {
        self == Self::Qemu
    }

    /// The NIC models the hypervisor emulates, with their labels.
    pub fn nic_models(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Qemu => &[
                ("virtio", "VirtIO"),
                ("e1000e", "e1000e"),
                ("rtl8139", "RTL8139"),
            ],
            Self::Bhyve => &[("virtio", "VirtIO"), ("e1000", "e1000")],
        }
    }

    /// What a host bridge is usually called: `br0` on Linux, `bridge0` on
    /// FreeBSD.
    pub fn example_bridge(self) -> &'static str {
        match self {
            Self::Qemu => "br0",
            Self::Bhyve => "bridge0",
        }
    }

    /// The driver a libvirt URI names; `None` for others (`test:///`).
    pub fn from_uri(uri: &str) -> Option<Self> {
        let scheme = uri.split("://").next()?;
        match scheme.split('+').next()? {
            "qemu" => Some(Self::Qemu),
            "bhyve" => Some(Self::Bhyve),
            _ => None,
        }
    }
}

/// The fields of the Connect to Host dialog.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostForm {
    pub driver: Driver,
    pub transport: Transport,
    /// SSH user; empty means whatever `ssh host` would use.
    pub user: String,
    pub host: String,
    pub port: Option<u16>,
    pub keyfile: Option<String>,
    /// Remote `qemu:///session` instead of `system` (QEMU only).
    pub session: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FormError {
    #[error("Enter the host name or address")]
    NoHost,
    #[error("The host name can only contain letters, digits, dots, dashes and colons")]
    BadHost,
    #[error("The user name can't contain spaces, @ or /")]
    BadUser,
    #[error("The port must be between 1 and 65535")]
    BadPort,
    #[error("bhyve has no per-user session: connect to the system instance")]
    NoBhyveSession,
}

impl HostForm {
    pub fn uri(&self) -> Result<String, FormError> {
        let scheme = self.driver.scheme();
        let session = match self.transport {
            Transport::LocalSession => true,
            Transport::Ssh => self.session,
            Transport::LocalSystem => false,
        };
        if session && self.driver == Driver::Bhyve {
            return Err(FormError::NoBhyveSession);
        }
        match self.transport {
            Transport::LocalSystem => return Ok(format!("{scheme}:///system")),
            Transport::LocalSession => return Ok(format!("{scheme}:///session")),
            Transport::Ssh => {}
        }
        let host = self.host.trim();
        if host.is_empty() {
            return Err(FormError::NoHost);
        }
        if !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
        {
            return Err(FormError::BadHost);
        }
        let user = self.user.trim();
        if user
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '@' | '/' | ':'))
        {
            return Err(FormError::BadUser);
        }
        if self.port == Some(0) {
            return Err(FormError::BadPort);
        }
        let mut uri = format!("{scheme}+ssh://");
        if !user.is_empty() {
            uri.push_str(user);
            uri.push('@');
        }
        if host.contains(':') {
            uri.push_str(&format!("[{host}]"));
        } else {
            uri.push_str(host);
        }
        if let Some(port) = self.port {
            uri.push_str(&format!(":{port}"));
        }
        uri.push_str(if self.session { "/session" } else { "/system" });
        if let Some(key) = self
            .keyfile
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            uri.push_str("?keyfile=");
            uri.push_str(key);
        }
        Ok(uri)
    }

    /// Fills the form from a URI it could have built. Other URIs give `None`.
    pub fn from_uri(uri: &str) -> Option<Self> {
        let driver = Driver::from_uri(uri)?;
        let scheme = driver.scheme();
        let local = Self {
            driver,
            ..Self::default()
        };
        match uri.strip_prefix(scheme) {
            Some(":///system") => return Some(local),
            Some(":///session") if driver == Driver::Qemu => {
                return Some(Self {
                    transport: Transport::LocalSession,
                    ..local
                });
            }
            _ => {}
        }
        let rest = uri.strip_prefix(scheme)?.strip_prefix("+ssh://")?;
        let (rest, query) = match rest.split_once('?') {
            Some((r, q)) => (r, Some(q)),
            None => (rest, None),
        };
        let (authority, path) = rest.split_once('/')?;
        let session = match path {
            "system" => false,
            "session" if driver == Driver::Qemu => true,
            _ => return None,
        };
        let (user, hostport) = match authority.rsplit_once('@') {
            Some((u, h)) => (u.to_owned(), h),
            None => (String::new(), authority),
        };
        let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
            let (h, after) = v6.split_once(']')?;
            (h.to_owned(), after.strip_prefix(':'))
        } else {
            match hostport.split_once(':') {
                Some((h, p)) => (h.to_owned(), Some(p)),
                None => (hostport.to_owned(), None),
            }
        };
        let port = match port {
            Some(p) => Some(p.parse().ok()?),
            None => None,
        };
        let keyfile = query
            .into_iter()
            .flat_map(|q| q.split('&'))
            .find_map(|kv| kv.strip_prefix("keyfile="))
            .map(str::to_owned);
        Some(Self {
            driver,
            transport: Transport::Ssh,
            user,
            host,
            port,
            keyfile,
            session,
        })
    }
}

/// The saved-hosts file.
/// A saved host and whether it connects when virt-oxide starts
/// (virt-manager's "Autoconnect").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedHost {
    pub uri: String,
    pub autoconnect: bool,
}

impl SavedHost {
    /// This computer connects at start; a remote host waits until it's
    /// connected by hand, so an unreachable one never holds anything up.
    pub fn new(uri: impl Into<String>) -> Self {
        let uri = uri.into();
        let autoconnect = !is_remote(&uri);
        Self { uri, autoconnect }
    }
}

/// Whether `uri` names another machine (`qemu+ssh://nas/system`), not
/// this one (`qemu:///system`).
pub fn is_remote(uri: &str) -> bool {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return false;
    };
    scheme.contains('+') || !rest.starts_with('/')
}

/// Markers after a URI in the hosts file.
const AUTO: &str = "autoconnect";
const MANUAL: &str = "manual";

pub struct HostsFile {
    path: PathBuf,
}

impl HostsFile {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// `$XDG_CONFIG_HOME/virt-oxide/hosts`, else `~/.config/virt-oxide/hosts`.
    pub fn default_location() -> Option<Self> {
        Self::default_path_from(
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
        )
        .map(Self::at)
    }

    pub fn default_path_from(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
        let base = xdg
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|h| h.join(".config")))?;
        Some(base.join("virt-oxide").join("hosts"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Saved URIs in file order. A missing file means none.
    pub fn load(&self) -> io::Result<Vec<String>> {
        Ok(self.entries()?.into_iter().map(|h| h.uri).collect())
    }

    /// Saved hosts in file order: a URI per line, then `autoconnect` or
    /// `manual` (without either, [`SavedHost::new`] decides).
    pub fn entries(&self) -> io::Result<Vec<SavedHost>> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out: Vec<SavedHost> = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            let Some(uri) = words.next() else { continue };
            if out.iter().any(|h| h.uri == uri) {
                continue;
            }
            let mut host = SavedHost::new(uri);
            match words.next() {
                Some(AUTO) => host.autoconnect = true,
                Some(MANUAL) => host.autoconnect = false,
                _ => {}
            }
            out.push(host);
        }
        Ok(out)
    }

    /// Replaces the saved hosts with `hosts`, in order.
    pub fn set_entries(&self, hosts: &[SavedHost]) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut text = String::from(
            "# virt-oxide saved hosts: a libvirt URI per line, then whether it\n\
             # connects at start (autoconnect) or waits to be connected (manual)\n",
        );
        for h in hosts {
            text.push_str(&h.uri);
            text.push(' ');
            text.push_str(if h.autoconnect { AUTO } else { MANUAL });
            text.push('\n');
        }
        // Write then rename, so a crash never leaves a half-written file.
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, &self.path)
    }

    /// Appends `uri` unless it is already saved.
    pub fn add(&self, uri: &str) -> io::Result<()> {
        let mut uris = self.load()?;
        if uris.iter().any(|u| u == uri) {
            return Ok(());
        }
        uris.push(uri.to_owned());
        self.save(&uris)
    }

    pub fn remove(&self, uri: &str) -> io::Result<()> {
        let mut uris = self.load()?;
        uris.retain(|u| u != uri);
        self.save(&uris)
    }

    /// Replaces the saved hosts with `uris`, in order, keeping each one's
    /// autoconnect choice.
    pub fn set(&self, uris: &[String]) -> io::Result<()> {
        self.save(uris)
    }

    fn save(&self, uris: &[String]) -> io::Result<()> {
        let old = self.entries().unwrap_or_default();
        let hosts: Vec<SavedHost> = uris
            .iter()
            .map(|u| {
                old.iter()
                    .find(|h| &h.uri == u)
                    .cloned()
                    .unwrap_or_else(|| SavedHost::new(u.as_str()))
            })
            .collect();
        self.set_entries(&hosts)
    }
}
