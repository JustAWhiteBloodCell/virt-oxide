//! GPUI views for virt-oxide. Logic lives in `vo-core`; views only lay out
//! what the view models say. Every view has screenshot tests under `tests/`.

pub mod about;
pub mod assets;
pub mod connect;
pub mod connections;
pub mod console;
pub mod desktop_entry;
pub mod fixtures;
pub mod host_3d;
pub mod host_keys;
pub mod hotkeys;
pub mod icons;
pub mod main_window;
pub mod networks;
pub mod palette;
pub mod path_access;
pub mod pop_out;
pub mod preferences;
pub mod serial;
pub mod settings;
pub mod snapshots;
pub mod storage;
pub mod theme;
pub mod vm_dialogs;
pub mod volume_browser;
pub mod widgets;
pub mod window_state;
pub mod wizard;
pub mod xml_history;

use gpui::{App, actions};

actions!(
    virt_oxide,
    [
        CloseTab,
        NextTab,
        PreviousTab,
        NextVm,
        PreviousVm,
        NewVm,
        OpenVm,
        OpenSettings,
        PowerOn,
        ShutDown,
        PowerOff,
        Pause,
        GrabConsole,
        SendCtrlAltDel,
        OpenSnapshots,
        OpenPalette,
        Quit,
        ToggleFullScreen,
        ToggleLibrary,
        OpenPreferences,
        RestartGuest,
        ResetVm,
        TypeText,
        PopOutVm,
        /// Esc: closes the menu or dialog on top, as its Cancel would.
        Dismiss,
        /// Tab: the next control in the dialog on top.
        FocusNextControl,
        /// Shift+Tab: the one before.
        FocusPrevControl
    ]
);

/// The desktop file, icon and AppStream id (see `packaging/`).
pub const APP_ID: &str = "io.github.justawhitebloodcell.VirtOxide";

/// The tray's icon: the app icon as a one-colour (symbolic) glyph, which
/// the panel recolours to match its other icons.
pub const TRAY_ICON: &str = "io.github.justawhitebloodcell.VirtOxide-symbolic";

/// Sets up gpui-component (text inputs, scrollbars) with virt-oxide's bundled fonts, so
/// it never reaches for system fonts that may not be installed.
pub fn init_components(cx: &mut App) {
    gpui_component::init(cx);
    // `Theme::update` (not a direct write) also syncs gpui-base's typography,
    // which is what the text input actually reads.
    gpui_component::Theme::update(cx, |t| {
        t.font_family = theme::UI_FONT.into();
        t.mono_font_family = theme::MONO_FONT.into();
        // A list that runs past its box always shows a scrollbar, as
        // VMware's do; one that fits shows none.
        t.scrollbar_mode = gpui_component::scroll::ScrollbarMode::Always;
    });
}

/// VMware Workstation's shortcuts where they exist, or those set in
/// Preferences > Hot Keys ([`hotkeys`]). None of the app's fire while a
/// console has the grab: then every key goes to the guest.
pub fn bind_keys(cx: &mut App) {
    hotkeys::bind(cx);
}
