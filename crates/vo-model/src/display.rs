//! 3D acceleration (virgl and Venus) and PCI passthrough.
//!
//! virgl is plain libvirt XML: a virtio video model with `accel3d`, plus an
//! OpenGL-capable display. Venus has no libvirt XML of its own yet, so it
//! is switched on with a `qemu:override` of the video device's `venus`
//! property, which needs `blob` resources and shared guest memory.

use xmltree::{Element, XMLNode};

use crate::{Domain, ModelError, child_or_insert, insert_device, remove_children};

const QEMU_NS: &str = "http://libvirt.org/schemas/domain/qemu/1.0";
/// The alias virt-oxide gives the video device so the override can find it.
/// libvirt requires user aliases to start with `ua-`.
const VIDEO_ALIAS: &str = "ua-video0";
/// What the build before the QEMU wrapper gave Venus VMs: libvirt's own
/// sandbox (`qemu_command.c`) without `spawn=deny`, in place of libvirt's.
/// Only removed now, when a VM moves to the wrapper.
const OLD_VENUS_SANDBOX: &str = "on,obsolete=deny,elevateprivileges=deny,resourcecontrol=deny";
/// Where Set Up 3D puts virt-oxide's QEMU wrapper: the wrapper for
/// `/usr/bin/qemu-system-x86_64` is this followed by that path. It runs
/// the QEMU it is named after, with the same arguments, except as
/// [`SANDBOX_SPAWN_ENV`] says.
pub const QEMU_WRAPPER_DIR: &str = "/usr/local/libexec/virt-oxide";
/// Set to `allow` in a VM's `<qemu:commandline>` environment, it has the
/// wrapper turn `spawn=deny` and `elevateprivileges=deny` (setpgid) in
/// libvirt's `-sandbox` to `allow`, so QEMU can start Venus's render
/// server. Every other
/// rule of libvirt's sandbox stays, and other VMs aren't touched.
pub const SANDBOX_SPAWN_ENV: &str = "VIRT_OXIDE_SANDBOX_SPAWN";
/// Host memory window for Venus blob resources (4 GiB).
const VENUS_HOSTMEM: &str = "4294967296";

/// How the guest's display is accelerated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Accel {
    /// Plain 2D: whatever video model the VM has, no host GPU involved.
    #[default]
    Basic,
    /// OpenGL through virglrenderer.
    Virgl,
    /// Vulkan through virglrenderer's Venus backend (OpenGL too).
    Venus,
}

/// 3D settings of a VM.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Display3d {
    pub accel: Accel,
    /// The host render node (`/dev/dri/renderD128`), or `None` to let
    /// libvirt pick one.
    pub render_node: Option<String>,
}

impl Domain {
    /// The VM's 3D acceleration, read back from its XML.
    pub fn display3d(&self) -> Display3d {
        let Some(devices) = self.root.get_child("devices") else {
            return Display3d::default();
        };
        let accel3d = children(devices, "video")
            .filter_map(|v| v.get_child("model"))
            .filter_map(|m| m.get_child("acceleration"))
            .any(|a| attr(a, "accel3d") == Some("yes"));
        let render_node = children(devices, "graphics")
            .filter_map(|g| g.get_child("gl"))
            .find_map(|gl| attr(gl, "rendernode"))
            .map(str::to_owned);
        let accel = match (accel3d, self.venus_property().is_some()) {
            (false, _) => Accel::Basic,
            (true, false) => Accel::Virgl,
            (true, true) => Accel::Venus,
        };
        Display3d { accel, render_node }
    }

    /// Whether a SPICE display draws with OpenGL itself (`<gl enable='yes'>`),
    /// handing GPU buffers to the client: the console then shows black.
    pub fn spice_gl(&self) -> bool {
        self.root.get_child("devices").is_some_and(|d| {
            children(d, "graphics")
                .filter(|g| attr(g, "type") == Some("spice"))
                .filter_map(|g| g.get_child("gl"))
                .any(|gl| attr(gl, "enable") == Some("yes"))
        })
    }

    /// Keeps the VM's 3D but renders it off-screen, into the picture the
    /// console shows, instead of through SPICE's OpenGL.
    pub fn render_gl_off_screen(&mut self) {
        let d = self.display3d();
        self.set_display3d(&d);
    }

    /// SPICE OpenGL: the SPICE display draws 3D itself and hands the
    /// client GPU buffers, on a local socket only (buffers can't cross a
    /// network), in place of rendering off-screen with egl-headless. Off
    /// renders off-screen again and listens on 127.0.0.1. Turning it on
    /// needs 3D and a SPICE display; returns whether the VM is as asked.
    pub fn set_spice_gl(&mut self, on: bool) -> bool {
        if !on {
            if self.spice_gl() {
                self.render_gl_off_screen();
            }
            return true;
        }
        let d3 = self.display3d();
        if d3.accel == Accel::Basic {
            return false;
        }
        let Some(devices) = self.root.get_mut_child("devices") else {
            return false;
        };
        let is = |e: &Element, kind: &str| e.name == "graphics" && attr(e, "type") == Some(kind);
        if !devices
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .any(|e| is(e, "spice"))
        {
            return false;
        }
        devices
            .children
            .retain(|n| !n.as_element().is_some_and(|e| is(e, "egl-headless")));
        let spice = devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .find(|e| is(e, "spice"))
            .expect("checked above");
        for k in ["port", "tlsPort", "autoport", "listen"] {
            spice.attributes.shift_remove(k);
        }
        remove_children(spice, "listen");
        remove_children(spice, "gl");
        let mut listen = Element::new("listen");
        listen.attributes.insert("type".into(), "none".into());
        spice.children.insert(0, XMLNode::Element(listen));
        let mut gl = Element::new("gl");
        gl.attributes.insert("enable".into(), "yes".into());
        if let Some(n) = d3.render_node {
            gl.attributes.insert("rendernode".into(), n);
        }
        spice.children.push(XMLNode::Element(gl));
        true
    }

