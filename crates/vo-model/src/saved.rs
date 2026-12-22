//! A VM saved to a folder: its definition naming the disk images beside it
//! rather than the host's own, so the folder can be moved about.

use xmltree::{Element, XMLNode};

use crate::boot::VO_NS;
use crate::{Domain, child_or_insert, remove_children};

/// A hard disk to copy with the VM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardDisk {
    /// `vda`, `sda`…
    pub target: String,
    pub path: String,
    /// QEMU's name for its format (`qcow2`, `raw`).
    pub format: String,
    /// It has snapshot layers under it.
    pub layered: bool,
}

fn is_saved_mark(e: &Element) -> bool {
    e.name == "saved" && e.namespace.as_deref() == Some(VO_NS)
}

fn elements_mut(e: &mut Element) -> impl Iterator<Item = &mut Element> {
    e.children.iter_mut().filter_map(|n| match n {
        XMLNode::Element(e) => Some(e),
        _ => None,
    })
}

fn device(e: &Element) -> &str {
    e.attributes.get("device").map_or("disk", String::as_str)
}

fn target(e: &Element) -> &str {
    e.get_child("target")
        .and_then(|t| t.attributes.get("dev"))
        .map_or("", String::as_str)
}

impl Domain {
    /// Whether this definition is a saved VM's, whose files are beside it.
    pub fn is_saved(&self) -> bool {
        self.root.get_child("metadata").is_some_and(|m| {
            m.children
                .iter()
                .filter_map(XMLNode::as_element)
                .any(is_saved_mark)
        })
    }

    pub fn set_saved(&mut self, saved: bool) {
        if let Some(md) = self.root.get_mut_child("metadata") {
            md.children
                .retain(|n| !n.as_element().is_some_and(is_saved_mark));
            if md.children.is_empty() {
                remove_children(&mut self.root, "metadata");
            }
        }
        if saved {
            let mark = Element::parse(format!("<vo:saved xmlns:vo=\"{VO_NS}\"/>").as_bytes())
                .expect("mark XML parses");
            child_or_insert(&mut self.root, "metadata")
                .children
                .push(XMLNode::Element(mark));
        }
    }

    /// The VM's hard disks, or why one can't be copied to a file.
    pub fn hard_disks(&self) -> Result<Vec<HardDisk>, String> {
        let mut out = Vec::new();
        let devices = self.root.get_child("devices");
        for e in devices
            .iter()
            .flat_map(|d| d.children.iter().filter_map(XMLNode::as_element))
            .filter(|e| e.name == "disk" && !matches!(device(e), "cdrom" | "floppy"))
        {
            let target = target(e).to_owned();
            let kind = e.attributes.get("type").map_or("file", String::as_str);
            let source = e.get_child("source");
            let path = match kind {
                "file" => source.and_then(|s| s.attributes.get("file")),
                "block" => source.and_then(|s| s.attributes.get("dev")),
                _ => None,
            };
            let Some(path) = path.filter(|_| device(e) == "disk") else {
                return Err(format!(
                    "Hard disk {target} isn't a disk image or a drive of the host's ({kind}), \
                     so it can't be copied to a folder."
                ));
            };
            out.push(HardDisk {
                target,
                path: path.clone(),
                format: e
                    .get_child("driver")
                    .and_then(|d| d.attributes.get("type"))
                    .cloned()
                    .unwrap_or_else(|| {
                        if kind == "block" {
                            "raw".into()
                        } else {
                            crate::image_format(path).to_owned()
                        }
                    }),
                layered: e
                    .get_child("backingStore")
                    .is_some_and(|b| b.get_child("source").is_some()),
            });
        }
        Ok(out)
    }

    /// Points hard disk `target` at the image `file`, which stands on its
    /// own (no snapshot layers).
    pub fn set_hard_disk_file(&mut self, target_dev: &str, file: &str, format: &str) {
        let Some(devices) = self.root.get_mut_child("devices") else {
            return;
        };
        for e in elements_mut(devices).filter(|e| e.name == "disk" && target(e) == target_dev) {
            e.attributes.insert("type".into(), "file".into());
            child_or_insert(e, "driver")
                .attributes
                .insert("type".into(), format.into());
            remove_children(e, "backingStore");
            let source = child_or_insert(e, "source");
            source.attributes.clear();
            source.attributes.insert("file".into(), file.into());
            // What's left describes the old file on its host.
            source
                .children
                .retain(|n| n.as_element().is_some_and(|c| c.name == "encryption"));
        }
    }

    /// Lets the VM start without its CD and floppy images, on a host that
    /// doesn't have them.
    pub fn make_media_optional(&mut self) {
        let Some(devices) = self.root.get_mut_child("devices") else {
            return;
        };
        for e in elements_mut(devices)
            .filter(|e| e.name == "disk" && matches!(device(e), "cdrom" | "floppy"))
        {
            if let Some(s) = e.get_mut_child("source")
                && s.attributes.contains_key("file")
            {
                s.attributes
                    .insert("startupPolicy".into(), "optional".into());
            }
        }
    }

    /// The file holding the VM's UEFI variables, and its format.
    pub fn nvram_file(&self) -> Option<(String, String)> {
        let n = self.root.get_child("os")?.get_child("nvram")?;
        let path = n
            .get_child("source")
            .and_then(|s| s.attributes.get("file").cloned())
            .or_else(|| n.get_text().map(|t| t.trim().to_owned()))
            .filter(|p| !p.is_empty())?;
        let format = n.attributes.get("format").map_or("raw", String::as_str);
        Some((path, format.to_owned()))
    }

    /// Keeps the UEFI variables in `file`, or with `None` has libvirt make
    /// new ones from the firmware's template.
    pub fn set_nvram_file(&mut self, file: Option<&str>) {
        if let Some(n) = self
            .root
            .get_mut_child("os")
            .and_then(|os| os.get_mut_child("nvram"))
        {
            n.attributes.shift_remove("type");
            n.children = file.map(|f| XMLNode::Text(f.into())).into_iter().collect();
        }
    }

    pub fn set_name(&mut self, name: &str) {
        child_or_insert(&mut self.root, "name").children = vec![XMLNode::Text(name.into())];
    }

    /// Drops the UUID and MAC addresses, so libvirt gives the VM its own.
    pub fn drop_identity(&mut self) {
        remove_children(&mut self.root, "uuid");
        if let Some(devices) = self.root.get_mut_child("devices") {
            for e in elements_mut(devices).filter(|e| e.name == "interface") {
                remove_children(e, "mac");
            }
        }
    }

    /// Forgets the QEMU and UEFI firmware files the definition names when
    /// this host doesn't have them, so libvirt picks its own.
    pub fn fit_host_files(&mut self, exists: impl Fn(&str) -> bool) {
        let gone = |e: Option<&Element>| {
            e.and_then(|e| e.get_text())
                .is_some_and(|t| !exists(t.trim()))
        };
        if let Some(devices) = self.root.get_mut_child("devices")
            && gone(devices.get_child("emulator"))
        {
            remove_children(devices, "emulator");
        }
        if let Some(os) = self.root.get_mut_child("os")
            && os.attributes.contains_key("firmware")
            && gone(os.get_child("loader"))
        {
            // Another build's variables may not fit the firmware picked.
            remove_children(os, "loader");
            remove_children(os, "nvram");
            self.ask_for_stateful_uefi();
        }
    }
}
