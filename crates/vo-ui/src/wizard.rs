//! New Virtual Machine wizard, VMware's Typical path: where the OS comes
//! from (with libosinfo detection), name and location, disk size, then a
//! summary and Finish. Everything a step decides is a [`NewVm`]; Finish
//! emits its definition and the disk images to create.

use crate::widgets::TabStop as _;
use std::sync::Arc;
use vo_core::connection::Driver;

use gpui::{
    ClickEvent, Context, Entity, EventEmitter, FontWeight, PathPromptOptions, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::firmware::FirmwareCaps;
use vo_core::host::{HostResources, NewVolume};
use vo_core::new_vm::{DiskFormat, NewVm, StorageChoice};
use vo_core::osinfo::{OsDb, OsKind, OsProfile};
use vo_core::ova::Unpack;
use vo_core::vmx::VmxConfig;
use vo_model::NetSource;

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, checkbox, mono, primary_button, radio};

const LABEL_W: f32 = 150.;

/// libvirt's usual pool, made on a host that has none.
pub const DEFAULT_POOL: &str = "default";
pub const DEFAULT_POOL_DIR: &str = "/var/lib/libvirt/images";

/// A host the new VM can go on, with what the wizard needs to know of it.
#[derive(Debug, Clone)]
pub struct WizardHost {
    /// The host's index in the library.
    pub index: usize,
    pub label: String,
    /// Whether ISO paths are on this computer: they can be browsed for and
    /// read for detection.
    pub local: bool,
    pub caps: FirmwareCaps,
    pub resources: HostResources,
    pub vm_names: Vec<String>,
}

/// Where the guest OS comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallSource {
    /// Boot an installer ISO into a new, empty disk.
    Iso,
    /// Boot a disk image that already has the OS (qcow2, raw, vmdk, vdi…).
    DiskImage,
    /// Bring over a VMware Workstation VM (.vmx); its disks are converted.
    Vmware,
    /// An empty disk and CD drive; install whenever.
    Later,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardStep {
    Install,
    Name,
    Disk,
    Network,
    Ready,
}

