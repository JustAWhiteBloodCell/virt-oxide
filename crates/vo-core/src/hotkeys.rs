//! Keyboard shortcuts the user can change in Preferences > Hot Keys, and
//! the modifiers that take input back from a grabbed console (VMware's
//! Ctrl+Alt). Kept in the settings file as only what differs from the
//! defaults, so a later default change still reaches everyone else.
//!
//! Shortcuts are spelled as GPUI binds them (`ctrl-alt-e`) and shown as
//! menus show them (`Ctrl+Alt+E`).

use std::collections::BTreeMap;

use crate::palette::Command;

/// Settings file keys.
pub const KEYS_PREF: &str = "hotkeys";
pub const RELEASE_PREF: &str = "release_keys";

/// Something a shortcut can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Hotkey {
    // Input.
    GrabInput,
    SendCtrlAltDel,
    FullScreen,
    NextVm,
    PreviousVm,
    // Power.
    PowerOn,
    Pause,
    ShutDown,
    PowerOff,
    Restart,
    Reset,
    // The open VM.
    Settings,
    Snapshots,
    TypeText,
    PopOut,
    // The app.
    NewVm,
    OpenVm,
    CloseTab,
    NextTab,
    PreviousTab,
    Palette,
    Library,
    Preferences,
    Quit,
}

/// How the Hot Keys page groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Console,
    Power,
    VirtualMachine,
    App,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Console => "Console",
            Self::Power => "Power",
            Self::VirtualMachine => "Virtual machine",
            Self::App => "Application",
        }
    }
}

impl Hotkey {
    /// Every one, in the order the Hot Keys page lists them.
    pub fn all() -> [Self; 24] {
        use Hotkey::*;
        [
            GrabInput,
            SendCtrlAltDel,
            FullScreen,
            NextVm,
            PreviousVm,
            PowerOn,
            Pause,
            ShutDown,
            PowerOff,
            Restart,
            Reset,
            Settings,
            Snapshots,
            TypeText,
            PopOut,
            NewVm,
            OpenVm,
            CloseTab,
            NextTab,
            PreviousTab,
            Palette,
            Library,
            Preferences,
            Quit,
        ]
    }

    pub fn group(self) -> Group {
        use Hotkey::*;
        match self {
            GrabInput | SendCtrlAltDel | FullScreen | NextVm | PreviousVm => Group::Console,
            PowerOn | Pause | ShutDown | PowerOff | Restart | Reset => Group::Power,
            Settings | Snapshots | TypeText | PopOut => Group::VirtualMachine,
            NewVm | OpenVm | CloseTab | NextTab | PreviousTab | Palette | Library | Preferences
            | Quit => Group::App,
        }
    }

    pub fn label(self) -> &'static str {
        use Hotkey::*;
        match self {
            GrabInput => "Grab input (send keys and mouse to the VM)",
            SendCtrlAltDel => "Send Ctrl+Alt+Del",
            FullScreen => "Full screen",
            NextVm => "Next powered-on VM tab (full screen)",
            PreviousVm => "Previous powered-on VM tab (full screen)",
            PowerOn => "Power on",
            Pause => "Pause or resume",
            ShutDown => "Shut down guest",
            PowerOff => "Power off",
            Restart => "Restart guest",
            Reset => "Reset",
            Settings => "Virtual machine settings",
            Snapshots => "Snapshot manager",
            TypeText => "Type text into the VM",
            PopOut => "Open in new window",
            NewVm => "New virtual machine",
            OpenVm => "Open a virtual machine",
            CloseTab => "Close tab",
            NextTab => "Next tab",
            PreviousTab => "Previous tab",
            Palette => "Command palette",
            Library => "Show or hide the library",
            Preferences => "Preferences",
            Quit => "Quit",
        }
    }

    /// As the settings file names it.
    pub fn slug(self) -> &'static str {
        use Hotkey::*;
        match self {
            GrabInput => "grab-input",
            SendCtrlAltDel => "send-ctrl-alt-del",
            FullScreen => "full-screen",
            NextVm => "next-vm",
            PreviousVm => "previous-vm",
            PowerOn => "power-on",
            Pause => "pause",
            ShutDown => "shut-down",
            PowerOff => "power-off",
            Restart => "restart",
            Reset => "reset",
            Settings => "settings",
            Snapshots => "snapshots",
            TypeText => "type-text",
            PopOut => "pop-out",
            NewVm => "new-vm",
            OpenVm => "open-vm",
            CloseTab => "close-tab",
            NextTab => "next-tab",
            PreviousTab => "previous-tab",
            Palette => "palette",
            Library => "library",
            Preferences => "preferences",
            Quit => "quit",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        Self::all().into_iter().find(|h| h.slug() == s)
    }

    /// VMware Workstation's shortcut where it has one.
    pub fn default_keys(self) -> Option<&'static str> {
        use Hotkey::*;
        Some(match self {
            GrabInput => "ctrl-g",
            SendCtrlAltDel => "ctrl-alt-insert",
            FullScreen => "ctrl-alt-enter",
            NextVm => "ctrl-alt-right",
            PreviousVm => "ctrl-alt-left",
            PowerOn => "ctrl-b",
            Pause => "ctrl-shift-p",
            ShutDown => "ctrl-e",
            PowerOff => "ctrl-alt-e",
            Settings => "ctrl-d",
            Snapshots => "ctrl-m",
            NewVm => "ctrl-n",
            OpenVm => "ctrl-o",
            CloseTab => "ctrl-w",
            NextTab => "ctrl-tab",
            PreviousTab => "ctrl-shift-tab",
            Palette => "ctrl-k",
            Library => "f9",
            Preferences => "ctrl-p",
            Quit => "ctrl-q",
            Restart | Reset | TypeText | PopOut => return None,
        })
    }

    /// The menu and palette command this shortcut runs. Pause also stands
    /// for Resume: one key does both, as in VMware.
    pub fn for_command(c: &Command) -> Option<Self> {
        use Hotkey::*;
        Some(match c {
            Command::PowerOn => PowerOn,
            Command::Pause | Command::Resume => Pause,
            Command::ShutDown => ShutDown,
            Command::PowerOff => PowerOff,
            Command::Restart => Restart,
            Command::Reset => Reset,
            Command::Settings => Settings,
            Command::Snapshots => Snapshots,
            Command::TypeText => TypeText,
            Command::PopOut => PopOut,
            Command::NewVm => NewVm,
            Command::OpenVm => OpenVm,
            Command::CloseTab => CloseTab,
            Command::OpenPalette => Palette,
            Command::ToggleLibrary => Library,
            Command::Preferences => Preferences,
            Command::Quit => Quit,
            Command::SendCtrlAltDel => SendCtrlAltDel,
            Command::FullScreen => FullScreen,
            _ => return None,
        })
    }
}

