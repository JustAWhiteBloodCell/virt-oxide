//! The main window: menu bar, toolbar, Library, VM tabs, Summary, status bar.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    ClickEvent, Context, Entity, FocusHandle, FontWeight, Hsla, ImageSource, ObjectFit,
    RenderImage, SharedString, StyledImage, Subscription, Window, div, img, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::connection::Driver;
use vo_core::connection::{HostsFile, SavedHost};
use vo_core::firmware::FirmwareCaps;
use vo_core::host::{HostCommand, HostEvent, HostResources, NewVolume};
use vo_core::library::{HostKind, HostNode, HostStatus, host_label_for_uri};
use vo_core::osinfo::OsDb;
use vo_core::summary::VmSummary;
use vo_model::{Domain, PowerState};

use crate::connect::{ConnectDialog, ConnectEvent, TestStatus};
use crate::connections::{ConnRow, ConnectionManager, ConnectionsEvent};
use crate::console::{ConsoleView, ConsoleViewEvent};
use crate::host_3d::{Host3dDialog, Host3dEvent};
use crate::icons::{self, Icon};
use crate::networks::{NetworkEditor, NetworkEditorEvent};
use crate::palette::{CommandPalette, PaletteEvent};
use crate::path_access::{PathAccess, PathAccessDialog, PathAccessEvent};
use crate::pop_out::PopOutWindow;
use crate::settings::{SettingsDialog, SettingsEvent};
use crate::snapshots::{SnapshotEvent, SnapshotManager};
use crate::storage::{StorageEvent, StorageManager};
use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::vm_dialogs::{
    DeleteVmDialog, DeleteVmEvent, RenameVmDialog, RenameVmEvent, TypeTextDialog, TypeTextEvent,
};
use crate::volume_browser::{VolumeBrowser, VolumeBrowserEvent};
use crate::widgets::{button, caps_heading, dot, kv_row, mono};
use crate::wizard::{NewVmWizard, WizardEvent, WizardHost};
use crate::xml_history::{XmlHistoryDialog, XmlHistoryEvent};
use crate::{
    CloseTab, Dismiss, FocusNextControl, FocusPrevControl, GrabConsole, NewVm, NextTab, NextVm,
    OpenPalette, OpenPreferences, OpenSettings, OpenSnapshots, OpenVm, Pause, PopOutVm, PowerOff,
    PowerOn, PreviousTab, PreviousVm, Quit, ResetVm, RestartGuest, SendCtrlAltDel, ShutDown,
    ToggleFullScreen, ToggleLibrary, TypeText,
};
use vo_core::hotkeys::Hotkey;
use vo_core::palette::{Command, PaletteAction};
use vo_core::storage::BrowseKind;
use vo_core::xml_history::XmlHistory;

/// Where the main window sends commands for one host. In the app this is the
/// host's worker thread; tests pass a recorder.
pub trait HostLink {
    fn send(&self, cmd: HostCommand);
}

impl HostLink for vo_core::host::HostWorker {
    fn send(&self, cmd: HostCommand) {
        vo_core::host::HostWorker::send(self, cmd);
    }
}

/// Opens a connection; runs on a host's worker thread.
pub type ConnectFn = Box<dyn FnMut() -> vo_libvirt::Result<Box<dyn vo_libvirt::Hypervisor>> + Send>;

/// Makes a [`ConnectFn`] for a URI. The binary passes one backed by libvirt.
pub type Connector = Rc<dyn Fn(&str) -> ConnectFn>;

/// How often host workers re-list domains to catch changes made elsewhere.
pub const POLL: std::time::Duration = std::time::Duration::from_secs(2);

const MENU_BAR_HEIGHT: f32 = 34.;

/// The library sidebar's width, and how far it can be dragged.
const LIBRARY_WIDTH: f32 = 260.;
const LIBRARY_MIN: f32 = 180.;
const LIBRARY_MAX: f32 = 520.;

use crate::about::{AboutDialog, AboutEvent, PROJECT_URL};

/// A label as an element id: "Power On" is "power-on".
/// Settings key for the tabs open at the last close.
const OPEN_TABS: &str = "open_tabs";

fn slug(label: &str) -> String {
    let mut out = String::new();
    for c in label.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// A VM tab's configuration, as far as the host has told us.
enum TabConfig {
    Loading,
    Loaded(Box<Domain>),
    Failed(String),
}

struct VmTab {
    host: usize,
    name: String,
    config: TabConfig,
    /// Show the Summary page even though a console is open.
    summary: bool,
    /// Show the serial console instead of the graphical one.
    serial: bool,
}

/// Who a Browse… is for.
#[derive(Debug, Clone, Copy)]
enum BrowseFor {
    Wizard,
    /// The CD/DVD drive shown in Settings.
    Settings,
    /// The hard disk shown in Settings.
    SettingsDisk,
}

/// A VM, by host index and name.
type VmKey = (usize, String);

/// One power action the toolbar, the Summary page or a shortcut can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    On,
    Pause,
    Resume,
    ShutDown,
    Off,
}

impl Power {
    fn command(self, name: &str) -> HostCommand {
        let n = name.to_owned();
        match self {
            Self::On => HostCommand::Start(n),
            Self::Pause => HostCommand::Pause(n),
            Self::Resume => HostCommand::Resume(n),
            Self::ShutDown => HostCommand::Shutdown(n),
            Self::Off => HostCommand::PowerOff(n),
        }
    }

    /// Whether the action makes sense for a VM in `state`.
    pub fn allowed(self, state: PowerState) -> bool {
        use PowerState::*;
        match self {
            Self::On => matches!(state, ShutOff | Crashed | Suspended),
            Self::Pause => state == Running,
            Self::Resume => state == Paused,
            Self::ShutDown => state == Running,
            Self::Off => matches!(state, Running | Paused | Crashed),
        }
    }
}

/// A new VM to create, as the wizard finished it.
#[derive(Clone)]
struct Creation {
    host: usize,
    name: String,
    xml: String,
    volumes: Vec<NewVolume>,
    power_on: bool,
    customize: bool,
    unpack: Option<vo_core::ova::Unpack>,
}

/// What waits on QEMU being able to reach an image.
enum AccessPending {
    Create(Creation),
    /// Power on again.
    Start {
        host: usize,
        name: String,
    },
}

/// Opens the main window again, or brings it to the front.
pub type ShowWindow = Rc<dyn Fn(&mut gpui::App)>;

/// Puts the tray icon up and takes it down (the binary's StatusNotifierItem).
pub trait TrayControl {
    /// Puts the icon up, if it isn't; false where the desktop shows none.
    fn put_up(&self) -> bool;
    fn take_down(&self);
}

/// What closing the main window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnClose {
    /// The app runs on behind the tray icon.
    KeepRunning,
    Quit,
}

/// The preference that tints VM Settings by when a running VM takes each
/// setting.
const SETTINGS_TINTS_PREF: &str = "settings_tints";

pub struct MainWindow {
    theme: Theme,
    /// A VM to open once its host lists it (`virt-oxide --open NAME`).
    open_when_listed: Option<(usize, String)>,
    hosts: Vec<HostNode>,
    links: Vec<Option<Rc<dyn HostLink>>>,
    /// Each host's firmware capabilities, once it has told us.
    caps: Vec<Option<FirmwareCaps>>,
    /// Each host's networks and storage pools, once it has told us.
    resources: Vec<Option<HostResources>>,
    /// The open Settings dialog and the host of the VM it edits.
    settings: Option<(usize, Entity<SettingsDialog>, Subscription)>,
    connect: Option<(Entity<ConnectDialog>, Subscription)>,
    connections: Option<(Entity<ConnectionManager>, Subscription)>,
    preferences: Option<(Entity<crate::preferences::Preferences>, Subscription)>,
    wizard: Option<(Entity<NewVmWizard>, Subscription)>,
    /// The open Virtual Network Editor and its host.
    networks: Option<(usize, Entity<NetworkEditor>, Subscription)>,
    storage: Option<(usize, Entity<StorageManager>, Subscription)>,
    /// The open Snapshot Manager and the VM it shows.
    snapshots: Option<(VmKey, Entity<SnapshotManager>, Subscription)>,
    /// The open Configuration History and the VM it shows.
    xml_history: Option<(VmKey, Entity<XmlHistoryDialog>, Subscription)>,
    /// The open command palette.
    palette: Option<(Entity<CommandPalette>, Subscription)>,
    /// The menu-bar menu dropped down, by title.
    open_menu: Option<&'static str>,
    /// The open menu's submenu, by its item's slug.
    open_submenu: Option<String>,
    /// A VM just created to edit before starting: opens Settings once it's
    /// defined. `bool`: power it on after.
    customize_pending: Option<(VmKey, bool)>,
    /// Power on this VM when its Settings close.
    start_after_settings: Option<VmKey>,
    /// Set Up 3D Acceleration, for this host.
    host3d: Option<(usize, Entity<Host3dDialog>, Subscription)>,
    /// Checks whether QEMU can reach local images; `None` doesn't check.
    path_access: Option<Rc<dyn PathAccess>>,
    /// Asking how to let QEMU reach images, before going on with this.
    #[allow(clippy::type_complexity)]
    path_fix: Option<(
        AccessPending,
        Vec<PathBuf>,
        Vec<PathBuf>,
        Entity<PathAccessDialog>,
        Subscription,
    )>,
    /// Just the console, filling the screen (VMware's Full Screen).
    full_screen: bool,
    /// Help > About virt-oxide.
    about: Option<(Entity<AboutDialog>, Subscription)>,
    delete_vm: Option<(VmKey, Entity<DeleteVmDialog>, Subscription)>,
    rename_vm: Option<(VmKey, Entity<RenameVmDialog>, Subscription)>,
    /// VM > Type Text…, for the VM it types into.
    type_text: Option<(VmKey, Entity<TypeTextDialog>, Subscription)>,
    /// Clones asked for, opened in a tab once their host lists them.
    cloning: Vec<VmKey>,
    /// Renames sent, as (host, old, new): the tab takes the new name once
    /// the host lists it.
    renaming: Vec<(usize, String, String)>,
    library_open: bool,
    library_width: f32,
    /// Toolbar buttons show their names beside their icons.
    toolbar_labels: bool,
    /// VM Settings tints each setting by when a running VM takes it.
    settings_tints: bool,
    /// A grabbed console takes the desktop's shortcuts for the guest;
    /// shared with every console.
    system_keys: Rc<Cell<bool>>,
    /// Each VM's console scaling (View > Autofit Guest, Stretch Guest,
    /// Sharp Pixels).
    console_scaling: vo_core::scaling::PerVm,
    /// What new VMs join on each host (Preferences > Networking).
    default_networks: vo_core::default_network::PerHost,
    /// The pointer leaving a console takes the keyboard back (VMware's
    /// "Ungrab when cursor leaves window"); off unless asked for. Shared
    /// with every console.
    release_on_leave: Rc<Cell<bool>>,
    /// This window while a menu or dialog is open in it; shared with every
    /// console, so a key typed then isn't the guest's.
    covered: Rc<Cell<Option<gpui::WindowId>>>,
    /// Preferences > Input: a grabbed tablet console hides the host
    /// pointer over it.
    hide_host_pointer: Rc<Cell<bool>>,
    /// The library's edge is being dragged.
    resizing_library: bool,
    /// Browse… over the wizard or Settings, for a host's images.
    browser: Option<(usize, Entity<VolumeBrowser>, Subscription)>,
    /// Where a library VM was right-clicked: its VM menu shows there.
    context_menu: Option<gpui::Point<gpui::Pixels>>,
    /// Where the USB menu (the host's devices for the open VM) shows.
    usb_menu: bool,
    /// The VM tab that was right-clicked, and where: its tab menu shows
    /// there.
    tab_menu: Option<(usize, gpui::Point<gpui::Pixels>)>,
    /// The tab strip's sideways scroll, once there are more tabs than fit.
    tab_scroll: gpui::ScrollHandle,
    /// The active tab and tab count the strip last scrolled into view, so
    /// it brings a newly shown tab into view without undoing the user's
    /// own scrolling at every redraw.
    tab_revealed: Cell<Option<(Option<usize>, usize)>>,
    /// The library host that was right-clicked, and where: its host menu
    /// shows there.
    host_menu: Option<(usize, gpui::Point<gpui::Pixels>)>,
    prefs: Option<vo_core::prefs::Prefs>,
    /// Where each VM's saved definitions are kept, shared with the host
    /// workers; `None` keeps no history.
    history_store: Option<XmlHistory>,
    /// Folders .ova disks were unpacked to, removed once their VM is
    /// defined (or failed to be).
    unpacked: HashMap<VmKey, String>,
    /// libosinfo's OS database, for the New VM wizard.
    os_db: Arc<OsDb>,
    /// Each host's URI, for hosts added by URI (not demo fixtures).
    uris: Vec<Option<String>>,
    connector: Option<Connector>,
    hosts_file: Option<HostsFile>,
    /// Hosts in the order the library shows them, by index.
    host_order: Vec<usize>,
    /// Hosts taken out of the library. Their indexes stay, unused.
    removed: HashSet<usize>,
    /// Whether each host connects when virt-oxide starts.
    autoconnect: Vec<bool>,
    /// Each host's connection count: events from an older connection
    /// (one since disconnected) are dropped.
    generation: Vec<u64>,
    /// Hosts folded shut in the library, by URI.
    collapsed: HashSet<String>,
    /// The tray icon is up, so the window can hide and come back.
    tray: bool,
    tray_control: Option<Rc<dyn TrayControl>>,
    tray_icon: vo_core::tray::TrayIcon,
    close_action: vo_core::tray::CloseAction,
    /// Opens the main window again, or brings it to the front; set by
    /// the app, which owns that window.
    show_window: Option<ShowWindow>,
    /// Tabs open when virt-oxide last closed, by host URI and VM name,
    /// reopened as their hosts list the VMs.
    restore_tabs: Vec<(String, String)>,
    /// Last screenshot of each VM, by (host, name).
    screens: HashMap<(usize, String), Arc<RenderImage>>,
    /// VM tabs shown in windows of their own.
    popped: HashMap<VmKey, gpui::WindowHandle<PopOutWindow>>,
    /// Pop-out windows asked for and not yet open.
    opening: HashSet<VmKey>,
    /// Recent usage of running VMs in open tabs.
    usage: HashMap<VmKey, vo_core::usage::UsageHistory>,
    /// Serial consoles of open tabs.
    serials: HashMap<VmKey, (Entity<crate::serial::SerialView>, Subscription)>,
    /// Live consoles of open tabs.
    consoles: HashMap<VmKey, (Entity<ConsoleView>, Subscription)>,
    /// Consoles asked of a host and not yet answered.
    console_pending: HashSet<VmKey>,
    /// Running VMs whose console closed or failed: not reopened by itself
    /// until the VM stops, or the user asks.
    console_off: HashSet<VmKey>,
    /// Serial consoles asked for and not yet open.
    serial_pending: HashSet<VmKey>,
    /// Running VMs whose display isn't VNC, with what it is (`spice`, or
    /// empty for none). The Summary explains and offers to add VNC.
    no_vnc: HashMap<VmKey, String>,
    /// Running VMs switched from SPICE OpenGL to off-screen 3D, waiting
    /// for their next power on.
    gl_switched: HashSet<VmKey>,
    /// VMs going back to a snapshot: libvirt restarts QEMU, so their
    /// console drops and should reconnect rather than stay closed.
    reverting: HashSet<VmKey>,
    /// Open VM tabs. Index 0 in the tab strip is always Home.
    tabs: Vec<VmTab>,
    /// `None` means Home.
    active: Option<usize>,
    /// Last error from a host, shown in the status bar until the next action.
    notice: Option<String>,
    /// The notice's whole text is showing.
    notice_open: bool,
    focus: FocusHandle,
    /// Holds the open dialog, and the file browser over it: Tab stays
    /// among the controls of the one on top.
    modal_focus: FocusHandle,
    browser_focus: FocusHandle,
    /// Puts the keyboard back when what had it goes ([`Self::keep_focus`]).
    focus_lost: Option<Subscription>,
}

impl MainWindow {
    pub fn new(hosts: Vec<HostNode>, cx: &mut Context<Self>) -> Self {
        Self {
            theme: Theme::dark(),
            links: hosts.iter().map(|_| None).collect(),
            caps: hosts.iter().map(|_| None).collect(),
            resources: hosts.iter().map(|_| None).collect(),
            uris: hosts.iter().map(|_| None).collect(),
            settings: None,
            connect: None,
            connections: None,
            preferences: None,
            wizard: None,
            snapshots: None,
            xml_history: None,
            palette: None,
            open_menu: None,
            open_submenu: None,
            customize_pending: None,
            start_after_settings: None,
            path_access: None,
            host3d: None,
            path_fix: None,
            full_screen: false,
            about: None,
            delete_vm: None,
            rename_vm: None,
            type_text: None,
            cloning: Vec::new(),
            renaming: Vec::new(),
            context_menu: None,
            tab_menu: None,
            tab_scroll: gpui::ScrollHandle::new(),
            tab_revealed: Cell::new(None),
            host_menu: None,
            usb_menu: false,
            browser: None,
            library_open: true,
            toolbar_labels: false,
            settings_tints: true,
            system_keys: Rc::new(Cell::new(true)),
            console_scaling: Default::default(),
            default_networks: Default::default(),
            release_on_leave: Rc::new(Cell::new(false)),
            covered: Rc::new(Cell::new(None)),
            hide_host_pointer: Rc::new(Cell::new(false)),
            library_width: LIBRARY_WIDTH,
            resizing_library: false,
            prefs: None,
            history_store: None,
            networks: None,
            storage: None,
            unpacked: HashMap::new(),
            os_db: Arc::new(OsDb::builtin()),
            connector: None,
            hosts_file: None,
            host_order: (0..hosts.len()).collect(),
            removed: HashSet::new(),
            autoconnect: hosts.iter().map(|_| true).collect(),
            generation: hosts.iter().map(|_| 0).collect(),
            collapsed: HashSet::new(),
            tray: false,
            tray_control: None,
            tray_icon: Default::default(),
            close_action: Default::default(),
            show_window: None,
            restore_tabs: Vec::new(),
            screens: HashMap::new(),
            consoles: HashMap::new(),
            serials: HashMap::new(),
            usage: HashMap::new(),
            popped: HashMap::new(),
            opening: HashSet::new(),
            console_pending: HashSet::new(),
            console_off: HashSet::new(),
            serial_pending: HashSet::new(),
            no_vnc: HashMap::new(),
            gl_switched: HashSet::new(),
            reverting: HashSet::new(),
            hosts,
            tabs: Vec::new(),
            active: None,
            notice: None,
            notice_open: false,
            focus: cx.focus_handle(),
            modal_focus: cx.focus_handle(),
            browser_focus: cx.focus_handle(),
            focus_lost: None,
            open_when_listed: None,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Routes commands for host `host` (an index into the library) to `link`.
    pub fn set_link(&mut self, host: usize, link: Rc<dyn HostLink>) {
        self.links[host] = Some(link);
    }

    /// Starts a worker thread for host `host` and feeds its events into this
    /// window. `connect` runs on the worker thread. The window keeps the
    /// worker alive; dropping the window stops it.
    pub fn attach_worker(
        &mut self,
        host: usize,
        connect: impl FnMut() -> vo_libvirt::Result<Box<dyn vo_libvirt::Hypervisor>> + Send + 'static,
        poll: Option<std::time::Duration>,
        cx: &mut Context<Self>,
    ) {
        use futures::StreamExt;
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let worker = vo_core::host::HostWorker::spawn_with(
            connect,
            poll,
            self.history_store.clone(),
            move |ev| {
                let _ = tx.unbounded_send(ev);
            },
        );
        self.set_link(host, Rc::new(worker));
        let generation = self.generation.get(host).copied().unwrap_or(0);
        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                let current = this.update(cx, |w, cx| {
                    let current = w.generation.get(host).copied().unwrap_or(0) == generation;
                    if current {
                        w.apply(host, ev, cx);
                    }
                    current
                });
                if !matches!(current, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Keeps each VM's definitions in `store` before and after every save.
    /// Set it before attaching workers.
    pub fn set_xml_history(&mut self, store: XmlHistory) {
        self.history_store = Some(store);
    }

    /// Opens Configuration History for the active tab's VM.
    pub fn open_xml_history(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let key = (self.tabs[i].host, self.tabs[i].name.clone());
        let running = matches!(
            self.vm_state(key.0, &key.1),
            Some(PowerState::Running | PowerState::Paused)
        );
        let enabled = self.history_store.as_ref().is_some_and(|h| h.enabled());
        let dialog = cx.new(|_| XmlHistoryDialog::new(&key.1, running, enabled).with_local_time());
        let k = key.clone();
        let sub = cx.subscribe(&dialog, move |this, _, ev: &XmlHistoryEvent, cx| {
            let (host, name) = k.clone();
            match ev.clone() {
                XmlHistoryEvent::Restore(id) => {
                    this.send(host, HostCommand::RestoreXml { name, id })
                }
                XmlHistoryEvent::SetEnabled(on) => {
                    if let Some(h) = &this.history_store {
                        h.set_enabled(on);
                    }
                }
                XmlHistoryEvent::Close => {
                    this.xml_history = None;
                    cx.notify();
                }
            }
        });
        self.send(key.0, HostCommand::FetchXmlHistory(key.1.clone()));
        self.xml_history = Some((key, dialog, sub));
        cx.notify();
    }

    /// Opens the command palette over the window, its search field
    /// focused.
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self
            .active
            .map(|i| (self.tabs[i].host, self.tabs[i].name.as_str()));
        let items = vo_core::palette::items_with(&self.hosts, active, &crate::hotkeys::current(cx));
        let palette = cx.new(|cx| CommandPalette::new(items, window, cx));
        palette.update(cx, |p, cx| p.focus(window, cx));
        let sub = cx.subscribe_in(
            &palette,
            window,
            |this, _, ev: &PaletteEvent, window, cx| {
                this.palette = None;
                if let PaletteEvent::Run(action) = ev {
                    this.run_palette(action.clone(), window, cx);
                }
                let focus = this.focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            },
        );
        self.palette = Some((palette, sub));
        cx.notify();
    }

    /// Where choices like the theme are remembered.
    pub fn set_prefs(&mut self, prefs: vo_core::prefs::Prefs) {
        if let Some(w) = prefs
            .get("library_width")
            .and_then(|w| w.parse::<f32>().ok())
        {
            self.library_width = w.clamp(LIBRARY_MIN, LIBRARY_MAX);
        }
        self.toolbar_labels = prefs.get("toolbar_labels").as_deref() == Some("true");
        self.settings_tints = prefs.get(SETTINGS_TINTS_PREF).as_deref() != Some("false");
        self.system_keys
            .set(prefs.get("system_keys").as_deref() != Some("false"));
        if let Some(text) = prefs.get(vo_core::scaling::PREF) {
            self.console_scaling = vo_core::scaling::PerVm::decode(&text);
        }
        if let Some(text) = prefs.get(vo_core::default_network::PREF) {
            self.default_networks = vo_core::default_network::PerHost::decode(&text);
        }
        self.release_on_leave
            .set(prefs.get("release_on_leave").as_deref() == Some("true"));
        self.hide_host_pointer
            .set(prefs.get("hide_host_pointer").as_deref() == Some("true"));
        if let Some(c) = prefs
            .get(vo_core::tray::ICON_PREF)
            .and_then(|v| vo_core::tray::TrayIcon::from_name(&v))
        {
            self.tray_icon = c;
        }
        if let Some(c) = prefs
            .get(vo_core::tray::CLOSE_PREF)
            .and_then(|v| vo_core::tray::CloseAction::from_name(&v))
        {
            self.close_action = c;
        }
        if let Some(open) = prefs.get("library_open") {
            self.library_open = open != "false";
        }
        if let Some(t) = prefs.get(OPEN_TABS) {
            self.restore_tabs = t
                .split('\t')
                .filter_map(|e| e.split_once(' '))
                .map(|(u, n)| (u.to_owned(), n.to_owned()))
                .collect();
        }
        if let Some(c) = prefs.get("library_collapsed") {
            self.collapsed = c.split_whitespace().map(str::to_owned).collect();
        }
        self.prefs = Some(prefs);
    }

    pub fn toolbar_labels(&self) -> bool {
        self.toolbar_labels
    }

    /// Whether a grabbed console takes the desktop's shortcuts (Super,
    /// Alt+Tab) for the guest. On unless turned off, as in VMware.
    pub fn system_keys(&self) -> bool {
        self.system_keys.get()
    }

    /// The URI host `host`'s default network is kept under: the one it
    /// was added by, else its local driver's.
    fn network_key(&self, host: usize) -> Option<String> {
        if let Some(uri) = self.uris.get(host).cloned().flatten() {
            return Some(uri);
        }
        Some(
            match self.hosts.get(host)?.kind {
                HostKind::System => "qemu:///system",
                HostKind::Session => "qemu:///session",
                HostKind::Bhyve => "bhyve:///system",
                HostKind::Ssh => return None,
            }
            .into(),
        )
    }

    /// What new VMs on host `host` join, when it has a default network
    /// set (`Some(None)`: no adapter).
    pub fn default_network(&self, host: usize) -> Option<Option<vo_model::NetSource>> {
        let key = self.network_key(host)?;
        self.default_networks.get(&key).cloned()
    }

    /// Sets what new VMs on host `host` join; `None` makes it automatic.
    pub fn set_default_network(
        &mut self,
        host: usize,
        network: Option<Option<vo_model::NetSource>>,
    ) {
        let Some(key) = self.network_key(host) else {
            return;
        };
        self.default_networks.set(&key, network);
        if let Some(p) = &self.prefs {
            p.set(
                vo_core::default_network::PREF,
                &self.default_networks.encode(),
            );
        }
    }

    /// VM `key`'s console scaling.
    fn vm_scaling(&self, key: &VmKey) -> vo_core::scaling::Scaling {
        let uri = self.uris.get(key.0).cloned().flatten().unwrap_or_default();
        self.console_scaling.get(&uri, &key.1)
    }

    /// The open VM's console scaling.
    pub fn active_scaling(&self) -> vo_core::scaling::Scaling {
        self.active
            .map(|i| self.vm_scaling(&(self.tabs[i].host, self.tabs[i].name.clone())))
            .unwrap_or_default()
    }

    /// Changes the open VM's console scaling, remembers it, and has its
    /// console (in a window of its own too) draw that way.
    pub fn change_scaling(
        &mut self,
        f: impl FnOnce(&mut vo_core::scaling::Scaling),
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.active else { return };
        let key = (self.tabs[i].host, self.tabs[i].name.clone());
        let mut s = self.vm_scaling(&key);
        f(&mut s);
        let uri = self.uris.get(key.0).cloned().flatten().unwrap_or_default();
        self.console_scaling.set(&uri, &key.1, s);
        if let Some(p) = &self.prefs {
            p.set(vo_core::scaling::PREF, &self.console_scaling.encode());
        }
        if let Some((c, _)) = self.consoles.get(&key) {
            c.update(cx, |c, cx| c.set_scaling(s, cx));
        }
        cx.notify();
    }

    /// Asks the open VM's guest once for its console's size.
    pub fn fit_guest_now(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let key = (self.tabs[i].host, self.tabs[i].name.clone());
        if let Some((c, _)) = self.consoles.get(&key) {
            c.update(cx, |c, _| c.fit_guest_now());
        }
    }

    pub fn toggle_system_keys(&mut self, cx: &mut Context<Self>) {
        self.set_system_keys(!self.system_keys.get(), cx);
    }

    pub fn set_system_keys(&mut self, on: bool, cx: &mut Context<Self>) {
        self.system_keys.set(on);
        if let Some(p) = &self.prefs {
            p.set("system_keys", if on { "true" } else { "false" });
        }
        // A grabbed console takes or gives back the keys at once, in a
        // popped-out window too.
        for (c, _) in self.consoles.values() {
            c.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    pub fn settings_tints(&self) -> bool {
        self.settings_tints
    }

    pub fn set_settings_tints(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings_tints = on;
        if let Some(p) = &self.prefs {
            p.set(SETTINGS_TINTS_PREF, if on { "true" } else { "false" });
        }
        cx.notify();
    }

    pub fn toggle_toolbar_labels(&mut self, cx: &mut Context<Self>) {
        self.set_toolbar_labels(!self.toolbar_labels, cx);
    }

    pub fn set_toolbar_labels(&mut self, on: bool, cx: &mut Context<Self>) {
        self.toolbar_labels = on;
        if let Some(p) = &self.prefs {
            p.set(
                "toolbar_labels",
                if self.toolbar_labels { "true" } else { "false" },
            );
        }
        cx.notify();
    }

    pub fn library_open(&self) -> bool {
        self.library_open
    }

    pub fn library_width(&self) -> f32 {
        self.library_width
    }

    /// Hides the library sidebar to a thin strip, or shows it again.
    pub fn toggle_library(&mut self, cx: &mut Context<Self>) {
        self.library_open = !self.library_open;
        if let Some(p) = &self.prefs {
            p.set(
                "library_open",
                if self.library_open { "true" } else { "false" },
            );
        }
        cx.notify();
    }

    fn drag_library(&mut self, x: gpui::Pixels, cx: &mut Context<Self>) {
        self.library_width = f32::from(x).round().clamp(LIBRARY_MIN, LIBRARY_MAX);
        cx.notify();
    }

    fn end_library_drag(&mut self, cx: &mut Context<Self>) {
        if !self.resizing_library {
            return;
        }
        self.resizing_library = false;
        if let Some(p) = &self.prefs {
            p.set("library_width", &format!("{}", self.library_width));
        }
        cx.notify();
    }

    /// Uses the light, dark or desktop's look, remembered for next time.
    pub fn set_theme(&mut self, choice: crate::theme::ThemeChoice, cx: &mut Context<Self>) {
        crate::theme::set_choice(choice, cx);
        if let Some(p) = &self.prefs {
            p.set("theme", choice.name());
        }
        cx.notify();
    }

    /// Light to dark or back, for every window, remembered for next time.
    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        use crate::theme::Appearance;
        let next = match crate::theme::appearance(cx) {
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::Dark,
        };
        self.set_theme(next.into(), cx);
        cx.notify();
    }

    /// Esc: closes what is on top, the way its Cancel or Close button
    /// would: the palette, a file browser, a menu, then the open dialog
    /// (in the order [`Self::modal`] draws them). A dialog with an inner
    /// list or form open closes that first. With nothing open the key
    /// goes on.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        use crate::connections::ConnectionsEvent;
        use crate::preferences::PreferencesEvent;
        if self.palette.is_some() {
            return self.close_palette(cx);
        }
        if let Some((_, b, _)) = &self.browser {
            return b.update(cx, |_, cx| cx.emit(VolumeBrowserEvent::Cancel));
        }
        if self.menu_showing() {
            self.open_menu = None;
            self.open_submenu = None;
            self.tab_menu = None;
            self.host_menu = None;
            self.context_menu = None;
            self.usb_menu = false;
            return cx.notify();
        }
        if let Some((_, d, _)) = &self.host3d {
            d.update(cx, |d, cx| d.escape(cx));
        } else if let Some((_, _, _, d, _)) = &self.path_fix {
            d.update(cx, |d, cx| d.escape(cx));
        } else if let Some((d, _)) = &self.wizard {
            d.update(cx, |d, cx| d.escape(cx));
        } else if let Some((_, d, _)) = &self.settings {
            d.update(cx, |d, cx| d.escape(cx));
        } else if let Some((_, d, _)) = &self.networks {
            d.update(cx, |d, cx| d.cancel(cx));
        } else if let Some((_, d, _)) = &self.storage {
            d.update(cx, |d, cx| d.escape(cx));
        } else if let Some((_, d, _)) = &self.snapshots {
            d.update(cx, |d, cx| d.escape(cx));
        } else if let Some((_, d, _)) = &self.xml_history {
            d.update(cx, |_, cx| cx.emit(XmlHistoryEvent::Close));
        } else if let Some((_, d, _)) = &self.delete_vm {
            d.update(cx, |_, cx| cx.emit(DeleteVmEvent::Cancel));
        } else if let Some((_, d, _)) = &self.rename_vm {
            d.update(cx, |_, cx| cx.emit(RenameVmEvent::Cancel));
        } else if let Some((_, d, _)) = &self.type_text {
            d.update(cx, |_, cx| cx.emit(TypeTextEvent::Cancel));
        } else if let Some((d, _)) = &self.connect {
            d.update(cx, |_, cx| cx.emit(ConnectEvent::Close));
        } else if let Some((d, _)) = &self.connections {
            d.update(cx, |_, cx| cx.emit(ConnectionsEvent::Close));
        } else if let Some((d, _)) = &self.preferences {
            d.update(cx, |_, cx| cx.emit(PreferencesEvent::Cancel));
        } else if let Some((d, _)) = &self.about {
            d.update(cx, |_, cx| cx.emit(AboutEvent::Close));
        } else {
            cx.propagate();
        }
    }

    /// Tab (or Shift+Tab with `forward` false): the next control in the
    /// dialog on top, round to the first after the last. With no dialog
    /// open the key goes on.
    fn move_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let layer = if self.browser.is_some() {
            self.browser_focus.clone()
        } else if self.modal().is_some() {
            self.modal_focus.clone()
        } else {
            return cx.propagate();
        };
        let start = window.focused(cx);
        // The window's tab order runs through the controls behind the
        // dialog too: step past them.
        for _ in 0..1000 {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            if layer.contains_focused(window, cx) && !layer.is_focused(window) {
                return;
            }
            if window.focused(cx) == start {
                return;
            }
        }
    }

    /// When the control that had the keyboard goes away (Enter on Rename
    /// swaps it for a field, Cancel closes its dialog), the open dialog, or
    /// else the window, takes it, so Tab, Esc and the shortcuts still work.
    fn keep_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.browser.is_some() {
            &self.browser_focus
        } else if self.modal().is_some() {
            &self.modal_focus
        } else {
            &self.focus
        };
        window.focus(to, cx);
    }

    /// Whether the keyboard is on one of the open dialog's controls.
    pub fn dialog_has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.modal_focus.contains_focused(window, cx) && !self.modal_focus.is_focused(window)
    }

