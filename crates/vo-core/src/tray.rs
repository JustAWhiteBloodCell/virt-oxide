//! Preferences › Workspace › System Tray: when the tray icon shows, and
//! what closing the main window does.

/// The settings key for [`TrayIcon`].
pub const ICON_PREF: &str = "tray_icon";
/// The settings key for [`CloseAction`].
pub const CLOSE_PREF: &str = "close_window";

/// When the tray icon is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayIcon {
    #[default]
    Always,
    /// Only while the main window is closed.
    WhileHidden,
}

impl TrayIcon {
    pub fn all() -> [Self; 2] {
        [Self::Always, Self::WhileHidden]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::WhileHidden => "while_hidden",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::all().into_iter().find(|c| c.name() == s)
    }

    /// Whether the icon should be up, given whether the window is open.
    pub fn wanted(self, window_open: bool) -> bool {
        match self {
            Self::Always => true,
            Self::WhileHidden => !window_open,
        }
    }
}

/// What closing the main window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloseAction {
    /// virt-oxide keeps running behind the tray icon.
    #[default]
    Hide,
    Quit,
}

impl CloseAction {
    pub fn all() -> [Self; 2] {
        [Self::Hide, Self::Quit]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Hide => "hide",
            Self::Quit => "quit",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::all().into_iter().find(|c| c.name() == s)
    }
}