/// The modifiers that, held together, take keyboard and mouse back from a
/// grabbed console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReleaseKeys {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows/Super key.
    pub super_key: bool,
}

impl Default for ReleaseKeys {
    fn default() -> Self {
        Self {
            ctrl: true,
            alt: true,
            shift: false,
            super_key: false,
        }
    }
}

impl ReleaseKeys {
    /// How many are part of it. Fewer than two would take a key the guest
    /// needs on its own (Ctrl+C would let go of the console).
    pub fn count(self) -> usize {
        [self.ctrl, self.alt, self.shift, self.super_key]
            .into_iter()
            .filter(|b| *b)
            .count()
    }

    pub fn is_valid(self) -> bool {
        self.count() >= 2
    }

    /// Whether `held` includes every one of them.
    pub fn held(self, ctrl: bool, alt: bool, shift: bool, super_key: bool) -> bool {
        self.is_valid()
            && (!self.ctrl || ctrl)
            && (!self.alt || alt)
            && (!self.shift || shift)
            && (!self.super_key || super_key)
    }

    /// "Ctrl+Alt", as hints and menus show it.
    pub fn label(self) -> String {
        self.parts()
            .iter()
            .map(|p| modifier_label(p))
            .collect::<Vec<_>>()
            .join("+")
    }

    fn parts(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for (on, name) in [
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
            (self.super_key, "super"),
        ] {
            if on {
                out.push(name);
            }
        }
        out
    }

    /// As the settings file keeps it: `ctrl-alt`.
    pub fn encode(self) -> String {
        self.parts().join("-")
    }

    /// What [`encode`](Self::encode) wrote, or `None` for anything else
    /// (including fewer than two modifiers).
    pub fn decode(s: &str) -> Option<Self> {
        let mut r = Self {
            ctrl: false,
            alt: false,
            shift: false,
            super_key: false,
        };
        for p in s.trim().split('-') {
            match p {
                "ctrl" => r.ctrl = true,
                "alt" => r.alt = true,
                "shift" => r.shift = true,
                "super" => r.super_key = true,
                _ => return None,
            }
        }
        r.is_valid().then_some(r)
    }
}

/// Every shortcut and the release keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hotkeys {
    /// Only those changed from the default; `None` is "no shortcut".
    changed: BTreeMap<Hotkey, Option<String>>,
    pub release: ReleaseKeys,
}

impl Hotkeys {
    /// The shortcut for `h`, as GPUI binds it.
    pub fn keys(&self, h: Hotkey) -> Option<&str> {
        match self.changed.get(&h) {
            Some(k) => k.as_deref(),
            None => h.default_keys(),
        }
    }

    /// The shortcut for `h`, as menus show it.
    pub fn label(&self, h: Hotkey) -> Option<String> {
        self.keys(h).map(keys_label)
    }

    /// The shortcut a menu or palette item for `c` shows.
    pub fn label_for(&self, c: &Command) -> Option<String> {
        Hotkey::for_command(c).and_then(|h| self.label(h))
    }

    /// The action `keys` runs, if any.
    pub fn action_for(&self, keys: &str) -> Option<Hotkey> {
        let keys = normalize(keys)?;
        Hotkey::all()
            .into_iter()
            .find(|h| self.keys(*h) == Some(keys.as_str()))
    }