    /// Switches 3D acceleration, rewriting only the elements it owns.
    pub fn set_display3d(&mut self, want: &Display3d) {
        self.clear_3d();
        if want.accel == Accel::Basic {
            return;
        }
        let venus = want.accel == Accel::Venus;
        let devices = child_or_insert(&mut self.root, "devices");

        // Video: virtio with 3D on the first (primary) adapter.
        if !devices
            .children
            .iter()
            .any(|n| n.as_element().is_some_and(|e| e.name == "video"))
        {
            insert_device(&mut self.root, "video", Element::new("video"));
        }
        let devices = child_or_insert(&mut self.root, "devices");
        let video = devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .find(|e| e.name == "video")
            .expect("ensured above");
        let model = child_or_insert(video, "model");
        if attr(model, "type") != Some("virtio") {
            // qxl's ram/vram/vgamem mean nothing to virtio.
            for k in ["ram", "vram", "vram64", "vgamem"] {
                model.attributes.shift_remove(k);
            }
            model.attributes.insert("type".into(), "virtio".into());
        }
        // libvirt picks the 3D (-gl) device for 3D; one it recorded is for
        // the old setting.
        model.attributes.shift_remove("device");
        if venus {
            model.attributes.insert("blob".into(), "on".into());
        }
        let mut acc = Element::new("acceleration");
        acc.attributes.insert("accel3d".into(), "yes".into());
        model.children.push(XMLNode::Element(acc));
        if venus {
            remove_children(video, "alias");
            let mut alias = Element::new("alias");
            alias.attributes.insert("name".into(), VIDEO_ALIAS.into());
            video.children.push(XMLNode::Element(alias));
        }

        // Display: render offscreen with egl-headless next to VNC/SPICE,
        // into the picture the console reads. (SPICE's own OpenGL scanout
        // hands the client GPU buffers instead and leaves that picture
        // black; clear_3d took it off.)
        let mut g = Element::new("graphics");
        g.attributes.insert("type".into(), "egl-headless".into());
        let mut gl = Element::new("gl");
        if let Some(n) = want.render_node.clone() {
            gl.attributes.insert("rendernode".into(), n);
        }
        g.children.push(XMLNode::Element(gl));
        insert_device(&mut self.root, "graphics", g);

        if venus {
            let mb = child_or_insert_before(&mut self.root, "memoryBacking", "devices");
            remove_children(mb, "source");
            remove_children(mb, "access");
            let mut source = Element::new("source");
            source.attributes.insert("type".into(), "memfd".into());
            let mut access = Element::new("access");
            access.attributes.insert("mode".into(), "shared".into());
            mb.children.push(XMLNode::Element(source));
            mb.children.push(XMLNode::Element(access));
            self.add_venus_override();
            self.add_venus_sandbox();
        }
    }

    /// PCI passthrough: adds `addr` (`dddd:bb:ss.f`) as a managed hostdev,
    /// so libvirt binds it to vfio-pci at power on and back afterwards.
    pub fn add_pci_hostdev(&mut self, addr: &str) -> Result<(), ModelError> {
        let parts = parse_pci(addr).ok_or_else(|| ModelError::BadPciAddress(addr.to_owned()))?;
        let canonical = format!(
            "{:04x}:{:02x}:{:02x}.{:x}",
            parts[0], parts[1], parts[2], parts[3]
        );
        if self.pci_hostdevs().contains(&canonical) {
            return Ok(());
        }
        let mut address = Element::new("address");
        for (k, v) in [
            ("domain", format!("0x{:04x}", parts[0])),
            ("bus", format!("0x{:02x}", parts[1])),
            ("slot", format!("0x{:02x}", parts[2])),
            ("function", format!("0x{:x}", parts[3])),
        ] {
            address.attributes.insert(k.into(), v);
        }
        let mut source = Element::new("source");
        source.children.push(XMLNode::Element(address));
        let mut hostdev = Element::new("hostdev");
        for (k, v) in [("mode", "subsystem"), ("type", "pci"), ("managed", "yes")] {
            hostdev.attributes.insert(k.into(), v.into());
        }
        hostdev.children.push(XMLNode::Element(source));
        insert_device(&mut self.root, "hostdev", hostdev);
        Ok(())
    }

    /// Stops passing `addr` through. Unknown addresses are ignored.
    pub fn remove_pci_hostdev(&mut self, addr: &str) {
        let Some(want) = parse_pci(addr) else {
            return;
        };
        let Some(devices) = self.root.get_mut_child("devices") else {
            return;
        };
        devices.children.retain(|n| {
            let Some(e) = n.as_element() else {
                return true;
            };
            if e.name != "hostdev" || attr(e, "type") != Some("pci") {
                return true;
            }
            let Some(a) = e.get_child("source").and_then(|s| s.get_child("address")) else {
                return true;
            };
            let hex = |k: &str| {
                attr(a, k).and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
            };
            let have = [hex("domain"), hex("bus"), hex("slot"), hex("function")];
            have != want.map(Some)
        });
    }

    /// Whether the VM has guest integration device `e`.
    pub fn has_extra(&self, e: Extra) -> bool {
        let Some(devices) = self.root.get_child("devices") else {
            return false;
        };
        devices
            .children
            .iter()
            .filter_map(XMLNode::as_element)
            .any(|el| e.matches(el))
    }

