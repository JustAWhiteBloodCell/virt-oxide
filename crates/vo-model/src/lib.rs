//! A typed, lossless view over libvirt domain XML.
//!
//! [`Domain`] keeps the whole XML tree and exposes typed getters and setters
//! for the parts virt-oxide understands. Everything else (unknown elements,
//! `qemu:commandline`, attributes we never read) survives a parse/serialise
//! round trip untouched. That is a hard rule: saving a VM must never drop
//! settings that virt-oxide does not know about.

mod boot;
pub use boot::BootDevice;
mod cpu;
pub use cpu::Topology;
mod display;
pub mod network;
pub use display::{
    Accel, Display3d, Extra, FolderDriver, MAX_VIRTIOFS_TAG, QEMU_WRAPPER_DIR, SANDBOX_SPAWN_ENV,
    SharedFolder, folder_tag,
};
mod saved;
pub use saved::HardDisk;
mod serial;
pub use serial::SerialPort;
mod power;
pub use power::PowerState;

use std::fmt;

use xmltree::{Element, EmitterConfig, ParserConfig, XMLNode};

/// Errors from reading domain XML.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("invalid XML: {0}")]
    Xml(String),
    #[error("expected a <domain> root element, found <{0}>")]
    NotADomain(String),
    #[error("domain XML has no <{0}>")]
    Missing(&'static str),
    #[error("no disk with target {0}")]
    NoSuchDisk(String),
    #[error("expected a <network> root element, found <{0}>")]
    NotANetwork(String),
    #[error("no network adapter number {0}")]
    NoSuchInterface(usize),
    #[error("expected a <{expected}> element, found <{found}>")]
    WrongDevice { expected: String, found: String },
    #[error("no <{0}> number {1}")]
    NoSuchDevice(String, usize),
    #[error("{0:?} is not a PCI address like 0000:03:00.0")]
    BadPciAddress(String),
}

/// Boot firmware of a guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firmware {
    /// Legacy BIOS (SeaBIOS).
    Bios,
    /// UEFI (OVMF / edk2).
    Uefi { secure_boot: bool },
}

impl fmt::Display for Firmware {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Firmware::Bios => f.write_str("BIOS"),
            Firmware::Uefi { secure_boot: true } => f.write_str("UEFI with Secure Boot"),
            Firmware::Uefi { secure_boot: false } => f.write_str("UEFI"),
        }
    }
}

/// What a `<disk>` is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskDevice {
    Disk,
    Cdrom,
    Floppy,
    Lun,
    Other(String),
}

/// Bus a disk sits on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskBus {
    Virtio,
    Sata,
    Scsi,
    Ide,
    Usb,
    Fdc,
    Other(String),
}

impl DiskBus {
    fn parse(s: &str) -> Self {
        match s {
            "virtio" => Self::Virtio,
            "sata" => Self::Sata,
            "scsi" => Self::Scsi,
            "ide" => Self::Ide,
            "usb" => Self::Usb,
            "fdc" => Self::Fdc,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Virtio => "virtio",
            Self::Sata => "sata",
            Self::Scsi => "scsi",
            Self::Ide => "ide",
            Self::Usb => "usb",
            Self::Fdc => "fdc",
            Self::Other(s) => s,
        }
    }

    /// Device-name prefix libvirt uses for targets on this bus.
    fn target_prefix(&self) -> Option<&'static str> {
        match self {
            Self::Virtio => Some("vd"),
            Self::Sata | Self::Scsi | Self::Usb => Some("sd"),
            Self::Ide => Some("hd"),
            Self::Fdc => Some("fd"),
            Self::Other(_) => None,
        }
    }
}

impl fmt::Display for DiskBus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Virtio => "virtio",
            Self::Sata => "SATA",
            Self::Scsi => "SCSI",
            Self::Ide => "IDE",
            Self::Usb => "USB",
            Self::Fdc => "floppy",
            Self::Other(s) => s,
        })
    }
}

/// A snapshot of one `<disk>` element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub device: DiskDevice,
    pub bus: DiskBus,
    pub target: String,
    pub source: Option<String>,
}

/// What a disk's source is, by `<disk type>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskKind {
    /// An image file (`type='file'`).
    File,
    /// A device on the host (`type='block'`): a ZFS or LVM volume, a
    /// partition, a whole disk.
    Block,
    /// `volume`, `network`, `dir`…: shown, not switched.
    Other(String),
}

/// An image file a VM reads: a disk's own source, or (`backing`) a file
/// under it in a snapshot chain, which the VM needs but doesn't write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskFile {
    pub path: String,
    pub backing: bool,
}

