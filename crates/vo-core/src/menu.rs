//! The menu bar: File, Edit, View, VM, Tabs and Help, as in VMware
//! Workstation. Items the open VM's state doesn't allow stay listed,
//! greyed out, so the menus keep their shape.

use vo_model::PowerState;

use crate::palette::{Command, SendKey};

/// What the menus depend on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuContext {
    /// The open VM's state; `None` on the Home tab.
    pub vm_state: Option<PowerState>,
    /// Titles of the open VM tabs.
    pub tabs: Vec<String>,
    /// The tab shown; `None` for Home.
    pub active_tab: Option<usize>,
    /// The library sidebar is showing.
    pub library_open: bool,
    /// Toolbar buttons show their names, not just icons.
    pub toolbar_labels: bool,
    /// The open VM tab shows in a window of its own.
    pub popped_out: bool,
    /// The open VM starts when its host boots.
    pub autostart: bool,
    /// The desktop shows virt-oxide's tray icon, so the window can hide.
    pub tray: bool,
    /// The open VM has a serial port for Serial Console to open.
    pub serial: bool,
    /// The open VM's tab shows its serial console.
    pub serial_shown: bool,
    /// While the console has the grab, the desktop's shortcuts (Super,
    /// Alt+Tab) go to the guest, not the host.
    pub system_keys: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub title: &'static str,
    pub items: Vec<MenuItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    pub shortcut: Option<&'static str>,
    pub command: Command,
    pub enabled: bool,
    /// Shows a tick (the current tab).
    pub checked: bool,
    /// Draws a divider above the item.
    pub separator_before: bool,
    /// Items that open beside this one; it runs no command itself.
    pub submenu: Vec<MenuItem>,
}

impl MenuItem {
    fn new(label: impl Into<String>, shortcut: Option<&'static str>, command: Command) -> Self {
        Self {
            label: label.into(),
            shortcut,
            command,
            enabled: true,
            checked: false,
            separator_before: false,
            submenu: Vec::new(),
        }
    }