const STEPS: [(WizardStep, &str); 5] = [
    (WizardStep::Install, "Install from"),
    (WizardStep::Name, "Name and location"),
    (WizardStep::Disk, "Disk"),
    (WizardStep::Network, "Network"),
    (WizardStep::Ready, "Ready to create"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WizardEvent {
    Create {
        /// Library index of the host.
        host: usize,
        name: String,
        xml: String,
        /// Disk images to create first.
        volumes: Vec<NewVolume>,
        power_on: bool,
        /// Open VM Settings once it's defined, and power on (if asked)
        /// when Settings closes.
        customize: bool,
        /// Disks to unpack from an .ova first, on this computer.
        unpack: Option<Unpack>,
    },
    /// "Use for new VMs on this host" was ticked (`Some`: what new VMs
    /// on host `host`, a library index, now join) or cleared (`None`:
    /// automatic again).
    DefaultNetwork {
        host: usize,
        network: Option<Option<NetSource>>,
    },
    /// Browse… for an ISO or disk image on the host (library index).
    Browse {
        host: usize,
        kind: vo_core::storage::BrowseKind,
    },
    Cancel,
}

struct TextField {
    key: &'static str,
    input: Entity<InputState>,
    _sub: Subscription,
}

pub struct NewVmWizard {
    theme: Theme,
    db: Arc<OsDb>,
    hosts: Vec<WizardHost>,
    /// Hosts (by library index) whose networks and storage haven't been
    /// listed yet.
    loading: std::collections::HashSet<usize>,
    /// The adapter model list is open.
    nic_menu: bool,
    host: usize,
    step: WizardStep,
    source: InstallSource,
    iso: String,
    /// A path picked with Browse…, put in the field at the next draw.
    chosen: Option<String>,
    disk_image: String,
    vmx_path: String,
    /// The .vmx or .ova read from `vmx_path`, or why it couldn't be.
    vmx: Option<Result<VmxConfig, String>>,
    /// For an .ova or .ovf: its disks, to unpack before creating the VM.
    unpack: Option<Unpack>,
    /// What the ISO was detected as, by short id.
    detected: Option<String>,
    /// The guest OS: detected or picked. `None` is "Other".
    os: Option<String>,
    /// The OSes offered as chips.
    common: Vec<(String, String)>,
    /// "Other" is picked: the type and version lists are showing.
    other_open: bool,
    /// The type whose versions "Other" lists.
    os_kind: OsKind,
    /// What the version list is narrowed to.
    os_query: String,
    /// The version list's search box.
    os_search: Option<(Entity<InputState>, Subscription)>,
    vm: NewVm,
    name_edited: bool,
    disk_edited: bool,
    power_on: bool,
    customize: bool,
    /// The disk step's Advanced options are showing.
    advanced: bool,
    /// The last step's Advanced options (engine, architecture, CPU) are
    /// showing.
    engine_advanced: bool,
    /// Help for the current step is showing.
    help: bool,
    /// What the user picked, kept when the VM is remade from an OS.
    picked_bus: Option<vo_model::DiskBus>,
    picked_format: Option<DiskFormat>,
    picked_network: Option<Option<NetSource>>,
    /// What new VMs join on each host (by library index) that has a
    /// default network set.
    default_networks: std::collections::HashMap<usize, Option<NetSource>>,
    picked_nic: Option<String>,
    picked_kvm: Option<bool>,
    picked_arch: Option<String>,
    picked_cpu: Option<Option<String>>,
    error: Option<String>,
    text: Option<TextField>,
}

impl EventEmitter<WizardEvent> for NewVmWizard {}

/// Searches for the OS chips, newest match of each.
const COMMON: &[&str] = &[
    "windows 11",
    "windows 10",
    "ubuntu",
    "fedora",
    "debian",
    "arch linux",
];

impl NewVmWizard {
    /// `host` is the position in `hosts` to start on.
    pub fn new(
        db: Arc<OsDb>,
        hosts: Vec<WizardHost>,
        host: usize,
        _cx: &mut Context<Self>,
    ) -> Self {
        assert!(!hosts.is_empty(), "the wizard needs a host");
        let mut common: Vec<(String, String)> = Vec::new();
        for q in COMMON {
            let hit = db
                .search(q)
                .find(|os| os.distro != "win" || !os.name.contains("Server"));
            if let Some(os) = hit
                && !common.iter().any(|(id, _)| id == &os.short_id)
            {
                common.push((os.short_id.clone(), short_name(&os.name)));
            }
        }
        let host = host.min(hosts.len() - 1);
        let vm = NewVm::new(&OsDb::generic(), &hosts[host].caps, &[]);
        let mut w = Self {
            theme: Theme::dark(),
            db,
            hosts,
            loading: Default::default(),
            nic_menu: false,
            host,
            step: WizardStep::Install,
            source: InstallSource::Iso,
            iso: String::new(),
            chosen: None,
            disk_image: String::new(),
            vmx_path: String::new(),
            vmx: None,
            unpack: None,
            detected: None,
            os: None,
            common,
            other_open: false,
            os_kind: OsKind::Linux,
            os_query: String::new(),
            os_search: None,
            vm,
            name_edited: false,
            disk_edited: false,
            power_on: true,
            customize: false,
            advanced: false,
            engine_advanced: false,
            help: false,
            picked_bus: None,
            picked_format: None,
            picked_network: None,
            default_networks: Default::default(),
            picked_nic: None,
            picked_kvm: None,
            picked_arch: None,
            picked_cpu: None,
            error: None,
            text: None,
        };
        w.rebuild();
        w
    }

    /// What new VMs on host `index` (a library index) join, when it has a
    /// default network set.
    pub fn set_default_network(&mut self, index: usize, network: Option<Option<NetSource>>) {
        match network {
            Some(n) => self.default_networks.insert(index, n),
            None => self.default_networks.remove(&index),
        };
        self.rebuild();
    }

    /// The default network set for the wizard's host, if any.
    pub fn default_network(&self) -> Option<&Option<NetSource>> {
        self.default_networks.get(&self.hosts[self.host].index)
    }

    /// Ticks or clears "Use for new VMs on this host": the adapter's
    /// current choice becomes the host's default, or the host goes back to
    /// automatic.
    pub fn toggle_default_network(&mut self, cx: &mut Context<Self>) {
        let index = self.hosts[self.host].index;
        let network = match self.default_network() {
            Some(n) if *n == self.vm.network => None,
            _ => Some(self.vm.network.clone()),
        };
        match &network {
            Some(n) => self.default_networks.insert(index, n.clone()),
            None => self.default_networks.remove(&index),
        };
        cx.emit(WizardEvent::DefaultNetwork {
            host: index,
            network,
        });
        cx.notify();
    }

    pub fn step(&self) -> WizardStep {
        self.step
    }

    pub fn vm(&self) -> &NewVm {
        &self.vm
    }

    pub fn host(&self) -> &WizardHost {
        &self.hosts[self.host]
    }

    /// Why Next didn't move on.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn profile(&self) -> OsProfile {
        self.os
            .as_deref()
            .and_then(|id| self.db.profile(id))
            .unwrap_or_else(OsDb::generic)
    }

    /// Remakes the VM from the OS's defaults, keeping what the user set.
    /// Opens the help for the current step, as the Help button does.
    pub fn show_help(&mut self, cx: &mut Context<Self>) {
        self.help = true;
        cx.notify();
    }

    fn rebuild(&mut self) {
        let host = &self.hosts[self.host];
        let names: Vec<&str> = host.vm_names.iter().map(String::as_str).collect();
        let mut vm = match &self.vmx {
            Some(Ok(vmx)) if self.source == InstallSource::Vmware => {
                NewVm::from_vmx(vmx, &self.db, &host.caps, &names)
            }
            _ => NewVm::new(&self.profile(), &host.caps, &names),
        };
        if self.name_edited {
            vm.name = self.vm.name.clone();
        }
        if self.disk_edited {
            vm.disk_gib = self.vm.disk_gib;
        }
        let path = |p: &str, src| {
            (self.source == src && !p.trim().is_empty()).then(|| p.trim().to_owned())
        };
        vm.iso = path(&self.iso, InstallSource::Iso);
        // A DOS boot floppy goes in the floppy drive.
        let retro = vm.retro().is_some();
        if let Some(p) = vm
            .iso
            .take_if(|p| vo_core::new_vm::is_floppy_image(p, retro))
        {
            vm.floppy = Some(p);
        }
        vm.existing_disk = path(&self.disk_image, InstallSource::DiskImage);
        let keep_pool = self.vm.storage.as_ref().map(|s| s.pool.clone());
        let pools = self.pools();
        vm.storage = keep_pool
            .and_then(|p| pools.iter().find(|s| s.pool == p).cloned())
            .or_else(|| pools.into_iter().next());
        let nets = &host.resources.networks;
        let saved = self.default_networks.get(&host.index);
        // Without libvirt's default network running, the host's first
        // running network, else user mode, which needs no setup.
        if saved.is_some() || !nets.iter().any(|n| n.active && n.name == "default") {
            vm.network = vo_core::default_network::resolve(saved, nets);
        }
        // aarch64's virt machine has no IDE.
        if let Some(bus) = &self.picked_bus
            && !(vm.is_aarch64() && *bus == vo_model::DiskBus::Ide)
        {
            vm.disk_bus = bus.clone();
        }
        if let Some(f) = self.picked_format {
            vm.disk_format = f;
        }
        if let Some(n) = &self.picked_network {
            vm.network = n.clone();
        }
        vm.fit_to_qemu(&host.resources.qemu_devices);
        if let Some(m) = &self.picked_nic {
            vm.nic_model = m.clone();
        }
        if let Some(kvm) = self.picked_kvm {
            vm.set_kvm(kvm);
        }
        // The PCs and CPU models Advanced picks are x86; an aarch64 host's
        // VMs are its own.
        if !vm.is_aarch64() {
            if let Some(a) = &self.picked_arch {
                vm.arch = a.clone();
            }
            if let Some(c) = &self.picked_cpu {
                vm.cpu_model = c.clone();
            }
        }
        self.vm = vm;
    }

    /// Pools with a directory, `default` first: one that's stopped is
    /// started for the disk. A host with none gets libvirt's usual
    /// `default`, made when the VM is.
    fn pools(&self) -> Vec<StorageChoice> {
        let host = &self.hosts[self.host];
        if self.loading.contains(&host.index) {
            return Vec::new();
        }
        let mut pools: Vec<StorageChoice> = host
            .resources
            .pools
            .iter()
            .filter(|p| p.makes_disks())
            .filter_map(|p| {
                Some(StorageChoice {
                    pool: p.name.clone(),
                    dir: p.path.clone()?,
                })
            })
            .collect();
        pools.sort_by_key(|p| p.pool != "default");
        if pools.is_empty() {
            pools.push(StorageChoice {
                pool: DEFAULT_POOL.into(),
                dir: DEFAULT_POOL_DIR.into(),
            });
        }
        pools
    }

    /// Whether `pool` has yet to be made on the host.
    fn pool_is_new(&self, pool: &str) -> bool {
        !self.hosts[self.host]
            .resources
            .pools
            .iter()
            .any(|p| p.name == pool)
    }

    /// Host `index`'s networks and storage haven't been listed yet: the
    /// wizard says so instead of finding none.
    pub fn mark_loading(&mut self, index: usize) {
        self.loading.insert(index);
        self.rebuild();
    }

    /// Host `index`'s networks and storage, as they come in.
    pub fn set_resources(
        &mut self,
        index: usize,
        resources: HostResources,
        cx: &mut Context<Self>,
    ) {
        let Some(h) = self.hosts.iter_mut().find(|h| h.index == index) else {
            return;
        };
        h.resources = resources;
        self.loading.remove(&index);
        self.rebuild();
        cx.notify();
    }

    /// Host `index`'s firmware, machine and engine, when they arrive after
    /// the wizard opened. The VM is remade from them, keeping what the user
    /// set.
    pub fn set_caps(&mut self, index: usize, caps: FirmwareCaps, cx: &mut Context<Self>) {
        let Some(h) = self.hosts.iter_mut().find(|h| h.index == index) else {
            return;
        };
        h.caps = caps;
        self.rebuild();
        cx.notify();
    }

    /// Sets the installer ISO and detects its OS. Updates the text field
    /// too, for paths that come from the file picker.
    pub fn set_iso(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_source(InstallSource::Iso, cx);
        self.set_path(path, window, cx);
    }

    /// Sets an existing disk image to boot.
    pub fn set_disk_image(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_source(InstallSource::DiskImage, cx);
        self.set_path(path, window, cx);
    }

    /// Takes the path picked with Browse… for the current source.
    pub fn choose_path(&mut self, path: String, cx: &mut Context<Self>) {
        self.chosen = Some(path);
        cx.notify();
    }

    /// The path typed or picked for the current source.
    pub fn path(&self) -> &str {
        match self.source {
            InstallSource::Iso => &self.iso,
            InstallSource::DiskImage => &self.disk_image,
            InstallSource::Vmware => &self.vmx_path,
            InstallSource::Later => "",
        }
    }

    fn set_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.text
            && f.key == source_key(self.source)
        {
            let input = f.input.clone();
            input.update(cx, |i, cx| i.set_value(path.to_owned(), window, cx));
        }
        self.path_changed(path.to_owned(), cx);
    }

    fn path_changed(&mut self, path: String, cx: &mut Context<Self>) {
        let slot = match self.source {
            InstallSource::Iso => &mut self.iso,
            InstallSource::DiskImage => &mut self.disk_image,
            InstallSource::Vmware => &mut self.vmx_path,
            InstallSource::Later => return,
        };
        if *slot == path {
            return;
        }
        *slot = path;
        self.error = None;
        if self.source == InstallSource::Vmware {
            self.read_vmx();
        }
        self.detect();
        self.rebuild();
        cx.notify();
    }

    /// Reads the .vmx, .ova or .ovf (on this computer) at `vmx_path`.
    fn read_vmx(&mut self) {
        let path = self.vmx_path.trim();
        self.unpack = None;
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".ova") || lower.ends_with(".ovf") {
            let package = std::path::Path::new(path);
            let dest = vo_core::ova::unpack_dir(package);
            self.vmx = Some(
                vo_core::ova::read(package)
                    .map_err(|e| format!("Can't read {path}: {e}"))
                    .and_then(|pkg| {
                        let vm = VmxConfig::from_ovf(&pkg.ovf, &dest).map_err(|e| e.to_string())?;
                        self.unpack = Some(Unpack {
                            ova: path.to_owned(),
                            files: pkg.files,
                            gzipped: pkg.gzipped,
                            dest,
                        });
                        Ok(vm)
                    }),
            );
            return;
        }
        self.vmx = (!path.is_empty()).then(|| {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("Can't read {path}: {e}"))?;
            let dir = std::path::Path::new(path)
                .parent()
                .and_then(|d| d.to_str())
                .unwrap_or("");
            VmxConfig::parse(&text, dir).map_err(|e| e.to_string())
        });
    }

    /// Imports a VMware VM from its .vmx on this computer.
    pub fn set_vmx(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_source(InstallSource::Vmware, cx);
        self.set_path(path, window, cx);
    }

    /// Detects the OS from the current source: an ISO's volume ID when we
    /// can read it, otherwise the file name.
    fn detect(&mut self) {
        let path = match self.source {
            InstallSource::Iso => self.iso.trim(),
            InstallSource::DiskImage => self.disk_image.trim(),
            InstallSource::Vmware | InstallSource::Later => "",
        };
        let found = if path.is_empty() {
            None
        } else if self.source == InstallSource::Iso && self.hosts[self.host].local {
            self.db.detect_iso(std::path::Path::new(path))
        } else {
            let name = path.rsplit('/').next().unwrap_or(path);
            self.db.guess_from_file_name(name)
        };
        self.detected = found.map(|os| os.short_id.clone());
        if !path.is_empty() {
            self.os = self.detected.clone();
        }
        // What was detected shows as its chip, not in Other's lists.
        if self.detected.is_some() {
            self.other_open = false;
        }
    }

    pub fn source(&self) -> InstallSource {
        self.source
    }

    pub fn set_source(&mut self, source: InstallSource, cx: &mut Context<Self>) {
        if source == self.source {
            return;
        }
        self.source = source;
        self.error = None;
        self.detect();
        self.rebuild();
        cx.notify();
    }

    pub fn pick_os(&mut self, short_id: Option<String>, cx: &mut Context<Self>) {
        self.os = short_id;
        self.rebuild();
        cx.notify();
    }

    /// Picks "Other": the generic profile, with lists of every type and
    /// version the OS database has to pick from.
    pub fn pick_other(&mut self, cx: &mut Context<Self>) {
        if let Some(os) = self.os.as_deref().and_then(|id| self.db.get(id)) {
            self.os_kind = OsKind::of(&os.family);
        }
        self.other_open = true;
        self.pick_os(None, cx);
    }

    /// Picks one of the OS chips, closing "Other".
    fn pick_chip(&mut self, short_id: String, cx: &mut Context<Self>) {
        self.other_open = false;
        self.pick_os(Some(short_id), cx);
    }

    pub fn other_open(&self) -> bool {
        self.other_open
    }

    pub fn os_kind(&self) -> OsKind {
        self.os_kind
    }

    pub fn pick_os_kind(&mut self, kind: OsKind, cx: &mut Context<Self>) {
        self.os_kind = kind;
        cx.notify();
    }

    /// The picked OS, by short id; `None` is the generic profile.
    pub fn os(&self) -> Option<&str> {
        self.os.as_deref()
    }

    /// The versions "Other" lists for its type and search, by short id.
    pub fn os_versions(&self) -> Vec<String> {
        self.db
            .versions(self.os_kind, &self.os_query)
            .into_iter()
            .map(|os| os.short_id.clone())
            .collect()
    }

    fn os_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some((input, _)) = &self.os_search {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let sub = cx.subscribe_in(&input, window, |this, input, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.os_query = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        self.os_search = Some((input.clone(), sub));
        input
    }

    pub fn set_name(&mut self, name: String, cx: &mut Context<Self>) {
        if name == self.vm.name {
            return;
        }
        self.vm.name = name;
        self.name_edited = true;
        self.error = None;
        cx.notify();
    }

    pub fn pick_host(&mut self, position: usize, cx: &mut Context<Self>) {
        if position == self.host || position >= self.hosts.len() {
            return;
        }
        self.host = position;
        self.vm.storage = None;
        self.error = None;
        self.rebuild();
        cx.notify();
    }

    pub fn pick_pool(&mut self, pool: String, cx: &mut Context<Self>) {
        self.vm.storage = self.pools().into_iter().find(|p| p.pool == pool);
        cx.notify();
    }

    pub fn set_disk_gib(&mut self, gib: u64, cx: &mut Context<Self>) {
        self.vm.disk_gib = gib.clamp(1, 64 * 1024);
        self.disk_edited = true;
        cx.notify();
    }

    pub fn set_power_on(&mut self, on: bool, cx: &mut Context<Self>) {
        self.power_on = on;
        cx.notify();
    }

    /// Unfolds the disk step's Advanced options (screenshots).
    pub fn show_advanced(&mut self, cx: &mut Context<Self>) {
        self.advanced = true;
        cx.notify();
    }

    /// Unfolds the last step's Advanced options (screenshots).
    pub fn show_engine_advanced(&mut self, cx: &mut Context<Self>) {
        self.engine_advanced = true;
        cx.notify();
    }

    /// Runs the VM under KVM or QEMU's emulator (TCG).
    pub fn set_kvm(&mut self, kvm: bool, cx: &mut Context<Self>) {
        self.picked_kvm = Some(kvm);
        self.vm.set_kvm(kvm);
        cx.notify();
    }

    /// `x86_64`, or `i686` for QEMU's 32-bit PC.
    pub fn set_arch(&mut self, arch: &str, cx: &mut Context<Self>) {
        self.picked_arch = Some(arch.to_owned());
        self.vm.arch = arch.to_owned();
        cx.notify();
    }

    /// A QEMU CPU model, or `None` for the best the engine offers.
    pub fn set_cpu_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        self.picked_cpu = Some(model.clone());
        self.vm.cpu_model = model;
        cx.notify();
    }

    pub fn set_customize(&mut self, on: bool, cx: &mut Context<Self>) {
        self.customize = on;
        cx.notify();
    }

    pub fn set_disk_bus(&mut self, bus: vo_model::DiskBus, cx: &mut Context<Self>) {
        self.picked_bus = Some(bus.clone());
        self.vm.disk_bus = bus;
        cx.notify();
    }

    pub fn set_disk_format(&mut self, f: DiskFormat, cx: &mut Context<Self>) {
        self.picked_format = Some(f);
        self.vm.disk_format = f;
        cx.notify();
    }

    /// What the network adapter joins; `None` for no adapter.
    pub fn set_network(&mut self, n: Option<NetSource>, cx: &mut Context<Self>) {
        self.picked_network = Some(n.clone());
        self.vm.network = n;
        cx.notify();
    }

    /// Opens or shuts the adapter model list.
    pub fn set_nic_menu(&mut self, open: bool, cx: &mut Context<Self>) {
        self.nic_menu = open;
        cx.notify();
    }

    pub fn set_nic_model(&mut self, model: &str, cx: &mut Context<Self>) {
        self.nic_menu = false;
        self.picked_nic = Some(model.to_owned());
        self.vm.nic_model = model.to_owned();
        cx.notify();
    }

    /// The bridge, host interface or network name typed for the adapter.
    fn set_network_name(&mut self, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_owned();
        let n = match &self.vm.network {
            Some(NetSource::Bridge(_)) => NetSource::Bridge(name),
            Some(NetSource::Direct(_)) => NetSource::Direct(name),
            _ => return,
        };
        self.set_network(Some(n), cx);
    }

    /// Jumps to a step without checking the ones before (screenshots).
    pub fn go_to(&mut self, step: WizardStep, cx: &mut Context<Self>) {
        self.step = step;
        self.nic_menu = false;
        self.error = None;
        cx.notify();
    }

    fn check(&self) -> Result<(), String> {
        match self.step {
            WizardStep::Install
                if self.source == InstallSource::Iso && self.iso.trim().is_empty() =>
            {
                Err("Choose an installer disc image, or pick “I will install the operating system later”.".into())
            }
            WizardStep::Install
                if self.source == InstallSource::DiskImage && self.disk_image.trim().is_empty() =>
            {
                Err("Choose the disk image to boot.".into())
            }
            WizardStep::Install if self.source == InstallSource::Vmware => match &self.vmx {
                Some(Ok(vmx)) if vmx.disks.is_empty() => {
                    Err("This VMware VM has no hard disk to bring over.".into())
                }
                Some(Ok(_)) => Ok(()),
                Some(Err(e)) => Err(e.clone()),
                None => Err("Choose the VMware VM's .vmx file.".into()),
            },
            WizardStep::Name | WizardStep::Ready
                if self.source == InstallSource::Vmware && !self.hosts[self.host].local =>
            {
                Err("VMware VMs can be imported to this computer's hosts for now.".into())
            }
            WizardStep::Name | WizardStep::Ready => {
                let names: Vec<&str> = self.hosts[self.host]
                    .vm_names
                    .iter()
                    .map(String::as_str)
                    .collect();
                self.vm.validate(&names).map_err(|e| e.to_string())
            }
            _ => Ok(()),
        }
    }

    pub fn next(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.check() {
            self.error = Some(e);
            cx.notify();
            return;
        }
        self.error = None;
        let existing = self.skips_disk_step();
        self.step = match self.step {
            WizardStep::Install => WizardStep::Name,
            // An existing image needs no new disk.
            WizardStep::Name if existing => WizardStep::Network,
            WizardStep::Name => WizardStep::Disk,
            WizardStep::Disk => WizardStep::Network,
            WizardStep::Network | WizardStep::Ready => WizardStep::Ready,
        };
        cx.notify();
    }

    /// Imports and existing images bring their own disks.
    fn skips_disk_step(&self) -> bool {
        matches!(
            self.source,
            InstallSource::DiskImage | InstallSource::Vmware
        )
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.step = match self.step {
            WizardStep::Install | WizardStep::Name => WizardStep::Install,
            WizardStep::Disk => WizardStep::Name,
            WizardStep::Network if self.skips_disk_step() => WizardStep::Name,
            WizardStep::Network => WizardStep::Disk,
            WizardStep::Ready => WizardStep::Network,
        };
        cx.notify();
    }

    pub fn finish(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.check() {
            self.error = Some(e);
            cx.notify();
            return;
        }
        let mut vm = self.vm.clone();
        vm.name = vm.name.trim().to_owned();
        cx.emit(WizardEvent::Create {
            host: self.hosts[self.host].index,
            name: vm.name.clone(),
            xml: vm.to_xml(),
            volumes: vm.volumes(),
            power_on: self.power_on,
            customize: self.customize,
            unpack: self
                .unpack
                .clone()
                .filter(|_| self.source == InstallSource::Vmware),
        });
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(WizardEvent::Cancel);
    }

    /// Esc: closes the open adapter list, and otherwise is Cancel.
    pub fn escape(&mut self, cx: &mut Context<Self>) {
        if self.nic_menu {
            self.set_nic_menu(false, cx);
        } else {
            self.cancel(cx);
        }
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.first()
            {
                let path = path.to_string_lossy().into_owned();
                this.update_in(cx, |w, window, cx| w.set_path(&path, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn text_field(
        &mut self,
        key: &'static str,
        initial: &str,
        placeholder: &'static str,
        on_change: fn(&mut Self, String, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(f) = &self.text
            && f.key == key
        {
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
        self.text = Some(TextField {
            key,
            input: input.clone(),
            _sub: sub,
        });
        input
    }

    fn input_box(&self, id: &'static str, input: Entity<InputState>) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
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
            .child(input)
    }

    fn chip(&self, id: String, label: String, on: bool) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        let sel = id.clone();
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
            .when(!on, |d| d.text_color(t.text_body).hover(|d| d.bg(t.border)))
            .text_size(text_xs())
            .child(label)
    }

    fn label(&self, text: impl Into<SharedString>) -> gpui::Div {
        div()
            .w(px(LABEL_W))
            .flex_none()
            .text_color(self.theme.text_muted)
            .child(text.into())
    }

    fn radio_row(
        &self,
        id: &'static str,
        label: &'static str,
        source: InstallSource,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let checked = self.source == source;
        let t = self.theme;
        div()
            .id(id)
            .group(crate::widgets::CHOICE)
            .cursor_pointer()
            .debug_selector(move || id.to_owned())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(28.))
            .child(radio(&t, checked))
            .child(label)
            .when(!enabled, |d| d.opacity(0.45))
            .tab_ring()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if enabled {
                    this.set_source(source, cx)
                }
            }))
    }

    fn os_chips(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut options = self.common.clone();
        if let Some(id) = &self.os
            && !self.other_open
            && !options.iter().any(|(o, _)| o == id)
            && let Some(os) = self.db.get(id)
        {
            options.insert(0, (os.short_id.clone(), short_name(&os.name)));
        }
        let current = self.os.clone();
        let other = self.other_open || current.is_none();
        let lists = self
            .other_open
            .then(|| self.other_lists(window, cx).into_any_element());
        div()
            .flex()
            .items_start()
            .gap(px(6.))
            .child(self.label("Guest operating system").pt(px(5.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(options.into_iter().map(|(id, name)| {
                                let on = !other && current.as_deref() == Some(id.as_str());
                                self.chip(format!("os-{id}"), name, on).tab_ring().on_click(
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.pick_chip(id.clone(), cx)
                                    }),
                                )
                            }))
                            .child(
                                self.chip("os-other".into(), "Other".into(), other)
                                    .tab_ring()
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.pick_other(cx)
                                    })),
                            ),
                    )
                    .children(lists),
            )
    }

    /// "Other": the type, then every version of it the OS database has,
    /// with a search box and "Not listed" for the generic profile.
    fn other_lists(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = self.theme;
        let search = self.os_search_input(window, cx);
        let current = self.os.clone();
        let versions: Vec<(String, String)> = self
            .db
            .versions(self.os_kind, &self.os_query)
            .into_iter()
            .map(|os| (os.short_id.clone(), os.name.clone()))
            .collect();
        let row = |id: String, label: String, on: bool| {
            let sel = id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .flex_none()
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .cursor_pointer()
                .when(on, |d| d.bg(t.selection).text_color(gpui::white()))
                .when(!on, |d| d.text_color(t.text_body).hover(|d| d.bg(t.border)))
                .child(div().min_w_0().truncate().child(label))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .children(OsKind::ALL.into_iter().map(|kind| {
                        self.chip(
                            format!("os-kind-{}", kind.slug()),
                            kind.label().into(),
                            kind == self.os_kind,
                        )
                        .tab_ring()
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| this.pick_os_kind(kind, cx),
                        ))
                    })),
            )
            .child(self.input_box("os-search", search))
            .child(
                div()
                    .id("os-versions")
                    .debug_selector(|| "os-versions".into())
                    .h(px(200.))
                    .overflow_y_scrollbar()
                    .p(px(4.))
                    .rounded(px(6.))
                    .bg(t.bg_sunken)
                    .border_1()
                    .border_color(t.border_strong)
                    .flex()
                    .flex_col()
                    .text_size(text_xs())
                    .children(versions.into_iter().map(|(id, name)| {
                        let on = current.as_deref() == Some(id.as_str());
                        row(format!("os-version-{id}"), name, on)
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.pick_os(Some(id.clone()), cx)
                            }))
                    }))
                    .child(
                        row(
                            "os-version-none".into(),
                            "Not listed".into(),
                            current.is_none(),
                        )
                        .when(current.is_some(), |d| d.text_color(t.text_muted))
                        .tab_ring()
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.pick_os(None, cx)),
                        ),
                    ),
            )
    }

    /// What the chosen OS gets, as VMware shows it under the ISO field.
    fn defaults_rows(&self) -> Vec<(&'static str, String)> {
        let vm = &self.vm;
        let mut extras = vec!["guest agent channel"];
        if vm.tpm {
            extras.insert(0, "TPM 2.0");
        }
        if vm.os.family == "linux" {
            extras.push("virtio-rng");
        }
        vec![
            ("Firmware", vm.firmware.to_string()),
            ("Machine", vm.machine.clone()),
            (
                "Recommended",
                format!(
                    "{} vCPU · {} RAM · {} GiB {} disk",
                    vm.vcpus,
                    mib_label(vm.memory_mib),
                    vm.os.disk_gib,
                    bus_label(&vm.disk_bus),
                ),
            ),
            ("Network", vm.network_summary()),
            ("Extras", extras.join(", ")),
        ]
    }

    fn card(&self, id: &'static str, good: bool) -> gpui::Div {
        let t = self.theme;
        let (bg, border) = if good {
            (t.ok.opacity(0.10), t.ok.opacity(0.35))
        } else {
            (t.warn_bg, t.warn_border)
        };
        div()
            .debug_selector(move || id.to_owned())
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(16.))
            .py(px(14.))
            .rounded(px(10.))
            .bg(bg)
            .border_1()
            .border_color(border)
    }

    fn def_rows(&self, rows: Vec<(&'static str, String)>) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(rows.into_iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(110.))
                            .flex_none()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(k),
                    )
                    .child(div().flex_1().min_w_0().text_color(t.text).child(v))
            }))
    }

    /// What a .vmx brings over, or why it can't be read.
    fn vmx_card(&self) -> gpui::AnyElement {
        let t = self.theme;
        match &self.vmx {
            Some(Ok(vmx)) => {
                let vm = &self.vm;
                let disks = match vmx.disks.len() {
                    0 => "None (nothing to import)".to_owned(),
                    1 => "1 disk, copied into the storage pool as qcow2".to_owned(),
                    n => format!("{n} disks, copied into the storage pool as qcow2"),
                };
                let nics = 1 + vm.extra_nics.len();
                let rows = vec![
                    ("Guest OS", vm.os.name.clone()),
                    (
                        "Hardware",
                        format!("{} vCPU · {}", vm.vcpus, mib_label(vm.memory_mib)),
                    ),
                    (
                        "Firmware",
                        if vm.tpm {
                            format!("{} · TPM 2.0", vm.firmware)
                        } else {
                            vm.firmware.to_string()
                        },
                    ),
                    ("Hard disks", disks),
                    (
                        "Network",
                        format!(
                            "{nics} adapter{} on {} · {}",
                            if nics == 1 { "" } else { "s" },
                            vm.network
                                .as_ref()
                                .map_or("no network".into(), |n| n.to_string()),
                            std::iter::once(&vm.nic_model)
                                .chain(&vm.extra_nics)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ),
                ];
                self.card("vmx-found", true)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.ok)
                            .child(if self.unpack.is_some() {
                                format!("Appliance “{}”", vmx.name)
                            } else {
                                format!("VMware VM “{}”", vmx.name)
                            }),
                    )
                    .child(self.def_rows(rows))
                    .child(div().text_size(text_xs()).text_color(t.text_muted).child(
                        if self.unpack.is_some() {
                            "The package stays as it is. Its disks are checked and unpacked to your cache folder while the VM is created."
                        } else {
                            "The VMware files stay as they are. Shut the VM down in VMware first."
                        },
                    ))
                    .into_any_element()
            }
            Some(Err(e)) => self
                .card("vmx-error", false)
                .text_color(t.warn_text)
                .child(e.clone())
                .into_any_element(),
            None => div().into_any_element(),
        }
    }

    /// The host the VM goes on, first: the ISO path and storage are that
    /// host's.
    fn host_chips(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.))
            .child(self.label("Create on"))
            .children(self.hosts.iter().enumerate().map(|(i, h)| {
                self.chip(format!("wizard-host-{i}"), h.label.clone(), i == self.host)
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_host(i, cx)))
            }))
    }

    fn install_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let local = self.hosts[self.host].local;
        let path_row = match self.source {
            InstallSource::Later => None,
            source => {
                let (now, placeholder, id) = match source {
                    InstallSource::Iso => (
                        self.iso.clone(),
                        "Path to an .iso or floppy image on the host",
                        "iso-path",
                    ),
                    InstallSource::Vmware => (
                        self.vmx_path.clone(),
                        "Path to the VM's .vmx, .ova or .ovf on this computer",
                        "vmx-path",
                    ),
                    _ => (
                        self.disk_image.clone(),
                        "Path to a .qcow2, .img, .vmdk or .vdi on the host",
                        "disk-image-path",
                    ),
                };
                let input = self.text_field(
                    source_key(source),
                    &now,
                    placeholder,
                    |this, text, cx| this.path_changed(text, cx),
                    window,
                    cx,
                );
                Some(
                    div()
                        .flex()
                        .gap(px(8.))
                        .pl(px(26.))
                        .child(self.input_box(id, input))
                        // VMware files are read here, so they're only
                        // browsed for on this computer; images are on the
                        // host, so its storage pools are browsed.
                        .when(local || source != InstallSource::Vmware, |d| {
                            d.child(
                                button(&t, "Browse…")
                                    .id("iso-browse")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "iso-browse".into())
                                    .tab_ring()
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let kind = match this.source {
                                            InstallSource::Iso => vo_core::storage::BrowseKind::Iso,
                                            InstallSource::DiskImage => {
                                                vo_core::storage::BrowseKind::Disk
                                            }
                                            _ => return this.browse(window, cx),
                                        };
                                        cx.emit(WizardEvent::Browse {
                                            host: this.hosts[this.host].index,
                                            kind,
                                        })
                                    })),
                            )
                        }),
                )
            }
        };
        let path_empty = match self.source {
            InstallSource::Iso => self.iso.trim().is_empty(),
            InstallSource::DiskImage => self.disk_image.trim().is_empty(),
            InstallSource::Vmware => self.vmx_path.trim().is_empty(),
            InstallSource::Later => true,
        };
        let mut path_row = path_row;
        let detection = if path_empty {
            None
        } else if self.source == InstallSource::Vmware {
            Some(self.vmx_card())
        } else if self.detected.is_some() {
            let os = self.profile();
            Some(
                self.card("os-detected", true)
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.ok)
                            .child(format!("{} detected", os.name))
                            .child(
                                div()
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(t.text_muted)
                                    .text_size(text_xs())
                                    .child(format!("· libosinfo: {}", os.short_id)),
                            ),
                    )
                    .child(self.def_rows(self.defaults_rows()))
                    .child(
                        div()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child("You can change all of this in VM Settings after it's created."),
                    )
                    .into_any_element(),
            )
        } else {
            Some(
                self.card("os-unknown", false)
                    .text_color(t.warn_text)
                    .line_height(px(19.))
                    .child(match (self.source, local) {
                        (InstallSource::DiskImage, _) => {
                            "virt-oxide can't see inside a disk image, so pick the operating system it has below."
                        }
                        (_, true) => {
                            "virt-oxide couldn't tell which operating system is on this disc. Pick it below."
                        }
                        _ => {
                            "The disc is on a remote host, so virt-oxide went by its file name and couldn't tell which operating system it is. Pick it below."
                        }
                    })
                    .into_any_element(),
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .when(self.hosts.len() > 1, |d| d.child(self.host_chips(cx)))
            .child(page_title("Where is the operating system?"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(SOURCES.iter().flat_map(|&(source, id, label)| {
                        let enabled = local || source != InstallSource::Vmware;
                        let row = self
                            .radio_row(id, label, source, enabled, cx)
                            .into_any_element();
                        let path = (source == self.source)
                            .then(|| path_row.take())
                            .flatten()
                            .map(IntoElement::into_any_element);
                        std::iter::once(row).chain(path)
                    })),
            )
            .children(detection)
            .when(self.source != InstallSource::Vmware, |d| {
                d.child(self.os_chips(window, cx))
            })
    }

    fn name_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let name_now = self.vm.name.clone();
        let input = self.text_field(
            "name",
            &name_now,
            "Virtual machine name",
            |this, text, cx| this.set_name(text, cx),
            window,
            cx,
        );
        let pools = self.pools();
        let current_pool = self.vm.storage.as_ref().map(|s| s.pool.clone());
        let location = if let Some(path) = &self.vm.existing_disk {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(self.label("Disk image"))
                .child(mono(path.clone()).text_color(t.text_body))
                .into_any_element()
        } else if pools.is_empty() {
            div()
                .debug_selector(|| "pool-loading".into())
                .text_color(t.text_muted)
                .child("Reading this host's storage…")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(self.label("Storage pool"))
                        .children(pools.into_iter().map(|p| {
                            let on = current_pool.as_deref() == Some(p.pool.as_str());
                            let name = p.pool.clone();
                            self.chip(format!("pool-{}", p.pool), p.pool, on)
                                .tab_ring().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.pick_pool(name.clone(), cx)
                                }))
                        })),
                )
                .children(self.vm.disk_path().map(|path| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(self.label("Disk image"))
                        .child(mono(path).text_color(t.text_body))
                }))
                .children(
                    current_pool
                        .as_deref()
                        .filter(|p| self.pool_is_new(p))
                        .zip(self.vm.storage.as_ref())
                        .map(|(p, s)| {
                            div()
                                .debug_selector(|| "pool-will-create".into())
                                .text_size(text_xs())
                                .text_color(t.text_muted)
                                .child(format!(
                                    "This host has no storage pool yet, so virt-oxide will set up \"{p}\" in {} when it creates the VM.",
                                    s.dir
                                ))
                        }),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("Name the virtual machine"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.label("Virtual machine name"))
                    .child(self.input_box("vm-name", input)),
            )
            .child(location)
    }

    fn disk_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let gib = self.vm.disk_gib;
        let step_button = |id: &'static str,
                           glyph: &'static str,
                           target: u64,
                           cx: &mut Context<Self>| {
            button(&t, glyph)
                .id(id)
                .active(|s| s.opacity(0.75))
                .debug_selector(move || id.to_owned())
                .w(px(32.))
                .px(px(0.))
                .tab_ring()
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_disk_gib(target, cx)),
                )
        };
        let step = if gib >= 128 { 16 } else { 4 };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("Specify disk capacity"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(self.label("Maximum disk size"))
                    .child(step_button("disk-minus", "−", gib.saturating_sub(step), cx))
                    .child(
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
                            .child(format!("{gib} GiB")),
                    )
                    .child(step_button("disk-plus", "+", gib + step, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.label("Quick picks").text_size(text_xs()))
                    .children([20u64, 40, 64, 128, 256].map(|v| {
                        self.chip(format!("disk-preset-{v}"), format!("{v}"), v == gib)
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_disk_gib(v, cx)
                            }))
                    })),
            )
            .child(div().text_color(t.text_muted).child(format!(
                "Recommended size for {}: {} GiB.",
                self.vm.os.name, self.vm.os.disk_gib
            )))
            .child(div().text_color(t.text_muted).child(format!(
                "{}, {} bus.",
                match self.vm.disk_format {
                    _ if self.vm.on_block_pool() => "One raw volume",
                    DiskFormat::Qcow2 => "One qcow2 file",
                    DiskFormat::Raw => "One raw file",
                },
                bus_label(&self.vm.disk_bus)
            )))
            .child(
                div()
                    .id("disk-advanced")
                    .debug_selector(|| "disk-advanced".into())
                    .cursor_pointer()
                    .hover(|d| d.text_color(t.text))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(t.text_body)
                    .child(if self.advanced { "▾" } else { "▸" })
                    .child("Advanced")
                    .tab_ring()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.advanced = !this.advanced;
                        cx.notify();
                    })),
            )
            .when(self.advanced, |d| d.child(self.disk_advanced(cx)))
    }

    fn disk_advanced(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use vo_model::DiskBus;
        let t = self.theme;
        let buses = [
            ("virtio", "VirtIO", DiskBus::Virtio),
            ("sata", "SATA", DiskBus::Sata),
            ("scsi", "SCSI", DiskBus::Scsi),
            ("ide", "IDE", DiskBus::Ide),
        ];
        let formats = [
            ("qcow2", "qcow2", DiskFormat::Qcow2),
            ("raw", "raw", DiskFormat::Raw),
        ];
        let hint = |text: &'static str| {
            div()
                .pl(px(LABEL_W + 6.))
                .text_size(text_xs())
                .text_color(t.text_muted)
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pl(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.label("Bus"))
                    // aarch64's virt machine has no IDE.
                    .children(buses.into_iter().filter(|(_, _, b)| !(self.vm.is_aarch64() && *b == DiskBus::Ide)).map(|(slug, label, bus)| {
                        let on = self.vm.disk_bus == bus;
                        self.chip(format!("disk-bus-{slug}"), label.into(), on)
                            .tab_ring().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_disk_bus(bus.clone(), cx)
                            }))
                    })),
            )
            .child(hint(
                "VirtIO is fastest but Windows needs its drivers during setup. SATA works everywhere.",
            ))
            // A block device holds a raw disk: nothing to choose.
            .when(!self.vm.on_block_pool(), |d| d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.label("Format"))
                    .children(formats.map(|(slug, label, f)| {
                        let on = self.vm.disk_format == f;
                        self.chip(format!("disk-format-{slug}"), label.into(), on)
                            .tab_ring().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_disk_format(f, cx)
                            }))
                    })),
            )
            .child(hint(
                "qcow2 grows as the guest writes and can take snapshots while off. raw is a little faster.",
            )))
    }

    /// How the VM is run: KVM or QEMU's emulator, the PC it is, its CPU.
    fn engine_options(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let vm = &self.vm;
        let hint = |text: String| {
            div()
                .pl(px(LABEL_W + 6.))
                .text_size(text_xs())
                .text_color(t.text_muted)
                .child(text)
        };
        let row = |label: &'static str| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(self.label(label))
        };
        let mut engines = row("Engine");
        if vm.kvm_available {
            engines = engines.child(
                self.chip("engine-kvm".into(), "KVM".into(), vm.is_kvm())
                    .tab_ring()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_kvm(true, cx))),
            );
        }
        engines = engines.child(
            self.chip("engine-tcg".into(), "Emulated (TCG)".into(), !vm.is_kvm())
                .tab_ring()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_kvm(false, cx))),
        );
        let arches = [("x86_64", "x86-64"), ("i686", "i686 (32-bit PC)")];
        let mut arch_row = row("Architecture");
        for (arch, label) in arches {
            arch_row = arch_row.child(
                self.chip(format!("arch-{arch}"), label.into(), vm.arch == arch)
                    .tab_ring()
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.set_arch(arch, cx)),
                    ),
            );
        }
        let best = if vm.is_kvm() {
            "Host CPU"
        } else {
            "Newest QEMU has"
        };
        let cpus: [(Option<&'static str>, String); 5] = [
            (None, best.into()),
            (Some("pentium3"), "Pentium III".into()),
            (Some("pentium2"), "Pentium II".into()),
            (Some("pentium"), "Pentium".into()),
            (Some("486"), "486".into()),
        ];
        let mut cpu_row = row("CPU");
        for (model, label) in cpus {
            let on = vm.cpu_model.as_deref() == model;
            cpu_row = cpu_row.child(
                self.chip(format!("cpu-{}", model.unwrap_or("best")), label, on)
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_cpu_model(model.map(str::to_owned), cx)
                    })),
            );
        }
        let engine_hint = if vm.retro().is_some() {
            format!(
                "{} runs best emulated: under KVM it sees the host's real CPU, which is too fast and too new for it.",
                vm.os.name
            )
        } else if vm.kvm_available {
            if vm.is_aarch64() {
                "KVM runs the guest on the host's CPU at near full speed. Emulated is far slower."
                    .into()
            } else {
                "KVM runs the guest on the host's CPU at near full speed. Emulated is far slower but can be any PC QEMU knows.".into()
            }
        } else {
            "This host has no KVM, so QEMU emulates the CPU.".into()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pl(px(14.))
            .child(engines)
            .child(hint(engine_hint))
            // The PCs and CPU models below are x86.
            .when(!vm.is_aarch64(), |d| {
                d.child(arch_row)
                    .child(hint(
                        "i686 runs the VM in qemu-system-i386, a 32-bit PC, as DOS and Windows 9x knew."
                            .into(),
                    ))
                    .child(cpu_row)
                    .child(hint(
                        "An older CPU model hides features old systems choke on.".into(),
                    ))
            })
    }

    fn network_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let driver = self.hosts[self.host].caps.driver;
        let kind = |n: &Option<NetSource>| match n {
            Some(NetSource::Network(n)) if n == "default" => "nat",
            Some(NetSource::Network(_)) => "network",
            Some(NetSource::Bridge(_)) => "bridge",
            Some(NetSource::Direct(_)) => "direct",
            Some(NetSource::User) => "user",
            Some(NetSource::Other(_)) => "other",
            None => "none",
        };
        let current = kind(&self.vm.network);
        let is_default = self.default_network() == Some(&self.vm.network);
        let others: Vec<String> = self.hosts[self.host]
            .resources
            .networks
            .iter()
            .filter(|n| n.name != "default")
            .map(|n| n.name.clone())
            .collect();
        let mut choices: Vec<(&'static str, &'static str, &'static str, Option<NetSource>)> =
            vec![(
                "nat",
                "NAT",
                "Shares the host's connection (libvirt's default network).",
                Some(NetSource::Network("default".into())),
            )];
        if let Some(first) = others.first() {
            choices.push((
                "network",
                "Virtual network",
                "Another libvirt network on this host.",
                Some(NetSource::Network(first.clone())),
            ));
        }
        choices.extend([
            (
                "bridge",
                "Bridged",
                match driver {
                    Driver::Qemu => "On the host's LAN through a bridge such as br0.",
                    Driver::Bhyve => "On the host's LAN through a bridge such as bridge0.",
                },
                Some(NetSource::Bridge(driver.example_bridge().into())),
            ),
            (
                "direct",
                "macvtap",
                "On the LAN through a host interface. The host can't reach the guest.",
                Some(NetSource::Direct("eth0".into())),
            ),
            (
                "user",
                "User mode",
                "Needs no setup. No connections in.",
                Some(NetSource::User),
            ),
            ("none", "None", "No network adapter.", None),
        ]);
        choices.retain(|c| c.0 != "direct" || driver.has_macvtap());
        let mut radios = div().flex().flex_col().gap(px(2.));
        for (slug, label, hint, source) in choices {
            let id = format!("wizard-net-{slug}");
            let sel = id.clone();
            radios = radios.child(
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
                    .child(div().w(px(120.)).flex_none().child(label))
                    .child(
                        div()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(hint),
                    )
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if kind(&this.vm.network) != slug {
                            this.set_network(source.clone(), cx)
                        }
                    })),
            );
        }
        let detail: Option<gpui::AnyElement> = match self.vm.network.clone() {
            Some(NetSource::Network(n)) if n != "default" => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.label("Network"))
                    .children(others.into_iter().map(|o| {
                        let on = o == n;
                        let pick = o.clone();
                        self.chip(format!("wizard-net-name-{o}"), o, on)
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_network(Some(NetSource::Network(pick.clone())), cx)
                            }))
                    }))
                    .into_any_element(),
            ),
            Some(NetSource::Bridge(b)) => {
                Some(self.net_name_field("Bridge", "net-bridge", &b, window, cx))
            }
            Some(NetSource::Direct(d)) => {
                Some(self.net_name_field("Host interface", "net-direct", &d, window, cx))
            }
            _ => None,
        };
        let models = vo_core::nic::models_for(driver, &self.hosts[self.host].resources.nic_models);
        let current = models
            .iter()
            .find(|m| m.model == self.vm.nic_model)
            .map_or_else(|| self.vm.nic_model.clone(), |m| m.label());
        let choices = models
            .iter()
            .map(|m| crate::widgets::Choice {
                id: format!("wizard-nic-{}", m.model),
                label: m.label(),
                detail: m.description.clone(),
                on: self.vm.nic_model == m.model,
            })
            .collect();
        let open = self.nic_menu;
        let adapter = crate::widgets::dropdown(
            &self.theme,
            "wizard-nic",
            current,
            open,
            choices,
            cx.listener(move |this, _: &ClickEvent, _, cx| this.set_nic_menu(!open, cx)),
            cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| this.set_nic_menu(false, cx)),
            cx.listener(move |this, i: &usize, _, cx| {
                if let Some(m) = models.get(*i) {
                    this.set_nic_model(&m.model, cx)
                }
            }),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(page_title("Network"))
            .child(radios)
            .children(detail)
            .when(self.vm.network.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(self.label("Adapter"))
                        .child(adapter),
                )
            })
            .child(
                div()
                    .id("wizard-net-default")
                    .group(crate::widgets::CHOICE)
                    .cursor_pointer()
                    .debug_selector(|| "wizard-net-default".into())
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(28.))
                    .child(checkbox(&t, is_default))
                    .child("Use for new VMs on this host")
                    .tab_ring()
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_default_network(cx)),
                    ),
            )
    }

    fn net_name_field(
        &mut self,
        label: &'static str,
        key: &'static str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let input = self.text_field(key, value, "", Self::set_network_name, window, cx);
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(self.label(label))
            .child(self.input_box("wizard-net-name", input))
            .into_any_element()
    }

    fn ready_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let vm = &self.vm;
        let host = &self.hosts[self.host];
        let disk = match vm.disk_path() {
            _ if !vm.imports.is_empty() => format!(
                "{} imported disk{} → qcow2 in {}",
                vm.imports.len(),
                if vm.imports.len() == 1 { "" } else { "s" },
                vm.storage.as_ref().map_or("?", |s| s.pool.as_str())
            ),
            Some(path) if vm.existing_disk.is_some() => {
                format!("Existing {} image · {path}", vo_model::image_format(&path))
            }
            Some(path) => format!("{} GiB {} · {}", vm.disk_gib, bus_label(&vm.disk_bus), path),
            None => "None".into(),
        };
        let rows = vec![
            ("Name", vm.name.trim().to_owned()),
            ("Host", host.label.clone()),
            ("Guest OS", vm.os.name.clone()),
            ("Memory", mib_label(vm.memory_mib)),
            ("Processors", vm.processor_summary()),
            (
                "Firmware",
                match (vm.firmware, vm.tpm) {
                    (f, true) => format!("{f} · TPM 2.0"),
                    (f, false) => f.to_string(),
                },
            ),
            ("Hard disk", disk),
            (
                "CD/DVD",
                vm.iso.clone().unwrap_or_else(|| "Empty drive".into()),
            ),
        ];
        let mut rows = rows;
        if vm.retro().is_some() {
            rows.push((
                "Floppy",
                vm.floppy.clone().unwrap_or_else(|| "Empty drive".into()),
            ));
        }
        rows.extend([
            ("Network", vm.network_summary()),
            ("Console", "SPICE, opens in the VM's tab".into()),
        ]);
        let power_on = self.power_on;
        let customize = self.customize;
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(page_title("Ready to create the virtual machine"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(t.border)
                    .children(rows.into_iter().enumerate().map(|(i, (k, v))| {
                        div()
                            .flex()
                            .gap(px(12.))
                            .px(px(14.))
                            .py(px(7.))
                            .when(i > 0, |d| d.border_t_1().border_color(t.border))
                            .child(
                                div()
                                    .w(px(110.))
                                    .flex_none()
                                    .text_color(t.text_muted)
                                    .child(k),
                            )
                            .child(div().flex_1().min_w_0().overflow_hidden().child(v))
                    })),
            )
            .when(vm.domain_type != "bhyve", |d| {
                d.child(
                    div()
                        .id("engine-advanced")
                        .debug_selector(|| "engine-advanced".into())
                        .cursor_pointer()
                        .hover(|d| d.text_color(t.text))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(t.text_body)
                        .child(if self.engine_advanced { "▾" } else { "▸" })
                        .child("Advanced")
                        .tab_ring()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.engine_advanced = !this.engine_advanced;
                            cx.notify();
                        })),
                )
                .when(self.engine_advanced, |d| d.child(self.engine_options(cx)))
            })
            .children(vm.warnings().into_iter().map(|w| {
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .rounded(px(10.))
                    .bg(t.warn_bg)
                    .border_1()
                    .border_color(t.warn_border)
                    .text_color(t.warn_text)
                    .child(w)
            }))
            .child(
                div()
                    .id("power-on")
                    .group(crate::widgets::CHOICE)
                    .cursor_pointer()
                    .debug_selector(|| "power-on".into())
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(28.))
                    .child(checkbox(&t, power_on))
                    .child("Power on this virtual machine after creation")
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_power_on(!power_on, cx)
                    })),
            )
            .child(
                div()
                    .id("customize")
                    .group(crate::widgets::CHOICE)
                    .cursor_pointer()
                    .debug_selector(|| "customize".into())
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(28.))
                    .child(checkbox(&t, customize))
                    .child("Edit configuration before starting")
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_customize(!customize, cx)
                    })),
            )
    }

    fn steps_list(&self) -> impl IntoElement {
        let t = self.theme;
        let current = STEPS.iter().position(|(s, _)| *s == self.step).unwrap_or(0);
        div()
            .w(px(210.))
            .flex_none()
            .px(px(12.))
            .py(px(20.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(t.panel)
            .border_r_1()
            .border_color(t.border)
            .child(
                div()
                    .px(px(10.))
                    .pb(px(14.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("New Virtual Machine"),
            )
            .children(STEPS.iter().enumerate().map(|(i, (_, label))| {
                let done = i < current;
                let here = i == current;
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .when(here, |d| d.bg(t.selection).text_color(gpui::white()))
                    .when(!here, |d| d.text_color(t.text_muted))
                    .child(
                        div()
                            .size(px(20.))
                            .flex_none()
                            .rounded_full()
                            .border_1()
                            .border_color(if done || here {
                                t.accent
                            } else {
                                t.border_strong
                            })
                            .when(done, |d| d.bg(t.accent_strong).text_color(gpui::white()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .child(if done {
                                "✓".to_string()
                            } else {
                                (i + 1).to_string()
                            }),
                    )
                    .child(*label)
            }))
    }
}

impl Render for NewVmWizard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let page = match self.step {
            _ if self.chosen.is_some() => {
                // Draw the field first, then put the picked path in it.
                let page = self.install_page(window, cx).into_any_element();
                if let Some(p) = self.chosen.take() {
                    self.set_path(&p, window, cx);
                }
                page
            }
            WizardStep::Install => self.install_page(window, cx).into_any_element(),
            WizardStep::Name => self.name_page(window, cx).into_any_element(),
            WizardStep::Disk => self.disk_page(cx).into_any_element(),
            WizardStep::Network => self.network_page(window, cx).into_any_element(),
            WizardStep::Ready => self.ready_page(cx).into_any_element(),
        };
        let last = self.step == WizardStep::Ready;
        div()
            .size_full()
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
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(self.steps_list())
                            .child(
                                div()
                                    .id("wizard-page")
                                    .debug_selector(|| "wizard-page".into())
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .overflow_y_scrollbar()
                                    .px(px(28.))
                                    .py(px(24.))
                                    .when(self.help, |d| {
                                        d.child(crate::widgets::help_panel(
                                            &t,
                                            "wizard-help-panel",
                                            step_help(self.step).0,
                                            step_help(self.step).1,
                                        ))
                                    })
                                    .child(page),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(16.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(t.border)
                            .child(
                                button(&t, if self.help { "Hide help" } else { "Help" })
                                    .id("wizard-help")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "wizard-help".into())
                                    .tab_ring()
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.help = !this.help;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(8.))
                                    .text_size(text_xs())
                                    .text_color(t.warn_text)
                                    .children(self.error.clone().map(|e| {
                                        div().debug_selector(|| "wizard-error".into()).child(e)
                                    })),
                            )
                            .when(self.step != WizardStep::Install, |d| {
                                d.child(
                                    button(&t, "Back")
                                        .id("wizard-back")
                                        .active(|s| s.opacity(0.75))
                                        .debug_selector(|| "wizard-back".into())
                                        .tab_ring()
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.back(cx)
                                            }),
                                        ),
                                )
                            })
                            .child(if last {
                                primary_button(&t, "Finish")
                                    .id("wizard-finish")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "wizard-finish".into())
                                    .tab_ring()
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.finish(cx)),
                                    )
                            } else {
                                primary_button(&t, "Next")
                                    .id("wizard-next")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "wizard-next".into())
                                    .tab_ring()
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.next(cx)),
                                    )
                            })
                            .child(
                                button(&t, "Cancel")
                                    .id("wizard-cancel")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "wizard-cancel".into())
                                    .tab_ring()
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx)),
                                    ),
                            ),
                    ),
            )
    }
}

