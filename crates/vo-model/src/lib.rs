//! A typed, lossless view over libvirt domain XML.
//!
//! [`Domain`] keeps the whole XML tree and exposes typed getters and setters
//! for the parts virt-oxide understands. Everything else (unknown elements,
//! `qemu:commandline`, attributes we never read) survives a parse/serialise
//! round trip untouched. That is a hard rule: saving a VM must never drop
//! settings that virt-oxide does not know about.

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
        let mut out = Vec::new();
        let config = EmitterConfig::new()
            .perform_indent(true)
            .indent_string("  ")
            .write_document_declaration(false);
        self.root
            .write_with_config(&mut out, config)
            .expect("writing XML to a Vec cannot fail");
        String::from_utf8(out).expect("xmltree writes UTF-8")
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

    /// Sets the number of virtual CPUs, keeping `placement` and `cpuset`.
    pub fn set_vcpus(&mut self, n: u32) {
        set_text(child_or_insert(&mut self.root, "vcpu"), &n.to_string());
    }

    pub fn vcpus(&self) -> u32 {
        self.child_text(&["vcpu"])
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(1)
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
    /// matching OVMF build and creates fresh NVRAM on the next define.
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
        let wants_smm = matches!(firmware, Firmware::Uefi { secure_boot: true });
        if wants_smm {
            let features = child_or_insert(&mut self.root, "features");
            let smm = child_or_insert(features, "smm");
            smm.attributes.insert("state".into(), "on".into());
        }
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
    pub fn set_disk_bus(&mut self, target: &str, bus: DiskBus) -> Result<(), ModelError> {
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
        let new_dev = match (bus.target_prefix(), target.get(2..)) {
            (Some(prefix), Some(suffix)) if target.len() > 2 => format!("{prefix}{suffix}"),
            _ => target.to_owned(),
        };
        t.attributes.insert("bus".into(), bus.as_str().into());
        t.attributes.insert("dev".into(), new_dev);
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

fn text_of(el: &Element) -> Option<&str> {
    el.children.iter().find_map(XMLNode::as_text)
}

fn set_text(el: &mut Element, text: &str) {
    el.children.retain(|n| n.as_text().is_none());
    el.children.insert(0, XMLNode::Text(text.to_owned()));
}

fn child_or_insert<'a>(parent: &'a mut Element, name: &str) -> &'a mut Element {
    if parent.get_child(name).is_none() {
        parent.children.push(XMLNode::Element(Element::new(name)));
    }
    parent.get_mut_child(name).expect("just inserted")
}

fn remove_children(parent: &mut Element, name: &str) {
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