    /// Adds or removes guest integration device `e`.
    pub fn set_extra(&mut self, e: Extra, on: bool) {
        if on {
            if !self.has_extra(e) {
                let el = Element::parse(e.xml().as_bytes()).expect("built-in XML parses");
                insert_device(&mut self.root, &el.name.clone(), el);
            }
        } else if let Some(devices) = self.root.get_mut_child("devices") {
            devices
                .children
                .retain(|n| !n.as_element().is_some_and(|el| e.matches(el)));
        }
    }

    /// Whether the VM has a SPICE display, the only kind that shares the
    /// clipboard (through spice-vdagent in the guest).
    pub fn can_share_clipboard(&self) -> bool {
        self.displays().iter().any(|k| k == "spice")
    }

    /// Whether copy and paste between host and guest is allowed: false
    /// once a SPICE display says `<clipboard copypaste='no'/>`.
    pub fn clipboard_shared(&self) -> bool {
        !self.root.get_child("devices").is_some_and(|d| {
            children(d, "graphics")
                .filter(|g| attr(g, "type") == Some("spice"))
                .filter_map(|g| g.get_child("clipboard"))
                .any(|c| attr(c, "copypaste") == Some("no"))
        })
    }

    /// Allows or stops copy and paste between host and guest on every
    /// SPICE display. QEMU's SPICE server enforces it from the next power
    /// on, for any viewer; virt-oxide's console honours it at once.
    pub fn set_clipboard_shared(&mut self, on: bool) {
        let Some(devices) = self.root.get_mut_child("devices") else {
            return;
        };
        for g in devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .filter(|g| g.name == "graphics" && attr(g, "type") == Some("spice"))
        {
            remove_children(g, "clipboard");
            if !on {
                let mut c = Element::new("clipboard");
                c.attributes.insert("copypaste".into(), "no".into());
                g.children.push(XMLNode::Element(c));
            }
        }
    }

    /// Host folders shared with the guest, over virtiofs or 9p.
    pub fn shared_folders(&self) -> Vec<SharedFolder> {
        let Some(devices) = self.root.get_child("devices") else {
            return Vec::new();
        };
        children(devices, "filesystem")
            .filter_map(|f| {
                Some(SharedFolder {
                    source: attr(f.get_child("source")?, "dir")?.to_owned(),
                    tag: attr(f.get_child("target")?, "dir")?.to_owned(),
                    driver: folder_driver(f)?,
                })
            })
            .collect()
    }

    /// Shares host folder `source` with the guest, which mounts it by
    /// `tag`. virtiofs needs the guest's memory shared with virtiofsd, so
    /// that's switched on too; 9p is served by the hypervisor itself.
    pub fn add_shared_folder(&mut self, source: &str, tag: &str, driver: FolderDriver) {
        if self.shared_folders().iter().any(|f| f.tag == tag) {
            return;
        }
        let mut fs = Element::new("filesystem");
        fs.attributes.insert("type".into(), "mount".into());
        let accessmode = match driver {
            FolderDriver::Virtiofs => "passthrough",
            // bhyve takes nothing else, spelled out.
            FolderDriver::NineP if attr(&self.root, "type") == Some("bhyve") => "passthrough",
            // QEMU runs as its own user: "mapped" keeps the guest's owners
            // and modes in xattrs rather than needing root to chown.
            FolderDriver::NineP => "mapped",
        };
        fs.attributes.insert("accessmode".into(), accessmode.into());
        if driver == FolderDriver::Virtiofs {
            self.set_shared_memory(true);
            let mut d = Element::new("driver");
            d.attributes.insert("type".into(), "virtiofs".into());
            fs.children.push(XMLNode::Element(d));
        }
        for (name, v) in [("source", source), ("target", tag)] {
            let mut el = Element::new(name);
            el.attributes.insert("dir".into(), v.into());
            fs.children.push(XMLNode::Element(el));
        }
        insert_device(&mut self.root, "filesystem", fs);
    }

    /// Why the guest couldn't mount a folder shared over `driver` by
    /// `tag`, if it couldn't. `renaming` is the folder's own tag when it's
    /// being renamed, which it may keep.
    pub fn folder_tag_problem(
        &self,
        tag: &str,
        driver: FolderDriver,
        renaming: Option<&str>,
    ) -> Option<String> {
        if tag.is_empty() {
            return Some("Give the folder a name the guest mounts it by.".into());
        }
        if tag.chars().any(char::is_whitespace) {
            return Some(
                "A name can't have spaces: the guest's mount command takes it as one word.".into(),
            );
        }
        if driver == FolderDriver::Virtiofs && tag.len() > MAX_VIRTIOFS_TAG {
            return Some(format!(
                "virtiofs names can be at most {MAX_VIRTIOFS_TAG} bytes; this one is {}.",
                tag.len()
            ));
        }
        if Some(tag) != renaming && self.shared_folders().iter().any(|f| f.tag == tag) {
            return Some(format!("Another folder is already called “{tag}”."));
        }
        None
    }

    /// Gives the folder mounted as `old` the name `new`, unless the guest
    /// couldn't mount it by that ([`Self::folder_tag_problem`]).
    pub fn rename_shared_folder(&mut self, old: &str, new: &str) -> bool {
        let Some(f) = self.shared_folders().into_iter().find(|f| f.tag == old) else {
            return false;
        };
        if self.folder_tag_problem(new, f.driver, Some(old)).is_some() {
            return false;
        }
        let Some(devices) = self.root.get_mut_child("devices") else {
            return false;
        };
        let target = devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .filter(|e| e.name == "filesystem" && folder_driver(e).is_some())
            .filter_map(|e| e.get_mut_child("target"))
            .find(|t| attr(t, "dir") == Some(old));
        match target {
            Some(t) => {
                t.attributes.insert("dir".into(), new.into());
                true
            }
            None => false,
        }
    }

