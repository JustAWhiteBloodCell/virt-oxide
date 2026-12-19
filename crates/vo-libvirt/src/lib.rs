//! The [`Hypervisor`] trait that the rest of virt-oxide talks to, with two
//! implementations: [`LibvirtHypervisor`] (real libvirt through the `virt`
//! crate) and [`FakeHypervisor`] (in memory, for tests and UI fixtures).
//!
//! libvirt calls block, so the app runs one `Hypervisor` per host on its own
//! worker thread. Nothing in this crate touches the UI.

use std::collections::BTreeMap;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

use vo_model::{Domain, PowerState};

#[cfg(feature = "libvirt")]
mod real;
pub mod tunnel;
#[cfg(feature = "libvirt")]
pub use real::LibvirtHypervisor;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HypervisorError {
    #[error("no domain named {0}")]
    NoSuchDomain(String),
    #[error("domain {0} is already running")]
    AlreadyRunning(String),
    #[error("domain {0} is not running")]
    NotRunning(String),
    #[error("invalid domain XML: {0}")]
    InvalidXml(String),
    #[error("libvirt: {0}")]
    Libvirt(String),
}

pub type Result<T> = std::result::Result<T, HypervisorError>;

/// One row of the library: enough to draw it without fetching XML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainInfo {
    pub name: String,
    pub uuid: Option<String>,
    pub state: PowerState,
}

/// An image of a VM's screen, as the host encoded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screenshot {
    /// `image/png` or `image/x-portable-pixmap` (QEMU's PPM).
    pub mime: String,
    pub data: Vec<u8>,
}

/// A libvirt virtual network, for the network adapter page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkInfo {
    pub name: String,
    pub active: bool,
}

/// A storage pool new disks can go in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolInfo {
    pub name: String,
    pub active: bool,
    /// Directory of a `dir` pool; `None` for pools without one (LVM, RBD…).
    pub path: Option<String>,
    /// Free bytes.
    pub available: u64,
}

/// Called from libvirt's event thread when something on the host changed.
pub type Notify = Box<dyn Fn() + Send + Sync>;

/// A connection to one host.
pub trait Hypervisor: Send {
    fn uri(&self) -> &str;
    fn list_domains(&self) -> Result<Vec<DomainInfo>>;
    /// The persistent definition: what the VM boots with next time, which is
    /// what the Summary page and the Settings dialog show and edit.
    fn domain_xml(&self, name: &str) -> Result<String>;
    fn state(&self, name: &str) -> Result<PowerState>;
    /// Defines a new domain or replaces an existing definition.
    fn define_xml(&mut self, xml: &str) -> Result<()>;
    /// Removes the definition and its snapshot metadata. Disk images and the
    /// NVRAM file stay on disk.
    fn undefine(&mut self, name: &str) -> Result<()>;
    fn start(&mut self, name: &str) -> Result<()>;
    /// Asks the guest to shut down (ACPI).
    fn shutdown(&mut self, name: &str) -> Result<()>;
    /// Pulls the plug.
    fn destroy(&mut self, name: &str) -> Result<()>;
    /// Freezes the guest's vCPUs in memory (libvirt `suspend`).
    fn pause(&mut self, name: &str) -> Result<()>;
    /// Unfreezes a paused guest.
    fn resume(&mut self, name: &str) -> Result<()>;
    /// `virConnectGetDomainCapabilities` XML for KVM on x86_64 q35.
    fn domain_capabilities(&self) -> Result<String>;
    /// Takes a snapshot named `snapshot` of domain `name`.
    fn create_snapshot(&mut self, name: &str, snapshot: &str, description: &str) -> Result<()>;
    /// Names of the domain's snapshots, oldest first.
    fn snapshot_names(&self, name: &str) -> Result<Vec<String>>;
    /// The running VM's first screen.
    fn screenshot(&self, name: &str) -> Result<Screenshot>;
    /// A socket to the running VM's first graphics device, already past its
    /// password, speaking VNC.
    fn open_graphics(&self, name: &str) -> Result<UnixStream>;
    fn networks(&self) -> Result<Vec<NetworkInfo>>;
    fn storage_pools(&self) -> Result<Vec<PoolInfo>>;
    /// Creates an empty volume of `capacity` bytes in `format` (`qcow2`,
    /// `raw`) and returns its path.
    fn create_volume(
        &mut self,
        pool: &str,
        name: &str,
        capacity: u64,
        format: &str,
    ) -> Result<String>;
    /// Copies the disk image at `source` (a path on the host, in any format
    /// QEMU reads: vmdk, vdi, vhdx, qcow2, raw) into `pool` as a new volume
    /// in `format`, converting it, and returns the new volume's path.
    fn import_volume(
        &mut self,
        _pool: &str,
        _name: &str,
        _source: &str,
        _format: &str,
    ) -> Result<String> {
        Err(HypervisorError::Libvirt(
            "this host can't import disk images".into(),
        ))
    }
    /// Calls `notify` whenever a domain starts, stops, pauses, is defined…
    /// or the connection drops. Returns false if this host can't, in which
    /// case the caller keeps polling.
    fn watch(&mut self, _notify: Notify) -> bool {
        false
    }
}