    /// Whether a menu (menu bar, right-click, USB) is dropped down.
    fn menu_showing(&self) -> bool {
        self.open_menu.is_some()
            || self.tab_menu.is_some()
            || self.host_menu.is_some()
            || self.context_menu.is_some()
            || self.usb_menu
    }

    pub fn close_palette(&mut self, cx: &mut Context<Self>) {
        self.palette = None;
        cx.notify();
    }

    pub fn full_screen(&self) -> bool {
        self.full_screen
    }

    /// Shows only the open console, with the window full screen, or
    /// goes back. Only a console goes full screen.
    pub fn toggle_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = !self.full_screen && self.active_console().is_some();
        self.set_full_screen(on, window);
        cx.notify();
    }

    fn set_full_screen(&mut self, on: bool, window: &mut Window) {
        self.full_screen = on;
        if window.is_fullscreen() != on {
            window.toggle_fullscreen();
        }
    }

    /// The menu-bar menu that's open, by title.
    pub fn open_menu(&self) -> Option<&'static str> {
        self.open_menu
    }

    /// Whether a library VM's right-click menu is showing.
    pub fn context_menu_open(&self) -> bool {
        self.context_menu.is_some()
    }

    /// Whether a VM tab's right-click menu is showing.
    pub fn tab_menu_open(&self) -> bool {
        self.tab_menu.is_some()
    }

    /// Shows VM tab `i`'s right-click menu at `at`.
    pub fn open_tab_menu(
        &mut self,
        i: usize,
        at: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if i >= self.tabs.len() {
            return;
        }
        self.open_menu = None;
        self.open_submenu = None;
        self.context_menu = None;
        self.usb_menu = false;
        self.host_menu = None;
        self.tab_menu = Some((i, at));
        cx.notify();
    }

    /// Whether a library host's right-click menu is showing.
    pub fn host_menu_open(&self) -> bool {
        self.host_menu.is_some()
    }

    /// Shows library host `host`'s right-click menu at `at`.
    pub fn open_host_menu(
        &mut self,
        host: usize,
        at: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if host >= self.hosts.len() || self.removed.contains(&host) {
            return;
        }
        self.open_menu = None;
        self.open_submenu = None;
        self.context_menu = None;
        self.usb_menu = false;
        self.tab_menu = None;
        self.host_menu = Some((host, at));
        cx.notify();
    }

    /// The open host menu's items: id, label, whether it can be picked,
    /// and whether it shows a tick.
    fn host_menu_entries(&self) -> Vec<(&'static str, &'static str, bool, Option<bool>)> {
        let Some((h, _)) = self.host_menu else {
            return Vec::new();
        };
        let Some(pos) = self.host_order.iter().position(|&o| o == h) else {
            return Vec::new();
        };
        let status = self.hosts[h].status;
        let saved = self.uris[h].is_some();
        vec![
            (
                "new-vm",
                "New Virtual Machine…",
                status == HostStatus::Connected && self.links[h].is_some(),
                None,
            ),
            (
                "connect",
                if status == HostStatus::Offline {
                    "Reconnect"
                } else {
                    "Connect"
                },
                matches!(status, HostStatus::Disconnected | HostStatus::Offline),
                None,
            ),
            (
                "disconnect",
                "Disconnect",
                // A lost host keeps trying until it's told to stop.
                status != HostStatus::Disconnected,
                None,
            ),
            (
                "autoconnect",
                "Connect at Start",
                saved,
                Some(self.autoconnect[h]),
            ),
            ("move-up", "Move Up", pos > 0, None),
            (
                "move-down",
                "Move Down",
                pos + 1 < self.host_order.len(),
                None,
            ),
            ("remove", "Remove from Library", true, None),
        ]
    }

    /// The open host menu's items by id, and whether each can be picked.
    pub fn host_menu_items(&self) -> Vec<(&'static str, bool)> {
        self.host_menu_entries()
            .into_iter()
            .map(|(id, _, on, _)| (id, on))
            .collect()
    }

    /// Runs host menu item `id` on host `h`.
    fn run_host_menu(&mut self, h: usize, id: &str, cx: &mut Context<Self>) {
        self.host_menu = None;
        match id {
            "new-vm" => self.open_new_vm_on(Some(h), cx),
            "connect" => self.connect_host(h, cx),
            "disconnect" => self.disconnect_host(h, cx),
            "autoconnect" => {
                let on = !self.autoconnect[h];
                self.set_autoconnect(h, on, cx)
            }
            "move-up" => self.move_host(h, -1, cx),
            "move-down" => self.move_host(h, 1, cx),
            "remove" => self.remove_host(h, cx),
            _ => {}
        }
        cx.notify();
    }

    /// The right-clicked host's menu.
    fn host_dropdown(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (h, _) = self.host_menu?;
        let entries = self.host_menu_entries();
        if entries.is_empty() {
            return None;
        }
        let t = self.theme;
        Some(
            self.menu_list(cx)
                .min_w(px(220.))
                .on_mouse_down_out(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                    this.host_menu = None;
                    cx.notify();
                }))
                .children(entries.into_iter().map(|(item, label, enabled, tick)| {
                    let id = format!("host-menu-{item}");
                    div()
                        .when(
                            matches!(item, "connect" | "autoconnect" | "move-up" | "remove"),
                            |d| d.border_t_1().border_color(t.border).mt(px(4.)).pt(px(4.)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(id.clone()))
                                .debug_selector(move || id.clone())
                                .mx(px(4.))
                                .px(px(8.))
                                .h(px(26.))
                                .rounded(px(4.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .when(!enabled, |d| d.text_color(t.text_muted.opacity(0.6)))
                                .when(enabled, |d| d.hover(|d| d.bg(t.selection)))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if enabled {
                                        this.run_host_menu(h, item, cx);
                                    }
                                }))
                                .when_some(tick, |d, on| {
                                    d.child(div().w(px(12.)).flex_none().child(if on {
                                        "✓"
                                    } else {
                                        ""
                                    }))
                                })
                                .when(tick.is_none(), |d| d.child(div().w(px(12.)).flex_none()))
                                .child(label),
                        )
                })),
        )
    }

    /// The open tab menu's items: id, label and whether it can be picked.
    fn tab_menu_entries(&self) -> Vec<(&'static str, &'static str, bool)> {
        let Some((i, _)) = self.tab_menu else {
            return Vec::new();
        };
        let Some(tab) = self.tabs.get(i) else {
            return Vec::new();
        };
        let popped = self.popped.contains_key(&(tab.host, tab.name.clone()));
        let n = self.tabs.len();
        vec![
            (
                "pop-out",
                if popped {
                    "Bring Back to Tab"
                } else {
                    "Open in New Window"
                },
                true,
            ),
            ("close", "Close Tab", true),
            ("close-others", "Close Other Tabs", n > 1),
            ("close-left", "Close Tabs to the Left", i > 0),
            ("close-right", "Close Tabs to the Right", i + 1 < n),
        ]
    }

    /// The open tab menu's items by id, and whether each can be picked.
    pub fn tab_menu_items(&self) -> Vec<(&'static str, bool)> {
        self.tab_menu_entries()
            .into_iter()
            .map(|(id, _, on)| (id, on))
            .collect()
    }

    /// Runs tab menu item `id` on tab `i`.
    fn run_tab_menu(&mut self, i: usize, id: &str, cx: &mut Context<Self>) {
        self.tab_menu = None;
        let Some(tab) = self.tabs.get(i) else {
            return;
        };
        let (host, name) = (tab.host, tab.name.clone());
        match id {
            "pop-out" => {
                if self.popped.contains_key(&(host, name.clone())) {
                    self.dock(host, &name, cx);
                } else {
                    self.pop_out(host, &name, cx);
                }
            }
            "close" => self.close_tab(i, cx),
            "close-others" => self.close_tabs_beside(i, |j| j != i, cx),
            "close-left" => self.close_tabs_beside(i, |j| j < i, cx),
            "close-right" => self.close_tabs_beside(i, |j| j > i, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Closes the VM tabs `doomed` picks, keeping tab `i`. If the tab that
    /// was showing closes, tab `i` shows instead, as browsers do.
    pub fn close_tabs_beside(
        &mut self,
        i: usize,
        doomed: impl Fn(usize) -> bool,
        cx: &mut Context<Self>,
    ) {
        let Some(keep) = self.tabs.get(i).map(|t| (t.host, t.name.clone())) else {
            return;
        };
        let showing = self
            .active
            .map(|a| (self.tabs[a].host, self.tabs[a].name.clone()));
        for j in (0..self.tabs.len()).rev().filter(|&j| doomed(j)) {
            self.close_tab(j, cx);
        }
        let at = |k: &VmKey| {
            self.tabs
                .iter()
                .position(|t| t.host == k.0 && t.name == k.1)
        };
        self.active = match showing {
            None => None,
            Some(k) => at(&k).or_else(|| at(&keep)),
        };
        cx.notify();
    }

    /// The right-clicked tab's menu.
    fn tab_dropdown(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (i, _) = self.tab_menu?;
        let entries = self.tab_menu_entries();
        if entries.is_empty() {
            return None;
        }
        let t = self.theme;
        Some(
            self.menu_list(cx)
                .min_w(px(220.))
                .on_mouse_down_out(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                    this.tab_menu = None;
                    cx.notify();
                }))
                .children(entries.into_iter().map(|(item, label, enabled)| {
                    let id = format!("tab-menu-{item}");
                    div()
                        // Opening in a window is set apart from closing.
                        .when(item == "close", |d| {
                            d.border_t_1().border_color(t.border).mt(px(4.)).pt(px(4.))
                        })
                        .child(
                            div()
                                .id(SharedString::from(id.clone()))
                                .debug_selector(move || id.clone())
                                .mx(px(4.))
                                .px(px(8.))
                                .h(px(26.))
                                .rounded(px(4.))
                                .flex()
                                .items_center()
                                .when(!enabled, |d| d.text_color(t.text_muted.opacity(0.6)))
                                .when(enabled, |d| d.hover(|d| d.bg(t.selection)))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if enabled {
                                        this.run_tab_menu(i, item, cx);
                                    }
                                }))
                                .child(label),
                        )
                })),
        )
    }

    pub fn set_open_menu(&mut self, title: Option<&'static str>, cx: &mut Context<Self>) {
        self.open_menu = title;
        self.open_submenu = None;
        cx.notify();
    }

    /// Opens the open menu's submenu under the item `slug` ("send-key").
    pub fn set_open_submenu(&mut self, slug: Option<&str>, cx: &mut Context<Self>) {
        self.open_submenu = slug.map(str::to_owned);
        cx.notify();
    }

    /// The menu bar's menus as they are now.
    pub fn menus(&self, cx: &gpui::App) -> Vec<vo_core::menu::Menu> {
        vo_core::menu::menus(&self.menu_context(cx))
    }

    fn menu_context(&self, cx: &gpui::App) -> vo_core::menu::MenuContext {
        vo_core::menu::MenuContext {
            vm_state: self.active_state(),
            tabs: self.tabs.iter().map(|t| t.name.clone()).collect(),
            active_tab: self.active,
            library_open: self.library_open,
            toolbar_labels: self.toolbar_labels,
            system_keys: self.system_keys(),
            scaling: self.active_scaling(),
            guest_resizes: self
                .active
                .and_then(|i| {
                    let key = (self.tabs[i].host, self.tabs[i].name.clone());
                    self.consoles.get(&key).map(|(c, _)| c.clone())
                })
                .is_some_and(|c| c.read(cx).can_resize_guest()),
            hotkeys: crate::hotkeys::current(cx),
            autostart: self.active_autostart(),
            tray: self.tray,
            serial: self.serial_available(),
            serial_shown: self.active.is_some_and(|i| self.tabs[i].serial),
            popped_out: self.active.is_some_and(|i| {
                self.popped
                    .contains_key(&(self.tabs[i].host, self.tabs[i].name.clone()))
            }),
        }
    }

    pub fn palette(&self) -> Option<Entity<CommandPalette>> {
        self.palette.as_ref().map(|(p, _)| p.clone())
    }

    fn run_palette(&mut self, action: PaletteAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            PaletteAction::OpenVm { host, name } => self.request_open(host, &name, cx),
            PaletteAction::Run(c) => match c {
                Command::NewVm => self.open_new_vm(cx),
                Command::OpenVm => self.open_vm_file(window, cx),
                Command::ConnectHost => self.open_connect(window, cx),
                Command::ConnectionManager => self.open_connections(window, cx),
                Command::NetworkEditor => self.open_networks(window, cx),
                Command::StorageManager => self.open_storage(window, cx),
                Command::Setup3d => {
                    let host = self
                        .active
                        .map(|i| self.tabs[i].host)
                        .filter(|h| self.links[*h].is_some())
                        .or_else(|| self.tool_host());
                    match host {
                        Some(h) => self.open_host_3d(h, None, cx),
                        None => {
                            self.notice = Some("Connect to a host to set up 3D on it.".into());
                            cx.notify();
                        }
                    }
                }
                Command::ToggleTheme => self.toggle_theme(cx),
                Command::PowerOn => self.power(Power::On, cx),
                Command::Resume => self.power(Power::Resume, cx),
                Command::Pause => self.power(Power::Pause, cx),
                Command::ShutDown => self.power(Power::ShutDown, cx),
                Command::PowerOff => self.power(Power::Off, cx),
                Command::OpenConsole => self.show_console(cx),
                Command::Settings => self.open_settings(cx),
                Command::Snapshots => self.open_snapshots(false, window, cx),
                Command::XmlHistory => self.open_xml_history(cx),
                Command::OpenPalette => self.open_palette(window, cx),
                Command::ShowSummary => self.show_summary(cx),
                Command::FullScreen => self.toggle_full_screen(window, cx),
                Command::PopOut => self.toggle_pop_out(cx),
                Command::SerialConsole => self.toggle_serial(cx),
                Command::ToggleAutostart => self.toggle_autostart(cx),
                Command::ToggleLibrary => self.toggle_library(cx),
                Command::ToggleToolbarLabels => self.toggle_toolbar_labels(cx),
                Command::ToggleSystemKeys => self.toggle_system_keys(cx),
                Command::ToggleAutofitGuest => self.change_scaling(|s| s.autofit = !s.autofit, cx),
                Command::FitGuestNow => self.fit_guest_now(cx),
                Command::StretchGuest(v) => self.change_scaling(|s| s.stretch = v, cx),
                Command::ToggleSharpPixels => self.change_scaling(|s| s.sharp = !s.sharp, cx),
                Command::Preferences => self.open_preferences(window, cx),
                Command::Restart => self.send_to_active(HostCommand::Reboot),
                Command::Reset => self.send_to_active(HostCommand::Reset),
                Command::Clone => self.open_clone(window, cx),
                Command::ExportOvf => self.export_ovf(cx),
                Command::SaveToFolder => self.save_to_folder(cx),
                Command::Delete => self.open_delete(cx),
                Command::SendCtrlAltDel => self.send_ctrl_alt_del(cx),
                Command::SendKey(k) => self.send_key(k, cx),
                Command::TypeText => self.open_type_text(window, cx),
                Command::SelectTab(i) => self.select_tab(i, cx),
                Command::CloseTab => {
                    if let Some(i) = self.active {
                        self.close_tab(i, cx);
                    }
                }
                Command::HideToTray => self.hide_to_tray(window),
                Command::Quit => cx.quit(),
                Command::About => self.open_about(cx),
                Command::ReportProblem => cx.open_url(&format!("{PROJECT_URL}/issues/new")),
            },
        }
    }

    fn send_to_active(&mut self, cmd: fn(String) -> HostCommand) {
        if let Some(i) = self.active {
            let (host, name) = (self.tabs[i].host, self.tabs[i].name.clone());
            self.send(host, cmd(name));
        }
    }

    /// The open VM, if it's powered off: only then can it be deleted or
    /// renamed.
    fn active_if_off(&self) -> Option<VmKey> {
        let tab = &self.tabs[self.active?];
        (self.vm_state(tab.host, &tab.name) == Some(PowerState::ShutOff))
            .then(|| (tab.host, tab.name.clone()))
    }

    /// Asks whether to delete the open VM, and which of its disks.
    pub fn open_delete(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.active_if_off() else {
            return;
        };
        let xml = self
            .tabs
            .iter()
            .find(|t| t.host == key.0 && t.name == key.1)
            .and_then(|t| match &t.config {
                TabConfig::Loaded(d) => Some(d.to_xml()),
                _ => None,
            });
        let dialog = cx.new(|_| DeleteVmDialog::new(&key.1, xml.as_deref()));
        let zvols = dialog.read(cx).zvol_paths();
        if !zvols.is_empty() {
            self.send(
                key.0,
                HostCommand::FetchDiskSnapshots {
                    name: key.1.clone(),
                    paths: zvols,
                },
            );
        }
        let k = key.clone();
        let sub = cx.subscribe(&dialog, move |this, _, ev: &DeleteVmEvent, cx| {
            this.delete_vm = None;
            if let DeleteVmEvent::Delete(disks) = ev.clone() {
                let (host, name) = k.clone();
                this.send(
                    host,
                    HostCommand::Delete {
                        name: name.clone(),
                        disks,
                    },
                );
                if let Some(i) = this
                    .tabs
                    .iter()
                    .position(|t| t.host == host && t.name == name)
                {
                    this.close_tab(i, cx);
                }
            }
            cx.notify();
        });
        self.delete_vm = Some((key, dialog, sub));
        cx.notify();
    }

    /// Help > About virt-oxide.
    pub fn open_about(&mut self, cx: &mut Context<Self>) {
        let dialog = cx.new(|_| AboutDialog::new());
        let sub = cx.subscribe(&dialog, |this, _, _: &AboutEvent, cx| {
            this.about = None;
            cx.notify();
        });
        self.about = Some((dialog, sub));
        cx.notify();
    }

    pub fn about_dialog(&self) -> Option<Entity<AboutDialog>> {
        self.about.as_ref().map(|(d, _)| d.clone())
    }

    pub fn delete_dialog(&self) -> Option<Entity<DeleteVmDialog>> {
        self.delete_vm.as_ref().map(|(_, d, _)| d.clone())
    }

    /// VMware's File > Export to OVF: asks where to save the open
    /// powered-off VM, as an .ova (one file) or an .ovf (with its disks
    /// beside it), and exports it there.
    pub fn export_ovf(&mut self, cx: &mut Context<Self>) {
        let Some((host, name)) = self.active_if_off() else {
            return;
        };
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = cx.prompt_for_new_path(&home, Some(&format!("{name}.ova")));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = path.await {
                let dest = vo_core::ovf::export_path(&path)
                    .to_string_lossy()
                    .into_owned();
                this.update(cx, |w, cx| {
                    w.notice = Some(format!("Exporting {name}…"));
                    w.send(host, HostCommand::Export { name, dest });
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// VM > Save to Folder: asks where, then saves the open powered-off VM
    /// there, disks and all, in a folder of its own.
    pub fn save_to_folder(&mut self, cx: &mut Context<Self>) {
        let Some((host, name)) = self.active_if_off() else {
            return;
        };
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save Here".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(parent) = paths.first()
            {
                let parent = parent.to_string_lossy().into_owned();
                this.update(cx, |w, cx| {
                    w.notice = Some(format!("Saving {name}…"));
                    w.send(host, HostCommand::SaveToFolder { name, parent });
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Asks for a name, then copies the open powered-off VM under it.
    pub fn open_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.active_if_off() else {
            return;
        };
        let taken = self.hosts[key.0]
            .vms
            .iter()
            .map(|v| v.name.clone())
            .collect();
        let dialog = cx.new(|cx| RenameVmDialog::for_clone(&key.1, taken, window, cx));
        dialog.update(cx, |d, cx| d.focus(window, cx));
        let k = key.clone();
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &RenameVmEvent, window, cx| {
                this.rename_vm = None;
                if let RenameVmEvent::Rename(new_name) = ev.clone() {
                    let (host, name) = k.clone();
                    this.cloning.push((host, new_name.clone()));
                    this.send(host, HostCommand::Clone { name, new_name });
                }
                let focus = this.focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            },
        );
        self.rename_vm = Some((key, dialog, sub));
        cx.notify();
    }

    /// Clones open in a tab once their host lists them.
    fn open_clones(&mut self, host: usize, cx: &mut Context<Self>) {
        let listed: Vec<String> = self
            .cloning
            .iter()
            .filter(|(h, n)| *h == host && self.hosts[host].vms.iter().any(|v| &v.name == n))
            .map(|(_, n)| n.clone())
            .collect();
        for name in listed {
            self.cloning.retain(|(h, n)| !(*h == host && *n == name));
            self.request_open(host, &name, cx);
        }
    }

    /// VM > Type Text…: asks for text, starting with the clipboard's, and
    /// types it into the open running VM's console.
    pub fn open_type_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.active else {
            return;
        };
        if self.active_state() != Some(PowerState::Running) {
            return;
        }
        let key: VmKey = (self.tabs[i].host, self.tabs[i].name.clone());
        let clip = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .unwrap_or_default();
        let dialog = cx.new(|cx| TypeTextDialog::new(&key.1, &clip, window, cx));
        dialog.update(cx, |d, cx| d.focus(window, cx));
        let k = key.clone();
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &TypeTextEvent, window, cx| {
                this.type_text = None;
                if let TypeTextEvent::Type(text) = ev
                    && let Some((console, _)) = this.consoles.get(&k)
                {
                    console.update(cx, |c, cx| c.type_text(text, cx));
                }
                let focus = this.focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            },
        );
        self.type_text = Some((key, dialog, sub));
        cx.notify();
    }

    pub fn type_text_dialog(&self) -> Option<Entity<TypeTextDialog>> {
        self.type_text.as_ref().map(|(_, d, _)| d.clone())
    }

    pub fn rename_dialog(&self) -> Option<Entity<RenameVmDialog>> {
        self.rename_vm.as_ref().map(|(_, d, _)| d.clone())
    }

    /// Tabs of renamed VMs take their new names, and their definitions
    /// under them, once the host lists them.
    fn follow_renames(&mut self, host: usize) {
        let listed: Vec<String> = self.hosts[host]
            .vms
            .iter()
            .map(|v| v.name.clone())
            .collect();
        let mut done = Vec::new();
        for (i, (h, old, new)) in self.renaming.iter().enumerate() {
            if *h != host || !listed.contains(new) {
                continue;
            }
            for tab in self
                .tabs
                .iter_mut()
                .filter(|t| t.host == host && &t.name == old)
            {
                tab.name = new.clone();
            }
            if let Some(h) = self.popped.remove(&(host, old.clone())) {
                self.popped.insert((host, new.clone()), h);
            }
            // The console scaling follows the VM to its new name.
            let uri = self.uris.get(host).cloned().flatten().unwrap_or_default();
            let scaling = self.console_scaling.get(&uri, old);
            self.console_scaling.set(&uri, old, Default::default());
            self.console_scaling.set(&uri, new, scaling);
            if let Some(p) = &self.prefs {
                p.set(vo_core::scaling::PREF, &self.console_scaling.encode());
            }
            done.push(i);
        }
        for i in done.into_iter().rev() {
            let (h, _, new) = self.renaming.remove(i);
            // The tab's definition still has the old name, which the next
            // save would send with the same UUID: read it again.
            if self.tabs.iter().any(|t| t.host == h && t.name == new) {
                self.send(h, HostCommand::FetchXml(new));
            }
        }
    }

    pub fn xml_history_dialog(&self) -> Option<Entity<XmlHistoryDialog>> {
        self.xml_history.as_ref().map(|(_, d, _)| d.clone())
    }

    pub fn set_connector(&mut self, connector: Connector) {
        self.connector = Some(connector);
    }

    /// Where hosts added with Connect to Host are remembered.
    pub fn set_hosts_file(&mut self, file: HostsFile) {
        self.hosts_file = Some(file);
    }

    /// Adds a host to the library and starts its worker. With `save`, the
    /// URI is also written to the saved-hosts file.
    /// It connects now; at the next start, only if it's on this computer
    /// (see [`SavedHost::new`]).
    pub fn add_host(&mut self, uri: &str, save: bool, cx: &mut Context<Self>) {
        if let Some(i) = self.push_host(&SavedHost::new(uri), cx) {
            self.connect_host(i, cx);
            if save {
                self.save_hosts();
            }
        }
    }

    /// Adds a host from the saved-hosts file: it connects now if it
    /// connects at start, else it waits in the library to be connected.
    pub fn add_saved_host(&mut self, saved: &SavedHost, cx: &mut Context<Self>) {
        if let Some(i) = self.push_host(saved, cx)
            && saved.autoconnect
        {
            self.connect_host(i, cx);
        }
    }

    /// Puts a host, not connected, in the library.
    fn push_host(&mut self, saved: &SavedHost, cx: &mut Context<Self>) -> Option<usize> {
        let uri = saved.uri.as_str();
        let label = host_label_for_uri(uri);
        if self.uris.iter().any(|u| u.as_deref() == Some(uri)) {
            self.notice = Some(format!("{label} is already in the library"));
            cx.notify();
            return None;
        }
        self.hosts
            .push(HostNode::disconnected(&label, HostKind::from_uri(uri)));
        self.links.push(None);
        self.caps.push(None);
        self.resources.push(None);
        self.uris.push(Some(uri.to_owned()));
        self.autoconnect.push(saved.autoconnect);
        self.generation.push(0);
        let i = self.hosts.len() - 1;
        self.host_order.push(i);
        self.sync_connections(cx);
        cx.notify();
        Some(i)
    }

    /// Opens host `host`'s connection (again, if it dropped).
    pub fn connect_host(&mut self, host: usize, cx: &mut Context<Self>) {
        if self.removed.contains(&host)
            || matches!(
                self.hosts[host].status,
                HostStatus::Connected | HostStatus::Connecting
            ) && self.links[host].is_some()
        {
            return;
        }
        let Some(uri) = self.uris[host].clone() else {
            return;
        };
        let Some(connector) = self.connector.clone() else {
            self.notice = Some("virt-oxide was started without a way to connect to hosts".into());
            cx.notify();
            return;
        };
        self.generation[host] += 1;
        self.hosts[host].status = HostStatus::Connecting;
        self.attach_worker(host, connector(&uri), Some(POLL), cx);
        self.sync_connections(cx);
        cx.notify();
    }

    /// Ends host `host`'s connection: its tabs close and it waits in the
    /// library to be connected again.
    pub fn disconnect_host(&mut self, host: usize, cx: &mut Context<Self>) {
        while let Some(i) = self.tabs.iter().position(|t| t.host == host) {
            self.close_tab(i, cx);
        }
        self.generation[host] += 1;
        self.links[host] = None;
        self.caps[host] = None;
        self.resources[host] = None;
        self.hosts[host].vms.clear();
        self.hosts[host].status = HostStatus::Disconnected;
        self.sync_connections(cx);
        cx.notify();
    }

    /// Whether host `host` connects when virt-oxide starts.
    pub fn set_autoconnect(&mut self, host: usize, on: bool, cx: &mut Context<Self>) {
        self.autoconnect[host] = on;
        self.save_hosts();
        self.sync_connections(cx);
        cx.notify();
    }

    /// Opens the Connection Manager.
    pub fn open_connections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|_| ConnectionManager::new(self.connection_rows()));
        let sub = cx.subscribe_in(
            &dialog,
            window,
            |this, _, ev: &ConnectionsEvent, window, cx| match *ev {
                ConnectionsEvent::Connect(h) => this.connect_host(h, cx),
                ConnectionsEvent::Disconnect(h) => this.disconnect_host(h, cx),
                ConnectionsEvent::SetAutoconnect(h, on) => this.set_autoconnect(h, on, cx),
                ConnectionsEvent::Remove(h) => this.remove_host(h, cx),
                ConnectionsEvent::Add => this.open_connect(window, cx),
                ConnectionsEvent::Close => {
                    this.connections = None;
                    cx.notify();
                }
            },
        );
        self.connections = Some((dialog, sub));
        cx.notify();
    }

    /// Whether the pointer leaving a console takes the keyboard back, as
    /// VMware's "Ungrab when cursor leaves window" does. Off by default:
    /// the keyboard stays with the VM until the release keys, a click
    /// elsewhere, or another window coming to the front.
    pub fn release_on_leave(&self) -> bool {
        self.release_on_leave.get()
    }

    /// Whether a grabbed console with a tablet pointer hides the host
    /// pointer while it is over the guest's screen, so only the guest's
    /// cursor shows. Off by default.
    pub fn hide_host_pointer(&self) -> bool {
        self.hide_host_pointer.get()
    }

    pub fn set_hide_host_pointer(&mut self, on: bool, cx: &mut Context<Self>) {
        self.hide_host_pointer.set(on);
        if let Some(p) = &self.prefs {
            p.set("hide_host_pointer", if on { "true" } else { "false" });
        }
        cx.notify();
    }

    pub fn set_release_on_leave(&mut self, on: bool, cx: &mut Context<Self>) {
        self.release_on_leave.set(on);
        if let Some(p) = &self.prefs {
            p.set("release_on_leave", if on { "true" } else { "false" });
        }
        cx.notify();
    }

    /// Edit > Preferences: appearance, input and hot keys. OK applies them
    /// at once and keeps them for the next start.
    pub fn open_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::preferences::{PrefValues, Preferences, PreferencesEvent};
        let values = PrefValues {
            theme: crate::theme::choice(cx),
            toolbar_labels: self.toolbar_labels,
            system_keys: self.system_keys(),
            release_on_leave: self.release_on_leave(),
            hide_pointer: self.hide_host_pointer(),
            hotkeys: crate::hotkeys::current(cx),
            tray_icon: self.tray_icon,
            close_action: self.close_action,
            settings_tints: self.settings_tints,
            default_networks: self.default_networks.clone(),
        };
        let tray = self.tray;
        let hosts: Vec<crate::preferences::PrefsHost> = self
            .host_order
            .iter()
            .filter_map(|&i| {
                let connected =
                    self.hosts[i].status == HostStatus::Connected && self.links[i].is_some();
                let uri = self.network_key(i)?;
                let driver = self.caps[i]
                    .as_ref()
                    .map(|c| c.driver)
                    .or_else(|| vo_core::connection::Driver::from_uri(&uri));
                Some(crate::preferences::PrefsHost {
                    uri,
                    label: host_label(&self.hosts[i]),
                    connected,
                    networks: connected
                        .then(|| self.resources[i].as_ref().map(|r| r.networks.clone()))
                        .flatten(),
                    driver,
                })
            })
            .collect();
        let dialog = cx.new(|cx| {
            let mut p = Preferences::new(values, cx);
            p.set_tray(tray);
            p.set_hosts(hosts);
            p
        });
        let focus = gpui::Focusable::focus_handle(dialog.read(cx), cx);
        window.focus(&focus, cx);
        let sub = cx.subscribe_in(
            &dialog,
            window,
            |this, _, ev: &PreferencesEvent, window, cx| {
                if let PreferencesEvent::Save(v) = ev {
                    this.apply_preferences(v.clone(), cx);
                }
                this.preferences = None;
                let focus = this.focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            },
        );
        self.preferences = Some((dialog, sub));
        cx.notify();
    }

    pub fn preferences(&self) -> Option<Entity<crate::preferences::Preferences>> {
        self.preferences.as_ref().map(|(d, _)| d.clone())
    }

    fn apply_preferences(&mut self, v: crate::preferences::PrefValues, cx: &mut Context<Self>) {
        if v.default_networks != self.default_networks {
            self.default_networks = v.default_networks.clone();
            if let Some(p) = &self.prefs {
                p.set(
                    vo_core::default_network::PREF,
                    &self.default_networks.encode(),
                );
            }
        }
        if v.theme != crate::theme::choice(cx) {
            self.set_theme(v.theme, cx);
        }
        if v.toolbar_labels != self.toolbar_labels {
            self.set_toolbar_labels(v.toolbar_labels, cx);
        }
        if v.settings_tints != self.settings_tints {
            self.set_settings_tints(v.settings_tints, cx);
        }
        if v.system_keys != self.system_keys() {
            self.set_system_keys(v.system_keys, cx);
        }
        if v.release_on_leave != self.release_on_leave() {
            self.set_release_on_leave(v.release_on_leave, cx);
        }
        if v.hide_pointer != self.hide_host_pointer() {
            self.set_hide_host_pointer(v.hide_pointer, cx);
        }
        if v.hotkeys != crate::hotkeys::current(cx) {
            if let Some(p) = &self.prefs {
                crate::preferences::save_hotkeys(p, &v.hotkeys);
            }
            crate::hotkeys::set(v.hotkeys, cx);
        }
        if v.tray_icon != self.tray_icon {
            self.tray_icon = v.tray_icon;
            if let Some(p) = &self.prefs {
                p.set(vo_core::tray::ICON_PREF, v.tray_icon.name());
            }
            // Preferences is open, so the window is.
            self.window_opened();
        }
        if v.close_action != self.close_action {
            self.close_action = v.close_action;
            if let Some(p) = &self.prefs {
                p.set(vo_core::tray::CLOSE_PREF, v.close_action.name());
            }
        }
        cx.notify();
    }

    pub fn connection_manager(&self) -> Option<Entity<ConnectionManager>> {
        self.connections.as_ref().map(|(d, _)| d.clone())
    }

    fn connection_rows(&self) -> Vec<ConnRow> {
        self.host_order
            .iter()
            .filter_map(|&i| {
                Some(ConnRow {
                    host: i,
                    label: self.hosts[i].label.clone(),
                    uri: self.uris[i].clone()?,
                    status: self.hosts[i].status,
                    autoconnect: self.autoconnect[i],
                })
            })
            .collect()
    }

    /// Keeps an open Connection Manager in step with the library.
    fn sync_connections(&mut self, cx: &mut Context<Self>) {
        if let Some((d, _)) = &self.connections {
            let rows = self.connection_rows();
            d.update(cx, |d, cx| d.set_rows(rows, cx));
        }
    }

    /// The library's hosts in the order it shows them, by index.
    pub fn host_order(&self) -> Vec<usize> {
        self.host_order.clone()
    }

    /// Writes every host in the library, in order, to the saved-hosts
    /// file: the one the app started with too, so it's kept.
    fn save_hosts(&mut self) {
        let Some(file) = &self.hosts_file else { return };
        let hosts: Vec<SavedHost> = self
            .host_order
            .iter()
            .filter_map(|&i| {
                Some(SavedHost {
                    uri: self.uris.get(i).cloned().flatten()?,
                    autoconnect: self.autoconnect[i],
                })
            })
            .collect();
        if let Err(e) = file.set_entries(&hosts) {
            self.notice = Some(format!("Could not save {}: {e}", file.path().display()));
        }
    }

    /// Moves host `host` up (`-1`) or down (`1`) in the library.
    pub fn move_host(&mut self, host: usize, step: i32, cx: &mut Context<Self>) {
        let Some(at) = self.host_order.iter().position(|&h| h == host) else {
            return;
        };
        let to = at as i32 + step;
        if to < 0 || to as usize >= self.host_order.len() {
            return;
        }
        self.host_order.swap(at, to as usize);
        self.save_hosts();
        cx.notify();
    }

    /// Takes host `host` out of the library: its tabs close, its
    /// connection ends, and it's forgotten.
    pub fn remove_host(&mut self, host: usize, cx: &mut Context<Self>) {
        while let Some(i) = self.tabs.iter().position(|t| t.host == host) {
            self.close_tab(i, cx);
        }
        self.host_order.retain(|&h| h != host);
        self.removed.insert(host);
        self.save_hosts();
        self.generation[host] += 1;
        self.links[host] = None;
        self.uris[host] = None;
        self.hosts[host].vms.clear();
        self.hosts[host].status = HostStatus::Offline;
        self.sync_connections(cx);
        cx.notify();
    }

    /// Saves the window's size, place and maximized state whenever they
    /// change, for the next start.
    pub fn remember_window_bounds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_bounds(window, |this, window, _| {
            if let Some(p) = &this.prefs {
                let now = crate::window_state::encode(&window.window_bounds());
                if p.get(crate::window_state::KEY).as_deref() != Some(now.as_str()) {
                    p.set(crate::window_state::KEY, &now);
                }
            }
        })
        .detach();
    }

    /// The bounds [`Self::remember_window_bounds`] last saved.
    pub fn saved_window_bounds(&self) -> Option<gpui::WindowBounds> {
        self.prefs
            .as_ref()?
            .get(crate::window_state::KEY)
            .and_then(|s| crate::window_state::decode(&s))
    }

    /// Says whether the desktop shows virt-oxide's tray icon.
    pub fn set_tray(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.tray = shown;
        cx.notify();
    }

    /// How to open the main window again (it may be closed to the tray
    /// while a pop-out shows one of its consoles).
    pub fn set_show_window(&mut self, show: ShowWindow) {
        self.show_window = Some(show);
    }

    pub fn tray(&self) -> bool {
        self.tray
    }

    /// Hands over the tray icon, which follows Preferences › Tray Icon.
    pub fn set_tray_control(&mut self, control: Rc<dyn TrayControl>) {
        self.tray_control = Some(control);
    }

    pub fn tray_icon(&self) -> vo_core::tray::TrayIcon {
        self.tray_icon
    }

    pub fn close_action(&self) -> vo_core::tray::CloseAction {
        self.close_action
    }

    /// Puts the icon up for the window going away; false if it can't be.
    fn icon_for_hidden_window(&self) -> bool {
        self.tray && self.tray_control.as_ref().is_none_or(|c| c.put_up())
    }

    /// The main window has opened (again): with "Show it only while the
    /// window is closed", the tray icon goes.
    pub fn window_opened(&mut self) {
        if !self.tray {
            return;
        }
        if let Some(c) = &self.tray_control {
            if self.tray_icon.wanted(true) {
                c.put_up();
            } else {
                c.take_down();
            }
        }
    }

    /// The main window's close button: hide behind the tray icon or quit,
    /// as Preferences › Closing the Window says.
    pub fn window_closing(&mut self) -> OnClose {
        if self.close_action == vo_core::tray::CloseAction::Hide && self.icon_for_hidden_window() {
            OnClose::KeepRunning
        } else {
            OnClose::Quit
        }
    }

    /// Closes the window, leaving the app (and its VMs' consoles)
    /// running behind the tray icon, which opens it again.
    pub fn hide_to_tray(&mut self, window: &mut Window) {
        if self.icon_for_hidden_window() {
            window.remove_window();
        }
    }

    /// Whether the host's VMs are folded away in the library.
    pub fn host_collapsed(&self, host: usize) -> bool {
        self.uris[host]
            .as_ref()
            .is_some_and(|u| self.collapsed.contains(u))
    }

    /// Folds a host's VMs away in the library, or shows them again.
    pub fn toggle_host(&mut self, host: usize, cx: &mut Context<Self>) {
        let Some(uri) = self.uris[host].clone() else {
            return;
        };
        if !self.collapsed.remove(&uri) {
            self.collapsed.insert(uri);
        }
        if let Some(p) = &self.prefs {
            let mut v: Vec<&str> = self.collapsed.iter().map(String::as_str).collect();
            v.sort();
            p.set("library_collapsed", &v.join(" "));
        }
        cx.notify();
    }

    /// Opens Connect to Host (VMware's Connect to Server).
    pub fn open_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| ConnectDialog::new(window, cx));
        let sub = cx.subscribe(&dialog, |this, dialog, ev: &ConnectEvent, cx| match ev {
            ConnectEvent::Test(uri) => this.test_connection(uri, dialog, cx),
            ConnectEvent::Connect(uri) => {
                this.connect = None;
                this.add_host(uri, true, cx);
            }
            ConnectEvent::Close => {
                this.connect = None;
                cx.notify();
            }
        });
        self.connect = Some((dialog, sub));
        cx.notify();
    }

    pub fn connect_dialog(&self) -> Option<Entity<ConnectDialog>> {
        self.connect.as_ref().map(|(d, _)| d.clone())
    }

    /// Opens `uri` on a throwaway thread and reports what it found.
    fn test_connection(
        &mut self,
        uri: &str,
        dialog: Entity<ConnectDialog>,
        cx: &mut Context<Self>,
    ) {
        let Some(connector) = self.connector.clone() else {
            return;
        };
        let mut connect = connector(uri);
        let (tx, rx) = futures::channel::oneshot::channel();
        // Weak: if the dialog is closed before the test ends, drop the result.
        let dialog = dialog.downgrade();
        std::thread::Builder::new()
            .name("vo-test-connection".into())
            .spawn(move || {
                let result = connect().and_then(|h| h.list_domains()).map(|d| d.len());
                let _ = tx.send(result);
            })
            .expect("spawn test thread");
        cx.spawn(async move |_, cx| {
            let status = match rx.await {
                Ok(Ok(1)) => TestStatus::Ok("Connected · 1 VM".into()),
                Ok(Ok(n)) => TestStatus::Ok(format!("Connected · {n} VMs")),
                Ok(Err(e)) => TestStatus::Failed(e.to_string()),
                Err(_) => TestStatus::Failed("The connection test stopped unexpectedly".into()),
            };
            let _ = dialog.update(cx, |d, cx| d.set_test_status(status, cx));
        })
        .detach();
    }

    /// Opens VM Settings for the active tab (VMware's Ctrl+D).
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let TabConfig::Loaded(domain) = &self.tabs[i].config else {
            return;
        };
        let host = self.tabs[i].host;
        let caps = self.caps[host]
            .clone()
            .unwrap_or_else(FirmwareCaps::unknown);
        let domain = (**domain).clone();
        let resources = self.resources[host].clone().unwrap_or_default();
        let off = self.active_if_off().is_some();
        let taken = self.hosts[host]
            .vms
            .iter()
            .map(|v| v.name.clone())
            .collect();
        let old_name = self.tabs[i].name.clone();
        let running = matches!(
            self.vm_state(host, &self.tabs[i].name),
            Some(PowerState::Running | PowerState::Paused)
        );
        let tints = self.settings_tints;
        let default_network = self.default_network(host);
        let dialog = cx.new(|cx| {
            SettingsDialog::new(domain, caps, cx)
                .with_resources(resources)
                .with_default_network(default_network)
                .with_rename(off, taken)
                .running(running)
                .tints(tints)
                .modal()
        });
        let sub = cx.subscribe(&dialog, move |this, _, ev: &SettingsEvent, cx| {
            if *ev == SettingsEvent::BrowseIso {
                this.open_browser(host, BrowseKind::Iso, BrowseFor::Settings, cx);
                return;
            }
            if *ev == SettingsEvent::FetchStorage {
                // The Hard disk page checks format changes against what
                // libvirt reads in each image.
                this.send(host, HostCommand::FetchStorage);
                return;
            }
            if *ev == SettingsEvent::BrowseDisk {
                this.open_browser(host, BrowseKind::Disk, BrowseFor::SettingsDisk, cx);
                return;
            }
            if *ev == SettingsEvent::Setup3d {
                this.open_host_3d(host, None, cx);
                return;
            }
            let mut renamed = None;
            if let SettingsEvent::Save {
                xml,
                snapshot_first,
                volumes,
                rename,
            } = ev
            {
                this.send(
                    host,
                    HostCommand::Define {
                        xml: xml.clone(),
                        snapshot_first: snapshot_first.clone(),
                        volumes: volumes.clone(),
                    },
                );
                renamed = rename.clone();
            }
            if let SettingsEvent::Rename(new_name) = ev {
                renamed = Some(new_name.clone());
            }
            // Renamed after the save, which libvirt takes under the old name.
            if let Some(new_name) = renamed.clone() {
                this.renaming
                    .push((host, old_name.clone(), new_name.clone()));
                this.send(
                    host,
                    HostCommand::Rename {
                        name: old_name.clone(),
                        new_name,
                    },
                );
            }
            if let Some((h, name)) = this.start_after_settings.take() {
                let name = match &renamed {
                    Some(new_name) if h == host && name == old_name => new_name.clone(),
                    _ => name,
                };
                this.send(h, HostCommand::Start(name));
            }
            this.settings = None;
            cx.notify();
        });
        self.settings = Some((host, dialog, sub));
        cx.notify();
    }

    /// Opens the Snapshot Manager for the active tab's VM (VMware's
    /// Ctrl+M), on the Take Snapshot form with `take`.
    pub fn open_snapshots(&mut self, take: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        if !self.driver(self.tabs[i].host).has_snapshots() {
            return;
        }
        let key = (self.tabs[i].host, self.tabs[i].name.clone());
        let running = matches!(
            self.vm_state(key.0, &key.1),
            Some(PowerState::Running | PowerState::Paused)
        );
        let manager = cx.new(|cx| {
            let mut m = SnapshotManager::new(&key.1, running, window, cx).with_local_time();
            if take {
                m.start_take(window, cx);
            }
            m
        });
        let k = key.clone();
        let sub = cx.subscribe(&manager, move |this, _, ev: &SnapshotEvent, cx| {
            let (host, name) = k.clone();
            let cmd = match ev.clone() {
                SnapshotEvent::Take {
                    snapshot,
                    description,
                } => HostCommand::TakeSnapshot {
                    name,
                    snapshot,
                    description,
                },
                SnapshotEvent::Revert(snapshot) => {
                    this.reverting.insert((host, name.clone()));
                    HostCommand::RevertSnapshot { name, snapshot }
                }
                SnapshotEvent::Delete { snapshot, children } => HostCommand::DeleteSnapshot {
                    name,
                    snapshot,
                    children,
                },
                SnapshotEvent::Close => {
                    this.snapshots = None;
                    cx.notify();
                    return;
                }
            };
            this.send(host, cmd);
        });
        self.send(key.0, HostCommand::FetchSnapshots(key.1.clone()));
        self.snapshots = Some((key, manager, sub));
        cx.notify();
    }

    /// Opens the Virtual Network Editor for the active tab's host, or the
    /// first connected one.
    pub fn open_networks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.tool_host() else {
            self.notice = Some("Connect to a host to edit its networks.".into());
            cx.notify();
            return;
        };
        let label = host_label(&self.hosts[host]);
        let driver = self.driver(host);
        let editor = cx.new(|cx| {
            let mut e = NetworkEditor::new(&label, window, cx);
            e.set_driver(driver, cx);
            e
        });
        let sub = cx.subscribe(&editor, move |this, _, ev: &NetworkEditorEvent, cx| {
            match ev {
                NetworkEditorEvent::Apply {
                    plans,
                    deletes,
                    close,
                } => {
                    for d in deletes {
                        this.send(host, HostCommand::DeleteNetwork(d.clone()));
                    }
                    for p in plans {
                        this.send(host, HostCommand::ApplyNetwork(p.clone()));
                    }
                    if *close {
                        this.networks = None;
                    }
                }
                NetworkEditorEvent::Cancel | NetworkEditorEvent::Close => this.networks = None,
            }
            cx.notify();
        });
        self.send(host, HostCommand::FetchNetworks);
        self.networks = Some((host, editor, sub));
        cx.notify();
    }

    /// The host a Home tool works on: the active tab's, or the first
    /// connected one.
    fn tool_host(&self) -> Option<usize> {
        self.active
            .map(|i| self.tabs[i].host)
            .filter(|h| self.links[*h].is_some())
            .or_else(|| {
                (0..self.hosts.len()).find(|&h| {
                    self.links[h].is_some() && self.hosts[h].status == HostStatus::Connected
                })
            })
            .or_else(|| (0..self.hosts.len()).find(|&h| self.links[h].is_some()))
    }

    /// Opens Set Up 3D Acceleration for `host`, and reads the host.
    /// `reason`: why, when a VM couldn't power on.
    pub fn open_host_3d(&mut self, host: usize, reason: Option<String>, cx: &mut Context<Self>) {
        let label = host_label(&self.hosts[host]);
        let local = self.hosts[host].kind != HostKind::Ssh;
        let dialog = cx.new(|_| Host3dDialog::new(label, local, reason));
        let sub = cx.subscribe(&dialog, move |this, _, ev: &Host3dEvent, cx| {
            match ev {
                Host3dEvent::Apply(script) => this.send(host, HostCommand::Setup3d(script.clone())),
                Host3dEvent::Recheck => this.send(host, HostCommand::Probe3d),
                Host3dEvent::Close => this.host3d = None,
            }
            cx.notify();
        });
        self.send(host, HostCommand::Probe3d);
        self.host3d = Some((host, dialog, sub));
        cx.notify();
    }

    pub fn host_3d_dialog(&self) -> Option<Entity<Host3dDialog>> {
        self.host3d.as_ref().map(|(_, d, _)| d.clone())
    }

    /// Opens the Virtual Storage Manager for the same host the network
    /// editor would use.
    pub fn open_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.tool_host() else {
            self.notice = Some("Connect to a host to manage its storage.".into());
            cx.notify();
            return;
        };
        let label = host_label(&self.hosts[host]);
        let manager = cx.new(|cx| StorageManager::new(&label, window, cx));
        let sub = cx.subscribe(&manager, move |this, _, ev: &StorageEvent, cx| {
            match ev {
                StorageEvent::Run(op) => this.send(host, HostCommand::Storage(op.clone())),
                StorageEvent::Close => this.storage = None,
            }
            cx.notify();
        });
        self.send(host, HostCommand::FetchStorage);
        self.storage = Some((host, manager, sub));
        cx.notify();
    }

    pub fn storage_manager(&self) -> Option<Entity<StorageManager>> {
        self.storage.as_ref().map(|(_, m, _)| m.clone())
    }

    pub fn network_editor(&self) -> Option<Entity<NetworkEditor>> {
        self.networks.as_ref().map(|(_, e, _)| e.clone())
    }

    /// The host's libvirt driver: from its capabilities once it has sent
    /// them, else from its URI.
    fn driver(&self, host: usize) -> Driver {
        self.caps
            .get(host)
            .and_then(|c| c.as_ref())
            .map(|c| c.driver)
            .or_else(|| {
                self.uris
                    .get(host)
                    .and_then(|u| u.as_deref())
                    .and_then(Driver::from_uri)
            })
            .unwrap_or_default()
    }

    fn active_driver(&self) -> Driver {
        self.active
            .map(|i| self.driver(self.tabs[i].host))
            .unwrap_or_default()
    }

    pub fn snapshot_manager(&self) -> Option<Entity<SnapshotManager>> {
        self.snapshots.as_ref().map(|(_, m, _)| m.clone())
    }

    /// The open Snapshot Manager, if it shows `name` on `host`.
    fn manager_for(&self, host: usize, name: &str) -> Option<Entity<SnapshotManager>> {
        self.snapshots
            .as_ref()
            .filter(|((h, n), _, _)| *h == host && n == name)
            .map(|(_, m, _)| m.clone())
    }

    /// The OS database the New VM wizard detects and picks from. The app
    /// loads the host's osinfo-db in the background and sets it here.
    pub fn set_os_db(&mut self, db: Arc<OsDb>) {
        self.os_db = db;
    }

    /// Loads the host's osinfo-db in the background (it is a few hundred
    /// XML files); the built-in list serves until it's ready.
    pub fn load_system_os_db(&mut self, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async { OsDb::system() });
        cx.spawn(async move |this, cx| {
            let db = Arc::new(task.await);
            this.update(cx, |w, _| w.os_db = db).ok();
        })
        .detach();
    }

    /// VMware's File > Open: choose a VM on this computer. A .vmx or .ova
    /// opens the New VM wizard to import it; a VM saved to a folder (its
    /// .xml) is copied back into this computer's storage; any other
    /// libvirt domain .xml is defined as it is.
    pub fn open_vm_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(p) = paths.first()
            {
                let p = p.to_string_lossy().into_owned();
                this.update_in(cx, |w, window, cx| w.open_vm_path(&p, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Opens the VM at `path` (see [`Self::open_vm_file`]).
    pub fn open_vm_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let file = path.rsplit('/').next().unwrap_or(path);
        if !path.to_ascii_lowercase().ends_with(".xml") {
            self.open_new_vm(cx);
            if let Some(wizard) = self.new_vm_wizard() {
                wizard.update(cx, |w, cx| w.set_vmx(path, window, cx));
            }
            return;
        }
        let read = std::fs::read_to_string(path).map_err(|e| e.to_string());
        let domain = read.and_then(|x| {
            let d = vo_model::Domain::parse(&x).map_err(|e| e.to_string())?;
            if d.name().is_empty() {
                return Err("it has no <name>".into());
            }
            Ok((d.name().to_owned(), x, d.is_saved()))
        });
        let host = self
            .host_order
            .iter()
            .copied()
            .filter(|&i| self.hosts[i].status == HostStatus::Connected && self.links[i].is_some())
            .min_by_key(|&i| match self.hosts[i].kind {
                HostKind::System => 0,
                HostKind::Ssh => 2,
                _ => 1,
            });
        match (domain, host) {
            (Err(e), _) => {
                self.notice = Some(format!("{file} isn't a virtual machine: {e}"));
                cx.notify();
            }
            (Ok(_), None) => {
                self.notice = Some("Connect to a host before opening a virtual machine".into());
                cx.notify();
            }
            (Ok((name, _, true)), Some(host)) => {
                if self.hosts[host].kind == HostKind::Ssh {
                    self.notice = Some(format!(
                        "A saved VM opens on this computer. Connect to This computer to open {name}."
                    ));
                } else {
                    self.notice = Some(format!("Opening {name}…"));
                    self.send(host, HostCommand::OpenSaved(path.to_owned()));
                }
                cx.notify();
            }
            (Ok((name, xml, false)), Some(host)) => self.create_checked(
                Creation {
                    host,
                    name,
                    xml,
                    volumes: Vec::new(),
                    power_on: false,
                    customize: false,
                    unpack: None,
                },
                cx,
            ),
        }
    }

    /// Opens the New Virtual Machine wizard on the active tab's host, or
    /// this computer's system host when Home is showing.
    pub fn open_new_vm(&mut self, cx: &mut Context<Self>) {
        self.open_new_vm_on(None, cx);
    }

    /// Opens the New Virtual Machine wizard on host `host` (a library
    /// index; a host's right-click menu), or as [`Self::open_new_vm`] does
    /// when `None`. Another connected host can still be picked in it.
    pub fn open_new_vm_on(&mut self, host: Option<usize>, cx: &mut Context<Self>) {
        let hosts: Vec<WizardHost> = self
            .host_order
            .iter()
            .map(|&i| (i, &self.hosts[i]))
            .filter(|(i, h)| h.status == HostStatus::Connected && self.links[*i].is_some())
            .map(|(i, h)| WizardHost {
                index: i,
                label: host_label(h),
                local: h.kind != HostKind::Ssh,
                caps: self.caps[i].clone().unwrap_or_else(FirmwareCaps::unknown),
                resources: self.resources[i].clone().unwrap_or_default(),
                vm_names: h.vms.iter().map(|v| v.name.clone()).collect(),
            })
            .collect();
        if hosts.is_empty() {
            self.notice = Some("Connect to a host before creating a virtual machine".into());
            cx.notify();
            return;
        }
        // The host asked for, else the open VM's host, else this
        // computer's system host.
        let start = host
            .and_then(|h| hosts.iter().position(|w| w.index == h))
            .or_else(|| {
                self.active
                    .and_then(|i| hosts.iter().position(|h| h.index == self.tabs[i].host))
            })
            .or_else(|| {
                hosts
                    .iter()
                    .position(|h| self.hosts[h.index].kind == HostKind::System)
            })
            .or_else(|| hosts.iter().position(|h| h.local))
            .unwrap_or(0);
        let db = self.os_db.clone();
        // Hosts whose storage hasn't been listed yet: asked now, and the
        // wizard is told when it comes (it said "no storage pool" before).
        let loading: Vec<usize> = hosts
            .iter()
            .map(|h| h.index)
            .filter(|&i| self.resources[i].is_none())
            .collect();
        let defaults: Vec<(usize, Option<Option<vo_model::NetSource>>)> = hosts
            .iter()
            .map(|h| (h.index, self.default_network(h.index)))
            .collect();
        let wizard = cx.new(|cx| {
            let mut w = NewVmWizard::new(db, hosts, start, cx);
            for (i, n) in defaults {
                w.set_default_network(i, n);
            }
            for &i in &loading {
                w.mark_loading(i);
            }
            w
        });
        for i in loading {
            self.send(i, HostCommand::FetchResources);
        }
        let sub = cx.subscribe(&wizard, |this, _, ev: &WizardEvent, cx| {
            if let WizardEvent::Browse { host, kind } = ev {
                this.open_browser(*host, *kind, BrowseFor::Wizard, cx);
                return;
            }
            if let WizardEvent::DefaultNetwork { host, network } = ev {
                this.set_default_network(*host, network.clone());
                return;
            }
            if let WizardEvent::Create {
                host,
                name,
                xml,
                volumes,
                power_on,
                customize,
                unpack,
            } = ev
            {
                this.create_checked(
                    Creation {
                        host: *host,
                        name: name.clone(),
                        xml: xml.clone(),
                        volumes: volumes.clone(),
                        power_on: *power_on,
                        customize: *customize,
                        unpack: unpack.clone(),
                    },
                    cx,
                );
            }
            this.wizard = None;
            cx.notify();
        });
        self.wizard = Some((wizard, sub));
        cx.notify();
    }

    /// Creates the VM, unless QEMU can't reach one of its images: then
    /// asks how to fix that first.
    fn create_checked(&mut self, c: Creation, cx: &mut Context<Self>) {
        if c.unpack.is_none()
            && let Some((files, dirs)) = self.unreachable(c.host, &c.xml)
        {
            self.open_path_access(AccessPending::Create(c), files, dirs, cx);
            return;
        }
        self.create_vm(c, cx);
    }

    fn create_vm(&mut self, c: Creation, cx: &mut Context<Self>) {
        let Creation {
            host,
            name,
            xml,
            volumes,
            power_on,
            customize,
            unpack,
        } = c;
        self.notice = None;
        if customize {
            self.customize_pending = Some(((host, name.clone()), power_on));
        }
        // With Settings first, power on waits until it closes.
        let power_on = power_on && !customize;
        let define = HostCommand::Define {
            xml: xml.clone(),
            snapshot_first: None,
            volumes,
        };
        match unpack {
            None => {
                self.send(host, define);
                if power_on {
                    self.send(host, HostCommand::Start(name.clone()));
                }
            }
            Some(unpack) => {
                // Big files: unpack off the UI thread, then create.
                self.notice = Some(format!("Unpacking {}…", unpack.ova));
                let job = unpack.clone();
                let task = cx.background_spawn(async move { job.run() });
                let vm = name.clone();
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    this.update(cx, |w, cx| {
                        match result {
                            Ok(()) => {
                                w.notice = None;
                                w.unpacked.insert((host, vm.clone()), unpack.dest);
                                w.send(host, define);
                                if power_on {
                                    w.send(host, HostCommand::Start(vm));
                                }
                            }
                            Err(e) => {
                                let _ = std::fs::remove_dir_all(&unpack.dest);
                                w.notice = Some(format!("Could not unpack {}: {e}", unpack.ova));
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
        if !self.focus_tab(host, &name, cx) {
            let config = match Domain::parse(&xml) {
                Ok(d) => TabConfig::Loaded(Box::new(d)),
                Err(_) => TabConfig::Loading,
            };
            self.push_tab(host, &name, config, cx);
        }
        cx.notify();
    }

    /// How images on this computer are checked for QEMU's access.
    pub fn set_path_access(&mut self, access: Rc<dyn PathAccess>) {
        self.path_access = Some(access);
    }

    /// The images in `xml` QEMU can't reach on `host`, and the folders in
    /// the way. Only qemu:///system runs QEMU as another user.
    fn unreachable(&self, host: usize, xml: &str) -> Option<(Vec<PathBuf>, Vec<PathBuf>)> {
        let access = self.path_access.as_ref()?;
        if self.hosts[host].kind != HostKind::System {
            return None;
        }
        let d = Domain::parse(xml).ok()?;
        let mut files = Vec::new();
        let mut dirs: Vec<PathBuf> = Vec::new();
        for src in d.disks().into_iter().filter_map(|d| d.source) {
            let path = PathBuf::from(&src);
            let blocked = access.blocked(&path);
            if !blocked.is_empty() && !files.contains(&path) {
                files.push(path);
                for b in blocked {
                    if !dirs.contains(&b) {
                        dirs.push(b);
                    }
                }
            }
        }
        (!files.is_empty()).then_some((files, dirs))
    }

    fn open_path_access(
        &mut self,
        pending: AccessPending,
        files: Vec<PathBuf>,
        dirs: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(access) = &self.path_access else {
            return;
        };
        let host = match &pending {
            AccessPending::Create(c) => c.host,
            AccessPending::Start { host, .. } => *host,
        };
        let pool = self.copy_pool(host).map(|(p, _)| p);
        let skip = match pending {
            AccessPending::Create(_) => "Create Anyway",
            AccessPending::Start { .. } => "Cancel",
        };
        let user = access.user();
        let dialog =
            cx.new(|_| PathAccessDialog::new(user, files.clone(), dirs.clone(), pool, skip));
        let sub = cx.subscribe(&dialog, |this, _, ev: &PathAccessEvent, cx| {
            this.path_access_answer(ev.clone(), cx)
        });
        self.path_fix = Some((pending, files, dirs, dialog, sub));
        cx.notify();
    }

    /// The pool copies go to on `host`, and its directory: `default` if
    /// it's there.
    fn copy_pool(&self, host: usize) -> Option<(String, String)> {
        let pools = &self.resources[host].as_ref()?.pools;
        let usable = |p: &&vo_libvirt::PoolInfo| p.active && p.path.is_some();
        pools
            .iter()
            .filter(usable)
            .find(|p| p.name == "default")
            .or_else(|| pools.iter().find(usable))
            .map(|p| (p.name.clone(), p.path.clone().unwrap_or_default()))
    }

    fn path_access_answer(&mut self, ev: PathAccessEvent, cx: &mut Context<Self>) {
        let Some((pending, files, dirs, _, _)) = self.path_fix.take() else {
            return;
        };
        cx.notify();
        let host = match &pending {
            AccessPending::Create(c) => c.host,
            AccessPending::Start { host, .. } => *host,
        };
        // (original path, copy's path) and the volumes that make the copies.
        let mut moves: Vec<(String, String)> = Vec::new();
        let mut copies: Vec<NewVolume> = Vec::new();
        match ev {
            PathAccessEvent::Skip => {
                if let AccessPending::Create(c) = pending {
                    self.create_vm(c, cx);
                }
                return;
            }
            PathAccessEvent::Allow => {
                let access = self.path_access.clone().expect("asked with it");
                if let Err(e) = access.grant(&dirs) {
                    self.notice = Some(e);
                    return;
                }
            }
            PathAccessEvent::Copy => {
                let Some((pool, dir)) = self.copy_pool(host) else {
                    return;
                };
                for f in &files {
                    let Some(file_name) = f.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    let dest = format!("{}/{file_name}", dir.trim_end_matches('/'));
                    let src = f.to_string_lossy().into_owned();
                    // A copy from before is used as it is.
                    if !std::path::Path::new(&dest).exists() {
                        copies.push(NewVolume {
                            pool: pool.clone(),
                            name: file_name.to_owned(),
                            capacity: 0,
                            format: vo_model::image_format(&src).into(),
                            source: Some(src.clone()),
                            pool_dir: None,
                        });
                    }
                    moves.push((src, dest));
                }
            }
        }
        let repoint = |xml: &str| {
            let Ok(mut d) = Domain::parse(xml) else {
                return xml.to_owned();
            };
            for (old, new) in &moves {
                d.replace_source(old, new);
            }
            d.to_xml()
        };
        match pending {
            AccessPending::Create(mut c) => {
                if !moves.is_empty() {
                    c.xml = repoint(&c.xml);
                    copies.extend(c.volumes);
                    c.volumes = copies;
                }
                self.create_vm(c, cx);
            }
            AccessPending::Start { host, name } => {
                if !moves.is_empty() {
                    let Some(TabConfig::Loaded(d)) = self
                        .tabs
                        .iter()
                        .find(|t| t.host == host && t.name == name)
                        .map(|t| &t.config)
                    else {
                        self.notice = Some(format!("Open {name} to copy its files."));
                        return;
                    };
                    let xml = repoint(&d.to_xml());
                    self.send(
                        host,
                        HostCommand::Define {
                            xml,
                            snapshot_first: None,
                            volumes: copies,
                        },
                    );
                }
                self.notice = None;
                self.send(host, HostCommand::Start(name));
            }
        }
    }

    /// Browse… for an image on `host`'s storage, for the wizard or
    /// Settings, over them.
    fn open_browser(
        &mut self,
        host: usize,
        kind: BrowseKind,
        target: BrowseFor,
        cx: &mut Context<Self>,
    ) {
        let local = self.hosts[host].kind != HostKind::Ssh;
        let browser = cx.new(|_| VolumeBrowser::new(kind, local));
        let sub = cx.subscribe(
            &browser,
            move |this, _, ev: &VolumeBrowserEvent, cx| match ev.clone() {
                VolumeBrowserEvent::Chosen(path) => this.deliver_path(target, path, cx),
                VolumeBrowserEvent::BrowseLocal => {
                    let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
                        files: true,
                        directories: false,
                        multiple: false,
                        prompt: Some("Choose".into()),
                    });
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(paths))) = paths.await
                            && let Some(p) = paths.first()
                        {
                            let p = p.to_string_lossy().into_owned();
                            this.update(cx, |w, cx| w.deliver_path(target, p, cx)).ok();
                        }
                    })
                    .detach();
                }
                VolumeBrowserEvent::Cancel => {
                    this.browser = None;
                    cx.notify();
                }
                // Listing re-reads each pool on the host (pool refresh).
                VolumeBrowserEvent::Refresh => this.send(host, HostCommand::FetchStorage),
            },
        );
        self.send(host, HostCommand::FetchStorage);
        self.browser = Some((host, browser, sub));
        cx.notify();
    }

    fn deliver_path(&mut self, target: BrowseFor, path: String, cx: &mut Context<Self>) {
        self.browser = None;
        match target {
            BrowseFor::Wizard => {
                if let Some((w, _)) = &self.wizard {
                    w.update(cx, |w, cx| w.choose_path(path, cx));
                }
            }
            BrowseFor::Settings => {
                if let Some((_, d, _)) = &self.settings {
                    d.update(cx, |d, cx| d.choose_media(path, cx));
                }
            }
            BrowseFor::SettingsDisk => {
                if let Some((_, d, _)) = &self.settings {
                    d.update(cx, |d, cx| d.choose_disk_image(path, cx));
                }
            }
        }
        cx.notify();
    }

    /// Opens Browse… for ISOs on `host` with nothing behind it, for
    /// screenshot tests.
    pub fn browse_for_test(&mut self, host: usize, cx: &mut Context<Self>) {
        self.open_browser(host, BrowseKind::Iso, BrowseFor::Settings, cx);
    }

    pub fn volume_browser(&self) -> Option<Entity<VolumeBrowser>> {
        self.browser.as_ref().map(|(_, b, _)| b.clone())
    }

    pub fn new_vm_wizard(&self) -> Option<Entity<NewVmWizard>> {
        self.wizard.as_ref().map(|(w, _)| w.clone())
    }

    pub fn settings_dialog(&self) -> Option<Entity<SettingsDialog>> {
        self.settings.as_ref().map(|(_, d, _)| d.clone())
    }

    pub fn hosts(&self) -> &[HostNode] {
        &self.hosts
    }

    /// Opens (or switches to) the tab for `name`, built from domain XML the
    /// caller already has. Fixtures and screenshot tests use this.
    pub fn open_vm(&mut self, name: &str, xml: &str, cx: &mut Context<Self>) {
        let Some(host) = self.host_of(name) else {
            return;
        };
        if !self.focus_tab(host, name, cx) {
            self.push_tab(host, name, TabConfig::Loading, cx);
        }
        self.apply(
            host,
            HostEvent::Xml {
                name: name.into(),
                xml: xml.into(),
            },
            cx,
        );
        self.sync_consoles(cx);
    }

    /// Opens (or switches to) the tab for `name` on `host` and asks the host
    /// for its live XML. The tab shows "loading" until it arrives.
    /// Opens `name` on `host` as soon as the host lists it, for
    /// `virt-oxide --open NAME`.
    pub fn open_when_listed(&mut self, host: usize, name: &str) {
        self.open_when_listed = Some((host, name.to_owned()));
    }

    pub fn request_open(&mut self, host: usize, name: &str, cx: &mut Context<Self>) {
        if self.focus_tab(host, name, cx) {
            return;
        }
        self.push_tab(host, name, TabConfig::Loading, cx);
        self.send(host, HostCommand::FetchXml(name.into()));
        self.refresh_screenshot(host, name);
        self.sync_consoles(cx);
    }

    /// Opens a console for every open tab whose VM is running and has none,
    /// unless its console closed while it kept running.
    fn sync_consoles(&mut self, cx: &mut Context<Self>) {
        let mut want = Vec::new();
        for tab in self.tabs.iter_mut() {
            if !matches!(
                self.hosts
                    .get(tab.host)
                    .and_then(|h| h.vms.iter().find(|v| v.name == tab.name))
                    .map(|v| v.state),
                Some(PowerState::Running | PowerState::Paused)
            ) {
                // Powered off: back to Summary, not a dead serial page.
                tab.serial = false;
            }
        }
        let mut screenless = Vec::new();
        for tab in &self.tabs {
            let key = (tab.host, tab.name.clone());
            let running = matches!(
                self.vm_state(tab.host, &tab.name),
                Some(PowerState::Running | PowerState::Paused)
            );
            if !running {
                self.serial_pending.remove(&key);
                self.console_off.remove(&key);
                self.no_vnc.remove(&key);
                self.gl_switched.remove(&key);
                // A powered-off VM has no screen; don't show its last one.
                self.screens.remove(&key);
                self.usage.remove(&key);
                self.serials.remove(&key);
                continue;
            }
            // No video card, no screen: the serial console is its console.
            if let TabConfig::Loaded(d) = &tab.config
                && d.video_model().as_deref() == Some("none")
            {
                let serial = d.serial_port().is_some() && !tab.summary;
                screenless.push((key, serial));
                continue;
            }
            if self.links[tab.host].is_some()
                && !self.consoles.contains_key(&key)
                && !self.console_pending.contains(&key)
                && !self.console_off.contains(&key)
            {
                want.push(key);
            }
        }
        for (host, name) in want {
            self.console_pending.insert((host, name.clone()));
            self.send(host, HostCommand::OpenConsole(name));
        }
        for (key, serial) in screenless {
            // One opened before the configuration came in shows nothing.
            self.consoles.remove(&key);
            if !serial || self.links[key.0].is_none() {
                continue;
            }
            if let Some(tab) = self
                .tabs
                .iter_mut()
                .find(|t| (t.host, &t.name) == (key.0, &key.1))
            {
                tab.serial = true;
            }
            if !self.serials.contains_key(&key) && self.serial_pending.insert(key.clone()) {
                self.send(key.0, HostCommand::OpenSerial(key.1));
            }
        }
        cx.notify();
    }

    /// Whether `name`'s configuration has `none` for its video card.
    fn has_no_video(&self, host: usize, name: &str) -> bool {
        self.tabs.iter().any(|t| {
            t.host == host
                && t.name == name
                && matches!(&t.config, TabConfig::Loaded(d) if d.video_model().as_deref() == Some("none"))
        })
    }

    /// Shows the active tab's console, reopening it if it had closed.
    pub fn show_console(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        self.tabs[i].summary = false;
        self.tabs[i].serial = false;
        let key = (self.tabs[i].host, self.tabs[i].name.clone());
        if let Some(handle) = self.popped.get(&key).copied() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
            return;
        }
        self.console_off.remove(&key);
        self.sync_consoles(cx);
    }

    /// Shows the open VM's serial console, opening it if needed; shows
    /// the graphical console again if it already shows.
    pub fn toggle_serial(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        if self.tabs[i].serial {
            self.show_console(cx);
            return;
        }
        if !self.serial_available() {
            return;
        }
        let key = (self.tabs[i].host, self.tabs[i].name.clone());
        self.tabs[i].serial = true;
        self.tabs[i].summary = false;
        if !self.serials.contains_key(&key) {
            self.send(key.0, HostCommand::OpenSerial(key.1));
        }
        cx.notify();
    }

    /// The open VM has a serial port to open (assumed until its
    /// configuration has loaded).
    pub fn serial_available(&self) -> bool {
        let Some(i) = self.active else {
            return false;
        };
        match &self.tabs[i].config {
            TabConfig::Loaded(d) => d.serial_port().is_some(),
            _ => true,
        }
    }

    /// Whether VM `key` lets copy and paste cross between host and guest
    /// (shared until its configuration says otherwise).
    fn clipboard_shared(&self, key: &VmKey) -> bool {
        self.tabs
            .iter()
            .find(|t| (t.host, &t.name) == (key.0, &key.1))
            .is_none_or(|t| match &t.config {
                TabConfig::Loaded(d) => d.clipboard_shared(),
                _ => true,
            })
    }

    /// The open VM's configuration, once it has loaded.
    pub fn active_config(&self) -> Option<&Domain> {
        match &self.tabs[self.active?].config {
            TabConfig::Loaded(d) => Some(d),
            _ => None,
        }
    }

    /// The serial console the open tab shows, if it shows one.
    pub fn active_serial(&self) -> Option<Entity<crate::serial::SerialView>> {
        let tab = &self.tabs[self.active?];
        if !tab.serial {
            return None;
        }
        self.serials
            .get(&(tab.host, tab.name.clone()))
            .map(|(s, _)| s.clone())
    }

    fn serial_opened(
        &mut self,
        host: usize,
        name: String,
        socket: vo_core::console::SerialSocket,
        cx: &mut Context<Self>,
    ) {
        let key = (host, name);
        self.serial_pending.remove(&key);
        let open_tab = self.tabs.iter().any(|t| t.host == host && t.name == key.1);
        let Some(stream) = socket.take() else { return };
        if !open_tab || self.serials.contains_key(&key) {
            return;
        }
        let view = cx.new(|cx| crate::serial::SerialView::new(&key.1, stream, cx));
        let k = key.clone();
        let sub = cx.subscribe(
            &view,
            move |this, _, ev: &crate::serial::SerialEvent, cx| {
                let crate::serial::SerialEvent::Closed = ev;
                this.serials.remove(&k);
                cx.notify();
            },
        );
        self.serials.insert(key, (view, sub));
        cx.notify();
    }

    /// Opens `name`'s console again after it closed while the VM ran on.
    pub fn reconnect(&mut self, host: usize, name: &str, cx: &mut Context<Self>) {
        self.console_off.remove(&(host, name.to_owned()));
        self.sync_consoles(cx);
    }

    /// The live console of `name` on `host`, wherever it shows.
    pub fn console_of(&self, host: usize, name: &str) -> Option<Entity<ConsoleView>> {
        self.consoles
            .get(&(host, name.to_owned()))
            .map(|(c, _)| c.clone())
    }

    /// Whether `name`'s console has been asked for and not yet opened.
    pub fn console_connecting(&self, host: usize, name: &str) -> bool {
        self.console_pending.contains(&(host, name.to_owned()))
    }

    pub fn state_of(&self, host: usize, name: &str) -> Option<PowerState> {
        self.vm_state(host, name)
    }

    pub fn can_pause(&self, host: usize) -> bool {
        self.driver(host).can_pause()
    }

    /// The window `name` on `host` is popped out into, if it is.
    pub fn popped_out(&self, host: usize, name: &str) -> Option<gpui::WindowHandle<PopOutWindow>> {
        self.popped.get(&(host, name.to_owned())).copied()
    }

    /// The VM shown in pop-out window `id`.
    pub fn popped_vm(&self, id: gpui::WindowId) -> Option<VmKey> {
        self.popped
            .iter()
            .find(|(_, h)| h.window_id() == id)
            .map(|(k, _)| k.clone())
    }

    /// Moves the open VM tab into a window of its own, or brings it back.
    pub fn toggle_pop_out(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let (host, name) = (self.tabs[i].host, self.tabs[i].name.clone());
        if self.popped.contains_key(&(host, name.clone())) {
            self.dock(host, &name, cx);
        } else {
            self.pop_out(host, &name, cx);
        }
    }

    /// Shows VM tab `name` in a window of its own; the tab stays, pointing
    /// at it.
    pub fn pop_out(&mut self, host: usize, name: &str, cx: &mut Context<Self>) {
        let key = (host, name.to_owned());
        if self.popped.contains_key(&key)
            || !self.tabs.iter().any(|t| t.host == host && t.name == name)
        {
            return;
        }
        self.full_screen = false;
        let main = cx.entity().downgrade();
        // Each VM's window comes back where it was left.
        let remember = self.prefs.clone().zip(
            self.uris[host]
                .as_ref()
                .map(|u| format!("pop_out {u} {name}")),
        );
        let bounds = remember
            .as_ref()
            .and_then(|(p, k)| p.get(k))
            .and_then(|s| crate::window_state::decode(&s))
            .unwrap_or_else(|| {
                gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    gpui::size(px(1024.), px(800.)),
                    cx,
                ))
            });
        let options = gpui::WindowOptions {
            window_bounds: Some(bounds),
            app_id: Some(crate::APP_ID.into()),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(crate::pop_out::title(name).into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let vm = name.to_owned();
        let k = key.clone();
        let opening = cx.open_window(options, move |window, cx| {
            window.set_window_title(&crate::pop_out::title(&vm));
            let gone = main.clone();
            window.on_window_should_close(cx, move |window, cx| {
                // Closing the window brings the VM back to its tab.
                let id = window.window_handle().window_id();
                if let Some(m) = gone.upgrade() {
                    m.update(cx, |m, cx| m.forget_pop_out(id, cx));
                }
                true
            });
            if let (Some(m), Some(handle)) = (
                main.upgrade(),
                window.window_handle().downcast::<PopOutWindow>(),
            ) {
                m.update(cx, |m, cx| {
                    m.opening.remove(&k);
                    m.popped.insert(k.clone(), handle);
                    // The tab closed while the window opened.
                    if !m.tabs.iter().any(|t| t.host == k.0 && t.name == k.1) {
                        m.close_pop_out(&k, cx);
                    }
                    cx.notify();
                });
            }
            let view = cx.new(|cx| PopOutWindow::new(main, host, vm, cx));
            if let Some((prefs, key)) = remember {
                view.update(cx, |_, cx| {
                    cx.observe_window_bounds(window, move |_, window, _| {
                        let now = crate::window_state::encode(&window.window_bounds());
                        if prefs.get(&key).as_deref() != Some(now.as_str()) {
                            prefs.set(&key, &now);
                        }
                    })
                    .detach();
                });
            }
            view
        });
        self.opening.insert(key.clone());
        cx.spawn(async move |this, cx| {
            if let Err(e) = opening.await {
                let _ = this.update(cx, |m, cx| {
                    m.opening.remove(&key);
                    m.notice = Some(format!("Couldn't open a window for {}: {e}", key.1));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Brings popped-out `name` back to its tab, opening the main window
    /// if it's closed, and closes its window.
    pub fn dock(&mut self, host: usize, name: &str, cx: &mut Context<Self>) {
        let key = (host, name.to_owned());
        self.close_pop_out(&key, cx);
        // The tab is in the main window, which may be closed to the tray.
        if let Some(show) = self.show_window.clone() {
            cx.defer(move |cx| show(cx));
        }
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.host == host && t.name == name)
        {
            self.active = Some(i);
        }
        cx.notify();
    }

    fn close_pop_out(&mut self, key: &VmKey, cx: &mut Context<Self>) {
        if let Some(handle) = self.popped.remove(key) {
            // Not while that window may be the one being updated.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// Pop-out window `id` is closing by itself.
    fn forget_pop_out(&mut self, id: gpui::WindowId, cx: &mut Context<Self>) {
        self.popped.retain(|_, h| h.window_id() != id);
        cx.notify();
    }

    /// Shows the active tab's Summary page instead of its console.
    pub fn show_summary(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.active {
            self.tabs[i].summary = true;
            self.tabs[i].serial = false;
            cx.notify();
        }
    }

    /// Sends Ctrl+Alt+Del to the active tab's console.
    pub fn send_ctrl_alt_del(&mut self, cx: &mut Context<Self>) {
        self.send_key(vo_core::palette::SendKey::CtrlAltDel, cx);
    }

    /// Presses `k` in the open VM's console (VM > Send Key).
    pub fn send_key(&mut self, k: vo_core::palette::SendKey, cx: &mut Context<Self>) {
        if let Some(c) = self.active_console() {
            c.update(cx, |c, _| c.send_keys(&k.keysyms()));
        }
    }

    /// The console of the active tab, if it has one and shows it.
    pub fn active_console(&self) -> Option<Entity<ConsoleView>> {
        self.tab_console(self.active?)
    }

    /// The console VM tab `i` shows when it's open, if any.
    fn tab_console(&self, i: usize) -> Option<Entity<ConsoleView>> {
        let tab = &self.tabs[i];
        if tab.summary || tab.serial || self.popped.contains_key(&(tab.host, tab.name.clone())) {
            return None;
        }
        self.consoles
            .get(&(tab.host, tab.name.clone()))
            .map(|(c, _)| c.clone())
    }

    fn console_opened(
        &mut self,
        host: usize,
        name: String,
        socket: vo_core::console::GraphicsSocket,
        cx: &mut Context<Self>,
    ) {
        let key = (host, name);
        self.console_pending.remove(&key);
        let open_tab = self.tabs.iter().any(|t| t.host == host && t.name == key.1);
        let Some(stream) = socket.take() else { return };
        if !open_tab || self.consoles.contains_key(&key) || self.has_no_video(host, &key.1) {
            // The tab closed meanwhile, or the VM turned out to have no
            // screen; dropping the socket hangs up.
            return;
        }
        let keys = self.system_keys.clone();
        let leave = self.release_on_leave.clone();
        let hide = self.hide_host_pointer.clone();
        let covered = self.covered.clone();
        let view = cx.new(|cx| {
            ConsoleView::new(&key.1, stream, cx)
                .with_system_keys(keys)
                .with_release_on_leave(leave)
                .with_covered(covered)
                .with_hide_pointer(hide)
        });
        let shared = self.clipboard_shared(&key);
        let scaling = self.vm_scaling(&key);
        view.update(cx, |v, cx| {
            v.set_clipboard_shared(shared);
            v.set_scaling(scaling, cx);
        });
        let k = key.clone();
        let sub = cx.subscribe(&view, move |this, _, ev: &ConsoleViewEvent, cx| {
            match ev {
                ConsoleViewEvent::Closed(_) if this.reverting.remove(&k) => {
                    this.consoles.remove(&k);
                    this.sync_consoles(cx);
                }
                ConsoleViewEvent::Closed(reason) => {
                    this.consoles.remove(&k);
                    // Don't reopen by itself while the VM runs on. If the
                    // host already reported it stopped, the next power on
                    // should open a fresh console.
                    if matches!(
                        this.vm_state(k.0, &k.1),
                        Some(PowerState::Running | PowerState::Paused)
                    ) {
                        this.console_off.insert(k.clone());
                    }
                    if let Some(r) = reason {
                        this.notice = Some(format!("The console of {} closed: {r}", k.1));
                    }
                }
                ConsoleViewEvent::Grab(_) | ConsoleViewEvent::Holds => {}
            }
            cx.notify();
        });
        self.consoles.insert(key, (view, sub));
    }

    /// Asks for a fresh screenshot if the VM has a screen to show.
    fn refresh_screenshot(&mut self, host: usize, name: &str) {
        if self.consoles.contains_key(&(host, name.to_owned())) {
            return; // The console shows the screen live.
        }
        // A headless VM (no display) has no screen to grab.
        let headless = self.tabs.iter().any(|t| {
            t.host == host
                && t.name == name
                && matches!(&t.config, TabConfig::Loaded(d) if d.displays().is_empty() && !d.has_video())
        });
        if !headless
            && matches!(
                self.vm_state(host, name),
                Some(PowerState::Running | PowerState::Paused)
            )
        {
            self.send(host, HostCommand::Screenshot(name.into()));
        }
    }

    /// Keeps the active tab's screenshot fresh, like VMware's live
    /// thumbnail. Every few seconds while the window is open.
    /// Asks for a fresh screenshot of the active tab's VM.
    pub fn refresh_active_screenshot(&mut self, _cx: &mut Context<Self>) {
        if let Some(i) = self.active {
            let (host, name) = (self.tabs[i].host, self.tabs[i].name.clone());
            self.refresh_screenshot(host, &name);
        }
    }

    /// Reads the open VM's usage every second, for its Summary graphs.
    pub fn start_usage_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                if this.update(cx, |w, _| w.refresh_usage()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Asks the open VM's host for its usage counters, if it runs.
    pub fn refresh_usage(&mut self) {
        let Some(i) = self.active else { return };
        let (host, name) = (self.tabs[i].host, self.tabs[i].name.clone());
        if matches!(
            self.vm_state(host, &name),
            Some(PowerState::Running | PowerState::Paused)
        ) {
            self.send(host, HostCommand::FetchStats(name));
        }
    }

    /// The figures beside each usage graph: CPU, memory, disk, network.
    pub fn usage_text(&self, host: usize, name: &str) -> Vec<String> {
        let Some(h) = self.usage.get(&(host, name.to_owned())) else {
            return Vec::new();
        };
        let last = |v: Vec<f64>| v.last().copied().unwrap_or(0.);
        let cpu = h.cpu_percent().last().copied().unwrap_or(0.);
        let mem = h.memory_percent().last().copied().unwrap_or(0.);
        let total = h.latest().map_or(0, |s| s.memory_kib);
        vec![
            format!("{cpu:.0}%"),
            format!("{mem:.0}% of {}", vo_core::summary::format_kib(total)),
            vo_core::usage::fmt_rate(last(h.disk_bytes_per_sec())),
            vo_core::usage::fmt_rate(last(h.net_bytes_per_sec())),
        ]
    }

    /// CPU, memory, disk and network over the last minute.
    fn usage_panel(&self, host: usize, name: &str) -> Option<gpui::Stateful<gpui::Div>> {
        let h = self.usage.get(&(host, name.to_owned()))?;
        let t = self.theme;
        let text = self.usage_text(host, name);
        let scaled = |v: Vec<f64>| {
            // Rates scale to their own peak, at least 1 KiB/s.
            let peak = v.iter().copied().fold(1024., f64::max);
            v.into_iter().map(|x| (x / peak) as f32).collect::<Vec<_>>()
        };
        let pct = |v: Vec<f32>| v.into_iter().map(|p| p / 100.).collect::<Vec<_>>();
        let rows = [
            ("CPU", pct(h.cpu_percent()), t.accent),
            ("Memory", pct(h.memory_percent()), t.ok),
            ("Disk", scaled(h.disk_bytes_per_sec()), t.paused),
            ("Network", scaled(h.net_bytes_per_sec()), t.link),
        ];
        Some(
            div()
                .id("usage")
                .debug_selector(|| "usage".into())
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(14.))
                .rounded(px(10.))
                .bg(t.panel)
                .border_1()
                .border_color(t.border)
                .child(caps_heading(&t, "USAGE"))
                .children(
                    rows.into_iter()
                        .zip(text)
                        .map(|((label, values, color), value)| {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .text_size(text_xs())
                                        .child(div().text_color(t.text_muted).child(label))
                                        .child(div().text_color(t.text).child(value)),
                                )
                                .child(sparkline(&values, color, &t))
                        }),
                ),
        )
    }

    pub fn start_screenshot_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
                let alive = this.update(cx, |w, cx| w.refresh_active_screenshot(cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Applies an event from host `host`'s worker.
    pub fn apply(&mut self, host: usize, event: HostEvent, cx: &mut Context<Self>) {
        if self.removed.contains(&host) {
            return;
        }
        let listed = matches!(event, HostEvent::Domains(_));
        let before = self.hosts[host].status;
        self.apply_event(host, event, cx);
        if self.hosts[host].status != before {
            self.sync_connections(cx);
        }
        if listed && !self.restore_tabs.is_empty() {
            self.restore_tabs_on(host, cx);
        }
    }

    fn apply_event(&mut self, host: usize, event: HostEvent, cx: &mut Context<Self>) {
        let node = &mut self.hosts[host];
        match event {
            HostEvent::Connected => {
                node.status = HostStatus::Connected;
                self.send(host, HostCommand::FetchCaps);
                self.send(host, HostCommand::FetchResources);
            }
            HostEvent::Caps(caps) => {
                // A wizard opened before the host said what firmware it has
                // would otherwise make every VM BIOS.
                if let (Some((w, _)), Some(c)) = (&self.wizard, &caps) {
                    let c = c.clone();
                    w.update(cx, |w, cx| w.set_caps(host, c, cx));
                }
                self.caps[host] = caps;
            }
            HostEvent::Resources(r) => {
                if let Some((w, _)) = &self.wizard {
                    let r = r.clone();
                    w.update(cx, |w, cx| w.set_resources(host, r, cx));
                }
                self.resources[host] = Some(r);
            }
            HostEvent::UsbDevices(usb) => {
                if let Some(r) = self.resources[host].as_mut() {
                    r.usb = usb.clone();
                }
                if let Some((h, d, _)) = &self.settings
                    && *h == host
                {
                    d.update(cx, |d, cx| d.set_usb_devices(usb, cx));
                }
                cx.notify();
            }
            HostEvent::Screenshot { name, image } => match image {
                Some(t) => {
                    self.screens
                        .insert((host, name), Arc::new(render_image(&t)));
                }
                None => {
                    self.screens.remove(&(host, name));
                }
            },
            HostEvent::Stats { name, stats } => match stats {
                Some(s) => {
                    self.usage.entry((host, name)).or_default().push(s);
                    cx.notify();
                }
                None => {
                    self.usage.remove(&(host, name));
                }
            },
            HostEvent::Disconnected(err) => {
                // Said once: the worker's tries again while it's still down
                // don't bring a dismissed notice back.
                if node.status != HostStatus::Offline {
                    self.notice = Some(format!("{}: {err}", host_label(node)));
                }
                node.status = HostStatus::Offline;
                node.vms.clear();
                // Its tabs stay, to come back to. Their consoles went with
                // the connection and open again once it's back.
                self.consoles.retain(|k, _| k.0 != host);
                self.serials.retain(|k, _| k.0 != host);
                self.console_pending.retain(|k| k.0 != host);
                self.console_off.retain(|k| k.0 != host);
                self.screens.retain(|k, _| k.0 != host);
                self.usage.retain(|k, _| k.0 != host);
            }
            HostEvent::Domains(vms) => {
                node.status = HostStatus::Connected;
                // A guest that shut down may have finished installing: its
                // installer disc, if virt-oxide marked one, comes out.
                let stopped: Vec<String> = vms
                    .iter()
                    .filter(|v| v.state == PowerState::ShutOff)
                    .filter(|v| {
                        node.vms.iter().any(|o| {
                            o.name == v.name
                                && matches!(o.state, PowerState::Running | PowerState::Paused)
                        })
                    })
                    .map(|v| v.name.clone())
                    .collect();
                node.vms = vms;
                for name in stopped {
                    self.send(host, HostCommand::FinishInstall(name));
                }
                self.follow_renames(host);
                self.open_clones(host, cx);
                if let Some((h, name)) = self.open_when_listed.take() {
                    if h == host && self.hosts[host].vms.iter().any(|v| v.name == name) {
                        self.request_open(host, &name, cx);
                    } else {
                        self.open_when_listed = Some((h, name));
                    }
                }
                if let Some(((h, n), m, _)) = &self.snapshots
                    && *h == host
                {
                    let running = self.hosts[host].vms.iter().any(|v| {
                        &v.name == n && matches!(v.state, PowerState::Running | PowerState::Paused)
                    });
                    m.update(cx, |m, cx| m.set_running(running, cx));
                }
                if let Some((h, d, _)) = &self.settings
                    && *h == host
                {
                    let running = matches!(
                        self.vm_state(host, d.read(cx).domain_name()),
                        Some(PowerState::Running | PowerState::Paused)
                    );
                    d.update(cx, |d, cx| d.set_running(running, cx));
                }
                self.sync_consoles(cx);
            }
            HostEvent::Console { name, socket } => self.console_opened(host, name, socket, cx),
            HostEvent::Serial { name, socket } => self.serial_opened(host, name, socket, cx),
            HostEvent::NoVideo { name } => {
                // The serial console stands in, once the configuration
                // shows there is no video card.
                let key = (host, name);
                self.console_pending.remove(&key);
                self.console_off.insert(key);
            }
            HostEvent::NoVncDisplay { name, kind } => {
                let key = (host, name);
                self.console_pending.remove(&key);
                self.console_off.insert(key.clone());
                self.no_vnc.insert(key, kind);
            }
            HostEvent::Storage(view) => {
                if let Some((h, d, _)) = &self.settings
                    && *h == host
                {
                    let v = view.clone();
                    d.update(cx, |d, cx| d.set_storage(v, cx));
                }
                if let Some((h, b, _)) = &self.browser
                    && *h == host
                {
                    let v = view.clone();
                    b.update(cx, |b, cx| b.set_storage(v, cx));
                }
                if let Some((h, m, _)) = &self.storage
                    && *h == host
                {
                    m.update(cx, |m, cx| m.set_storage(view, cx));
                }
            }
            HostEvent::Host3d(probe) => {
                if let Some((h, d, _)) = &self.host3d
                    && *h == host
                {
                    d.update(cx, |d, cx| d.set_probe(probe, cx));
                }
            }
            HostEvent::Host3dApplied(result) => {
                if let Some((h, d, _)) = &self.host3d
                    && *h == host
                {
                    d.update(cx, |d, cx| d.set_applied(result, cx));
                }
            }
            HostEvent::Networks { list, nics, notes } => {
                if let Some((h, e, _)) = &self.networks
                    && *h == host
                {
                    e.update(cx, |e, cx| {
                        e.set_notes(notes, cx);
                        e.set_networks(list, nics, cx)
                    });
                }
            }
            HostEvent::Exporting { status, .. } => self.notice = Some(status),
            HostEvent::Exported { name, path } => {
                self.notice = Some(format!("Exported {name} to {path}"));
            }
            HostEvent::Copying { status } => self.notice = Some(status),
            HostEvent::Saved {
                name,
                folder,
                fresh_uefi,
            } => {
                let mut text = format!("Saved {name} to {folder}. File > Open brings it back.");
                if fresh_uefi {
                    text += " Its UEFI settings couldn't be read, so it will start with new ones.";
                }
                self.notice = Some(text);
            }
            HostEvent::Opened { name, xml } => {
                self.notice = Some(format!(
                    "Opened {name}. Its disks were copied to this host's storage; the saved folder is unchanged."
                ));
                if !self.focus_tab(host, &name, cx) {
                    let config = match Domain::parse(&xml) {
                        Ok(d) => TabConfig::Loaded(Box::new(d)),
                        Err(e) => TabConfig::Failed(format!(
                            "The host sent XML virt-oxide cannot read: {e}"
                        )),
                    };
                    self.push_tab(host, &name, config, cx);
                }
            }
            HostEvent::XmlHistory {
                name,
                versions,
                current,
            } => {
                if let Some(((h, n), d, _)) = &self.xml_history
                    && *h == host
                    && *n == name
                {
                    d.update(cx, |d, cx| d.set_history(versions, current, cx));
                }
            }
            HostEvent::DiskSnapshots { name, found } => {
                if let Some(((h, n), d, _)) = &self.delete_vm
                    && *h == host
                    && *n == name
                {
                    d.update(cx, |d, cx| d.set_snapshots(found, cx));
                }
            }
            HostEvent::Snapshots {
                name,
                list,
                current,
            } => {
                if let Some(m) = self.manager_for(host, &name) {
                    let tree = vo_core::snapshots::SnapshotTree::new(list, current);
                    m.update(cx, |m, cx| m.set_tree(tree, cx));
                }
            }
            HostEvent::Xml { name, xml } => {
                if let Some(((h, n), d, _)) = &self.delete_vm
                    && *h == host
                    && *n == name
                {
                    let zvols = d.update(cx, |d, cx| {
                        if d.set_xml(&xml, cx) {
                            d.zvol_paths()
                        } else {
                            Vec::new()
                        }
                    });
                    if !zvols.is_empty() {
                        self.send(
                            host,
                            HostCommand::FetchDiskSnapshots {
                                name: name.clone(),
                                paths: zvols,
                            },
                        );
                    }
                }
                if let Some(dir) = self.unpacked.remove(&(host, name.clone())) {
                    let _ = std::fs::remove_dir_all(dir);
                }
                if let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.host == host && t.name == name)
                {
                    tab.config = match Domain::parse(&xml) {
                        Ok(d) => TabConfig::Loaded(Box::new(d)),
                        Err(e) => TabConfig::Failed(format!(
                            "The host sent XML virt-oxide cannot read: {e}"
                        )),
                    };
                }
                // A VM with no video card opens on its serial console.
                if self.has_no_video(host, &name) {
                    self.sync_consoles(cx);
                }
                let key = (host, name.clone());
                // Clipboard sharing switched in Settings applies at once.
                if let Some((console, _)) = self.consoles.get(&key) {
                    let shared = self.clipboard_shared(&key);
                    console.update(cx, |c, _| c.set_clipboard_shared(shared));
                }
                if self
                    .customize_pending
                    .as_ref()
                    .is_some_and(|(k, _)| *k == key)
                {
                    let (key, power_on) = self.customize_pending.take().expect("checked");
                    if let Some(i) = self
                        .tabs
                        .iter()
                        .position(|t| (t.host, &t.name) == (host, &name))
                    {
                        self.active = Some(i);
                    }
                    self.open_settings(cx);
                    if power_on && self.settings.is_some() {
                        self.start_after_settings = Some(key);
                    }
                }
            }
            HostEvent::Failed {
                name,
                action,
                error,
            } => {
                if action == "save the settings of"
                    && let Some(dir) = self.unpacked.remove(&(host, name.clone()))
                {
                    let _ = std::fs::remove_dir_all(dir);
                }
                if action == HostCommand::OpenConsole(String::new()).verb() {
                    let key = (host, name.clone());
                    self.console_pending.remove(&key);
                    self.console_off.insert(key);
                }
                // The error says why; don't leave the tab on "Opening…".
                if action == HostCommand::OpenSerial(String::new()).verb() {
                    self.serial_pending.remove(&(host, name.clone()));
                    for tab in self.tabs.iter_mut() {
                        if tab.host == host && tab.name == name {
                            tab.serial = false;
                        }
                    }
                }
                if let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.host == host && t.name == name)
                    && matches!(tab.config, TabConfig::Loading)
                {
                    tab.config = TabConfig::Failed(error.clone());
                }
                let snapshot_action = [
                    HostCommand::FetchSnapshots(String::new()).verb(),
                    "take a snapshot of",
                    "revert to a snapshot of",
                    "delete a snapshot of",
                ]
                .contains(&action);
                let storage_verbs = [
                    "list the storage of",
                    "create the disk",
                    "delete the disk",
                    "expand the disk",
                    "convert the disk",
                    "compact the disk",
                ];
                if storage_verbs.contains(&action)
                    && let Some((h, m, _)) = &self.storage
                    && *h == host
                {
                    let msg = format!("Could not {action} {name}: {error}");
                    m.update(cx, |m, cx| m.set_host_error(msg, cx));
                    cx.notify();
                    return;
                }
                if [
                    "save the network",
                    "remove the network",
                    "list the networks of",
                ]
                .contains(&action)
                    && let Some((h, e, _)) = &self.networks
                    && *h == host
                {
                    let msg = format!("Could not {action} {name}: {error}");
                    e.update(cx, |e, cx| e.set_host_error(msg, cx));
                    cx.notify();
                    return;
                }
                if [
                    "read the configuration history of",
                    "restore an earlier configuration of",
                ]
                .contains(&action)
                    && let Some(((h, n), d, _)) = &self.xml_history
                    && *h == host
                    && *n == name
                {
                    let msg = format!("Could not {action} {name}: {error}");
                    d.update(cx, |d, cx| d.set_error(msg, cx));
                }
                if action == "revert to a snapshot of" {
                    self.reverting.remove(&(host, name.clone()));
                }
                if snapshot_action && let Some(m) = self.manager_for(host, &name) {
                    let msg = format!("Could not {action} {name}: {error}");
                    m.update(cx, |m, cx| m.set_error(msg, cx));
                }
                // Powering on a VM the host just failed to make only adds
                // "no domain named …": keep the reason it wasn't made.
                let unmade = format!(
                    "Could not {} {name}:",
                    HostCommand::define(String::new()).verb()
                );
                if action == HostCommand::Start(String::new()).verb()
                    && self
                        .notice
                        .as_deref()
                        .is_some_and(|n| n.starts_with(&unmade))
                {
                    cx.notify();
                    return;
                }
                self.notice = Some(format!("Could not {action} {name}: {error}"));
                // The host isn't set up for the VM's 3D: offer to set it up.
                if action == HostCommand::Start(String::new()).verb()
                    && self.host3d.is_none()
                    && vo_core::host_3d::is_3d_start_error(&error)
                {
                    let reason = format!(
                        "{name} couldn't power on: this host isn't set up for its 3D acceleration. QEMU said: {}",
                        error.trim()
                    );
                    self.open_host_3d(host, Some(reason), cx);
                }
                // QEMU couldn't open an image: offer to fix that and retry.
                if action == HostCommand::Start(String::new()).verb()
                    && self.path_fix.is_none()
                    && self.hosts[host].kind == HostKind::System
                    && let Some(path) = vo_core::path_access::denied_path(&error)
                    && let Some(access) = self.path_access.clone()
                {
                    let dirs = access.blocked(&path);
                    if !dirs.is_empty() {
                        self.open_path_access(
                            AccessPending::Start {
                                host,
                                name: name.clone(),
                            },
                            vec![path],
                            dirs,
                            cx,
                        );
                    }
                }
            }
        }
        cx.notify();
    }

    /// Sends a power action for the active tab's VM, if it makes sense now.
    pub fn power(&mut self, action: Power, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let (host, name) = (self.tabs[i].host, self.tabs[i].name.clone());
        self.power_vm(host, &name, action, cx);
    }

    /// Powers `name` on `host` on, off, and so on, if its state allows.
    pub fn power_vm(&mut self, host: usize, name: &str, action: Power, cx: &mut Context<Self>) {
        let name = name.to_owned();
        if !self
            .vm_state(host, &name)
            .is_some_and(|s| action.allowed(s))
        {
            return;
        }
        if matches!(action, Power::Pause | Power::Resume) && !self.driver(host).can_pause() {
            return;
        }
        if action == Power::On && self.venus_without_wrapper(host, &name) {
            // It would start, but Venus's render server would be killed by
            // QEMU's sandbox and nothing would say why.
            let reason = format!(
                "{name} uses Venus, and this host's QEMU wrapper for it is missing or out of date (it lets Venus VMs start the render server). Set up 3D to install the current one, then power it on."
            );
            self.open_host_3d(host, Some(reason), cx);
            return;
        }
        self.notice = None;
        self.send(host, action.command(&name));
        cx.notify();
    }

    /// `name` uses Venus and its host's QEMU is known to lack the current
    /// wrapper (set up by Set Up 3D) that lets Venus VMs start the render
    /// server.
    fn venus_without_wrapper(&self, host: usize, name: &str) -> bool {
        let venus = self.tabs.iter().any(|t| {
            t.host == host
                && t.name == name
                && matches!(&t.config, TabConfig::Loaded(d) if d.display3d().accel == vo_model::Accel::Venus)
        });
        venus
            && self.resources[host]
                .as_ref()
                .and_then(|r| r.qemu_3d.as_ref())
                .is_some_and(|q| !q.wrapper)
    }

    pub fn tab_titles(&self) -> Vec<&str> {
        std::iter::once("Home")
            .chain(self.tabs.iter().map(|t| t.name.as_str()))
            .collect()
    }

    /// The open VM tab, `None` for Home.
    pub fn active_tab(&self) -> Option<usize> {
        self.active
    }

    pub fn active_tab_title(&self) -> &str {
        self.active.map_or("Home", |i| self.tabs[i].name.as_str())
    }

    pub fn selected_vm(&self) -> Option<&str> {
        self.active.map(|i| self.tabs[i].name.as_str())
    }

    /// Whether the active tab has its configuration from the host.
    pub fn summary_loaded(&self) -> bool {
        self.active
            .is_some_and(|i| matches!(self.tabs[i].config, TabConfig::Loaded(_)))
    }

    /// Whether the Summary page has a screenshot of this VM to show.
    pub fn has_screenshot(&self, host: usize, name: &str) -> bool {
        self.screens.contains_key(&(host, name.to_owned()))
    }

    /// Shows the notice's whole text, as its Details button does.
    pub fn show_notice_details(&mut self, cx: &mut Context<Self>) {
        self.notice_open = true;
        cx.notify();
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Closes the notice, as its × does.
    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.notice_open = false;
        cx.notify();
    }

    /// Closes every tab, as closing them one by one does.
    pub fn close_all_tabs(&mut self, cx: &mut Context<Self>) {
        while !self.tabs.is_empty() {
            self.close_tab(self.tabs.len() - 1, cx);
        }
    }

    fn send(&mut self, host: usize, cmd: HostCommand) {
        match &self.links[host] {
            Some(link) => link.send(cmd),
            None => {
                self.notice = Some(format!(
                    "{} is not connected",
                    host_label(&self.hosts[host])
                ))
            }
        }
    }

    fn focus_tab(&mut self, host: usize, name: &str, cx: &mut Context<Self>) -> bool {
        match self
            .tabs
            .iter()
            .position(|t| t.host == host && t.name == name)
        {
            Some(i) => {
                self.active = Some(i);
                cx.notify();
                true
            }
            None => false,
        }
    }

    fn push_tab(&mut self, host: usize, name: &str, config: TabConfig, cx: &mut Context<Self>) {
        self.tabs.push(VmTab {
            host,
            name: name.to_owned(),
            config,
            summary: false,
            serial: false,
        });
        self.active = Some(self.tabs.len() - 1);
        self.save_tabs();
        cx.notify();
    }

    /// Remembers the open tabs for the next start, as VMware does.
    fn save_tabs(&self) {
        let Some(p) = &self.prefs else {
            return;
        };
        let mut open: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|t| Some(format!("{} {}", self.uris[t.host].as_ref()?, t.name)))
            .collect();
        // Tabs still waiting for their host stay remembered.
        open.extend(self.restore_tabs.iter().map(|(u, n)| format!("{u} {n}")));
        p.set(OPEN_TABS, &open.join("\t"));
    }

    /// Reopens remembered tabs whose VMs `host` now lists.
    fn restore_tabs_on(&mut self, host: usize, cx: &mut Context<Self>) {
        let Some(uri) = self.uris[host].clone() else {
            return;
        };
        let active = self.active;
        let (here, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.restore_tabs)
            .into_iter()
            .partition(|(u, n)| *u == uri && self.hosts[host].vms.iter().any(|v| &v.name == n));
        self.restore_tabs = rest;
        for (_, name) in here {
            self.request_open(host, &name, cx);
        }
        // Restoring doesn't pull the user off the tab they're on.
        self.active = active;
        cx.notify();
    }

    fn host_of(&self, name: &str) -> Option<usize> {
        self.hosts
            .iter()
            .position(|h| h.vms.iter().any(|v| v.name == name))
    }

    fn vm_state(&self, host: usize, name: &str) -> Option<PowerState> {
        self.hosts[host]
            .vms
            .iter()
            .find(|v| v.name == name)
            .map(|v| v.state)
    }

    /// Whether the open VM starts with its host.
    fn active_autostart(&self) -> bool {
        self.active.is_some_and(|i| {
            let tab = &self.tabs[i];
            self.hosts[tab.host]
                .vms
                .iter()
                .any(|v| v.name == tab.name && v.autostart)
        })
    }

    /// Starts the open VM with its host, or stops doing so.
    pub fn toggle_autostart(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let (host, name) = (self.tabs[i].host, self.tabs[i].name.clone());
        let on = !self.active_autostart();
        self.notice = None;
        self.send(host, HostCommand::SetAutostart { name, on });
        cx.notify();
    }

    fn active_state(&self) -> Option<PowerState> {
        let tab = &self.tabs[self.active?];
        self.vm_state(tab.host, &tab.name)
    }

    fn close_active(&mut self, _: &CloseTab, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.active {
            self.close_tab(i, cx);
        }
    }

    /// Shows tab `index` (`None` is Home).
    pub fn select_tab(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if index.is_none_or(|i| i < self.tabs.len()) {
            self.active = index;
            cx.notify();
        }
    }

    /// Opens the tab to the right of the open one (`forward`) or to its
    /// left, going round through Home.
    pub fn step_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = vo_core::tabs::step_tab(self.active, self.tabs.len(), forward);
        self.select_tab(next, cx);
    }

    /// In full screen, shows the next (or previous) powered-on VM's
    /// console in place of this one, as VMware's Ctrl+Alt+arrows do.
    /// Out of full screen it does nothing.
    pub fn step_powered_on(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.full_screen {
            return;
        }
        let on: Vec<bool> = (0..self.tabs.len())
            .map(|i| {
                let tab = &self.tabs[i];
                matches!(
                    self.vm_state(tab.host, &tab.name),
                    Some(PowerState::Running | PowerState::Paused)
                ) && self.tab_console(i).is_some()
            })
            .collect();
        let Some(next) = vo_core::tabs::step_powered_on(self.active, &on, forward) else {
            return;
        };
        // The guest being left mustn't keep the keyboard.
        if let Some(c) = self.active_console() {
            c.update(cx, |c, cx| c.release(cx));
        }
        self.select_tab(Some(next), cx);
        // The keyboard was in the console just hidden; the window keeps it,
        // so the next press switches again.
        window.focus(&self.focus, cx);
    }

    /// Closes VM tab `i`, hanging up its console.
    pub fn close_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(i);
        let key = (tab.host, tab.name);
        // Its menu would point at another tab now.
        self.tab_menu = None;
        self.save_tabs();
        self.close_pop_out(&key, cx);
        // Dropping the console view hangs up. Let go of the host's pointer
        // and keyboard first: the view may outlive the tab for a frame.
        if let Some((c, _)) = self.consoles.remove(&key) {
            c.update(cx, |c, cx| c.release(cx));
        }
        self.serials.remove(&key);
        self.console_pending.remove(&key);
        self.console_off.remove(&key);
        self.active = match self.active {
            // Like VMware: focus moves to the tab on the left, Home for the
            // first.
            Some(a) if a == i => i.checked_sub(1),
            Some(a) if a > i => Some(a - 1),
            other => other,
        };
        cx.notify();
    }

    fn state_color(&self, s: PowerState) -> Hsla {
        match s {
            PowerState::Running => self.theme.ok,
            PowerState::Paused | PowerState::Suspended => self.theme.paused,
            PowerState::ShutOff | PowerState::Crashed => self.theme.off,
        }
    }

    fn menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let menus = vo_core::menu::menus(&self.menu_context(cx));
        div()
            .h(px(MENU_BAR_HEIGHT))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(4.))
            .bg(t.chrome)
            .border_b_1()
            .border_color(t.border)
            .text_color(t.text_muted)
            .child(
                div()
                    .mr(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text)
                    .child(icons::icon(Icon::Logo, 20., t.text, cx))
                    .child("virt-oxide"),
            )
            .children(menus.into_iter().map(|m| {
                let title = m.title;
                let open = self.open_menu == Some(title);
                let id = format!("menu-{}", slug(title));
                div()
                    .relative()
                    .child(
                        div()
                            .id(SharedString::from(id.clone()))
                            .debug_selector(move || id.clone())
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .when(open, |d| d.bg(t.selection).text_color(t.text))
                            .when(!open, |d| d.hover(|d| d.bg(t.surface).text_color(t.text)))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open_submenu = None;
                                    this.open_menu = if this.open_menu == Some(title) {
                                        None
                                    } else {
                                        Some(title)
                                    };
                                    cx.notify();
                                }),
                            )
                            // Like any menu bar: with one menu down,
                            // pointing at another title opens that one.
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                if *hovered && this.open_menu.is_some_and(|m| m != title) {
                                    this.open_submenu = None;
                                    this.open_menu = Some(title);
                                    cx.notify();
                                }
                            }))
                            .child(title),
                    )
                    .when(open, |d| {
                        d.child(gpui::deferred(
                            self.menu_dropdown(m, false, cx)
                                .absolute()
                                .top(px(30.))
                                .left_0(),
                        ))
                    })
            }))
    }

    /// A menu's items in a dropdown: under its title in the bar, or (with
    /// `at_pointer`) where a library VM was right-clicked.
    /// The host's USB devices, ticked where the open VM has them.
    fn usb_dropdown(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let i = self.active?;
        let tab = &self.tabs[i];
        let TabConfig::Loaded(domain) = &tab.config else {
            return None;
        };
        let (host, name) = (tab.host, tab.name.clone());
        let passed = domain.usb_hostdevs();
        let mut rows: Vec<(u16, u16, String)> = self.resources[host]
            .as_ref()
            .map(|r| {
                r.usb
                    .iter()
                    .map(|d| (d.vendor_id, d.product_id, d.label()))
                    .collect()
            })
            .unwrap_or_default();
        for &(v, p) in &passed {
            if !rows.iter().any(|r| (r.0, r.1) == (v, p)) {
                rows.push((v, p, format!("USB device {v:04x}:{p:04x} (unplugged)")));
            }
        }
        let t = self.theme;
        Some(
            div()
                .min_w(px(300.))
                .py(px(4.))
                .bg(t.panel)
                .border_1()
                .border_color(t.border)
                .rounded(px(6.))
                .shadow_lg()
                .debug_selector(|| "usb-menu".into())
                .text_color(t.text)
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                    this.usb_menu = false;
                    cx.notify();
                }))
                .when(rows.is_empty(), |d| {
                    d.child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .text_color(t.text_muted)
                            .child("No USB devices on this host"),
                    )
                })
                .children(rows.into_iter().map(|(v, p, label)| {
                    let id = format!("usb-item-{v:04x}-{p:04x}");
                    let on = passed.contains(&(v, p));
                    let name = name.clone();
                    div()
                        .id(SharedString::from(id.clone()))
                        .debug_selector(move || id.clone())
                        .mx(px(4.))
                        .px(px(8.))
                        .h(px(28.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .hover(|d| d.bg(t.selection))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.usb_menu = false;
                            this.notice = None;
                            this.send(
                                host,
                                HostCommand::SetUsb {
                                    name: name.clone(),
                                    vendor: v,
                                    product: p,
                                    on: !on,
                                },
                            );
                            cx.notify();
                        }))
                        .child(div().w(px(14.)).text_color(t.accent).child(if on {
                            "✓"
                        } else {
                            ""
                        }))
                        .child(div().flex_1().child(label))
                        .child(
                            div()
                                .text_color(t.text_muted)
                                .text_xs()
                                .child(format!("{v:04x}:{p:04x}")),
                        )
                })),
        )
    }

    fn menu_dropdown(
        &self,
        m: vo_core::menu::Menu,
        at_pointer: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        const ROW: f32 = 26.;
        const SEPARATOR: f32 = 9.; // mt 4 + border 1 + pt 4
        let open_sub = self.open_submenu.clone();
        // The open submenu and how far down its item sits.
        let mut sub = None;
        let mut y = 0.;
        for item in &m.items {
            if item.separator_before {
                y += SEPARATOR;
            }
            if !item.submenu.is_empty()
                && item.enabled
                && open_sub.as_deref() == Some(slug(&item.label).as_str())
            {
                sub = Some((item.submenu.clone(), y));
            }
            y += ROW;
        }
        let list = self.menu_list(cx).children(
            m.items
                .into_iter()
                .map(|item| self.menu_row(item, false, cx)),
        );
        // Both lists sit in one box, so a click in the submenu isn't a
        // click outside the menu.
        div()
            .flex()
            .items_start()
            .on_mouse_down_out(cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                this.open_submenu = None;
                if at_pointer {
                    this.context_menu = None;
                    cx.notify();
                    return;
                }
                // A click on the bar itself is the titles' to handle.
                if ev.position.y < px(MENU_BAR_HEIGHT) {
                    return;
                }
                this.open_menu = None;
                cx.notify();
            }))
            .child(list)
            .children(sub.map(|(items, y)| {
                self.menu_list(cx)
                    .ml(px(-6.))
                    .mt(px(y))
                    .children(items.into_iter().map(|item| self.menu_row(item, true, cx)))
            }))
    }

    fn menu_list(&self, _cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        div()
            .min_w(px(260.))
            .py(px(4.))
            .bg(t.panel)
            .border_1()
            .border_color(t.border)
            .rounded(px(6.))
            .shadow_lg()
            .text_color(t.text)
            .occlude()
    }

    /// One menu item. `in_submenu`: pointing at it leaves its submenu open.
    fn menu_row(
        &self,
        item: vo_core::menu::MenuItem,
        in_submenu: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let item_slug = slug(&item.label);
        let id = format!("menu-item-{item_slug}");
        let command = item.command;
        let enabled = item.enabled;
        let parent = !item.submenu.is_empty();
        div()
            .when(item.separator_before, |d| {
                d.border_t_1().border_color(t.border).mt(px(4.)).pt(px(4.))
            })
            .child(
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id.clone())
                    .mx(px(4.))
                    .px(px(8.))
                    .h(px(26.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(!enabled, |d| d.text_color(t.text_muted.opacity(0.6)))
                    .when(enabled, |d| d.hover(|d| d.bg(t.selection)))
                    .when(
                        enabled && parent && self.open_submenu.as_deref() == Some(&item_slug),
                        |d| d.bg(t.selection),
                    )
                    .when(!in_submenu, |d| {
                        let item_slug = item_slug.clone();
                        d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if !*hovered {
                                return;
                            }
                            let want = (parent && enabled).then(|| item_slug.clone());
                            if this.open_submenu != want {
                                this.open_submenu = want;
                                cx.notify();
                            }
                        }))
                    })
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if !enabled {
                            return;
                        }
                        if parent {
                            this.open_submenu = Some(item_slug.clone());
                            cx.notify();
                            return;
                        }
                        this.open_menu = None;
                        this.context_menu = None;
                        this.open_submenu = None;
                        this.run_palette(PaletteAction::Run(command), window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(14.))
                            .text_color(t.accent)
                            .child(if item.checked { "✓" } else { "" }),
                    )
                    .child(div().flex_1().child(item.label))
                    .children(
                        item.shortcut
                            .map(|k| div().text_color(t.text_muted).text_xs().child(k)),
                    )
                    .when(parent, |d| {
                        d.child(div().text_color(t.text_muted).child("›"))
                    }),
            )
    }

    /// A toolbar button: its icon, its name too with toolbar labels on, and
    /// a tooltip saying what it does.
    #[allow(clippy::too_many_arguments)]
    fn tool_button(
        &self,
        id: &'static str,
        icon: Icon,
        label: &'static str,
        keys: Option<Hotkey>,
        enabled: bool,
        color: Option<Hsla>,
        cx: &gpui::App,
    ) -> gpui::Stateful<gpui::Div> {
        tool_button(
            self.theme,
            self.toolbar_labels,
            id,
            icon,
            label,
            keys,
            enabled,
            color,
            cx,
        )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let state = self.active_state();
        let driver = self.active_driver();
        let allowed = |action: Power| {
            let pauses = matches!(action, Power::Pause | Power::Resume);
            state.is_some_and(|s| action.allowed(s)) && (!pauses || driver.can_pause())
        };
        let power = |id, icon, label, keys, action: Power, color| {
            self.tool_button(id, icon, label, keys, allowed(action), color, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.power(action, cx)))
        };
        let power_on = power(
            "tool-power-on",
            Icon::Play,
            "Power on",
            Some(Hotkey::PowerOn),
            Power::On,
            Some(t.ok),
        );
        let pause = if state == Some(PowerState::Paused) {
            power(
                "tool-resume",
                Icon::Play,
                "Resume",
                Some(Hotkey::Pause),
                Power::Resume,
                None,
            )
        } else {
            power(
                "tool-pause",
                Icon::Pause,
                "Pause",
                Some(Hotkey::Pause),
                Power::Pause,
                None,
            )
        };
        let shut_down = power(
            "tool-shut-down",
            Icon::Power,
            "Shut down",
            Some(Hotkey::ShutDown),
            Power::ShutDown,
            None,
        );
        let power_off = power(
            "tool-power-off",
            Icon::Unplug,
            "Power off",
            Some(Hotkey::PowerOff),
            Power::Off,
            None,
        );
        let sep = || {
            div()
                .flex_none()
                .w(px(1.))
                .h(px(22.))
                .mx(px(6.))
                .bg(t.border_strong)
        };
        let has_vm = self.active.is_some() && driver.has_snapshots();
        let snapshot = self
            .tool_button(
                "tool-snapshot",
                Icon::Camera,
                "Take snapshot",
                None,
                has_vm,
                None,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.open_snapshots(true, window, cx)
            }));
        let manager = self
            .tool_button(
                "tool-snapshot-manager",
                Icon::History,
                "Snapshot manager",
                Some(Hotkey::Snapshots),
                has_vm,
                None,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.open_snapshots(false, window, cx)
            }));
        let loaded = self
            .active
            .is_some_and(|i| matches!(self.tabs[i].config, TabConfig::Loaded(_)));
        // Its menu drops from the button's bottom-left corner, like the
        // menu bar's.
        let usb_menu = self
            .usb_menu
            .then(|| self.usb_dropdown(cx))
            .flatten()
            .map(|menu| {
                div().absolute().top_full().left_0().child(gpui::deferred(
                    gpui::anchored().snap_to_window().child(menu),
                ))
            });
        let usb = div()
            .relative()
            .child(
                self.tool_button("tool-usb", Icon::Usb, "USB devices", None, loaded, None, cx)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                            if loaded {
                                this.usb_menu = true;
                                cx.notify();
                            }
                        }),
                    ),
            )
            .children(usb_menu);
        // Console and Summary are the two views of a running VM's tab.
        let running = self.active.is_some()
            && matches!(state, Some(PowerState::Running | PowerState::Paused));
        let console = self.active_console().is_some();
        let view_toggle = running.then(|| {
            if console {
                self.tool_button("tool-summary", Icon::Info, "Summary", None, true, None, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.show_summary(cx)))
            } else {
                self.tool_button(
                    "tool-console",
                    Icon::Monitor,
                    "Console",
                    None,
                    true,
                    None,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.show_console(cx)))
            }
        });
        let console_tools = console.then(|| {
            [
                self.tool_button(
                    "tool-ctrl-alt-del",
                    Icon::Keyboard,
                    "Send Ctrl+Alt+Del",
                    Some(Hotkey::SendCtrlAltDel),
                    true,
                    None,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send_ctrl_alt_del(cx))),
                self.tool_button(
                    "tool-fullscreen",
                    Icon::Maximize,
                    "Full screen",
                    Some(Hotkey::FullScreen),
                    true,
                    None,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_full_screen(window, cx)
                })),
            ]
        });
        let pop = self.active.map(|i| {
            let popped = self
                .popped
                .contains_key(&(self.tabs[i].host, self.tabs[i].name.clone()));
            let (icon, label) = if popped {
                (Icon::Dock, "Bring back to tab")
            } else {
                (Icon::PopOut, "Open in new window")
            };
            self.tool_button("tool-pop-out", icon, label, None, true, None, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pop_out(cx)))
        });
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(10.))
            .py(px(6.))
            .bg(t.surface)
            .border_b_1()
            .border_color(t.border)
            .child(
                // In a narrow window the buttons wrap onto a second row
                // and the search box shrinks; nothing runs off the side.
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(2.))
                    .child(power_on)
                    .child(pause)
                    .child(shut_down)
                    .child(power_off)
                    .child(sep())
                    .child(snapshot)
                    .child(manager)
                    .child(usb)
                    .when(view_toggle.is_some(), |d| d.child(sep()))
                    .children(view_toggle)
                    .children(console_tools.into_iter().flatten())
                    .children(pop),
            )
            .child(
                div()
                    .w(px(320.))
                    .min_w(px(150.))
                    .flex_shrink(1.)
                    .overflow_hidden()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(8.))
                    .bg(t.chrome)
                    .border_1()
                    .border_color(t.border_strong)
                    .text_color(t.text_muted)
                    .id("tool-search")
                    .debug_selector(|| "tool-search".into())
                    .hover(|d| d.border_color(t.accent).text_color(t.text_body))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_palette(window, cx)
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_w_0()
                            .child(icons::icon(Icon::Search, 15., t.text_muted, cx))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child("Search VMs, hosts, commands"),
                            ),
                    )
                    .child(
                        mono("Ctrl K")
                            .flex_none()
                            .text_size(px(11.))
                            .px(px(6.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(t.border_strong),
                    ),
            )
    }

    /// The library, or the strip it collapses to, with its drag handle.
    fn library_column(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        if !self.library_open {
            return div()
                .id("library-expand")
                .debug_selector(|| "library-expand".into())
                .w(px(26.))
                .flex_none()
                .pt(px(10.))
                .flex()
                .justify_center()
                .bg(t.panel)
                .border_r_1()
                .border_color(t.border)
                .text_color(t.text_muted)
                .hover(|d| d.bg(t.border).text_color(t.text))
                .child("»")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_library(cx)))
                .into_any_element();
        }
        div()
            .flex()
            .flex_none()
            .child(self.library(cx))
            .child(
                div()
                    .id("library-resize")
                    .debug_selector(|| "library-resize".into())
                    .w(px(5.))
                    .ml(px(-3.))
                    .h_full()
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    .when(self.resizing_library, |d| d.bg(t.accent))
                    .hover(|d| d.bg(t.border_strong))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                            this.resizing_library = true;
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }

    fn library(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let selected = self
            .active
            .map(|i| (self.tabs[i].host, self.tabs[i].name.as_str()));
        let mut list = div()
            .id("library")
            .w(px(self.library_width))
            .flex_none()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .bg(t.panel)
            .border_r_1()
            .border_color(t.border)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_between()
                    .items_center()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("library-collapse")
                                    .debug_selector(|| "library-collapse".into())
                                    .px(px(4.))
                                    .rounded(px(4.))
                                    .text_color(t.text_muted)
                                    .hover(|d| d.bg(t.border).text_color(t.text))
                                    .child("«")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.toggle_library(cx)
                                    })),
                            )
                            .child(caps_heading(&t, "LIBRARY")),
                    )
                    .child(
                        div()
                            .id("library-add-host")
                            .debug_selector(|| "library-add-host".into())
                            .px(px(6.))
                            .rounded(px(4.))
                            .text_size(text_xs())
                            .text_color(t.text_body)
                            .hover(|d| d.bg(t.border))
                            .child("+ Host")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_connect(window, cx)
                            })),
                    ),
            );
        let order = self.host_order.clone();
        let last = order.len().saturating_sub(1);
        for (pos, &hi) in order.iter().enumerate() {
            let host = &self.hosts[hi];
            let collapsed = self.host_collapsed(hi);
            let offline = host.status != HostStatus::Connected;
            let tag = match host.status {
                HostStatus::Offline => "offline",
                HostStatus::Disconnected => "not connected",
                HostStatus::Connecting => "connecting",
                HostStatus::Connected => host.kind.tag(),
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("library-host-{hi}")))
                    .group(SharedString::from(format!("library-host-{hi}")))
                    .debug_selector(move || format!("library-host-{hi}"))
                    .relative()
                    .flex_none()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.border))
                    .when(pos > 0, |d| d.mt(px(6.)))
                    // Right-click: what can be done with this host.
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.open_host_menu(hi, ev.position, cx)
                        }),
                    )
                    // A host that isn't connected connects; one that is
                    // folds open or shut.
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        match this.hosts[hi].status {
                            HostStatus::Disconnected | HostStatus::Offline => {
                                this.connect_host(hi, cx)
                            }
                            _ => this.toggle_host(hi, cx),
                        }
                    }))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if offline { t.text_muted } else { t.text })
                    .child(
                        div()
                            .debug_selector(move || format!("library-host-fold-{hi}"))
                            .flex_none()
                            .w(px(10.))
                            .text_color(t.text_muted)
                            .child(if collapsed { "▸" } else { "▾" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(host.label.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(text_xs())
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.text_muted)
                            // The controls take its place under the pointer
                            // (the text inside goes undrawn, so has no bounds).
                            .group_hover(format!("library-host-{hi}"), |s| s.invisible())
                            .child(
                                div()
                                    .debug_selector(move || format!("library-host-tag-{hi}"))
                                    .child(tag),
                            ),
                    )
                    // Last, so they're drawn over the row's name.
                    .child(self.host_controls(hi, pos > 0, pos < last, cx)),
            );
            if collapsed {
                continue;
            }
            for vm in &host.vms {
                let is_sel = selected == Some((hi, vm.name.as_str()));
                let name = vm.name.clone();
                let right: Option<gpui::AnyElement> = if vm.gpu {
                    Some(
                        div()
                            .flex_none()
                            .px(px(5.))
                            .rounded(px(4.))
                            .bg(t.gpu_badge_bg)
                            .text_color(t.gpu_badge_text)
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("GPU")
                            .into_any_element(),
                    )
                } else if vm.state != PowerState::ShutOff {
                    Some(
                        div()
                            .debug_selector(|| format!("library-vm-state-{}", vm.name))
                            .flex_none()
                            .text_size(text_xs())
                            .text_color(if is_sel {
                                t.selection_muted
                            } else {
                                t.text_muted
                            })
                            .child(vm.state.label())
                            .into_any_element(),
                    )
                } else {
                    None
                };
                list = list.child(
                    div()
                        // Keyed by host too: GPUI keeps click state by id,
                        // so a name used on two hosts left the later row
                        // unclickable.
                        .id(SharedString::from(format!("library-vm-{hi}-{}", vm.name)))
                        .debug_selector(|| format!("library-vm-{}", vm.name))
                        .flex_none()
                        .h(px(30.))
                        .pl(px(28.))
                        .pr(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .text_color(if is_sel { gpui::white() } else { t.text_body })
                        .when(is_sel, |d| d.bg(t.selection))
                        .when(!is_sel, |d| d.hover(|d| d.bg(t.border)))
                        .child(dot(self.state_color(vm.state)))
                        .child(
                            div()
                                .debug_selector(|| format!("library-vm-name-{}", vm.name))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(vm.name.clone()),
                        )
                        .children(right)
                        .on_click({
                            let name = name.clone();
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.request_open(hi, &name, cx)
                            })
                        })
                        // Right-click: the VM menu, for this VM.
                        .on_mouse_down(
                            gpui::MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                this.request_open(hi, &name, cx);
                                this.open_menu = None;
                                this.open_submenu = None;
                                this.host_menu = None;
                                this.context_menu = Some(ev.position);
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        list.child(div().flex_1())
    }

    /// Move up, move down and remove, shown while pointing at a host.
    fn host_controls(
        &self,
        hi: usize,
        up: bool,
        down: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = self.theme;
        let group = SharedString::from(format!("library-host-{hi}"));
        let connected = matches!(
            self.hosts[hi].status,
            HostStatus::Connected | HostStatus::Connecting
        );
        let control = |id: String, glyph: &'static str, tip: &'static str| {
            let sel = id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .px(px(4.))
                .rounded(px(4.))
                .font_weight(FontWeight::NORMAL)
                .text_color(t.text_muted)
                .hover(|d| d.bg(t.border).text_color(t.text))
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(tip).build(window, cx)
                })
                .child(glyph)
        };
        // Over the row's right end, so they take no room from the name
        // until the pointer is on the row.
        div()
            .absolute()
            .right(px(6.))
            .top_0()
            .h_full()
            .pl(px(4.))
            .bg(t.border)
            .flex()
            .items_center()
            .gap(px(2.))
            .invisible()
            .group_hover(group, |s| s.visible())
            .when(up, |d| {
                d.child(
                    control(format!("host-up-{hi}"), "↑", "Move up").on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.move_host(hi, -1, cx)
                        },
                    )),
                )
            })
            .when(down, |d| {
                d.child(
                    control(format!("host-down-{hi}"), "↓", "Move down").on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.move_host(hi, 1, cx)
                        },
                    )),
                )
            })
            .child(if connected {
                control(format!("host-disconnect-{hi}"), "⏏", "Disconnect").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.disconnect_host(hi, cx)
                    },
                ))
            } else {
                control(format!("host-connect-{hi}"), "↻", "Connect").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.connect_host(hi, cx)
                    },
                ))
            })
            .child(
                control(format!("host-remove-{hi}"), "×", "Remove from the library").on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.remove_host(hi, cx)
                    }),
                ),
            )
    }

    fn tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        // `index`: None for Home.
        let tab = |index: Option<usize>, label: String, color: Option<Hsla>, active: bool| {
            let id = match index {
                Some(i) => format!("tab-{i}"),
                None => "tab-home".to_owned(),
            };
            let sel = id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .flex_none()
                .h(px(32.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_t(px(6.))
                .cursor_pointer()
                .text_color(if active { t.text } else { t.text_body })
                .when(active, |d| {
                    d.bg(t.bg).border_1().border_b_0().border_color(t.border)
                })
                .when(!active, |d| d.hover(|d| d.bg(t.border)))
                .children(color.map(dot))
                .child(label)
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.select_tab(index, cx)),
                )
                .when_some(index, |d, i| {
                    d.on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.open_tab_menu(i, ev.position, cx)
                        }),
                    )
                })
                .when_some(index, |d, i| {
                    let close = format!("tab-close-{i}");
                    let sel = close.clone();
                    d.child(
                        div()
                            .id(SharedString::from(close))
                            .debug_selector(move || sel.clone())
                            .px(px(3.))
                            .rounded(px(4.))
                            .text_color(t.off)
                            .hover(|d| d.text_color(t.text).bg(t.border_strong))
                            .child("×")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(i, cx)
                            })),
                    )
                })
        };
        // A tab that has just been opened or switched to is scrolled into
        // view (Home is the strip's first child, VM tab `i` the next ones).
        let shown = (self.active, self.tabs.len());
        if self.tab_revealed.get() != Some(shown) {
            self.tab_revealed.set(Some(shown));
            self.tab_scroll
                .scroll_to_item(self.active.map_or(0, |i| i + 1));
        }
        // More tabs than fit scroll sideways, by the wheel or touchpad over
        // the strip. (No scrollbar: gpui-component's bar is drawn inside the
        // scrolling element and showed full width even with nothing to
        // scroll.)
        div()
            .id("tab-strip")
            .debug_selector(|| "tab-strip".to_owned())
            .flex_none()
            .w_full()
            .flex()
            .gap(px(2.))
            .px(px(8.))
            .pt(px(6.))
            .bg(t.panel)
            .border_b_1()
            .border_color(t.border)
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll)
            .child(tab(None, "Home".into(), None, self.active.is_none()))
            .children(self.tabs.iter().enumerate().map(|(i, vm)| {
                tab(
                    Some(i),
                    vm.name.clone(),
                    Some(
                        self.state_color(
                            self.vm_state(vm.host, &vm.name)
                                .unwrap_or(PowerState::ShutOff),
                        ),
                    ),
                    self.active == Some(i),
                )
            }))
    }

    /// Adds a VNC display to tab `i`'s VM, next to its SPICE one.
    fn add_vnc_display(&mut self, i: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[i];
        let TabConfig::Loaded(domain) = &tab.config else {
            return;
        };
        let mut d = (**domain).clone();
        d.add_vnc_display();
        self.send(tab.host, HostCommand::define(d.to_xml()));
        cx.notify();
    }

    /// Switches tab `i`'s VM from SPICE OpenGL to off-screen 3D.
    fn render_gl_off_screen(&mut self, i: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[i];
        let TabConfig::Loaded(domain) = &tab.config else {
            return;
        };
        let mut d = (**domain).clone();
        d.render_gl_off_screen();
        self.gl_switched.insert((tab.host, tab.name.clone()));
        self.send(tab.host, HostCommand::define(d.to_xml()));
        cx.notify();
    }

    /// Whether host `i` is reached over a network (once its resources
    /// are in).
    pub fn host_is_remote(&self, i: usize) -> bool {
        self.resources
            .get(i)
            .and_then(Option::as_ref)
            .is_some_and(|r| r.remote)
    }

    /// Whether host `i` has said what it has (networks, GPUs, ...).
    pub fn host_resources_known(&self, i: usize) -> bool {
        self.resources.get(i).is_some_and(Option::is_some)
    }

    /// Over the console of a VM on a remote host whose SPICE display does
    /// OpenGL: why it's black, and the way out. (On this computer the
    /// console reads the GPU buffers itself.)
    fn spice_gl_note(&self, i: usize, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = &self.theme;
        let vm = &self.tabs[i];
        let switched = self.gl_switched.contains(&(vm.host, vm.name.clone()));
        let gl = matches!(&vm.config, TabConfig::Loaded(d) if d.spice_gl())
            && self.host_is_remote(vm.host);
        if !gl && !switched {
            return None;
        }
        let text = if switched {
            "3D is now drawn off-screen, where the console can show it. Shut the VM down and power it on again for it to take effect."
        } else {
            "This VM's SPICE display draws with OpenGL, handing over GPU buffers that can't cross the network, so its console stays black here. Draw its 3D off-screen instead; it takes effect the next time the VM powers on."
        };
        Some(
            div()
                .id("console-spice-gl")
                .debug_selector(|| "console-spice-gl".into())
                .flex_none()
                .px(px(14.))
                .py(px(8.))
                .bg(t.warn_bg)
                .border_b_1()
                .border_color(t.warn_border)
                .text_color(t.warn_text)
                .text_size(text_xs())
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().child(text))
                .when(!switched, |d| {
                    d.child(
                        div()
                            .id("console-spice-gl-switch")
                            .debug_selector(|| "console-spice-gl-switch".into())
                            .flex_none()
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.link)
                            .hover(|d| d.underline())
                            .child("Draw 3D off-screen")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.render_gl_off_screen(i, cx)
                            })),
                    )
                })
                .into_any_element(),
        )
    }

    /// Tab `i`'s VM has no video card: what its console is, and a way to
    /// give it a screen.
    fn no_video_note(&self, i: usize, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = &self.theme;
        let TabConfig::Loaded(d) = &self.tabs[i].config else {
            return None;
        };
        if d.video_model().as_deref() != Some("none") {
            return None;
        }
        let text = if d.serial_port().is_some() {
            "This VM has no video card, so it has no screen: its console is the serial console."
        } else {
            "This VM has no video card and no serial port, so it has no console to show."
        };
        Some(
            div()
                .id("summary-no-video")
                .debug_selector(|| "summary-no-video".into())
                .p(px(14.))
                .rounded(px(10.))
                .bg(t.warn_bg)
                .border_1()
                .border_color(t.warn_border)
                .text_color(t.warn_text)
                .line_height(px(19.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(text)
                .child(
                    div()
                        .id("summary-add-video")
                        .debug_selector(|| "summary-add-video".into())
                        .cursor_pointer()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.link)
                        .hover(|d| d.underline())
                        .child("Add a video card (from the next power on)")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.add_video_card(i, cx)
                        })),
                )
                .into_any_element(),
        )
    }

    /// Gives tab `i`'s VM a virtio video card.
    fn add_video_card(&mut self, i: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[i];
        let TabConfig::Loaded(domain) = &tab.config else {
            return;
        };
        let mut d = (**domain).clone();
        d.set_video_model("virtio");
        self.send(tab.host, HostCommand::define(d.to_xml()));
        cx.notify();
    }

    /// Why the console can't show tab `i`'s VM, and what to do about it.
    fn no_vnc_note(&self, i: usize, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = &self.theme;
        let vm = &self.tabs[i];
        let kind = self.no_vnc.get(&(vm.host, vm.name.clone()))?;
        let added = matches!(&vm.config, TabConfig::Loaded(d) if d.vnc_display_index().is_some());
        let text = match (kind.is_empty(), added) {
            (true, true) => {
                "A display is added: shut the VM down and power it on again to see its screen."
                    .to_owned()
            }
            (true, false) => "This VM has no display, so there is no screen to show. Add one to use the console; it takes effect the next time the VM powers on."
                .to_owned(),
            (false, true) => format!(
                "This VM's display is {kind}, which the console can't show. A VNC display is added: shut the VM down and power it on again to use the console."
            ),
            (false, false) => format!(
                "This VM's display is {kind}, which the console can't show. Add a VNC display next to it; it takes effect the next time the VM powers on."
            ),
        };
        Some(
            div()
                .id("summary-no-vnc")
                .debug_selector(|| "summary-no-vnc".into())
                .p(px(14.))
                .rounded(px(10.))
                .bg(t.warn_bg)
                .border_1()
                .border_color(t.warn_border)
                .text_color(t.warn_text)
                .line_height(px(19.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(text)
                .when(!added, |d| {
                    d.child(
                        div()
                            .id("summary-add-vnc")
                            .debug_selector(|| "summary-add-vnc".into())
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.link)
                            .hover(|d| d.underline())
                            .child(if kind.is_empty() {
                                "Add a display"
                            } else {
                                "Add a VNC display"
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.add_vnc_display(i, cx)
                            })),
                    )
                })
                .into_any_element(),
        )
    }

    /// A tab whose host's connection dropped: what happened, while the
    /// host is tried again, with a way to try now or to stop.
    fn host_lost(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let h = self.tabs[i].host;
        let host = &self.hosts[h];
        let label = host_label(host);
        let trying = host.status == HostStatus::Connecting;
        let small = |id: &'static str, label: &'static str| {
            button(&t, label)
                .id(id)
                .debug_selector(move || id.into())
                .active(|s| s.opacity(0.75))
        };
        div()
            .id("host-lost")
            .debug_selector(|| "host-lost".into())
            .flex_1()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .bg(t.bg)
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child(format!("Lost the connection to {label}")),
            )
            .child(div().text_color(t.text_muted).child(if trying {
                "Reconnecting…".to_owned()
            } else {
                format!(
                    "virt-oxide keeps trying to reach it. {} comes back here when it does.",
                    self.tabs[i].name
                )
            }))
            .child(
                div()
                    .mt(px(6.))
                    .flex()
                    .gap(px(8.))
                    .child(small("host-lost-reconnect", "Reconnect Now").on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.connect_host(h, cx)),
                    ))
                    .child(small("host-lost-disconnect", "Disconnect").on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.disconnect_host(h, cx)),
                    )),
            )
    }

    fn summary(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let vm = &self.tabs[i];
        let host = &self.hosts[vm.host];
        let state = self
            .vm_state(vm.host, &vm.name)
            .unwrap_or(PowerState::ShutOff);
        let label = host_label(host);
        let (title, subtitle, primary, body): (String, String, &'static str, gpui::AnyElement) =
            match &vm.config {
                TabConfig::Loaded(domain) => {
                    let s = VmSummary::new(domain, state, &label);
                    let devices = div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(caps_heading(t, "DEVICES").px(px(16.)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .p(px(4.))
                                .rounded(px(10.))
                                .border_1()
                                .border_color(t.border)
                                .bg(t.panel)
                                .children(s.devices.iter().map(|(k, v)| {
                                    kv_row(
                                        t,
                                        150.,
                                        k.clone(),
                                        div().text_color(t.text).child(v.clone()),
                                    )
                                    .py(px(9.))
                                    .px(px(12.))
                                })),
                        );
                    (
                        s.title,
                        s.subtitle,
                        s.primary_action,
                        devices.into_any_element(),
                    )
                }
                TabConfig::Loading => (
                    vm.name.clone(),
                    format!("{} · {label}", state.label()),
                    VmSummary::primary_action_for(state),
                    div()
                        .debug_selector(|| "summary-loading".into())
                        .p(px(16.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(t.border)
                        .bg(t.panel)
                        .text_color(t.text_muted)
                        .child(format!("Reading configuration from {label}…"))
                        .into_any_element(),
                ),
                TabConfig::Failed(err) => (
                    vm.name.clone(),
                    format!("{} · {label}", state.label()),
                    VmSummary::primary_action_for(state),
                    div()
                        .p(px(14.))
                        .rounded(px(10.))
                        .bg(t.warn_bg)
                        .border_1()
                        .border_color(t.warn_border)
                        .text_color(t.warn_text)
                        .line_height(px(19.))
                        .child(format!("Could not read this VM's configuration: {err}"))
                        .into_any_element(),
                ),
            };
        let primary_power = match state {
            PowerState::Running => None,
            PowerState::Paused => Some(Power::Resume),
            _ => Some(Power::On),
        };
        let action = |label: &'static str| {
            div()
                .py(px(8.))
                .px(px(10.))
                .rounded(px(6.))
                .hover(|d| d.bg(t.border))
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.link)
                .child(label)
        };
        let has_pci = matches!(&vm.config, TabConfig::Loaded(d) if !d.pci_hostdevs().is_empty());
        let autostart = host.vms.iter().any(|v| v.name == vm.name && v.autostart);
        let no_vnc = self.no_vnc_note(i, cx);
        let no_video = self.no_video_note(i, cx);
        let headless =
            matches!(&vm.config, TabConfig::Loaded(d) if d.displays().is_empty() && !d.has_video());
        div()
            .flex_1()
            .flex()
            .gap(px(28.))
            .p(px(24.))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(
                        div()
                            .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child(title))
                            .child(div().mt(px(4.)).text_size(text_xs()).text_color(t.text_muted).child(subtitle)),
                    )
                    .child(
                        div()
                            .child(
                                action(primary)
                                    .id("summary-primary")
                                    .debug_selector(|| "summary-primary".into())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        match primary_power {
                                            Some(p) => this.power(p, cx),
                                            // "Open console" on a running VM.
                                            None => this.show_console(cx),
                                        }
                                    })),
                            )
                            .child(
                                action("Edit virtual machine settings")
                                    .id("summary-edit-settings")
                                    .debug_selector(|| "summary-edit-settings".into())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_settings(cx)
                                    })),
                            )
                            .child(
                                action("Configuration history")
                                    .id("summary-xml-history")
                                    .debug_selector(|| "summary-xml-history".into())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_xml_history(cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id("summary-autostart")
                                    .debug_selector(|| "summary-autostart".into())
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .py(px(8.))
                                    .px(px(10.))
                                    .rounded(px(6.))
                                    .group(crate::widgets::CHOICE)
                                    .hover(|d| d.bg(t.border))
                                    .cursor_pointer()
                                    .text_color(t.text_body)
                                    .child(crate::widgets::checkbox(t, autostart))
                                    .child("Start when the host boots")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.toggle_autostart(cx)
                                    })),
                            ),
                    )
                    .child(body),
            )
            .child(
                div()
                    .w(px(360.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child({
                        let shot = self.screens.get(&(vm.host, vm.name.clone())).cloned();
                        let live = matches!(state, PowerState::Running | PowerState::Paused);
                        div()
                            .id("summary-screen")
                            .debug_selector(|| "summary-screen".into())
                            .h(px(220.))
                            .rounded(px(10.))
                            .bg(t.bg_sunken)
                            .border_1()
                            .border_color(t.border)
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(t.off)
                            .map(|d| match shot {
                                Some(image) => d.child(
                                    img(ImageSource::Render(image))
                                        .size_full()
                                        .object_fit(ObjectFit::Contain),
                                ),
                                None if headless => d.child("No display"),
                                None => d.child("No screenshot yet"),
                            })
                            // Double-clicking the screen opens its console.
                            .when(live, |d| {
                                d.cursor_pointer().on_click(cx.listener(
                                    |this, ev: &ClickEvent, _, cx| {
                                        if ev.click_count() > 1 {
                                            this.show_console(cx);
                                        }
                                    },
                                ))
                            })
                    })
                    .children(no_vnc)
                    .children(no_video)
                    .children(self.usage_panel(vm.host, &vm.name))
                    .when(has_pci, |d| {
                        d.child(
                            div()
                                .p(px(14.))
                                .rounded(px(10.))
                                .bg(t.warn_bg)
                                .border_1()
                                .border_color(t.warn_border)
                                .text_color(t.warn_text)
                                .line_height(px(19.))
                                .child("This VM passes PCI devices through. virt-oxide rebinds them to vfio-pci at power on and back after shutdown."),
                        )
                    }),
            )
    }

    fn home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let running: usize = self
            .hosts
            .iter()
            .flat_map(|h| &h.vms)
            .filter(|v| v.state == PowerState::Running)
            .count();
        let total: usize = self.hosts.iter().map(|h| h.vms.len()).sum();
        div()
            .flex_1()
            .p(px(32.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(FontWeight::BOLD)
                    .child("Home"),
            )
            .child(
                div()
                    .text_color(t.text_muted)
                    .child(format!("{running} of {total} virtual machines running")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(
                        button(t, "Create a New Virtual Machine")
                            .id("home-new-vm")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "home-new-vm".into())
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.open_new_vm(cx)),
                            ),
                    )
                    .child(
                        button(t, "Open a Virtual Machine")
                            .id("home-open-vm")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "home-open-vm".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_vm_file(window, cx)
                            })),
                    )
                    .child(
                        button(t, "Virtual Network Editor")
                            .id("home-networks")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "home-networks".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_networks(window, cx)
                            })),
                    )
                    .child(
                        button(t, "Virtual Storage Manager")
                            .id("home-storage")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "home-storage".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_storage(window, cx)
                            })),
                    )
                    .child(
                        button(t, "Connect to a Host")
                            .id("home-connect")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "home-connect".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_connect(window, cx)
                            })),
                    )
                    .child(
                        button(t, "Connection Manager")
                            .id("home-connections")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "home-connections".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_connections(window, cx)
                            })),
                    ),
            )
    }

    /// What a popped-out VM's tab shows: where it went, and the way back.
    fn popped_placeholder(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let name = self.tabs[i].name.clone();
        div()
            .id("popped-out")
            .debug_selector(|| "popped-out".into())
            .flex_1()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .bg(t.bg)
            .text_color(t.text_muted)
            .child(icons::icon(Icon::PopOut, 40., t.text_muted, cx))
            .child(format!("{name} is open in its own window."))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button(&t, "Show Window")
                            .id("popped-out-show")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "popped-out-show".into())
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.show_console(cx)),
                            ),
                    )
                    .child(
                        crate::widgets::primary_button(&t, "Bring Back to Tab")
                            .id("popped-out-dock")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "popped-out-dock".into())
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pop_out(cx)),
                            ),
                    ),
            )
    }

    /// What the active console has of the host's input, and how to get it
    /// back, as VMware's status bar says it. It says only what is really
    /// held: a tablet's pointer moves freely, so then it speaks of the
    /// keyboard alone (which stays with the VM when the pointer leaves,
    /// unless Preferences says otherwise), and Super and Alt+Tab only
    /// while they are the guest's.
    pub fn console_hint(&self, cx: &gpui::App) -> Option<String> {
        let console = self.active_console()?;
        Some(self.input_hint(console.read(cx), cx))
    }

    /// [`Self::console_hint`] for any console, a popped-out one too.
    pub fn input_hint(&self, c: &ConsoleView, cx: &gpui::App) -> String {
        let keys = crate::hotkeys::current(cx);
        if !c.grabbed() {
            return match keys.label(vo_core::hotkeys::Hotkey::GrabInput) {
                Some(grab) => {
                    format!("Click in the console, type, or press {grab} to send input to the VM")
                }
                None => "Click in the console or type to send input to the VM".into(),
            };
        }
        let release = keys.release.label();
        let system = if c.holds_system_keys() {
            ", Super and Alt+Tab included"
        } else {
            ""
        };
        if c.holds_pointer() {
            format!("Mouse and keyboard go to the VM{system}. Press {release} to take them back")
        } else if self.release_on_leave() {
            format!(
                "Keyboard goes to the VM{system}. Move the pointer out or press {release} to take it back"
            )
        } else {
            format!(
                "Keyboard goes to the VM{system}. Press {release} or click outside the VM to take it back"
            )
        }
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let count = |st: HostStatus| {
            self.host_order
                .iter()
                .filter(|&&i| self.hosts[i].status == st)
                .count()
        };
        let connected = count(HostStatus::Connected);
        let mut hosts = format!(
            "{connected} {} connected · {} offline",
            if connected == 1 { "host" } else { "hosts" },
            count(HostStatus::Offline)
        );
        let connecting = count(HostStatus::Connecting);
        if connecting > 0 {
            hosts.push_str(&format!(" · {connecting} connecting"));
        }
        let waiting = count(HostStatus::Disconnected);
        if waiting > 0 {
            hosts.push_str(&format!(" · {waiting} not connected"));
        }
        div()
            .h(px(28.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(18.))
            .bg(t.chrome)
            .border_t_1()
            .border_color(t.border)
            .text_size(text_xs())
            .text_color(t.text_muted)
            .child(hosts)
            .children(self.console_hint(cx).map(|h| {
                div()
                    .debug_selector(|| "status-console-hint".into())
                    .min_w_0()
                    .truncate()
                    .child(h)
            }))
            .children(self.notice.clone().map(|n| {
                div()
                    .debug_selector(|| "status-notice".into())
                    .flex_1()
                    .min_w_0()
                    .text_color(t.warn_text)
                    .truncate()
                    .child(n.replace('\n', " "))
            }))
            .when(self.notice.is_some(), |d| {
                d.child(
                    div()
                        .id("notice-details")
                        .debug_selector(|| "notice-details".into())
                        .flex_none()
                        .px(px(8.))
                        .rounded(px(4.))
                        .text_color(t.text_body)
                        .hover(|d| d.bg(t.border))
                        .child(if self.notice_open { "Hide" } else { "Details" })
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.notice_open = !this.notice_open;
                            cx.notify();
                        })),
                )
            })
    }

    /// The whole of the status bar's message, over the window's corner,
    /// to read and copy.
    fn notice_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let text = self.notice.clone().filter(|_| self.notice_open)?;
        let t = self.theme;
        let copy = text.clone();
        let small = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .px(px(10.))
                .h(px(26.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .border_1()
                .border_color(t.border_strong)
                .hover(|d| d.bg(t.border))
                .child(label)
        };
        Some(
            div()
                .debug_selector(|| "notice-panel".into())
                .absolute()
                .bottom(px(36.))
                .right(px(16.))
                .w(px(680.))
                .max_h(px(360.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(14.))
                .rounded(px(8.))
                .bg(t.panel)
                .border_1()
                .border_color(t.border_strong)
                .shadow_lg()
                .occlude()
                .child(
                    div()
                        .id("notice-text")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .font_family(crate::theme::MONO_FONT)
                        .text_size(text_xs())
                        .line_height(px(17.))
                        .text_color(t.text)
                        .child(text),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .text_size(text_xs())
                        .child(small("notice-copy", "Copy").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()))
                        }))
                        .child(small("notice-dismiss", "Dismiss").on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.notice = None;
                                this.notice_open = false;
                                cx.notify();
                            },
                        ))),
                ),
        )
    }
}

