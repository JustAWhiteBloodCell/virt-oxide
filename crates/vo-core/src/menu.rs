//! The menu bar: File, Edit, View, VM, Tabs and Help, as in VMware
//! Workstation. Items the open VM's state doesn't allow stay listed,
//! greyed out, so the menus keep their shape.

use vo_model::PowerState;

use crate::hotkeys::Hotkeys;
use crate::palette::{Command, SendKey};
use crate::scaling::{Scaling, Stretch};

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
    /// The open VM's console scaling.
    pub scaling: Scaling,
    /// The open VM's console can ask the guest for a size: spice-vdagent
    /// is up, or the VNC display takes SetDesktopSize.
    pub guest_resizes: bool,
    /// The shortcuts set in Preferences > Hot Keys.
    pub hotkeys: Hotkeys,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub title: &'static str,
    pub items: Vec<MenuItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    /// As the menu shows it, from the context's [`Hotkeys`].
    pub shortcut: Option<String>,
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
    fn new(label: impl Into<String>, command: Command) -> Self {
        Self {
            label: label.into(),
            shortcut: None,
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
    let mut menus = menus_without_keys(c);
    for m in &mut menus {
        for item in &mut m.items {
            // A submenu's parent runs nothing, so it has no shortcut.
            if item.submenu.is_empty() {
                item.shortcut = c.hotkeys.label_for(&item.command);
            }
        }
    }
    menus
}

fn menus_without_keys(c: &MenuContext) -> Vec<Menu> {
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
                MenuItem::new("New Virtual Machine…", Command::NewVm),
                MenuItem::new("Open…", Command::OpenVm),
                MenuItem::new("Connect to Host…", Command::ConnectHost),
                MenuItem::new("Connection Manager…", Command::ConnectionManager),
                MenuItem::new("Export to OVF…", Command::ExportOvf)
                    .when(is(|s| s == ShutOff))
                    .after_separator(),
                MenuItem::new("Close Tab", Command::CloseTab)
                    .when(tab_open)
                    .after_separator(),
                MenuItem::new("Minimize to Tray", Command::HideToTray).when(c.tray),
                MenuItem::new("Quit", Command::Quit),
            ],
        },
        Menu {
            title: "Edit",
            items: vec![
                MenuItem::new("Command Palette…", Command::OpenPalette),
                MenuItem::new("Virtual Network Editor", Command::NetworkEditor).after_separator(),
                MenuItem::new("Virtual Storage Manager", Command::StorageManager),
                MenuItem::new("Set Up 3D Acceleration…", Command::Setup3d),
                {
                    let mut keys =
                        MenuItem::new("Send System Keys to the VM", Command::ToggleSystemKeys)
                            .after_separator();
                    keys.checked = c.system_keys;
                    keys
                },
                MenuItem::new("Preferences…", Command::Preferences).after_separator(),
            ],
        },
        Menu {
            title: "View",
            items: vec![
                {
                    let mut lib = MenuItem::new("Library", Command::ToggleLibrary);
                    lib.checked = c.library_open;
                    lib
                },
                {
                    let mut labels =
                        MenuItem::new("Show Toolbar Labels", Command::ToggleToolbarLabels);
                    labels.checked = c.toolbar_labels;
                    labels
                },
                MenuItem::new("Console", Command::OpenConsole)
                    .when(on)
                    .after_separator(),
                MenuItem::new("Summary", Command::ShowSummary).when(on),
                MenuItem::new("Full Screen", Command::FullScreen).when(on),
                MenuItem::new(
                    if c.popped_out {
                        "Bring Back to Tab"
                    } else {
                        "Open in New Window"
                    },
                    Command::PopOut,
                )
                .when(tab_open),
                // VMware's Autosize and Stretch Guest.
                {
                    let mut fit = MenuItem::new("Autofit Guest", Command::ToggleAutofitGuest)
                        .when(on && c.guest_resizes)
                        .after_separator();
                    fit.checked = c.scaling.autofit;
                    fit
                },
                MenuItem::new("Fit Guest Now", Command::FitGuestNow)
                    .when(on && c.guest_resizes && !c.scaling.autofit),
                {
                    let mut stretch =
                        MenuItem::new("Stretch Guest", Command::StretchGuest(c.scaling.stretch))
                            .when(on);
                    stretch.submenu = Stretch::all()
                        .into_iter()
                        .map(|s| {
                            let mut item = MenuItem::new(s.label(), Command::StretchGuest(s));
                            item.checked = c.scaling.stretch == s;
                            item
                        })
                        .collect();
                    stretch
                },
                {
                    let mut sharp =
                        MenuItem::new("Sharp Pixels", Command::ToggleSharpPixels).when(on);
                    sharp.checked = c.scaling.sharp;
                    sharp
                },
                MenuItem::new("Switch Light/Dark Theme", Command::ToggleTheme).after_separator(),
            ],
        },
        Menu {
            title: "VM",
            items: vec![
                MenuItem::new("Power On", Command::PowerOn)
                    .when(is(|s| matches!(s, ShutOff | Crashed | Suspended))),
                MenuItem::new("Resume", Command::Resume).when(is(|s| s == Paused)),
                MenuItem::new("Pause", Command::Pause).when(is(|s| s == Running)),
                MenuItem::new("Shut Down", Command::ShutDown).when(is(|s| s == Running)),
                MenuItem::new("Power Off", Command::PowerOff)
                    .when(is(|s| matches!(s, Running | Paused | Crashed))),
                MenuItem::new("Restart Guest", Command::Restart).when(is(|s| s == Running)),
                MenuItem::new("Reset", Command::Reset).when(is(|s| s == Running)),
                MenuItem::new("Send Ctrl+Alt+Del", Command::SendCtrlAltDel)
                    .when(is(|s| s == Running))
                    .after_separator(),
                {
                    let running = is(|s| s == Running);
                    let mut send = MenuItem::new("Send Key", Command::SendCtrlAltDel).when(running);
                    send.submenu = SendKey::all()
                        .into_iter()
                        .map(|k| MenuItem::new(k.label(), Command::SendKey(k)))
                        .collect();
                    send
                },
                MenuItem::new("Type Text…", Command::TypeText).when(is(|s| s == Running)),
                // A debugging tool, so it lives here rather than the toolbar.
                {
                    let mut serial = MenuItem::new("Serial Console", Command::SerialConsole)
                        .when(on && c.serial);
                    serial.checked = c.serial_shown;
                    serial
                },
                MenuItem::new("Settings…", Command::Settings)
                    .when(vm)
                    .after_separator(),
                {
                    let mut auto =
                        MenuItem::new("Start with Host", Command::ToggleAutostart).when(vm);
                    auto.checked = c.autostart;
                    auto
                },
                MenuItem::new("Snapshot Manager…", Command::Snapshots).when(vm),
                MenuItem::new("Configuration History…", Command::XmlHistory).when(vm),
                MenuItem::new("Clone…", Command::Clone)
                    .when(is(|s| s == ShutOff))
                    .after_separator(),
                MenuItem::new("Save to Folder…", Command::SaveToFolder).when(is(|s| s == ShutOff)),
                MenuItem::new("Delete…", Command::Delete).when(is(|s| s == ShutOff)),
            ],
        },
        Menu {
            title: "Tabs",
            items: std::iter::once({
                let mut home = MenuItem::new("Home", Command::SelectTab(None));
                home.checked = c.active_tab.is_none();
                home
            })
            .chain(c.tabs.iter().enumerate().map(|(i, t)| {
                let mut item = MenuItem::new(t.clone(), Command::SelectTab(Some(i)));
                item.checked = c.active_tab == Some(i);
                item
            }))
            .chain(std::iter::once(
                MenuItem::new("Close Tab", Command::CloseTab)
                    .when(tab_open)
                    .after_separator(),
            ))
            .collect(),
        },
        Menu {
            title: "Help",
            items: vec![
                MenuItem::new("Report a Problem…", Command::ReportProblem),
                MenuItem::new("About virt-oxide", Command::About),
            ],
        },
    ]
}
