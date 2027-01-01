//! VM Settings dialog, laid out like VMware's: the hardware list on the left,
//! one page per item on the right, OK and Cancel at the bottom. Nothing
//! reaches the host until OK; the dialog then emits the new definition.

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, Context, Entity, EventEmitter, FontWeight, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use gpui_component::input::{Editor, EditorState, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::connection::Driver;
use vo_core::firmware::{FirmwareCaps, FirmwarePlan, PlanError, plan_firmware_switch};
use vo_core::gpu::{
    Check, HostGpu, Level, gpu_name, gpus, passthrough_addresses, passthrough_checks,
    pick_render_node, render_checks,
};
use vo_core::host::{HostResources, NewVolume, StorageView};
use vo_core::memory::{
    MAX_MEMORY_KIB, MIN_MEMORY_KIB, MemoryError, memory_text, memory_warning, parse_memory,
};
use vo_core::summary::{device_rows, format_kib};
use vo_core::vm_ops::rename_problem;
use vo_model::{
    Accel, DiskBus, DiskDevice, DiskKind, Domain, Firmware, Interface, NetSource, NewDisk, Topology,
};

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, checkbox, input_box, mono, primary_button, radio};

const MIB: u64 = 1024;
const GIB: u64 = 1024 * 1024;
const MEMORY_STEP_KIB: u64 = 512 * MIB;
const MAX_VCPUS: u32 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    /// The VM's name.
    Name,
    Memory,
    Processors,
    /// A hard disk or CD/DVD drive, by position among the VM's disks.
    Disk(usize),
    /// A network adapter, by position.
    Network(usize),
    /// Display and GPU: 3D acceleration and PCI passthrough.
    Display,
    /// Host USB devices passed through.
    Usb,
    /// The serial console.
    Serial,
    /// Host folders shared over virtiofs or 9p.
    Folders,
    /// Tablet, agents, entropy and sound.
    Integration,
    /// Boot order and the boot menu.
    Boot,
    Firmware,
}

/// The one text field a page may show (ISO path, bridge name…), made when
/// the page is first drawn and remade when what it edits changes.
struct TextField {
    key: String,
    input: Entity<InputState>,
    _sub: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsEvent {
    /// OK with changes: the full new domain XML to define, and the snapshot
    /// to take first when the change is hard to undo.
    Save {
        xml: String,
        snapshot_first: Option<String>,
        /// Disk images to create before saving.
        volumes: Vec<NewVolume>,
        /// The new name, to rename the VM to once it is saved.
        rename: Option<String>,
    },
    /// OK with only the name changed: rename the VM to this.
    Rename(String),
    /// Browse… for an ISO for the CD/DVD drive shown.
    BrowseIso,
    /// Browse… for an image for the hard disk shown.
    BrowseDisk,
    /// A Hard disk page is showing: list the host's storage (see
    /// [`SettingsDialog::set_storage`]) so its format can be checked.
    FetchStorage,
    /// Set Up 3D… on the Display page: check and fix the host for 3D.
    Setup3d,
    /// Cancel, or OK with nothing changed.
    Close,
}

/// What the XML editor holds: the whole VM, or one device by kind
/// (`disk`, `interface`) and position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XmlScope {
    Vm,
    Device(&'static str, usize),
}

struct XmlEditor {
    scope: XmlScope,
    state: Entity<EditorState>,
    /// Why the text can't be used, if it can't.
    error: Option<String>,
    _sub: Subscription,
}

pub struct SettingsDialog {
    theme: Theme,
    domain: Domain,
    /// The name as typed on the Name page.
    name: String,
    /// The host's VM names, which a new name can't take.
    taken: Vec<String>,
    /// The VM is powered off, so libvirt can rename it.
    can_rename: bool,
    /// `domain` with the disk and network edits made so far.
    edited: Domain,
    /// The VM is running (or paused), so network adapter changes go to it
    /// as well as to its definition.
    running: bool,
    /// Settings are tinted by when a running VM takes them (Preferences).
    tints: bool,
    /// The page's text fields, newest last.
    text: Vec<TextField>,
    /// The adapter model list is open.
    nic_menu: bool,
    /// The host folder typed on the Shared folders page.
    new_folder: String,
    /// How the next folder added there is shared.
    new_folder_driver: vo_model::FolderDriver,
    /// The name typed for it there; blank names it after the folder.
    new_folder_name: String,
    /// The VM came with a virtiofs folder but not the shared memory it
    /// needs, which was switched on when the dialog opened.
    shared_memory_fixed: bool,
    /// The folder being renamed there (its tag) and the name typed so far.
    renaming_folder: Option<(String, String)>,
    /// Why the name typed there can't be used.
    folder_problem: Option<String>,
    /// OK was pressed with a folder typed there but not added.
    folder_not_added: bool,
    /// An ISO picked with Browse…, put in the field at the next draw.
    chosen_media: Option<String>,
    resources: HostResources,
    /// What new VMs on the host join, when it has a default network set.
    default_network: Option<Option<NetSource>>,
    /// The host's pools and volumes, once it has listed them: libvirt's
    /// reading of each image's format.
    storage: Option<StorageView>,
    /// [`SettingsEvent::FetchStorage`] was sent.
    storage_asked: bool,
    /// Disks added here whose images don't exist yet, by image path.
    new_volumes: Vec<(String, NewVolume)>,
    caps: FirmwareCaps,
    page: SettingsPage,
    memory_kib: u64,
    /// The memory field, made when the Memory page is first drawn.
    memory_input: Option<(Entity<InputState>, Subscription)>,
    /// Text to put in the memory field at the next draw (after a button,
    /// a quick pick, or tidying what was typed).
    memory_push: Option<String>,
    /// Why what's typed in the memory field can't be used.
    memory_error: Option<MemoryError>,
    vcpus: u32,
    /// `<cpu><topology>` as edited; always totals `vcpus` when set.
    topology: Option<Topology>,
    /// The topology last chosen (the VM's own, or one set under Advanced):
    /// a new count is fitted from it, so going 8 → 9 → 8 comes back to it.
    topology_base: Option<Topology>,
    /// The Processors page's Advanced section is open.
    cpu_advanced: bool,
    /// Said when a new processor count changed the topology to fit it.
    topology_note: Option<String>,
    selected: Firmware,
    /// 3D acceleration as edited; written into the definition at OK only
    /// if it changed, so an untouched VM keeps its XML as it is.
    d3: vo_model::Display3d,
    /// SPICE OpenGL as edited (only with 3D, a SPICE display and a host
    /// on this computer).
    spice_gl: bool,
    plan: Result<FirmwarePlan, PlanError>,
    /// Drawn over the main window: no backdrop of its own.
    modal: bool,
    /// Help for the current page is showing.
    help: bool,
    /// The XML editor is showing in place of the page.
    xml_mode: bool,
    xml: Option<XmlEditor>,
}

/// Whether QEMU can move a running adapter from `was` to `to`: between
/// virtual networks and bridges (or nowhere), never to or from user mode
/// or macvtap.
fn live_source(was: &NetSource, to: &NetSource) -> bool {
    let bridged = |s: &NetSource| matches!(s, NetSource::Network(_) | NetSource::Bridge(_));
    was == to || (bridged(was) && bridged(to))
}

impl EventEmitter<SettingsEvent> for SettingsDialog {}

impl SettingsDialog {
    pub fn new(domain: Domain, caps: FirmwareCaps, _cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            theme: Theme::dark(),
            plan: Ok(FirmwarePlan::default()),
            page: SettingsPage::Memory,
            modal: false,
            help: false,
            xml_mode: false,
            xml: None,
            memory_kib: domain.memory_kib(),
            memory_input: None,
            memory_push: None,
            memory_error: None,
            vcpus: domain.vcpus(),
            topology: domain.topology(),
            topology_base: domain.topology(),
            cpu_advanced: false,
            topology_note: None,
            selected: domain.firmware(),
            d3: domain.display3d(),
            spice_gl: domain.spice_gl(),
            name: domain.name().to_owned(),
            taken: Vec::new(),
            can_rename: false,
            edited: domain.clone(),
            running: false,
            tints: false,
            text: Vec::new(),
            nic_menu: false,
            chosen_media: None,
            new_folder: String::new(),
            new_folder_driver: folder_drivers(&caps)[0],
            new_folder_name: String::new(),
            shared_memory_fixed: false,
            folder_not_added: false,
            renaming_folder: None,
            folder_problem: None,
            resources: HostResources::default(),
            default_network: None,
            storage: None,
            storage_asked: false,
            new_volumes: Vec::new(),
            domain,
            caps,
        };
        // A virtiofs folder (or Venus) can't start without shared memory:
        // a VM made elsewhere without it is put right here, and told so.
        if this.edited.needs_shared_memory() && !this.edited.shared_memory() {
            this.edited.set_shared_memory(true);
            this.shared_memory_fixed = true;
        }
        this
    }

    /// Lets the Name page rename the VM, which libvirt does only while it
    /// is powered off (`off`); `taken` are the host's VM names.
    pub fn with_rename(mut self, off: bool, taken: Vec<String>) -> Self {
        self.can_rename = off;
        self.taken = taken;
        self
    }

    /// The name typed on the Name page, when it differs from the VM's.
    pub fn new_name(&self) -> Option<String> {
        let typed = self.name.trim();
        (self.can_rename && typed != self.domain.name()).then(|| typed.to_owned())
    }

    /// Why the name typed on the Name page can't be used, if it can't.
    pub fn name_problem(&self) -> Option<String> {
        self.new_name()?;
        let taken: Vec<&str> = self.taken.iter().map(String::as_str).collect();
        rename_problem(self.domain.name(), &self.name, &taken)
    }

    /// Tints settings by when a running VM takes them.
    pub fn tints(mut self, on: bool) -> Self {
        self.tints = on;
        self
    }

    /// The VM is running or paused.
    pub fn running(mut self, running: bool) -> Self {
        self.running = running;
        self
    }

    /// The VM started or stopped while its settings are open: the tints
    /// come and go with it.
    pub fn set_running(&mut self, running: bool, cx: &mut Context<Self>) {
        if self.running != running {
            self.running = running;
            cx.notify();
        }
    }

    /// What new VMs on the host join, when it has a default network set.
    pub fn with_default_network(mut self, network: Option<Option<NetSource>>) -> Self {
        self.default_network = network;
        self
    }

    /// The host's networks and storage pools, for the pickers.
    pub fn with_resources(mut self, resources: HostResources) -> Self {
        self.resources = resources;
        self
    }

    /// The host's USB devices, when one is plugged in or removed while
    /// the dialog is open.
    pub fn set_usb_devices(&mut self, usb: Vec<vo_libvirt::UsbDevice>, cx: &mut Context<Self>) {
        self.resources.usb = usb;
        cx.notify();
    }

    /// The host's pools and their volumes, for the format libvirt reads
    /// in each image.
    pub fn with_storage(mut self, storage: StorageView) -> Self {
        self.storage = Some(storage);
        self
    }

    pub fn set_storage(&mut self, storage: StorageView, cx: &mut Context<Self>) {
        self.storage = Some(storage);
        cx.notify();
    }

    /// The format libvirt reads in the image at `path` (a disk ISO reads as
    /// raw), if it is in one of the host's pools and libvirt says.
    pub fn format_on_host(&self, path: &str) -> Option<String> {
        let v = self
            .storage
            .as_ref()?
            .volumes
            .values()
            .flatten()
            .find(|v| v.path == path)?;
        match v.format.as_str() {
            "" => None,
            "iso" => Some("raw".into()),
            f => Some(f.to_owned()),
        }
    }

    /// Pools a new disk can go in: active, with a directory.
    fn disk_pools(&self) -> Vec<(String, String)> {
        let mut pools: Vec<(String, String)> = self
            .resources
            .pools
            .iter()
            .filter(|p| p.active && p.makes_disks())
            .filter_map(|p| Some((p.name.clone(), p.path.clone()?)))
            .collect();
        // libvirt's usual pool first.
        pools.sort_by_key(|(n, _)| n != "default");
        pools
    }

    /// Disk images that OK will create.
    pub fn new_volumes(&self) -> Vec<NewVolume> {
        self.new_volumes.iter().map(|(_, v)| v.clone()).collect()
    }

    /// Adds a new 40 GiB hard disk (qcow2, or raw on ZFS and LVM) in the host's first pool and
    /// shows it. Does nothing if the host has no pool to put it in.
    pub fn add_hard_disk(&mut self, cx: &mut Context<Self>) {
        let Some((pool, dir)) = self.disk_pools().into_iter().next() else {
            return;
        };
        let taken: Vec<String> = self
            .disks()
            .into_iter()
            .filter_map(|d| d.source)
            .chain(self.new_volumes.iter().map(|(p, _)| p.clone()))
            .collect();
        let vm = self.domain.name().to_owned();
        let (ext, format) = new_disk_kind(&dir);
        let name = (1..)
            .map(|i| format!("{vm}-{i}{ext}"))
            .find(|n| !taken.iter().any(|t| t.ends_with(&format!("/{n}"))))
            .expect("a free name exists");
        let path = format!("{}/{name}", dir.trim_end_matches('/'));
        let target = self.edited.add_disk(&NewDisk::file(&path, DiskBus::Virtio));
        self.new_volumes.push((
            path,
            NewVolume {
                pool,
                name,
                capacity: 40 * GIB * 1024,
                format: format.into(),
                source: None,
                pool_dir: None,
            },
        ));
        let i = self.disks().iter().position(|d| d.target == target);
        self.show(SettingsPage::Disk(i.unwrap_or(0)), cx);
    }

    /// The not-yet-created image behind the current page's disk.
    fn current_new_volume(&mut self) -> Option<&mut (String, NewVolume)> {
        let SettingsPage::Disk(i) = self.page else {
            return None;
        };
        let source = self.disks().get(i)?.source.clone()?;
        self.new_volumes.iter_mut().find(|(p, _)| *p == source)
    }

    /// Sets the size of the current page's new disk, in bytes (1 GiB to
    /// 64 TiB).
    pub fn set_new_disk_size(&mut self, bytes: u64, cx: &mut Context<Self>) {
        if let Some((_, v)) = self.current_new_volume() {
            v.capacity = bytes.clamp(GIB * 1024, 64 * 1024 * GIB * 1024);
            cx.notify();
        }
    }

    /// Moves the current page's new disk to another pool.
    pub fn set_new_disk_pool(&mut self, pool: String, cx: &mut Context<Self>) {
        let Some((_, dir)) = self.disk_pools().into_iter().find(|(n, _)| *n == pool) else {
            return;
        };
        let SettingsPage::Disk(i) = self.page else {
            return;
        };
        let Some(target) = self.disks().get(i).map(|d| d.target.clone()) else {
            return;
        };
        if let Some((path, v)) = self.current_new_volume() {
            v.pool = pool;
            // The kind of image goes with the pool.
            let (ext, format) = new_disk_kind(&dir);
            let stem = v.name.strip_suffix(".qcow2").unwrap_or(&v.name);
            v.name = format!("{stem}{ext}");
            v.format = format.into();
            *path = format!("{}/{}", dir.trim_end_matches('/'), v.name);
            let path = path.clone();
            let _ = self.edited.set_media(&target, Some(&path));
            cx.notify();
        }
    }

    /// For use as a layer over the main window, which provides the backdrop.
    pub fn modal(mut self) -> Self {
        self.modal = true;
        self
    }

    pub fn domain_name(&self) -> &str {
        self.domain.name()
    }

    pub fn show(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        if self.page != page {
            // Fields are made afresh, from what they edit, on each page.
            self.text.clear();
            self.renaming_folder = None;
            self.folder_problem = None;
            self.folder_not_added = false;
        }
        self.page = page;
        // Only an existing hard disk has an image whose format to check.
        let existing_disk = match page {
            SettingsPage::Disk(i) => self.disks().get(i).is_some_and(|d| {
                d.device == DiskDevice::Disk
                    && !self
                        .new_volumes
                        .iter()
                        .any(|(p, _)| Some(p) == d.source.as_ref())
            }),
            _ => false,
        };
        if existing_disk && self.storage.is_none() && !self.storage_asked {
            self.storage_asked = true;
            cx.emit(SettingsEvent::FetchStorage);
        }
        cx.notify();
    }

    pub fn page(&self) -> SettingsPage {
        self.page
    }

    pub fn select(&mut self, firmware: Firmware, cx: &mut Context<Self>) {
        self.selected = firmware;
        self.plan = plan_firmware_switch(&self.domain, firmware, &self.caps);
        cx.notify();
    }

    pub fn selected(&self) -> Firmware {
        self.selected
    }

    /// The current plan; an error plan counts as empty.
    pub fn plan(&self) -> FirmwarePlan {
        self.plan.clone().unwrap_or_default()
    }

    pub fn set_memory_kib(&mut self, kib: u64, cx: &mut Context<Self>) {
        self.memory_kib = kib.clamp(MIN_MEMORY_KIB, MAX_MEMORY_KIB);
        self.memory_error = None;
        self.memory_push = Some(memory_text(self.memory_kib));
        cx.notify();
    }