/// Points `disk` at `path`: a block device as one, anything else as a file.
/// QEMU refuses to open a device as a file. libvirt's bhyve driver takes
/// only files, and bhyve opens a device given as one.
fn set_disk_source(disk: &mut Element, path: &str, bhyve: bool) {
    let (kind, attr) = if is_block_path(path) && !bhyve {
        ("block", "dev")
    } else {
        ("file", "file")
    };
    disk.attributes.insert("type".into(), kind.into());
    remove_children(disk, "source");
    let mut source = Element::new("source");
    source.attributes.insert(attr.into(), path.into());
    // libvirt wants <source> before <target>.
    let at = disk
        .children
        .iter()
        .position(|n| n.as_element().is_some_and(|e| e.name == "target"))
        .unwrap_or(disk.children.len());
    disk.children.insert(at, XMLNode::Element(source));
}

/// A disk or drive to add with [`Domain::add_disk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDisk {
    pub device: DiskDevice,
    pub bus: DiskBus,
    /// Image file, or `None` for an empty CD/DVD drive.
    pub source: Option<String>,
}

impl NewDisk {
    /// A hard disk backed by an image file.
    pub fn file(path: &str, bus: DiskBus) -> Self {
        Self {
            device: DiskDevice::Disk,
            bus,
            source: Some(path.to_owned()),
        }
    }

    /// A CD/DVD drive, with an ISO in it or empty.
    pub fn cdrom(iso: Option<&str>, bus: DiskBus) -> Self {
        Self {
            device: DiskDevice::Cdrom,
            bus,
            source: iso.map(str::to_owned),
        }
    }
}

/// Whether `path` (a volume's, or a pool's directory of them) is on the
/// host's devices: ZFS volumes (`/dev/zvol/…`), LVM (`/dev/vg0/…`),
/// partitions and iSCSI disks. Those are block devices, which hold raw
/// disks.
pub fn is_block_path(path: &str) -> bool {
    path.starts_with("/dev/") && !path.starts_with("/dev/shm/")
}

/// QEMU's name for a disk image's format, from its file name: `qcow2`,
/// `vmdk` (VMware), `vdi` (VirtualBox), `vhdx` and `vpc` (Hyper-V), or `raw`.
/// A block device is `raw` whatever its name.
pub fn image_format(path: &str) -> &'static str {
    if is_block_path(path) {
        return "raw";
    }
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "qcow2" | "qcow" => "qcow2",
        "vmdk" => "vmdk",
        "vdi" => "vdi",
        "vhdx" => "vhdx",
        "vhd" => "vpc",
        _ => "raw",
    }
}

/// What a network adapter is plugged into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetSource {
    /// A libvirt virtual network (`default` is NAT).
    Network(String),
    /// A host bridge such as `br0`.
    Bridge(String),
    /// macvtap on a host NIC.
    Direct(String),
    /// QEMU's user-mode networking (passt/slirp).
    User,
    /// Any other `<interface type>`; virt-oxide leaves its source alone.
    Other(String),
}

impl fmt::Display for NetSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(n) if n == "default" => f.write_str("NAT (default)"),
            Self::Network(n) => write!(f, "Virtual network {n}"),
            Self::Bridge(b) => write!(f, "Bridged ({b})"),
            Self::Direct(d) => write!(f, "Direct ({d})"),
            Self::User => f.write_str("User mode"),
            Self::Other(k) => f.write_str(k),
        }
    }
}

/// A snapshot of one `<interface>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub source: NetSource,
    /// `virtio`, `e1000e`, … `None` lets libvirt choose.
    pub model: Option<String>,
    /// Read only: libvirt assigns one; editing keeps it.
    pub mac: Option<String>,
    /// VMware's "Connected" checkbox.
    pub link_up: bool,
}

impl Interface {
    /// VMware's default: NAT on libvirt's `default` network, virtio.
    pub fn nat() -> Self {
        Self {
            source: NetSource::Network("default".into()),
            model: Some("virtio".into()),
            mac: None,
            link_up: true,
        }
    }
}

/// A libvirt domain definition.
#[derive(Debug, Clone)]
pub struct Domain {
    root: Element,
}

impl PartialEq for Domain {
    fn eq(&self, other: &Self) -> bool {
        self.to_xml() == other.to_xml()
    }
}

impl Domain {
    /// Parses domain XML as returned by `virDomainGetXMLDesc`.
    pub fn parse(xml: &str) -> Result<Self, ModelError> {
        let config = ParserConfig::new()
            .trim_whitespace(true)
            .whitespace_to_characters(true);
        let root = Element::parse_with_config(xml.as_bytes(), config)
            .map_err(|e| ModelError::Xml(e.to_string()))?;
        if root.name != "domain" {
            return Err(ModelError::NotADomain(root.name));
        }
        let domain = Self { root };
        if domain.root.get_child("name").is_none() {
            return Err(ModelError::Missing("name"));
        }
        Ok(domain)
    }

    /// Serialises back to XML, indented with two spaces.
    pub fn to_xml(&self) -> String {
        element_xml(&self.root)
    }

    /// The raw tree, for features that have no typed accessor yet.
    pub fn element(&self) -> &Element {
        &self.root
    }

