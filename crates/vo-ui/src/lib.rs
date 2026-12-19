//! GPUI views for virt-oxide. Logic lives in `vo-core`; views only lay out
//! what the view models say. Every view has screenshot tests under `tests/`.

pub mod assets;
pub mod fixtures;
pub mod main_window;
pub mod settings;
pub mod theme;
pub mod widgets;

use gpui::{App, KeyBinding, actions};

actions!(
    virt_oxide,
    [CloseTab, OpenSettings, PowerOn, ShutDown, PowerOff, Pause]
);

/// VMware Workstation's shortcuts where they exist.
pub fn bind_keys(cx: &mut App) {
    let ctx = Some("MainWindow");
    cx.bind_keys([
        KeyBinding::new("ctrl-w", CloseTab, ctx),
        KeyBinding::new("ctrl-b", PowerOn, ctx),
        KeyBinding::new("ctrl-d", OpenSettings, ctx),
        KeyBinding::new("ctrl-e", ShutDown, ctx),
        KeyBinding::new("ctrl-alt-e", PowerOff, ctx),
        KeyBinding::new("ctrl-shift-p", Pause, ctx),
    ]);
}