fn page_title(title: &'static str) -> impl IntoElement {
    div()
        .text_size(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

/// "Microsoft Windows 11" reads as "Windows 11" on a chip.
fn short_name(name: &str) -> String {
    name.strip_prefix("Microsoft ").unwrap_or(name).to_owned()
}

fn mib_label(mib: u64) -> String {
    if mib.is_multiple_of(1024) {
        format!("{} GiB", mib / 1024)
    } else {
        format!("{mib} MiB")
    }
}

fn bus_label(bus: &vo_model::DiskBus) -> String {
    match bus {
        vo_model::DiskBus::Virtio => "virtio".into(),
        other => other.to_string(),
    }
}

/// The install sources, as the first page lists them.
const SOURCES: [(InstallSource, &str, &str); 4] = [
    (
        InstallSource::Iso,
        "install-iso",
        "Installer disc image (ISO)",
    ),
    (
        InstallSource::DiskImage,
        "install-disk",
        "Existing disk image (qcow2, raw, vmdk, vdi)",
    ),
    (
        InstallSource::Vmware,
        "install-vmware",
        "Import a VMware VM or appliance (.vmx, .ova, .ovf)",
    ),
    (
        InstallSource::Later,
        "install-later",
        "I will install the operating system later",
    ),
];

fn source_key(source: InstallSource) -> &'static str {
    match source {
        InstallSource::Iso => "iso",
        InstallSource::DiskImage => "disk",
        InstallSource::Vmware => "vmx",
        InstallSource::Later => "",
    }
}

/// Help for a step: a title and paragraphs, split on blank lines.
fn step_help(step: WizardStep) -> (&'static str, &'static str) {
    match step {
        WizardStep::Install => (
            "Install from",
            "Pick what the new virtual machine starts from. An installer ISO boots from a virtual DVD drive. An existing disk image (qcow2, raw, VMDK or VDI) becomes the VM's hard disk. A VMware VM or OVA appliance is converted. Choose \"later\" for an empty VM.\n\nWhen virt-oxide recognises the operating system, it picks the firmware, disk bus and network adapter that suit it. \"Create on\" chooses the host the VM lives on.",
        ),
        WizardStep::Name => (
            "Name and location",
            "The name is how the host knows the VM, so it has to be unique there. The disk image is made in the storage pool you pick, named after the VM.",
        ),
        WizardStep::Disk => (
            "Disk",
            "The size is the most the disk can hold. A qcow2 file only takes the space the guest has written, and it keeps snapshots inside the file.\n\nUnder Advanced: virtio is the fastest bus, but Windows needs drivers for it. SATA works with any guest. SCSI uses virtio-scsi, which supports discard. IDE is for very old guests. A raw file is slightly faster than qcow2 but can't hold internal snapshots.",
        ),
        WizardStep::Network => (
            "Network",
            "NAT shares the host's connection through libvirt's default network; the VM can reach out but others can't reach it. A virtual network is any network defined on the host. A bridge (such as br0) puts the VM on your LAN like another computer. Direct attaches to a host interface without a bridge, but the host itself can't reach the VM. User mode needs no setup and suits session connections.\n\nvirtio is the fastest adapter. e1000e works in Windows without extra drivers.",
        ),
        WizardStep::Ready => (
            "Ready to create",
            "Check the summary, then Finish. Under Advanced, pick how the VM runs: under KVM, or emulated by QEMU (TCG) as DOS and Windows 9x need, as a 64-bit or 32-bit PC, and with which CPU.\n\n\"Power on\" starts the VM straight away and opens its console. \"Edit configuration before starting\" opens Settings first and starts the VM when you close them. Everything here can be changed later in Settings.",
        ),
    }
}