    pub fn name(&self) -> &str {
        self.child_text(&["name"]).unwrap_or_default()
    }

    pub fn uuid(&self) -> Option<&str> {
        self.child_text(&["uuid"])
    }

    pub fn description(&self) -> Option<&str> {
        self.child_text(&["description"])
    }

    /// Maximum memory in KiB, converted from whatever unit the XML uses.
    pub fn memory_kib(&self) -> u64 {
        let Some(mem) = self.root.get_child("memory") else {
            return 0;
        };
        let value: u64 = text_of(mem)
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0);
        let unit = mem
            .attributes
            .get("unit")
            .map(String::as_str)
            .unwrap_or("KiB");
        to_kib(value, unit)
    }

    /// Sets both `<memory>` and `<currentMemory>` (no ballooning below max),
    /// written in KiB like libvirt does.
    pub fn set_memory_kib(&mut self, kib: u64) {
        for name in ["memory", "currentMemory"] {
            let el = child_or_insert(&mut self.root, name);
            el.attributes.insert("unit".into(), "KiB".into());
            set_text(el, &kib.to_string());
        }
    }

    /// `<currentMemory>`: what the guest has now, below `<memory>` while
    /// the balloon holds some back. `<memory>` without one.
    pub fn current_memory_kib(&self) -> u64 {
        let Some(mem) = self.root.get_child("currentMemory") else {
            return self.memory_kib();
        };
        let value: u64 = text_of(mem)
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0);
        let unit = mem
            .attributes
            .get("unit")
            .map(String::as_str)
            .unwrap_or("KiB");
        to_kib(value, unit)
    }

    /// Sets `<currentMemory>` alone, as a running VM's balloon does.
    pub fn set_current_memory_kib(&mut self, kib: u64) {
        let el = child_or_insert(&mut self.root, "currentMemory");
        el.attributes.insert("unit".into(), "KiB".into());
        set_text(el, &kib.to_string());
    }

    /// The machine type, such as `pc-q35-10.1`.
    pub fn machine(&self) -> Option<&str> {
        self.path(&["os", "type"])
            .and_then(|t| t.attributes.get("machine"))
            .map(String::as_str)
    }

    pub fn set_machine(&mut self, machine: &str) {
        let os = child_or_insert(&mut self.root, "os");
        let ty = child_or_insert(os, "type");
        ty.attributes.insert("machine".into(), machine.into());
    }

    /// An ARM VM (`<type arch='aarch64'>`), which has no SMM, IDE or ISA.
    pub fn is_aarch64(&self) -> bool {
        self.path(&["os", "type"])
            .and_then(|t| t.attributes.get("arch"))
            .is_some_and(|a| a == "aarch64")
    }

    /// True when the machine type is a q35 variant.
    pub fn is_q35(&self) -> bool {
        self.machine().is_some_and(|m| m.contains("q35"))
    }

    pub fn firmware(&self) -> Firmware {
        let Some(os) = self.root.get_child("os") else {
            return Firmware::Bios;
        };
        let autoselect_efi = os.attributes.get("firmware").is_some_and(|f| f == "efi");
        let loader = os.get_child("loader");
        let pflash =
            loader.is_some_and(|l| l.attributes.get("type").is_some_and(|t| t == "pflash"));
        if !autoselect_efi && !pflash {
            return Firmware::Bios;
        }
        let feature_secure_boot = os.get_child("firmware").is_some_and(|fw| {
            fw.children.iter().filter_map(XMLNode::as_element).any(|f| {
                f.name == "feature"
                    && f.attributes.get("name").is_some_and(|n| n == "secure-boot")
                    && f.attributes.get("enabled").is_some_and(|e| e == "yes")
            })
        });
        let loader_secure =
            loader.is_some_and(|l| l.attributes.get("secure").is_some_and(|s| s == "yes"));
        Firmware::Uefi {
            secure_boot: feature_secure_boot || loader_secure,
        }
    }

    /// Switches firmware using libvirt's firmware autoselection.
    ///
    /// Hard-coded `<loader>` and `<nvram>` paths are dropped so libvirt picks a
    /// matching OVMF build and creates fresh NVRAM on the next define. It is
    /// asked for a build that keeps its variables (see
    /// [`Self::has_confidential_firmware`]).
    pub fn set_firmware(&mut self, firmware: Firmware) {
        let os = child_or_insert(&mut self.root, "os");
        remove_children(os, "loader");
        remove_children(os, "nvram");
        remove_children(os, "firmware");
        match firmware {
            Firmware::Bios => {
                os.attributes.shift_remove("firmware");
            }
            Firmware::Uefi { secure_boot } => {
                os.attributes.insert("firmware".into(), "efi".into());
                let mut fw = Element::new("firmware");
                let yes_no = if secure_boot { "yes" } else { "no" };
                for name in ["secure-boot", "enrolled-keys"] {
                    let mut feature = Element::new("feature");
                    feature.attributes.insert("enabled".into(), yes_no.into());
                    feature.attributes.insert("name".into(), name.into());
                    fw.children.push(XMLNode::Element(feature));
                }
                // <firmware> goes right after <type> to match libvirt's own output.
                let at = os
                    .children
                    .iter()
                    .position(|n| n.as_element().is_some_and(|e| e.name == "type"))
                    .map_or(0, |i| i + 1);
                os.children.insert(at, XMLNode::Element(fw));
            }
        }
        if matches!(firmware, Firmware::Uefi { .. }) {
            // A host-side loader (bhyve's bhyveload or grub-bhyve) would
            // run instead of the UEFI firmware.
            remove_children(&mut self.root, "bootloader");
            remove_children(&mut self.root, "bootloader_args");
            self.ask_for_stateful_uefi();
        }
        // SMM guards x86 firmware's variables; ARM has none.
        let wants_smm =
            matches!(firmware, Firmware::Uefi { secure_boot: true }) && !self.is_aarch64();
        if wants_smm {
            let features = child_or_insert(&mut self.root, "features");
            let smm = child_or_insert(features, "smm");
            smm.attributes.insert("state".into(), "on".into());
        }
    }

    /// With firmware autoselection, rules out builds without variables of
    /// their own: those are for confidential VMs (AMD SEV, Intel TDX), and
    /// libvirt takes one if its descriptor sorts first, as on Ubuntu 26.04.
    fn ask_for_stateful_uefi(&mut self) {
        // libvirt's bhyve driver has no such builds.
        if self.is_bhyve() || self.root.get_child("launchSecurity").is_some() {
            return;
        }
        let os = child_or_insert(&mut self.root, "os");
        let mut loader = Element::new("loader");
        loader.attributes.insert("stateless".into(), "no".into());
        let at = os
            .children
            .iter()
            .rposition(|n| {
                n.as_element()
                    .is_some_and(|e| matches!(e.name.as_str(), "type" | "firmware"))
            })
            .map_or(0, |i| i + 1);
        os.children.insert(at, XMLNode::Element(loader));
    }

    /// An ordinary VM that libvirt gave UEFI firmware meant for
    /// confidential VMs: a ROM, which AppArmor refuses and which can't
    /// remember boot entries.
    pub fn has_confidential_firmware(&self) -> bool {
        let Some(os) = self.root.get_child("os") else {
            return false;
        };
        os.attributes.get("firmware").is_some_and(|f| f == "efi")
            && self.root.get_child("launchSecurity").is_none()
            && os.get_child("loader").is_some_and(|l| {
                let is = |k: &str, v: &str| l.attributes.get(k).is_some_and(|a| a == v);
                is("type", "rom") || is("stateless", "yes")
            })
    }

    /// The VM runs on FreeBSD's bhyve, whose libvirt driver takes disks
    /// only as files.
    pub fn is_bhyve(&self) -> bool {
        self.root
            .attributes
            .get("type")
            .is_some_and(|t| t == "bhyve")
    }

    /// Every image file the VM's disks use, backing files included.
    pub fn disk_files(&self) -> Vec<DiskFile> {
        let source = |e: &Element| {
            let s = e.get_child("source")?;
            ["file", "dev", "volume"]
                .iter()
                .find_map(|k| s.attributes.get(*k))
                .cloned()
        };
        let mut out = Vec::new();
        let Some(devices) = self.root.get_child("devices") else {
            return out;
        };
        for disk in devices
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .filter(|e| e.name == "disk")
        {
            if let Some(path) = source(disk) {
                out.push(DiskFile {
                    path,
                    backing: false,
                });
            }
            let mut layer = disk.get_child("backingStore");
            while let Some(b) = layer {
                if let Some(path) = source(b) {
                    out.push(DiskFile {
                        path,
                        backing: true,
                    });
                }
                layer = b.get_child("backingStore");
            }
        }
        out
    }

    pub fn disks(&self) -> Vec<Disk> {
        let Some(devices) = self.root.get_child("devices") else {
            return Vec::new();
        };
        devices
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .filter(|e| e.name == "disk")
            .map(|e| {
                let device = match e
                    .attributes
                    .get("device")
                    .map(String::as_str)
                    .unwrap_or("disk")
                {
                    "disk" => DiskDevice::Disk,
                    "cdrom" => DiskDevice::Cdrom,
                    "floppy" => DiskDevice::Floppy,
                    "lun" => DiskDevice::Lun,
                    other => DiskDevice::Other(other.to_owned()),
                };
                let target = e.get_child("target");
                let attr =
                    |el: Option<&Element>, k: &str| el.and_then(|t| t.attributes.get(k)).cloned();
                let source = e.get_child("source").and_then(|s| {
                    ["file", "dev", "name", "volume"]
                        .iter()
                        .find_map(|k| s.attributes.get(*k).cloned())
                });
                Disk {
                    device,
                    bus: DiskBus::parse(&attr(target, "bus").unwrap_or_default()),
                    target: attr(target, "dev").unwrap_or_default(),
                    source,
                }
            })
            .collect()
    }

    /// PCI devices passed through to the guest, as `dddd:bb:ss.f` addresses.
    pub fn pci_hostdevs(&self) -> Vec<String> {
        let Some(devices) = self.root.get_child("devices") else {
            return Vec::new();
        };
        devices
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .filter(|e| e.name == "hostdev" && e.attributes.get("type").is_some_and(|t| t == "pci"))
            .filter_map(|e| e.get_child("source")?.get_child("address"))
            .map(|a| {
                let hex = |k: &str| {
                    a.attributes
                        .get(k)
                        .and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                        .unwrap_or(0)
                };
                format!(
                    "{:04x}:{:02x}:{:02x}.{:x}",
                    hex("domain"),
                    hex("bus"),
                    hex("slot"),
                    hex("function")
                )
            })
            .collect()
    }

    /// Moves a disk to another bus and renames its target to match
    /// (`hdc` on IDE becomes `sdc` on SATA). Any `<address>` is dropped so
    /// libvirt assigns one on the new controller.
    ///
    /// The disk gets a name on the new bus that no other disk has: the same
    /// letter when it is free (`hdc` → `sdc`), else the first free one, so
    /// it never clashes with a CD already on that bus. Its old address is
    /// dropped so libvirt assigns one on the new controller.
    pub fn set_disk_bus(&mut self, target: &str, bus: DiskBus) -> Result<(), ModelError> {
        let taken: Vec<String> = self
            .disks()
            .into_iter()
            .map(|d| d.target)
            .filter(|t| t != target)
            .collect();
        let disk = self
            .root
            .get_mut_child("devices")
            .and_then(|d| {
                d.children
                    .iter_mut()
                    .filter_map(XMLNode::as_mut_element)
                    .find(|e| {
                        e.name == "disk"
                            && e.get_child("target")
                                .and_then(|t| t.attributes.get("dev"))
                                .is_some_and(|d| d == target)
                    })
            })
            .ok_or_else(|| ModelError::NoSuchDisk(target.to_owned()))?;
        remove_children(disk, "address");
        let t = disk
            .get_mut_child("target")
            .expect("matched on target above");
        let new_dev = match bus.target_prefix() {
            Some(prefix) => {
                let same = target
                    .get(2..)
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("{prefix}{s}"));
                same.filter(|t| !taken.contains(t)).unwrap_or_else(|| {
                    ('a'..='z')
                        .map(|c| format!("{prefix}{c}"))
                        .find(|t| !taken.contains(t))
                        .unwrap_or_else(|| format!("{prefix}aa"))
                })
            }
            None => target.to_owned(),
        };
        t.attributes.insert("bus".into(), bus.as_str().into());
        t.attributes.insert("dev".into(), new_dev);
        Ok(())
    }

    /// Adds a disk or CD/DVD drive with the first free target name on its
    /// bus (`vdb`, `sdb`, …), and returns that name.
    pub fn add_disk(&mut self, new: &NewDisk) -> String {
        let taken: Vec<String> = self.disks().into_iter().map(|d| d.target).collect();
        let prefix = new.bus.target_prefix().unwrap_or("sd");
        let target = ('a'..='z')
            .map(|c| format!("{prefix}{c}"))
            .find(|t| !taken.contains(t))
            .unwrap_or_else(|| format!("{prefix}aa"));
        let mut disk = Element::new("disk");
        disk.attributes.insert("type".into(), "file".into());
        let bhyve = self.is_bhyve();
        let device = match &new.device {
            DiskDevice::Disk => "disk",
            DiskDevice::Cdrom => "cdrom",
            DiskDevice::Floppy => "floppy",
            DiskDevice::Lun => "lun",
            DiskDevice::Other(s) => s,
        };
        disk.attributes.insert("device".into(), device.into());
        let mut driver = Element::new("driver");
        driver.attributes.insert("name".into(), "qemu".into());
        let format = match &new.device {
            DiskDevice::Disk => new.source.as_deref().map_or("raw", image_format),
            _ => "raw",
        };
        driver.attributes.insert("type".into(), format.into());
        disk.children.push(XMLNode::Element(driver));
        if let Some(path) = &new.source {
            set_disk_source(&mut disk, path, bhyve);
        }
        let mut t = Element::new("target");
        t.attributes.insert("dev".into(), target.clone());
        t.attributes.insert("bus".into(), new.bus.as_str().into());
        disk.children.push(XMLNode::Element(t));
        if matches!(new.device, DiskDevice::Cdrom | DiskDevice::Floppy) {
            disk.children
                .push(XMLNode::Element(Element::new("readonly")));
        }
        insert_device(&mut self.root, "disk", disk);
        target
    }

    /// Adds a device given as XML (`<controller type='scsi' .../>`) next
    /// to others of its kind.
    pub fn add_device_xml(&mut self, xml: &str) {
        let el = Element::parse(xml.as_bytes()).expect("device XML parses");
        let kind = el.name.clone();
        insert_device(&mut self.root, &kind, el);
    }

    /// The XML of the `index`th `<kind>` device (`disk`, `interface`…),
    /// indented, for the XML editor.
    pub fn device_xml(&self, kind: &str, index: usize) -> Option<String> {
        let el = self
            .root
            .get_child("devices")?
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .filter(|e| e.name == kind)
            .nth(index)?;
        // Without the domain's namespace declarations (xmlns:qemu…), which
        // xmltree copies onto every element.
        let mut el = el.clone();
        strip_namespaces(&mut el);
        Some(element_xml(&el))
    }

    /// The `index`th `<kind>` device's XML without its `<address>`, to
    /// plug into a running VM: the slot the definition gives it may not
    /// be there until the next power on, so libvirt picks a free one.
    pub fn device_xml_to_plug(&self, kind: &str, index: usize) -> Option<String> {
        let el = self
            .root
            .get_child("devices")?
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .filter(|e| e.name == kind)
            .nth(index)?;
        let mut el = el.clone();
        strip_namespaces(&mut el);
        remove_children(&mut el, "address");
        Some(element_xml(&el))
    }

    /// Puts edited XML in place of the `index`th `<kind>` device. The text
    /// must be one well-formed `<kind>` element.
    pub fn replace_device_xml(
        &mut self,
        kind: &str,
        index: usize,
        xml: &str,
    ) -> Result<(), ModelError> {
        let config = ParserConfig::new()
            .trim_whitespace(true)
            .whitespace_to_characters(true);
        let el = Element::parse_with_config(xml.as_bytes(), config)
            .map_err(|e| ModelError::Xml(e.to_string()))?;
        if el.name != kind {
            return Err(ModelError::WrongDevice {
                expected: kind.to_owned(),
                found: el.name,
            });
        }
        let slot = self
            .root
            .get_mut_child("devices")
            .and_then(|d| {
                d.children
                    .iter_mut()
                    .filter(|n| n.as_element().is_some_and(|e| e.name == kind))
                    .nth(index)
            })
            .ok_or_else(|| ModelError::NoSuchDevice(kind.to_owned(), index))?;
        *slot = XMLNode::Element(el);
        Ok(())
    }

    /// Removes a disk from the VM. The image file stays on disk.
    pub fn remove_disk(&mut self, target: &str) -> Result<(), ModelError> {
        let devices = self
            .root
            .get_mut_child("devices")
            .ok_or_else(|| ModelError::NoSuchDisk(target.to_owned()))?;
        let before = devices.children.len();
        devices
            .children
            .retain(|n| n.as_element().is_none_or(|e| !is_disk(e, target)));
        if devices.children.len() == before {
            return Err(ModelError::NoSuchDisk(target.to_owned()));
        }
        Ok(())
    }

    /// Puts an ISO in a CD/DVD drive, or ejects it with `None`. A hard
    /// disk moves to another image, in the format its name says.
    pub fn set_media(&mut self, target: &str, iso: Option<&str>) -> Result<(), ModelError> {
        let bhyve = self.is_bhyve();
        let disk = self
            .root
            .get_mut_child("devices")
            .and_then(|d| {
                d.children
                    .iter_mut()
                    .filter_map(XMLNode::as_mut_element)
                    .find(|e| is_disk(e, target))
            })
            .ok_or_else(|| ModelError::NoSuchDisk(target.to_owned()))?;
        remove_children(disk, "source");
        if let Some(path) = iso {
            set_disk_source(disk, path, bhyve);
            let hard_disk = disk.attributes.get("device").is_none_or(|d| d == "disk");
            if hard_disk && let Some(driver) = disk.get_mut_child("driver") {
                driver
                    .attributes
                    .insert("type".into(), image_format(path).into());
            }
        }
        Ok(())
    }

    /// The format a disk's image is opened as (`<driver type>`): `qcow2`,
    /// `raw`… `None` without one.
    pub fn disk_format(&self, target: &str) -> Option<String> {
        self.disk_element(target)?
            .get_child("driver")?
            .attributes
            .get("type")
            .cloned()
    }

    /// Opens a disk's image as `format` from now on. Only the definition
    /// changes: what's in the image stays as it is.
    pub fn set_disk_format(&mut self, target: &str, format: &str) -> Result<(), ModelError> {
        let bhyve = self.is_bhyve();
        let disk = self
            .disk_element_mut(target)
            .ok_or_else(|| ModelError::NoSuchDisk(target.to_owned()))?;
        if disk.get_child("driver").is_none() {
            let mut driver = Element::new("driver");
            if !bhyve {
                driver.attributes.insert("name".into(), "qemu".into());
            }
            disk.children.insert(0, XMLNode::Element(driver));
        }
        let driver = disk.get_mut_child("driver").expect("inserted above");
        driver.attributes.insert("type".into(), format.into());
        Ok(())
    }

    /// What a disk's source is: a file, a block device, or another kind
    /// (`volume`, `network`…).
    pub fn disk_kind(&self, target: &str) -> Option<DiskKind> {
        let disk = self.disk_element(target)?;
        Some(
            match disk.attributes.get("type").map_or("file", String::as_str) {
                "file" => DiskKind::File,
                "block" => DiskKind::Block,
                other => DiskKind::Other(other.to_owned()),
            },
        )
    }

    /// Opens a file or block device disk's source as the other kind,
    /// keeping its path. Disks of other kinds are left alone.
    pub fn set_disk_kind(&mut self, target: &str, kind: DiskKind) -> Result<(), ModelError> {
        let disk = self
            .disk_element_mut(target)
            .ok_or_else(|| ModelError::NoSuchDisk(target.to_owned()))?;
        let (ty, attr) = match kind {
            DiskKind::File => ("file", "file"),
            DiskKind::Block => ("block", "dev"),
            DiskKind::Other(_) => return Ok(()),
        };
        let path = disk.get_child("source").and_then(|s| {
            ["file", "dev"]
                .iter()
                .find_map(|k| s.attributes.get(*k).cloned())
        });
        let now = disk.attributes.get("type").map_or("file", String::as_str);
        if !matches!(now, "file" | "block") {
            return Ok(());
        }
        disk.attributes.insert("type".into(), ty.into());
        if let Some(path) = path
            && let Some(source) = disk.get_mut_child("source")
        {
            source.attributes.shift_remove("file");
            source.attributes.shift_remove("dev");
            source.attributes.insert(attr.into(), path);
        }
        Ok(())
    }

    fn disk_element(&self, target: &str) -> Option<&Element> {
        self.root
            .get_child("devices")?
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .find(|e| is_disk(e, target))
    }

    fn disk_element_mut(&mut self, target: &str) -> Option<&mut Element> {
        self.root
            .get_mut_child("devices")?
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .find(|e| is_disk(e, target))
    }

    /// Points every disk reading file `old` at `new` instead. Whether any
    /// did.
    pub fn replace_source(&mut self, old: &str, new: &str) -> bool {
        let bhyve = self.is_bhyve();
        let Some(devices) = self.root.get_mut_child("devices") else {
            return false;
        };
        let mut any = false;
        for disk in devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .filter(|e| e.name == "disk")
        {
            if disk
                .get_child("source")
                .is_some_and(|s| s.attributes.get("file").is_some_and(|f| f == old))
            {
                set_disk_source(disk, new, bhyve);
                any = true;
            }
        }
        any
    }

    /// The VM's network adapters, in order.
    pub fn interfaces(&self) -> Vec<Interface> {
        let Some(devices) = self.root.get_child("devices") else {
            return Vec::new();
        };
        devices
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .filter(|e| e.name == "interface")
            .map(|e| {
                let src = |k: &str| {
                    e.get_child("source")
                        .and_then(|s| s.attributes.get(k))
                        .cloned()
                        .unwrap_or_default()
                };
                let kind = e.attributes.get("type").map(String::as_str).unwrap_or("");
                let source = match kind {
                    "network" => NetSource::Network(src("network")),
                    "bridge" => NetSource::Bridge(src("bridge")),
                    "direct" => NetSource::Direct(src("dev")),
                    "user" => NetSource::User,
                    other => NetSource::Other(other.to_owned()),
                };
                let attr = |child: &str, k: &str| {
                    e.get_child(child)
                        .and_then(|c| c.attributes.get(k))
                        .cloned()
                };
                Interface {
                    source,
                    model: attr("model", "type"),
                    mac: attr("mac", "address"),
                    link_up: attr("link", "state").as_deref() != Some("down"),
                }
            })
            .collect()
    }

    /// Adds a network adapter; libvirt assigns its MAC address.
    pub fn add_interface(&mut self, nic: &Interface) {
        let mut e = Element::new("interface");
        write_interface(&mut e, nic);
        insert_device(&mut self.root, "interface", e);
    }

    /// Changes adapter `index`'s connection, model and link state.
    pub fn set_interface(&mut self, index: usize, nic: &Interface) -> Result<(), ModelError> {
        let e = self
            .root
            .get_mut_child("devices")
            .and_then(|d| {
                d.children
                    .iter_mut()
                    .filter_map(XMLNode::as_mut_element)
                    .filter(|e| e.name == "interface")
                    .nth(index)
            })
            .ok_or(ModelError::NoSuchInterface(index))?;
        write_interface(e, nic);
        Ok(())
    }

    pub fn remove_interface(&mut self, index: usize) -> Result<(), ModelError> {
        let devices = self
            .root
            .get_mut_child("devices")
            .ok_or(ModelError::NoSuchInterface(index))?;
        let pos = devices
            .children
            .iter()
            .enumerate()
            .filter(|(_, n)| n.as_element().is_some_and(|e| e.name == "interface"))
            .nth(index)
            .map(|(i, _)| i)
            .ok_or(ModelError::NoSuchInterface(index))?;
        devices.children.remove(pos);
        Ok(())
    }

    fn path(&self, path: &[&str]) -> Option<&Element> {
        path.iter()
            .try_fold(&self.root, |el, name| el.get_child(*name))
    }

    fn child_text(&self, path: &[&str]) -> Option<&str> {
        self.path(path).and_then(text_of)
    }
}