    /// Stops sharing the folder mounted as `tag`. Shared memory goes too
    /// when nothing else (a virtiofs folder, Venus) needs it.
    pub fn remove_shared_folder(&mut self, tag: &str) {
        if let Some(devices) = self.root.get_mut_child("devices") {
            devices.children.retain(|n| {
                !n.as_element().is_some_and(|e| {
                    e.name == "filesystem"
                        && folder_driver(e).is_some()
                        && e.get_child("target")
                            .is_some_and(|t| attr(t, "dir") == Some(tag))
                })
            });
        }
        let virtiofs = self
            .shared_folders()
            .iter()
            .any(|f| f.driver == FolderDriver::Virtiofs);
        if !virtiofs && self.display3d().accel != Accel::Venus {
            self.drop_our_shared_memory();
        }
    }

    /// The guest's memory is shared, so virtiofsd (or Venus) can reach
    /// it: `<memoryBacking><access mode='shared'/>`, or every NUMA cell
    /// sharing its memory.
    pub fn shared_memory(&self) -> bool {
        let backing = self
            .root
            .get_child("memoryBacking")
            .and_then(|mb| mb.get_child("access"))
            .is_some_and(|a| attr(a, "mode") == Some("shared"));
        let cells: Vec<&Element> = self
            .root
            .get_child("cpu")
            .and_then(|c| c.get_child("numa"))
            .map(|n| children(n, "cell").collect())
            .unwrap_or_default();
        let numa =
            !cells.is_empty() && cells.iter().all(|c| attr(c, "memAccess") == Some("shared"));
        backing || numa
    }

    /// Something in the VM can't work without shared memory: a virtiofs
    /// folder or Venus.
    pub fn needs_shared_memory(&self) -> bool {
        self.shared_folders()
            .iter()
            .any(|f| f.driver == FolderDriver::Virtiofs)
            || self.display3d().accel == Accel::Venus
    }

    /// Shares the guest's memory (backed by memfd unless something else
    /// already backs it, such as hugepages or a file), or stops sharing it.
    pub fn set_shared_memory(&mut self, on: bool) {
        if !on {
            if let Some(mb) = self.root.get_mut_child("memoryBacking") {
                remove_children(mb, "access");
                let memfd = mb
                    .get_child("source")
                    .is_some_and(|s| attr(s, "type") == Some("memfd"));
                if memfd {
                    remove_children(mb, "source");
                }
            }
            self.drop_empty_memory_backing();
            return;
        }
        let mb = child_or_insert_before(&mut self.root, "memoryBacking", "devices");
        if mb.get_child("source").is_none() && mb.get_child("hugepages").is_none() {
            let mut s = Element::new("source");
            s.attributes.insert("type".into(), "memfd".into());
            mb.children.push(XMLNode::Element(s));
        }
        // Over a private one, too: shared is what's asked for.
        remove_children(mb, "access");
        let mut a = Element::new("access");
        a.attributes.insert("mode".into(), "shared".into());
        mb.children.push(XMLNode::Element(a));
    }

    /// Takes away the memfd shared memory virt-oxide adds, leaving memory
    /// backed any other way as it was.
    fn drop_our_shared_memory(&mut self) {
        if let Some(mb) = self.root.get_mut_child("memoryBacking") {
            let memfd = mb
                .get_child("source")
                .is_some_and(|s| attr(s, "type") == Some("memfd"));
            let shared = mb
                .get_child("access")
                .is_some_and(|a| attr(a, "mode") == Some("shared"));
            if memfd && shared {
                remove_children(mb, "source");
                remove_children(mb, "access");
            }
        }
        self.drop_empty_memory_backing();
    }

    fn drop_empty_memory_backing(&mut self) {
        if self
            .root
            .get_child("memoryBacking")
            .is_some_and(|mb| mb.children.iter().all(|n| n.as_element().is_none()))
        {
            remove_children(&mut self.root, "memoryBacking");
        }
    }

    /// USB devices passed through, as (vendor, product) ids.
    pub fn usb_hostdevs(&self) -> Vec<(u16, u16)> {
        let Some(devices) = self.root.get_child("devices") else {
            return Vec::new();
        };
        children(devices, "hostdev")
            .filter(|e| attr(e, "type") == Some("usb"))
            .filter_map(usb_ids)
            .collect()
    }

    /// Passes the host's USB device `vendor:product` through, wherever
    /// it's plugged in.
    pub fn add_usb_hostdev(&mut self, vendor: u16, product: u16) {
        if self.usb_hostdevs().contains(&(vendor, product)) {
            return;
        }
        let mut source = Element::new("source");
        for (k, v) in [("vendor", vendor), ("product", product)] {
            let mut el = Element::new(k);
            el.attributes.insert("id".into(), format!("0x{v:04x}"));
            source.children.push(XMLNode::Element(el));
        }
        let mut hostdev = Element::new("hostdev");
        for (k, v) in [("mode", "subsystem"), ("type", "usb"), ("managed", "yes")] {
            hostdev.attributes.insert(k.into(), v.into());
        }
        hostdev.children.push(XMLNode::Element(source));
        insert_device(&mut self.root, "hostdev", hostdev);
    }

    /// Stops passing USB device `vendor:product` through.
    pub fn remove_usb_hostdev(&mut self, vendor: u16, product: u16) {
        let Some(devices) = self.root.get_mut_child("devices") else {
            return;
        };
        devices.children.retain(|n| {
            !n.as_element().is_some_and(|e| {
                e.name == "hostdev"
                    && attr(e, "type") == Some("usb")
                    && usb_ids(e) == Some((vendor, product))
            })
        });
    }

