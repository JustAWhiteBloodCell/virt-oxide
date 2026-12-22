//! What the console holds of the host while it has the grab, as VMware
//! Workstation and virt-viewer do:
//!
//! - The pointer, kept inside the console: confined there for an absolute
//!   (tablet) pointer, locked in place for a relative one, whose motion
//!   then goes to the guest. X11 grabs the pointer and warps it; Wayland
//!   uses `zwp_pointer_constraints` and `zwp_relative_pointer`.
//! - The desktop's own shortcuts (Super, Alt+Tab, Print Screen), so they
//!   reach the guest instead of opening the host's Start menu. X11 grabs
//!   the keyboard; Wayland asks the compositor to inhibit its shortcuts
//!   (`zwp_keyboard_shortcuts_inhibit`; GNOME asks the user once). Edit >
//!   Send System Keys to the VM turns this off.
//!
//! Both go through GPUI's own X11 or Wayland connection. Elsewhere, and
//! for windows without a platform handle (tests), nothing is held.

use std::any::Any;
use std::rc::Rc;

use gpui::{App, Bounds, Global, Pixels, Point, Window};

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

/// The host pointer, held in the console while it has the grab: confined
/// to the console for an absolute (tablet) pointer, locked in place for a
/// relative one. Dropping it lets the pointer go.
pub trait PointerCapture {
    /// Motion of a locked pointer since last asked, in logical pixels,
    /// where the platform reports it itself (Wayland's relative pointer;
    /// a locked pointer sends no other motion). `None` where motion
    /// arrives as ordinary pointer moves.
    fn take_motion(&mut self) -> Option<(f64, f64)> {
        None
    }

    /// Whether motion comes from [`PointerCapture::take_motion`] rather
    /// than pointer moves.
    fn reports_motion(&self) -> bool {
        false
    }

    /// Moves the host pointer to `at` (window coordinates), where the
    /// platform lets an app do that (X11). Returns whether it moved.
    fn warp(&mut self, _at: Point<Pixels>) -> bool {
        false
    }
}

type Capturer = Rc<dyn Fn(&Window, Bounds<Pixels>, bool) -> Option<Box<dyn PointerCapture>>>;

struct PointerCapturer(Capturer);

impl Global for PointerCapturer {}

/// Replaces how the host pointer is captured (tests watch it with this).
pub fn set_pointer_capturer(
    cx: &mut App,
    capture: impl Fn(&Window, Bounds<Pixels>, bool) -> Option<Box<dyn PointerCapture>> + 'static,
) {
    cx.set_global(PointerCapturer(Rc::new(capture)));
}

