//! The command palette (Ctrl+K): what it lists and how typing narrows it.
//!
//! It lists the open VM's commands (only those its power state allows),
//! every VM on every connected host, and the app's own commands. Typing
//! keeps items whose label, or failing that whose detail, contains the
//! letters in order; matches at the start of the label or of a word rank
//! first.

use vo_model::PowerState;

use crate::hotkeys::Hotkeys;
use crate::library::{HostNode, HostStatus};

/// Something the palette can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewVm,
    OpenVm,
    ConnectHost,
    ConnectionManager,
    NetworkEditor,
    StorageManager,
    /// Set Up 3D Acceleration on a host.
    Setup3d,
    ToggleTheme,
    // The open VM's:
    PowerOn,
    Resume,
    Pause,
    ShutDown,
    PowerOff,
    OpenConsole,
    Settings,
    Snapshots,
    XmlHistory,
    // From the menu bar:
    OpenPalette,
    ShowSummary,
    ToggleLibrary,
    ToggleToolbarLabels,
    /// Sends the desktop's shortcuts (Super, Alt+Tab) to a grabbed console's
    /// guest, or leaves them with the host.
    ToggleSystemKeys,
    /// The open VM's guest takes the console's size whenever it changes,
    /// or keeps its own (View > Autofit Guest).
    ToggleAutofitGuest,
    /// Asks the open VM's guest once for the console's size.
    FitGuestNow,
    /// How the open VM's picture is scaled to its console.
    StretchGuest(crate::scaling::Stretch),
    /// Whole-number scaling with no smoothing for the open VM's console.
    ToggleSharpPixels,
    /// Edit > Preferences: appearance, input and hot keys.
    Preferences,
    Restart,
    Reset,
    Delete,
    FullScreen,
    /// Moves the open VM tab into a window of its own, or back.
    PopOut,
    /// Shows the open VM's serial console.
    SerialConsole,
    /// Copies the open (powered-off) VM.
    Clone,
    /// Saves the open (powered-off) VM as an OVF package (.ova or .ovf).
    ExportOvf,
    /// Saves the open (powered-off) VM, disks and all, to a folder that
    /// File > Open brings back.
    SaveToFolder,
    /// Starts the open VM with its host, or stops doing so.
    ToggleAutostart,
    SendCtrlAltDel,
    /// Presses a key combination in the open VM's console.
    SendKey(SendKey),
    /// Types text (pasted, or edited first) into the open VM's console.
    TypeText,
    /// Home (`None`) or the n-th VM tab.
    SelectTab(Option<usize>),
    CloseTab,
    /// Hides the window; the tray icon brings it back.
    HideToTray,
    Quit,
    About,
    ReportProblem,
}

/// A key combination the host keeps for itself (switching virtual
/// terminals, logging out), sent to the guest from VM > Send Key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendKey {
    CtrlAltBackspace,
    CtrlAltDel,
    /// Ctrl+Alt+F1 to F12: the guest's virtual terminals.
    CtrlAltF(u8),
    PrintScreen,
}

impl SendKey {
    /// In menu order, as virt-manager lists them.
    pub fn all() -> Vec<SendKey> {
        let mut keys = vec![Self::CtrlAltBackspace, Self::CtrlAltDel];
        keys.extend((1..=12).map(Self::CtrlAltF));
        keys.push(Self::PrintScreen);
        keys
    }

    pub fn label(self) -> String {
        match self {
            Self::CtrlAltBackspace => "Ctrl+Alt+Backspace".into(),
            Self::CtrlAltDel => "Ctrl+Alt+Del".into(),
            Self::CtrlAltF(n) => format!("Ctrl+Alt+F{n}"),
            Self::PrintScreen => "Print Screen".into(),
        }
    }