    /// Puts `text` in the memory field as if typed.
    pub fn set_memory_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.memory_push = Some(text.to_owned());
        self.read_memory_text(text, cx);
    }

    /// Takes what's typed in the memory field, if it is an amount a VM can
    /// have; otherwise keeps the last good amount and says why.
    fn read_memory_text(&mut self, text: &str, cx: &mut Context<Self>) {
        match parse_memory(text) {
            Ok(kib) => {
                self.memory_kib = kib;
                self.memory_error = None;
            }
            Err(e) => self.memory_error = Some(e),
        }
        cx.notify();
    }

    /// Why what's typed in the memory field can't be used, if it can't.
    pub fn memory_error(&self) -> Option<String> {
        self.memory_error.as_ref().map(ToString::to_string)
    }

    /// A caution about the memory given, against what the host has.
    pub fn memory_warning(&self) -> Option<String> {
        memory_warning(self.memory_kib, self.resources.memory_kib)
    }

    /// What the memory field shows.
    pub fn memory_field_text(&self, cx: &gpui::App) -> String {
        match (&self.memory_push, &self.memory_input) {
            (Some(text), _) => text.clone(),
            (None, Some((input, _))) => input.read(cx).value().to_string(),
            (None, None) => memory_text(self.memory_kib),
        }
    }

    pub fn memory_kib(&self) -> u64 {
        self.memory_kib
    }

    /// The processor count. A topology is changed to fit it, and the page
    /// says how.
    pub fn set_vcpus(&mut self, n: u32, cx: &mut Context<Self>) {
        self.vcpus = n.clamp(1, MAX_VCPUS);
        if let Some(t) = self.topology_base {
            let fitted = t.fit(self.vcpus);
            self.topology_note = (fitted != t).then(|| {
                format!(
                    "Topology changed to {fitted} to make {} processors.",
                    self.vcpus
                )
            });
            self.topology = Some(fitted);
        }
        cx.notify();
    }

    /// The topology as edited: the VM's own, or one processor per vCPU
    /// for a VM without one.
    pub fn topology(&self) -> Topology {
        self.topology
            .unwrap_or_else(|| Topology::sockets_only(self.vcpus))
    }

    /// Sets the topology; the processor count becomes its total. One that
    /// would go past the most vCPUs a VM can have is not taken.
    pub fn set_topology(&mut self, t: Topology, cx: &mut Context<Self>) {
        let t = Topology {
            sockets: t.sockets.max(1),
            dies: t.dies.max(1),
            clusters: t.clusters.max(1),
            cores: t.cores.max(1),
            threads: t.threads.max(1),
        };
        if t.total() > MAX_VCPUS as u64 {
            return;
        }
        self.vcpus = t.total() as u32;
        self.topology = Some(t);
        self.topology_base = Some(t);
        self.topology_note = None;
        cx.notify();
    }

    /// What the Processors page says about a topology refitted to a new
    /// processor count.
    pub fn topology_note(&self) -> Option<&str> {
        self.topology_note.as_deref()
    }

    pub fn show_cpu_advanced(&mut self, on: bool, cx: &mut Context<Self>) {
        self.cpu_advanced = on;
        cx.notify();
    }

    pub fn vcpus(&self) -> u32 {
        self.vcpus
    }

    /// Disks as they will be saved.
    pub fn disks(&self) -> Vec<vo_model::Disk> {
        self.edited.disks()
    }

    /// Network adapters as they will be saved.
    pub fn interfaces(&self) -> Vec<Interface> {
        self.edited.interfaces()
    }

    /// Adds an empty CD/DVD drive (SATA, SCSI on aarch64 as New VM does,
    /// or IDE on old i440fx machines without a SATA controller) and shows it.
    pub fn add_cdrom(&mut self, cx: &mut Context<Self>) {
        let bus = if self.edited.is_aarch64() {
            DiskBus::Scsi
        } else if self.edited.is_q35() {
            DiskBus::Sata
        } else {
            DiskBus::Ide
        };
        let target = self.edited.add_disk(&NewDisk::cdrom(None, bus));
        let i = self.disks().iter().position(|d| d.target == target);
        self.show(SettingsPage::Disk(i.unwrap_or(0)), cx);
    }

    /// Adds a network adapter on the host's default network and shows it.
    pub fn add_network(&mut self, cx: &mut Context<Self>) {
        use vo_core::default_network::{automatic, resolve};
        let nets = &self.resources.networks;
        let source = match (&self.default_network, nets.is_empty()) {
            // The host's networks aren't known: the saved choice, else NAT.
            (Some(Some(s)), true) => s.clone(),
            (_, true) => Interface::nat().source,
            // Automatic puts it on a network that runs, as for a new VM; a
            // host whose new VMs get no adapter still gets the one asked
            // for.
            (saved, false) => resolve(saved.as_ref(), nets).unwrap_or_else(|| automatic(nets)),
        };
        self.edited.add_interface(&Interface {
            source,
            ..Interface::nat()
        });
        let i = self.interfaces().len() - 1;
        self.show(SettingsPage::Network(i), cx);
    }

    /// Removes the disk or adapter on the current page.
    pub fn remove_device(&mut self, cx: &mut Context<Self>) {
        match self.page {
            SettingsPage::Disk(i) => {
                if let Some(d) = self.disks().get(i) {
                    let _ = self.edited.remove_disk(&d.target);
                    self.new_volumes
                        .retain(|(p, _)| Some(p) != d.source.as_ref());
                }
            }
            SettingsPage::Network(i) => {
                let _ = self.edited.remove_interface(i);
            }
            _ => return,
        }
        self.show(SettingsPage::Memory, cx);
    }

    /// Moves the current page's disk to another bus.
    pub fn set_disk_bus(&mut self, bus: DiskBus, cx: &mut Context<Self>) {
        if let SettingsPage::Disk(i) = self.page
            && let Some(d) = self.disks().get(i)
        {
            let _ = self.edited.set_disk_bus(&d.target, bus);
            cx.notify();
        }
    }

    /// The current page's hard disk, by target.
    fn current_disk_target(&self) -> Option<String> {
        let SettingsPage::Disk(i) = self.page else {
            return None;
        };
        self.disks().get(i).map(|d| d.target.clone())
    }

    /// Opens the current page's hard disk image as `format` (`qcow2`,
    /// `raw`). The image itself is left as it is. qcow2 isn't taken for a
    /// block device unless libvirt reads qcow2 on it.
    pub fn set_disk_format(&mut self, format: String, cx: &mut Context<Self>) {
        let Some(target) = self.current_disk_target() else {
            return;
        };
        if !self.format_offered(&target, &format) {
            return;
        }
        let _ = self.edited.set_disk_format(&target, &format);
        cx.notify();
    }

    /// Opens the current page's hard disk as a file or a block device,
    /// keeping its path. bhyve takes only files.
    pub fn set_disk_kind(&mut self, kind: DiskKind, cx: &mut Context<Self>) {
        let Some(target) = self.current_disk_target() else {
            return;
        };
        if kind == DiskKind::Block && self.edited.is_bhyve() {
            return;
        }
        let _ = self.edited.set_disk_kind(&target, kind);
        cx.notify();
    }

    /// Whether the format chip `format` can be picked for disk `target`.
    fn format_offered(&self, target: &str, format: &str) -> bool {
        if format != "qcow2" || self.edited.disk_kind(target) != Some(DiskKind::Block) {
            return true;
        }
        let source = self
            .disks()
            .into_iter()
            .find(|d| d.target == target)
            .and_then(|d| d.source);
        source
            .and_then(|p| self.format_on_host(&p))
            .is_some_and(|f| f == "qcow2")
    }

    /// Points the current page's hard disk at the image picked with
    /// Browse…, opened as a block device or a file by its path and in the
    /// format libvirt reads in it (else the one its name says).
    pub fn choose_disk_image(&mut self, path: String, cx: &mut Context<Self>) {
        self.set_disk_image(path.clone(), cx);
        self.chosen_media = Some(path);
        cx.notify();
    }

    fn set_disk_image(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(target) = self.current_disk_target() else {
            return;
        };
        let path = path.trim();
        if path.is_empty() {
            return;
        }
        let _ = self.edited.set_media(&target, Some(path));
        if let Some(format) = self.format_on_host(path) {
            let _ = self.edited.set_disk_format(&target, &format);
        }
        cx.notify();
    }

    /// Why hard disk `i` can't be saved as it is set, if it can't: a file
    /// opened as a block device or the other way round, a format that
    /// isn't what libvirt reads in the image, or qcow2 on a block device.
    /// A disk left as it was isn't questioned.
    pub fn disk_problem(&self, i: usize) -> Option<String> {
        let disk = self.disks().get(i)?.clone();
        if disk.device != DiskDevice::Disk {
            return None;
        }
        let path = disk.source.clone()?;
        let format = self.edited.disk_format(&disk.target);
        let kind = self.edited.disk_kind(&disk.target)?;
        let unchanged = self.domain.disks().iter().any(|d| {
            d.source.as_deref() == Some(path.as_str())
                && self.domain.disk_format(&d.target) == format
                && self.domain.disk_kind(&d.target).as_ref() == Some(&kind)
        });
        if unchanged || self.new_volumes.iter().any(|(p, _)| *p == path) {
            return None;
        }
        let block_path = vo_model::is_block_path(&path);
        match kind {
            DiskKind::Block if !block_path => {
                return Some(format!(
                    "{path} is a file, not a block device. Pick File, or choose a ZFS or \
                     LVM volume (a path under /dev) with Browse…."
                ));
            }
            DiskKind::File if block_path && !self.edited.is_bhyve() => {
                return Some(format!(
                    "{path} is a block device, and QEMU won't open a device as a file. \
                     Pick Block device."
                ));
            }
            _ => {}
        }
        let format = format.unwrap_or_else(|| "raw".into());
        let on_host = self.format_on_host(&path);
        if let Some(actual) = &on_host
            && *actual != format
        {
            let name = path.rsplit('/').next().unwrap_or(&path);
            let outcome = if actual == "qcow2" {
                "the guest would see qcow2's own bookkeeping instead of its disk and \
                 wouldn't boot"
            } else {
                "QEMU would refuse to open it"
            };
            return Some(format!(
                "libvirt reads {name} as a {actual} image. Opened as {format}, {outcome}. \
                 Changing the format here doesn't convert the image: Convert in the \
                 Storage Manager makes a {format} copy, which you can then choose here."
            ));
        }
        if kind == DiskKind::Block && format == "qcow2" && on_host.is_none() {
            return Some(
                "A block device holds a raw disk: new disks on ZFS and LVM are made raw, \
                 and qcow2 isn't put on one. Pick raw."
                    .into(),
            );
        }
        None
    }

    /// A caution for a format change libvirt can't check: the image isn't
    /// in one of the host's pools, or libvirt doesn't say its format.
    fn disk_caution(&self, i: usize) -> Option<String> {
        let disk = self.disks().get(i)?.clone();
        let path = disk.source.clone()?;
        let format = self.edited.disk_format(&disk.target)?;
        let before = self
            .domain
            .disks()
            .into_iter()
            .find(|d| d.source.as_deref() == Some(path.as_str()))
            .and_then(|d| self.domain.disk_format(&d.target));
        // A block device is raw, and qcow2 isn't offered for one.
        let block = self.edited.disk_kind(&disk.target) == Some(DiskKind::Block);
        if before.as_deref() == Some(format.as_str())
            || block
            || self.format_on_host(&path).is_some()
            || self.new_volumes.iter().any(|(p, _)| *p == path)
        {
            return None;
        }
        let why = if self.storage.is_none() {
            "the host hasn't listed its storage yet"
        } else {
            "it isn't in one of the host's storage pools, or libvirt doesn't say"
        };
        Some(format!(
            "virt-oxide can't check what format this image is ({why}). If it isn't \
             really {format}, the VM won't boot. Nothing in the image is changed either way."
        ))
    }

    /// Puts an ISO in the current page's drive; `None` or blank ejects.
    /// Puts the ISO picked with Browse… in the CD/DVD drive shown.
    pub fn choose_media(&mut self, path: String, cx: &mut Context<Self>) {
        self.set_media(Some(&path), cx);
        self.chosen_media = Some(path);
        cx.notify();
    }

    pub fn set_media(&mut self, iso: Option<&str>, cx: &mut Context<Self>) {
        if let SettingsPage::Disk(i) = self.page
            && let Some(d) = self.disks().get(i)
        {
            let iso = iso.map(str::trim).filter(|p| !p.is_empty());
            let _ = self.edited.set_media(&d.target, iso);
            cx.notify();
        }
    }

    /// Changes the current page's network adapter.
    pub fn set_interface(&mut self, nic: Interface, cx: &mut Context<Self>) {
        if let SettingsPage::Network(i) = self.page {
            let _ = self.edited.set_interface(i, &nic);
            cx.notify();
        }
    }

    fn current_nic(&self) -> Option<Interface> {
        match self.page {
            SettingsPage::Network(i) => self.interfaces().get(i).cloned(),
            _ => None,
        }
    }

    /// The definition OK would save, or `None` when nothing changed.
    pub fn pending_xml(&self) -> Option<String> {
        let mut d = self.pending_domain()?;
        if d == self.domain {
            return None;
        }
        // libvirt refuses the whole definition with it on this host (it
        // comes with XML pasted from an x86 VM, or a definition stored by
        // an older libvirt).
        if !self.caps.passthrough_migratable {
            d.drop_passthrough_migratable();
        }
        Some(d.to_xml())
    }

    /// The VM as edited so far, with every page's changes in it.
    fn pending_domain(&self) -> Option<Domain> {
        let mut d = self.edited.clone();
        if let Ok(plan) = &self.plan {
            plan.apply(&mut d).ok()?;
        }
        if self.memory_kib != self.domain.memory_kib() {
            d.set_memory_kib(self.memory_kib);
        }
        match self.topology {
            // Sets the vCPU count to its total too.
            Some(t) if self.topology != self.domain.topology() => d.set_topology(t),
            _ if self.vcpus != self.domain.vcpus() => d.set_vcpus(self.vcpus),
            _ => {}
        }
        let d3_changed = self.d3 != self.domain.display3d();
        if d3_changed {
            d.set_display3d(&self.d3);
        }
        if d3_changed || self.spice_gl != self.domain.spice_gl() {
            d.set_spice_gl(self.spice_gl);
        }
        Some(d)
    }

    /// What the XML editor works on for the page that is open.
    fn xml_scope(&self) -> XmlScope {
        match self.page {
            SettingsPage::Disk(i) => XmlScope::Device("disk", i),
            SettingsPage::Network(i) => XmlScope::Device("interface", i),
            _ => XmlScope::Vm,
        }
    }

    /// Shows or hides the XML editor in place of the page.
    pub fn show_xml(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.xml_mode = on;
        self.xml = None;
        if on {
            self.ensure_xml_editor(window, cx);
        }
        cx.notify();
    }

    pub fn xml_mode(&self) -> bool {
        self.xml_mode
    }

    /// The text in the XML editor, when it is open.
    pub fn xml_text(&self, cx: &gpui::App) -> Option<String> {
        self.xml
            .as_ref()
            .filter(|_| self.xml_mode)
            .map(|x| x.state.read(cx).value().to_string())
    }

    /// Makes the editor for the open page's scope, filled with its XML as
    /// edited so far, unless it already shows that scope.
    fn ensure_xml_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.xml_scope();
        if self.xml.as_ref().is_some_and(|x| x.scope == scope) {
            return;
        }
        let text = match scope {
            XmlScope::Vm => self
                .pending_domain()
                .unwrap_or_else(|| self.edited.clone())
                .to_xml(),
            XmlScope::Device(kind, i) => self.edited.device_xml(kind, i).unwrap_or_default(),
        };
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(true)
                .soft_wrap(false)
                .default_value(text)
        });
        let sub = cx.subscribe(&state, |this, state, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let text = state.read(cx).value().to_string();
                this.apply_xml(&text);
                cx.notify();
            }
        });
        self.xml = Some(XmlEditor {
            scope,
            state,
            error: None,
            _sub: sub,
        });
    }

    /// Takes the editor's text into the edited VM if it is usable, else
    /// records why not and changes nothing.
    fn apply_xml(&mut self, text: &str) {
        let Some(scope) = self.xml.as_ref().map(|x| x.scope) else {
            return;
        };
        let result = match scope {
            XmlScope::Vm => Domain::parse(text)
                .map_err(|e| e.to_string())
                .and_then(|d| {
                    if d.name() != self.domain.name() {
                        return Err(format!(
                            "The name must stay {} in the XML.",
                            self.domain.name()
                        ));
                    }
                    self.memory_kib = d.memory_kib();
                    self.vcpus = d.vcpus();
                    self.topology = d.topology();
                    self.topology_base = d.topology();
                    self.topology_note = None;
                    self.d3 = d.display3d();
                    self.selected = d.firmware();
                    self.plan = Ok(FirmwarePlan::default());
                    self.edited = d;
                    Ok(())
                }),
            XmlScope::Device(kind, i) => {
                let mut d = self.edited.clone();
                d.replace_device_xml(kind, i, text)
                    .map_err(|e| e.to_string())
                    .map(|()| self.edited = d)
            }
        };
        if let Some(x) = &mut self.xml {
            x.error = result.err();
        }
    }

    /// Why the XML editor's text can't be saved, if it can't.
    pub fn xml_error(&self) -> Option<&str> {
        self.xml
            .as_ref()
            .filter(|_| self.xml_mode)
            .and_then(|x| x.error.as_deref())
    }

    fn xml_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.ensure_xml_editor(window, cx);
        let t = self.theme;
        let Some(x) = &self.xml else {
            return div().into_any_element();
        };
        let what = match x.scope {
            XmlScope::Vm => "this virtual machine".to_owned(),
            XmlScope::Device("disk", _) => "this drive".to_owned(),
            XmlScope::Device("interface", _) => "this network adapter".to_owned(),
            XmlScope::Device(kind, _) => format!("this <{kind}>"),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(page_title("XML"))
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child(format!(
                        "The libvirt definition of {what}. Changes are checked as you type and \
                         saved with OK; libvirt checks them again when it saves."
                    )),
            )
            .child(
                div()
                    .id("settings-xml-editor")
                    .debug_selector(|| "settings-xml-editor".into())
                    .flex_1()
                    .min_h(px(240.))
                    .rounded(px(6.))
                    .border_1()
                    .overflow_hidden()
                    .border_color(if x.error.is_some() { t.fail } else { t.border })
                    .bg(t.bg_sunken)
                    .font_family(crate::theme::MONO_FONT)
                    .child(
                        Editor::new(&x.state)
                            .size_full()
                            .bg(t.bg_sunken)
                            .text_color(t.text),
                    ),
            )
            .children(x.error.clone().map(|e| {
                div()
                    .id("settings-xml-error")
                    .debug_selector(|| "settings-xml-error".into())
                    .flex_none()
                    .min_w_0()
                    .text_color(t.fail)
                    .child(e)
            }))
            .into_any_element()
    }

    pub fn ok(&mut self, cx: &mut Context<Self>) {
        if self.memory_error.is_some() {
            // Show what's wrong rather than save the last good amount.
            self.xml_mode = false;
            self.page = SettingsPage::Memory;
            cx.notify();
            return;
        }
        if self.xml_error().is_some() {
            // The error is on screen; nothing half-typed gets saved.
            cx.notify();
            return;
        }
        if self.name_problem().is_some() {
            self.xml_mode = false;
            self.show(SettingsPage::Name, cx);
            return;
        }
        if let Some(i) = (0..self.disks().len()).find(|&i| self.disk_problem(i).is_some()) {
            // Show why rather than save a disk that can't be opened.
            self.xml_mode = false;
            self.show(SettingsPage::Disk(i), cx);
            return;
        }
        if self.folder_typed() {
            // A folder typed but not added would be left out without a word.
            self.xml_mode = false;
            self.show(SettingsPage::Folders, cx);
            self.folder_not_added = true;
            return;
        }
        let rename = self.new_name();
        cx.emit(match (self.pending_xml(), rename) {
            (Some(xml), rename) => SettingsEvent::Save {
                xml,
                snapshot_first: self.plan().snapshot_first,
                volumes: self.new_volumes(),
                rename,
            },
            (None, Some(name)) => SettingsEvent::Rename(name),
            (None, None) => SettingsEvent::Close,
        });
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(SettingsEvent::Close);
    }

    /// Esc: closes the open adapter list or stops renaming a folder, and
    /// otherwise is Cancel, so nothing changed here is saved.
    pub fn escape(&mut self, cx: &mut Context<Self>) {
        if self.nic_menu {
            self.nic_menu = false;
        } else if self.renaming_folder.is_some() {
            self.renaming_folder = None;
            self.folder_problem = None;
        } else {
            return self.cancel(cx);
        }
        cx.notify();
    }

    fn option(
        &self,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        checked: bool,
        target: Firmware,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = &self.theme;
        div()
            .id(id)
            .debug_selector(|| id.to_owned())
            .group(crate::widgets::CHOICE)
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(32.))
            .child(radio(t, checked))
            .child(div().child(label))
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child(hint),
            )
            .tab_ring()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(target, cx)))
    }

    fn hardware_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let mut rows: Vec<(String, String, Option<SettingsPage>)> = vec![
            (
                "Name".into(),
                self.name.trim().to_owned(),
                Some(SettingsPage::Name),
            ),
            (
                "Memory".into(),
                format_kib(self.memory_kib),
                Some(SettingsPage::Memory),
            ),
            (
                "Processors".into(),
                self.vcpus.to_string(),
                Some(SettingsPage::Processors),
            ),
        ];
        rows.extend(
            device_rows(&self.edited)
                .into_iter()
                .filter(|(k, _)| {
                    ![
                        "Memory",
                        "Processors",
                        "Firmware",
                        "Machine",
                        "Network adapter",
                        "PCI passthrough",
                        "USB passthrough",
                        "Shared folders",
                    ]
                    .contains(&k.as_str())
                        && !k.starts_with("Hard disk")
                        && !k.starts_with("CD/DVD")
                        && !k.starts_with("Floppy")
                })
                .map(|(k, v)| (k, v, None)),
        );
        let at = 3;
        let mut devices: Vec<(String, String, Option<SettingsPage>)> = self
            .disks()
            .into_iter()
            .enumerate()
            .map(|(i, d)| (disk_label(&d), disk_value(&d), Some(SettingsPage::Disk(i))))
            .collect();
        devices.extend(self.interfaces().into_iter().enumerate().map(|(i, n)| {
            (
                "Network adapter".to_owned(),
                n.source.to_string(),
                Some(SettingsPage::Network(i)),
            )
        }));
        rows.splice(at..at, devices);
        rows.push((
            "Display and GPU".into(),
            self.display_tag(),
            Some(SettingsPage::Display),
        ));
        let folders = self.edited.shared_folders().len();
        rows.push((
            "Shared folders".into(),
            match folders {
                0 => "None".into(),
                1 => "1 folder".into(),
                n => format!("{n} folders"),
            },
            Some(SettingsPage::Folders),
        ));
        let extras = vo_model::Extra::ALL
            .iter()
            .filter(|&&e| self.edited.has_extra(e))
            .count();
        rows.push((
            "Guest integration".into(),
            format!("{extras} of {}", vo_model::Extra::ALL.len()),
            Some(SettingsPage::Integration),
        ));
        rows.push((
            "Serial console".into(),
            self.edited
                .serial_port()
                .map_or("None", vo_model::SerialPort::label)
                .into(),
            Some(SettingsPage::Serial),
        ));
        let usb = self.edited.usb_hostdevs().len();
        rows.push((
            "USB devices".into(),
            match usb {
                0 => "None".into(),
                n => format!("{n} passed through"),
            },
            Some(SettingsPage::Usb),
        ));
        let boot = self.edited.boot_order();
        rows.push((
            "Boot order".into(),
            boot.iter()
                .find(|b| b.enabled)
                .map_or("Nothing".into(), |b| b.label.clone()),
            Some(SettingsPage::Boot),
        ));
        rows.push((
            "Firmware".into(),
            self.firmware_tag(),
            Some(SettingsPage::Firmware),
        ));
        div()
            .w(px(280.))
            .flex_none()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .border_r_1()
            .border_color(t.border)
            .children(rows.into_iter().enumerate().map(|(i, (k, v, page))| {
                let active = page == Some(self.page);
                let id: SharedString = match page {
                    Some(p) => format!("hardware-{}", page_slug(p)).into(),
                    None => format!("hardware-row-{i}").into(),
                };
                let selector = id.to_string();
                div()
                    .id(id)
                    .debug_selector(move || selector.clone())
                    .flex()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .text_color(if active { gpui::white() } else { t.text_body })
                    .when(active, |d| d.bg(t.selection))
                    .when(page.is_some() && !active, |d| d.hover(|d| d.bg(t.border)))
                    .child(div().flex_none().child(k))
                    .child(
                        div()
                            .truncate()
                            .text_size(text_xs())
                            .text_color(if active {
                                t.selection_muted
                            } else {
                                t.text_muted
                            })
                            .child(v),
                    )
                    .when_some(page, |d, p| {
                        d.tab_ring().on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.show(p, cx)),
                        )
                    })
            }))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .pt(px(8.))
                    .child({
                        let can = !self.disk_pools().is_empty();
                        button(&t, "+ Disk")
                            .px(px(10.))
                            .id("add-disk")
                            .debug_selector(|| "add-disk".into())
                            .when(!can, |d| d.opacity(0.5))
                            .tab_ring()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.add_hard_disk(cx)),
                            )
                    })
                    .child(
                        button(&t, "+ CD/DVD")
                            .px(px(10.))
                            .id("add-cdrom")
                            .debug_selector(|| "add-cdrom".into())
                            .tab_ring()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.add_cdrom(cx)),
                            ),
                    )
                    .child(
                        button(&t, "+ Network")
                            .px(px(10.))
                            .id("add-network")
                            .debug_selector(|| "add-network".into())
                            .tab_ring()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.add_network(cx)),
                            ),
                    ),
            )
    }

    /// A chip row: one choice of several, like the bus or adapter model.
    fn chips<T: Clone + PartialEq + 'static>(
        &self,
        slug: &'static str,
        label: &'static str,
        options: Vec<(T, String)>,
        current: &T,
        on_pick: fn(&mut Self, T, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<T> {
        let options = options.into_iter().map(|(v, n)| (v, n, true)).collect();
        self.gated_chips(slug, label, options, current, on_pick, cx)
    }

    /// [`Self::chips`] where some choices are greyed out (the page says
    /// why) and do nothing when clicked.
    fn gated_chips<T: Clone + PartialEq + 'static>(
        &self,
        slug: &'static str,
        label: &'static str,
        options: Vec<(T, String, bool)>,
        current: &T,
        on_pick: fn(&mut Self, T, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let row = self.untinted_chips(slug, label, options, current, on_pick, cx);
        self.auto_tint(slug, row)
    }

    fn untinted_chips<T: Clone + PartialEq + 'static>(
        &self,
        slug: &'static str,
        label: &'static str,
        options: Vec<(T, String, bool)>,
        current: &T,
        on_pick: fn(&mut Self, T, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<T> {
        let t = self.theme;
        div()
            .flex()
            .items_start()
            .gap(px(6.))
            .child(
                div()
                    .w(px(170.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .flex_none()
                    .text_color(t.text_muted)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(options.into_iter().map(|(v, name, enabled)| {
                        let id = format!("{slug}-{}", name.to_lowercase().replace(' ', "-"));
                        let sel = id.clone();
                        let on = &v == current;
                        div()
                            .id(SharedString::from(id))
                            .debug_selector(move || sel.clone())
                            .h(px(28.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded(px(14.))
                            .border_1()
                            .border_color(if on { t.accent } else { t.border_strong })
                            .when(on, |d| d.bg(t.selection).text_color(gpui::white()))
                            .when(!on && enabled, |d| {
                                d.text_color(t.text_body).hover(|d| d.bg(t.border))
                            })
                            .when(!on && !enabled, |d| {
                                d.text_color(t.text_muted)
                                    .border_color(t.border)
                                    .opacity(0.6)
                            })
                            .text_size(text_xs())
                            .child(name)
                            .when(enabled, |d| {
                                d.tab_ring().on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| on_pick(this, v.clone(), cx),
                                ))
                            })
                    })),
            )
    }

    /// The page's text field, remade when `key` (what it edits) changes.
    fn text_field(
        &mut self,
        key: String,
        initial: &str,
        placeholder: &'static str,
        on_change: fn(&mut Self, String, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(f) = self.text.iter().find(|f| f.key == key) {
            return f.input.clone();
        }
        let input = cx.new(|cx| {
            let mut i = InputState::new(window, cx).placeholder(placeholder);
            i.set_value(initial.to_owned(), window, cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, move |this, input, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                on_change(this, text, cx);
            }
        });
        // A page has a few fields at most: older ones belong to pages
        // since left.
        if self.text.len() >= 4 {
            self.text.remove(0);
        }
        self.text.push(TextField {
            key,
            input: input.clone(),
            _sub: sub,
        });
        input
    }

    /// Remakes the field `key` at the next draw, with the value it's given then.
    fn forget_field(&mut self, key: &str) {
        self.text.retain(|f| f.key != key);
    }

    /// A labelled row holding `control`.
    fn field_row(&self, label: &'static str, control: impl IntoElement) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .w(px(170.))
                    .flex_none()
                    .text_color(self.theme.text_muted)
                    .child(label),
            )
            .child(control)
    }

    fn field(&self, id: &'static str, label: &'static str, input: Entity<InputState>) -> gpui::Div {
        let row = self.untinted_field(id, label, input);
        self.auto_tint(id, row)
    }

    fn untinted_field(
        &self,
        id: &'static str,
        label: &'static str,
        input: Entity<InputState>,
    ) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .w(px(170.))
                    .flex_none()
                    .text_color(t.text_muted)
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_owned())
                    .flex_1()
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .bg(t.bg_sunken)
                    .border_1()
                    .border_color(t.border_strong)
                    .child(input),
            )
    }

    fn info_row(&self, label: &'static str, value: String) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .w(px(170.))
                    .flex_none()
                    .text_color(t.text_muted)
                    .child(label),
            )
            .child(mono(value).text_color(t.text))
    }

    fn remove_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div().flex().child(
            button(&self.theme, "Remove")
                .id("device-remove")
                .active(|s| s.opacity(0.75))
                .debug_selector(|| "device-remove".into())
                .tab_ring()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove_device(cx))),
        )
    }

    /// An existing hard disk's image (typed, or picked with Browse…), the
    /// kind of source it is, and the format it is opened as, with why a
    /// choice is greyed out or can't be saved.
    fn disk_image_controls(
        &mut self,
        mut page: gpui::Div,
        i: usize,
        disk: &vo_model::Disk,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let note = |id: &'static str, text: String, bg, border, fg| {
            div()
                .debug_selector(move || id.into())
                .ml(px(176.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(6.))
                .border_1()
                .bg(bg)
                .border_color(border)
                .text_color(fg)
                .line_height(px(19.))
                .min_w_0()
                .child(text)
        };
        let hint = |id: &'static str, text: String| {
            div()
                .debug_selector(move || id.into())
                .ml(px(176.))
                .min_w_0()
                .text_size(text_xs())
                .text_color(t.text_muted)
                .child(text)
        };
        let kind = self
            .edited
            .disk_kind(&disk.target)
            .unwrap_or(DiskKind::File);
        let path = disk.source.clone().unwrap_or_default();
        if let DiskKind::Other(other) = &kind {
            // A pool volume or network disk: its source isn't a path here.
            page = page
                .child(self.info_row("Image", path.clone()))
                .child(self.info_row("Type", other.clone()));
        } else {
            let input = self.text_field(
                format!("image-{}", disk.target),
                &path,
                "/var/lib/libvirt/images/disk.qcow2",
                |this, text, cx| this.set_disk_image(text, cx),
                window,
                cx,
            );
            if let Some(p) = self.chosen_media.take() {
                input.update(cx, |i, cx| i.set_value(p, window, cx));
            }
            let bhyve = self.edited.is_bhyve();
            let image = self.untinted_field("disk-image", "Image", input);
            page = page
                .child(
                    self.auto_tint(
                        "disk-image",
                        div().flex().flex_col().gap(px(14.)).child(image).child(
                            div().ml(px(176.)).flex().gap(px(8.)).child(
                                button(&self.theme, "Browse…")
                                    .id("disk-browse")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "disk-browse".into())
                                    .tab_ring()
                                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                        cx.emit(SettingsEvent::BrowseDisk)
                                    })),
                            ),
                        ),
                    ),
                )
                .child(self.gated_chips(
                    "disk-type",
                    "Type",
                    vec![
                        (DiskKind::File, "File".to_owned(), true),
                        (DiskKind::Block, "Block device".to_owned(), !bhyve),
                    ],
                    &kind,
                    |this, kind, cx| this.set_disk_kind(kind, cx),
                    cx,
                ))
                .when(bhyve, |p| {
                    p.child(hint(
                        "disk-type-bhyve-note",
                        "libvirt's bhyve driver takes a device as a file, and bhyve opens it \
                         as one, so Block device isn't offered."
                            .into(),
                    ))
                });
        }
        let format = self
            .edited
            .disk_format(&disk.target)
            .unwrap_or_else(|| "raw".into());
        let on_host = self.format_on_host(&path);
        let mut formats: Vec<String> = vec!["qcow2".into(), "raw".into()];
        for f in [Some(format.clone()), on_host.clone()]
            .into_iter()
            .flatten()
        {
            if !formats.contains(&f) {
                formats.push(f);
            }
        }
        let options: Vec<(String, String, bool)> = formats
            .into_iter()
            .map(|f| {
                let ok = self.format_offered(&disk.target, &f);
                (f.clone(), f, ok)
            })
            .collect();
        let qcow2_greyed = options.iter().any(|(f, _, ok)| f == "qcow2" && !ok);
        page = page.child(self.gated_chips(
            "disk-format",
            "Format",
            options,
            &format,
            |this, f, cx| this.set_disk_format(f, cx),
            cx,
        ));
        if let Some(actual) = &on_host {
            page = page.child(hint(
                "disk-format-read",
                format!("libvirt reads this image as {actual}."),
            ));
        }
        if qcow2_greyed {
            page = page.child(hint(
                "disk-format-block-note",
                "qcow2 isn't offered for a block device: it holds a raw disk, as new disks \
                 on ZFS and LVM are."
                    .into(),
            ));
        }
        if let Some(why) = self.disk_problem(i) {
            page = page.child(note("disk-problem", why, t.warn_bg, t.fail, t.fail));
        } else if let Some(c) = self.disk_caution(i) {
            page = page.child(note(
                "disk-format-caution",
                c,
                t.warn_bg,
                t.warn_border,
                t.warn_text,
            ));
        }
        page
    }

    fn disk_page(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(disk) = self.disks().get(i).cloned() else {
            return div().into_any_element();
        };
        let floppy = disk.device == DiskDevice::Floppy;
        let cd = disk.device == DiskDevice::Cdrom || floppy;
        let mut buses = if cd {
            vec![(DiskBus::Sata, "SATA"), (DiskBus::Scsi, "SCSI")]
        } else {
            vec![
                (DiskBus::Virtio, "VirtIO"),
                (DiskBus::Sata, "SATA"),
                (DiskBus::Scsi, "SCSI"),
            ]
        };
        if !self.edited.is_q35() && !self.edited.is_aarch64() {
            // i440fx has an IDE controller; q35 and aarch64's virt have none.
            buses.push((DiskBus::Ide, "IDE"));
        }
        let opened_as = |d: &Domain| {
            d.disks()
                .into_iter()
                .map(|x| (d.disk_format(&x.target), d.disk_kind(&x.target), x))
                .collect::<Vec<_>>()
        };
        let changed = opened_as(&self.edited) != opened_as(&self.domain);
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(page_title(match (floppy, cd) {
                (true, _) => "Floppy drive",
                (_, true) => "CD/DVD drive",
                _ => "Hard disk",
            }))
            .child(self.info_row("Device", disk.target.clone()));
        // A floppy drive only goes on the floppy controller.
        if !floppy {
            page = page.child(self.chips(
                "disk-bus",
                "Bus",
                buses.into_iter().map(|(b, l)| (b, l.to_owned())).collect(),
                &disk.bus,
                |this, bus, cx| this.set_disk_bus(bus, cx),
                cx,
            ));
        }
        if cd {
            let input = self.text_field(
                format!("media-{}", disk.target),
                disk.source.as_deref().unwrap_or(""),
                if floppy {
                    "/var/lib/libvirt/images/boot-disk.img"
                } else {
                    "/var/lib/libvirt/images/installer.iso"
                },
                |this, text, cx| this.set_media(Some(&text), cx),
                window,
                cx,
            );
            if let Some(p) = self.chosen_media.take() {
                input.update(cx, |i, cx| i.set_value(p, window, cx));
            }
            let iso = self.untinted_field(
                "cd-iso",
                if floppy { "Floppy image" } else { "ISO image" },
                input,
            );
            page = page.child(
                self.auto_tint(
                    "cd-iso",
                    div().flex().flex_col().gap(px(14.)).child(iso).child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                button(&self.theme, "Browse…")
                                    .id("cd-browse")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "cd-browse".into())
                                    .tab_ring()
                                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                        cx.emit(SettingsEvent::BrowseIso)
                                    })),
                            )
                            .child(
                                button(&self.theme, "Eject")
                                    .id("cd-eject")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "cd-eject".into())
                                    .tab_ring()
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.set_media(None, cx);
                                        if let Some(f) =
                                            this.text.iter().find(|f| f.key.starts_with("media-"))
                                        {
                                            f.input.update(cx, |i, cx| i.set_value("", window, cx));
                                        }
                                    })),
                            ),
                    ),
                ),
            );
        } else {
            let new = self
                .new_volumes
                .iter()
                .find(|(p, _)| Some(p) == disk.source.as_ref())
                .map(|(_, v)| v.clone());
            if new.is_none() {
                page = self.disk_image_controls(page, i, &disk, window, cx);
            } else {
                page = page.child(self.info_row(
                    "Image",
                    disk.source.clone().unwrap_or_else(|| "none".into()),
                ));
            }
            if let Some(v) = new {
                let gib = v.capacity / (GIB * 1024);
                let presets = [
                    (20, "20"),
                    (40, "40"),
                    (64, "64"),
                    (128, "128"),
                    (256, "256"),
                ];
                let pools: Vec<(String, String)> = self
                    .disk_pools()
                    .into_iter()
                    .map(|(n, _)| (n.clone(), n))
                    .collect();
                page = page
                    .child(self.stepper(
                        "disk-size",
                        "Size",
                        self.value_box(format!("{gib} GiB")),
                        &presets,
                        gib,
                        |this, v, cx| this.set_new_disk_size(v * GIB * 1024, cx),
                        (gib.saturating_sub(8).max(1), gib + 8),
                        cx,
                    ))
                    .child(self.chips(
                        "disk-pool",
                        "Storage pool",
                        pools,
                        &v.pool,
                        |this, pool, cx| this.set_new_disk_pool(pool, cx),
                        cx,
                    ))
                    .child(div().text_color(self.theme.text_muted).child(
                        if v.format == "raw" {
                            format!(
                                "A new raw volume, created in the {} pool when you click OK.",
                                v.pool
                            )
                        } else {
                            format!(
                                "A new qcow2 image, created in the {} pool when you click OK. It only takes space as the guest writes to it.",
                                v.pool
                            )
                        },
                    ));
            }
        }
        let media_only =
            cd && self.domain.disks().iter().any(|d| {
                d.target == disk.target
                    && d.bus == disk.bus
                    && d.device == disk.device
                    && d.source != disk.source
            }) && self.edited.disk_format(&disk.target) == self.domain.disk_format(&disk.target);
        // A disk moved to another bus has another target but the same image.
        let added = !self.domain.disks().iter().any(|d| {
            d.target == disk.target
                || (d.source.is_some() && d.source == disk.source && d.device == disk.device)
        });
        let note = if added && self.hotplug("device-remove") && self.running {
            self.plug_note()
        } else {
            self.change_note(changed, media_only)
        };
        page.child(self.auto_tint("device-remove", self.remove_button(cx)))
            .children(note)
            .into_any_element()
    }

    fn network_page(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(nic) = self.interfaces().get(i).cloned() else {
            return div().into_any_element();
        };
        let t = self.theme;
        // The adapter as it was, when its settings are tinted.
        let was = self.live_nic(&nic).filter(|_| self.shows_tints());
        let kind = |s: &NetSource| match s {
            NetSource::Network(n) if n == "default" => "nat",
            NetSource::Network(_) => "network",
            NetSource::Bridge(_) => "bridge",
            NetSource::Direct(_) => "direct",
            NetSource::User => "user",
            NetSource::Other(_) => "other",
        };
        let current = kind(&nic.source);
        // The host's networks other than NAT's "default", for the picker.
        let host_networks: Vec<String> = self
            .resources
            .networks
            .iter()
            .filter(|n| n.name != "default")
            .map(|n| n.name.clone())
            .collect();
        let other_network = host_networks
            .first()
            .cloned()
            .unwrap_or_else(|| "isolated".into());
        let driver = self.caps.driver;
        let mut choices: Vec<(&'static str, &'static str, &'static str, NetSource)> = vec![
            (
                "nat",
                "NAT",
                "share the host's connection (libvirt's default network)",
                NetSource::Network("default".into()),
            ),
            (
                "bridge",
                "Bridged",
                "appear on the host's LAN through a bridge",
                NetSource::Bridge(driver.example_bridge().into()),
            ),
            (
                "network",
                "Virtual network",
                "another libvirt network",
                NetSource::Network(other_network.clone()),
            ),
            (
                "direct",
                "Direct",
                "macvtap on a host NIC; the host can't reach the guest",
                NetSource::Direct("eth0".into()),
            ),
            (
                "user",
                "User mode",
                "no setup, no inbound connections",
                NetSource::User,
            ),
        ];
        choices.retain(|c| c.0 != "direct" || driver.has_macvtap());
        // Radios next to each other with the same tint share one panel.
        let mut rows: Vec<(Option<bool>, gpui::AnyElement)> = Vec::new();
        for (slug, label, hint, source) in choices {
            let id = format!("net-{slug}");
            let sel = id.clone();
            let nic2 = nic.clone();
            let hot = was.as_ref().map(|w| live_source(&w.source, &source));
            let mark_id = format!("{id}-{}", if hot == Some(true) { "hot" } else { "cold" });
            rows.push((
                hot,
                div()
                    .when(hot.is_some(), |d| d.debug_selector(move || mark_id))
                    .child(
                        div()
                            .id(SharedString::from(id))
                            .group(crate::widgets::CHOICE)
                            .cursor_pointer()
                            .debug_selector(move || sel.clone())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .h(px(30.))
                            .child(radio(&t, current == slug))
                            .child(div().child(label))
                            .child(
                                div()
                                    .text_size(text_xs())
                                    .text_color(t.text_muted)
                                    .child(hint),
                            )
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if kind(&nic2.source) != slug {
                                    this.set_interface(
                                        Interface {
                                            source: source.clone(),
                                            ..nic2.clone()
                                        },
                                        cx,
                                    );
                                }
                            })),
                    )
                    .into_any_element(),
            ));
        }
        let mut radios = div().flex().flex_col().gap(px(6.));
        let mut run: Vec<gpui::AnyElement> = Vec::new();
        let mut run_hot: Option<bool> = None;
        let flush = |radios: gpui::Div, hot: Option<bool>, run: &mut Vec<gpui::AnyElement>| {
            if run.is_empty() {
                return radios;
            }
            let group = div().flex().flex_col().gap(px(2.)).children(run.drain(..));
            radios.child(match hot {
                Some(hot) => self.tint_panel(hot, group),
                None => group,
            })
        };
        for (hot, row) in rows {
            if hot != run_hot {
                radios = flush(radios, run_hot, &mut run);
                run_hot = hot;
            }
            run.push(row);
        }
        radios = flush(radios, run_hot, &mut run);
        let picker = match &nic.source {
            NetSource::Network(n) if n != "default" && !host_networks.is_empty() => {
                let mut names = host_networks.clone();
                if !names.contains(n) {
                    names.push(n.clone()); // defined in the VM, gone from the host
                }
                Some(self.chips(
                    "net-name",
                    "Network",
                    names.into_iter().map(|n| (n.clone(), n)).collect(),
                    n,
                    |this, name, cx| {
                        if let Some(nic) = this.current_nic() {
                            let source = NetSource::Network(name);
                            this.set_interface(Interface { source, ..nic }, cx)
                        }
                    },
                    cx,
                ))
            }
            _ => None,
        };
        let name = match &nic.source {
            NetSource::Network(n) if n != "default" && picker.is_none() => {
                Some(("Network name", n.clone()))
            }
            NetSource::Bridge(b) => Some(("Bridge", b.clone())),
            NetSource::Direct(d) => Some(("Host interface", d.clone())),
            _ => None,
        };
        let name_field = name.map(|(label, value)| {
            let input = self.text_field(
                format!("nic-{i}-{current}"),
                &value,
                "",
                |this, text, cx| {
                    let Some(mut nic) = this.current_nic() else {
                        return;
                    };
                    let text = text.trim().to_owned();
                    if text.is_empty() {
                        return;
                    }
                    nic.source = match nic.source {
                        NetSource::Network(_) => NetSource::Network(text),
                        NetSource::Bridge(_) => NetSource::Bridge(text),
                        NetSource::Direct(_) => NetSource::Direct(text),
                        other => other,
                    };
                    this.set_interface(nic, cx);
                },
                window,
                cx,
            );
            self.field("nic-name", label, input)
        });
        let models = vo_core::nic::models_for(driver, &self.resources.nic_models);
        let current = match &nic.model {
            Some(model) => models
                .iter()
                .find(|m| &m.model == model)
                .map_or_else(|| model.clone(), |m| m.label()),
            None => "Default".into(),
        };
        let choices = models
            .iter()
            .map(|m| crate::widgets::Choice {
                id: format!("nic-model-{}", m.model),
                label: m.label(),
                detail: m.description.clone(),
                on: nic.model.as_deref() == Some(m.model.as_str()),
            })
            .collect();
        let open = self.nic_menu;
        let model_menu = crate::widgets::dropdown(
            &t,
            "nic-model",
            current,
            open,
            choices,
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.nic_menu = !open;
                cx.notify();
            }),
            cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                this.nic_menu = false;
                cx.notify();
            }),
            cx.listener(move |this, i: &usize, _, cx| {
                this.nic_menu = false;
                if let (Some(m), Some(nic)) = (models.get(*i), this.current_nic()) {
                    let model = Some(m.model.clone());
                    this.set_interface(Interface { model, ..nic }, cx)
                }
                cx.notify();
            }),
        );
        let connected = nic.link_up;
        let nic3 = nic.clone();
        let changed = self.edited.interfaces() != self.domain.interfaces();
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(page_title("Network adapter"))
            .child(
                self.marked(
                    was.as_ref().map(|_| ("nic-connected".to_owned(), true)),
                    div()
                        .id("nic-connected")
                        .group(crate::widgets::CHOICE)
                        .cursor_pointer()
                        .debug_selector(|| "nic-connected".into())
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(30.))
                        .child(checkbox(&t, connected))
                        .child("Connected")
                        .tab_ring()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_interface(
                                Interface {
                                    link_up: !connected,
                                    ..nic3.clone()
                                },
                                cx,
                            )
                        })),
                ),
            )
            .child(div().text_color(t.text_muted).child("Network connection"))
            .child(radios)
            .children(picker)
            .children(name_field.map(|f| {
                let hot = |w: &Interface| {
                    live_source(&w.source, &nic.source)
                        && matches!(nic.source, NetSource::Network(_) | NetSource::Bridge(_))
                };
                self.marked(was.as_ref().map(|w| ("nic-name".to_owned(), hot(w))), f)
            }))
            .child(self.marked(
                was.as_ref().map(|_| ("nic-model".to_owned(), false)),
                self.field_row("Adapter model", model_menu),
            ))
            .child(
                self.info_row(
                    "MAC address",
                    nic.mac
                        .clone()
                        .unwrap_or_else(|| "assigned by libvirt on save".into()),
                ),
            )
            .child(self.marked(
                was.as_ref().map(|_| ("nic-remove".to_owned(), true)),
                self.remove_button(cx),
            ))
            .children(if self.nic_changes_live(&nic) {
                self.note(
                    changed,
                    "live-note",
                    "Applied to the running VM when you click OK.",
                )
            } else if self.running
                && self.caps.driver == Driver::Qemu
                && self.live_nic(&nic).is_none()
            {
                self.plug_note()
            } else {
                self.next_boot_note(changed)
            })
            .into_any_element()
    }

    /// A row of `−  value  +` and preset chips, shared by Memory and Processors.
    #[allow(clippy::too_many_arguments)]
    fn stepper(
        &self,
        slug: &'static str,
        label: &'static str,
        value: gpui::AnyElement,
        presets: &[(u64, &'static str)],
        current: u64,
        on_set: fn(&mut Self, u64, &mut Context<Self>),
        step: (u64, u64),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let row = self.untinted_stepper(slug, label, value, presets, current, on_set, step, cx);
        self.auto_tint(slug, row)
    }

    #[allow(clippy::too_many_arguments)]
    fn untinted_stepper(
        &self,
        slug: &'static str,
        label: &'static str,
        value: gpui::AnyElement,
        presets: &[(u64, &'static str)],
        current: u64,
        on_set: fn(&mut Self, u64, &mut Context<Self>),
        step: (u64, u64),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let step_button = |id: String, glyph: &'static str, target: u64, cx: &mut Context<Self>| {
            let sel = id.clone();
            button(&t, glyph)
                .id(SharedString::from(id))
                .active(|s| s.opacity(0.75))
                .debug_selector(move || sel.clone())
                .w(px(32.))
                .px(px(0.))
                .tab_ring()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_set(this, target, cx)))
        };
        let (minus, plus) = step;
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(170.)).text_color(t.text_muted).child(label))
                    .child(step_button(format!("{slug}-minus"), "−", minus, cx))
                    .child(value)
                    .child(step_button(format!("{slug}-plus"), "+", plus, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .w(px(170.))
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child("Quick picks"),
                    )
                    .children(presets.iter().map(|&(v, name)| {
                        let id = format!("{slug}-preset-{name}");
                        let sel = id.clone();
                        let on = v == current;
                        div()
                            .id(SharedString::from(id))
                            .debug_selector(move || sel.clone())
                            .h(px(28.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(14.))
                            .border_1()
                            .border_color(if on { t.accent } else { t.border_strong })
                            .when(on, |d| d.bg(t.selection).text_color(gpui::white()))
                            .when(!on, |d| d.text_color(t.text_body).hover(|d| d.bg(t.border)))
                            .text_size(text_xs())
                            .child(name)
                            .tab_ring()
                            .on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| on_set(this, v, cx)),
                            )
                    })),
            )
    }

    /// A stepper's value, shown between its − and + buttons.
    fn value_box(&self, text: String) -> gpui::AnyElement {
        let t = self.theme;
        div()
            .w(px(110.))
            .h(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(t.bg_sunken)
            .border_1()
            .border_color(t.border_strong)
            .font_weight(FontWeight::SEMIBOLD)
            .child(text)
            .into_any_element()
    }

    fn next_boot_note(&self, changed: bool) -> Option<gpui::Div> {
        self.note(
            changed,
            "next-boot-note",
            "Saved to the VM's definition when you click OK. A running guest sees the change at its next power on.",
        )
    }

    /// The adapter `nic` was when the dialog opened, if the host can
    /// change it in a running VM: QEMU, and an adapter libvirt already
    /// has (found by MAC address). Its page then marks which settings
    /// change while the VM runs.
    fn live_nic(&self, nic: &Interface) -> Option<Interface> {
        if self.caps.driver != Driver::Qemu {
            return None;
        }
        let mac = nic.mac.as_ref()?;
        self.domain
            .interfaces()
            .into_iter()
            .find(|n| n.mac.as_ref() == Some(mac))
    }

    /// Whether QEMU makes the change to adapter `nic` in the running VM:
    /// the same model, moved between networks and bridges or connected
    /// and disconnected. libvirt refuses the rest until the next power on.
    fn nic_changes_live(&self, nic: &Interface) -> bool {
        self.running
            && self
                .live_nic(nic)
                .is_some_and(|was| was.model == nic.model && live_source(&was.source, &nic.source))
    }

    /// A setting's tint: orange if a running VM takes it at once, blue if
    /// only at its next power on.
    fn swap_tint(&self, hot: bool) -> gpui::Hsla {
        let t = &self.theme;
        if hot { t.hot_tint } else { t.cold_tint }
    }

    /// `el` on its tint, when the page has tints.
    fn marked(&self, mark: Option<(String, bool)>, el: impl IntoElement) -> gpui::Div {
        match mark {
            // The tint reaches past the row's sides, so what's on it stays
            // lined up with rows that have none.
            Some((id, hot)) => self
                .tint_panel(hot, el)
                .debug_selector(move || format!("{id}-{}", if hot { "hot" } else { "cold" })),
            None => div().child(el),
        }
    }

    /// `el` on a panel of one tint, out past the sides like a marked row.
    fn tint_panel(&self, hot: bool, el: impl IntoElement) -> gpui::Div {
        div()
            .mx(px(-10.))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(self.swap_edge(hot))
            .bg(self.swap_tint(hot))
            .child(el)
    }

    /// The edge of a tint: the same hue, a little stronger.
    fn swap_edge(&self, hot: bool) -> gpui::Hsla {
        let t = &self.theme;
        if hot {
            t.hot.alpha(0.35)
        } else {
            t.cold.alpha(0.3)
        }
    }

    /// A bordered card on its tint: the card keeps its own edge and takes
    /// the tint as its background, so it isn't a box in a box.
    fn card_tint(&self, id: impl Into<String>, el: impl IntoElement) -> gpui::Div {
        let id = id.into();
        let card = div().child(el);
        if !self.shows_tints() || matches!(self.page, SettingsPage::Network(_)) {
            return card;
        }
        let hot = self.hotplug(&id);
        // Out to the same edges as the tinted rows.
        card.debug_selector(move || format!("{id}-{}", if hot { "hot" } else { "cold" }))
            .mx(px(-10.))
            .rounded(px(8.))
            .bg(self.swap_tint(hot))
    }

    /// A setting's row on its tint, when Preferences asks for tints. The
    /// Network adapter page tints its own rows, adapter by adapter.
    fn auto_tint(&self, id: impl Into<String>, el: impl IntoElement) -> gpui::Div {
        let id = id.into();
        let mark =
            (self.shows_tints() && !matches!(self.page, SettingsPage::Network(_))).then(|| {
                let hot = self.hotplug(&id);
                (id, hot)
            });
        self.marked(mark, el)
    }

    /// Whether a running VM takes setting `id` when you click OK: CD/DVD
    /// and floppy media, USB devices, removing a disk from a bus QEMU
    /// unplugs from, and memory up to what the VM started with. The rest
    /// waits for its next power on. (Network adapters: see
    /// [`Self::nic_changes_live`].)
    fn hotplug(&self, id: &str) -> bool {
        if self.caps.driver != Driver::Qemu {
            return false;
        }
        match id {
            "memory" => self.memory_kib <= self.domain.memory_kib(),
            // A drive the VM already has; one just added can't take media
            // until it's there.
            "cd-iso" => match self.page {
                SettingsPage::Disk(i) => self
                    .disks()
                    .get(i)
                    .is_some_and(|d| self.domain.disks().iter().any(|x| x.target == d.target)),
                _ => false,
            },
            // Copy and paste stop at once in this console.
            "clipboard" => self.edited.can_share_clipboard(),
            "device-remove" => match self.page {
                SettingsPage::Disk(i) => self.disks().get(i).is_some_and(|d| {
                    matches!(d.bus, DiskBus::Virtio | DiskBus::Scsi | DiskBus::Usb)
                }),
                _ => false,
            },
            _ => id.starts_with("settings-usb-"),
        }
    }

    /// The note on a device added to a running VM: libvirt plugs it in
    /// when there's a free slot for it.
    fn plug_note(&self) -> Option<gpui::Div> {
        self.note(
            true,
            "live-note",
            "Plugged into the running VM when you click OK, if it has a free slot for it; \
             otherwise it's there from its next power on.",
        )
    }

    /// The note under a page's changes: applied at once when `live` and
    /// the VM runs, else at its next power on.
    fn change_note(&self, changed: bool, live: bool) -> Option<gpui::Div> {
        if live && self.running && self.caps.driver == Driver::Qemu {
            self.note(
                changed,
                "live-note",
                "Applied to the running VM when you click OK.",
            )
        } else {
            self.next_boot_note(changed)
        }
    }

    /// Preferences asks for tints and the VM is running, so a setting can
    /// change it at once or wait for its next power on.
    fn shows_tints(&self) -> bool {
        self.tints && self.running
    }

    /// What the two tints mean.
    fn swap_legend(&self) -> gpui::Div {
        let t = &self.theme;
        let item = |hot: bool, text: &'static str| {
            div()
                .px(px(10.))
                .py(px(3.))
                .rounded(px(6.))
                .border_1()
                .border_color(self.swap_edge(hot))
                .bg(self.swap_tint(hot))
                .child(text)
        };
        div()
            .debug_selector(|| "swap-legend".into())
            .flex()
            .flex_none()
            .gap(px(8.))
            .text_size(text_xs())
            .text_color(t.text_muted)
            .child(item(true, "Changes while the VM runs"))
            .child(item(false, "Changes at the next power on"))
    }

    fn note(&self, changed: bool, selector: &'static str, text: &'static str) -> Option<gpui::Div> {
        let t = &self.theme;
        let (bg, border, color) = if selector == "live-note" {
            (t.hot_bg, t.hot_border, t.hot_text)
        } else {
            (t.info_bg, t.info_border, t.info_text)
        };
        changed.then(|| {
            div()
                .debug_selector(move || selector.into())
                .px(px(16.))
                .py(px(12.))
                .rounded(px(10.))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_color(color)
                .line_height(px(19.))
                .child(text)
        })
    }

    /// The memory field, made on first draw; takes any text pushed to it.
    fn memory_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let input = match &self.memory_input {
            Some((input, _)) => input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("4 GiB"));
                let sub = cx.subscribe_in(&input, window, |this, input, ev, _, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        this.read_memory_text(&text, cx);
                    }
                    // Tidy "4gb" into "4 GiB" once the user is done with it.
                    InputEvent::PressEnter { .. } | InputEvent::Blur
                        if this.memory_error.is_none() =>
                    {
                        this.memory_push = Some(memory_text(this.memory_kib));
                        cx.notify();
                    }
                    _ => {}
                });
                self.memory_input = Some((input.clone(), sub));
                self.memory_push
                    .get_or_insert_with(|| memory_text(self.memory_kib));
                input
            }
        };
        if let Some(text) = self.memory_push.take() {
            input.update(cx, |i, cx| {
                if i.value() != text.as_str() {
                    i.set_value(text, window, cx);
                }
            });
        }
        input
    }

    fn memory_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = self.memory_field(window, cx);
        let t = self.theme;
        let wrong = self.memory_error.is_some();
        let value = div()
            .id("memory-value")
            .debug_selector(|| "memory-value".into())
            .w(px(110.))
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(t.bg_sunken)
            .border_1()
            .border_color(if wrong { t.fail } else { t.border_strong })
            .font_weight(FontWeight::SEMIBOLD)
            .child(input)
            .into_any_element();
        let note = |id: &'static str, text: String, bg, border, fg| {
            div()
                .debug_selector(move || id.into())
                .ml(px(180.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(6.))
                .border_1()
                .bg(bg)
                .border_color(border)
                .text_color(fg)
                .line_height(px(19.))
                .min_w_0()
                .child(text)
        };
        let kib = self.memory_kib;
        let presets = [
            (GIB, "1"),
            (2 * GIB, "2"),
            (4 * GIB, "4"),
            (8 * GIB, "8"),
            (16 * GIB, "16"),
            (32 * GIB, "32"),
            (64 * GIB, "64"),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("Memory"))
            .child(
                div()
                    .text_color(self.theme.text_muted)
                    .child("How much memory this virtual machine gets. Type it in MiB, GiB or TiB (MB, GB and TB work too), or use a quick pick."),
            )
            .child(self.stepper(
                "memory",
                "Memory for this VM",
                value,
                &presets,
                kib,
                |this, v, cx| this.set_memory_kib(v, cx),
                (kib.saturating_sub(MEMORY_STEP_KIB), kib + MEMORY_STEP_KIB),
                cx,
            ))
            .children(
                self.memory_error()
                    .map(|e| note("memory-error", e, t.warn_bg, t.fail, t.fail)),
            )
            .children(
                self.memory_warning()
                    .filter(|_| !wrong)
                    .map(|w| note("memory-warning", w, t.warn_bg, t.warn_border, t.warn_text)),
            )
            .child(self.card_tint("memory-shared", self.shared_memory_box(cx)))
            .children(self.change_note(kib != self.domain.memory_kib(), self.hotplug("memory")))
    }

    /// "Shared memory": ticked, the guest's memory can be reached by
    /// virtiofsd or Venus; held on while one of those needs it.
    fn shared_memory_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let on = self.edited.shared_memory();
        let needed = self.shared_memory_needed_by().filter(|_| on);
        div()
            .id("memory-shared")
            .group(crate::widgets::CHOICE)
            .debug_selector(|| "memory-shared".into())
            .when(needed.is_none(), |d| d.cursor_pointer())
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(t.border_strong)
            .child(checkbox(&t, on))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Shared memory"),
                    )
                    .child(div().text_size(text_xs()).text_color(t.text_muted).child(
                        "Lets virtiofsd reach the guest's memory, which virtiofs shared \
                                 folders need (Venus 3D too). Backed by memfd unless hugepages \
                                 already back it.",
                    ))
                    .when_some(needed, |d, why| {
                        d.child(
                            div()
                                .debug_selector(|| "memory-shared-needed".into())
                                .text_size(text_xs())
                                .text_color(t.text_muted)
                                .child(why),
                        )
                    }),
            )
            .tab_ring()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_shared_memory(cx)))
    }

    fn processors_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.vcpus as u64;
        let presets = [(1, "1"), (2, "2"), (4, "4"), (8, "8"), (16, "16")];
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("Processors"))
            .child(
                div()
                    .text_color(self.theme.text_muted)
                    .child("Virtual CPUs the guest sees."),
            )
            .child(self.stepper(
                "cpu",
                "Number of processors",
                self.value_box(self.vcpus.to_string()),
                &presets,
                n,
                |this, v, cx| this.set_vcpus(v as u32, cx),
                (n.saturating_sub(1), n + 1),
                cx,
            ))
            .children(self.topology_note.clone().map(|note| {
                div()
                    .debug_selector(|| "cpu-topology-note".into())
                    .text_color(self.theme.text_muted)
                    .child(note)
            }))
            .child(self.cpu_advanced_toggle(cx))
            .when(self.cpu_advanced, |d| {
                d.child(self.auto_tint("cpu-topology", self.cpu_topology(cx)))
            })
            .children(self.next_boot_note(
                self.vcpus != self.domain.vcpus() || self.topology != self.domain.topology(),
            ))
    }

    fn cpu_advanced_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .id("cpu-advanced")
            .debug_selector(|| "cpu-advanced".into())
            .cursor_pointer()
            .hover(|d| d.text_color(t.text))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_color(t.text_body)
            .child(if self.cpu_advanced { "▾" } else { "▸" })
            .child("Advanced")
            .tab_ring()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.show_cpu_advanced(!this.cpu_advanced, cx)
            }))
    }

    /// Processors × cores per processor × threads per core, as VMware
    /// splits its processor count (plus threads). The count above is
    /// always their product, so libvirt never sees them disagree.
    fn cpu_topology(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let topo = self.topology();
        type Set = fn(&mut Topology, u32);
        let rows: [(&'static str, &'static str, u32, Set); 3] = [
            ("cpu-sockets", "Processors", topo.sockets, |t, v| {
                t.sockets = v
            }),
            ("cpu-cores", "Cores per processor", topo.cores, |t, v| {
                t.cores = v
            }),
            ("cpu-threads", "Threads per core", topo.threads, |t, v| {
                t.threads = v
            }),
        ];
        let step =
            |id: String, glyph: &'static str, target: u32, set: Set, cx: &mut Context<Self>| {
                let sel = id.clone();
                button(&t, glyph)
                    .id(SharedString::from(id))
                    .active(|s| s.opacity(0.75))
                    .debug_selector(move || sel.clone())
                    .w(px(32.))
                    .px(px(0.))
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let mut topo = this.topology();
                        set(&mut topo, target.max(1));
                        this.set_topology(topo, cx);
                    }))
            };
        let mut extra = Vec::new();
        if topo.dies > 1 {
            extra.push(format!("{} dies", topo.dies));
        }
        if topo.clusters > 1 {
            extra.push(format!("{} clusters", topo.clusters));
        }
        div()
            .debug_selector(|| "cpu-topology".into())
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(rows.map(|(slug, label, v, set)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(170.)).text_color(t.text_muted).child(label))
                    .child(step(
                        format!("{slug}-minus"),
                        "−",
                        v.saturating_sub(1),
                        set,
                        cx,
                    ))
                    .child(self.value_box(v.to_string()))
                    .child(step(format!("{slug}-plus"), "+", v + 1, set, cx))
            }))
            .child(
                div()
                    .debug_selector(|| "cpu-topology-total".into())
                    .text_color(t.text_muted)
                    .child(if extra.is_empty() {
                        format!("Total: {} processors.", self.vcpus)
                    } else {
                        format!(
                            "Total: {} processors (the VM's definition also has {}).",
                            self.vcpus,
                            extra.join(" and ")
                        )
                    }),
            )
    }

    fn host_gpus(&self) -> Vec<HostGpu> {
        gpus(&self.resources.pci)
    }

    /// 3D acceleration as edited. Picks a render node when it turns on.
    pub fn set_accel(&mut self, accel: Accel, cx: &mut Context<Self>) {
        let was = self.d3.accel;
        self.d3.accel = accel;
        // 3D turned on draws with SPICE OpenGL where it can (a VM on this
        // computer with a SPICE display): the GPU's frames go straight to
        // the console, not through an off-screen copy. Unticking it stays.
        if was == Accel::Basic && accel != Accel::Basic {
            self.spice_gl = self.spice_gl_unavailable().is_none();
        }
        if accel == Accel::Basic {
            self.d3.render_node = None;
            self.spice_gl = false;
        } else if self.d3.render_node.is_none() {
            self.d3.render_node = pick_render_node(&self.host_gpus(), &self.edited.pci_hostdevs());
        }
        cx.notify();
    }

    /// The console display's protocol as edited (`vnc` or `spice`).
    pub fn display_protocol(&self) -> Option<String> {
        self.edited.display_protocol()
    }

    /// Makes the console display `kind` (`vnc` or `spice`), where the
    /// host's QEMU has it.
    pub fn set_display_protocol(&mut self, kind: &str, cx: &mut Context<Self>) {
        let offered = match kind {
            "vnc" => self.caps.vnc,
            "spice" => self.caps.spice,
            _ => false,
        };
        if !offered {
            return;
        }
        self.edited.set_display_protocol(kind);
        if kind == "vnc" {
            self.spice_gl = false;
        }
        cx.notify();
    }

    /// The video card model as edited: virtio while 3D is on, since 3D
    /// is virtio's alone.
    pub fn video_model(&self) -> Option<String> {
        if self.d3.accel != Accel::Basic {
            return Some("virtio".into());
        }
        self.edited.video_model()
    }

    /// Video card models to offer: the host's, in a fixed order, and the
    /// VM's own even if the host doesn't list it.
    fn video_models(&self) -> Vec<String> {
        const ORDER: [&str; 8] = [
            "virtio", "qxl", "vga", "bochs", "ramfb", "cirrus", "vmvga", "none",
        ];
        let host = &self.caps.video_models;
        let mut out: Vec<String> = ORDER
            .iter()
            .filter(|m| {
                if host.is_empty() {
                    !matches!(**m, "cirrus" | "vmvga")
                } else {
                    host.iter().any(|h| h == *m)
                }
            })
            .map(|m| (*m).to_owned())
            .collect();
        if let Some(own) = self.video_model()
            && !own.is_empty()
            && !out.contains(&own)
        {
            out.push(own);
        }
        out
    }

    /// Sets the video card model. Any model but virtio turns 3D off.
    pub fn set_video_model(&mut self, model: &str, cx: &mut Context<Self>) {
        if model != "virtio" && self.d3.accel != Accel::Basic {
            self.d3.accel = Accel::Basic;
            self.d3.render_node = None;
            self.spice_gl = false;
        }
        self.edited.set_video_model(model);
        cx.notify();
    }

    /// The display protocol and video card choices.
    fn display_device_box(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let protocol = self.edited.display_protocol().unwrap_or_default();
        let video = self.video_model().unwrap_or_default();
        let bhyve = self.caps.driver == vo_core::connection::Driver::Bhyve;
        let missing: Vec<&str> = [("VNC", self.caps.vnc), ("SPICE", self.caps.spice)]
            .into_iter()
            .filter(|(_, has)| !has)
            .map(|(n, _)| n)
            .collect();
        let video_note = (video == "none").then(|| {
            if self.edited.serial_port().is_some() {
                "No video card: the VM has no screen, and its console is the serial console."
            } else {
                "No video card: the VM has no screen, and with no serial port it has no console at all."
            }
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.untinted_chips(
                "settings-protocol",
                "Display protocol",
                vec![
                    ("vnc".to_owned(), "VNC".to_owned(), self.caps.vnc),
                    ("spice".to_owned(), "SPICE".to_owned(), self.caps.spice),
                ],
                &protocol,
                |this, k, cx| this.set_display_protocol(&k, cx),
                cx,
            ))
            .when(!missing.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .child(format!(
                            "This host has no {} display.",
                            missing.join(" or ")
                        )),
                )
            })
            .child(
                self.untinted_chips(
                    "settings-video",
                    "Video card",
                    self.video_models()
                        .into_iter()
                        .map(|m| {
                            let name = video_model_name(&m);
                            (m, name, !bhyve)
                        })
                        .collect(),
                    &video,
                    |this, m, cx| {
                        if this.caps.driver != vo_core::connection::Driver::Bhyve {
                            this.set_video_model(&m, cx)
                        }
                    },
                    cx,
                ),
            )
            .when(bhyve, |d| {
                d.child(
                    div()
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .child("bhyve has one video card, its UEFI framebuffer."),
                )
            })
            .when_some(video_note, |d, note| {
                d.child(
                    div()
                        .id("settings-no-video-note")
                        .debug_selector(|| "settings-no-video-note".into())
                        .text_size(text_xs())
                        .text_color(t.warn_text)
                        .child(note),
                )
            })
            .into_any_element()
    }

    /// SPICE OpenGL as edited.
    pub fn spice_gl(&self) -> bool {
        self.spice_gl
    }

    /// Why SPICE OpenGL can't be switched on, if it can't.
    fn spice_gl_unavailable(&self) -> Option<&'static str> {
        if self.d3.accel == Accel::Basic {
            Some("Needs 3D acceleration.")
        } else if !self.edited.displays().iter().any(|k| k == "spice") {
            Some("Needs a SPICE display; this VM has none.")
        } else if self.resources.remote {
            Some(
                "Only for VMs on this computer: GPU buffers can't cross the network, so \
                 3D is rendered off-screen.",
            )
        } else {
            None
        }
    }

    /// Ticks SPICE OpenGL, where it can be.
    pub fn set_spice_gl(&mut self, on: bool, cx: &mut Context<Self>) {
        self.spice_gl = on && self.spice_gl_unavailable().is_none();
        cx.notify();
    }

    /// The SPICE OpenGL switch, under the 3D choices.
    fn spice_gl_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let why_not = self.spice_gl_unavailable();
        let can = why_not.is_none();
        let on = self.spice_gl;
        div()
            .id("settings-spice-gl")
            .group(crate::widgets::CHOICE)
            .debug_selector(|| "settings-spice-gl".into())
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(t.border_strong)
            .when(can, |d| d.cursor_pointer())
            .when(!can, |d| d.opacity(0.5))
            .child(checkbox(&t, on))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Draw 3D with SPICE OpenGL"),
                    )
                    .child(div().text_size(text_xs()).text_color(t.text_muted).child(
                        why_not.unwrap_or(
                            "SPICE hands the console the GPU's own frames. Off, 3D is \
                             rendered off-screen and copied out, as for a VM on another \
                             computer. Takes effect the next time the VM powers on.",
                        ),
                    )),
            )
            .when(can, |d| {
                d.tab_ring().on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_spice_gl(!on, cx)),
                )
            })
    }

    /// Renders on `node`, unless its GPU is passed through to the VM.
    pub fn set_render_node(&mut self, node: &str, cx: &mut Context<Self>) {
        let passed = self.edited.pci_hostdevs();
        let taken = self.host_gpus().iter().any(|g| {
            g.device.render_node.as_deref() == Some(node) && passed.contains(&g.device.address)
        });
        if taken || self.d3.accel == Accel::Basic {
            return;
        }
        self.d3.render_node = Some(node.to_owned());
        cx.notify();
    }

    /// Passes the card at `address` through with its other functions, or
    /// gives it back to the host. An address that isn't a host GPU is
    /// toggled on its own.
    fn integration_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use vo_model::Extra;
        let t = self.theme;
        let about = |e: Extra| match e {
            Extra::Tablet => (
                "tablet",
                "USB tablet",
                "An absolute pointer: the guest's cursor lands where yours is. Without it the pointer drifts.",
            ),
            Extra::GuestAgent => (
                "guest-agent",
                "QEMU guest agent channel",
                "Lets the host shut the guest down cleanly and read its IP addresses (qemu-guest-agent in the guest).",
            ),
            Extra::SpiceAgent => (
                "spice-agent",
                "SPICE agent channel",
                "Clipboard sharing and resizing with a SPICE display (spice-vdagent in the guest).",
            ),
            Extra::Rng => (
                "rng",
                "Random number generator",
                "Host entropy, so the guest doesn't stall waiting for randomness at boot.",
            ),
            Extra::Sound => (
                "sound",
                "Sound card",
                "Intel HD Audio, played through the display.",
            ),
        };
        div()
            .id("settings-integration-page")
            .size_full()
            .overflow_y_scrollbar()
            // Room for the tints, which reach past the rows' sides.
            .when(self.shows_tints(), |d| d.px(px(10.)))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(page_title("Guest integration"))
            .children(Extra::ALL.into_iter().map(|e| {
                let (slug, title, detail) = about(e);
                let tint = format!("settings-extra-{slug}");
                let on = self.edited.has_extra(e);
                let id = format!("settings-extra-{slug}");
                let sel = id.clone();
                let row = div()
                    .id(SharedString::from(id))
                    .group(crate::widgets::CHOICE)
                    .cursor_pointer()
                    .debug_selector(move || sel.clone())
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(9.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border_strong)
                    .cursor_pointer()
                    .child(checkbox(&t, on))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(
                                div()
                                    .text_size(text_xs())
                                    .text_color(t.text_muted)
                                    .child(detail),
                            ),
                    )
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let on = this.edited.has_extra(e);
                        this.edited.set_extra(e, !on);
                        cx.notify();
                    }));
                self.card_tint(tint, row)
            }))
            .child(self.card_tint("clipboard", self.clipboard_row(cx)))
    }

    /// VMware's "Enable copy and paste" (Options > Guest Isolation): on a
    /// SPICE display, `<clipboard copypaste='no'/>` when it's off.
    fn clipboard_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let can = self.edited.can_share_clipboard();
        let on = can && self.edited.clipboard_shared();
        let detail = if can {
            "Copy and paste between this computer and the guest (with the SPICE agent channel and spice-vdagent in the guest). Off, nothing crosses either way: at once in this console, and from the next power on in any other SPICE viewer."
        } else {
            "Only a SPICE display shares the clipboard, and this VM has none."
        };
        div()
            .id("settings-clipboard")
            .group(crate::widgets::CHOICE)
            .debug_selector(|| "settings-clipboard".into())
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(t.border_strong)
            .when(can, |d| d.cursor_pointer())
            .when(!can, |d| d.opacity(0.5))
            .child(checkbox(&t, on))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Share the clipboard"),
                    )
                    .child(
                        div()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(detail),
                    ),
            )
            .when(can, |d| {
                d.tab_ring()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let on = this.edited.clipboard_shared();
                        this.edited.set_clipboard_shared(!on);
                        cx.notify();
                    }))
            })
    }

    /// Ticks `id` in or out of the boot order, or moves it by `step`
    /// among the ticked ones.
    fn change_boot(&mut self, id: &str, toggle: bool, step: i32, cx: &mut Context<Self>) {
        let mut order: Vec<String> = self
            .edited
            .boot_order()
            .into_iter()
            .filter(|b| b.enabled)
            .map(|b| b.id)
            .collect();
        let at = order.iter().position(|x| x == id);
        match (toggle, at) {
            (true, Some(i)) => {
                order.remove(i);
            }
            (true, None) => order.push(id.to_owned()),
            (false, Some(i)) => {
                let j = i as i32 + step;
                if j < 0 || j as usize >= order.len() {
                    return;
                }
                order.swap(i, j as usize);
            }
            (false, None) => return,
        }
        self.edited.set_boot_order(&order);
        cx.notify();
    }

    fn boot_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let order = self.edited.boot_order();
        let on = order.iter().filter(|b| b.enabled).count();
        let menu = self.edited.boot_menu();
        let arrow = |id: String, glyph: &'static str, enabled: bool| {
            let sel = id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .w(px(28.))
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .border_1()
                .border_color(t.border_strong)
                .when(!enabled, |d| d.opacity(0.35))
                .when(enabled, |d| d.hover(|d| d.bg(t.border)))
                .child(glyph)
        };
        div()
            .id("settings-boot-page")
            .size_full()
            .overflow_y_scrollbar()
            // Room for the tints, which reach past the rows' sides.
            .when(self.shows_tints(), |d| d.px(px(10.)))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(page_title("Boot order"))
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child("The VM tries the ticked devices from the top down."),
            )
            .child(div().child(div().flex().flex_col().gap(px(10.)).children(order.into_iter().enumerate().map(|(i, b)| {
                let id = b.id.clone();
                let row = format!("boot-{id}");
                let sel = row.clone();
                let (up, down) = (id.clone(), id.clone());
                let toggle = id.clone();
                self.card_tint("boot-order", div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border_strong)
                    .child(
                        div()
                            .id(SharedString::from(row))
                            .group(crate::widgets::CHOICE)
                            .cursor_pointer()
                            .debug_selector(move || sel.clone())
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .child(checkbox(&t, b.enabled))
                            .child(b.label)
                            .tab_ring().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.change_boot(&toggle, true, 0, cx)
                            })),
                    )
                    .when(b.enabled, |d| {
                        d.child(
                            arrow(format!("boot-up-{id}"), "↑", i > 0).tab_ring().on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.change_boot(&up, false, -1, cx)
                                },
                            )),
                        )
                        .child(
                            arrow(format!("boot-down-{id}"), "↓", i + 1 < on).tab_ring().on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.change_boot(&down, false, 1, cx)
                                }),
                            ),
                        )
                    }))
            }))))
            .child(self.auto_tint("boot-menu",
                div()
                    .id("boot-menu")
                    .group(crate::widgets::CHOICE)
                    .cursor_pointer()
                    .debug_selector(|| "boot-menu".into())
                    .mt(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .child(checkbox(&t, menu))
                    .child(
                        div()
                            .child("Show the boot menu at start")
                            .child(
                                div()
                                    .text_size(text_xs())
                                    .text_color(t.text_muted)
                                    .child("Press Esc or F12 in the first 3 seconds to pick a device for one boot."),
                            ),
                    )
                    .tab_ring().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.edited.set_boot_menu(!menu);
                        cx.notify();
                    })),
            ))
    }

    /// The Memory page's "Shared memory" box is ticked.
    pub fn shared_memory_ticked(&self) -> bool {
        self.edited.shared_memory()
    }

    /// What needs the guest's memory shared, if anything: it's held on
    /// while that's there.
    fn shared_memory_needed_by(&self) -> Option<&'static str> {
        if self.d3.accel == vo_model::Accel::Venus {
            Some("Venus 3D acceleration needs it, so it stays on while that's chosen.")
        } else if self.edited.needs_shared_memory() {
            Some("This VM's virtiofs folders need it, so it stays on while they're shared.")
        } else {
            None
        }
    }

    /// Ticks or unticks "Shared memory", unless something needs it.
    pub fn toggle_shared_memory(&mut self, cx: &mut Context<Self>) {
        let on = self.edited.shared_memory();
        if on && self.shared_memory_needed_by().is_some() {
            return;
        }
        self.edited.set_shared_memory(!on);
        cx.notify();
    }

    /// Something is typed in the Shared folders page's boxes for a new
    /// folder.
    fn folder_typed(&self) -> bool {
        !self.new_folder.trim().is_empty() || !self.new_folder_name.trim().is_empty()
    }

    /// Why OK stopped on the Shared folders page, while it still holds.
    pub fn folder_not_added_text(&self) -> Option<&'static str> {
        if !self.folder_not_added || !self.folder_typed() {
            None
        } else if !self.new_folder.trim().is_empty() && !self.new_folder.trim().starts_with('/') {
            Some(
                "This folder hasn't been added. It needs its full path on the host, starting \
                 with /, before Add can share it. Or clear the boxes to leave it out.",
            )
        } else if self.new_folder.trim().is_empty() {
            Some(
                "No folder has been added under this name. Type the folder on the host and click \
                 Add, or clear the name.",
            )
        } else {
            Some(
                "This folder hasn't been added yet. Click Add to share it, or clear the boxes \
                 to leave it out.",
            )
        }
    }

    /// What the Shared folders page's path field holds.
    pub fn set_new_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        self.new_folder = path.to_owned();
        self.folder_not_added &= self.folder_typed();
        self.forget_field("folder-new");
        cx.notify();
    }

    /// What the Shared folders page's name field holds: the name the guest
    /// mounts the next folder by, or blank for the folder's own name.
    pub fn set_new_folder_name(&mut self, name: &str, cx: &mut Context<Self>) {
        self.new_folder_name = name.to_owned();
        self.folder_problem = None;
        self.folder_not_added &= self.folder_typed();
        self.forget_field("folder-new-name");
        cx.notify();
    }

    /// Starts renaming the folder mounted as `tag`, on its row.
    pub fn start_renaming_folder(&mut self, tag: &str, cx: &mut Context<Self>) {
        self.renaming_folder = Some((tag.to_owned(), tag.to_owned()));
        self.folder_problem = None;
        self.forget_field(&format!("folder-rename-{tag}"));
        cx.notify();
    }

    /// What the name field of the folder being renamed holds.
    pub fn set_folder_rename(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some((old, text)) = &mut self.renaming_folder {
            *text = name.to_owned();
            let key = format!("folder-rename-{old}");
            self.forget_field(&key);
        }
        self.folder_problem = None;
        cx.notify();
    }

    /// Gives the folder being renamed its new name, or says why it can't.
    pub fn finish_renaming_folder(&mut self, cx: &mut Context<Self>) {
        let Some((old, text)) = self.renaming_folder.clone() else {
            return;
        };
        let new = text.trim();
        let driver = self
            .edited
            .shared_folders()
            .into_iter()
            .find(|f| f.tag == old)
            .map(|f| f.driver);
        let Some(driver) = driver else {
            self.renaming_folder = None;
            cx.notify();
            return;
        };
        match self.edited.folder_tag_problem(new, driver, Some(&old)) {
            Some(problem) => self.folder_problem = Some(problem),
            None => {
                self.edited.rename_shared_folder(&old, new);
                self.renaming_folder = None;
                self.folder_problem = None;
            }
        }
        cx.notify();
    }

    /// How the next folder added on the Shared folders page is shared.
    pub fn set_new_folder_driver(
        &mut self,
        driver: vo_model::FolderDriver,
        cx: &mut Context<Self>,
    ) {
        if folder_drivers(&self.caps).contains(&driver) {
            self.new_folder_driver = driver;
            cx.notify();
        }
    }

    /// Shares the typed folder, named after itself (made unique).
    pub fn add_new_folder(&mut self, cx: &mut Context<Self>) {
        let path = self.new_folder.trim().trim_end_matches('/').to_owned();
        if !path.starts_with('/') {
            return;
        }
        let name = self.new_folder_name.trim().to_owned();
        if !name.is_empty() {
            if let Some(problem) =
                self.edited
                    .folder_tag_problem(&name, self.new_folder_driver, None)
            {
                self.folder_problem = Some(problem);
                cx.notify();
                return;
            }
            self.edited
                .add_shared_folder(&path, &name, self.new_folder_driver);
            self.new_folder.clear();
            self.folder_not_added = false;
            self.new_folder_name.clear();
            self.folder_problem = None;
            self.forget_field("folder-new");
            self.forget_field("folder-new-name");
            cx.notify();
            return;
        }
        let base = vo_model::folder_tag(&path);
        let taken: Vec<String> = self
            .edited
            .shared_folders()
            .into_iter()
            .map(|f| f.tag)
            .collect();
        let tag = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}{n}")))
            .find(|t| !taken.contains(t))
            .expect("a free tag");
        self.edited
            .add_shared_folder(&path, &tag, self.new_folder_driver);
        self.new_folder.clear();
        self.folder_not_added = false;
        self.folder_problem = None;
        // The field empties: remake it.
        self.forget_field("folder-new");
        cx.notify();
    }

    fn folders_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let folders = self.edited.shared_folders();
        let initial = self.new_folder.clone();
        let input = self.text_field(
            "folder-new".into(),
            &initial,
            "/path/on/the/host",
            |this, text, cx| {
                this.new_folder = text;
                this.folder_not_added &= this.folder_typed();
                cx.notify();
            },
            window,
            cx,
        );
        let initial = self.new_folder_name.clone();
        let name_input = self.text_field(
            "folder-new-name".into(),
            &initial,
            "name in the guest",
            |this, text, cx| {
                this.new_folder_name = text;
                this.folder_problem = None;
                this.folder_not_added &= this.folder_typed();
                cx.notify();
            },
            window,
            cx,
        );
        let rename_input = self.renaming_folder.clone().map(|(old, text)| {
            let input = self.text_field(
                format!("folder-rename-{old}"),
                &text,
                "",
                |this, text, cx| {
                    if let Some((_, t)) = &mut this.renaming_folder {
                        *t = text;
                    }
                    this.folder_problem = None;
                    cx.notify();
                },
                window,
                cx,
            );
            (old, input)
        });
        let problem = self.folder_problem.clone();
        let can_add = self.new_folder.trim().starts_with('/');
        let drivers = folder_drivers(&self.caps);
        let bhyve = !drivers.contains(&vo_model::FolderDriver::Virtiofs);
        let driver = self.new_folder_driver;
        div()
            .id("settings-folders-page")
            .size_full()
            .overflow_y_scrollbar()
            // Room for the tints, which reach past the rows' sides.
            .when(self.shows_tints(), |d| d.px(px(10.)))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("Shared folders"))
            .child(
                div()
                    .text_color(t.text_muted)
                    .line_height(px(19.))
                    .child(if bhyve {
                        "Folders on the host the guest can mount, over 9p (bhyve's \
                         virtio-9p). In a FreeBSD guest: mount -t p9fs <tag> /mnt/<tag>; \
                         in Linux: mount -t 9p -o trans=virtio <tag> /mnt/<tag>."
                    } else {
                        "Folders on the host the guest can mount. virtiofs is the fast one \
                         (the host needs virtiofsd; Windows guests need the VirtIO-FS \
                         service from virtio-win). 9p needs nothing on the host and suits \
                         older or non-Linux guests, but is slower."
                    }),
            )
            .children(self.folders_shared_memory_note())
            .when(!bhyve, |d| {
                d.child(self.chips(
                    "folder-driver",
                    "Share new folders over",
                    drivers.into_iter().map(|v| (v, v.to_string())).collect(),
                    &driver,
                    |this, v, cx| this.set_new_folder_driver(v, cx),
                    cx,
                ))
            })
            .children(folders.into_iter().map(|f| {
                let id = format!("folder-remove-{}", f.tag);
                let sel = id.clone();
                let rename_id = format!("folder-rename-{}", f.tag);
                let rename_sel = rename_id.clone();
                let tag = f.tag.clone();
                let renaming = rename_input
                    .as_ref()
                    .filter(|(old, _)| *old == f.tag)
                    .map(|(_, input)| input.clone());
                let editing = renaming.is_some();
                let row_problem = editing.then(|| problem.clone()).flatten();
                let name = match renaming {
                    Some(input) => div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(input_box(
                            &t,
                            "folder-rename-field",
                            input,
                        )))
                        .child(
                            button(&t, "Done")
                                .id("folder-rename-done")
                                .active(|s| s.opacity(0.75))
                                .debug_selector(|| "folder-rename-done".into())
                                .tab_ring()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.finish_renaming_folder(cx)
                                })),
                        ),
                    None => div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(f.tag.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(text_xs())
                                .text_color(t.text_muted)
                                .child(f.driver.to_string()),
                        ),
                };
                let row = div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(9.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border_strong)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(name)
                            .when_some(row_problem, |d, p| d.child(folder_problem(&t, p)))
                            .child(mono(f.source.clone()).text_color(t.text_muted))
                            .child(
                                mono(f.driver.mount_command(&f.tag))
                                    .text_size(text_xs())
                                    .text_color(t.text_muted),
                            ),
                    )
                    .when(!editing, |d| {
                        d.child(
                            button(&t, "Rename")
                                .id(SharedString::from(rename_id))
                                .active(|s| s.opacity(0.75))
                                .debug_selector(move || rename_sel.clone())
                                .tab_ring()
                                .on_click({
                                    let tag = tag.clone();
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.start_renaming_folder(&tag, cx)
                                    })
                                }),
                        )
                    })
                    .child(
                        button(&t, "Remove")
                            .id(SharedString::from(id))
                            .active(|s| s.opacity(0.75))
                            .debug_selector(move || sel.clone())
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if this
                                    .renaming_folder
                                    .as_ref()
                                    .is_some_and(|(old, _)| *old == tag)
                                {
                                    this.renaming_folder = None;
                                    this.folder_problem = None;
                                }
                                this.edited.remove_shared_folder(&tag);
                                cx.notify();
                            })),
                    );
                self.card_tint(format!("folder-{}", f.tag), row)
            }))
            .child(
                self.auto_tint(
                    "folder-new",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(input_box(&t, "folder-path", input)))
                        .child(div().w(px(190.)).flex_none().child(input_box(
                            &t,
                            "folder-name",
                            name_input,
                        )))
                        .child(
                            button(&t, "Add")
                                .when(!can_add, |d| d.opacity(0.5))
                                .id("folder-add")
                                .debug_selector(|| "folder-add".into())
                                .tab_ring()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.add_new_folder(cx)
                                })),
                        ),
                ),
            )
            .when_some(problem.filter(|_| rename_input.is_none()), |d, p| {
                d.child(folder_problem(&t, p))
            })
            .children(self.folder_not_added_text().map(|text| {
                div()
                    .debug_selector(|| "folder-not-added".into())
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .bg(t.warn_bg)
                    .border_color(t.warn_border)
                    .text_color(t.warn_text)
                    .line_height(px(19.))
                    .min_w_0()
                    .child(text)
            }))
    }

    /// While a virtiofs folder is shared: that shared memory is on for it,
    /// and when it was switched on as the dialog opened, why.
    fn folders_shared_memory_note(&self) -> Option<impl IntoElement + use<>> {
        let virtiofs = self
            .edited
            .shared_folders()
            .iter()
            .any(|f| f.driver == vo_model::FolderDriver::Virtiofs);
        if !virtiofs {
            return None;
        }
        let t = &self.theme;
        let (id, text) = if self.shared_memory_fixed {
            (
                "folders-shared-memory-fixed",
                "This VM's virtiofs folders need shared memory, which was off, so they \
                 couldn't start. It's switched on (Memory page) and saved when you click OK.",
            )
        } else {
            (
                "folders-shared-memory",
                "Shared memory is on: virtiofs needs it. It goes off again when the last \
                 virtiofs folder is removed (Memory page).",
            )
        };
        Some(
            div()
                .debug_selector(move || id.into())
                .px(px(16.))
                .py(px(10.))
                .rounded(px(10.))
                .bg(t.info_bg)
                .border_1()
                .border_color(t.info_border)
                .text_color(t.info_text)
                .line_height(px(19.))
                .min_w_0()
                .child(text),
        )
    }

    /// Passes host USB device `vendor:product` through, or stops.
    pub fn toggle_usb(&mut self, vendor: u16, product: u16, cx: &mut Context<Self>) {
        if self.edited.usb_hostdevs().contains(&(vendor, product)) {
            self.edited.remove_usb_hostdev(vendor, product);
        } else {
            self.edited.add_usb_hostdev(vendor, product);
        }
        cx.notify();
    }

    fn name_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let problem = self.name_problem();
        let field = if self.can_rename {
            let initial = self.name.clone();
            let input = self.text_field(
                "vm-name".into(),
                &initial,
                "Name",
                |this, text, cx| {
                    this.name = text;
                    cx.notify();
                },
                window,
                cx,
            );
            self.field("vm-name", "Name", input).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .id("vm-name")
                        .debug_selector(|| "vm-name".into())
                        .opacity(0.5)
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .w(px(170.))
                                .flex_none()
                                .text_color(t.text_muted)
                                .child("Name"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(32.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .rounded(px(6.))
                                .bg(t.bg_sunken)
                                .border_1()
                                .border_color(t.border_strong)
                                .child(div().truncate().child(self.domain.name().to_owned())),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "vm-name-running".into())
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .child("The VM can be renamed once it is powered off."),
                )
                .into_any_element()
        };
        div()
            .id("settings-name-page")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(page_title("Name"))
            .child(field)
            .when_some(problem, |d, p| {
                d.child(
                    div()
                        .id("vm-name-problem")
                        .debug_selector(|| "vm-name-problem".into())
                        .min_w_0()
                        .text_size(text_xs())
                        .text_color(t.fail)
                        .child(p),
                )
            })
    }

    fn serial_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use vo_model::SerialPort;
        let t = self.theme;
        let port = self.edited.serial_port();
        // bhyve's ports are nmdm devices with names of their own: one can
        // be changed but not made here.
        let can_add = self.caps.driver != vo_core::connection::Driver::Bhyve;
        div()
            .id("settings-serial-page")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(page_title("Serial console"))
            .child(self.card_tint("serial-enabled",
                div()
                    .id("serial-enabled")
                    .group(crate::widgets::CHOICE)
                    .debug_selector(|| "serial-enabled".into())
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(9.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border_strong)
                    .when(!can_add && port.is_none(), |d| d.opacity(0.5))
                    .child(checkbox(&t, port.is_some()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Serial console"),
                            )
                            .child(
                                div()
                                    .text_size(text_xs())
                                    .text_color(t.text_muted)
                                    .child(if can_add || port.is_some() {
                                        "A serial port you can open from View > Serial Console while the VM runs."
                                    } else {
                                        "bhyve's serial ports are nmdm devices: add one in the XML editor."
                                    }),
                            ),
                    )
                    .tab_ring().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        match this.edited.serial_port() {
                            Some(_) => this.edited.set_serial_port(None),
                            None if can_add => {
                                let port = if this.edited.is_aarch64() {
                                    SerialPort::System
                                } else {
                                    SerialPort::Isa
                                };
                                this.edited.set_serial_port(Some(port))
                            }
                            None => {}
                        }
                        cx.notify();
                    })),
            ))
            .when_some(port.filter(|_| can_add), |d, port| {
                d.child(self.chips(
                    "serial-type",
                    "Port",
                    if self.edited.is_aarch64() {
                        SerialPort::AARCH64
                    } else {
                        SerialPort::ALL
                    }
                    .into_iter()
                    .map(|p| match p {
                        SerialPort::System => (p, p.label().to_owned()),
                        _ => (p, format!("{p:?}").to_uppercase()),
                    })
                        .collect(),
                    &port,
                    |this, p, cx| {
                        this.edited.set_serial_port(Some(p));
                        cx.notify();
                    },
                    cx,
                ))
            })
    }

    fn usb_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let passed = self.edited.usb_hostdevs();
        // Plugged-in devices, then passed-through ones that aren't.
        let mut rows: Vec<(u16, u16, String, String, bool)> = self
            .resources
            .usb
            .iter()
            .map(|d| {
                (
                    d.vendor_id,
                    d.product_id,
                    d.label(),
                    format!(
                        "{:04x}:{:04x} · bus {} device {}",
                        d.vendor_id, d.product_id, d.bus, d.device
                    ),
                    passed.contains(&(d.vendor_id, d.product_id)),
                )
            })
            .collect();
        for &(v, p) in &passed {
            if !rows.iter().any(|r| (r.0, r.1) == (v, p)) {
                rows.push((
                    v,
                    p,
                    format!("USB device {v:04x}:{p:04x}"),
                    "Not plugged in now".into(),
                    true,
                ));
            }
        }
        let list: gpui::AnyElement = if rows.is_empty() {
            div()
                .text_color(t.text_muted)
                .child("No USB devices found on this host.")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(rows.into_iter().map(|(v, p, title, detail, on)| {
                    let id = format!("settings-usb-{v:04x}-{p:04x}");
                    let sel = id.clone();
                    let tint = id.clone();
                    let row = div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(9.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(t.border_strong)
                        .id(SharedString::from(id))
                        .group(crate::widgets::CHOICE)
                        .cursor_pointer()
                        .debug_selector(move || sel.clone())
                        .cursor_pointer()
                        .child(checkbox(&t, on))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                                .child(mono(detail).text_color(t.text_muted)),
                        )
                        .child(
                            div()
                                .text_size(text_xs())
                                .text_color(t.text_muted)
                                .child(if on { "passed through" } else { "" }),
                        )
                        .tab_ring()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_usb(v, p, cx)
                        }));
                    self.card_tint(tint, row)
                }))
                .into_any_element()
        };
        div()
            .id("settings-usb-page")
            .size_full()
            .overflow_y_scrollbar()
            // Room for the tints, which reach past the rows' sides.
            .when(self.shows_tints(), |d| d.px(px(10.)))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("USB devices"))
            .child(div().text_color(t.text_muted).line_height(px(19.)).child(
                "A device passed through is the guest's while the VM runs, \
                         found by its vendor and product wherever it's plugged in.",
            ))
            .child(list)
            .children(self.change_note(
                self.edited.usb_hostdevs() != self.domain.usb_hostdevs(),
                true,
            ))
    }

    pub fn toggle_passthrough(&mut self, address: &str, cx: &mut Context<Self>) {
        let passed = self.edited.pci_hostdevs();
        let addresses = self
            .host_gpus()
            .iter()
            .find(|g| g.device.address == address)
            .map(passthrough_addresses)
            .unwrap_or_else(|| vec![address.to_owned()]);
        if passed.iter().any(|p| p == address) {
            for a in &addresses {
                self.edited.remove_pci_hostdev(a);
            }
        } else {
            for a in &addresses {
                let _ = self.edited.add_pci_hostdev(a);
            }
            // Rendering moves off a card the VM now takes.
            let node_taken = self.host_gpus().iter().any(|g| {
                addresses.contains(&g.device.address)
                    && g.device.render_node.is_some()
                    && g.device.render_node == self.d3.render_node
            });
            if self.d3.accel != Accel::Basic && node_taken {
                self.d3.render_node =
                    pick_render_node(&self.host_gpus(), &self.edited.pci_hostdevs());
            }
        }
        cx.notify();
    }

    /// The readiness checklist for the page: rendering, then each card
    /// passed through.
    pub fn gpu_checks(&self) -> Vec<Check> {
        let gpus = self.host_gpus();
        let passed = self.edited.pci_hostdevs();
        let d3 = self.d3.clone();
        let mut out = Vec::new();
        if !gpus.is_empty() {
            out.extend(render_checks(
                d3.accel,
                d3.render_node.as_deref(),
                &gpus,
                &passed,
            ));
        }
        out.extend(vo_core::gpu::display_device_checks(
            d3.accel,
            self.resources.qemu_3d.as_ref(),
        ));
        if d3.accel == Accel::Venus {
            out.extend(vo_core::gpu::venus_checks(
                self.resources.hypervisor_version,
                self.resources.vulkan.as_deref(),
            ));
        }
        for g in gpus.iter().filter(|g| passed.contains(&g.device.address)) {
            for c in passthrough_checks(g, &self.resources.pci) {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        out
    }

    fn display_tag(&self) -> String {
        let accel = match self.d3.accel {
            Accel::Basic => "Basic 2D",
            Accel::Virgl => "virgl",
            Accel::Venus => "Venus",
        };
        match (self.edited.pci_hostdevs().is_empty(), self.d3.accel) {
            (true, _) => accel.to_owned(),
            (false, Accel::Basic) => "PCI passthrough".to_owned(),
            (false, _) => format!("{accel} + passthrough"),
        }
    }

    fn display_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let device_box = self.display_device_box(cx);
        let d3 = self.d3.clone();
        let passed = self.edited.pci_hostdevs();
        let host = self.host_gpus();
        let label = |text: &'static str| {
            div()
                .text_size(text_xs())
                .text_color(t.text_muted)
                .child(text)
        };
        let accel_row = |id: &'static str, text: &'static str, hint: &'static str, a: Accel| {
            div()
                .id(id)
                .group(crate::widgets::CHOICE)
                .cursor_pointer()
                .debug_selector(move || id.to_owned())
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(30.))
                .cursor_pointer()
                .child(radio(&t, d3.accel == a))
                .child(div().child(text))
                .child(
                    div()
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .child(hint),
                )
                .tab_ring()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_accel(a, cx)))
        };
        let tinted = self.shows_tints();
        let card = |selected: bool, dim: bool| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(9.))
                .rounded(px(8.))
                .border_1()
                .border_color(if selected { t.accent } else { t.border_strong })
                // Tinted, the accent border alone marks the pick, over the tint.
                .when(selected && !tinted, |d| d.bg(t.info_bg))
                .when(dim, |d| d.opacity(0.55))
        };
        let short = |a: &str| a.strip_prefix("0000:").unwrap_or(a).to_owned();

        let render: gpui::AnyElement = if d3.accel == Accel::Basic {
            div().into_any_element()
        } else if host.iter().all(|g| g.device.render_node.is_none()) {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(label("Render on host GPU"))
                .child(div().text_color(t.text_muted).child(match &d3.render_node {
                    Some(n) => format!("{n} (virt-oxide couldn't list this host's GPUs)"),
                    None => "libvirt picks a render node.".to_owned(),
                }))
                .into_any_element()
        } else {
            let auto = pick_render_node(&host, &passed);
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(label("Render on host GPU"))
                .children(host.iter().filter_map(|g| {
                    let node = g.device.render_node.clone()?;
                    let taken = passed.contains(&g.device.address);
                    let selected = !taken && d3.render_node.as_deref() == Some(node.as_str());
                    let id = format!("settings-render-{}", g.device.address);
                    let sel = id.clone();
                    let detail = [
                        Some(node.clone()),
                        g.device.driver.clone(),
                        Some(g.device.address.clone()),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                    let note = if taken {
                        "passed through below"
                    } else if auto.as_deref() == Some(node.as_str()) {
                        "auto-picked"
                    } else {
                        ""
                    };
                    let pick = node.clone();
                    Some(
                        self.card_tint(
                            "settings-render",
                            card(selected, taken)
                                .id(SharedString::from(id))
                                .group(crate::widgets::CHOICE)
                                .cursor_pointer()
                                .debug_selector(move || sel.clone())
                                .when(!taken, |d| d.cursor_pointer())
                                .child(radio(&t, selected))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(
                                            format!(
                                                "{}{}",
                                                gpu_name(&g.device),
                                                if g.integrated { " (iGPU)" } else { "" }
                                            ),
                                        ))
                                        .child(mono(detail).text_color(t.text_muted)),
                                )
                                .child(
                                    div()
                                        .text_size(text_xs())
                                        .text_color(t.text_muted)
                                        .child(note),
                                )
                                .tab_ring()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.set_render_node(&pick, cx)
                                })),
                        ),
                    )
                }))
                .into_any_element()
        };

        // Host GPUs, then hostdevs that aren't one (or every hostdev when
        // the host's devices are unknown).
        let mut pci_rows: Vec<(String, String, String, bool)> = host
            .iter()
            .map(|g| {
                let mut title = gpu_name(&g.device);
                if g.integrated {
                    title.push_str(" (iGPU)");
                }
                match g.functions.len() {
                    0 => {}
                    1 if g.functions[0].class >> 8 == 0x0403 => title.push_str(" + HDMI audio"),
                    n => title.push_str(&format!(" + {n} more functions")),
                }
                let addrs: Vec<String> =
                    passthrough_addresses(g).iter().map(|a| short(a)).collect();
                let detail = match g.device.iommu_group {
                    Some(n) => format!("IOMMU group {n} · {}", addrs.join(", ")),
                    None => addrs.join(", "),
                };
                (
                    g.device.address.clone(),
                    title,
                    detail,
                    passed.contains(&g.device.address),
                )
            })
            .collect();
        let covered: Vec<String> = host.iter().flat_map(passthrough_addresses).collect();
        pci_rows.extend(
            passed
                .iter()
                .filter(|a| !covered.contains(a))
                .map(|a| (a.clone(), "PCI device".to_owned(), a.clone(), true)),
        );
        let pci: gpui::AnyElement = if pci_rows.is_empty() {
            div()
                .text_color(t.text_muted)
                .child("No GPUs found on this host.")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(pci_rows.into_iter().map(|(address, title, detail, on)| {
                    let id = format!("settings-pci-{address}");
                    let sel = id.clone();
                    self.card_tint(
                        "settings-pci",
                        card(false, false)
                            .id(SharedString::from(id))
                            .group(crate::widgets::CHOICE)
                            .cursor_pointer()
                            .debug_selector(move || sel.clone())
                            .cursor_pointer()
                            .child(checkbox(&t, on))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                                    .child(mono(detail).text_color(t.text_muted)),
                            )
                            .child(
                                div()
                                    .text_size(text_xs())
                                    .text_color(t.text_muted)
                                    .child(if on { "passed through" } else { "" }),
                            )
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.toggle_passthrough(&address, cx)
                            })),
                    )
                }))
                .into_any_element()
        };

        let checks = self.gpu_checks();
        div()
            .id("settings-display-page")
            .size_full()
            .overflow_y_scrollbar()
            // Room for the tints, which reach past the rows' sides.
            .when(self.shows_tints(), |d| d.px(px(10.)))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("Display and GPU"))
            // One tint for the display protocol and video card together.
            .child(self.auto_tint("display-device", device_box))
            .child(
                self.auto_tint(
                    "settings-accel",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(label("Virtual display (shown in the console tab)"))
                        .child(accel_row(
                            "settings-accel-basic",
                            "Basic 2D",
                            "",
                            Accel::Basic,
                        ))
                        .child(accel_row(
                            "settings-accel-virgl",
                            "Accelerate 3D graphics (virgl, OpenGL)",
                            "",
                            Accel::Virgl,
                        ))
                        .child(accel_row(
                            "settings-accel-venus",
                            "Accelerate 3D graphics (Venus, Vulkan)",
                            "· needs QEMU 9.2+ and host Vulkan",
                            Accel::Venus,
                        )),
                ),
            )
            .when(d3.accel == Accel::Venus, |d| {
                d.child(crate::widgets::venus_security_notice(&t, "settings"))
            })
            .child(div().child(render))
            .when(d3.accel != Accel::Basic, |d| {
                d.child(self.card_tint("spice-gl", self.spice_gl_box(cx)))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(label("PCI passthrough"))
                    .child(pci),
            )
            .when(!checks.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(t.border_strong)
                        .bg(t.panel)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pb(px(4.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Host checks"))
                                .when(d3.accel != Accel::Basic, |d| {
                                    d.child(
                                        crate::widgets::button(&t, "Set Up 3D on Host…")
                                            .id("settings-setup-3d")
                                            .debug_selector(|| "settings-setup-3d".into())
                                            .active(|s| s.opacity(0.75))
                                            .tab_ring()
                                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                                cx.emit(SettingsEvent::Setup3d)
                                            })),
                                    )
                                }),
                        )
                        .children(checks.into_iter().map(|c| {
                            let (mark, color) = match c.level {
                                Level::Note => ("i", t.text_muted),
                                Level::Ok => ("✓", t.ok),
                                Level::Warn => ("!", t.paused),
                                Level::Fail => ("✕", t.fail),
                            };
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(div().w(px(12.)).flex_none().text_color(color).child(mark))
                                .child(div().flex_1().text_color(t.text_body).child(c.text))
                        })),
                )
            })
    }

    fn firmware_tag(&self) -> String {
        let current = self.domain.firmware();
        if current == self.selected {
            current.to_string()
        } else {
            format!("{} → {}", short(current), short(self.selected))
        }
    }

    fn preview(&self) -> Option<impl IntoElement> {
        let t = &self.theme;
        match &self.plan {
            Ok(plan) if plan.is_empty() => None,
            Err(e) => Some(
                div()
                    .p(px(14.))
                    .rounded(px(10.))
                    .bg(t.warn_bg)
                    .border_1()
                    .border_color(t.warn_border)
                    .text_color(t.warn_text)
                    .child(e.to_string())
                    .into_any_element(),
            ),
            Ok(plan) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .rounded(px(10.))
                            .bg(t.info_bg)
                            .border_1()
                            .border_color(t.info_border)
                            .child(
                                div()
                                    .pb(px(6.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.info_text)
                                    .child("virt-oxide will make these changes when you click OK"),
                            )
                            .children(plan.preview_rows().into_iter().map(|(k, v)| {
                                div()
                                    .flex()
                                    .gap(px(12.))
                                    .py(px(8.))
                                    .border_t_1()
                                    .border_color(t.border)
                                    .child(
                                        div()
                                            .w(px(110.))
                                            .flex_none()
                                            .text_size(text_xs())
                                            .text_color(t.text_muted)
                                            .child(k),
                                    )
                                    .child(mono(v).flex_1().text_color(t.text))
                            })),
                    )
                    .children(plan.warnings.iter().map(|w| {
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .rounded(px(10.))
                            .bg(t.warn_bg)
                            .border_1()
                            .border_color(t.warn_border)
                            .text_color(t.warn_text)
                            .line_height(px(19.))
                            .child(w.message())
                    }))
                    .into_any_element(),
            ),
        }
    }
}

