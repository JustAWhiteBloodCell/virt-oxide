//! No tray icon off Linux yet: the window closes and the app quits, as it
//! does on Linux without a panel that shows tray icons.

use std::sync::mpsc::Receiver;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayRequest {
    Show,
    NewVm,
    Quit,
}

pub fn spawn() -> Option<((), Receiver<TrayRequest>)> {
    None
}
