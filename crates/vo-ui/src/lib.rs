//! GPUI views for virt-oxide. Logic lives in `vo-core`; views only lay out
//! what the view models say. Every view has screenshot tests under `tests/`.

pub mod assets;
pub mod firmware_page;
pub mod fixtures;
pub mod main_window;
pub mod theme;
pub mod widgets;

use gpui::{App, KeyBinding, actions};

actions!(virt_oxide, [CloseTab]);

/// VMware Workstation's shortcuts where they exist.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("ctrl-w", CloseTab, Some("MainWindow"))]);
}