impl MainWindow {
    /// The open dialog, drawn as a modal layer over the window (VMware's
    /// dialogs are modal; a layer works the same on X11 and Wayland).
    fn modal(&self) -> Option<impl IntoElement> {
        let (content, w, h) = if let Some((_, d, _)) = &self.host3d {
            (d.clone().into_any_element(), 760., 600.)
        } else if let Some((_, _, _, d, _)) = &self.path_fix {
            (d.clone().into_any_element(), 640., 420.)
        } else if let Some((d, _)) = &self.wizard {
            (d.clone().into_any_element(), 920., 620.)
        } else if let Some((_, d, _)) = &self.settings {
            (d.clone().into_any_element(), 1000., 660.)
        } else if let Some((_, d, _)) = &self.networks {
            (d.clone().into_any_element(), 980., 660.)
        } else if let Some((_, d, _)) = &self.storage {
            (d.clone().into_any_element(), 980., 660.)
        } else if let Some((_, d, _)) = &self.snapshots {
            (d.clone().into_any_element(), 920., 600.)
        } else if let Some((_, d, _)) = &self.xml_history {
            (d.clone().into_any_element(), 920., 600.)
        } else if let Some((_, d, _)) = &self.delete_vm {
            (d.clone().into_any_element(), 560., 400.)
        } else if let Some((_, d, _)) = &self.rename_vm {
            (d.clone().into_any_element(), 460., 210.)
        } else if let Some((_, d, _)) = &self.type_text {
            (d.clone().into_any_element(), 560., 360.)
        } else if let Some((d, _)) = &self.connect {
            (d.clone().into_any_element(), 720., 560.)
        } else if let Some((d, _)) = &self.connections {
            (d.clone().into_any_element(), 760., 480.)
        } else if let Some((d, _)) = &self.preferences {
            (d.clone().into_any_element(), 820., 620.)
        } else if let Some((d, _)) = &self.about {
            (d.clone().into_any_element(), 480., 350.)
        } else {
            return None;
        };
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::hsla(0., 0., 0., 0.6))
                .occlude()
                .child(
                    div()
                        .track_focus(&self.modal_focus)
                        .w(px(w))
                        .h(px(h))
                        .shadow_lg()
                        .rounded(px(12.))
                        .child(content),
                ),
        )
    }
}

