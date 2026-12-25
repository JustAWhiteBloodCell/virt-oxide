//! No tray icon off Linux yet: the window closes and the app quits, as it
//! does on Linux without a panel that shows tray icons.

use std::sync::mpsc::{Receiver, channel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayRequest {
    Show,
    NewVm,
    Quit,
}

pub struct Icon;

impl Icon {
    pub fn new() -> (Self, Receiver<TrayRequest>) {
        (Self, channel().1)
    }
}

impl vo_ui::main_window::TrayControl for Icon {
    fn put_up(&self) -> bool {
        false
    }

    fn take_down(&self) {}
}
