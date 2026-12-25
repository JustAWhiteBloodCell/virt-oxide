//! The tray icon (StatusNotifierItem, shown by KDE, GNOME with the
//! AppIndicator extension, waybar and most panels). Clicking it shows the
//! window; its menu also starts a new VM or quits.
//!
//! The icon comes and goes with Preferences › Tray Icon, so [`Icon`] puts
//! it up and takes it down; every icon it puts up asks on the same
//! channel.

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, channel};

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{MenuItem, StandardItem};

/// What the tray asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayRequest {
    Show,
    NewVm,
    Quit,
}

struct Tray {
    send: Sender<TrayRequest>,
}

impl Tray {
    fn item(&self, label: &str, req: TrayRequest) -> MenuItem<Self> {
        StandardItem {
            label: label.into(),
            activate: Box::new(move |t: &mut Self| {
                let _ = t.send.send(req);
            }),
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        vo_ui::APP_ID.into()
    }

    fn title(&self) -> String {
        "virt-oxide".into()
    }

    /// A one-colour glyph, like the panel's other icons, not the
    /// full-colour app icon.
    fn icon_name(&self) -> String {
        vo_ui::TRAY_ICON.into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.send.send(TrayRequest::Show);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            self.item("Show virt-oxide", TrayRequest::Show),
            self.item("New Virtual Machine…", TrayRequest::NewVm),
            MenuItem::Separator,
            self.item("Quit", TrayRequest::Quit),
        ]
    }
}

/// The tray icon, up or not.
pub struct Icon {
    send: Sender<TrayRequest>,
    up: RefCell<Option<Handle<Tray>>>,
}

impl Icon {
    pub fn new() -> (Self, Receiver<TrayRequest>) {
        let (send, recv) = channel();
        (
            Self {
                send,
                up: RefCell::default(),
            },
            recv,
        )
    }
}

impl vo_ui::main_window::TrayControl for Icon {
    /// False where there's no session bus or no panel that shows tray
    /// icons; the window then can't hide.
    fn put_up(&self) -> bool {
        let mut up = self.up.borrow_mut();
        if up.as_ref().is_some_and(|h| !h.is_closed()) {
            return true;
        }
        match (Tray {
            send: self.send.clone(),
        })
        .spawn()
        {
            Ok(handle) => {
                *up = Some(handle);
                true
            }
            Err(e) => {
                eprintln!("virt-oxide: no tray icon: {e}");
                false
            }
        }
    }

    fn take_down(&self) {
        if let Some(h) = self.up.borrow_mut().take() {
            drop(h.shutdown());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_shows_the_monochrome_glyph() {
        let (send, _recv) = channel();
        assert_eq!(ksni::Tray::icon_name(&Tray { send }), vo_ui::TRAY_ICON);
    }
}