/// GPUI draws images from BGRA frames.
fn render_image(t: &vo_core::host::Thumbnail) -> RenderImage {
    let mut bgra = t.rgba.clone();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buf = image::RgbaImage::from_raw(t.width, t.height, bgra)
        .expect("thumbnail size matches its pixels");
    RenderImage::new(vec![image::Frame::new(buf)])
}

fn host_label(host: &HostNode) -> String {
    match host.kind {
        HostKind::System => format!("{} (qemu:///system)", host.label),
        HostKind::Session => format!("{} (qemu:///session)", host.label),
        HostKind::Bhyve => format!("{} (bhyve:///system)", host.label),
        HostKind::Ssh => host.label.clone(),
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        if self.full_screen && self.active_console().is_none() {
            // The console went (another tab, Summary, the VM stopped).
            self.set_full_screen(false, window);
        }
        let full = self.full_screen;
        if self.focus_lost.is_none() {
            self.focus_lost = Some(cx.on_focus_lost(window, Self::keep_focus));
        }
        let covered = self.menu_showing()
            || self.palette.is_some()
            || self.browser.is_some()
            || self.modal().is_some();
        self.covered
            .set(covered.then(|| window.window_handle().window_id()));
        let connecting = self.active.is_some_and(|i| {
            let tab = &self.tabs[i];
            !tab.summary && self.console_pending.contains(&(tab.host, tab.name.clone()))
        });
        let popped = self.active.filter(|&i| {
            self.popped
                .contains_key(&(self.tabs[i].host, self.tabs[i].name.clone()))
        });
        let serial_tab = self.active.filter(|&i| self.tabs[i].serial);
        let lost = self
            .active
            .filter(|&i| self.hosts[self.tabs[i].host].status != HostStatus::Connected);
        let content = match (self.active, self.active_console()) {
            (Some(i), _) if lost.is_some() => self.host_lost(i, cx).into_any_element(),
            (Some(i), Some(console)) => match self.spice_gl_note(i, cx) {
                Some(note) => div()
                    .flex_1()
                    .size_full()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(note)
                    .child(console)
                    .into_any_element(),
                None => console.into_any_element(),
            },
            (Some(i), None) if serial_tab.is_some() => match self.active_serial() {
                Some(s) => s.into_any_element(),
                None => div()
                    .id("serial-connecting")
                    .debug_selector(|| "serial-connecting".into())
                    .flex_1()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::black())
                    .text_color(t.text_muted)
                    .child(format!("Opening {}'s serial console…", self.tabs[i].name))
                    .into_any_element(),
            },
            (Some(i), None) if popped.is_some() => {
                self.popped_placeholder(i, cx).into_any_element()
            }
            // A running VM opens on its console: show that it's coming,
            // not a flash of Summary first.
            (Some(i), None) if connecting => div()
                .id("console-connecting")
                .debug_selector(|| "console-connecting".into())
                .flex_1()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black())
                .text_color(t.text_muted)
                .child(format!("Connecting to {}'s display…", self.tabs[i].name))
                .into_any_element(),
            (Some(i), None) => self.summary(i, cx).into_any_element(),
            (None, _) => self.home(cx).into_any_element(),
        };
        div()
            .key_context("MainWindow")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close_active))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.dismiss(cx)))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| this.step_tab(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, _, cx| this.step_tab(false, cx)))
            .on_action(
                cx.listener(|this, _: &NextVm, window, cx| this.step_powered_on(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &PreviousVm, window, cx| {
                this.step_powered_on(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusNextControl, window, cx| {
                this.move_focus(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusPrevControl, window, cx| {
                this.move_focus(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.open_settings(cx)))
            .on_action(cx.listener(|this, _: &NewVm, _, cx| this.open_new_vm(cx)))
            .on_action(cx.listener(|this, _: &OpenVm, window, cx| this.open_vm_file(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSnapshots, window, cx| {
                this.open_snapshots(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SendCtrlAltDel, _, cx| this.send_ctrl_alt_del(cx)))
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)),
            )
            .on_action(cx.listener(|this, _: &GrabConsole, window, cx| {
                if let Some(c) = this.active_console() {
                    c.update(cx, |c, cx| c.grab(window, cx));
                }
            }))
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.open_preferences(window, cx)
            }))
            .on_action(cx.listener(|this, _: &RestartGuest, window, cx| {
                this.run_palette(PaletteAction::Run(Command::Restart), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ResetVm, window, cx| {
                this.run_palette(PaletteAction::Run(Command::Reset), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &TypeText, window, cx| this.open_type_text(window, cx)),
            )
            .on_action(cx.listener(|this, _: &PopOutVm, _, cx| this.toggle_pop_out(cx)))
            .on_action(cx.listener(|this, _: &ToggleLibrary, _, cx| this.toggle_library(cx)))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                if this.resizing_library {
                    this.drag_library(ev.position.x, cx);
                }
            }))
            .capture_any_mouse_up(
                cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| this.end_library_drag(cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleFullScreen, window, cx| {
                this.toggle_full_screen(window, cx)
            }))
            .on_action(cx.listener(|this, _: &PowerOn, _, cx| this.power(Power::On, cx)))
            .on_action(cx.listener(|this, _: &ShutDown, _, cx| this.power(Power::ShutDown, cx)))
            .on_action(cx.listener(|this, _: &PowerOff, _, cx| this.power(Power::Off, cx)))
            .on_action(cx.listener(|this, _: &Pause, _, cx| {
                let action = if this.active_state() == Some(PowerState::Paused) {
                    Power::Resume
                } else {
                    Power::Pause
                };
                this.power(action, cx)
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .font_family(UI_FONT)
            .text_size(text_sm())
            .map(|d| {
                if full {
                    d.child(div().flex_1().flex().min_h_0().child(content))
                } else {
                    d.child(self.menu_bar(cx)).child(self.toolbar(cx)).child(
                        div()
                            .flex_1()
                            .flex()
                            .min_h_0()
                            .child(self.library_column(cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(self.tab_strip(cx))
                                    .child(content)
                                    .child(self.status_bar(cx)),
                            ),
                    )
                }
            })
            .children(self.tab_menu.and_then(|(_, at)| {
                Some(gpui::deferred(
                    gpui::anchored()
                        .position(at)
                        .snap_to_window()
                        .child(self.tab_dropdown(cx)?),
                ))
            }))
            .children(self.host_menu.and_then(|(_, at)| {
                Some(gpui::deferred(
                    gpui::anchored()
                        .position(at)
                        .snap_to_window()
                        .child(self.host_dropdown(cx)?),
                ))
            }))
            .children(self.context_menu.and_then(|at| {
                let vm = vo_core::menu::menus(&self.menu_context(cx))
                    .into_iter()
                    .find(|m| m.title == "VM")?;
                Some(gpui::deferred(
                    gpui::anchored()
                        .position(at)
                        .snap_to_window()
                        .child(self.menu_dropdown(vm, true, cx)),
                ))
            }))
            .children(self.notice_panel(cx))
            .children(self.modal())
            .children(self.browser.as_ref().map(|(_, b, _)| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::hsla(0., 0., 0., 0.35))
                    .occlude()
                    .child(
                        div()
                            .track_focus(&self.browser_focus)
                            .w(px(760.))
                            .h(px(480.))
                            .shadow_lg()
                            .child(b.clone()),
                    )
            }))
            .children(self.palette.as_ref().map(|(p, _)| {
                div()
                    .id("palette-backdrop")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .justify_center()
                    .pt(px(72.))
                    .bg(gpui::hsla(0., 0., 0., 0.35))
                    .occlude()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.palette = None;
                            let focus = this.focus.clone();
                            window.focus(&focus, cx);
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .child(p.clone()),
                    )
            }))
    }
}

/// A toolbar button's hover text.
/// A minute of values (0–1, oldest first) as bars, newest on the right.
fn sparkline(values: &[f32], color: Hsla, t: &Theme) -> gpui::Div {
    const H: f32 = 32.;
    let n = vo_core::usage::UsageHistory::POINTS;
    let pad = n.saturating_sub(values.len());
    let bars = std::iter::repeat_n(0., pad).chain(values.iter().copied());
    div()
        .h(px(H))
        .flex()
        .items_end()
        .gap(px(1.))
        .rounded(px(4.))
        .bg(t.bg_sunken)
        .overflow_hidden()
        .children(bars.map(move |v| {
            div()
                .flex_1()
                .h(px((v.clamp(0., 1.) * H).max(1.)))
                .bg(color.opacity(if v > 0. { 0.85 } else { 0.25 }))
        }))
}

/// A toolbar button: an icon, its name when labels are on, and a tooltip
/// naming it and its shortcut.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tool_button(
    t: Theme,
    labels: bool,
    id: &'static str,
    icon: Icon,
    label: &'static str,
    keys: Option<Hotkey>,
    enabled: bool,
    color: Option<Hsla>,
    cx: &gpui::App,
) -> gpui::Stateful<gpui::Div> {
    let keys = keys.and_then(|h| crate::hotkeys::current(cx).label(h));
    let fg = match (enabled, color) {
        (false, _) => t.off,
        (true, Some(c)) => c,
        (true, None) => t.text_body,
    };
    let tip = match keys {
        Some(k) => format!("{label} ({k})"),
        None => label.to_owned(),
    };
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .h(px(32.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(if labels { 5. } else { 6. }))
        .rounded(px(6.))
        .text_color(fg)
        .when(color.is_some() && enabled, |d| {
            d.font_weight(FontWeight::MEDIUM)
        })
        .when(enabled, |d| d.hover(|d| d.bg(t.border)))
        .flex_none()
        .child(icons::icon(icon, if labels { 16. } else { 18. }, fg, cx))
        .when(labels, |d| {
            let label_id = format!("{id}-label");
            d.child(
                div()
                    .debug_selector(move || label_id.clone())
                    .text_size(px(11.))
                    .whitespace_nowrap()
                    .child(label),
            )
        })
        .tooltip(move |_, cx| {
            let tip = tip.clone();
            cx.new(|_| ToolTip {
                text: tip,
                theme: t,
            })
            .into()
        })
}

struct ToolTip {
    text: String,
    theme: Theme,
}

impl Render for ToolTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .debug_selector(|| "tooltip".into())
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(t.panel)
            .border_1()
            .border_color(t.border_strong)
            .shadow_md()
            .text_color(t.text)
            .font_family(UI_FONT)
            .text_size(text_xs())
            .child(self.text.clone())
    }
}
