//! Deleting and renaming a VM: which disk images to offer for deletion
//! with it, and which new names to accept.

use vo_model::{DiskDevice, Domain};

/// A disk image Delete can remove along with the VM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskChoice {
    pub path: String,
    /// `sda`, `vda`…
    pub target: String,
    /// A CD/DVD image, usually an installer other VMs use too.
    pub cdrom: bool,
    /// Ticked to delete.
    pub checked: bool,
}

impl DiskChoice {
    pub fn label(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn detail(&self) -> String {
        let kind = if self.cdrom { "CD/DVD" } else { "Hard disk" };
        let dir = self.path.rsplit_once('/').map_or("", |(d, _)| d);
        format!("{kind} {} · {dir}", self.target)
    }
}

/// The VM's image files, hard disks ticked and CD images not, like
/// virt-manager's Delete. Empty drives are left out.
pub fn delete_choices(xml: &str) -> Vec<DiskChoice> {
    let Ok(d) = Domain::parse(xml) else {
        return Vec::new();
    };
    let mut out: Vec<DiskChoice> = Vec::new();
    for disk in d.disks() {
        let Some(path) = disk.source.filter(|p| !p.is_empty()) else {
            continue;
        };
        if out.iter().any(|c| c.path == path) {
            continue;
        }
        let cdrom = matches!(disk.device, DiskDevice::Cdrom | DiskDevice::Floppy);
        out.push(DiskChoice {
            path,
            target: disk.target,
            cdrom,
            checked: !cdrom,
        });
    }
    out
}

/// What's wrong with renaming `name` to `new_name`, if anything. `taken`
/// are the host's VM names.
pub fn rename_problem(name: &str, new_name: &str, taken: &[&str]) -> Option<String> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Some("Type a name".into());
    }
    if new_name == name {
        return Some("That's its name already".into());
    }
    if new_name.contains('/') {
        return Some("A name can't contain /".into());
    }
    if taken.contains(&new_name) {
        return Some(format!("There's already a VM called {new_name}"));
    }
    None
}

/// A free name for a clone of `name`, like virt-manager: `name-clone`,
/// then `name-clone-2`…
pub fn clone_name(name: &str, taken: &[&str]) -> String {
    let base = format!("{name}-clone");
    std::iter::once(base.clone())
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|c| !taken.contains(&c.as_str()))
        .expect("an unused name exists")
}

/// The file name for the clone's copy of the image at `path`: the VM's
/// name swapped for the clone's where the file carries it, else the
/// clone's name put in front.
pub fn clone_disk_name(path: &str, name: &str, new_name: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    if file.contains(name) {
        file.replacen(name, new_name, 1)
    } else {
        format!("{new_name}-{file}")
    }
}

/// The hard disk images a clone copies, each with its copy's file name.
/// CD/DVD and floppy images are shared, as virt-manager does.
pub fn clone_copies(xml: &str, new_name: &str) -> Vec<(String, String)> {
    let Ok(d) = Domain::parse(xml) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for disk in d.disks() {
        if matches!(disk.device, DiskDevice::Cdrom | DiskDevice::Floppy) {
            continue;
        }
        let Some(path) = disk.source.filter(|p| !p.is_empty()) else {
            continue;
        };
        if out.iter().all(|(p, _)| *p != path) {
            let file = clone_disk_name(&path, d.name(), new_name);
            out.push((path, file));
        }
    }
    out
}

/// The definition of a clone: named `new_name`, without the UUID, MAC
/// addresses and UEFI variable file that are the source's own (libvirt
/// makes new ones), its disk images swapped per `copies` (old path, new
/// path).
pub fn clone_xml(xml: &str, new_name: &str, copies: &[(String, String)]) -> Result<String, String> {
    use xmltree::{Element, XMLNode};
    let d = Domain::parse(xml).map_err(|e| e.to_string())?;
    let mut root = d.element().clone();
    let set_text = |el: &mut Element, text: &str| {
        el.children = vec![XMLNode::Text(text.to_owned())];
    };
    if let Some(name) = root.get_mut_child("name") {
        set_text(name, new_name);
    }
    root.children
        .retain(|n| !matches!(n, XMLNode::Element(e) if e.name == "uuid"));
    if let Some(os) = root.get_mut_child("os") {
        // Keeps a template attribute, so libvirt makes fresh variables.
        if let Some(nvram) = os.get_mut_child("nvram") {
            nvram.children.clear();
        }
    }
    if let Some(devices) = root.get_mut_child("devices") {
        for node in &mut devices.children {
            let XMLNode::Element(dev) = node else {
                continue;
            };
            match dev.name.as_str() {
                "interface" => dev
                    .children
                    .retain(|n| !matches!(n, XMLNode::Element(e) if e.name == "mac")),
                "disk" => {
                    if let Some(src) = dev.get_mut_child("source") {
                        for attr in ["file", "dev"] {
                            if let Some(path) = src.attributes.get_mut(attr)
                                && let Some((_, new)) = copies.iter().find(|(old, _)| old == path)
                            {
                                *path = new.clone();
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    let config = xmltree::EmitterConfig::new()
        .perform_indent(true)
        .indent_string("  ")
        .write_document_declaration(false);
    root.write_with_config(&mut out, config)
        .map_err(|e| e.to_string())?;
    String::from_utf8(out).map_err(|e| e.to_string())
}
