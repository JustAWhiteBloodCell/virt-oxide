//! Boot order and the firmware's boot menu. libvirt takes the order two
//! ways: `<os><boot dev='hd'/>` lines by device kind, or `<boot order='n'/>`
//! inside each device. virt-oxide reads both and writes the second, which
//! can order two disks of the same kind.

use xmltree::{Element, XMLNode};

use crate::{Domain, child_or_insert, remove_children};

/// A device the VM could boot from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootDevice {
    /// The disk's target (`vda`) or `net0`, `net1`… for adapters.
    pub id: String,
    pub label: String,
    /// In the boot order.
    pub enabled: bool,
}

/// A bootable device's element: its id, label, kind for `<boot dev>`,
/// and its own `<boot order>`.
struct Candidate {
    id: String,
    label: String,
    dev: &'static str,
    order: Option<u32>,
}

fn candidates(root: &Element) -> Vec<Candidate> {
    let Some(devices) = root.get_child("devices") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut nics = 0;
    for e in devices.children.iter().filter_map(XMLNode::as_element) {
        let order = e
            .get_child("boot")
            .and_then(|b| b.attributes.get("order"))
            .and_then(|o| o.parse().ok());
        match e.name.as_str() {
            "disk" => {
                let Some(target) = e
                    .get_child("target")
                    .and_then(|t| t.attributes.get("dev"))
                    .cloned()
                else {
                    continue;
                };
                let (dev, what) = match e.attributes.get("device").map(String::as_str) {
                    Some("cdrom") => ("cdrom", "CD/DVD"),
                    Some("floppy") => ("fd", "Floppy"),
                    _ => ("hd", "Hard disk"),
                };
                out.push(Candidate {
                    label: format!("{what} ({target})"),
                    id: target,
                    dev,
                    order,
                });
            }
            "interface" => {
                out.push(Candidate {
                    id: format!("net{nics}"),
                    label: format!("Network adapter {}", nics + 1),
                    dev: "network",
                    order,
                });
                nics += 1;
            }
            _ => {}
        }
    }
    out
}

impl Domain {
    /// Every bootable device: those in the boot order first, in it, then
    /// the rest in the order the VM lists them.
    pub fn boot_order(&self) -> Vec<BootDevice> {
        let all = candidates(&self.root);
        let mut on: Vec<(u32, &Candidate)> = Vec::new();
        if all.iter().any(|c| c.order.is_some()) {
            on.extend(all.iter().filter_map(|c| Some((c.order?, c))));
        } else {
            let devs: Vec<&str> = self
                .root
                .get_child("os")
                .map(|os| {
                    os.children
                        .iter()
                        .filter_map(XMLNode::as_element)
                        .filter(|e| e.name == "boot")
                        .filter_map(|e| e.attributes.get("dev").map(String::as_str))
                        .collect()
                })
                .unwrap_or_default();
            let mut n = 0;
            for dev in devs {
                for c in all.iter().filter(|c| c.dev == dev) {
                    n += 1;
                    on.push((n, c));
                }
            }
        }
        on.sort_by_key(|(n, _)| *n);
        let mut out: Vec<BootDevice> = on
            .iter()
            .map(|(_, c)| BootDevice {
                id: c.id.clone(),
                label: c.label.clone(),
                enabled: true,
            })
            .collect();
        for c in &all {
            if !out.iter().any(|b| b.id == c.id) {
                out.push(BootDevice {
                    id: c.id.clone(),
                    label: c.label.clone(),
                    enabled: false,
                });
            }
        }
        out
    }

    /// Boots from `ids` (as [`BootDevice::id`]) in that order, and from
    /// nothing else.
    pub fn set_boot_order(&mut self, ids: &[String]) {
        if let Some(os) = self.root.get_mut_child("os") {
            remove_children(os, "boot");
        }
        let Some(devices) = self.root.get_mut_child("devices") else {
            return;
        };
        let mut nics = 0;
        for e in devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
        {
            let id = match e.name.as_str() {
                "disk" => e
                    .get_child("target")
                    .and_then(|t| t.attributes.get("dev"))
                    .cloned(),
                "interface" => {
                    nics += 1;
                    Some(format!("net{}", nics - 1))
                }
                _ => None,
            };
            let Some(id) = id else { continue };
            remove_children(e, "boot");
            if let Some(i) = ids.iter().position(|x| *x == id) {
                let mut b = Element::new("boot");
                b.attributes.insert("order".into(), (i + 1).to_string());
                e.children.push(XMLNode::Element(b));
            }
        }
    }

    /// The firmware offers a boot menu (press Esc or F12 at start).
    pub fn boot_menu(&self) -> bool {
        self.root
            .get_child("os")
            .and_then(|os| os.get_child("bootmenu"))
            .and_then(|b| b.attributes.get("enable"))
            .is_some_and(|v| v == "yes")
    }

    pub fn set_boot_menu(&mut self, on: bool) {
        let os = child_or_insert(&mut self.root, "os");
        remove_children(os, "bootmenu");
        if on {
            let mut b = Element::new("bootmenu");
            b.attributes.insert("enable".into(), "yes".into());
            b.attributes.insert("timeout".into(), "3000".into());
            os.children.push(XMLNode::Element(b));
        }
    }
}

/// virt-oxide's own metadata namespace.
pub(crate) const VO_NS: &str = "https://github.com/justawhitebloodcell/virt-oxide";

fn is_install_mark(e: &Element) -> bool {
    e.name == "install" && e.namespace.as_deref() == Some(VO_NS)
}

impl Domain {
    /// The CD/DVD drive (by target) holding the installer, to eject when
    /// the guest first shuts down after installing.
    pub fn install_media(&self) -> Option<String> {
        self.root
            .get_child("metadata")?
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .find(|e| is_install_mark(e))?
            .attributes
            .get("eject")
            .cloned()
    }

    /// Marks drive `target` as holding the installer, or clears the mark.
    pub fn set_install_media(&mut self, target: Option<&str>) {
        if let Some(md) = self.root.get_mut_child("metadata") {
            md.children
                .retain(|n| !n.as_element().is_some_and(is_install_mark));
            if md.children.is_empty() {
                remove_children(&mut self.root, "metadata");
            }
        }
        let Some(target) = target else { return };
        let mut mark = Element::parse(format!("<vo:install xmlns:vo=\"{VO_NS}\"/>").as_bytes())
            .expect("mark XML parses");
        mark.attributes.insert("eject".into(), target.into());
        child_or_insert(&mut self.root, "metadata")
            .children
            .push(XMLNode::Element(mark));
    }

    /// The install is over: ejects the marked installer disc and clears
    /// the mark. Whether there was one.
    pub fn finish_install(&mut self) -> bool {
        let Some(target) = self.install_media() else {
            return false;
        };
        let _ = self.set_media(&target, None);
        self.set_install_media(None);
        true
    }
}
