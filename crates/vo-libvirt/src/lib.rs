//! The [`Hypervisor`] trait that the rest of virt-oxide talks to, with two
//! implementations: [`LibvirtHypervisor`] (real libvirt through the `virt`
//! crate) and [`FakeHypervisor`] (in memory, for tests and UI fixtures).
//!
//! libvirt calls block, so the app runs one `Hypervisor` per host on its own
//! worker thread. Nothing in this crate touches the UI.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use vo_vnc::socket::Socket;

use vo_model::{Domain, PowerState};

pub mod freebsd;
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
    /// The console speaks VNC and SPICE, and the VM only has another kind
    /// of display (`egl-headless`, `dbus`…), or none (`kind` is empty).
    #[error("{name} has no display the console can show (it has {})", if kind.is_empty() { "none" } else { kind })]
    NoVncDisplay { name: String, kind: String },
    /// The VM's video card is `none`: its display has no screen to show.
    #[error("{0} has no video card, so there is no screen to show")]
    NoVideo(String),
}

pub type Result<T> = std::result::Result<T, HypervisorError>;

/// A connection to a VM's display.
#[derive(Debug)]
pub enum Graphics {
    Vnc(Socket),
    Spice(SpiceSockets),
}

/// One connection per SPICE channel. SPICE opens a socket for each.
#[derive(Debug)]
pub struct SpiceSockets {
    pub main: Socket,
    pub display: Socket,
    pub inputs: Socket,
    pub cursor: Socket,
    /// The guest's sound, when the VM has a sound card.
    pub playback: Option<Socket>,
    /// On this machine (libvirt's own sockets), rather than tunnelled.
    pub local: bool,
    /// With SPICE OpenGL, the host render node the VM draws on: its GPU
    /// buffers are read back through the same GPU.
    pub render_node: Option<String>,
}

/// The architecture and machine type to ask domain capabilities about,
/// from `virConnectGetCapabilities`: the host's own architecture, with q35
/// on x86 and libvirt's default machine elsewhere (`virt` on aarch64,
/// where q35 doesn't exist). x86_64 q35 when the host doesn't say.
pub fn domcaps_target(host_caps: &str) -> (String, Option<&'static str>) {
    let arch = xmltree::Element::parse(host_caps.as_bytes())
        .ok()
        .and_then(|root| {
            root.get_child("host")?
                .get_child("cpu")?
                .get_child("arch")?
                .get_text()
                .map(|t| t.trim().to_owned())
        })
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| "x86_64".into());
    let machine = matches!(arch.as_str(), "x86_64" | "i686").then_some("q35");
    (arch, machine)
}

/// Whether a domain's XML gives it a sound card, so its SPICE display
/// has a playback channel to open.
pub fn has_sound_card(xml: &str) -> bool {
    xml.split("<sound").skip(1).any(|rest| {
        let tag = rest.split('>').next().unwrap_or("");
        tag.starts_with([' ', '/']) && !tag.contains("'none'") && !tag.contains("\"none\"")
    })
}

/// One row of the library: enough to draw it without fetching XML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainInfo {
    pub name: String,
    pub uuid: Option<String>,
    pub state: PowerState,
    /// Started when the host boots.
    pub autostart: bool,
}

/// A running VM's counters at one moment. Rates come from the change
/// between two of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DomainStats {
    /// When it was read, in nanoseconds on any steady clock.
    pub at_ns: u64,
    /// CPU time used by all vCPUs since the VM started.
    pub cpu_ns: u64,
    pub vcpus: u32,
    /// Memory the VM has.
    pub memory_kib: u64,
    /// Memory the guest uses, when its balloon driver says.
    pub memory_used_kib: Option<u64>,
    /// Bytes read and written on all disks, received and sent on all
    /// network adapters, since the VM started.
    pub disk_read: u64,
    pub disk_write: u64,
    pub net_rx: u64,
    pub net_tx: u64,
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

/// A virtual network's persistent definition and state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkDef {
    pub xml: String,
    pub active: bool,
    pub autostart: bool,
}

/// A network interface on the host, for bridged and macvtap networks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostNic {
    pub name: String,
    pub mac: Option<String>,
    /// A real NIC rather than a bridge, tap or other virtual device.
    pub physical: bool,
}

/// A storage pool new disks can go in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PoolInfo {
    pub name: String,
    pub active: bool,
    /// Directory of a `dir` pool; `None` for pools without one (LVM, RBD…).
    pub path: Option<String>,
    /// Free bytes.
    pub available: u64,
    /// Total and used bytes.
    pub capacity: u64,
    pub allocation: u64,
    /// libvirt's pool type: `dir`, `logical`, `netfs`, `rbd`…
    pub kind: String,
}

impl PoolInfo {
    /// Its volumes are block devices (ZFS, LVM): raw, with no format to
    /// choose.
    pub fn is_block(&self) -> bool {
        self.path.as_deref().is_some_and(vo_model::is_block_path)
    }

    /// Whether libvirt can make a disk of a given name and size here. It
    /// can't in iSCSI, SCSI and multipath pools, and a `disk` pool's
    /// volumes are partitions, named by the disk.
    pub fn makes_disks(&self) -> bool {
        !matches!(
            self.kind.as_str(),
            "disk" | "iscsi" | "iscsi-direct" | "scsi" | "mpath"
        )
    }
}

/// A disk image (or other volume) in a storage pool.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VolumeInfo {
    pub name: String,
    pub path: String,
    /// `qcow2`, `raw`, `iso`…; empty when libvirt doesn't say.
    pub format: String,
    /// The size the guest sees, in bytes.
    pub capacity: u64,
    /// Bytes it takes on the host.
    pub allocation: u64,
}

/// A PCI device on the host, from libvirt's node devices.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PciDevice {
    /// `0000:03:00.0`.
    pub address: String,
    /// PCI class code: `0x0300xx` display, `0x0403xx` audio, `0x0604xx`
    /// bridge.
    pub class: u32,
    pub vendor: String,
    pub product: String,
    /// The kernel driver bound now (`amdgpu`, `vfio-pci`), if any.
    pub driver: Option<String>,
    /// `None` when the IOMMU is off.
    pub iommu_group: Option<u32>,
    /// Every device in the IOMMU group, itself included.
    pub group: Vec<String>,
    /// Its DRM render node (`/dev/dri/renderD128`), for GPUs.
    pub render_node: Option<String>,
}

/// A USB device plugged into the host.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsbDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    /// Names from the USB ID database; empty when unknown.
    pub vendor: String,
    pub product: String,
    pub bus: u32,
    pub device: u32,
}

impl UsbDevice {
    /// "Logitech, Inc. Unifying Receiver", or the ids when unnamed.
    pub fn label(&self) -> String {
        match (self.vendor.is_empty(), self.product.is_empty()) {
            (true, true) => format!("USB device {:04x}:{:04x}", self.vendor_id, self.product_id),
            (false, true) => format!("{} {:04x}", self.vendor, self.product_id),
            (true, false) => self.product.clone(),
            (false, false) => format!("{} {}", self.vendor, self.product),
        }
    }
}

/// Reads libvirt node-device XML into the host's USB devices, by bus and
/// device number. Root hubs (Linux Foundation's) are left out.
pub fn parse_usb_devices(xmls: &[String]) -> Vec<UsbDevice> {
    use xmltree::Element;
    let mut out: Vec<UsbDevice> = xmls
        .iter()
        .filter_map(|x| Element::parse(x.as_bytes()).ok())
        .filter_map(|dev| {
            let cap = dev
                .children
                .iter()
                .filter_map(|c| c.as_element())
                .find(|c| {
                    c.name == "capability"
                        && c.attributes.get("type").is_some_and(|t| t == "usb_device")
                })?
                .clone();
            let text = |k: &str| {
                cap.get_child(k)
                    .and_then(|e| e.get_text())
                    .map(|t| t.trim().to_owned())
                    .unwrap_or_default()
            };
            let id = |k: &str| {
                cap.get_child(k)?
                    .attributes
                    .get("id")
                    .and_then(|v| u16::from_str_radix(v.trim_start_matches("0x"), 16).ok())
            };
            Some(UsbDevice {
                vendor_id: id("vendor")?,
                product_id: id("product")?,
                vendor: text("vendor"),
                product: text("product"),
                bus: text("bus").parse().unwrap_or(0),
                device: text("device").parse().unwrap_or(0),
            })
        })
        .filter(|d| d.vendor_id != 0x1d6b)
        .collect();
    out.sort_by_key(|d| (d.bus, d.device));
    out
}

