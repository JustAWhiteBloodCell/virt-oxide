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