fn is_disk(e: &Element, target: &str) -> bool {
    e.name == "disk"
        && e.get_child("target")
            .and_then(|t| t.attributes.get("dev"))
            .is_some_and(|d| d == target)
}

/// Appends `el` after the last device of its kind (or at the end).
fn insert_device(root: &mut Element, kind: &str, el: Element) {
    let devices = child_or_insert(root, "devices");
    let at = devices
        .children
        .iter()
        .rposition(|n| n.as_element().is_some_and(|e| e.name == kind))
        .map_or(devices.children.len(), |i| i + 1);
    devices.children.insert(at, XMLNode::Element(el));
}

/// Writes `nic` into an `<interface>`, keeping its MAC, address and
/// anything else virt-oxide doesn't edit.
fn write_interface(e: &mut Element, nic: &Interface) {
    let (kind, key, value) = match &nic.source {
        NetSource::Network(n) => ("network", Some("network"), n.as_str()),
        NetSource::Bridge(b) => ("bridge", Some("bridge"), b.as_str()),
        NetSource::Direct(d) => ("direct", Some("dev"), d.as_str()),
        NetSource::User => ("user", None, ""),
        NetSource::Other(k) => (k.as_str(), None, ""),
    };
    let other = matches!(nic.source, NetSource::Other(_));
    e.attributes.insert("type".into(), kind.into());
    if !other {
        remove_children(e, "source");
        if let Some(key) = key {
            let mut source = Element::new("source");
            source.attributes.insert(key.into(), value.into());
            if kind == "direct" {
                source.attributes.insert("mode".into(), "bridge".into());
            }
            // After <mac>, if there is one, as libvirt writes it.
            let at = e
                .children
                .iter()
                .position(|n| n.as_element().is_some_and(|c| c.name == "mac"))
                .map_or(0, |i| i + 1);
            e.children.insert(at, XMLNode::Element(source));
        }
    }
    remove_children(e, "model");
    if let Some(m) = &nic.model {
        let mut model = Element::new("model");
        model.attributes.insert("type".into(), m.clone());
        e.children.push(XMLNode::Element(model));
    }
    remove_children(e, "link");
    if !nic.link_up {
        let mut link = Element::new("link");
        link.attributes.insert("state".into(), "down".into());
        e.children.push(XMLNode::Element(link));
    }
}