/// In-memory hypervisor. Domains keep their XML exactly as defined.
#[derive(Clone, Default)]
pub struct FakeHypervisor {
    uri: String,
    domains: BTreeMap<String, (String, PowerState)>,
    snapshots: BTreeMap<String, Vec<String>>,
    domcaps: Option<String>,
    screens: BTreeMap<String, Screenshot>,
    consoles: Arc<Mutex<BTreeMap<String, vo_vnc::fake::InputLog>>>,
    /// Server ends of open consoles, closed when the VM stops (as QEMU's
    /// display goes away with it).
    displays: Arc<Mutex<BTreeMap<String, Vec<UnixStream>>>>,
    networks: Vec<NetworkInfo>,
    pools: Vec<PoolInfo>,
    /// Volumes created so far: (pool, name).
    volumes: Vec<(String, String)>,
    /// (pool, name, source) of each imported volume.
    imports: Vec<(String, String, String)>,
    watchers: Arc<Mutex<Vec<Notify>>>,
}

impl std::fmt::Debug for FakeHypervisor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeHypervisor")
            .field("uri", &self.uri)
            .field("domains", &self.domains)
            .finish_non_exhaustive()
    }
}

impl FakeHypervisor {
    pub fn new(uri: impl Into<String>) -> Self {
        Self {
            uri: uri.into(),
            ..Default::default()
        }
    }

    /// Builder for fixtures: what `screenshot` returns for `name` while it
    /// runs. Without one, a running fake VM shows a 4x3 black PPM.
    pub fn with_screenshot(mut self, name: &str, shot: Screenshot) -> Self {
        self.screens.insert(name.to_owned(), shot);
        self
    }

    /// Builder for fixtures: a virtual network.
    pub fn with_network(mut self, name: &str, active: bool) -> Self {
        self.networks.push(NetworkInfo {
            name: name.to_owned(),
            active,
        });
        self
    }

    /// Builder for fixtures: an active directory pool.
    pub fn with_pool(mut self, name: &str, path: &str, available: u64) -> Self {
        self.pools.push(PoolInfo {
            name: name.to_owned(),
            active: true,
            path: Some(path.to_owned()),
            available,
        });
        self
    }

    /// Sets a VM's state as if something outside virt-oxide changed it,
    /// and tells watchers, like a libvirt lifecycle event.
    pub fn change_state_elsewhere(&mut self, name: &str, state: PowerState) -> Result<()> {
        self.set_state(name, state)?;
        for w in self.watchers.lock().expect("watchers").iter() {
            w();
        }
        Ok(())
    }