/// Holds the host pointer in `area` (window coordinates) of `window`:
/// confined there, or locked in place when `relative`.
pub fn capture_pointer(
    window: &Window,
    area: Bounds<Pixels>,
    relative: bool,
    cx: &App,
) -> Option<Box<dyn PointerCapture>> {
    match cx.try_global::<PointerCapturer>() {
        Some(PointerCapturer(c)) => c.clone()(window, area, relative),
        None => platform::capture_pointer(window, area, relative),
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod platform {
    use gpui::{Bounds, Pixels, Window};
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

    use super::{HostKeysGrab, PointerCapture};

    enum Target {
        X11(*mut std::ffi::c_void, u32),
        Wayland(*mut std::ffi::c_void, *mut std::ffi::c_void),
    }

    fn target(window: &Window) -> Option<Target> {
        let display = window.display_handle().ok()?.as_raw();
        let win = HasWindowHandle::window_handle(window).ok()?.as_raw();
        match (display, win) {
            (RawDisplayHandle::Xcb(d), RawWindowHandle::Xcb(w)) => {
                Some(Target::X11(d.connection?.as_ptr(), w.window.get()))
            }
            (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(w)) => {
                Some(Target::Wayland(d.display.as_ptr(), w.surface.as_ptr()))
            }
            _ => None,
        }
    }

    pub fn grab(window: &Window) -> Option<HostKeysGrab> {
        match target(window)? {
            Target::X11(c, w) => x11::grab_keys(c, w),
            Target::Wayland(d, s) => wayland::inhibit_shortcuts(d, s),
        }
    }

    pub fn capture_pointer(
        window: &Window,
        area: Bounds<Pixels>,
        relative: bool,
    ) -> Option<Box<dyn PointerCapture>> {
        match target(window)? {
            Target::X11(c, w) => x11::grab_pointer(c, w, window.scale_factor(), relative),
            Target::Wayland(d, s) => wayland::constrain_pointer(d, s, area, relative),
        }
    }

    mod x11 {
        use std::ffi::c_void;

        use gpui::{Pixels, Point};
        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{ConnectionExt as _, EventMask, GrabMode, GrabStatus};
        use x11rb::xcb_ffi::XCBConnection;

        use super::super::{HostKeysGrab, PointerCapture};

        fn connection(ptr: *mut c_void) -> Option<XCBConnection> {
            // Safety: the pointer is GPUI's live xcb connection, which
            // outlasts the window; `false` leaves it open when dropped.
            // Using GPUI's own connection keeps its events flowing to it.
            unsafe { XCBConnection::from_raw_xcb_connection(ptr, false) }.ok()
        }

        struct Keys {
            conn: XCBConnection,
        }

        impl Drop for Keys {
            fn drop(&mut self) {
                let _ = self.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                let _ = self.conn.flush();
            }
        }

        pub fn grab_keys(connection_ptr: *mut c_void, window: u32) -> Option<HostKeysGrab> {
            let conn = connection(connection_ptr)?;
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
            (reply.status == GrabStatus::SUCCESS).then(|| HostKeysGrab::new(Keys { conn }))
        }

        struct Pointer {
            conn: XCBConnection,
            window: u32,
            scale: f32,
            cursor: u32,
        }

        impl PointerCapture for Pointer {
            fn warp(&mut self, at: Point<Pixels>) -> bool {
                let x = (f32::from(at.x) * self.scale).round() as i16;
                let y = (f32::from(at.y) * self.scale).round() as i16;
                let ok = self
                    .conn
                    .warp_pointer(x11rb::NONE, self.window, 0, 0, 0, 0, x, y)
                    .is_ok();
                let _ = self.conn.flush();
                ok
            }
        }

        impl Drop for Pointer {
            fn drop(&mut self) {
                let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
                if self.cursor != x11rb::NONE {
                    let _ = self.conn.free_cursor(self.cursor);
                }
                let _ = self.conn.flush();
            }
        }

        /// An empty cursor, so a relative guest's own pointer is the only
        /// one showing.
        fn blank_cursor(conn: &XCBConnection, window: u32) -> Option<u32> {
            let pixmap = conn.generate_id().ok()?;
            conn.create_pixmap(1, pixmap, window, 1, 1).ok()?;
            let cursor = conn.generate_id().ok()?;
            conn.create_cursor(cursor, pixmap, pixmap, 0, 0, 0, 0, 0, 0, 0, 0)
                .ok()?;
            let _ = conn.free_pixmap(pixmap);
            Some(cursor)
        }

        pub fn grab_pointer(
            connection_ptr: *mut c_void,
            window: u32,
            scale: f32,
            relative: bool,
        ) -> Option<Box<dyn PointerCapture>> {
            let conn = connection(connection_ptr)?;
            let cursor = if relative {
                blank_cursor(&conn, window).unwrap_or(x11rb::NONE)
            } else {
                x11rb::NONE
            };
            let mask =
                EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
            let reply = conn
                .grab_pointer(
                    true,
                    window,
                    mask,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    window,
                    cursor,
                    x11rb::CURRENT_TIME,
                )
                .ok()?
                .reply()
                .ok()?;
            let held = Pointer {
                conn,
                window,
                scale,
                cursor,
            };
            (reply.status == GrabStatus::SUCCESS).then(|| Box::new(held) as Box<dyn PointerCapture>)
        }
    }

    mod wayland {
        use std::cell::RefCell;
        use std::ffi::c_void;
        use std::sync::{Arc, Mutex};

        use gpui::{Bounds, Pixels};
        use wayland_client::backend::{Backend, ObjectId};
        use wayland_client::protocol::{
            wl_compositor::WlCompositor, wl_pointer::WlPointer, wl_region::WlRegion, wl_registry,
            wl_seat::WlSeat, wl_surface::WlSurface,
        };
        use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
        use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
            zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1 as InhibitManager,
            zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1 as Inhibitor,
        };
        use wayland_protocols::wp::pointer_constraints::zv1::client::{
            zwp_confined_pointer_v1::ZwpConfinedPointerV1 as Confined,
            zwp_locked_pointer_v1::ZwpLockedPointerV1 as Locked,
            zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1 as Constraints},
        };
        use wayland_protocols::wp::relative_pointer::zv1::client::{
            zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1 as RelativeManager,
            zwp_relative_pointer_v1::{self, ZwpRelativePointerV1 as Relative},
        };

        use super::super::{HostKeysGrab, PointerCapture};

        /// Motion of a locked pointer, added up until taken.
        type Motion = Arc<Mutex<(f64, f64)>>;

        #[derive(Default)]
        struct State {
            inhibit: Option<InhibitManager>,
            constraints: Option<Constraints>,
            relative: Option<RelativeManager>,
            compositor: Option<WlCompositor>,
            seat: Option<WlSeat>,
            pointer: Option<WlPointer>,
        }

        /// Our own queue on GPUI's display, bound once. GPUI's event loop
        /// reads the socket; events for our objects wait in this queue.
        struct Session {
            display: *mut c_void,
            conn: Connection,
            queue: EventQueue<State>,
            state: State,
        }

        thread_local! {
            static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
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

        /// Runs `f` on the session for `display`, with the window's
        /// surface as one of our proxies.
        fn with_session<T>(
            display: *mut c_void,
            surface: *mut c_void,
            f: impl FnOnce(&mut Session, &WlSurface) -> Option<T>,
        ) -> Option<T> {
            SESSION.with_borrow_mut(|s| {
                if s.as_ref().is_none_or(|s| s.display != display) {
                    *s = session(display);
                }
                let s = s.as_mut()?;
                let _ = s.queue.dispatch_pending(&mut s.state);
                // Safety: the pointer is the window's live wl_surface proxy.
                let id =
                    unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }.ok()?;
                let surface = WlSurface::from_id(&s.conn, id).ok()?;
                f(s, &surface)
            })
        }

        struct Shortcuts {
            inhibitor: Inhibitor,
            conn: Connection,
        }

        impl Drop for Shortcuts {
            fn drop(&mut self) {
                self.inhibitor.destroy();
                let _ = self.conn.flush();
            }
        }

        pub fn inhibit_shortcuts(
            display: *mut c_void,
            surface: *mut c_void,
        ) -> Option<HostKeysGrab> {
            with_session(display, surface, |s, surface| {
                let (manager, seat) = (s.state.inhibit.as_ref()?, s.state.seat.as_ref()?);
                let inhibitor = manager.inhibit_shortcuts(surface, seat, &s.queue.handle(), ());
                s.conn.flush().ok()?;
                Some(HostKeysGrab::new(Shortcuts {
                    inhibitor,
                    conn: s.conn.clone(),
                }))
            })
        }

        enum Constraint {
            Confined(Confined),
            Locked(Locked, Relative, Motion),
        }

        struct Held {
            constraint: Constraint,
            conn: Connection,
        }

        impl PointerCapture for Held {
            fn reports_motion(&self) -> bool {
                matches!(self.constraint, Constraint::Locked(..))
            }

            fn take_motion(&mut self) -> Option<(f64, f64)> {
                let Constraint::Locked(_, _, motion) = &self.constraint else {
                    return None;
                };
                SESSION.with_borrow_mut(|s| {
                    if let Some(s) = s.as_mut() {
                        let _ = s.queue.dispatch_pending(&mut s.state);
                    }
                });
                Some(std::mem::take(&mut *motion.lock().expect("motion")))
            }
        }

        impl Drop for Held {
            fn drop(&mut self) {
                match &self.constraint {
                    Constraint::Confined(c) => c.destroy(),
                    Constraint::Locked(l, r, _) => {
                        l.destroy();
                        r.destroy();
                    }
                }
                let _ = self.conn.flush();
            }
        }

        pub fn constrain_pointer(
            display: *mut c_void,
            surface: *mut c_void,
            area: Bounds<Pixels>,
            relative: bool,
        ) -> Option<Box<dyn PointerCapture>> {
            with_session(display, surface, |s, surface| {
                let qh = s.queue.handle();
                let constraints = s.state.constraints.clone()?;
                let pointer = match &s.state.pointer {
                    Some(p) => p.clone(),
                    None => {
                        let p = s.state.seat.as_ref()?.get_pointer(&qh, ());
                        s.state.pointer = Some(p.clone());
                        p
                    }
                };
                let region = s.state.compositor.as_ref().map(|c| {
                    let r = c.create_region(&qh, ());
                    r.add(
                        f32::from(area.origin.x).round() as i32,
                        f32::from(area.origin.y).round() as i32,
                        f32::from(area.size.width).round() as i32,
                        f32::from(area.size.height).round() as i32,
                    );
                    r
                });
                let constraint = if relative {
                    let manager = s.state.relative.as_ref()?;
                    let motion = Motion::default();
                    let rel = manager.get_relative_pointer(&pointer, &qh, motion.clone());
                    let locked = constraints.lock_pointer(
                        surface,
                        &pointer,
                        region.as_ref(),
                        Lifetime::Persistent,
                        &qh,
                        (),
                    );
                    Constraint::Locked(locked, rel, motion)
                } else {
                    Constraint::Confined(constraints.confine_pointer(
                        surface,
                        &pointer,
                        region.as_ref(),
                        Lifetime::Persistent,
                        &qh,
                        (),
                    ))
                };
                if let Some(r) = region {
                    r.destroy();
                }
                s.conn.flush().ok()?;
                Some(Box::new(Held {
                    constraint,
                    conn: s.conn.clone(),
                }) as Box<dyn PointerCapture>)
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
                            state.inhibit = Some(registry.bind(name, 1, qh, ()));
                        }
                        "zwp_pointer_constraints_v1" => {
                            state.constraints = Some(registry.bind(name, 1, qh, ()));
                        }
                        "zwp_relative_pointer_manager_v1" => {
                            state.relative = Some(registry.bind(name, 1, qh, ()));
                        }
                        "wl_compositor" if state.compositor.is_none() => {
                            state.compositor = Some(registry.bind(name, version.min(4), qh, ()));
                        }
                        "wl_seat" if state.seat.is_none() => {
                            state.seat = Some(registry.bind(name, version.min(5), qh, ()));
                        }
                        _ => {}
                    }
                }
            }
        }

        impl Dispatch<Relative, Motion> for State {
            fn event(
                _: &mut Self,
                _: &Relative,
                event: zwp_relative_pointer_v1::Event,
                motion: &Motion,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, .. } = event {
                    let mut m = motion.lock().expect("motion");
                    m.0 += dx;
                    m.1 += dy;
                }
            }
        }

        /// Objects whose events we don't need.
        macro_rules! ignore_events {
            ($($t:ty),*) => {$(
                impl Dispatch<$t, ()> for State {
                    fn event(
                        _: &mut Self,
                        _: &$t,
                        _: <$t as Proxy>::Event,
                        _: &(),
                        _: &Connection,
                        _: &QueueHandle<Self>,
                    ) {
                    }
                }
            )*};
        }

        ignore_events!(
            WlSeat,
            WlPointer,
            WlCompositor,
            WlRegion,
            InhibitManager,
            Inhibitor,
            Constraints,
            Confined,
            Locked,
            RelativeManager
        );
    }
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
mod platform {
    use super::{HostKeysGrab, PointerCapture};

    pub fn grab(_: &gpui::Window) -> Option<HostKeysGrab> {
        None
    }

    pub fn capture_pointer(
        _: &gpui::Window,
        _: gpui::Bounds<gpui::Pixels>,
        _: bool,
    ) -> Option<Box<dyn PointerCapture>> {
        None
    }
}