    /// Removes every element 3D acceleration adds, leaving the rest.
    fn clear_3d(&mut self) {
        let uses_virtiofs = self.root.get_child("devices").is_some_and(|d| {
            children(d, "filesystem")
                .filter_map(|f| f.get_child("driver"))
                .any(|dr| attr(dr, "type") == Some("virtiofs"))
        });
        if let Some(devices) = self.root.get_mut_child("devices") {
            devices.children.retain(|n| {
                n.as_element().is_none_or(|e| {
                    !(e.name == "graphics" && attr(e, "type") == Some("egl-headless"))
                })
            });
            for e in devices
                .children
                .iter_mut()
                .filter_map(XMLNode::as_mut_element)
            {
                match e.name.as_str() {
                    "video" => {
                        if let Some(m) = e.get_mut_child("model") {
                            // The virtio device libvirt recorded (12.6+) went
                            // with the 3D setting: a '-gl' one needs 3D, and a
                            // 2D one picked for 3D (the host's QEMU had no GL
                            // display then) refuses Venus. Let it pick again.
                            let had_3d = m.get_child("acceleration").is_some()
                                || attr(m, "device").is_some_and(|d| d.ends_with("-gl"));
                            if had_3d {
                                m.attributes.shift_remove("device");
                            }
                            remove_children(m, "acceleration");
                            m.attributes.shift_remove("blob");
                        }
                        let ours = e
                            .get_child("alias")
                            .is_some_and(|a| attr(a, "name") == Some(VIDEO_ALIAS));
                        if ours {
                            remove_children(e, "alias");
                        }
                    }
                    "graphics" => {
                        let spice_gl = attr(e, "type") == Some("spice")
                            && e.get_child("gl")
                                .is_some_and(|gl| attr(gl, "enable") == Some("yes"));
                        remove_children(e, "gl");
                        if spice_gl {
                            // SPICE OpenGL's local-only socket goes back to
                            // a port, which remote consoles tunnel to.
                            for k in ["port", "tlsPort", "autoport", "listen"] {
                                e.attributes.shift_remove(k);
                            }
                            e.attributes.insert("port".into(), "-1".into());
                            e.attributes.insert("autoport".into(), "yes".into());
                            remove_children(e, "listen");
                            let mut listen = Element::new("listen");
                            listen.attributes.insert("type".into(), "address".into());
                            listen
                                .attributes
                                .insert("address".into(), "127.0.0.1".into());
                            e.children.insert(0, XMLNode::Element(listen));
                        }
                    }
                    _ => {}
                }
            }
        }
        if !uses_virtiofs {
            self.drop_our_shared_memory();
        }
        self.remove_venus_override();
        self.remove_venus_sandbox();
    }

    /// The `venus` property in our `qemu:override`, if present.
    fn venus_property(&self) -> Option<&Element> {
        qemu_children(&self.root, "override")
            .flat_map(|o| qemu_children(o, "device"))
            .filter(|d| attr(d, "alias") == Some(VIDEO_ALIAS))
            .flat_map(|d| qemu_children(d, "frontend"))
            .flat_map(|f| qemu_children(f, "property"))
            .find(|p| attr(p, "name") == Some("venus") && attr(p, "value") == Some("true"))
    }

    /// A new element in the qemu namespace, declaring it on the domain.
    fn qemu_element(&mut self, name: &str) -> Element {
        let ns = self
            .root
            .namespaces
            .get_or_insert_with(xmltree::Namespace::empty);
        if !ns.0.values().any(|u| u == QEMU_NS) {
            ns.put("qemu", QEMU_NS);
        }
        let prefix =
            ns.0.iter()
                .find(|(_, u)| *u == QEMU_NS)
                .map(|(p, _)| p.clone())
                .expect("just ensured");
        let mut e = Element::new(name);
        e.prefix = Some(prefix);
        e.namespace = Some(QEMU_NS.to_owned());
        e.namespaces = Some(ns.clone());
        e
    }

    /// The domain's `<qemu:NAME>`, made if it has none.
    fn qemu_section(&mut self, name: &str) -> &mut Element {
        let at = self.root.children.iter().position(|n| {
            n.as_element()
                .is_some_and(|e| e.name == name && e.namespace.as_deref() == Some(QEMU_NS))
        });
        let at = match at {
            Some(i) => i,
            None => {
                let e = self.qemu_element(name);
                self.root.children.push(XMLNode::Element(e));
                self.root.children.len() - 1
            }
        };
        self.root.children[at].as_mut_element().expect("an element")
    }

    /// Venus's sandbox on its own (Venus sets it): QEMU run through
    /// virt-oxide's wrapper, told to let this VM's QEMU spawn, or not.
    pub fn set_venus_sandbox(&mut self, on: bool) {
        self.remove_venus_sandbox();
        if on {
            self.add_venus_sandbox();
        }
    }

    /// `<devices><emulator>`, if the XML names one (libvirt's always does).
    fn emulator_mut(&mut self) -> Option<&mut Element> {
        self.root
            .get_mut_child("devices")?
            .get_mut_child("emulator")
    }

    /// Venus's render server is a process QEMU starts, which libvirt's
    /// sandbox forbids (`spawn=deny`). The VM runs QEMU through the
    /// wrapper, and the flag in its environment has the wrapper allow it.
    fn add_venus_sandbox(&mut self) {
        if let Some(e) = self.emulator_mut() {
            let path = e
                .get_text()
                .map(|t| t.trim().to_owned())
                .unwrap_or_default();
            if path.starts_with('/') && !path.starts_with(QEMU_WRAPPER_DIR) {
                e.children = vec![XMLNode::Text(format!("{QEMU_WRAPPER_DIR}{path}"))];
            }
        }
        let mut env = self.qemu_element("env");
        env.attributes
            .insert("name".into(), SANDBOX_SPAWN_ENV.into());
        env.attributes.insert("value".into(), "allow".into());
        self.qemu_section("commandline")
            .children
            .push(XMLNode::Element(env));
    }

