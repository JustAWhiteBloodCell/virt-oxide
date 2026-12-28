//! One worker thread per host.
//!
//! libvirt calls block (a `qemu+ssh://` host can take seconds to answer), so
//! the UI never calls libvirt. Each host gets a [`HostWorker`] whose thread
//! opens and owns the connection, takes [`HostCommand`]s over a channel and
//! reports back with [`HostEvent`]s through a callback. The callback is how
//! the UI wakes up; this module knows nothing about GPUI.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use vo_libvirt::{Hypervisor, HypervisorError, Result};
use vo_model::{Domain, PowerState};

use crate::console::GraphicsSocket;
use crate::firmware::FirmwareCaps;
use crate::library::VmNode;
use crate::storage::StorageOp;
use crate::xml_history::{HostXmlHistory, XmlHistory};

/// How often a host that sends events is still polled, just in case.
const WATCHED_POLL: Duration = Duration::from_secs(15);

/// How long after a device event the USB list is read again. Plugging in
/// one device sends several events (the device, then each interface), so
/// the list is read once they've all arrived.
const DEVICES_SETTLE: Duration = Duration::from_millis(300);

/// How long an unreachable host waits before its first try again. Each
/// failed try doubles it, up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCommand {
    /// Re-list domains, or reconnect if the host is offline.
    Refresh,
    /// Fetch the live domain XML for a VM tab.
    FetchXml(String),
    Start(String),
    /// Ask the guest to shut down (ACPI).
    Shutdown(String),
    /// Pull the plug.
    PowerOff(String),
    Pause(String),
    Resume(String),
    /// Ask the guest to restart.
    Reboot(String),
    /// Press the reset button.
    Reset(String),
    /// Look up the ZFS snapshots of these disk images (zvols), for
    /// Delete. Answered with [`HostEvent::DiskSnapshots`].
    FetchDiskSnapshots {
        name: String,
        paths: Vec<String>,
    },
    /// Remove a powered-off VM, and delete these disk images with it.
    Delete {
        name: String,
        disks: Vec<String>,
    },
    /// Rename a powered-off VM.
    Rename {
        name: String,
        new_name: String,
    },
    /// Copy a powered-off VM as `new_name`: its hard disk images copied,
    /// CD/DVD images shared, a new UUID and MAC addresses.
    Clone {
        name: String,
        new_name: String,
    },
    /// Export a powered-off VM as an OVF package at `dest`, on this
    /// computer: an `.ova`, or an `.ovf` with its disks and manifest beside
    /// it. Reported with [`HostEvent::Exporting`], then
    /// [`HostEvent::Exported`].
    Export {
        name: String,
        dest: String,
    },
    /// Save a powered-off VM, disks and all, into a new folder in
    /// `parent`, on this computer. Reported with [`HostEvent::Copying`],
    /// then [`HostEvent::Saved`].
    SaveToFolder {
        name: String,
        parent: String,
    },
    /// Open the VM saved at this path (its `.xml`) on this computer's
    /// host, copying its disks into the host's storage. Reported with
    /// [`HostEvent::Copying`], then [`HostEvent::Opened`].
    OpenSaved(String),
    /// Plug a host USB device into the VM or unplug it, live if it runs;
    /// answered by [`HostEvent::Xml`] with the new definition.
    SetUsb {
        name: String,
        vendor: u16,
        product: u16,
        on: bool,
    },
    /// The VM shut down after being installed: eject its installer disc if
    /// virt-oxide marked one, answered by [`HostEvent::Xml`] if it did.
    FinishInstall(String),
    /// Start the VM when the host boots, or not.
    SetAutostart {
        name: String,
        on: bool,
    },
    /// Save a new definition (from the Settings dialog), after taking a
    /// snapshot if asked. The worker answers with [`HostEvent::Xml`] holding
    /// what libvirt stored.
    Define {
        xml: String,
        snapshot_first: Option<String>,
        /// New disk images the definition refers to, created first.
        volumes: Vec<NewVolume>,
    },
    /// List the host's networks and storage pools for VM Settings.
    FetchResources,
    /// Read the host's firmware and machine capabilities.
    FetchCaps,
    /// Grab the VM's screen for the Summary page.
    Screenshot(String),
    /// Open the running VM's serial console; answered by
    /// [`HostEvent::Serial`].
    OpenSerial(String),
    /// Read a running VM's usage counters; answered by [`HostEvent::Stats`].
    FetchStats(String),
    /// Open the running VM's display; answered by [`HostEvent::Console`].
    OpenConsole(String),
    /// List a VM's snapshots; answered by [`HostEvent::Snapshots`], as are
    /// the three snapshot actions below.
    FetchSnapshots(String),
    TakeSnapshot {
        name: String,
        snapshot: String,
        description: String,
    },
    /// Go back to a snapshot. Also answered with the restored definition.
    RevertSnapshot {
        name: String,
        snapshot: String,
    },
    DeleteSnapshot {
        name: String,
        snapshot: String,
        /// Delete its children too, rather than handing them to its parent.
        children: bool,
    },
    /// List virtual networks and host NICs; answered by
    /// [`HostEvent::Networks`], as are the two network actions below.
    FetchNetworks,
    /// Save a network as the Virtual Network Editor planned it.
    ApplyNetwork(crate::networks::NetworkPlan),
    /// Stop a network if it runs, and remove it.
    DeleteNetwork(String),
    /// List pools, their volumes and which VMs use each; answered by
    /// [`HostEvent::Storage`], as is every [`StorageOp`].
    FetchStorage,
    Storage(StorageOp),
    /// List the VM's saved definitions; answered by
    /// [`HostEvent::XmlHistory`].
    FetchXmlHistory(String),
    /// Define a saved definition again, by its
    /// [`crate::xml_history::XmlVersion::id`]. Answered with
    /// [`HostEvent::Xml`], then the history.
    RestoreXml {
        name: String,
        id: String,
    },
    /// See what 3D (virgl, Venus) needs on the host; answered by
    /// [`HostEvent::Host3d`].
    Probe3d,
    /// Run a [`crate::host_3d::fix_script`] as root; answered by
    /// [`HostEvent::Host3dApplied`].
    Setup3d(String),
}

/// Whether `uri` names a host on this computer (`qemu:///system`), whose
/// files virt-oxide can read itself.
pub(crate) fn is_local(uri: &str) -> bool {
    uri.split_once("://")
        .is_some_and(|(scheme, rest)| !scheme.contains('+') && rest.starts_with('/'))
}

impl HostCommand {
    pub fn define(xml: String) -> Self {
        Self::Define {
            xml,
            snapshot_first: None,
            volumes: Vec::new(),
        }
    }
}

/// A disk image to create in a storage pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVolume {
    pub pool: String,
    pub name: String,
    /// Bytes.
    pub capacity: u64,
    /// `qcow2` or `raw`.
    pub format: String,
    /// An image on the host to copy (and convert) instead of starting
    /// empty; `capacity` is then the source's.
    pub source: Option<String>,
    /// The pool's directory, when the pool may need setting up first: an
    /// inactive pool is started, a missing one is made there.
    pub pool_dir: Option<String>,
}

/// Everything the Virtual Storage Manager shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StorageView {
    pub pools: Vec<vo_libvirt::PoolInfo>,
    /// Volumes by pool name; inactive pools have none listed.
    pub volumes: std::collections::BTreeMap<String, Vec<vo_libvirt::VolumeInfo>>,
    /// Image path → the VMs using it.
    pub users: std::collections::BTreeMap<String, Vec<crate::storage::DiskUser>>,
}