    /// Gives `h` the shortcut `keys` (`None` takes its shortcut away). A
    /// shortcut belongs to one action, so another that had it loses it:
    /// that one is returned, to say so.
    pub fn set(&mut self, h: Hotkey, keys: Option<&str>) -> Option<Hotkey> {
        let keys = keys.and_then(normalize);
        let taken = keys
            .as_deref()
            .and_then(|k| self.action_for(k))
            .filter(|other| *other != h);
        if let Some(other) = taken {
            self.put(other, None);
        }
        self.put(h, keys);
        taken
    }

    fn put(&mut self, h: Hotkey, keys: Option<String>) {
        if keys.as_deref() == h.default_keys() {
            self.changed.remove(&h);
        } else {
            self.changed.insert(h, keys);
        }
    }

    /// Back to VMware's shortcuts.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The `hotkeys` setting: `slug=keys` for each change, `none` for no
    /// shortcut, separated by spaces.
    pub fn encode_keys(&self) -> String {
        self.changed
            .iter()
            .map(|(h, k)| format!("{}={}", h.slug(), k.as_deref().unwrap_or("none")))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Reads the two settings back. Anything it can't read keeps its
    /// default, so a hand-edited file never loses the rest.
    pub fn decode(keys: Option<&str>, release: Option<&str>) -> Self {
        let mut out = Self {
            changed: BTreeMap::new(),
            release: release.and_then(ReleaseKeys::decode).unwrap_or_default(),
        };
        for part in keys.unwrap_or_default().split_whitespace() {
            let Some((slug, k)) = part.split_once('=') else {
                continue;
            };
            let Some(h) = Hotkey::from_slug(slug) else {
                continue;
            };
            if k == "none" {
                out.set(h, None);
            } else if normalize(k).is_some() {
                out.set(h, Some(k));
            }
        }
        out
    }
}

const MODIFIERS: [&str; 4] = ["ctrl", "alt", "shift", "super"];

/// `keys` with its modifiers in one order (`alt-ctrl-x` is `ctrl-alt-x`),
/// or `None` if it isn't one shortcut: a key, with at least one modifier
/// unless it's a function key (F9 alone is fine, X alone would stop typing).
pub fn normalize(keys: &str) -> Option<String> {
    let keys = keys.trim().to_ascii_lowercase();
    if keys.is_empty() || keys.contains(char::is_whitespace) {
        return None;
    }
    // The last part is the key; `-` itself can be one (`ctrl--`).
    let (mods, key) = match keys.strip_suffix("--") {
        Some(rest) => (rest, "-"),
        None => match keys.rsplit_once('-') {
            Some((m, k)) => (m, k),
            None => ("", keys.as_str()),
        },
    };
    if key.is_empty() || MODIFIERS.contains(&key) {
        return None;
    }
    let mut held = [false; 4];
    for m in mods.split('-').filter(|m| !m.is_empty()) {
        let m = match m {
            "control" => "ctrl",
            "cmd" | "platform" | "win" | "meta" => "super",
            m => m,
        };
        let i = MODIFIERS.iter().position(|x| *x == m)?;
        held[i] = true;
    }
    let function_key = key
        .strip_prefix('f')
        .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)));
    if !held.iter().any(|h| *h) && !function_key {
        return None;
    }
    let mut out: Vec<&str> = MODIFIERS
        .iter()
        .zip(held)
        .filter(|(_, h)| *h)
        .map(|(m, _)| *m)
        .collect();
    out.push(key);
    Some(out.join("-"))
}

fn modifier_label(m: &str) -> &'static str {
    match m {
        "ctrl" => "Ctrl",
        "alt" => "Alt",
        "shift" => "Shift",
        _ => "Super",
    }
}

/// `ctrl-alt-insert` as menus show it: `Ctrl+Alt+Ins`.
pub fn keys_label(keys: &str) -> String {
    let Some(keys) = normalize(keys) else {
        return keys.to_owned();
    };
    let (mods, key) = match keys.strip_suffix("--") {
        Some(rest) => (rest, "-"),
        None => keys.rsplit_once('-').unwrap_or(("", keys.as_str())),
    };
    let key = match key {
        "insert" => "Ins".to_owned(),
        "delete" => "Del".to_owned(),
        "escape" => "Esc".to_owned(),
        "pageup" => "Page Up".to_owned(),
        "pagedown" => "Page Down".to_owned(),
        "space" => "Space".to_owned(),
        k if k.starts_with('f') && k.len() > 1 && k[1..].parse::<u8>().is_ok() => k.to_uppercase(),
        k => {
            let mut c = k.chars();
            match c.next() {
                Some(first) => first.to_uppercase().chain(c).collect(),
                None => String::new(),
            }
        }
    };
    let mut parts: Vec<String> = mods
        .split('-')
        .filter(|m| !m.is_empty())
        .map(|m| modifier_label(m).to_owned())
        .collect();
    parts.push(key);
    parts.join("+")
}