    /// Takes the wrapper and its flag away, and what the build before the
    /// wrapper put in their place (`qemu:del seccomp-sandbox` and a
    /// `-sandbox` of its own). What anybody else wrote stays.
    fn remove_venus_sandbox(&mut self) {
        if let Some(e) = self.emulator_mut() {
            let path = e
                .get_text()
                .map(|t| t.trim().to_owned())
                .unwrap_or_default();
            if let Some(real) = path.strip_prefix(QEMU_WRAPPER_DIR)
                && real.starts_with('/')
            {
                e.children = vec![XMLNode::Text(real.to_owned())];
            }
        }
        let in_qemu =
            |e: &Element, name: &str| e.name == name && e.namespace.as_deref() == Some(QEMU_NS);
        for e in self
            .root
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
        {
            if in_qemu(e, "capabilities") {
                e.children.retain(|n| {
                    n.as_element().is_none_or(|d| {
                        !(d.name == "del" && attr(d, "capability") == Some("seccomp-sandbox"))
                    })
                });
            } else if in_qemu(e, "commandline") {
                let value = |n: &XMLNode| {
                    n.as_element()
                        .and_then(|a| attr(a, "value"))
                        .map(str::to_owned)
                };
                let mut kept: Vec<XMLNode> = Vec::new();
                // Whitespace between the arguments would part the pair.
                let mut it = std::mem::take(&mut e.children)
                    .into_iter()
                    .filter(|n| !matches!(n, XMLNode::Text(t) if t.trim().is_empty()))
                    .peekable();
                while let Some(n) = it.next() {
                    if n.as_element().is_some_and(|e| {
                        e.name == "env" && attr(e, "name") == Some(SANDBOX_SPAWN_ENV)
                    }) {
                        continue;
                    }
                    if value(&n).as_deref() == Some("-sandbox")
                        && it.peek().and_then(value).as_deref() == Some(OLD_VENUS_SANDBOX)
                    {
                        it.next();
                        continue;
                    }
                    kept.push(n);
                }
                e.children = kept;
            }
        }
        self.root.children.retain(|n| {
            n.as_element().is_none_or(|e| {
                !(in_qemu(e, "capabilities") || in_qemu(e, "commandline"))
                    || e.children.iter().any(|c| c.as_element().is_some())
            })
        });
    }

    fn add_venus_override(&mut self) {
        let q = |this: &mut Self, name: &str| this.qemu_element(name);
        let mut frontend = q(self, "frontend");
        for (name, ty, value) in [
            ("venus", "bool", "true"),
            ("hostmem", "unsigned", VENUS_HOSTMEM),
        ] {
            let mut p = q(self, "property");
            p.attributes.insert("name".into(), name.into());
            p.attributes.insert("type".into(), ty.into());
            p.attributes.insert("value".into(), value.into());
            frontend.children.push(XMLNode::Element(p));
        }
        let mut device = q(self, "device");
        device.attributes.insert("alias".into(), VIDEO_ALIAS.into());
        device.children.push(XMLNode::Element(frontend));

        self.qemu_section("override")
            .children
            .push(XMLNode::Element(device));
    }

    fn remove_venus_override(&mut self) {
        let is_override =
            |e: &Element| e.name == "override" && e.namespace.as_deref() == Some(QEMU_NS);
        for o in self
            .root
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .filter(|e| is_override(e))
        {
            o.children.retain(|n| {
                n.as_element()
                    .is_none_or(|d| !(d.name == "device" && attr(d, "alias") == Some(VIDEO_ALIAS)))
            });
        }
        self.root.children.retain(|n| {
            n.as_element().is_none_or(|e| {
                !is_override(e) || e.children.iter().any(|c| c.as_element().is_some())
            })
        });
    }
}

/// Devices that make a guest pleasant to use, as virt-manager adds them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Extra {
    /// An absolute pointer, so the mouse lands where it's pointed.
    Tablet,
    /// The QEMU guest agent's channel (clean shutdown, IP addresses).
    GuestAgent,
    /// The SPICE agent's channel (clipboard, resizing, pointer).
    SpiceAgent,
    /// Host entropy for the guest's random numbers.
    Rng,
    /// An Intel HDA sound card.
    Sound,
}

impl Extra {
    pub const ALL: [Extra; 5] = [
        Extra::Tablet,
        Extra::GuestAgent,
        Extra::SpiceAgent,
        Extra::Rng,
        Extra::Sound,
    ];

    fn xml(self) -> &'static str {
        match self {
            Self::Tablet => "<input type='tablet' bus='usb'/>",
            Self::GuestAgent => {
                "<channel type='unix'><target type='virtio' name='org.qemu.guest_agent.0'/></channel>"
            }
            Self::SpiceAgent => {
                "<channel type='spicevmc'><target type='virtio' name='com.redhat.spice.0'/></channel>"
            }
            Self::Rng => "<rng model='virtio'><backend model='random'>/dev/urandom</backend></rng>",
            Self::Sound => "<sound model='ich9'/>",
        }
    }

    fn matches(self, el: &Element) -> bool {
        let channel = |name: &str| {
            el.name == "channel"
                && el
                    .get_child("target")
                    .is_some_and(|t| attr(t, "name") == Some(name))
        };
        match self {
            Self::Tablet => el.name == "input" && attr(el, "type") == Some("tablet"),
            Self::GuestAgent => channel("org.qemu.guest_agent.0"),
            Self::SpiceAgent => channel("com.redhat.spice.0"),
            Self::Rng => el.name == "rng",
            Self::Sound => el.name == "sound",
        }
    }
}

/// A host folder shared with the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedFolder {
    pub source: String,
    /// What the guest mounts it by.
    pub tag: String,
    pub driver: FolderDriver,
}