pub(crate) fn text_of(el: &Element) -> Option<&str> {
    el.children.iter().find_map(XMLNode::as_text)
}

pub(crate) fn set_text(el: &mut Element, text: &str) {
    el.children.retain(|n| n.as_text().is_none());
    el.children.insert(0, XMLNode::Text(text.to_owned()));
}

pub(crate) fn child_or_insert<'a>(parent: &'a mut Element, name: &str) -> &'a mut Element {
    if parent.get_child(name).is_none() {
        parent.children.push(XMLNode::Element(Element::new(name)));
    }
    parent.get_mut_child(name).expect("just inserted")
}

fn strip_namespaces(el: &mut Element) {
    el.namespaces = None;
    for child in el.children.iter_mut().filter_map(XMLNode::as_mut_element) {
        strip_namespaces(child);
    }
}

/// An element as indented XML with no declaration.
fn element_xml(el: &Element) -> String {
    let mut out = Vec::new();
    let config = EmitterConfig::new()
        .perform_indent(true)
        .indent_string("  ")
        .write_document_declaration(false);
    el.write_with_config(&mut out, config)
        .expect("writing XML to a Vec cannot fail");
    String::from_utf8(out).expect("xmltree writes UTF-8")
}

pub(crate) fn remove_children(parent: &mut Element, name: &str) {
    parent
        .children
        .retain(|n| n.as_element().is_none_or(|e| e.name != name));
}

fn to_kib(value: u64, unit: &str) -> u64 {
    match unit {
        "b" | "bytes" => value / 1024,
        "KB" => value * 1000 / 1024,
        "k" | "KiB" => value,
        "MB" => value * 1_000_000 / 1024,
        "M" | "MiB" => value * 1024,
        "GB" => value * 1_000_000_000 / 1024,
        "G" | "GiB" => value * 1024 * 1024,
        "TB" => value * 1_000_000_000_000 / 1024,
        "T" | "TiB" => value * 1024 * 1024 * 1024,
        _ => value,
    }
}