    /// X11 keysyms to press in order (and release in reverse).
    pub fn keysyms(self) -> Vec<u32> {
        const CTRL: u32 = 0xffe3;
        const ALT: u32 = 0xffe9;
        match self {
            Self::CtrlAltBackspace => vec![CTRL, ALT, 0xff08],
            Self::CtrlAltDel => vec![CTRL, ALT, 0xffff],
            Self::CtrlAltF(n) => vec![CTRL, ALT, 0xffbe + u32::from(n.clamp(1, 12)) - 1],
            Self::PrintScreen => vec![0xff61],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    /// Open (or go to) the VM's tab.
    OpenVm { host: usize, name: String },
    /// A command; VM commands act on the open VM.
    Run(Command),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteItem {
    pub label: String,
    /// The VM's host and state, or "Command".
    pub detail: String,
    /// Its shortcut as menus show it, from [`Hotkeys`].
    pub shortcut: Option<String>,
    pub action: PaletteAction,
}

impl PaletteItem {
    fn command(label: impl Into<String>, c: Command) -> Self {
        Self {
            label: label.into(),
            detail: "Command".into(),
            shortcut: None,
            action: PaletteAction::Run(c),
        }
    }
}

/// Everything the palette offers, in the order shown before anything is
/// typed, with the default shortcuts. `active` is the open VM, as (host, name).
pub fn items(hosts: &[HostNode], active: Option<(usize, &str)>) -> Vec<PaletteItem> {
    items_with(hosts, active, &Hotkeys::default())
}

/// [`items`], showing the shortcuts set in Preferences.
pub fn items_with(
    hosts: &[HostNode],
    active: Option<(usize, &str)>,
    keys: &Hotkeys,
) -> Vec<PaletteItem> {
    let mut out = Vec::new();
    let state = active.and_then(|(h, n)| {
        hosts
            .get(h)?
            .vms
            .iter()
            .find(|v| v.name == n)
            .map(|v| v.state)
    });
    if let (Some((_, name)), Some(state)) = (active, state) {
        use PowerState::*;
        let on = matches!(state, Running | Paused);
        let vm_commands: [(&str, Command, bool); 13] = [
            (
                "Power on",
                Command::PowerOn,
                matches!(state, ShutOff | Crashed | Suspended),
            ),
            ("Resume", Command::Resume, state == Paused),
            ("Open console of", Command::OpenConsole, on),
            ("Pause", Command::Pause, state == Running),
            ("Shut down", Command::ShutDown, state == Running),
            (
                "Power off",
                Command::PowerOff,
                matches!(state, Running | Paused | Crashed),
            ),
            ("Type text into", Command::TypeText, state == Running),
            ("Settings of", Command::Settings, true),
            ("Snapshot Manager of", Command::Snapshots, true),
            ("Configuration history of", Command::XmlHistory, true),
            ("Pop out", Command::PopOut, true),
            ("Save to a folder:", Command::SaveToFolder, state == ShutOff),
            ("Export to OVF:", Command::ExportOvf, state == ShutOff),
        ];
        out.extend(
            vm_commands
                .into_iter()
                .filter(|c| c.2)
                .map(|(verb, c, _)| PaletteItem::command(format!("{verb} {name}"), c)),
        );
    }
    for (h, host) in hosts.iter().enumerate() {
        if host.status != HostStatus::Connected {
            continue;
        }
        out.extend(host.vms.iter().map(|v| PaletteItem {
            label: v.name.clone(),
            detail: format!("{} · {}", host.label, v.state.label()),
            shortcut: None,
            action: PaletteAction::OpenVm {
                host: h,
                name: v.name.clone(),
            },
        }));
    }
    out.extend([
        PaletteItem::command("New virtual machine…", Command::NewVm),
        PaletteItem::command("Open a virtual machine…", Command::OpenVm),
        PaletteItem::command("Connect to host…", Command::ConnectHost),
        PaletteItem::command("Connection manager…", Command::ConnectionManager),
        PaletteItem::command("Virtual Network Editor", Command::NetworkEditor),
        PaletteItem::command("Virtual Storage Manager", Command::StorageManager),
        PaletteItem::command("Set up 3D acceleration (Venus, virgl)…", Command::Setup3d),
        PaletteItem::command("Switch between light and dark theme", Command::ToggleTheme),
        PaletteItem::command("Preferences…", Command::Preferences),
    ]);
    for item in &mut out {
        if let PaletteAction::Run(c) = &item.action {
            item.shortcut = keys.label_for(c);
        }
    }
    out
}

/// Indices of the items matching `query`, best first; all of them, in
/// order, when it is blank.
pub fn search(items: &[PaletteItem], query: &str) -> Vec<usize> {
    let q: Vec<char> = query.trim().to_lowercase().chars().collect();
    if q.is_empty() {
        return (0..items.len()).collect();
    }
    let mut scored: Vec<(i32, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            fuzzy(&q, &item.label)
                .or_else(|| fuzzy(&q, &item.detail).map(|s| s - 50))
                .map(|s| (s, i))
        })
        .collect();
    // Stable: equal scores keep the list's order.
    scored.sort_by_key(|&(s, _)| std::cmp::Reverse(s));
    scored.into_iter().map(|(_, i)| i).collect()
}

/// How well the letters of `q` (lowercase) appear in order in `text`, or
/// `None` if they don't.
fn fuzzy(q: &[char], text: &str) -> Option<i32> {
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let mut score = 0;
    let mut qi = 0;
    let mut last: Option<usize> = None;
    for (i, &c) in t.iter().enumerate() {
        if qi == q.len() {
            break;
        }
        if c != q[qi] {
            continue;
        }
        let word_start = i == 0 || !t[i - 1].is_alphanumeric();
        score += match (i, last) {
            (0, _) => 12,
            _ if word_start => 8,
            (_, Some(l)) if l + 1 == i => 5,
            _ => 1,
        };
        if let Some(l) = last {
            score -= (i - l - 1).min(5) as i32;
        }
        last = Some(i);
        qi += 1;
    }
    if qi < q.len() {
        return None;
    }
    let prefix: String = q.iter().collect();
    if text.to_lowercase().starts_with(&prefix) {
        score += 20;
    }
    Some(score)
}