/// How a shared folder reaches the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FolderDriver {
    /// virtiofs: fast, with the host's virtiofsd and shared guest memory.
    /// QEMU only.
    Virtiofs,
    /// virtio-9p: slower, served by QEMU or bhyve itself, so it needs
    /// nothing else on the host and works on bhyve, FreeBSD and old guests.
    NineP,
}

impl FolderDriver {
    pub const ALL: [Self; 2] = [Self::Virtiofs, Self::NineP];

    /// How a Linux guest mounts the folder tagged `tag` at `/mnt/<tag>`.
    pub fn mount_command(self, tag: &str) -> String {
        match self {
            Self::Virtiofs => format!("mount -t virtiofs {tag} /mnt/{tag}"),
            Self::NineP => {
                format!("mount -t 9p -o trans=virtio,version=9p2000.L {tag} /mnt/{tag}")
            }
        }
    }
}

impl std::fmt::Display for FolderDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Virtiofs => "virtiofs",
            Self::NineP => "9p",
        })
    }
}

/// How `<filesystem>` `e` reaches the guest, if it's a host folder
/// (`type='mount'`, libvirt's default) and not RAM, a block device or an
/// image. 9p is the one without a driver, or with QEMU's `path`/`handle`.
fn folder_driver(e: &Element) -> Option<FolderDriver> {
    if attr(e, "type").is_some_and(|t| t != "mount") {
        return None;
    }
    match e.get_child("driver").and_then(|d| attr(d, "type")) {
        Some("virtiofs") => Some(FolderDriver::Virtiofs),
        None | Some("path") | Some("handle") => Some(FolderDriver::NineP),
        Some(_) => None,
    }
}

/// The longest mount tag QEMU's vhost-user-fs (virtiofs) takes, in bytes.
pub const MAX_VIRTIOFS_TAG: usize = 36;

/// A mount tag for host folder `path`: its name, spaces made underscores,
/// cut short enough for virtiofs.
pub fn folder_tag(path: &str) -> String {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let mut tag = String::new();
    for c in name.chars().map(|c| {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            c
        } else {
            '_'
        }
    }) {
        if tag.len() + c.len_utf8() > MAX_VIRTIOFS_TAG {
            break;
        }
        tag.push(c);
    }
    if tag.is_empty() { "share".into() } else { tag }
}

/// A USB hostdev's (vendor, product) ids.
fn usb_ids(e: &Element) -> Option<(u16, u16)> {
    let src = e.get_child("source")?;
    let id = |k: &str| {
        let v = attr(src.get_child(k)?, "id")?;
        u16::from_str_radix(v.trim_start_matches("0x"), 16).ok()
    };
    Some((id("vendor")?, id("product")?))
}

fn attr<'a>(e: &'a Element, k: &str) -> Option<&'a str> {
    e.attributes.get(k).map(String::as_str)
}

fn children<'a>(e: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
    e.children
        .iter()
        .filter_map(XMLNode::as_element)
        .filter(move |c| c.name == name)
}

fn qemu_children<'a>(e: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
    children(e, name).filter(|c| c.namespace.as_deref() == Some(QEMU_NS))
}

/// `dddd:bb:ss.f` (or `bb:ss.f`) to its four numbers.
fn parse_pci(addr: &str) -> Option<[u32; 4]> {
    let (rest, function) = addr.rsplit_once('.')?;
    let mut parts: Vec<&str> = rest.split(':').collect();
    if parts.len() == 2 {
        parts.insert(0, "0000");
    }
    let [domain, bus, slot] = parts[..] else {
        return None;
    };
    let hex = |s: &str| u32::from_str_radix(s, 16).ok();
    let out = [hex(domain)?, hex(bus)?, hex(slot)?, hex(function)?];
    (out[1] <= 0xff && out[2] <= 0x1f && out[3] <= 7).then_some(out)
}

/// Like `child_or_insert`, but a new child goes before `before`, as libvirt
/// orders `<memoryBacking>` ahead of `<devices>`.
fn child_or_insert_before<'a>(
    parent: &'a mut Element,
    name: &str,
    before: &str,
) -> &'a mut Element {
    if parent.get_child(name).is_none() {
        let at = parent
            .children
            .iter()
            .position(|n| n.as_element().is_some_and(|e| e.name == before))
            .unwrap_or(parent.children.len());
        parent
            .children
            .insert(at, XMLNode::Element(Element::new(name)));
    }
    parent.get_mut_child(name).expect("just inserted")
}