    /// Volumes created with `create_volume`, as (pool, name).
    pub fn created_volumes(&self) -> &[(String, String)] {
        &self.volumes
    }

    /// (pool, name, source) of each volume made with `import_volume`.
    pub fn imported_volumes(&self) -> &[(String, String, String)] {
        &self.imports
    }

    /// Builder for fixtures: what `domain_capabilities` returns.
    pub fn with_domcaps(mut self, xml: &str) -> Self {
        self.domcaps = Some(xml.to_owned());
        self
    }

    /// Builder for fixtures: adds a domain in the given state.
    pub fn with_domain(mut self, xml: &str, state: PowerState) -> Self {
        let name = Domain::parse(xml)
            .expect("fixture XML must parse")
            .name()
            .to_owned();
        self.domains.insert(name, (xml.to_owned(), state));
        self
    }

    /// Everything typed or clicked into `name`'s consoles so far.
    pub fn console_input(&self, name: &str) -> Vec<vo_vnc::fake::Input> {
        let consoles = self.consoles.lock().expect("console logs");
        consoles
            .get(name)
            .map(|log| log.lock().expect("input log").clone())
            .unwrap_or_default()
    }

    fn get(&self, name: &str) -> Result<&(String, PowerState)> {
        self.domains
            .get(name)
            .ok_or_else(|| HypervisorError::NoSuchDomain(name.to_owned()))
    }

    fn set_state(&mut self, name: &str, state: PowerState) -> Result<()> {
        let entry = self
            .domains
            .get_mut(name)
            .ok_or_else(|| HypervisorError::NoSuchDomain(name.to_owned()))?;
        entry.1 = state;
        Ok(())
    }
}

impl Hypervisor for FakeHypervisor {
    fn uri(&self) -> &str {
        &self.uri
    }

    fn list_domains(&self) -> Result<Vec<DomainInfo>> {
        Ok(self
            .domains
            .iter()
            .map(|(name, (xml, state))| DomainInfo {
                name: name.clone(),
                uuid: Domain::parse(xml)
                    .ok()
                    .and_then(|d| d.uuid().map(str::to_owned)),
                state: *state,
            })
            .collect())
    }

    fn domain_xml(&self, name: &str) -> Result<String> {
        self.get(name).map(|(xml, _)| xml.clone())
    }

    fn state(&self, name: &str) -> Result<PowerState> {
        self.get(name).map(|(_, s)| *s)
    }

    fn define_xml(&mut self, xml: &str) -> Result<()> {
        let domain = Domain::parse(xml).map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
        let state = self
            .domains
            .get(domain.name())
            .map_or(PowerState::ShutOff, |(_, s)| *s);
        self.domains
            .insert(domain.name().to_owned(), (xml.to_owned(), state));
        Ok(())
    }