/// Reads libvirt node-device XML (PCI and DRM devices) into PCI devices,
/// each with its render node, sorted by address. Others are skipped.
pub fn parse_node_devices(xmls: &[String]) -> Vec<PciDevice> {
    use xmltree::Element;
    let parsed: Vec<Element> = xmls
        .iter()
        .filter_map(|x| Element::parse(x.as_bytes()).ok())
        .collect();
    let text = |e: Option<&Element>| {
        e.and_then(|e| e.get_text())
            .map(|t| t.trim().to_owned())
            .unwrap_or_default()
    };
    let num = |t: &str| {
        let t = t.trim();
        t.strip_prefix("0x")
            .map_or_else(|| t.parse().ok(), |h| u32::from_str_radix(h, 16).ok())
            .unwrap_or(0)
    };
    let attr_num = |e: &Element, k: &str| e.attributes.get(k).map_or(0, |v| num(v));
    let mut out = Vec::new();
    let mut names = std::collections::HashMap::new();
    for dev in &parsed {
        let Some(cap) = dev
            .children
            .iter()
            .filter_map(|c| c.as_element())
            .find(|c| {
                c.name == "capability" && c.attributes.get("type").is_some_and(|t| t == "pci")
            })
        else {
            continue;
        };
        let field = |k: &str| num(&text(cap.get_child(k)));
        let address = format!(
            "{:04x}:{:02x}:{:02x}.{:x}",
            field("domain"),
            field("bus"),
            field("slot"),
            field("function")
        );
        let group_el = cap.get_child("iommuGroup");
        let group = group_el
            .map(|g| {
                g.children
                    .iter()
                    .filter_map(|c| c.as_element())
                    .filter(|a| a.name == "address")
                    .map(|a| {
                        format!(
                            "{:04x}:{:02x}:{:02x}.{:x}",
                            attr_num(a, "domain"),
                            attr_num(a, "bus"),
                            attr_num(a, "slot"),
                            attr_num(a, "function")
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.insert(text(dev.get_child("name")), out.len());
        out.push(PciDevice {
            address,
            class: field("class"),
            vendor: text(cap.get_child("vendor")),
            product: text(cap.get_child("product")),
            driver: Some(text(
                dev.get_child("driver").and_then(|d| d.get_child("name")),
            ))
            .filter(|d| !d.is_empty()),
            iommu_group: group_el.map(|g| attr_num(g, "number")),
            group,
            render_node: None,
        });
    }
    for dev in &parsed {
        let is_render = dev.children.iter().filter_map(|c| c.as_element()).any(|c| {
            c.name == "capability"
                && c.attributes.get("type").is_some_and(|t| t == "drm")
                && text(c.get_child("type")) == "render"
        });
        if !is_render {
            continue;
        }
        let node = dev
            .children
            .iter()
            .filter_map(|c| c.as_element())
            .find(|c| c.name == "devnode" && c.attributes.get("type").is_some_and(|t| t == "dev"))
            .map(|c| text(Some(c)));
        if let (Some(&i), Some(node)) = (names.get(&text(dev.get_child("parent"))), node) {
            out[i].render_node = Some(node);
        }
    }
    out.sort_by(|a, b| a.address.cmp(&b.address));
    out
}

/// One snapshot of a VM, as the snapshot manager shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotInfo {
    pub name: String,
    pub description: String,
    /// The snapshot this one was taken on top of; `None` for a root.
    pub parent: Option<String>,
    /// Seconds since the epoch.
    pub created: i64,
    /// What the VM was doing when it was taken, so what reverting gives.
    pub state: PowerState,
    /// Kept in overlay files next to the disks (UEFI VMs, whose NVRAM
    /// QEMU can't snapshot internally) rather than inside the qcow2.
    pub external: bool,
    /// Image files going back to it needs: its memory file, its disk
    /// overlays and the disks it was taken of (CD/DVD images aside).
    pub files: Vec<String>,
}

impl SnapshotInfo {
    /// Reads `virDomainSnapshotGetXMLDesc` output.
    pub fn from_xml(xml: &str) -> Result<Self> {
        let root = xmltree::Element::parse(xml.as_bytes())
            .map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
        let text = |el: Option<&xmltree::Element>| {
            el.and_then(|e| e.get_text())
                .map(|t| t.trim().to_owned())
                .unwrap_or_default()
        };
        let name = text(root.get_child("name"));
        if name.is_empty() {
            return Err(HypervisorError::InvalidXml(
                "snapshot without a name".into(),
            ));
        }
        let parent = root
            .get_child("parent")
            .map(|p| text(p.get_child("name")))
            .filter(|p| !p.is_empty());
        let state = match text(root.get_child("state")).as_str() {
            "running" => PowerState::Running,
            "paused" | "pmsuspended" => PowerState::Paused,
            _ => PowerState::ShutOff,
        };
        let external_mem = root
            .get_child("memory")
            .and_then(|m| m.attributes.get("snapshot"))
            .is_some_and(|v| v == "external");
        let external_disk = root.get_child("disks").is_some_and(|d| {
            d.children.iter().any(|c| {
                c.as_element()
                    .and_then(|e| e.attributes.get("snapshot"))
                    .is_some_and(|v| v == "external")
            })
        });
        let mut files = Vec::new();
        let mut add = |f: Option<&String>| {
            if let Some(f) = f.filter(|f| !f.is_empty())
                && !files.contains(f)
            {
                files.push(f.clone());
            }
        };
        add(root
            .get_child("memory")
            .and_then(|m| m.attributes.get("file")));
        fn children<'a>(e: Option<&'a xmltree::Element>, tag: &str) -> Vec<&'a xmltree::Element> {
            e.into_iter()
                .flat_map(|e| e.children.iter())
                .filter_map(|c| c.as_element())
                .filter(|c| c.name == tag)
                .collect()
        }
        for d in children(root.get_child("disks"), "disk") {
            add(d.get_child("source").and_then(|s| s.attributes.get("file")));
        }
        let devices = root
            .get_child("domain")
            .and_then(|d| d.get_child("devices"));
        for d in children(devices, "disk") {
            let device = d.attributes.get("device").map_or("disk", String::as_str);
            if device != "cdrom" && device != "floppy" {
                add(d.get_child("source").and_then(|s| s.attributes.get("file")));
            }
        }
        Ok(Self {
            files,
            name,
            description: text(root.get_child("description")),
            parent,
            created: text(root.get_child("creationTime")).parse().unwrap_or(0),
            state,
            external: external_mem || external_disk,
        })
    }
}

/// A screenshot taken by reading one full frame from the VM's VNC
/// display, for drivers without `virDomainScreenshot` (bhyve). PPM, like
/// QEMU's.
pub fn screenshot_over_vnc(stream: Socket) -> Result<Screenshot> {
    let vnc = |e: vo_vnc::VncError| HypervisorError::Libvirt(format!("VNC: {e}"));
    // A guest that never draws must not hang the host's worker.
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut client = vo_vnc::Client::connect(stream).map_err(vnc)?;
    let mut fb = vo_vnc::Framebuffer::new(client.width(), client.height());
    client.request_update(false).map_err(vnc)?;
    loop {
        if let vo_vnc::ServerMessage::Update(rects) = client.read_message().map_err(vnc)? {
            for r in &rects {
                fb.apply(r);
            }
            // A resize comes on its own; the picture follows in the next update.
            if rects
                .iter()
                .all(|r| r.data == vo_vnc::RectData::DesktopSize)
            {
                client.request_update(false).map_err(vnc)?;
                continue;
            }
            break;
        }
    }
    let (w, h) = (fb.width() as usize, fb.height() as usize);
    let mut data = format!("P6\n{w} {h}\n255\n").into_bytes();
    data.reserve(w * h * 3);
    for px in fb.bgra().as_chunks::<4>().0 {
        data.extend([px[2], px[1], px[0]]);
    }
    Ok(Screenshot {
        mime: "image/x-portable-pixmap".into(),
        data,
    })
}

fn no_network(name: &str) -> HypervisorError {
    HypervisorError::Libvirt(format!("no network named {name}"))
}

fn network_name(xml: &str) -> Result<String> {
    vo_model::network::Network::parse(xml)
        .map(|n| n.name().to_owned())
        .map_err(|e| HypervisorError::InvalidXml(e.to_string()))
}

fn unsupported(what: &str) -> HypervisorError {
    HypervisorError::Libvirt(format!("this host can't {what}"))
}

/// `<domainsnapshot>` XML for an external snapshot of a VM whose live
/// definition is `domain_xml`: each hard disk gets an overlay next to it,
/// CD/DVD drives are left out, and a running VM's memory is saved to
/// `<vm>.<snapshot>.mem` beside its first disk.
pub fn external_snapshot_xml(
    domain_xml: &str,
    snapshot: &str,
    description: &str,
    running: bool,
) -> Result<String> {
    let domain = vo_model::Domain::parse(domain_xml)
        .map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
    let disks = domain.disks();
    let mut out = format!(
        "<domainsnapshot><name>{}</name><description>{}</description>",
        esc(snapshot),
        esc(description)
    );
    let dir = disks
        .iter()
        .filter(|d| d.device == vo_model::DiskDevice::Disk)
        .find_map(|d| d.source.as_deref())
        .and_then(|p| std::path::Path::new(p).parent())
        .map(|p| p.display().to_string());
    match (running, dir) {
        (true, Some(dir)) => out.push_str(&format!(
            "<memory snapshot='external' file='{}'/>",
            esc(&format!(
                "{dir}/{}.{}.mem",
                domain.name(),
                file_safe(snapshot)
            ))
        )),
        (true, None) => {
            return Err(HypervisorError::Libvirt(
                "a running VM without disks has nowhere to keep a snapshot".into(),
            ));
        }
        (false, _) => out.push_str("<memory snapshot='no'/>"),
    }
    out.push_str("<disks>");
    for d in &disks {
        match (&d.device, &d.source) {
            (vo_model::DiskDevice::Disk, Some(src)) => {
                // "win11.qcow2" gets "win11.<snapshot>.qcow2" beside it.
                let path = std::path::Path::new(src);
                let stem = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| domain.name().to_owned());
                let overlay = path.with_file_name(format!("{stem}.{}.qcow2", file_safe(snapshot)));
                out.push_str(&format!(
                    "<disk name='{}' snapshot='external'><source file='{}'/></disk>",
                    esc(&d.target),
                    esc(&overlay.display().to_string())
                ));
            }
            _ => out.push_str(&format!("<disk name='{}' snapshot='no'/>", esc(&d.target))),
        }
    }
    out.push_str("</disks></domainsnapshot>");
    Ok(out)
}

/// A snapshot name as part of a file name: letters, digits, `.`, `_` and
/// `-` stay, anything else becomes `-`.
fn file_safe(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&apos;")
}

/// Called from libvirt's event thread when something on the host changed.
pub type Notify = Box<dyn Fn() + Send + Sync>;

/// A connection to one host.
/// The ZFS dataset of a zvol's device path (`/dev/zvol/tank0/vm` is
/// `tank0/vm`, on Linux and FreeBSD alike), or `None` for anything else.
pub fn zvol_dataset(path: &str) -> Option<&str> {
    path.strip_prefix("/dev/zvol/").filter(|d| !d.is_empty())
}

/// The snapshots named in a failed `zfs destroy`'s complaint that the
/// volume has children (`tank0/vm@2025-12-30` is `2025-12-30`). Empty when
/// the error is about something else.
pub fn zfs_children_in_error(error: &str) -> Vec<String> {
    if !error.contains("has children") {
        return Vec::new();
    }
    error
        .split(|c: char| c.is_whitespace() || c == ')' || c == '(')
        .filter_map(|w| w.split_once('@').map(|(_, s)| s.to_owned()))
        .filter(|s| !s.is_empty())
        .collect()
}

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
    /// Asks the guest to restart.
    fn reboot(&mut self, _name: &str) -> Result<()> {
        Err(HypervisorError::Libvirt(
            "this connection can't restart VMs".into(),
        ))
    }
    /// Presses the reset button.
    fn reset(&mut self, _name: &str) -> Result<()> {
        Err(HypervisorError::Libvirt(
            "this connection can't reset VMs".into(),
        ))
    }
    /// Renames a VM that isn't running.
    fn rename(&mut self, _name: &str, _new_name: &str) -> Result<()> {
        Err(HypervisorError::Libvirt(
            "this connection can't rename VMs".into(),
        ))
    }
    /// The running VM's first serial console, as a byte stream: what the
    /// guest writes comes out, what's written goes to the guest.
    fn open_serial(&self, _name: &str) -> Result<Socket> {
        Err(unsupported("open serial consoles"))
    }
    /// The running VM's counters, for live usage graphs.
    fn stats(&self, _name: &str) -> Result<DomainStats> {
        Err(unsupported("read usage counters"))
    }
    /// The running VM's live definition: what it runs with now, which can
    /// differ from [`Self::domain_xml`] until its next power on.
    fn live_domain_xml(&self, name: &str) -> Result<String> {
        self.domain_xml(name)
    }
    /// Changes one device of the running VM to `xml` (an `<interface>`,
    /// found by its MAC address), leaving its definition alone.
    fn update_device_live(&mut self, _name: &str, _xml: &str) -> Result<()> {
        Err(unsupported("change a running VM's devices"))
    }
    /// Plugs device `xml` (a `<disk>`, `<interface>` or `<hostdev>`) into
    /// the running VM, leaving its definition alone.
    fn attach_device_live(&mut self, _name: &str, _xml: &str) -> Result<()> {
        Err(unsupported("plug devices into a running VM"))
    }
    /// Unplugs device `xml` from the running VM, leaving its definition
    /// alone.
    fn detach_device_live(&mut self, _name: &str, _xml: &str) -> Result<()> {
        Err(unsupported("unplug devices from a running VM"))
    }
    /// Gives the running VM `kib` of memory through its balloon: no more
    /// than the `<memory>` it started with.
    fn set_memory_live(&mut self, _name: &str, _kib: u64) -> Result<()> {
        Err(unsupported("change a running VM's memory"))
    }
    /// Plugs host USB device `vendor:product` into the VM, or unplugs it:
    /// now if it runs, and in its definition.
    fn set_usb_hostdev(
        &mut self,
        _name: &str,
        _vendor: u16,
        _product: u16,
        _on: bool,
    ) -> Result<()> {
        Err(unsupported("plug in USB devices"))
    }
    /// Starts the VM when the host boots, or stops doing so.
    fn set_autostart(&mut self, _name: &str, _on: bool) -> Result<()> {
        Err(HypervisorError::Libvirt(
            "this connection can't change autostart".into(),
        ))
    }
    /// Copies the volume at `path` (a disk image) as `new_name` in its
    /// own pool and format. Returns the copy's path.
    fn copy_volume_at(&mut self, _path: &str, _new_name: &str) -> Result<String> {
        Err(unsupported("copy disk images"))
    }
    /// Copies the volume at `path` (a disk image, in its own format) to
    /// `dest` on this computer, holes left as holes.
    fn download_volume_at(&mut self, _path: &str, _dest: &std::path::Path) -> Result<()> {
        Err(unsupported("download disk images"))
    }
    /// Deletes the storage volume at `path` (a disk image).
    fn delete_volume_at(&mut self, _path: &str) -> Result<()> {
        Err(HypervisorError::Libvirt(
            "this connection can't delete disk images".into(),
        ))
    }
    /// The ZFS snapshots of the zvol at `path` (their names after the
    /// `@`), oldest first; empty for anything that isn't a zvol. libvirt
    /// can't delete a zvol that has them and can't list them, so they're
    /// read with `zfs list` on the host.
    fn zfs_snapshots(&self, _path: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    /// Unfreezes a paused guest.
    fn resume(&mut self, name: &str) -> Result<()>;
    /// `virConnectGetDomainCapabilities` XML for KVM (else emulation) on
    /// the host's own architecture: q35 on x86, `virt` on aarch64.
    fn domain_capabilities(&self) -> Result<String>;
    /// Takes a snapshot named `snapshot` of domain `name`.
    fn create_snapshot(&mut self, name: &str, snapshot: &str, description: &str) -> Result<()>;
    /// The domain's snapshots, oldest first.
    fn snapshots(&self, name: &str) -> Result<Vec<SnapshotInfo>>;
    /// The snapshot the VM's current state descends from ("You are here"
    /// hangs off it), if any.
    fn current_snapshot(&self, name: &str) -> Result<Option<String>>;
    /// Puts the VM back to `snapshot`: disks, and memory if it was taken
    /// running. What happened since is lost.
    fn revert_snapshot(&mut self, name: &str, snapshot: &str) -> Result<()>;
    /// Deletes `snapshot`, merging its data into what came after. Its
    /// children move up to its parent, or are deleted too with `children`.
    fn delete_snapshot(&mut self, name: &str, snapshot: &str, children: bool) -> Result<()>;
    /// Names of the domain's snapshots, oldest first.
    fn snapshot_names(&self, name: &str) -> Result<Vec<String>> {
        Ok(self.snapshots(name)?.into_iter().map(|s| s.name).collect())
    }
    /// The running VM's first screen.
    fn screenshot(&self, name: &str) -> Result<Screenshot>;
    /// Connections to the running VM's display, already past its
    /// password: its VNC display if it has one, else its SPICE display.
    fn open_graphics(&self, name: &str) -> Result<Graphics>;
    fn networks(&self) -> Result<Vec<NetworkInfo>>;
    fn storage_pools(&self) -> Result<Vec<PoolInfo>>;
    /// A network's persistent definition, whether it runs, and whether it
    /// starts with the host.
    fn network(&self, _name: &str) -> Result<NetworkDef> {
        Err(unsupported("read virtual networks"))
    }
    /// Defines a new network or replaces a definition. A running network
    /// keeps its old settings until restarted.
    fn define_network(&mut self, _xml: &str) -> Result<()> {
        Err(unsupported("change virtual networks"))
    }
    fn start_network(&mut self, _name: &str) -> Result<()> {
        Err(unsupported("start virtual networks"))
    }
    fn stop_network(&mut self, _name: &str) -> Result<()> {
        Err(unsupported("stop virtual networks"))
    }
    fn undefine_network(&mut self, _name: &str) -> Result<()> {
        Err(unsupported("remove virtual networks"))
    }
    fn set_network_autostart(&mut self, _name: &str, _on: bool) -> Result<()> {
        Err(unsupported("change virtual networks"))
    }
    /// Adds (or with `add` false, removes) a DHCP reservation, given as a
    /// `<host mac name ip/>` element, in the definition and, if the network
    /// runs, live, without restarting it.
    fn update_network_dhcp_host(&mut self, _name: &str, _host: &str, _add: bool) -> Result<()> {
        Err(unsupported("change virtual networks"))
    }
    /// The host's network interfaces.
    fn host_nics(&self) -> Result<Vec<HostNic>> {
        Ok(Vec::new())
    }
    /// What's wrong with the host's networking that libvirt won't say,
    /// as sentences for the user: pf on FreeBSD.
    fn network_notes(&self) -> Vec<String> {
        Vec::new()
    }
    /// The host's PCI devices with IOMMU groups and render nodes.
    fn host_pci_devices(&self) -> Result<Vec<PciDevice>> {
        Ok(Vec::new())
    }
    /// USB devices plugged into the host, for passthrough.
    fn host_usb_devices(&self) -> Result<Vec<UsbDevice>> {
        Ok(Vec::new())
    }
    /// The hypervisor's version as libvirt counts it (major × 1,000,000 +
    /// minor × 1,000 + micro): QEMU's, under the QEMU driver.
    fn hypervisor_version(&self) -> Result<u64> {
        Err(HypervisorError::Libvirt("version unknown".into()))
    }
    /// The host's physical memory in KiB, for sanity checks on how much a
    /// VM is given.
    fn host_memory_kib(&self) -> Result<u64> {
        Err(HypervisorError::Libvirt("host memory unknown".into()))
    }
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
    /// The volumes in `pool`, sorted by name, after re-reading the pool so
    /// files made outside libvirt show up.
    /// Makes `name` a running directory pool: starts it if it's defined
    /// but inactive, or defines and builds it at `dir` if it's missing.
    /// Either way it starts with the host from then on.
    fn ensure_dir_pool(&mut self, name: &str, _dir: &str) -> Result<()> {
        Err(HypervisorError::Libvirt(format!(
            "this host can't set up the storage pool {name}"
        )))
    }

    fn volumes(&self, _pool: &str) -> Result<Vec<VolumeInfo>> {
        Err(unsupported("list storage volumes"))
    }
    /// Deletes a volume and its data.
    fn delete_volume(&mut self, _pool: &str, _name: &str) -> Result<()> {
        Err(unsupported("delete storage volumes"))
    }
    /// Grows a volume to `capacity` bytes. Shrinking is refused.
    fn resize_volume(&mut self, _pool: &str, _name: &str, _capacity: u64) -> Result<()> {
        Err(unsupported("resize storage volumes"))
    }
    /// Copies a volume within its pool as `new_name` in `format`, which
    /// also drops unused space from a qcow2. Returns the copy's path.
    fn copy_volume(
        &mut self,
        _pool: &str,
        _name: &str,
        _new_name: &str,
        _format: &str,
    ) -> Result<String> {
        Err(unsupported("copy storage volumes"))
    }
    /// Calls `notify` whenever a domain starts, stops, pauses, is defined…
    /// or the connection drops. Returns false if this host can't, in which
    /// case the caller keeps polling.
    fn watch(&mut self, _notify: Notify) -> bool {
        false
    }
    /// Calls `notify` whenever a device is plugged into the host or
    /// removed from it. Returns false if this host can't, in which case
    /// the caller keeps polling.
    fn watch_devices(&mut self, _notify: Notify) -> bool {
        false
    }
}

/// One fake SPICE display's record of what its console sent.
type SpiceLog = Arc<Mutex<Vec<vo_spice::fake::Input>>>;

/// Moves a fake SPICE guest's cursor (kept to hold its channel open).
type CursorMover = std::sync::mpsc::Sender<(i16, i16)>;

/// In-memory hypervisor. Domains keep their XML exactly as defined.
#[derive(Clone, Default)]
pub struct FakeHypervisor {
    uri: String,
    domains: BTreeMap<String, (String, PowerState)>,
    /// Each domain's snapshots, oldest first, with the XML they saved.
    snapshots: BTreeMap<String, Vec<(SnapshotInfo, String)>>,
    current: BTreeMap<String, String>,
    clock: i64,
    domcaps: Option<String>,
    screens: BTreeMap<String, Screenshot>,
    consoles: Arc<Mutex<BTreeMap<String, vo_vnc::fake::InputLog>>>,
    /// Server ends of open consoles, closed when the VM stops (as QEMU's
    /// display goes away with it).
    displays: Arc<Mutex<BTreeMap<String, Vec<Socket>>>>,
    /// Networks by name: definition, running, autostart.
    networks: BTreeMap<String, NetworkDef>,
    nics: Vec<HostNic>,
    pci: Vec<PciDevice>,
    pools: Vec<PoolInfo>,
    /// Volumes by pool, in the order they were made.
    volumes: Vec<(String, VolumeInfo)>,
    /// (pool, name, source) of each imported volume.
    imports: Vec<(String, String, String)>,
    watchers: Arc<Mutex<Vec<Notify>>>,
    device_watchers: Arc<Mutex<Vec<Notify>>>,
    /// The host sends no events, so it's polled.
    no_events: bool,
    /// Text SPICE guests copy once their consoles open, as spice-vdagent
    /// would offer it.
    guest_clipboard: Option<String>,
    /// SPICE displays offer only server mouse mode (no tablet, no agent).
    server_mouse_only: bool,
    /// VNC displays take SetDesktopSize, as QEMU's do with virtio-gpu.
    resizable_vnc: bool,
    /// SPICE guests send a cursor shape, as with virtio-gpu's hardware
    /// cursor; the senders keep their cursor channels open.
    guest_cursor: bool,
    cursor_movers: Arc<Mutex<Vec<CursorMover>>>,
    /// What SPICE consoles sent, by VM name.
    spice_logs: Arc<Mutex<BTreeMap<String, SpiceLog>>>,
    restarts: Arc<Mutex<Vec<(String, &'static str)>>>,
    /// Each running VM's live definition: what it was started with, plus
    /// live device changes. Shared by clones of the fake.
    live: Arc<Mutex<BTreeMap<String, String>>>,
    autostart: BTreeSet<String>,
    stat_reads: Arc<std::sync::atomic::AtomicU64>,
    usb: Vec<UsbDevice>,
    /// The host's memory in KiB, if the fixture says.
    host_memory_kib: Option<u64>,
    /// Paths of volumes downloaded, shared by clones of the fake.
    downloads: Arc<Mutex<Vec<String>>>,
    /// The connection holds while this is true (see [`Self::with_line`]).
    line: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// ZFS snapshots by zvol path.
    zfs_snapshots: BTreeMap<String, Vec<String>>,
    /// Why `zfs list` fails, by zvol path.
    zfs_unreadable: BTreeMap<String, String>,
    /// How many more starts fail as QEMU does with a new block volume
    /// before udev has linked it (see [`Self::with_unlinked_volumes`]).
    unlinked_starts: usize,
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

    /// The connection holds while `up` is true. Once it's false, listing
    /// VMs fails as it does when libvirt's connection drops.
    pub fn with_line(mut self, up: Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.line = Some(up);
        self
    }

    /// The next `starts` power ons after a volume is made fail as they do
    /// on an AppArmor host when libvirt starts the VM before udev has made
    /// the new block volume's link: QEMU can't open the volume.
    pub fn with_unlinked_volumes(mut self, starts: usize) -> Self {
        self.unlinked_starts = starts;
        self
    }

    /// Builder for fixtures: what `screenshot` returns for `name` while it
    /// runs. Without one, a running fake VM shows a 4x3 black PPM.
    pub fn with_screenshot(mut self, name: &str, shot: Screenshot) -> Self {
        self.screens.insert(name.to_owned(), shot);
        self
    }

    /// Builder for fixtures: the zvol at `path` has these ZFS snapshots,
    /// so deleting it fails as libvirt's plain `zfs destroy` does.
    pub fn with_zfs_snapshots(mut self, path: &str, names: &[&str]) -> Self {
        let names = names.iter().map(|n| (*n).to_owned()).collect();
        self.zfs_snapshots.insert(path.to_owned(), names);
        self
    }

    /// Builder for fixtures: `zfs list` fails for the zvol at `path`
    /// (whatever snapshots it has).
    pub fn with_zfs_unreadable(mut self, path: &str, error: &str) -> Self {
        self.zfs_unreadable
            .insert(path.to_owned(), error.to_owned());
        self
    }

    /// Builder for fixtures: a USB device plugged into the host.
    pub fn with_usb_device(mut self, dev: UsbDevice) -> Self {
        self.usb.push(dev);
        self
    }

    /// Builder for fixtures: the host sends no events, neither for its VMs
    /// nor when devices are plugged in or removed.
    pub fn without_events(mut self) -> Self {
        self.no_events = true;
        self
    }

    /// Builder for fixtures: the host's physical memory, in KiB.
    pub fn with_host_memory_kib(mut self, kib: u64) -> Self {
        self.host_memory_kib = Some(kib);
        self
    }

    /// Builder for fixtures: a virtual network.
    pub fn with_network(mut self, name: &str, active: bool) -> Self {
        // NAT networks on virbr0, virbr1... with subnets 192.168.122.0/24,
        // 192.168.123.0/24...
        let n = self.networks.len();
        let xml = format!(
            "<network><name>{name}</name><forward mode='nat'/>\
             <bridge name='virbr{n}' stp='on' delay='0'/>\
             <ip address='192.168.{net}.1' netmask='255.255.255.0'><dhcp>\
             <range start='192.168.{net}.2' end='192.168.{net}.254'/></dhcp></ip></network>",
            net = 122 + n
        );
        self.networks.insert(
            name.to_owned(),
            NetworkDef {
                xml,
                active,
                autostart: active,
            },
        );
        self
    }

    /// Builder for fixtures: a network with this exact definition.
    pub fn with_network_xml(mut self, xml: &str, active: bool) -> Self {
        let name = network_name(xml).expect("fixture network has a name");
        self.networks.insert(
            name,
            NetworkDef {
                xml: xml.to_owned(),
                active,
                autostart: active,
            },
        );
        self
    }

    /// Builder for fixtures: a network interface on the host.
    pub fn with_host_nic(mut self, name: &str, physical: bool) -> Self {
        self.nics.push(HostNic {
            name: name.to_owned(),
            mac: None,
            physical,
        });
        self
    }

    /// Builder for fixtures: a PCI device on the host.
    pub fn with_pci_device(mut self, dev: PciDevice) -> Self {
        self.pci.push(dev);
        self.pci.sort_by(|a, b| a.address.cmp(&b.address));
        self
    }

    /// Builder for fixtures: an active directory pool.
    pub fn with_pool(mut self, name: &str, path: &str, available: u64) -> Self {
        self.pools.push(PoolInfo {
            name: name.to_owned(),
            active: true,
            path: Some(path.to_owned()),
            available,
            capacity: available,
            allocation: 0,
            kind: "dir".into(),
        });
        self
    }

    /// Builder for fixtures: a directory pool that's defined but not
    /// started.
    pub fn with_inactive_pool(mut self, name: &str, path: &str) -> Self {
        self = self.with_pool(name, path, 0);
        self.pools.last_mut().expect("just added").active = false;
        self
    }

    /// Builder for fixtures: an existing volume in `pool`.
    pub fn with_volume(
        mut self,
        pool: &str,
        name: &str,
        format: &str,
        capacity: u64,
        allocation: u64,
    ) -> Self {
        let dir = self.pool_dir(pool).expect("fixture pool exists");
        self.volumes.push((
            pool.to_owned(),
            VolumeInfo {
                name: name.to_owned(),
                path: format!("{dir}/{name}"),
                format: format.to_owned(),
                capacity,
                allocation,
            },
        ));
        self
    }

    fn pool_dir(&self, pool: &str) -> Result<String> {
        let p = self
            .pools
            .iter()
            .find(|p| p.name == pool)
            .ok_or_else(|| HypervisorError::Libvirt(format!("no storage pool named {pool}")))?;
        Ok(p.path.clone().unwrap_or_else(|| format!("/{pool}")))
    }

    fn volume_index(&self, pool: &str, name: &str) -> Result<usize> {
        self.pool_dir(pool)?;
        self.volumes
            .iter()
            .position(|(p, v)| p == pool && v.name == name)
            .ok_or_else(|| {
                HypervisorError::Libvirt(format!("no storage volume named {name} in {pool}"))
            })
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

    /// Plugs a USB device into the host and tells device watchers, as
    /// libvirt does: once for the device and once for its interface.
    pub fn plug_usb_device(&mut self, dev: UsbDevice) {
        self.usb.push(dev);
        self.tell_device_watchers(2);
    }

    /// Unplugs the host's USB devices with this vendor and product, and
    /// tells device watchers as [`Self::plug_usb_device`] does.
    pub fn unplug_usb_device(&mut self, vendor: u16, product: u16) {
        self.usb
            .retain(|d| (d.vendor_id, d.product_id) != (vendor, product));
        self.tell_device_watchers(2);
    }

    fn tell_device_watchers(&self, times: usize) {
        for _ in 0..times {
            for w in self.device_watchers.lock().expect("watchers").iter() {
                w();
            }
        }
    }

    /// Volumes in every pool, as (pool, name).
    pub fn created_volumes(&self) -> Vec<(String, String)> {
        self.volumes
            .iter()
            .map(|(p, v)| (p.clone(), v.name.clone()))
            .collect()
    }

    /// Paths of the volumes downloaded with `download_volume_at`, by this
    /// fake or any clone of it.
    pub fn downloads(&self) -> Vec<String> {
        self.downloads.lock().expect("downloads").clone()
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
        if matches!(state, PowerState::Running | PowerState::Paused) {
            self.live
                .lock()
                .expect("live")
                .insert(name.clone(), xml.to_owned());
        }
        self.domains.insert(name, (xml.to_owned(), state));
        self
    }

    /// The running VM's live definition, or `None` when it isn't running.
    pub fn live_xml(&self, name: &str) -> Option<String> {
        self.live.lock().expect("live").get(name).cloned()
    }

    /// Every restart and reset asked of a VM, as (VM, "reboot" or "reset").
    pub fn restarts(&self) -> Vec<(String, &'static str)> {
        self.restarts.lock().expect("restarts").clone()
    }

    /// SPICE guests run spice-vdagent and copy `text` once a console opens.
    pub fn with_guest_clipboard(mut self, text: &str) -> Self {
        self.guest_clipboard = Some(text.to_owned());
        self
    }

    /// VNC displays change to the size the console asks for, as a guest
    /// with virtio-gpu does under QEMU 6.0 and later.
    pub fn with_resizable_vnc(mut self) -> Self {
        self.resizable_vnc = true;
        self
    }

    /// SPICE displays offer only server (relative) mouse mode, as QEMU
    /// does for a guest with no USB tablet and no agent.
    pub fn with_server_mouse_only(mut self) -> Self {
        self.server_mouse_only = true;
        self
    }

    /// SPICE guests send their cursor's shape on the cursor channel (a
    /// 4x4 white square), as virtio-gpu's hardware cursor does.
    pub fn with_guest_cursor(mut self) -> Self {
        self.guest_cursor = true;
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

    /// Everything `name`'s SPICE consoles sent so far, agent messages too.
    pub fn spice_input(&self, name: &str) -> Vec<vo_spice::fake::Input> {
        let logs = self.spice_logs.lock().expect("spice logs");
        logs.get(name)
            .map(|log| log.lock().expect("input log").clone())
            .unwrap_or_default()
    }

    fn get(&self, name: &str) -> Result<&(String, PowerState)> {
        self.domains
            .get(name)
            .ok_or_else(|| HypervisorError::NoSuchDomain(name.to_owned()))
    }

    fn restart(&mut self, name: &str, how: &'static str) -> Result<()> {
        if self.state(name)? != PowerState::Running {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        self.restarts
            .lock()
            .expect("restarts")
            .push((name.to_owned(), how));
        Ok(())
    }

    fn set_state(&mut self, name: &str, state: PowerState) -> Result<()> {
        let entry = self
            .domains
            .get_mut(name)
            .ok_or_else(|| HypervisorError::NoSuchDomain(name.to_owned()))?;
        entry.1 = state;
        let mut live = self.live.lock().expect("live");
        if state == PowerState::ShutOff {
            live.remove(name);
        } else if !live.contains_key(name) {
            live.insert(name.to_owned(), entry.0.clone());
        }
        Ok(())
    }
}

impl Hypervisor for FakeHypervisor {
    fn uri(&self) -> &str {
        &self.uri
    }

    fn list_domains(&self) -> Result<Vec<DomainInfo>> {
        if self
            .line
            .as_ref()
            .is_some_and(|up| !up.load(std::sync::atomic::Ordering::SeqCst))
        {
            return Err(HypervisorError::Libvirt(
                "Cannot recv data: Connection reset by peer".into(),
            ));
        }
        Ok(self
            .domains
            .iter()
            .map(|(name, (xml, state))| DomainInfo {
                name: name.clone(),
                uuid: Domain::parse(xml)
                    .ok()
                    .and_then(|d| d.uuid().map(str::to_owned)),
                state: *state,
                autostart: self.autostart.contains(name),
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
        self.current.remove(name);
        self.domains
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| HypervisorError::NoSuchDomain(name.to_owned()))
    }

    fn start(&mut self, name: &str) -> Result<()> {
        if self.state(name)? == PowerState::Running {
            return Err(HypervisorError::AlreadyRunning(name.to_owned()));
        }
        if self.unlinked_starts > 0
            && let Some((_, v)) = self.volumes.last()
        {
            self.unlinked_starts -= 1;
            return Err(HypervisorError::Libvirt(format!(
                "internal error: process exited while connecting to monitor: \
                 qemu-system-x86_64: -blockdev {{\"driver\":\"host_device\",\"filename\":\"{0}\"}}: \
                 Could not open '{0}': Permission denied",
                v.path
            )));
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

    fn reboot(&mut self, name: &str) -> Result<()> {
        self.restart(name, "reboot")
    }

    fn reset(&mut self, name: &str) -> Result<()> {
        self.restart(name, "reset")
    }

    fn open_serial(&self, name: &str) -> Result<Socket> {
        if !matches!(self.state(name)?, PowerState::Running | PowerState::Paused) {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        // As libvirt answers a VM with no serial port or console.
        let xml = self.domain_xml(name)?;
        if !xml.contains("<serial") && !xml.contains("<console") {
            return Err(HypervisorError::Libvirt(
                "internal error: cannot find character device <null>".into(),
            ));
        }
        // A getty that echoes what's typed.
        let (ours, mut guest) =
            vo_vnc::socket::pair().map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let prompt = format!("\r\n{name} login: ");
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            if guest.write_all(prompt.as_bytes()).is_err() {
                return;
            }
            let mut buf = [0u8; 256];
            while let Ok(n) = guest.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let echo: Vec<u8> = buf[..n]
                    .iter()
                    .flat_map(|&b| {
                        if b == b'\r' {
                            vec![b'\r', b'\n']
                        } else {
                            vec![b]
                        }
                    })
                    .collect();
                if guest.write_all(&echo).is_err() {
                    break;
                }
            }
        });
        Ok(ours)
    }

    fn stats(&self, name: &str) -> Result<DomainStats> {
        if !matches!(self.state(name)?, PowerState::Running | PowerState::Paused) {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        // A steady made-up load: each read is a second on, with a quarter
        // of the vCPUs busy, 1 MiB of disk and 256 KiB of network traffic.
        let tick = self
            .stat_reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let d = Domain::parse(&self.domain_xml(name)?).ok();
        let vcpus = d.as_ref().map_or(1, |d| d.vcpus().max(1));
        let memory_kib = d.as_ref().map_or(1 << 20, |d| d.memory_kib());
        Ok(DomainStats {
            at_ns: tick * 1_000_000_000,
            cpu_ns: tick * u64::from(vcpus) * 250_000_000,
            vcpus,
            memory_kib,
            memory_used_kib: Some(memory_kib * 2 / 5),
            disk_read: tick << 20,
            disk_write: 0,
            net_rx: tick * (192 << 10),
            net_tx: tick * (64 << 10),
        })
    }

    fn live_domain_xml(&self, name: &str) -> Result<String> {
        match self.live_xml(name) {
            Some(xml) => Ok(xml),
            None => self.domain_xml(name),
        }
    }

    /// Changes an `<interface>` as QEMU does: its connection between
    /// networks and bridges and its link state, never its model or a
    /// user-mode or macvtap connection. Changes the media in a CD/DVD or
    /// floppy drive, never a hard disk's image.
    fn update_device_live(&mut self, name: &str, xml: &str) -> Result<()> {
        let mut live = self.live.lock().expect("live");
        let current = live
            .get(name)
            .ok_or_else(|| HypervisorError::Libvirt("domain is not running".into()))?;
        let mut d = Domain::parse(current).map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let wrapped = fake_device(xml)?;
        if let Some(disk) = wrapped.disks().into_iter().next() {
            let (i, old) = d
                .disks()
                .into_iter()
                .enumerate()
                .find(|(_, x)| x.target == disk.target)
                .ok_or_else(|| HypervisorError::Libvirt("target disk not found".into()))?;
            if old.device != disk.device
                || !matches!(
                    disk.device,
                    vo_model::DiskDevice::Cdrom | vo_model::DiskDevice::Floppy
                )
            {
                return Err(HypervisorError::Libvirt(
                    "Operation not supported: disk device type 'disk' cannot be updated".into(),
                ));
            }
            d.replace_device_xml("disk", i, xml)
                .map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
            live.insert(name.to_owned(), d.to_xml());
            return Ok(());
        }
        let new = wrapped
            .interfaces()
            .into_iter()
            .next()
            .ok_or_else(|| HypervisorError::InvalidXml("not an <interface>".into()))?;
        let (i, old) = d
            .interfaces()
            .into_iter()
            .enumerate()
            .find(|(_, n)| n.mac.is_some() && n.mac == new.mac)
            .ok_or_else(|| {
                HypervisorError::Libvirt("matching network device was not found".into())
            })?;
        if old.model != new.model {
            return Err(HypervisorError::Libvirt(
                "Operation not supported: cannot modify network device model".into(),
            ));
        }
        let bridged = |s: &vo_model::NetSource| {
            matches!(
                s,
                vo_model::NetSource::Network(_) | vo_model::NetSource::Bridge(_)
            )
        };
        if old.source != new.source && !(bridged(&old.source) && bridged(&new.source)) {
            return Err(HypervisorError::Libvirt(
                "Operation not supported: unable to change config on this network type".into(),
            ));
        }
        d.replace_device_xml("interface", i, xml)
            .map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
        live.insert(name.to_owned(), d.to_xml());
        Ok(())
    }

    /// Plugs in a disk (on a bus that takes one while running), a network
    /// adapter or a USB device.
    fn attach_device_live(&mut self, name: &str, xml: &str) -> Result<()> {
        let mut live = self.live.lock().expect("live");
        let current = live
            .get(name)
            .ok_or_else(|| HypervisorError::Libvirt("domain is not running".into()))?;
        let mut d = Domain::parse(current).map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let new = fake_device(xml)?;
        if let Some(disk) = new.disks().into_iter().next() {
            fake_hotplug_bus(&disk)?;
            if d.disks().iter().any(|x| x.target == disk.target) {
                return Err(HypervisorError::Libvirt(format!(
                    "target {} already exists",
                    disk.target
                )));
            }
        }
        d.add_device_xml(xml.trim());
        live.insert(name.to_owned(), d.to_xml());
        Ok(())
    }

    /// Unplugs a disk (from a bus that lets go of one while running), a
    /// network adapter (by MAC) or a USB device (by its ids).
    fn detach_device_live(&mut self, name: &str, xml: &str) -> Result<()> {
        let mut live = self.live.lock().expect("live");
        let current = live
            .get(name)
            .ok_or_else(|| HypervisorError::Libvirt("domain is not running".into()))?;
        let mut d = Domain::parse(current).map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let gone = fake_device(xml)?;
        let missing = || HypervisorError::Libvirt("device not found".into());
        if let Some(disk) = gone.disks().into_iter().next() {
            let was = d
                .disks()
                .into_iter()
                .find(|x| x.target == disk.target)
                .ok_or_else(missing)?;
            fake_hotplug_bus(&was)?;
            d.remove_disk(&disk.target).map_err(|_| missing())?;
        } else if let Some(nic) = gone.interfaces().into_iter().next() {
            let i = d
                .interfaces()
                .iter()
                .position(|n| n.mac.is_some() && n.mac == nic.mac)
                .ok_or_else(missing)?;
            d.remove_interface(i).map_err(|_| missing())?;
        } else if let Some((v, p)) = gone.usb_hostdevs().into_iter().next() {
            if !d.usb_hostdevs().contains(&(v, p)) {
                return Err(missing());
            }
            d.remove_usb_hostdev(v, p);
        } else {
            return Err(missing());
        }
        live.insert(name.to_owned(), d.to_xml());
        Ok(())
    }

    fn set_memory_live(&mut self, name: &str, kib: u64) -> Result<()> {
        let mut live = self.live.lock().expect("live");
        let current = live
            .get(name)
            .ok_or_else(|| HypervisorError::Libvirt("domain is not running".into()))?;
        let mut d = Domain::parse(current).map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        if kib > d.memory_kib() {
            return Err(HypervisorError::Libvirt(
                "invalid argument: cannot set memory higher than max memory".into(),
            ));
        }
        d.set_current_memory_kib(kib);
        live.insert(name.to_owned(), d.to_xml());
        Ok(())
    }

    fn set_usb_hostdev(&mut self, name: &str, vendor: u16, product: u16, on: bool) -> Result<()> {
        let mut d = Domain::parse(&self.domain_xml(name)?)
            .map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        if on {
            d.add_usb_hostdev(vendor, product);
        } else {
            d.remove_usb_hostdev(vendor, product);
        }
        let entry = self.domains.get_mut(name).expect("read above");
        entry.0 = d.to_xml();
        Ok(())
    }

    fn set_autostart(&mut self, name: &str, on: bool) -> Result<()> {
        self.state(name)?;
        if on {
            self.autostart.insert(name.to_owned());
        } else {
            self.autostart.remove(name);
        }
        Ok(())
    }

    fn rename(&mut self, name: &str, new_name: &str) -> Result<()> {
        if self.state(name)? != PowerState::ShutOff {
            return Err(HypervisorError::Libvirt(
                "cannot rename active domain".into(),
            ));
        }
        if self.domains.contains_key(new_name) {
            return Err(HypervisorError::Libvirt(format!(
                "domain '{new_name}' already exists"
            )));
        }
        let (xml, state) = self.domains.remove(name).expect("checked above");
        let xml = xml.replacen(
            &format!("<name>{name}</name>"),
            &format!("<name>{new_name}</name>"),
            1,
        );
        self.domains.insert(new_name.to_owned(), (xml, state));
        if let Some(s) = self.snapshots.remove(name) {
            self.snapshots.insert(new_name.to_owned(), s);
        }
        if let Some(c) = self.current.remove(name) {
            self.current.insert(new_name.to_owned(), c);
        }
        Ok(())
    }

    fn copy_volume_at(&mut self, path: &str, new_name: &str) -> Result<String> {
        let (pool, src) = self
            .volumes
            .iter()
            .find(|(_, v)| v.path == path)
            .cloned()
            .ok_or_else(|| HypervisorError::Libvirt(format!("no storage volume at {path}")))?;
        self.copy_volume(&pool, &src.name, new_name, &src.format)
    }

    /// Writes a stand-in for the image: its format, name and size.
    fn download_volume_at(&mut self, path: &str, dest: &std::path::Path) -> Result<()> {
        let (_, v) = self
            .volumes
            .iter()
            .find(|(_, v)| v.path == path)
            .ok_or_else(|| HypervisorError::Libvirt(format!("no storage volume at {path}")))?;
        let body = format!("{} image {}, {} bytes", v.format, v.name, v.capacity);
        self.downloads
            .lock()
            .expect("downloads")
            .push(path.to_owned());
        std::fs::write(dest, body).map_err(|e| HypervisorError::Libvirt(e.to_string()))
    }

    fn delete_volume_at(&mut self, path: &str) -> Result<()> {
        if let Some(snaps) = self.zfs_snapshots.get(path)
            && !snaps.is_empty()
        {
            let dataset = zvol_dataset(path).unwrap_or(path);
            let list: Vec<String> = snaps.iter().map(|s| format!("{dataset}@{s}")).collect();
            return Err(HypervisorError::Libvirt(format!(
                "internal error: Child process (zfs destroy {dataset}) unexpected exit status 1: \
                 cannot destroy '{dataset}': volume has children\n\
                 use '-r' to destroy the following datasets:\n{}\n",
                list.join("\n")
            )));
        }
        let i = self
            .volumes
            .iter()
            .position(|(_, v)| v.path == path)
            .ok_or_else(|| HypervisorError::Libvirt(format!("no storage volume at {path}")))?;
        self.volumes.remove(i);
        Ok(())
    }

    fn zfs_snapshots(&self, path: &str) -> Result<Vec<String>> {
        if let Some(e) = self.zfs_unreadable.get(path) {
            return Err(HypervisorError::Libvirt(e.clone()));
        }
        Ok(self.zfs_snapshots.get(path).cloned().unwrap_or_default())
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

    fn create_snapshot(&mut self, name: &str, snapshot: &str, description: &str) -> Result<()> {
        let (xml, state) = self.get(name)?.clone();
        let list = self.snapshots.entry(name.to_owned()).or_default();
        if list.iter().any(|(s, _)| s.name == snapshot) {
            return Err(HypervisorError::Libvirt(format!(
                "snapshot {snapshot} already exists"
            )));
        }
        self.clock += 1;
        let info = SnapshotInfo {
            name: snapshot.to_owned(),
            description: description.to_owned(),
            parent: self.current.get(name).cloned(),
            created: 1_766_000_000 + self.clock * 60,
            state: match state {
                PowerState::Running | PowerState::Paused => state,
                _ => PowerState::ShutOff,
            },
            external: false,
            files: Vec::new(),
        };
        list.push((info, xml));
        self.current.insert(name.to_owned(), snapshot.to_owned());
        Ok(())
    }

    fn snapshots(&self, name: &str) -> Result<Vec<SnapshotInfo>> {
        self.get(name)?;
        Ok(self
            .snapshots
            .get(name)
            .map(|l| l.iter().map(|(s, _)| s.clone()).collect())
            .unwrap_or_default())
    }

    fn current_snapshot(&self, name: &str) -> Result<Option<String>> {
        self.get(name)?;
        Ok(self.current.get(name).cloned())
    }

    fn revert_snapshot(&mut self, name: &str, snapshot: &str) -> Result<()> {
        self.get(name)?;
        let (info, xml) = self
            .snapshots
            .get(name)
            .and_then(|l| l.iter().find(|(s, _)| s.name == snapshot))
            .cloned()
            .ok_or_else(|| HypervisorError::Libvirt(format!("no snapshot named {snapshot}")))?;
        // libvirt restarts QEMU to load a snapshot, so open consoles drop.
        if self.state(name)? != PowerState::ShutOff {
            self.destroy(name)?;
        }
        self.domains.get_mut(name).expect("checked above").0 = xml;
        self.set_state(name, info.state)?;
        self.current.insert(name.to_owned(), snapshot.to_owned());
        Ok(())
    }

    fn delete_snapshot(&mut self, name: &str, snapshot: &str, children: bool) -> Result<()> {
        self.get(name)?;
        let list = self.snapshots.entry(name.to_owned()).or_default();
        let parent = list
            .iter()
            .find(|(s, _)| s.name == snapshot)
            .map(|(s, _)| s.parent.clone())
            .ok_or_else(|| HypervisorError::Libvirt(format!("no snapshot named {snapshot}")))?;
        let mut gone = vec![snapshot.to_owned()];
        if children {
            // Snapshots are kept oldest first, so descendants follow parents.
            for (s, _) in list.iter() {
                if s.parent.as_ref().is_some_and(|p| gone.contains(p)) {
                    gone.push(s.name.clone());
                }
            }
        }
        list.retain(|(s, _)| !gone.contains(&s.name));
        for (s, _) in list.iter_mut() {
            if s.parent.as_deref() == Some(snapshot) {
                s.parent = parent.clone();
            }
        }
        if self.current.get(name).is_some_and(|c| gone.contains(c)) {
            match parent {
                Some(p) => self.current.insert(name.to_owned(), p),
                None => self.current.remove(name),
            };
        }
        Ok(())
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

    fn open_graphics(&self, name: &str) -> Result<Graphics> {
        if !matches!(self.state(name)?, PowerState::Running | PowerState::Paused) {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        // Fixtures without any <graphics> still get the fake desktop.
        let parsed = Domain::parse(&self.domain_xml(name)?).ok();
        if parsed
            .as_ref()
            .is_some_and(|d| d.video_model().as_deref() == Some("none"))
        {
            return Err(HypervisorError::NoVideo(name.to_owned()));
        }
        let displays = parsed.as_ref().map(|d| d.displays()).unwrap_or_default();
        if !displays.is_empty() && !displays.iter().any(|k| k == "vnc") {
            if !displays.iter().any(|k| k == "spice") {
                return Err(HypervisorError::NoVncDisplay {
                    name: name.to_owned(),
                    kind: displays[0].clone(),
                });
            }
            let mut fake = vo_spice::fake::FakeSpice::new(1024, 768);
            fake.gl_scanout = parsed.as_ref().is_some_and(|d| d.spice_gl());
            fake.agent = self.guest_clipboard.is_some();
            fake.guest_clipboard = self.guest_clipboard.clone();
            if self.server_mouse_only {
                fake.mouse_modes = 1;
            }
            if self.guest_cursor {
                let mover = fake.cursor_at(100, 100);
                self.cursor_movers.lock().expect("cursors").push(mover);
            }
            self.spice_logs
                .lock()
                .expect("spice logs")
                .insert(name.to_owned(), fake.input_log());
            let s = fake.serve();
            return Ok(Graphics::Spice(SpiceSockets {
                main: s.main,
                display: s.display,
                inputs: s.inputs,
                cursor: s.cursor.expect("the fake serves a cursor channel"),
                playback: s.playback,
                local: true,
                render_node: None,
            }));
        }
        let (server, client) =
            vo_vnc::socket::pair().map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let mut desktop = vo_vnc::fake::FakeDesktop::new(name, 1024, 768);
        if self.resizable_vnc {
            desktop = desktop.resizable();
        }
        // One log per VM, shared by every console opened on it.
        let log = desktop.input_log();
        let mut consoles = self.consoles.lock().expect("console logs");
        let log = consoles.entry(name.to_owned()).or_insert(log).clone();
        if let Ok(d) = server.try_clone() {
            let mut displays = self.displays.lock().expect("displays");
            displays.entry(name.to_owned()).or_default().push(d);
        }
        desktop.with_input_log(log).serve(server);
        Ok(Graphics::Vnc(client))
    }

    fn networks(&self) -> Result<Vec<NetworkInfo>> {
        Ok(self
            .networks
            .iter()
            .map(|(name, n)| NetworkInfo {
                name: name.clone(),
                active: n.active,
            })
            .collect())
    }

    fn network(&self, name: &str) -> Result<NetworkDef> {
        self.networks
            .get(name)
            .cloned()
            .ok_or_else(|| no_network(name))
    }

    fn define_network(&mut self, xml: &str) -> Result<()> {
        let name = network_name(xml)?;
        let entry = self.networks.entry(name).or_insert(NetworkDef {
            xml: String::new(),
            active: false,
            autostart: false,
        });
        entry.xml = xml.to_owned();
        Ok(())
    }

    fn start_network(&mut self, name: &str) -> Result<()> {
        let n = self
            .networks
            .get_mut(name)
            .ok_or_else(|| no_network(name))?;
        if n.active {
            return Err(HypervisorError::Libvirt(format!(
                "network {name} is already active"
            )));
        }
        n.active = true;
        Ok(())
    }

    fn stop_network(&mut self, name: &str) -> Result<()> {
        let n = self
            .networks
            .get_mut(name)
            .ok_or_else(|| no_network(name))?;
        if !n.active {
            return Err(HypervisorError::Libvirt(format!(
                "network {name} is not active"
            )));
        }
        n.active = false;
        Ok(())
    }

    fn undefine_network(&mut self, name: &str) -> Result<()> {
        self.networks
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| no_network(name))
    }

    fn set_network_autostart(&mut self, name: &str, on: bool) -> Result<()> {
        self.networks
            .get_mut(name)
            .ok_or_else(|| no_network(name))?
            .autostart = on;
        Ok(())
    }

    fn update_network_dhcp_host(&mut self, name: &str, host: &str, add: bool) -> Result<()> {
        let n = self
            .networks
            .get_mut(name)
            .ok_or_else(|| no_network(name))?;
        let el = xmltree::Element::parse(host.as_bytes())
            .map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
        let ip = el
            .attributes
            .get("ip")
            .and_then(|i| i.parse().ok())
            .ok_or_else(|| HypervisorError::InvalidXml("<host> without an ip".into()))?;
        let mut net = vo_model::network::Network::parse(&n.xml)
            .map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
        if add {
            net.add_dhcp_host(&vo_model::network::DhcpHost {
                mac: el.attributes.get("mac").cloned(),
                name: el.attributes.get("name").cloned(),
                ip,
            });
        } else {
            net.remove_dhcp_host(ip);
        }
        n.xml = net.to_xml();
        Ok(())
    }

    fn host_nics(&self) -> Result<Vec<HostNic>> {
        Ok(self.nics.clone())
    }

    fn host_usb_devices(&self) -> Result<Vec<UsbDevice>> {
        Ok(self.usb.clone())
    }

    fn hypervisor_version(&self) -> Result<u64> {
        Ok(10_001_000)
    }

    fn host_memory_kib(&self) -> Result<u64> {
        self.host_memory_kib
            .ok_or_else(|| HypervisorError::Libvirt("host memory unknown".into()))
    }

    fn host_pci_devices(&self) -> Result<Vec<PciDevice>> {
        Ok(self.pci.clone())
    }

    fn storage_pools(&self) -> Result<Vec<PoolInfo>> {
        Ok(self.pools.clone())
    }

    fn ensure_dir_pool(&mut self, name: &str, dir: &str) -> Result<()> {
        match self.pools.iter_mut().find(|p| p.name == name) {
            Some(p) => p.active = true,
            None => self.pools.push(PoolInfo {
                name: name.to_owned(),
                active: true,
                path: Some(dir.to_owned()),
                available: 1 << 40,
                capacity: 1 << 40,
                allocation: 0,
                kind: "dir".into(),
            }),
        }
        Ok(())
    }

    fn create_volume(
        &mut self,
        pool: &str,
        name: &str,
        capacity: u64,
        format: &str,
    ) -> Result<String> {
        let dir = self.pool_dir(pool)?;
        if self
            .volumes
            .iter()
            .any(|(vp, v)| vp == pool && v.name == name)
        {
            return Err(HypervisorError::Libvirt(format!(
                "storage volume {name} already exists in {pool}"
            )));
        }
        let path = format!("{dir}/{name}");
        self.volumes.push((
            pool.to_owned(),
            VolumeInfo {
                name: name.to_owned(),
                path: path.clone(),
                format: format.to_owned(),
                capacity,
                allocation: if format == "raw" { capacity } else { 196 << 10 },
            },
        ));
        Ok(path)
    }

    fn volumes(&self, pool: &str) -> Result<Vec<VolumeInfo>> {
        self.pool_dir(pool)?;
        let mut out: Vec<VolumeInfo> = self
            .volumes
            .iter()
            .filter(|(p, _)| p == pool)
            .map(|(_, v)| v.clone())
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn delete_volume(&mut self, pool: &str, name: &str) -> Result<()> {
        let i = self.volume_index(pool, name)?;
        self.volumes.remove(i);
        Ok(())
    }

    fn resize_volume(&mut self, pool: &str, name: &str, capacity: u64) -> Result<()> {
        let i = self.volume_index(pool, name)?;
        let v = &mut self.volumes[i].1;
        if capacity < v.capacity {
            return Err(HypervisorError::Libvirt(
                "can't shrink a storage volume".into(),
            ));
        }
        v.capacity = capacity;
        Ok(())
    }

    fn copy_volume(
        &mut self,
        pool: &str,
        name: &str,
        new_name: &str,
        format: &str,
    ) -> Result<String> {
        let i = self.volume_index(pool, name)?;
        let src = self.volumes[i].1.clone();
        let path = self.create_volume(pool, new_name, src.capacity, format)?;
        if format != "raw" {
            // A copy keeps only the data in use.
            self.volumes.last_mut().expect("just made").1.allocation =
                src.allocation.min(src.capacity) / 2;
        }
        Ok(path)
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
        if self.no_events {
            return false;
        }
        self.watchers.lock().expect("watchers").push(notify);
        true
    }

    fn watch_devices(&mut self, notify: Notify) -> bool {
        if self.no_events {
            return false;
        }
        self.device_watchers.lock().expect("watchers").push(notify);
        true
    }
}

/// Device `xml` alone in a domain, to read it with [`Domain`].
fn fake_device(xml: &str) -> Result<Domain> {
    Domain::parse(&format!(
        "<domain type='kvm'><name>x</name><devices>{xml}</devices></domain>"
    ))
    .map_err(|e| HypervisorError::InvalidXml(e.to_string()))
}

/// QEMU plugs and unplugs disks only on VirtIO, SCSI and USB.
fn fake_hotplug_bus(disk: &vo_model::Disk) -> Result<()> {
    use vo_model::DiskBus;
    match disk.bus {
        DiskBus::Virtio | DiskBus::Scsi | DiskBus::Usb => Ok(()),
        ref other => Err(HypervisorError::Libvirt(format!(
            "Operation not supported: disk bus '{}' cannot be hotplugged.",
            other.as_str()
        ))),
    }
}