impl Domain {
    /// The VM's displays (`<graphics>` types: `vnc`, `spice`, …), in
    /// order. libvirt's `openGraphicsFD` takes an index into this list.
    pub fn displays(&self) -> Vec<String> {
        self.root
            .get_child("devices")
            .map(|d| {
                children(d, "graphics")
                    .map(|g| attr(g, "type").unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether the VM has a video adapter (a screen QEMU can grab).
    pub fn has_video(&self) -> bool {
        self.root.get_child("devices").is_some_and(|d| {
            children(d, "video")
                .any(|v| v.get_child("model").and_then(|m| attr(m, "type")) != Some("none"))
        })
    }

    /// The protocol of the display the console uses: the first VNC or
    /// SPICE display (`vnc` or `spice`), or `None` without one.
    pub fn display_protocol(&self) -> Option<String> {
        self.displays()
            .into_iter()
            .find(|k| k == "vnc" || k == "spice")
    }

    /// Makes the console's display `kind` (`vnc` or `spice`), keeping
    /// where it listens. Other VNC and SPICE displays go, so the console
    /// uses this one. Going to VNC drops what only SPICE can carry (its
    /// agent channel, USB redirection, SPICE audio, SPICE OpenGL), since
    /// QEMU won't start with those and no SPICE display. A VM with no
    /// display gets one on 127.0.0.1. Takes effect at the next power on.
    pub fn set_display_protocol(&mut self, kind: &str) {
        if !matches!(kind, "vnc" | "spice") || self.display_protocol().as_deref() == Some(kind) {
            return;
        }
        if kind == "vnc" && self.spice_gl() {
            self.render_gl_off_screen();
        }
        let is_console =
            |e: &Element| e.name == "graphics" && matches!(attr(e, "type"), Some("vnc" | "spice"));
        let devices = child_or_insert(&mut self.root, "devices");
        let mut seen = false;
        devices.children.retain(|n| match n.as_element() {
            Some(e) if is_console(e) => !std::mem::replace(&mut seen, true),
            _ => true,
        });
        let existing = devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .find(|e| is_console(e));
        match existing {
            Some(g) => {
                g.attributes.insert("type".into(), kind.into());
                // Settings of the other protocol mean nothing to this one.
                for k in [
                    "tlsPort",
                    "defaultMode",
                    "sharePolicy",
                    "keymap",
                    "websocket",
                ] {
                    g.attributes.shift_remove(k);
                }
                g.children.retain(|n| {
                    n.as_element()
                        .is_none_or(|c| matches!(c.name.as_str(), "listen" | "gl"))
                });
                if kind == "vnc" {
                    remove_children(g, "gl");
                }
            }
            None => {
                let mut g = Element::new("graphics");
                g.attributes.insert("type".into(), kind.into());
                g.attributes.insert("port".into(), "-1".into());
                g.attributes.insert("autoport".into(), "yes".into());
                let mut listen = Element::new("listen");
                listen.attributes.insert("type".into(), "address".into());
                listen
                    .attributes
                    .insert("address".into(), "127.0.0.1".into());
                g.children.push(XMLNode::Element(listen));
                insert_device(&mut self.root, "graphics", g);
            }
        }
        if kind == "vnc" {
            let devices = child_or_insert(&mut self.root, "devices");
            devices.children.retain(|n| {
                n.as_element().is_none_or(|e| {
                    !(matches!(e.name.as_str(), "channel" | "redirdev")
                        && attr(e, "type") == Some("spicevmc"))
                })
            });
            for a in devices
                .children
                .iter_mut()
                .filter_map(XMLNode::as_mut_element)
                .filter(|e| e.name == "audio" && attr(e, "type") == Some("spice"))
            {
                a.attributes.insert("type".into(), "none".into());
                a.children.clear();
            }
        }
    }

    /// The model of the VM's first video card (`virtio`, `qxl`, `vga`,
    /// `none`, …), or `None` when it has no `<video>` element.
    pub fn video_model(&self) -> Option<String> {
        let devices = self.root.get_child("devices")?;
        let v = children(devices, "video").next()?;
        Some(
            v.get_child("model")
                .and_then(|m| attr(m, "type"))
                .unwrap_or_default()
                .to_owned(),
        )
    }

    /// Sets the first video card's model; `none` leaves the VM with no
    /// screen. Sizes and 3D that belong to the old model go.
    pub fn set_video_model(&mut self, model: &str) {
        if self.video_model().as_deref() == Some(model) {
            return;
        }
        let devices = child_or_insert(&mut self.root, "devices");
        if !devices
            .children
            .iter()
            .any(|n| n.as_element().is_some_and(|e| e.name == "video"))
        {
            insert_device(&mut self.root, "video", Element::new("video"));
        }
        let devices = child_or_insert(&mut self.root, "devices");
        if model == "none" {
            // libvirt allows no other card next to none.
            let mut seen = false;
            devices.children.retain(|n| match n.as_element() {
                Some(e) if e.name == "video" => !std::mem::replace(&mut seen, true),
                _ => true,
            });
        }
        let video = devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .find(|e| e.name == "video")
            .expect("ensured above");
        // The PCI slot libvirt gave the old card may not suit the new one
        // (none has no slot at all, bochs and qxl sit differently).
        remove_children(video, "address");
        remove_children(video, "alias");
        let mut m = Element::new("model");
        m.attributes.insert("type".into(), model.into());
        if model != "none"
            && let Some(heads) = video.get_child("model").and_then(|old| attr(old, "heads"))
        {
            m.attributes.insert("heads".into(), heads.into());
        }
        remove_children(video, "model");
        video.children.insert(0, XMLNode::Element(m));
        if model != "virtio" {
            // 3D is virtio's alone.
            self.clear_3d();
        }
    }

    /// Where the first VNC display sits in [`Domain::displays`].
    pub fn vnc_display_index(&self) -> Option<usize> {
        self.displays().iter().position(|k| k == "vnc")
    }

    /// Adds a local VNC display next to whatever the VM has (SPICE stays
    /// for other viewers). QEMU picks the port. Takes effect at the next
    /// power on. Does nothing if there is one already.
    pub fn add_vnc_display(&mut self) {
        if self.vnc_display_index().is_some() {
            return;
        }
        let mut g = Element::new("graphics");
        g.attributes.insert("type".into(), "vnc".into());
        g.attributes.insert("port".into(), "-1".into());
        g.attributes.insert("autoport".into(), "yes".into());
        let mut listen = Element::new("listen");
        listen.attributes.insert("type".into(), "address".into());
        g.children.push(XMLNode::Element(listen));
        insert_device(&mut self.root, "graphics", g);
        // A display needs a video adapter to show anything.
        if !self.has_video() {
            if let Some(devices) = self.root.get_mut_child("devices") {
                devices
                    .children
                    .retain(|n| n.as_element().is_none_or(|e| e.name != "video"));
            }
            let mut model = Element::new("model");
            model.attributes.insert("type".into(), "virtio".into());
            let mut video = Element::new("video");
            video.children.push(XMLNode::Element(model));
            insert_device(&mut self.root, "video", video);
        }
    }
}