/// What a host offers new hardware.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostResources {
    pub networks: Vec<vo_libvirt::NetworkInfo>,
    pub pools: Vec<vo_libvirt::PoolInfo>,
    /// PCI devices, for GPU passthrough and picking a render node.
    pub pci: Vec<vo_libvirt::PciDevice>,
    /// USB devices plugged into the host, for passthrough.
    pub usb: Vec<vo_libvirt::UsbDevice>,
    /// The hypervisor's version (libvirt's numbering), if known.
    pub hypervisor_version: Option<u64>,
    /// The network adapters the host's QEMU emulates (empty if it couldn't
    /// be asked; see [`crate::nic::models_for`]).
    pub nic_models: Vec<crate::nic::NicModel>,
    /// Every device the host's QEMU has, by `-device help` name (empty if
    /// it couldn't be asked).
    pub qemu_devices: Vec<String>,
    /// QEMU's 3D display devices, if its devices could be listed.
    pub qemu_3d: Option<Qemu3d>,
    /// Vulkan drivers on the host, if they can be read from here (a host
    /// on this computer).
    pub vulkan: Option<Vec<String>>,
    /// The host's physical memory in KiB, if known.
    pub memory_kib: Option<u64>,
    /// The host is reached over a network: file descriptors (SPICE's
    /// local socket, OpenGL's GPU buffers) can't come from it.
    pub remote: bool,
}

/// The 3D display devices a host's QEMU has.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Qemu3d {
    /// `virtio-vga-gl`, `virtio-gpu-gl-pci`: empty if the package with
    /// them isn't installed.
    pub gl: Vec<String>,
    /// One of them takes `venus`.
    pub venus: bool,
    /// virt-oxide's QEMU wrapper, which Venus VMs run QEMU through, is
    /// installed for it (Set Up 3D does that).
    pub wrapper: bool,
}

impl HostCommand {
    /// The domain this command acts on, if any.
    pub fn domain(&self) -> Option<String> {
        match self {
            Self::Refresh
            | Self::FetchCaps
            | Self::FetchResources
            | Self::FetchNetworks
            | Self::ApplyNetwork(_)
            | Self::DeleteNetwork(_)
            | Self::FetchStorage
            | Self::Probe3d
            | Self::Setup3d(_)
            | Self::OpenSaved(_)
            | Self::Storage(_) => None,
            Self::Screenshot(n)
            | Self::OpenConsole(n)
            | Self::FetchStats(n)
            | Self::OpenSerial(n) => Some(n.clone()),
            Self::Define { xml, .. } => Domain::parse(xml).ok().map(|d| d.name().to_owned()),
            Self::FetchSnapshots(n)
            | Self::TakeSnapshot { name: n, .. }
            | Self::RevertSnapshot { name: n, .. }
            | Self::DeleteSnapshot { name: n, .. } => Some(n.clone()),
            Self::FetchXmlHistory(n) | Self::RestoreXml { name: n, .. } => Some(n.clone()),
            Self::FetchXml(n)
            | Self::Start(n)
            | Self::Shutdown(n)
            | Self::PowerOff(n)
            | Self::Pause(n)
            | Self::Resume(n)
            | Self::Reboot(n)
            | Self::Reset(n)
            | Self::Delete { name: n, .. }
            | Self::FetchDiskSnapshots { name: n, .. }
            | Self::Rename { name: n, .. }
            | Self::SetAutostart { name: n, .. }
            | Self::FinishInstall(n)
            | Self::Clone { name: n, .. }
            | Self::Export { name: n, .. }
            | Self::SaveToFolder { name: n, .. }
            | Self::SetUsb { name: n, .. } => Some(n.clone()),
        }
    }

    /// What a failure is about: the VM, or the network for network
    /// commands.
    pub fn subject(&self) -> Option<String> {
        match self {
            Self::ApplyNetwork(p) => Some(p.name.clone()),
            Self::DeleteNetwork(n) => Some(n.clone()),
            Self::FetchNetworks | Self::FetchStorage | Self::Probe3d | Self::Setup3d(_) => {
                Some("this host".into())
            }
            Self::Storage(op) => Some(op.name().to_owned()),
            Self::OpenSaved(path) => Some(
                std::path::Path::new(path)
                    .file_stem()
                    .map_or_else(|| path.clone(), |s| s.to_string_lossy().into_owned()),
            ),
            _ => self.domain(),
        }
    }

    /// How the command reads in an error message ("Failed to power on").
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Refresh => "refresh",
            Self::FetchCaps => "read the capabilities of",
            Self::FetchResources => "list the networks and storage of",
            Self::Screenshot(_) => "take a screenshot of",
            Self::FetchStats(_) => "read the usage of",
            Self::OpenSerial(_) => "open the serial console of",
            Self::OpenConsole(_) => "open the console of",
            Self::FetchXml(_) => "read the configuration of",
            Self::Start(_) => "power on",
            Self::Shutdown(_) => "shut down",
            Self::PowerOff(_) => "power off",
            Self::Pause(_) => "pause",
            Self::Resume(_) => "resume",
            Self::Reboot(_) => "restart",
            Self::Reset(_) => "reset",
            Self::Delete { .. } => "delete",
            Self::FetchDiskSnapshots { .. } => "read the disk snapshots of",
            Self::Rename { .. } => "rename",
            Self::SetAutostart { .. } => "change autostart of",
            Self::FinishInstall(_) => "eject the installer of",
            Self::Clone { .. } => "clone",
            Self::Export { .. } => "export",
            Self::SaveToFolder { .. } => "save",
            Self::OpenSaved(_) => "open the saved VM",
            Self::SetUsb { on: true, .. } => "plug a USB device into",
            Self::SetUsb { on: false, .. } => "unplug a USB device from",
            Self::Define { .. } => "save the settings of",
            Self::FetchSnapshots(_) => "list the snapshots of",
            Self::TakeSnapshot { .. } => "take a snapshot of",
            Self::RevertSnapshot { .. } => "revert to a snapshot of",
            Self::DeleteSnapshot { .. } => "delete a snapshot of",
            Self::FetchNetworks => "list the networks of",
            Self::ApplyNetwork(_) => "save the network",
            Self::DeleteNetwork(_) => "remove the network",
            Self::FetchStorage => "list the storage of",
            Self::Storage(op) => op.verb(),
            Self::FetchXmlHistory(_) => "read the configuration history of",
            Self::RestoreXml { .. } => "restore an earlier configuration of",
            Self::Probe3d => "check 3D on",
            Self::Setup3d(_) => "set up 3D on",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostEvent {
    Connected,
    /// The connection could not be opened, or dropped. The worker tries
    /// again by itself, waiting longer each time; send
    /// [`HostCommand::Refresh`] to try at once.
    Disconnected(String),
    /// The host's VMs, sorted by name. Sent on connect and whenever they change.
    Domains(Vec<VmNode>),
    Xml {
        name: String,
        xml: String,
    },
    /// Each disk image's ZFS snapshots (empty when it has none or isn't a
    /// zvol), or why they couldn't be read.
    DiskSnapshots {
        name: String,
        found: Vec<(String, std::result::Result<Vec<String>, String>)>,
    },
    Failed {
        name: String,
        action: &'static str,
        error: String,
    },
    /// Firmware capabilities, or `None` if the host could not say.
    Caps(Option<FirmwareCaps>),
    /// The VM's screen, or `None` when it has none to show (powered off,
    /// headless, or the host refused).
    Screenshot {
        name: String,
        image: Option<Arc<Thumbnail>>,
    },
    /// The VM's usage counters, or `None` when it isn't running or the
    /// host can't say.
    Stats {
        name: String,
        stats: Option<vo_libvirt::DomainStats>,
    },
    /// Networks and storage pools; empty lists if the host could not say.
    Resources(HostResources),
    /// The host's USB devices, sent when one is plugged in or removed
    /// after [`HostEvent::Resources`] listed them.
    UsbDevices(Vec<vo_libvirt::UsbDevice>),
    /// A VM's snapshots, oldest first, and the one "You are here" hangs
    /// off.
    Snapshots {
        name: String,
        list: Vec<vo_libvirt::SnapshotInfo>,
        current: Option<String>,
    },
    /// The host's storage pools, their volumes and who uses them.
    Storage(StorageView),
    /// The host's virtual networks and network interfaces.
    Networks {
        list: Vec<vo_libvirt::NetworkDef>,
        nics: Vec<vo_libvirt::HostNic>,
        /// What's wrong with the host's networking, for the user to fix.
        notes: Vec<String>,
    },
    /// The VM's display, ready for [`crate::console::Console::start`].
    Console {
        name: String,
        socket: GraphicsSocket,
    },
    /// The VM's serial console stream.
    Serial {
        name: String,
        socket: crate::console::SerialSocket,
    },
    /// The console can't open: the VM's display is `kind` (`spice`), not
    /// VNC, or it has none (`kind` empty).
    NoVncDisplay {
        name: String,
        kind: String,
    },
    /// The console can't open: the running VM's video card is `none`,
    /// so there is no screen.
    NoVideo {
        name: String,
    },
    /// An export is under way: what it's doing now.
    Exporting {
        name: String,
        status: String,
    },
    /// The VM was exported to `path`.
    Exported {
        name: String,
        path: String,
    },
    /// A VM is being saved to a folder or opened from one: what's being
    /// copied now.
    Copying {
        status: String,
    },
    /// The VM was saved in `folder`. `fresh_uefi`: its UEFI variables
    /// couldn't be read, so the saved VM starts with new ones.
    Saved {
        name: String,
        folder: String,
        fresh_uefi: bool,
    },
    /// A saved VM was opened, as `name`.
    Opened {
        name: String,
        xml: String,
    },
    /// The VM's saved definitions, newest first (empty when history is
    /// off or has nothing yet), and its definition now.
    /// What 3D needs on the host, or why it couldn't be checked.
    Host3d(std::result::Result<crate::host_3d::Probe, String>),
    /// What 3D setup left on the host, or why it failed.
    Host3dApplied(std::result::Result<crate::host_3d::Probe, String>),
    XmlHistory {
        name: String,
        versions: Vec<crate::xml_history::XmlVersion>,
        current: String,
    },
}

/// A decoded, downscaled screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    /// 8-bit RGBA, row by row.
    pub rgba: Vec<u8>,
}

