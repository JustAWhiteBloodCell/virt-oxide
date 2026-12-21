//! Keeping the desktop's own shortcuts (Super, Alt+Tab, Print Screen) away
//! from the host while the console has the grab, so they reach the guest
//! instead of opening the host's Start menu. VMware Workstation and
//! virt-viewer do the same. Edit > Send System Keys to the VM turns it off.
//!
//! On X11 the window takes an active keyboard grab; on Wayland it asks the
//! compositor to inhibit its shortcuts (`zwp_keyboard_shortcuts_inhibit`;
//! GNOME asks the user once). Elsewhere, and for windows without a platform
//! handle (tests), nothing is grabbed.

use std::any::Any;
use std::rc::Rc;

use gpui::{App, Global, Window};

/// Holds the host's keyboard while it lives; dropping it gives the
/// shortcuts back to the desktop.
pub struct HostKeysGrab(#[allow(dead_code)] Box<dyn Any>);

impl HostKeysGrab {
    /// A grab that lasts as long as `holder` (released by its `Drop`).
    pub fn new(holder: impl Any) -> Self {
        Self(Box::new(holder))
    }
}

type Grabber = Rc<dyn Fn(&Window) -> Option<HostKeysGrab>>;

struct HostKeys(Grabber);

impl Global for HostKeys {}

/// Replaces how the host's keyboard is grabbed (tests watch it with this).
pub fn set_grabber(cx: &mut App, grab: impl Fn(&Window) -> Option<HostKeysGrab> + 'static) {
    cx.set_global(HostKeys(Rc::new(grab)));
}

/// Takes the desktop's shortcuts for `window`, if the platform allows it.
pub fn grab(window: &Window, cx: &App) -> Option<HostKeysGrab> {
    match cx.try_global::<HostKeys>() {
        Some(HostKeys(g)) => g.clone()(window),
        None => platform::grab(window),
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod platform {
    use gpui::Window;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

    use super::HostKeysGrab;

    pub fn grab(window: &Window) -> Option<HostKeysGrab> {
        let display = window.display_handle().ok()?.as_raw();
        let win = HasWindowHandle::window_handle(window).ok()?.as_raw();
        match (display, win) {
            (RawDisplayHandle::Xcb(d), RawWindowHandle::Xcb(w)) => {
                x11::grab(d.connection?.as_ptr(), w.window.get())
            }
            (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(w)) => {
                wayland::grab(d.display.as_ptr(), w.surface.as_ptr())
            }
            _ => None,
        }
    }

    mod x11 {
        use std::ffi::c_void;

        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, GrabStatus};
        use x11rb::xcb_ffi::XCBConnection;

        use super::HostKeysGrab;

        /// GPUI's own connection, so its events keep flowing to it.
        struct Grab {
            conn: XCBConnection,
        }

        impl Drop for Grab {
            fn drop(&mut self) {
                let _ = self.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                let _ = self.conn.flush();
            }
        }

        pub fn grab(connection: *mut c_void, window: u32) -> Option<HostKeysGrab> {
            // Safety: the pointer is GPUI's live xcb connection, which
            // outlasts the window; `false` leaves it open when dropped.
            let conn = unsafe { XCBConnection::from_raw_xcb_connection(connection, false) }.ok()?;
            let reply = conn
                .grab_keyboard(
                    true,
                    window,
                    x11rb::CURRENT_TIME,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .ok()?
                .reply()
                .ok()?;
            (reply.status == GrabStatus::SUCCESS).then(|| HostKeysGrab::new(Grab { conn }))
        }
    }

    mod wayland {
        use std::cell::RefCell;
        use std::ffi::c_void;

        use wayland_client::backend::{Backend, ObjectId};
        use wayland_client::protocol::{wl_registry, wl_seat, wl_surface::WlSurface};
        use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
        use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
            zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1 as Manager,
            zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1 as Inhibitor,
        };

        use super::HostKeysGrab;

        #[derive(Default)]
        struct State {
            manager: Option<Manager>,
            seat: Option<wl_seat::WlSeat>,
        }

        /// Our own queue on GPUI's display, bound once.
        struct Session {
            display: *mut c_void,
            conn: Connection,
            queue: EventQueue<State>,
            state: State,
        }

        thread_local! {
            static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
        }

        struct Grab {
            inhibitor: Inhibitor,
            conn: Connection,
        }

        impl Drop for Grab {
            fn drop(&mut self) {
                self.inhibitor.destroy();
                let _ = self.conn.flush();
            }
        }

        fn session(display: *mut c_void) -> Option<Session> {
            // Safety: `display` is GPUI's live wl_display, which outlasts
            // the windows; a foreign backend never closes it.
            let backend = unsafe { Backend::from_foreign_display(display.cast()) };
            let conn = Connection::from_backend(backend);
            let mut queue = conn.new_event_queue();
            let qh = queue.handle();
            conn.display().get_registry(&qh, ());
            let mut state = State::default();
            queue.roundtrip(&mut state).ok()?;
            Some(Session {
                display,
                conn,
                queue,
                state,
            })
        }

        pub fn grab(display: *mut c_void, surface: *mut c_void) -> Option<HostKeysGrab> {
            SESSION.with_borrow_mut(|s| {
                if s.as_ref().is_none_or(|s| s.display != display) {
                    *s = session(display);
                }
                let s = s.as_mut()?;
                let _ = s.queue.dispatch_pending(&mut s.state);
                let (manager, seat) = (s.state.manager.as_ref()?, s.state.seat.as_ref()?);
                // Safety: the pointer is the window's live wl_surface proxy.
                let id =
                    unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }.ok()?;
                let surface = WlSurface::from_id(&s.conn, id).ok()?;
                let inhibitor = manager.inhibit_shortcuts(&surface, seat, &s.queue.handle(), ());
                s.conn.flush().ok()?;
                Some(HostKeysGrab::new(Grab {
                    inhibitor,
                    conn: s.conn.clone(),
                }))
            })
        }

        impl Dispatch<wl_registry::WlRegistry, ()> for State {
            fn event(
                state: &mut Self,
                registry: &wl_registry::WlRegistry,
                event: wl_registry::Event,
                _: &(),
                _: &Connection,
                qh: &QueueHandle<Self>,
            ) {
                if let wl_registry::Event::Global {
                    name,
                    interface,
                    version,
                } = event
                {
                    match interface.as_str() {
                        "zwp_keyboard_shortcuts_inhibit_manager_v1" => {
                            state.manager = Some(registry.bind(name, 1, qh, ()));
                        }
                        "wl_seat" if state.seat.is_none() => {
                            state.seat = Some(registry.bind(name, version.min(5), qh, ()));
                        }
                        _ => {}
                    }
                }
            }
        }

        impl Dispatch<wl_seat::WlSeat, ()> for State {
            fn event(
                _: &mut Self,
                _: &wl_seat::WlSeat,
                _: wl_seat::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<Manager, ()> for State {
            fn event(
                _: &mut Self,
                _: &Manager,
                _: <Manager as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<Inhibitor, ()> for State {
            fn event(
                _: &mut Self,
                _: &Inhibitor,
                _: <Inhibitor as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
mod platform {
    use super::HostKeysGrab;

    pub fn grab(_: &gpui::Window) -> Option<HostKeysGrab> {
        None
    }
}
