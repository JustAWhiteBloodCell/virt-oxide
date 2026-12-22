//! The command palette (Ctrl+K): what it lists and how typing narrows it.
//!
//! It lists the open VM's commands (only those its power state allows),
//! every VM on every connected host, and the app's own commands. Typing
//! keeps items whose label, or failing that whose detail, contains the
//! letters in order; matches at the start of the label or of a word rank
//! first.

use vo_model::PowerState;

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
    Restart,
    Reset,
    Rename,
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
    pub shortcut: Option<&'static str>,
    pub action: PaletteAction,
}

impl PaletteItem {
    fn command(label: impl Into<String>, shortcut: Option<&'static str>, c: Command) -> Self {
        Self {
            label: label.into(),
            detail: "Command".into(),
            shortcut,
            action: PaletteAction::Run(c),
        }
    }
}

/// Everything the palette offers, in the order shown before anything is
/// typed. `active` is the open VM, as (host, name).
pub fn items(hosts: &[HostNode], active: Option<(usize, &str)>) -> Vec<PaletteItem> {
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
        let vm_commands: [(&str, Option<&'static str>, Command, bool); 13] = [
            (
                "Power on",
                Some("Ctrl+B"),
                Command::PowerOn,
                matches!(state, ShutOff | Crashed | Suspended),
            ),
            ("Resume", None, Command::Resume, state == Paused),
            ("Open console of", None, Command::OpenConsole, on),
            (
                "Pause",
                Some("Ctrl+Shift+P"),
                Command::Pause,
                state == Running,
            ),
            (
                "Shut down",
                Some("Ctrl+E"),
                Command::ShutDown,
                state == Running,
            ),
            (
                "Power off",
                Some("Ctrl+Alt+E"),
                Command::PowerOff,
                matches!(state, Running | Paused | Crashed),
            ),
            ("Type text into", None, Command::TypeText, state == Running),
            ("Settings of", Some("Ctrl+D"), Command::Settings, true),
            (
                "Snapshot Manager of",
                Some("Ctrl+M"),
                Command::Snapshots,
                true,
            ),
            ("Configuration history of", None, Command::XmlHistory, true),
            ("Pop out", None, Command::PopOut, true),
            (
                "Save to a folder:",
                None,
                Command::SaveToFolder,
                state == ShutOff,
            ),
            ("Export to OVF:", None, Command::ExportOvf, state == ShutOff),
        ];
        out.extend(
            vm_commands
                .into_iter()
                .filter(|c| c.3)
                .map(|(verb, keys, c, _)| PaletteItem::command(format!("{verb} {name}"), keys, c)),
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
        PaletteItem::command("New virtual machine…", Some("Ctrl+N"), Command::NewVm),
        PaletteItem::command("Open a virtual machine…", Some("Ctrl+O"), Command::OpenVm),
        PaletteItem::command("Connect to host…", None, Command::ConnectHost),
        PaletteItem::command("Connection manager…", None, Command::ConnectionManager),
        PaletteItem::command("Virtual Network Editor", None, Command::NetworkEditor),
        PaletteItem::command("Virtual Storage Manager", None, Command::StorageManager),
        PaletteItem::command(
            "Set up 3D acceleration (Venus, virgl)…",
            None,
            Command::Setup3d,
        ),
        PaletteItem::command(
            "Switch between light and dark theme",
            None,
            Command::ToggleTheme,
        ),
    ]);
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