/// Widest thumbnail kept; the Summary page shows it at 360 logical px.
pub const THUMBNAIL_MAX_WIDTH: u32 = 960;

impl Thumbnail {
    /// Decodes PNG or PPM and scales it down to at most
    /// [`THUMBNAIL_MAX_WIDTH`], keeping the aspect ratio.
    pub fn decode(shot: &vo_libvirt::Screenshot) -> Option<Self> {
        let format = match shot.mime.as_str() {
            "image/png" => image::ImageFormat::Png,
            "image/x-portable-pixmap" | "image/x-portable-anymap" => image::ImageFormat::Pnm,
            _ => image::guess_format(&shot.data).ok()?,
        };
        let img = image::load_from_memory_with_format(&shot.data, format).ok()?;
        let img = if img.width() > THUMBNAIL_MAX_WIDTH {
            let h = (img.height() as u64 * THUMBNAIL_MAX_WIDTH as u64 / img.width() as u64) as u32;
            img.thumbnail_exact(THUMBNAIL_MAX_WIDTH, h.max(1))
        } else {
            img
        };
        let rgba = img.to_rgba8();
        Some(Self {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        })
    }
}

/// Handle to a host's worker thread. Dropping it stops the thread once its
/// current libvirt call returns; it is never joined, so a hung remote host
/// can't freeze the UI.
pub struct HostWorker {
    tx: mpsc::Sender<Msg>,
}

/// What the worker's queue carries. The worker and libvirt's event
/// callback hold senders too, so the queue never closes by itself: the
/// handle says Stop when dropped.
enum Msg {
    Cmd(HostCommand),
    /// The poll interval passed: re-list, or try an unreachable host
    /// again once its wait is over.
    Tick,
    /// A device was plugged into the host or removed from it.
    Devices,
    Stop,
}

impl Drop for HostWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

impl HostWorker {
    /// Starts the thread. `connect` runs on it, so the connection is opened
    /// and used by that thread only. With `poll` set, the worker re-lists
    /// domains at that interval and emits [`HostEvent::Domains`] when
    /// something changed outside virt-oxide.
    pub fn spawn(
        connect: impl FnMut() -> Result<Box<dyn Hypervisor>> + Send + 'static,
        poll: Option<Duration>,
        emit: impl Fn(HostEvent) + Send + 'static,
    ) -> Self {
        Self::spawn_with(connect, poll, None, emit)
    }

    /// [`Self::spawn`], keeping each definition the worker saves in
    /// `history`.
    pub fn spawn_with(
        connect: impl FnMut() -> Result<Box<dyn Hypervisor>> + Send + 'static,
        poll: Option<Duration>,
        history: Option<XmlHistory>,
        emit: impl Fn(HostEvent) + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("vo-host".into())
            .spawn({
                let tx = tx.clone();
                move || {
                    let mut w = Worker::new(connect, emit, tx);
                    w.history_store = history;
                    w.run(rx, poll)
                }
            })
            .expect("spawn host worker thread");
        Self { tx }
    }

    /// Queues a command. Returns false if the worker thread has gone.
    pub fn send(&self, cmd: HostCommand) -> bool {
        self.tx.send(Msg::Cmd(cmd)).is_ok()
    }
}

struct Worker<C, E> {
    connect: C,
    emit: E,
    /// Our own queue, for libvirt events to ask for a refresh.
    tx: mpsc::Sender<Msg>,
    /// Whether the host reports changes itself; polling then only backs
    /// it up.
    watching: bool,
    /// Whether the host reports devices being plugged in and removed;
    /// without that, each poll reads the USB list again.
    watching_devices: bool,
    /// The USB devices last sent, once resources have been.
    usb: std::cell::RefCell<Option<Vec<vo_libvirt::UsbDevice>>>,
    /// When to read the USB list after a device event.
    usb_due: Option<Instant>,
    hv: Option<Box<dyn Hypervisor>>,
    last: Option<Vec<VmNode>>,
    /// Whether each domain has PCI passthrough, so listing only fetches XML
    /// for domains it hasn't seen.
    gpu: HashMap<String, bool>,
    history_store: Option<XmlHistory>,
    /// The host QEMU's `-device help`, asked once per connection.
    device_help: std::cell::RefCell<Option<String>>,
    /// The host QEMU's 3D display devices, asked once per connection.
    qemu_3d: std::cell::RefCell<Option<Option<Qemu3d>>>,
    /// This host's part of it, once connected.
    history: Option<HostXmlHistory>,
    /// While the host can't be reached: when a tick may try again, and how
    /// long the wait after that will be.
    retry_at: Option<Instant>,
    retry_wait: Duration,
    /// Volumes this worker just made, by path, and when.
    new_volumes: Vec<(String, Instant)>,
}