/// How a video card model is named on the Display page.
fn video_model_name(model: &str) -> String {
    match model {
        "virtio" => "Virtio".into(),
        "qxl" => "QXL".into(),
        "vga" => "VGA".into(),
        "bochs" => "Bochs".into(),
        "ramfb" => "ramfb".into(),
        "cirrus" => "Cirrus".into(),
        "vmvga" => "VMware SVGA".into(),
        "none" => "None".into(),
        other => other.to_owned(),
    }
}

fn page_title(title: &'static str) -> impl IntoElement {
    div()
        .text_size(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

fn page_slug(p: SettingsPage) -> String {
    match p {
        SettingsPage::Name => "name".into(),
        SettingsPage::Memory => "memory".into(),
        SettingsPage::Processors => "processors".into(),
        SettingsPage::Disk(i) => format!("disk-{i}"),
        SettingsPage::Network(i) => format!("network-{i}"),
        SettingsPage::Display => "display".into(),
        SettingsPage::Usb => "usb".into(),
        SettingsPage::Serial => "serial".into(),
        SettingsPage::Folders => "folders".into(),
        SettingsPage::Integration => "integration".into(),
        SettingsPage::Boot => "boot".into(),
        SettingsPage::Firmware => "firmware".into(),
    }
}

fn disk_label(d: &vo_model::Disk) -> String {
    match d.device {
        DiskDevice::Cdrom => format!("CD/DVD ({})", d.bus),
        DiskDevice::Floppy => "Floppy".to_owned(),
        _ => format!("Hard disk ({})", d.bus),
    }
}

fn disk_value(d: &vo_model::Disk) -> String {
    d.source
        .as_deref()
        .map(|s| s.rsplit('/').next().unwrap_or(s).to_owned())
        .unwrap_or_else(|| "empty".to_owned())
}

fn short(f: Firmware) -> &'static str {
    match f {
        Firmware::Bios => "BIOS",
        Firmware::Uefi { .. } => "UEFI",
    }
}

/// The file extension and format of a new disk in a pool at `dir`: a block
/// device (ZFS, LVM) is raw, and not a file.
fn new_disk_kind(dir: &str) -> (&'static str, &'static str) {
    if vo_model::is_block_path(dir) {
        ("", "raw")
    } else {
        (".qcow2", "qcow2")
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let uefi = matches!(self.selected, Firmware::Uefi { .. });
        let secure_boot = matches!(self.selected, Firmware::Uefi { secure_boot: true });
        let title: SharedString =
            format!("Virtual Machine Settings · {}", self.domain.name()).into();

        let options = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(self.option(
                "firmware-option-uefi",
                "UEFI",
                "recommended for modern guests",
                uefi,
                Firmware::Uefi { secure_boot },
                cx,
            ))
            .child(self.option(
                "firmware-option-bios",
                "BIOS",
                match self.caps.driver {
                    Driver::Qemu if self.edited.is_aarch64() => {
                        "not on aarch64: the virt machine has no BIOS"
                    }
                    Driver::Qemu => "SeaBIOS, for old guests",
                    Driver::Bhyve => "not on bhyve: no console without UEFI",
                },
                !uefi,
                Firmware::Bios,
                cx,
            ));

        let sb_target = Firmware::Uefi {
            secure_boot: !secure_boot,
        };
        let secure_boot_row = div()
            .id("firmware-secure-boot")
            .group(crate::widgets::CHOICE)
            .cursor_pointer()
            .debug_selector(|| "firmware-secure-boot".to_owned())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(32.))
            .when(!uefi, |d| d.opacity(0.5))
            .child(checkbox(&t, secure_boot))
            .child("Enable Secure Boot")
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child("· Microsoft keys enrolled"),
            )
            .when(uefi, |d| {
                d.tab_ring().on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.select(sb_target, cx)),
                )
            });

        let page = if self.xml_mode {
            self.xml_page(window, cx)
        } else {
            match self.page {
                SettingsPage::Name => self.name_page(window, cx).into_any_element(),
                SettingsPage::Memory => self.memory_page(window, cx).into_any_element(),
                SettingsPage::Processors => self.processors_page(cx).into_any_element(),
                SettingsPage::Disk(i) => self.disk_page(i, window, cx),
                SettingsPage::Network(i) => self.network_page(i, window, cx),
                SettingsPage::Display => self.display_page(cx).into_any_element(),
                SettingsPage::Usb => self.usb_page(cx).into_any_element(),
                SettingsPage::Serial => self.serial_page(cx).into_any_element(),
                SettingsPage::Folders => self.folders_page(window, cx).into_any_element(),
                SettingsPage::Integration => self.integration_page(cx).into_any_element(),
                SettingsPage::Boot => self.boot_page(cx).into_any_element(),
                SettingsPage::Firmware => div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(page_title("Firmware"))
                    .child(self.auto_tint("firmware", options))
                    .child(self.auto_tint("secure-boot", secure_boot_row))
                    .children(self.preview())
                    .into_any_element(),
            }
        };
        div()
            .size_full()
            .when(!self.modal, |d| d.bg(t.bg_sunken).p(px(20.)))
            .font_family(UI_FONT)
            .text_size(text_sm())
            .text_color(t.text)
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.border_strong)
                    .overflow_hidden()
                    .child(
                        div()
                            .h(px(42.))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .border_b_1()
                            .border_color(t.border)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .when(self.shows_tints() && !self.xml_mode, |d| {
                                d.child(self.swap_legend())
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(self.hardware_list(cx))
                            .child(
                                div()
                                    .id("settings-page")
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .overflow_y_scrollbar()
                                    .px(px(24.))
                                    .py(px(20.))
                                    .when(self.help, |d| {
                                        let (title, text) = if self.xml_mode {
                                            XML_HELP
                                        } else {
                                            page_help(self.page)
                                        };
                                        d.child(crate::widgets::help_panel(
                                            &t,
                                            "settings-help-panel",
                                            title,
                                            text,
                                        ))
                                    })
                                    .child(page),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .px(px(16.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(t.border)
                            .child(
                                button(&t, if self.help { "Hide help" } else { "Help" })
                                    .id("settings-help")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "settings-help".into())
                                    .tab_ring()
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.help = !this.help;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                button(&t, if self.xml_mode { "Hide XML" } else { "XML" })
                                    .id("settings-xml")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "settings-xml".into())
                                    .tab_ring()
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.show_xml(!this.xml_mode, window, cx);
                                    })),
                            )
                            .child(div().flex_1())
                            .child(
                                button(&t, "Cancel")
                                    .id("settings-cancel")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "settings-cancel".into())
                                    .tab_ring()
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx)),
                                    ),
                            )
                            .child(
                                primary_button(&t, "OK")
                                    .id("settings-ok")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "settings-ok".into())
                                    .tab_ring()
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.ok(cx)),
                                    ),
                            ),
                    ),
            )
    }
}