    fn undefine(&mut self, name: &str) -> Result<()> {
        self.snapshots.remove(name);
        self.domains
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| HypervisorError::NoSuchDomain(name.to_owned()))
    }

    fn start(&mut self, name: &str) -> Result<()> {
        if self.state(name)? == PowerState::Running {
            return Err(HypervisorError::AlreadyRunning(name.to_owned()));
        }
        self.set_state(name, PowerState::Running)
    }

    fn shutdown(&mut self, name: &str) -> Result<()> {
        self.destroy(name)
    }

    fn destroy(&mut self, name: &str) -> Result<()> {
        if self.state(name)? == PowerState::ShutOff {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        let displays = self.displays.lock().expect("displays").remove(name);
        for d in displays.into_iter().flatten() {
            let _ = d.shutdown(std::net::Shutdown::Both);
        }
        self.set_state(name, PowerState::ShutOff)
    }

    fn pause(&mut self, name: &str) -> Result<()> {
        if self.state(name)? != PowerState::Running {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        self.set_state(name, PowerState::Paused)
    }

    fn resume(&mut self, name: &str) -> Result<()> {
        match self.state(name)? {
            PowerState::Paused => self.set_state(name, PowerState::Running),
            PowerState::Running => Err(HypervisorError::AlreadyRunning(name.to_owned())),
            _ => Err(HypervisorError::NotRunning(name.to_owned())),
        }
    }

    fn domain_capabilities(&self) -> Result<String> {
        self.domcaps.clone().ok_or_else(|| {
            HypervisorError::Libvirt("this fake host has no domain capabilities".into())
        })
    }

    fn create_snapshot(&mut self, name: &str, snapshot: &str, _description: &str) -> Result<()> {
        self.get(name)?;
        let list = self.snapshots.entry(name.to_owned()).or_default();
        if list.iter().any(|s| s == snapshot) {
            return Err(HypervisorError::Libvirt(format!(
                "snapshot {snapshot} already exists"
            )));
        }
        list.push(snapshot.to_owned());
        Ok(())
    }

    fn snapshot_names(&self, name: &str) -> Result<Vec<String>> {
        self.get(name)?;
        Ok(self.snapshots.get(name).cloned().unwrap_or_default())
    }

    fn screenshot(&self, name: &str) -> Result<Screenshot> {
        if self.state(name)? != PowerState::Running && self.state(name)? != PowerState::Paused {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        Ok(self
            .screens
            .get(name)
            .cloned()
            .unwrap_or_else(|| Screenshot {
                mime: "image/x-portable-pixmap".into(),
                data: [b"P6\n4 3\n255\n".as_slice(), &[0u8; 36]].concat(),
            }))
    }

    fn open_graphics(&self, name: &str) -> Result<UnixStream> {
        if !matches!(self.state(name)?, PowerState::Running | PowerState::Paused) {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        let (server, client) =
            UnixStream::pair().map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let desktop = vo_vnc::fake::FakeDesktop::new(name, 1024, 768);
        // One log per VM, shared by every console opened on it.
        let log = desktop.input_log();
        let mut consoles = self.consoles.lock().expect("console logs");
        let log = consoles.entry(name.to_owned()).or_insert(log).clone();
        if let Ok(d) = server.try_clone() {
            let mut displays = self.displays.lock().expect("displays");
            displays.entry(name.to_owned()).or_default().push(d);
        }
        desktop.with_input_log(log).serve(server);
        Ok(client)
    }

    fn networks(&self) -> Result<Vec<NetworkInfo>> {
        Ok(self.networks.clone())
    }

    fn storage_pools(&self) -> Result<Vec<PoolInfo>> {
        Ok(self.pools.clone())
    }

    fn create_volume(
        &mut self,
        pool: &str,
        name: &str,
        _capacity: u64,
        _format: &str,
    ) -> Result<String> {
        let p = self
            .pools
            .iter()
            .find(|p| p.name == pool)
            .ok_or_else(|| HypervisorError::Libvirt(format!("no storage pool named {pool}")))?;
        let dir = p.path.clone().unwrap_or_else(|| format!("/{pool}"));
        if self.volumes.iter().any(|(vp, vn)| vp == pool && vn == name) {
            return Err(HypervisorError::Libvirt(format!(
                "storage volume {name} already exists in {pool}"
            )));
        }
        self.volumes.push((pool.to_owned(), name.to_owned()));
        Ok(format!("{dir}/{name}"))
    }

    fn import_volume(
        &mut self,
        pool: &str,
        name: &str,
        source: &str,
        format: &str,
    ) -> Result<String> {
        if source.is_empty() {
            return Err(HypervisorError::Libvirt("no source image".into()));
        }
        let path = self.create_volume(pool, name, 0, format)?;
        self.imports
            .push((pool.to_owned(), name.to_owned(), source.to_owned()));
        Ok(path)
    }

    fn watch(&mut self, notify: Notify) -> bool {
        self.watchers.lock().expect("watchers").push(notify);
        true
    }
}