impl<C, E> Worker<C, E>
where
    C: FnMut() -> Result<Box<dyn Hypervisor>>,
    E: Fn(HostEvent),
{
    fn new(connect: C, emit: E, tx: mpsc::Sender<Msg>) -> Self {
        Self {
            connect,
            emit,
            tx,
            watching: false,
            watching_devices: false,
            usb: Default::default(),
            usb_due: None,
            hv: None,
            last: None,
            gpu: HashMap::new(),
            history_store: None,
            device_help: Default::default(),
            qemu_3d: Default::default(),
            history: None,
            retry_at: None,
            retry_wait: RETRY_FIRST,
            new_volumes: Vec::new(),
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Msg>, poll: Option<Duration>) {
        self.connect();
        loop {
            // With events, polling is only a safety net.
            let poll = poll.map(|p| {
                if self.watching {
                    p.max(WATCHED_POLL)
                } else {
                    p
                }
            });
            let wait = match (poll, self.usb_due) {
                (p, Some(at)) => {
                    let left = at.saturating_duration_since(Instant::now());
                    Some(p.map_or(left, |p| p.min(left)))
                }
                (p, None) => p,
            };
            let msg = match wait {
                Some(p) => match rx.recv_timeout(p) {
                    Ok(m) => m,
                    Err(RecvTimeoutError::Timeout)
                        if self.usb_due.is_some_and(|at| Instant::now() >= at) =>
                    {
                        self.usb_due = None;
                        self.usb_changed();
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => Msg::Tick,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match rx.recv() {
                    Ok(m) => m,
                    Err(_) => return,
                },
            };
            match msg {
                Msg::Cmd(cmd) => self.handle(cmd),
                Msg::Tick if self.hv.is_some() => {
                    self.refresh();
                    if !self.watching_devices {
                        self.usb_changed();
                    }
                }
                Msg::Devices => {
                    if self.hv.is_some() && self.usb_due.is_none() {
                        self.usb_due = Some(Instant::now() + DEVICES_SETTLE);
                    }
                }
                Msg::Tick => {
                    if self.retry_at.is_none_or(|at| Instant::now() >= at) {
                        self.connect();
                    }
                }
                Msg::Stop => return,
            }
        }
    }

    fn connect(&mut self) {
        match (self.connect)() {
            Ok(mut hv) => {
                let tx = std::sync::Mutex::new(self.tx.clone());
                self.watching = hv.watch(Box::new(move || {
                    let _ = tx.lock().map(|t| t.send(Msg::Cmd(HostCommand::Refresh)));
                }));
                let tx = std::sync::Mutex::new(self.tx.clone());
                self.watching_devices = hv.watch_devices(Box::new(move || {
                    let _ = tx.lock().map(|t| t.send(Msg::Devices));
                }));
                *self.usb.borrow_mut() = None;
                self.usb_due = None;
                self.history = self.history_store.as_ref().map(|h| h.host(hv.uri()));
                self.hv = Some(hv);
                *self.device_help.borrow_mut() = None;
                *self.qemu_3d.borrow_mut() = None;
                self.last = None;
                self.retry_at = None;
                self.retry_wait = RETRY_FIRST;
                (self.emit)(HostEvent::Connected);
                self.refresh();
            }
            Err(e) => self.lost(e),
        }
    }

    /// The host can't be reached (now, or any more): say so, and wait
    /// longer before each try again, so an unreachable host isn't hammered.
    fn lost(&mut self, e: HypervisorError) {
        self.hv = None;
        // Its events went with the connection: poll to find it again.
        self.watching = false;
        self.watching_devices = false;
        self.usb_due = None;
        self.retry_at = Some(Instant::now() + self.retry_wait);
        self.retry_wait = (self.retry_wait * 2).min(RETRY_MAX);
        (self.emit)(HostEvent::Disconnected(e.to_string()));
    }

    fn handle(&mut self, cmd: HostCommand) {
        let Some(hv) = self.hv.as_mut() else {
            if cmd == HostCommand::Refresh {
                self.connect();
            }
            return;
        };
        let result = match &cmd {
            HostCommand::Refresh => Ok(()),
            HostCommand::FetchXml(name) => hv.domain_xml(name).map(|xml| {
                if let Ok(d) = Domain::parse(&xml) {
                    self.gpu.insert(name.clone(), !d.pci_hostdevs().is_empty());
                }
                (self.emit)(HostEvent::Xml {
                    name: name.clone(),
                    xml,
                })
            }),
            HostCommand::Start(n) => start(hv.as_mut(), n, &mut self.new_volumes),
            HostCommand::Shutdown(n) => hv.shutdown(n),
            HostCommand::PowerOff(n) => hv.destroy(n),
            HostCommand::Pause(n) => hv.pause(n),
            HostCommand::Reboot(n) => hv.reboot(n),
            HostCommand::Reset(n) => hv.reset(n),
            HostCommand::FetchDiskSnapshots { name, paths } => {
                let found = paths
                    .iter()
                    .map(|p| (p.clone(), hv.zfs_snapshots(p).map_err(|e| e.to_string())))
                    .collect();
                (self.emit)(HostEvent::DiskSnapshots {
                    name: name.clone(),
                    found,
                });
                Ok(())
            }
            HostCommand::Delete { name, disks } => delete_vm(hv.as_mut(), name, disks),
            HostCommand::Rename { name, new_name } => hv.rename(name, new_name).map(|()| {
                if let Some(g) = self.gpu.remove(name) {
                    self.gpu.insert(new_name.clone(), g);
                }
            }),
            HostCommand::SetAutostart { name, on } => hv.set_autostart(name, *on),
            HostCommand::FinishInstall(name) => (|| {
                let before = hv.domain_xml(name)?;
                let Ok(mut d) = vo_model::Domain::parse(&before) else {
                    return Ok(());
                };
                if !d.finish_install() {
                    return Ok(());
                }
                keep(self.history.as_ref(), Some(before), "Original");
                hv.define_xml(&d.to_xml())?;
                let stored = hv.domain_xml(name)?;
                keep(
                    self.history.as_ref(),
                    Some(stored.clone()),
                    "Installer ejected",
                );
                (self.emit)(HostEvent::Xml {
                    name: name.clone(),
                    xml: stored,
                });
                Ok(())
            })(),
            HostCommand::Clone { name, new_name } => clone_vm(hv.as_mut(), name, new_name),
            HostCommand::Export { name, dest } => {
                let local = is_local(hv.uri());
                let emit = &self.emit;
                crate::ovf::export(
                    hv.as_mut(),
                    local,
                    name,
                    std::path::Path::new(dest),
                    &crate::ovf::QemuImg,
                    &|status| {
                        emit(HostEvent::Exporting {
                            name: name.clone(),
                            status,
                        })
                    },
                )
                .map(|()| {
                    emit(HostEvent::Exported {
                        name: name.clone(),
                        path: dest.clone(),
                    })
                })
            }
            HostCommand::SaveToFolder { name, parent } => {
                let local = is_local(hv.uri());
                let emit = &self.emit;
                crate::saved_vm::save(
                    hv.as_mut(),
                    local,
                    name,
                    std::path::Path::new(parent),
                    &crate::ovf::QemuImg,
                    &|status| emit(HostEvent::Copying { status }),
                )
                .map(|s| {
                    emit(HostEvent::Saved {
                        name: name.clone(),
                        folder: s.folder.to_string_lossy().into_owned(),
                        fresh_uefi: s.fresh_uefi,
                    })
                })
            }
            HostCommand::OpenSaved(path) => {
                let emit = &self.emit;
                crate::saved_vm::open(hv.as_mut(), std::path::Path::new(path), &|status| {
                    emit(HostEvent::Copying { status })
                })
                .map(|o| {
                    keep(self.history.as_ref(), Some(o.xml.clone()), "Opened");
                    emit(HostEvent::Opened {
                        name: o.name,
                        xml: o.xml,
                    })
                })
            }
            HostCommand::SetUsb {
                name,
                vendor,
                product,
                on,
            } => hv
                .set_usb_hostdev(name, *vendor, *product, *on)
                .and_then(|()| hv.domain_xml(name))
                .map(|xml| {
                    (self.emit)(HostEvent::Xml {
                        name: name.clone(),
                        xml,
                    })
                }),
            HostCommand::Resume(n) => hv.resume(n),
            HostCommand::FetchCaps => {
                let caps = hv
                    .domain_capabilities()
                    .ok()
                    .and_then(|x| FirmwareCaps::from_domcaps_xml(&x).ok());
                (self.emit)(HostEvent::Caps(caps));
                Ok(())
            }
            HostCommand::FetchStats(name) => {
                (self.emit)(HostEvent::Stats {
                    name: name.clone(),
                    stats: hv.stats(name).ok(),
                });
                Ok(())
            }
            HostCommand::Screenshot(name) => {
                let image = hv
                    .screenshot(name)
                    .ok()
                    .and_then(|s| Thumbnail::decode(&s))
                    .map(Arc::new);
                (self.emit)(HostEvent::Screenshot {
                    name: name.clone(),
                    image,
                });
                Ok(())
            }
            HostCommand::OpenSerial(name) => hv.open_serial(name).map(|s| {
                (self.emit)(HostEvent::Serial {
                    name: name.clone(),
                    socket: crate::console::SerialSocket::new(s),
                })
            }),
            HostCommand::OpenConsole(name) => match hv.open_graphics(name) {
                Ok(s) => {
                    (self.emit)(HostEvent::Console {
                        name: name.clone(),
                        socket: GraphicsSocket::new(s),
                    });
                    Ok(())
                }
                Err(HypervisorError::NoVncDisplay { name, kind }) => {
                    (self.emit)(HostEvent::NoVncDisplay { name, kind });
                    Ok(())
                }
                Err(HypervisorError::NoVideo(name)) => {
                    (self.emit)(HostEvent::NoVideo { name });
                    Ok(())
                }
                Err(e) => Err(e),
            },
            HostCommand::FetchResources => {
                self.resources();
                Ok(())
            }
            HostCommand::Probe3d => {
                let uri = self.uri();
                let qemu = self.emulator();
                (self.emit)(HostEvent::Host3d(crate::host_3d::probe(
                    &uri,
                    qemu.as_deref(),
                )));
                Ok(())
            }
            HostCommand::Setup3d(script) => {
                let uri = self.uri();
                let result = crate::host_3d::apply(&uri, script);
                if result.is_ok() && script.contains("restart=1") {
                    // libvirt may have restarted under the connection.
                    self.hv = None;
                    for _ in 0..10 {
                        thread::sleep(Duration::from_millis(500));
                        self.connect();
                        if self.hv.is_some() {
                            break;
                        }
                    }
                }
                *self.device_help.borrow_mut() = None;
                *self.qemu_3d.borrow_mut() = None;
                (self.emit)(HostEvent::Host3dApplied(result));
                self.resources();
                Ok(())
            }
            HostCommand::FetchSnapshots(name) => self.snapshots(name),
            HostCommand::TakeSnapshot {
                name,
                snapshot,
                description,
            } => hv
                .create_snapshot(name, snapshot, description)
                .and_then(|()| self.snapshots(name)),
            HostCommand::RevertSnapshot { name, snapshot } => {
                keep(self.history.as_ref(), hv.domain_xml(name).ok(), "Original");
                hv.revert_snapshot(name, snapshot)
                    .and_then(|()| self.snapshots(name))
                    .and_then(|()| {
                        let hv = self.hv.as_deref().expect("connected");
                        let xml = hv.domain_xml(name)?;
                        keep(
                            self.history.as_ref(),
                            Some(xml.clone()),
                            &format!("Went to snapshot {snapshot}"),
                        );
                        (self.emit)(HostEvent::Xml {
                            name: name.clone(),
                            xml,
                        });
                        Ok(())
                    })
            }
            HostCommand::FetchXmlHistory(name) => self.xml_history(name),
            HostCommand::RestoreXml { name, id } => hv
                .domain_xml(name)
                .and_then(|now| {
                    self.history
                        .as_ref()
                        .and_then(|h| h.get(&now, id))
                        .ok_or_else(|| {
                            HypervisorError::Libvirt("that saved configuration is gone".into())
                        })
                })
                .and_then(|v| {
                    let hv = self.hv.as_deref_mut().expect("connected");
                    let history = self.history.as_ref();
                    keep(history, hv.domain_xml(name).ok(), "Original");
                    hv.define_xml(&v.xml)?;
                    let stored = hv.domain_xml(name)?;
                    keep(history, Some(stored.clone()), "Restored an earlier version");
                    self.gpu.remove(name);
                    (self.emit)(HostEvent::Xml {
                        name: name.clone(),
                        xml: stored,
                    });
                    self.xml_history(name)
                }),
            HostCommand::DeleteSnapshot {
                name,
                snapshot,
                children,
            } => hv
                .delete_snapshot(name, snapshot, *children)
                .and_then(|()| self.snapshots(name)),
            HostCommand::FetchNetworks => self.networks(),
            HostCommand::FetchStorage => self.storage(),
            HostCommand::Storage(op) => apply_storage(hv.as_mut(), op)
                .and_then(|()| self.storage())
                .map(|()| self.resources()),
            HostCommand::ApplyNetwork(p) => apply_network(hv.as_mut(), p)
                .and_then(|()| self.networks())
                .map(|()| self.resources()),
            HostCommand::DeleteNetwork(name) => hv
                .network(name)
                .and_then(|n| {
                    let hv = self.hv.as_mut().expect("connected");
                    if n.active {
                        hv.stop_network(name)?;
                    }
                    hv.undefine_network(name)
                })
                .and_then(|()| self.networks())
                .map(|()| self.resources()),
            HostCommand::Define {
                xml,
                snapshot_first,
                volumes,
            } => {
                let name = cmd.domain().unwrap_or_default();
                let before = hv.domain_xml(&name).ok();
                let reason = if before.is_some() {
                    "Settings saved"
                } else {
                    "Created"
                };
                let old = before.clone();
                keep(self.history.as_ref(), before, "Original");
                snapshot_before(hv.as_mut(), &name, snapshot_first.as_deref())
                    .and_then(|()| {
                        volumes.iter().try_for_each(|v| {
                            if let Some(dir) = &v.pool_dir {
                                hv.ensure_dir_pool(&v.pool, dir)?;
                            }
                            match &v.source {
                                Some(src) => hv.import_volume(&v.pool, &v.name, src, &v.format),
                                None => hv.create_volume(&v.pool, &v.name, v.capacity, &v.format),
                            }
                            .map(|path| self.new_volumes.push((path, Instant::now())))
                        })
                    })
                    .and_then(|()| hv.define_xml(xml))
                    .and_then(|()| {
                        self.gpu.remove(&name);
                        let stored = hv.domain_xml(&name)?;
                        keep(self.history.as_ref(), Some(stored.clone()), reason);
                        let running = matches!(
                            hv.state(&name),
                            Ok(PowerState::Running | PowerState::Paused)
                        );
                        let refused = match &old {
                            Some(old) if running => {
                                change_live(hv.as_mut(), &name, old, &stored)
                            }
                            _ => Vec::new(),
                        };
                        (self.emit)(HostEvent::Xml {
                            name: name.clone(),
                            xml: stored,
                        });
                        if !refused.is_empty() {
                            (self.emit)(HostEvent::Failed {
                                name,
                                action: CHANGE_RUNNING_VM,
                                error: format!(
                                    "{}. The change is saved and the VM gets it at its next power on.",
                                    refused.join("; ")
                                ),
                            });
                        }
                        Ok(())
                    })
            }
        };
        if let Err(e) = result {
            (self.emit)(HostEvent::Failed {
                name: cmd.subject().unwrap_or_else(|| "a VM".into()),
                action: cmd.verb(),
                error: e.to_string(),
            });
            // A half-done save (defined but not started) is still a change.
            if matches!(
                cmd,
                HostCommand::ApplyNetwork(_) | HostCommand::DeleteNetwork(_)
            ) && self.networks().is_ok()
            {
                self.resources();
            }
            if matches!(cmd, HostCommand::Storage(_)) && self.storage().is_ok() {
                self.resources();
            }
        }
        if !matches!(
            cmd,
            HostCommand::FetchXml(_)
                | HostCommand::FetchCaps
                | HostCommand::FetchResources
                | HostCommand::Screenshot(_)
                | HostCommand::FetchStats(_)
                | HostCommand::OpenSerial(_)
                | HostCommand::SetUsb { .. }
                | HostCommand::FinishInstall(_)
                | HostCommand::OpenConsole(_)
                | HostCommand::FetchSnapshots(_)
                | HostCommand::FetchNetworks
                | HostCommand::ApplyNetwork(_)
                | HostCommand::DeleteNetwork(_)
                | HostCommand::FetchStorage
                | HostCommand::Storage(_)
                | HostCommand::FetchXmlHistory(_)
                | HostCommand::Probe3d
        ) {
            self.refresh();
        }
    }

    /// Emits the networks and storage pools VM Settings offers.
    /// The host's QEMU's `-device help`, run here or over the
    /// connection's ssh. Asked once; empty if it can't be.
    fn device_help(&self) -> String {
        if let Some(m) = self.device_help.borrow().as_ref() {
            return m.clone();
        }
        let Some(hv) = self.hv.as_deref() else {
            return String::new();
        };
        let uri = hv.uri();
        let path = (crate::connection::Driver::from_uri(uri)
            == Some(crate::connection::Driver::Qemu))
        .then(|| hv.domain_capabilities().ok())
        .flatten()
        .and_then(|x| crate::nic::emulator_path(&x));
        let output = path.and_then(|path| {
            if is_local(uri) {
                std::process::Command::new(&path)
                    .args(["-device", "help"])
                    .output()
                    .ok()
            } else {
                let t = vo_libvirt::tunnel::SshTarget::from_uri(uri)?;
                let mut args = vec!["-o".to_owned(), "ConnectTimeout=10".to_owned()];
                args.extend(vo_libvirt::tunnel::exec_args(
                    &t,
                    &format!("{path} -device help"),
                ));
                std::process::Command::new("ssh").args(args).output().ok()
            }
        });
        let text = output
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        *self.device_help.borrow_mut() = Some(text.clone());
        text
    }

    fn uri(&self) -> String {
        self.hv
            .as_deref()
            .map(|h| h.uri().to_owned())
            .unwrap_or_default()
    }

    /// The QEMU binary libvirt runs on this host, from its domain
    /// capabilities.
    fn emulator(&self) -> Option<String> {
        let hv = self.hv.as_deref()?;
        (crate::connection::Driver::from_uri(hv.uri()) == Some(crate::connection::Driver::Qemu))
            .then(|| hv.domain_capabilities().ok())
            .flatten()
            .and_then(|x| crate::nic::emulator_path(&x))
    }

    /// Whether the host's QEMU has its 3D display devices, and Venus
    /// (from its `-device help`). Asked once per connection.
    fn qemu_3d(&self, help: &str) -> Option<Qemu3d> {
        if let Some(q) = self.qemu_3d.borrow().as_ref() {
            return q.clone();
        }
        let found = self.emulator().filter(|_| !help.is_empty()).map(|path| {
            let gl = crate::nic::gl_devices(help);
            let out = crate::host_3d::run(
                &self.uri(),
                crate::host_3d::VENUS_CHECK,
                &[("QEMU", &path)],
                false,
            )
            .unwrap_or_default();
            let venus = !gl.is_empty() && out.contains("venus=1");
            let wrapper = out.contains("wrapper=1");
            Qemu3d { gl, venus, wrapper }
        });
        *self.qemu_3d.borrow_mut() = Some(found.clone());
        found
    }

    fn resources(&self) {
        let help = self.device_help();
        let qemu_3d = self.qemu_3d(&help);
        let Some(hv) = self.hv.as_deref() else { return };
        let usb = hv.host_usb_devices().unwrap_or_default();
        *self.usb.borrow_mut() = Some(usb.clone());
        (self.emit)(HostEvent::Resources(HostResources {
            networks: hv.networks().unwrap_or_default(),
            pools: hv.storage_pools().unwrap_or_default(),
            pci: hv.host_pci_devices().unwrap_or_default(),
            usb,
            hypervisor_version: hv.hypervisor_version().ok(),
            nic_models: crate::nic::parse_device_help(&help),
            qemu_devices: crate::nic::parse_device_names(&help),
            qemu_3d,
            vulkan: is_local(hv.uri()).then(crate::gpu::vulkan_drivers),
            memory_kib: hv.host_memory_kib().ok(),
            remote: !is_local(hv.uri()),
        }));
    }

    /// Reads the USB list again and sends it if it changed since the last
    /// one sent.
    fn usb_changed(&self) {
        let Some(hv) = self.hv.as_deref() else { return };
        if self.usb.borrow().is_none() {
            return;
        }
        let Ok(list) = hv.host_usb_devices() else {
            return;
        };
        if self.usb.borrow().as_ref() != Some(&list) {
            *self.usb.borrow_mut() = Some(list.clone());
            (self.emit)(HostEvent::UsbDevices(list));
        }
    }

    /// Emits pools, volumes, and which VMs use each image.
    fn storage(&self) -> Result<()> {
        let hv = self.hv.as_deref().expect("connected");
        let pools = hv.storage_pools()?;
        let mut volumes = std::collections::BTreeMap::new();
        for p in pools.iter().filter(|p| p.active) {
            volumes.insert(p.name.clone(), hv.volumes(&p.name).unwrap_or_default());
        }
        let mut vms = Vec::new();
        for d in hv.list_domains()? {
            if let Ok(xml) = hv.domain_xml(&d.name)
                && let Ok(dom) = Domain::parse(&xml)
            {
                let open = !matches!(d.state, PowerState::ShutOff | PowerState::Crashed);
                vms.push((d.name, open, dom));
            }
        }
        let mut users = crate::storage::disk_users(vms.iter().map(|(n, r, d)| (n.as_str(), *r, d)));
        for (vm, running, _) in &vms {
            for snap in hv.snapshots(vm).unwrap_or_default() {
                crate::storage::add_snapshot_files(&mut users, vm, *running, &snap.files);
            }
        }
        (self.emit)(HostEvent::Storage(StorageView {
            pools,
            volumes,
            users,
        }));
        Ok(())
    }

    /// Emits every network's definition, and the host's NICs.
    fn networks(&self) -> Result<()> {
        let hv = self.hv.as_deref().expect("connected");
        let list = hv
            .networks()?
            .into_iter()
            .map(|n| hv.network(&n.name))
            .collect::<Result<Vec<_>>>()?;
        let nics = hv.host_nics().unwrap_or_default();
        let notes = hv.network_notes();
        (self.emit)(HostEvent::Networks { list, nics, notes });
        Ok(())
    }

    /// Emits the VM's saved definitions.
    fn xml_history(&self, name: &str) -> Result<()> {
        let hv = self.hv.as_deref().expect("connected");
        let current = hv.domain_xml(name)?;
        let versions = self
            .history
            .as_ref()
            .map(|h| h.list(&current))
            .unwrap_or_default();
        (self.emit)(HostEvent::XmlHistory {
            name: name.to_owned(),
            versions,
            current,
        });
        Ok(())
    }

    /// Emits the VM's snapshot tree.
    fn snapshots(&self, name: &str) -> Result<()> {
        let hv = self.hv.as_deref().expect("connected");
        let list = hv.snapshots(name)?;
        let current = hv.current_snapshot(name)?;
        (self.emit)(HostEvent::Snapshots {
            name: name.to_owned(),
            list,
            current,
        });
        Ok(())
    }

    fn refresh(&mut self) {
        let Some(hv) = self.hv.as_deref() else {
            return;
        };
        match list_vms(hv, &mut self.gpu) {
            Ok(vms) if self.last.as_ref() != Some(&vms) => {
                self.last = Some(vms.clone());
                (self.emit)(HostEvent::Domains(vms));
            }
            Ok(_) => {}
            // A failed listing usually means the connection dropped.
            Err(e) => self.lost(e),
        }
    }
}

/// Carries out a Virtual Network Editor plan.
fn apply_network(hv: &mut dyn Hypervisor, p: &crate::networks::NetworkPlan) -> Result<()> {
    if let Some(xml) = &p.define {
        hv.define_network(xml)?;
    }
    if p.restart {
        hv.stop_network(&p.name)?;
        hv.start_network(&p.name)?;
    } else if p.start {
        hv.start_network(&p.name)?;
    } else if p.stop {
        hv.stop_network(&p.name)?;
    }
    if let Some(on) = p.autostart {
        hv.set_network_autostart(&p.name, on)?;
    }
    for h in &p.remove_hosts {
        hv.update_network_dhcp_host(&p.name, h, false)?;
    }
    for h in &p.add_hosts {
        hv.update_network_dhcp_host(&p.name, h, true)?;
    }
    Ok(())
}

fn apply_storage(hv: &mut dyn Hypervisor, op: &StorageOp) -> Result<()> {
    match op {
        StorageOp::Create {
            pool,
            name,
            capacity,
            format,
        } => hv.create_volume(pool, name, *capacity, format).map(drop),
        StorageOp::Delete { pool, name } => hv.delete_volume(pool, name),
        StorageOp::Expand {
            pool,
            name,
            capacity,
        } => hv.resize_volume(pool, name, *capacity),
        StorageOp::Copy {
            pool,
            name,
            new_name,
            format,
        } => hv.copy_volume(pool, name, new_name, format).map(drop),
        StorageOp::Compact { pool, name } => {
            // libvirt can't rename, so copy out and back: the VMs keep
            // their path. If it stops halfway the data is in the temp copy.
            let format = hv
                .volumes(pool)?
                .into_iter()
                .find(|v| &v.name == name)
                .map(|v| v.format)
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| "qcow2".into());
            let tmp = format!("{name}.compacting");
            hv.copy_volume(pool, name, &tmp, &format)?;
            hv.delete_volume(pool, name)?;
            hv.copy_volume(pool, &tmp, name, &format)?;
            hv.delete_volume(pool, &tmp)
        }
    }
}

/// Takes snapshot `wanted` of `name` (as `wanted-2`, `-3`... if taken).
/// Adds `xml` to the history. "Original" is only the first version kept:
/// a definition that changed since the last one we saved was changed
/// outside virt-oxide.
/// The action of the [`HostEvent::Failed`] sent when a saved change
/// couldn't be made to the running VM.
pub const CHANGE_RUNNING_VM: &str = "change the running VM";

/// Makes what changed from `old` to `new` (the definition just saved) in
/// the running VM too, where libvirt can: network adapters changed (only
/// what this save changed, onto the adapter as it runs, so a change saved
/// earlier for the next power on isn't sent again), added or removed (by
/// MAC address); disks added or removed and CD/DVD media changed (by
/// target); USB devices passed through or not; less memory than was saved,
/// down from or back up to what the VM started with.
/// Returns what libvirt refused, one line each.
fn change_live(hv: &mut dyn Hypervisor, name: &str, old: &str, new: &str) -> Vec<String> {
    let (Ok(old), Ok(new)) = (Domain::parse(old), Domain::parse(new)) else {
        return Vec::new();
    };
    let differs = old.interfaces() != new.interfaces()
        || old.disks() != new.disks()
        || old.usb_hostdevs() != new.usb_hostdevs()
        || old.memory_kib() != new.memory_kib();
    if !differs {
        return Vec::new();
    }
    let live = match hv
        .live_domain_xml(name)
        .map_err(|e| e.to_string())
        .and_then(|x| Domain::parse(&x).map_err(|e| e.to_string()))
    {
        Ok(live) => live,
        Err(e) => return vec![format!("the running VM's definition couldn't be read: {e}")],
    };
    let mut refused = change_nics_live(hv, name, &old, &new, live.clone());
    refused.extend(change_disks_live(hv, name, &old, &new, &live));
    let (was, now) = (old.usb_hostdevs(), new.usb_hostdevs());
    for &(v, p) in now.iter().filter(|d| !was.contains(d)) {
        if let Err(e) = hv.attach_device_live(name, &usb_hostdev_xml(v, p)) {
            refused.push(format!("USB device {v:04x}:{p:04x}: {e}"));
        }
    }
    for &(v, p) in was.iter().filter(|d| !now.contains(d)) {
        if let Err(e) = hv.detach_device_live(name, &usb_hostdev_xml(v, p)) {
            refused.push(format!("USB device {v:04x}:{p:04x}: {e}"));
        }
    }
    // Settings marks memory up to what was saved as taken at once, and
    // more as waiting for the next power on. The VM may have started
    // with less than was saved: past that, it's refused and said.
    if old.memory_kib() != new.memory_kib() && new.memory_kib() <= old.memory_kib() {
        if new.memory_kib() > live.memory_kib() {
            refused.push(format!(
                "memory: the running VM started with {} MiB and can't have more",
                live.memory_kib() / 1024
            ));
        } else if let Err(e) = hv.set_memory_live(name, new.memory_kib()) {
            refused.push(format!("memory: {e}"));
        }
    }
    refused
}

fn usb_hostdev_xml(vendor: u16, product: u16) -> String {
    format!(
        "<hostdev mode='subsystem' type='usb' managed='yes'><source>\
         <vendor id='0x{vendor:04x}'/><product id='0x{product:04x}'/></source></hostdev>"
    )
}

/// Network adapters: changed, added and removed, matched by MAC address.
fn change_nics_live(
    hv: &mut dyn Hypervisor,
    name: &str,
    old: &Domain,
    new: &Domain,
    mut live: Domain,
) -> Vec<String> {
    let before = old.interfaces();
    let after = new.interfaces();
    let mut refused = Vec::new();
    for (i, nic) in after.iter().enumerate() {
        let Some(mac) = &nic.mac else { continue };
        let Some(was) = before.iter().find(|b| b.mac.as_ref() == Some(mac)) else {
            let Some(xml) = new.device_xml_to_plug("interface", i) else {
                continue;
            };
            if let Err(e) = hv.attach_device_live(name, &xml) {
                refused.push(format!("network adapter {mac}: {e}"));
            }
            continue;
        };
        if was == nic {
            continue;
        }
        let Some((i, mut running)) = live
            .interfaces()
            .into_iter()
            .enumerate()
            .find(|(_, n)| n.mac.as_ref() == Some(mac))
        else {
            continue;
        };
        if was.source != nic.source {
            running.source = nic.source.clone();
        }
        if was.model != nic.model {
            running.model = nic.model.clone();
        }
        if was.link_up != nic.link_up {
            running.link_up = nic.link_up;
        }
        let xml = live
            .set_interface(i, &running)
            .ok()
            .and_then(|()| live.device_xml("interface", i));
        let Some(xml) = xml else { continue };
        if let Err(e) = hv.update_device_live(name, &xml) {
            refused.push(format!("network adapter {mac}: {e}"));
        }
    }
    for was in &before {
        let Some(mac) = &was.mac else { continue };
        if after.iter().any(|n| n.mac.as_ref() == Some(mac)) {
            continue;
        }
        let xml = live
            .interfaces()
            .iter()
            .position(|n| n.mac.as_ref() == Some(mac))
            .and_then(|i| live.device_xml("interface", i));
        let Some(xml) = xml else { continue };
        if let Err(e) = hv.detach_device_live(name, &xml) {
            refused.push(format!("network adapter {mac}: {e}"));
        }
    }
    refused
}

/// Disks, matched by target: added, removed, and media put in or taken
/// out of a CD/DVD or floppy drive.
fn change_disks_live(
    hv: &mut dyn Hypervisor,
    name: &str,
    old: &Domain,
    new: &Domain,
    live: &Domain,
) -> Vec<String> {
    use vo_model::DiskDevice;
    let before = old.disks();
    let after = new.disks();
    let running = live.disks();
    let mut refused = Vec::new();
    for (i, disk) in after.iter().enumerate() {
        let target = &disk.target;
        let was = before.iter().find(|d| d.target == *target);
        let removable = matches!(disk.device, DiskDevice::Cdrom | DiskDevice::Floppy);
        let result = match was {
            // A disk moved to another bus gets another target: it isn't
            // new, and waits for the next power on.
            None if before.iter().any(|b| same_image(b, disk)) => None,
            None => new
                .device_xml_to_plug("disk", i)
                .map(|xml| hv.attach_device_live(name, &xml)),
            Some(was)
                if removable
                    && was.device == disk.device
                    && was.source != disk.source
                    && running.iter().any(|d| d.target == *target) =>
            {
                new.device_xml("disk", i)
                    .map(|xml| hv.update_device_live(name, &xml))
            }
            Some(_) => None,
        };
        if let Some(Err(e)) = result {
            refused.push(format!("disk {target}: {e}"));
        }
    }
    for was in before.iter().filter(|b| {
        !after
            .iter()
            .any(|d| d.target == b.target || same_image(b, d))
    }) {
        let xml = running
            .iter()
            .position(|d| d.target == was.target)
            .and_then(|i| live.device_xml("disk", i));
        let Some(xml) = xml else { continue };
        if let Err(e) = hv.detach_device_live(name, &xml) {
            refused.push(format!("disk {}: {e}", was.target));
        }
    }
    refused
}

/// Two disks with the same image: one disk, its target renamed.
fn same_image(a: &vo_model::Disk, b: &vo_model::Disk) -> bool {
    a.source.is_some() && a.source == b.source && a.device == b.device
}

fn keep(history: Option<&HostXmlHistory>, xml: Option<String>, reason: &str) {
    let (Some(h), Some(xml)) = (history, xml) else {
        return;
    };
    let reason = if reason == "Original" && !h.list(&xml).is_empty() {
        "Changed outside virt-oxide"
    } else {
        reason
    };
    // History is a safety net: failing to write it mustn't stop the save.
    let _ = h.record(&xml, reason);
}

fn snapshot_before(hv: &mut dyn Hypervisor, name: &str, wanted: Option<&str>) -> Result<()> {
    let Some(wanted) = wanted else {
        return Ok(());
    };
    let existing = hv.snapshot_names(name)?;
    let unique = std::iter::once(wanted.to_owned())
        .chain((2..).map(|i| format!("{wanted}-{i}")))
        .find(|n| !existing.contains(n))
        .expect("an unused name exists");
    hv.create_snapshot(
        name,
        &unique,
        "Taken by virt-oxide before changing settings",
    )
}

/// Lists a host's VMs, fetching XML only for domains not already in `gpu`.
pub fn list_vms(h: &dyn Hypervisor, gpu: &mut HashMap<String, bool>) -> Result<Vec<VmNode>> {
    let infos = h.list_domains()?;
    gpu.retain(|name, _| infos.iter().any(|i| &i.name == name));
    let mut vms: Vec<VmNode> = infos
        .into_iter()
        .map(|info| {
            let has_gpu = *gpu.entry(info.name.clone()).or_insert_with(|| {
                h.domain_xml(&info.name)
                    .ok()
                    .and_then(|xml| Domain::parse(&xml).ok())
                    .is_some_and(|d| !d.pci_hostdevs().is_empty())
            });
            VmNode {
                name: info.name,
                state: info.state,
                gpu: has_gpu,
                autostart: info.autostart,
            }
        })
        .collect();
    vms.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(vms)
}

/// Copies powered-off `name` as `new_name`. Copies made before a failure
/// are deleted again, so a failed clone leaves nothing behind.
fn clone_vm(hv: &mut dyn Hypervisor, name: &str, new_name: &str) -> vo_libvirt::Result<()> {
    if hv.state(name)? != PowerState::ShutOff {
        return Err(vo_libvirt::HypervisorError::Libvirt(format!(
            "{name} is running. Power it off first."
        )));
    }
    let xml = hv.domain_xml(name)?;
    let mut made: Vec<(String, String)> = Vec::new();
    let result = (|| {
        for (path, file) in crate::vm_ops::clone_copies(&xml, new_name) {
            let copy = hv.copy_volume_at(&path, &file)?;
            made.push((path, copy));
        }
        let cloned = crate::vm_ops::clone_xml(&xml, new_name, &made)
            .map_err(vo_libvirt::HypervisorError::Libvirt)?;
        hv.define_xml(&cloned)
    })();
    if result.is_err() {
        for (_, copy) in &made {
            let _ = hv.delete_volume_at(copy);
        }
    }
    result
}

/// How long after the worker makes a volume a power on that QEMU can't
/// open it is tried again, and how often.
const NEW_VOLUME: Duration = Duration::from_secs(30);
const NEW_VOLUME_TRIES: u32 = 10;
const NEW_VOLUME_WAIT: Duration = Duration::from_millis(500);

/// Powers on `name`. New VM powers on right after it makes the disk. On
/// Ubuntu 26.04 with ZFS this failed now and then with QEMU unable to open
/// the new zvol ("Permission denied"): AppArmor denied QEMU `/dev/zdN`,
/// and udev made the volume's `/dev/zvol/...` link only after the kernel
/// added the device. Our reading (inferred from those, not traced in
/// libvirt) is that libvirt wrote the VM's profile before the link
/// existed, so the profile lacks the device. libvirt writes the profile
/// again at each start, so a power on that fails that way on a volume
/// made in the last [`NEW_VOLUME`] is tried again.
fn start(
    hv: &mut dyn Hypervisor,
    name: &str,
    new_volumes: &mut Vec<(String, Instant)>,
) -> vo_libvirt::Result<()> {
    new_volumes.retain(|(_, at)| at.elapsed() < NEW_VOLUME);
    let mut tries = 1;
    loop {
        match hv.start(name) {
            Err(e)
                if tries < NEW_VOLUME_TRIES
                    && cant_open_new_volume(&e.to_string(), new_volumes) =>
            {
                tries += 1;
                std::thread::sleep(NEW_VOLUME_WAIT);
            }
            r => return r,
        }
    }
}

/// Whether QEMU said it couldn't open one of `new_volumes`.
fn cant_open_new_volume(error: &str, new_volumes: &[(String, Instant)]) -> bool {
    error.contains("Permission denied")
        && new_volumes
            .iter()
            .any(|(path, _)| error.contains(&format!("Could not open '{path}'")))
}

/// Removes a powered-off VM, then the disk images asked for. A zvol with
/// ZFS snapshots can't be deleted (libvirt only runs a plain `zfs
/// destroy`), so if one is asked for, nothing is removed. A disk that
/// won't go for another reason (already gone, outside any pool) fails the
/// command after the VM itself is gone, so the error names what's left
/// behind.
fn delete_vm(hv: &mut dyn Hypervisor, name: &str, disks: &[String]) -> vo_libvirt::Result<()> {
    if hv.state(name)? != PowerState::ShutOff {
        return Err(vo_libvirt::HypervisorError::Libvirt(format!(
            "{name} is running. Power it off first."
        )));
    }
    let with_snapshots: Vec<String> = disks
        .iter()
        .filter_map(|d| {
            let snaps = hv.zfs_snapshots(d).ok().filter(|s| !s.is_empty())?;
            Some(has_snapshots(d, &snaps))
        })
        .collect();
    if !with_snapshots.is_empty() {
        return Err(vo_libvirt::HypervisorError::Libvirt(format!(
            "{name} was not deleted. ZFS can't delete a volume that has snapshots: {}",
            with_snapshots.join("; ")
        )));
    }
    hv.undefine(name)?;
    let mut left = Vec::new();
    for d in disks {
        if let Err(e) = hv.delete_volume_at(d) {
            let e = e.to_string();
            let snaps = vo_libvirt::zfs_children_in_error(&e);
            left.push(if snaps.is_empty() {
                format!("{d} ({e})")
            } else {
                has_snapshots(d, &snaps)
            });
        }
    }
    if left.is_empty() {
        Ok(())
    } else {
        Err(vo_libvirt::HypervisorError::Libvirt(format!(
            "{name} was removed, but these disks were not deleted: {}",
            left.join("; ")
        )))
    }
}

/// `/dev/zvol/tank0/vm has ZFS snapshots: 2025-12-30, 2026-01-04`.
fn has_snapshots(path: &str, snaps: &[String]) -> String {
    let what = if snaps.len() == 1 {
        "a ZFS snapshot"
    } else {
        "ZFS snapshots"
    };
    format!("{path} has {what}: {}", snaps.join(", "))
}

#[cfg(test)]
mod local_tests {
    #[test]
    fn local_uris() {
        assert!(super::is_local("qemu:///system"));
        assert!(super::is_local("qemu:///session"));
        assert!(!super::is_local("qemu+ssh://will@nas/system"));
        assert!(!super::is_local("qemu://nas/system"));
    }
}