    fn when(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn after_separator(mut self) -> Self {
        self.separator_before = true;
        self
    }
}

pub fn menus(c: &MenuContext) -> Vec<Menu> {
    use PowerState::*;
    let state = c.vm_state;
    let is = |f: fn(PowerState) -> bool| state.is_some_and(f);
    let vm = state.is_some();
    let on = is(|s| matches!(s, Running | Paused));
    let tab_open = c.active_tab.is_some();
    vec![
        Menu {
            title: "File",
            items: vec![
                MenuItem::new("New Virtual Machine…", Some("Ctrl+N"), Command::NewVm),
                MenuItem::new("Open…", Some("Ctrl+O"), Command::OpenVm),
                MenuItem::new("Connect to Host…", None, Command::ConnectHost),
                MenuItem::new("Connection Manager…", None, Command::ConnectionManager),
                MenuItem::new("Export to OVF…", None, Command::ExportOvf)
                    .when(is(|s| s == ShutOff))
                    .after_separator(),
                MenuItem::new("Close Tab", Some("Ctrl+W"), Command::CloseTab)
                    .when(tab_open)
                    .after_separator(),
                MenuItem::new("Minimize to Tray", None, Command::HideToTray).when(c.tray),
                MenuItem::new("Quit", Some("Ctrl+Q"), Command::Quit),
            ],
        },
        Menu {
            title: "Edit",
            items: vec![
                MenuItem::new("Command Palette…", Some("Ctrl+K"), Command::OpenPalette),
                MenuItem::new("Virtual Network Editor", None, Command::NetworkEditor)
                    .after_separator(),
                MenuItem::new("Virtual Storage Manager", None, Command::StorageManager),
                MenuItem::new("Set Up 3D Acceleration…", None, Command::Setup3d),
                {
                    let mut keys = MenuItem::new(
                        "Send System Keys to the VM",
                        None,
                        Command::ToggleSystemKeys,
                    )
                    .after_separator();
                    keys.checked = c.system_keys;
                    keys
                },
            ],
        },
        Menu {
            title: "View",
            items: vec![
                {
                    let mut lib = MenuItem::new("Library", Some("F9"), Command::ToggleLibrary);
                    lib.checked = c.library_open;
                    lib
                },
                {
                    let mut labels =
                        MenuItem::new("Show Toolbar Labels", None, Command::ToggleToolbarLabels);
                    labels.checked = c.toolbar_labels;
                    labels
                },
                MenuItem::new("Console", None, Command::OpenConsole)
                    .when(on)
                    .after_separator(),
                MenuItem::new("Summary", None, Command::ShowSummary).when(on),
                MenuItem::new("Full Screen", Some("Ctrl+Alt+Enter"), Command::FullScreen).when(on),
                MenuItem::new(
                    if c.popped_out {
                        "Bring Back to Tab"
                    } else {
                        "Open in New Window"
                    },
                    None,
                    Command::PopOut,
                )
                .when(tab_open),
                MenuItem::new("Switch Light/Dark Theme", None, Command::ToggleTheme)
                    .after_separator(),
            ],
        },
        Menu {
            title: "VM",
            items: vec![
                MenuItem::new("Power On", Some("Ctrl+B"), Command::PowerOn)
                    .when(is(|s| matches!(s, ShutOff | Crashed | Suspended))),
                MenuItem::new("Resume", Some("Ctrl+Shift+P"), Command::Resume)
                    .when(is(|s| s == Paused)),
                MenuItem::new("Pause", Some("Ctrl+Shift+P"), Command::Pause)
                    .when(is(|s| s == Running)),
                MenuItem::new("Shut Down", Some("Ctrl+E"), Command::ShutDown)
                    .when(is(|s| s == Running)),
                MenuItem::new("Power Off", Some("Ctrl+Alt+E"), Command::PowerOff)
                    .when(is(|s| matches!(s, Running | Paused | Crashed))),
                MenuItem::new("Restart Guest", None, Command::Restart).when(is(|s| s == Running)),
                MenuItem::new("Reset", None, Command::Reset).when(is(|s| s == Running)),
                MenuItem::new(
                    "Send Ctrl+Alt+Del",
                    Some("Ctrl+Alt+Ins"),
                    Command::SendCtrlAltDel,
                )
                .when(is(|s| s == Running))
                .after_separator(),
                {
                    let running = is(|s| s == Running);
                    let mut send =
                        MenuItem::new("Send Key", None, Command::SendCtrlAltDel).when(running);
                    send.submenu = SendKey::all()
                        .into_iter()
                        .map(|k| MenuItem::new(k.label(), None, Command::SendKey(k)))
                        .collect();
                    send
                },
                MenuItem::new("Type Text…", None, Command::TypeText).when(is(|s| s == Running)),
                // A debugging tool, so it lives here rather than the toolbar.
                {
                    let mut serial = MenuItem::new("Serial Console", None, Command::SerialConsole)
                        .when(on && c.serial);
                    serial.checked = c.serial_shown;
                    serial
                },
                MenuItem::new("Settings…", Some("Ctrl+D"), Command::Settings)
                    .when(vm)
                    .after_separator(),
                {
                    let mut auto =
                        MenuItem::new("Start with Host", None, Command::ToggleAutostart).when(vm);
                    auto.checked = c.autostart;
                    auto
                },
                MenuItem::new("Snapshot Manager…", Some("Ctrl+M"), Command::Snapshots).when(vm),
                MenuItem::new("Configuration History…", None, Command::XmlHistory).when(vm),
                MenuItem::new("Rename…", None, Command::Rename)
                    .when(is(|s| s == ShutOff))
                    .after_separator(),
                MenuItem::new("Clone…", None, Command::Clone).when(is(|s| s == ShutOff)),
                MenuItem::new("Save to Folder…", None, Command::SaveToFolder)
                    .when(is(|s| s == ShutOff)),
                MenuItem::new("Delete…", None, Command::Delete).when(is(|s| s == ShutOff)),
            ],
        },
        Menu {
            title: "Tabs",
            items: std::iter::once({
                let mut home = MenuItem::new("Home", None, Command::SelectTab(None));
                home.checked = c.active_tab.is_none();
                home
            })
            .chain(c.tabs.iter().enumerate().map(|(i, t)| {
                let mut item = MenuItem::new(t.clone(), None, Command::SelectTab(Some(i)));
                item.checked = c.active_tab == Some(i);
                item
            }))
            .chain(std::iter::once(
                MenuItem::new("Close Tab", Some("Ctrl+W"), Command::CloseTab)
                    .when(tab_open)
                    .after_separator(),
            ))
            .collect(),
        },
        Menu {
            title: "Help",
            items: vec![
                MenuItem::new("Report a Problem…", None, Command::ReportProblem),
                MenuItem::new("About virt-oxide", None, Command::About),
            ],
        },
    ]
}
