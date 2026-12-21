//! Network adapter models a host can emulate.
//!
//! QEMU lists its devices with `-device help`; the network ones on a PCI
//! bus are what a libvirt `<model type='…'/>` can name (libvirt calls
//! `virtio-net-pci` just `virtio`). Without that list, the driver's usual
//! few.

use crate::connection::Driver;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NicModel {
    /// What libvirt's `<model type='…'/>` takes.
    pub model: String,
    /// QEMU's description, when it has one.
    pub description: Option<String>,
}

impl NicModel {
    fn new(model: &str, description: Option<&str>) -> Self {
        Self {
            model: model.to_owned(),
            description: description.map(str::to_owned),
        }
    }

    /// The short name shown on the adapter's button.
    pub fn label(&self) -> String {
        match self.model.as_str() {
            "virtio" => "VirtIO".into(),
            "virtio-transitional" => "VirtIO (transitional)".into(),
            "virtio-non-transitional" => "VirtIO (non-transitional)".into(),
            "rtl8139" => "RTL8139".into(),
            other => other.into(),
        }
    }
}

/// Network devices that aren't adapters a VM's `<interface>` can be.
const NOT_ADAPTERS: &[&str] = &["rocker"];

/// The PCI network adapters in QEMU's `-device help` output.
pub fn parse_device_help(text: &str) -> Vec<NicModel> {
    let mut out: Vec<NicModel> = text
        .lines()
        .skip_while(|l| l.trim() != "Network devices:")
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let name = quoted_after(line, "name ")?;
            let bus = line.split(", ").find_map(|p| p.strip_prefix("bus "))?;
            if bus.trim() != "PCI" || NOT_ADAPTERS.contains(&name) {
                return None;
            }
            let model = match name {
                "virtio-net-pci" => "virtio",
                "virtio-net-pci-transitional" => "virtio-transitional",
                "virtio-net-pci-non-transitional" => "virtio-non-transitional",
                other => other,
            };
            Some(NicModel::new(model, quoted_after(line, "desc ")))
        })
        .collect();
    out.sort_by(|a, b| a.model.cmp(&b.model));
    out.dedup_by(|a, b| a.model == b.model);
    sorted(out)
}

/// Every device name (and alias) in QEMU's `-device help` output,
/// lowercased: what the host's QEMU was built with.
pub fn parse_device_names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .lines()
        .flat_map(|line| [quoted_after(line, "name "), quoted_after(line, "alias ")])
        .flatten()
        .map(str::to_ascii_lowercase)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// In alphabetical order of the names shown, ignoring case.
fn sorted(mut models: Vec<NicModel>) -> Vec<NicModel> {
    models.sort_by_cached_key(|m| m.label().to_lowercase());
    models
}

/// The text in quotes after `key` in `line`.
fn quoted_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = &line[line.find(key)? + key.len()..];
    let rest = rest.strip_prefix('"')?;
    Some(&rest[..rest.find('"')?])
}

/// QEMU's OpenGL display devices in its `-device help` output
/// (`virtio-vga-gl`, `virtio-gpu-gl-pci`), the ones that do 3D. Distros
/// package them apart from QEMU, and without them libvirt quietly gives a
/// 3D VM a 2D `virtio-vga`.
pub fn gl_devices(help: &str) -> Vec<String> {
    let mut out: Vec<String> = help
        .lines()
        .filter(|l| l.contains("bus PCI"))
        .filter_map(|l| quoted_after(l, "name "))
        .filter(|n| n.starts_with("virtio-") && n.split('-').any(|p| p == "gl"))
        .filter(|n| !n.contains("vhost") && !n.contains("rutabaga"))
        .map(str::to_owned)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The emulator binary in libvirt's domain capabilities (`<path>`).
pub fn emulator_path(domcaps: &str) -> Option<String> {
    let root = xmltree::Element::parse(domcaps.as_bytes()).ok()?;
    let path = root.get_child("path")?.get_text()?.trim().to_owned();
    // It's run, over ssh too: a plain path only.
    path.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/_.-+".contains(c))
        .then_some(path)
        .filter(|p| p.starts_with('/'))
}

/// What to offer on a host: QEMU's own list when it could be read, else the
/// driver's usual few. bhyve emulates its own and ignores QEMU's.
pub fn models_for(driver: Driver, probed: &[NicModel]) -> Vec<NicModel> {
    if driver == Driver::Qemu && !probed.is_empty() {
        return sorted(probed.to_vec());
    }
    sorted(
        driver
            .nic_models()
            .iter()
            .map(|(m, _)| NicModel::new(m, None))
            .collect(),
    )
}