const XML_HELP: (&str, &str) = (
    "Editing the XML",
    "This is libvirt's own definition: everything the other pages change, and \
     everything they don't show. On a drive or network adapter's page it is \
     just that device; on any other page it is the whole virtual machine.\n\n\
     Text that isn't well-formed, or isn't the same kind of device, is \
     outlined in red and OK won't save it. libvirt checks the rest when it \
     saves, and every saved definition is kept in Configuration History, so a \
     bad change can be put back.",
);

/// Help for a Settings page: a title and paragraphs, split on blank lines.
fn page_help(page: SettingsPage) -> (&'static str, &'static str) {
    match page {
        SettingsPage::Name => (
            "Name",
            "The name the VM is listed and managed by on its host. libvirt renames only a powered-off VM. Its disk images keep their file names.",
        ),
        SettingsPage::Memory => (
            "Memory",
            "How much of the host's memory the VM gets. The guest sees this as its installed RAM. Leave enough for the host and its other VMs. Less than was saved goes to a running VM at once, down from or back up to what it started with; more waits for the next time it starts.\n\nType an amount like 4 GiB, 1536 MiB or 1.5 TiB. MB, GB and TB mean the same as MiB, GiB and TiB here, as they do on a stick of RAM, and a number on its own is MiB. A VM needs at least 256 MiB; going past the host's memory gets a caution, not a refusal.",
        ),
        SettingsPage::Processors => (
            "Processors",
            "The number of virtual CPUs. More than the host has physical cores rarely helps and can slow everything down. Changes apply the next time the VM starts.\n\nUnder Advanced, split them into processors, cores per processor and threads per core, as a guest sees sockets, cores and hyperthreads. The number of processors is always their product. Changing the number keeps the layout as close as it can: threads per core stay, and the cores per processor make up the rest.",
        ),
        SettingsPage::Disk(_) => (
            "Disk",
            "A hard disk or CD/DVD drive. The bus decides how the guest sees it: virtio is fastest but Windows needs drivers, SATA works everywhere. For a CD/DVD drive you can change or eject the disc while the VM runs.\n\nA hard disk's image can be typed or picked with Browse…, from the host's storage pools (on a remote host, the host's own paths). Type says whether it is a file or a block device (a ZFS or LVM volume, a partition); Format says how it is opened, qcow2 or raw. Neither converts the image: they change how the VM opens it, so they must match what's in it. The page shows what libvirt reads in the image and won't save a format that isn't it; to really change the format, Convert in the Storage Manager makes a copy. A block device holds a raw disk, so qcow2 isn't offered for one.",
        ),
        SettingsPage::Network(_) => (
            "Network adapter",
            "Where the adapter connects. NAT shares the host's connection; a bridge puts the VM on your LAN; direct attaches to a host interface (the host can't reach the VM that way). Disconnecting is like pulling the cable, and works while the VM runs.",
        ),
        SettingsPage::Display => (
            "Display",
            "The virtual graphics card and how its picture reaches you. 3D acceleration lets the guest use the host's GPU through virtio-gpu; the checks show whether this host can do it. PCI passthrough gives the VM a whole device, such as a second GPU.",
        ),
        SettingsPage::Serial => (
            "Serial console",
            "A serial port whose output you can read and type into from View > Serial Console, even when the guest has no display or its graphics fail. Linux shows a login on it once the guest runs a getty on ttyS0 (most installer and cloud images do). ISA (COM1) suits PCs; PCI and USB are for machines without one.",
        ),
        SettingsPage::Usb => (
            "USB",
            "Host USB devices passed to the VM. A passed device is taken from the host while the VM uses it.",
        ),
        SettingsPage::Folders => (
            "Shared folders",
            "Host folders the guest can mount. virtiofs is fast but needs virtiofsd on the host and virtiofs in the guest (Linux has it built in; Windows needs the virtio-win drivers and WinFsp). 9p needs nothing on the host, works on bhyve and in older or non-Linux guests (FreeBSD, Plan 9), and is slower. A folder is mounted by its name: its own unless you type one beside the path, and Rename changes it. Each folder's row shows the command that mounts it in a Linux guest.",
        ),
        SettingsPage::Integration => (
            "Integration",
            "Devices that make the VM fit in with the host: a tablet so the pointer follows yours, the guest agent for clean shutdowns and file system freezes, the SPICE agent for clipboard sharing and resizing, entropy for the guest's random numbers, and sound. Untick Share the clipboard to keep copy and paste from crossing between the host and this VM.",
        ),
        SettingsPage::Boot => (
            "Boot order",
            "Tick the devices the VM may boot from and move them into order; the first one that boots wins. The boot menu lets you pick a device by pressing Esc while the VM starts.",
        ),
        SettingsPage::Firmware => (
            "Firmware",
            "BIOS is the older firmware that every OS knows. UEFI is needed for Secure Boot and Windows 11. Switching firmware on an installed VM can stop it booting.",
        ),
    }
}

/// How folders can be shared with a VM on the host `caps` came from, the
/// default first: bhyve has only 9p.
fn folder_drivers(caps: &FirmwareCaps) -> Vec<vo_model::FolderDriver> {
    use vo_model::FolderDriver;
    match caps.driver {
        vo_core::connection::Driver::Bhyve => vec![FolderDriver::NineP],
        vo_core::connection::Driver::Qemu => FolderDriver::ALL.to_vec(),
    }
}

/// Why a shared folder's name can't be used, under the field it was typed in.
fn folder_problem(t: &Theme, problem: String) -> impl IntoElement {
    div()
        .id("folder-name-problem")
        .debug_selector(|| "folder-name-problem".into())
        .min_w_0()
        .text_size(text_xs())
        .text_color(t.fail)
        .child(problem)
}
