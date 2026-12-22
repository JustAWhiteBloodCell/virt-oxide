//! What the console holds of the host while it has the grab, as VMware
//! Workstation and virt-viewer do:
//!
//! - A relative pointer, locked in place in the console with its motion
//!   going to the guest. (Confining an absolute pointer is supported here,
//!   but the console doesn't: a tablet follows the hand, so holding it
//!   only traps the user.) X11 grabs the pointer and warps it; Wayland
//!   uses `zwp_pointer_constraints` and `zwp_relative_pointer`.
//! - The desktop's own shortcuts (Super, Alt+Tab, Print Screen), so they
//!   reach the guest instead of opening the host's Start menu. X11 grabs
//!   the keyboard; Wayland asks the compositor to inhibit its shortcuts
//!   (`zwp_keyboard_shortcuts_inhibit`; GNOME asks the user once). Edit >
//!   Send System Keys to the VM turns this off.
//!
//! Both go through GPUI's own X11 or Wayland connection. Elsewhere, and
//! for windows without a platform handle (tests), nothing is held.
//!
//! GPUI closes that connection when the app quits, before the process
//! exits. Our objects on it are let go while it is still open ([`init`]),
//! and anything of ours dropped later leaves the closed connection alone:
//! touching it then crashed the app on exit (SIGSEGV in `wl_proxy_destroy`).

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{App, Bounds, Global, Pixels, Point, Window};

thread_local! {
    /// Set once the app has quit: GPUI's display connection is closing.
    static CLOSED: Cell<bool> = const { Cell::new(false) };
}

/// Whether the app has quit, so GPUI's connection must no longer be used.
fn closed() -> bool {
    CLOSED.with(Cell::get)
}

/// Lets go of what we hold on GPUI's display connection when the app
/// quits, while that connection is still open.
pub fn init(cx: &mut App) {
    cx.on_app_quit(|_| async {
        // Runs after GPUI has closed the windows (dropping any grab while
        // the connection still works) and before the connection goes.
        platform::close();
        CLOSED.with(|c| c.set(true));
    })
    .detach();
}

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

/// What to hold the pointer to: the console's area in window coordinates,
/// whether to lock it for relative motion, and whether to hide the host
/// pointer (when the guest's cursor shows in the picture instead).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hold {
    pub area: Bounds<Pixels>,
    pub relative: bool,
    pub hide_cursor: bool,
}

/// The host pointer hidden over a console (Preferences > Input), never
/// held: dropping it shows the pointer again.
pub trait HiddenPointer {
    /// Hides it again if something showed it meanwhile (the app changing
    /// its cursor's shape, the pointer coming back into the window).
    fn refresh(&mut self) {}
}

type Hider = Rc<dyn Fn(&Window) -> Option<Box<dyn HiddenPointer>>>;

struct PointerHider(Hider);

impl Global for PointerHider {}

/// Replaces how the host pointer is hidden (tests watch it with this).
pub fn set_pointer_hider(
    cx: &mut App,
    hide: impl Fn(&Window) -> Option<Box<dyn HiddenPointer>> + 'static,
) {
    cx.set_global(PointerHider(Rc::new(hide)));
}

/// Hides the host pointer while it is over `window`, without holding it.
pub fn hide_pointer(window: &Window, cx: &App) -> Option<Box<dyn HiddenPointer>> {
    match cx.try_global::<PointerHider>() {
        Some(PointerHider(h)) => h.clone()(window),
        None => platform::hide_pointer(window),
    }
}

type Capturer = Rc<dyn Fn(&Window, Hold) -> Option<Box<dyn PointerCapture>>>;

struct PointerCapturer(Capturer);

impl Global for PointerCapturer {}

/// Replaces how the host pointer is captured (tests watch it with this).
pub fn set_pointer_capturer(
    cx: &mut App,
    capture: impl Fn(&Window, Hold) -> Option<Box<dyn PointerCapture>> + 'static,
) {
    cx.set_global(PointerCapturer(Rc::new(capture)));
}

/// Holds the host pointer in the console of `window`: confined there, or
/// locked in place for relative motion; hidden if asked.
pub fn capture_pointer(window: &Window, hold: Hold, cx: &App) -> Option<Box<dyn PointerCapture>> {
    match cx.try_global::<PointerCapturer>() {
        Some(PointerCapturer(c)) => c.clone()(window, hold),
        None => platform::capture_pointer(window, hold),
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod platform {
    use gpui::Window;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

    use super::{HiddenPointer, Hold, HostKeysGrab, PointerCapture};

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
        if super::closed() {
            return None;
        }
        match target(window)? {
            Target::X11(c, w) => x11::grab_keys(c, w),
            Target::Wayland(d, s) => wayland::inhibit_shortcuts(d, s),
        }
    }

    pub fn hide_pointer(window: &Window) -> Option<Box<dyn HiddenPointer>> {
        if super::closed() {
            return None;
        }
        match target(window)? {
            Target::X11(c, w) => x11::hide_pointer(c, w),
            Target::Wayland(d, s) => wayland::hide_pointer(d, s),
        }
    }

    pub fn close() {
        wayland::close();
    }

    pub fn capture_pointer(window: &Window, hold: Hold) -> Option<Box<dyn PointerCapture>> {
        if super::closed() {
            return None;
        }
        match target(window)? {
            Target::X11(c, w) => x11::grab_pointer(c, w, window.scale_factor(), hold.hide_cursor),
            Target::Wayland(d, s) => wayland::constrain_pointer(d, s, hold),
        }
    }

    mod x11 {
        use std::ffi::c_void;

        use gpui::{Pixels, Point};
        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{ConnectionExt as _, EventMask, GrabMode, GrabStatus};
        use x11rb::xcb_ffi::XCBConnection;

        use super::super::{HiddenPointer, HostKeysGrab, PointerCapture};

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
                if super::super::closed() {
                    return;
                }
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
                if super::super::closed() {
                    return;
                }
                let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
                if self.cursor != x11rb::NONE {
                    let _ = self.conn.free_cursor(self.cursor);
                }
                let _ = self.conn.flush();
            }
        }

        /// The host pointer hidden over our window by giving the window an
        /// empty cursor: nothing is grabbed, so the pointer moves freely.
        struct Hidden {
            conn: XCBConnection,
            window: u32,
            blank: u32,
        }

        impl Hidden {
            fn set_cursor(&self, cursor: u32) {
                use x11rb::protocol::xproto::ChangeWindowAttributesAux;
                let _ = self.conn.change_window_attributes(
                    self.window,
                    &ChangeWindowAttributesAux::new().cursor(cursor),
                );
                let _ = self.conn.flush();
            }
        }

        impl HiddenPointer for Hidden {
            fn refresh(&mut self) {
                self.set_cursor(self.blank);
            }
        }

        impl Drop for Hidden {
            fn drop(&mut self) {
                if super::super::closed() {
                    return;
                }
                // GPUI sets the window's cursor only when its shape changes,
                // so put the theme's arrow back ourselves.
                self.set_cursor(arrow(&self.conn, self.window).unwrap_or(x11rb::NONE));
                let _ = self.conn.free_cursor(self.blank);
                let _ = self.conn.flush();
            }
        }

        /// The cursor theme's arrow, as GPUI loads it.
        fn arrow(conn: &XCBConnection, window: u32) -> Option<u32> {
            let root = conn.get_geometry(window).ok()?.reply().ok()?.root;
            let screen = conn.setup().roots.iter().position(|s| s.root == root)?;
            let db = x11rb::resource_manager::new_from_default(conn).ok()?;
            let handle = x11rb::cursor::Handle::new(conn, screen, &db)
                .ok()?
                .reply()
                .ok()?;
            ["default", "left_ptr", "arrow"]
                .into_iter()
                .find_map(|name| handle.load_cursor(conn, name).ok().filter(|&c| c != 0))
        }

        pub fn hide_pointer(
            connection_ptr: *mut c_void,
            window: u32,
        ) -> Option<Box<dyn HiddenPointer>> {
            let conn = connection(connection_ptr)?;
            let blank = blank_cursor(&conn, window)?;
            let hidden = Hidden {
                conn,
                window,
                blank,
            };
            hidden.set_cursor(blank);
            Some(Box::new(hidden))
        }

        /// An empty cursor, so the guest's cursor is the only one showing.
        /// The grab's cursor stands for every window's while it lasts.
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
            hide_cursor: bool,
        ) -> Option<Box<dyn PointerCapture>> {
            let conn = connection(connection_ptr)?;
            let cursor = if hide_cursor {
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

        use wayland_client::backend::{Backend, ObjectId};
        use wayland_client::protocol::{
            wl_compositor::WlCompositor,
            wl_pointer::WlPointer,
            wl_region::WlRegion,
            wl_registry,
            wl_seat::{self, WlSeat},
            wl_surface::WlSurface,
        };
        use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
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

        use wayland_protocols::wp::cursor_shape::v1::client::{
            wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1 as ShapeDevice},
            wp_cursor_shape_manager_v1::WpCursorShapeManagerV1 as ShapeManager,
        };

        use super::super::{HiddenPointer, Hold, HostKeysGrab, PointerCapture};

        /// Motion of a locked pointer, added up until taken.
        type Motion = Arc<Mutex<(f64, f64)>>;

        #[derive(Default)]
        struct State {
            inhibit: Option<InhibitManager>,
            constraints: Option<Constraints>,
            relative: Option<RelativeManager>,
            compositor: Option<WlCompositor>,
            seat: Option<WlSeat>,
            /// Whether the seat has a pointer. Asking a seat without one
            /// for its pointer is a protocol error, which ends GPUI's
            /// connection too.
            seat_has_pointer: bool,
            pointer: Option<WlPointer>,
            shapes: Option<ShapeManager>,
            shape_device: Option<ShapeDevice>,
            /// The last time the pointer entered one of our surfaces, which
            /// setting its cursor needs.
            enter_serial: Option<u32>,
        }

        /// Our own queue on GPUI's display, bound once. GPUI's event loop
        /// reads the socket; events for our objects wait in this queue.
        struct Session {
            display: *mut c_void,
            conn: Connection,
            queue: EventQueue<State>,
            state: State,
        }

        /// The session, which is never torn down at thread exit: by then
        /// GPUI may have closed the display it lives on.
        struct Slot(Option<Session>);

        impl Drop for Slot {
            fn drop(&mut self) {
                std::mem::forget(self.0.take());
            }
        }

        impl std::ops::Deref for Slot {
            type Target = Option<Session>;
            fn deref(&self) -> &Option<Session> {
                &self.0
            }
        }

        impl std::ops::DerefMut for Slot {
            fn deref_mut(&mut self) -> &mut Option<Session> {
                &mut self.0
            }
        }

        thread_local! {
            static SESSION: RefCell<Slot> = const { RefCell::new(Slot(None)) };
        }

        /// Tears the session down while GPUI's display is still open.
        pub fn close() {
            let session = SESSION.with_borrow_mut(|s| s.take());
            drop(session);
        }

        /// Leaves a closed display alone: keeps `conn` from ever tearing
        /// down its objects (the process is exiting; the compositor drops
        /// them with the connection).
        fn let_go_after_close(conn: &Connection) -> bool {
            if super::super::closed() {
                std::mem::forget(conn.clone());
                return true;
            }
            false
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
            // The seat says what it has once bound.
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
                    // A session for another display is left as it is: that
                    // display may be gone.
                    std::mem::forget(s.take());
                    **s = session(display);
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
                if let_go_after_close(&self.conn) {
                    return;
                }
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
            /// The pointer hidden, to show again on release.
            hidden: Option<WlPointer>,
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
                if let_go_after_close(&self.conn) {
                    return;
                }
                match &self.constraint {
                    Constraint::Confined(c) => c.destroy(),
                    Constraint::Locked(l, r, _) => {
                        l.destroy();
                        r.destroy();
                    }
                }
                if self.hidden.is_some() {
                    show_cursor();
                }
                let _ = self.conn.flush();
            }
        }

        /// Our own wl_pointer on the seat, made the first time it's needed.
        fn pointer(s: &mut Session) -> Option<WlPointer> {
            if let Some(p) = &s.state.pointer {
                return Some(p.clone());
            }
            if !s.state.seat_has_pointer {
                return None;
            }
            let qh = s.queue.handle();
            let p = s.state.seat.as_ref()?.get_pointer(&qh, ());
            s.state.shape_device = s.state.shapes.as_ref().map(|m| m.get_pointer(&p, &qh, ()));
            s.state.pointer = Some(p.clone());
            // The compositor says where the pointer is (its enter serial)
            // to a new wl_pointer straight away.
            let _ = s.queue.roundtrip(&mut s.state);
            Some(p)
        }

        /// Hides the pointer over our surface: an empty cursor for the
        /// latest time it entered. Nothing is confined or locked.
        fn set_hidden(s: &mut Session) -> Option<()> {
            let _ = s.queue.dispatch_pending(&mut s.state);
            let p = pointer(s)?;
            p.set_cursor(s.state.enter_serial?, None, 0, 0);
            s.conn.flush().ok()
        }

        /// The host pointer hidden over our window (Preferences > Input).
        struct Hidden;

        impl HiddenPointer for Hidden {
            fn refresh(&mut self) {
                // GPUI sets the cursor again when the pointer enters the
                // window or the app changes its shape.
                SESSION.with_borrow_mut(|s| {
                    if let Some(s) = s.as_mut() {
                        set_hidden(s);
                    }
                });
            }
        }

        impl Drop for Hidden {
            fn drop(&mut self) {
                show_cursor();
                SESSION.with_borrow_mut(|s| {
                    if let Some(s) = s.as_mut() {
                        let _ = s.conn.flush();
                    }
                });
            }
        }

        pub fn hide_pointer(
            display: *mut c_void,
            surface: *mut c_void,
        ) -> Option<Box<dyn HiddenPointer>> {
            with_session(display, surface, |s, _| {
                set_hidden(s)?;
                Some(Box::new(Hidden) as Box<dyn HiddenPointer>)
            })
        }

        /// Puts the default arrow back after the pointer was hidden. GPUI
        /// sets the cursor only when its style changes, which it hasn't.
        /// Needs cursor-shape-v1 (GNOME 46, KDE 6, wlroots); elsewhere it
        /// comes back when the pointer next enters the window.
        fn show_cursor() {
            SESSION.with_borrow_mut(|s| {
                let Some(s) = s.as_mut() else { return };
                let _ = s.queue.dispatch_pending(&mut s.state);
                if let (Some(d), Some(serial)) = (&s.state.shape_device, s.state.enter_serial) {
                    d.set_shape(serial, Shape::Default);
                }
            });
        }

        pub fn constrain_pointer(
            display: *mut c_void,
            surface: *mut c_void,
            hold: Hold,
        ) -> Option<Box<dyn PointerCapture>> {
            let Hold {
                area,
                relative,
                hide_cursor,
            } = hold;
            with_session(display, surface, |s, surface| {
                let qh = s.queue.handle();
                let constraints = s.state.constraints.clone()?;
                let pointer = pointer(s)?;
                let hidden = match s.state.enter_serial {
                    Some(serial) if hide_cursor => {
                        pointer.set_cursor(serial, None, 0, 0);
                        Some(pointer.clone())
                    }
                    _ => None,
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
                    hidden,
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
                        "wp_cursor_shape_manager_v1" => {
                            state.shapes = Some(registry.bind(name, 1, qh, ()));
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

        impl Dispatch<WlSeat, ()> for State {
            fn event(
                state: &mut Self,
                _: &WlSeat,
                event: wl_seat::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let wl_seat::Event::Capabilities {
                    capabilities: WEnum::Value(c),
                } = event
                {
                    state.seat_has_pointer = c.contains(wl_seat::Capability::Pointer);
                }
            }
        }

        impl Dispatch<WlPointer, ()> for State {
            fn event(
                state: &mut Self,
                _: &WlPointer,
                event: wayland_client::protocol::wl_pointer::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let wayland_client::protocol::wl_pointer::Event::Enter { serial, .. } = event {
                    state.enter_serial = Some(serial);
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
            WlCompositor,
            ShapeManager,
            ShapeDevice,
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
    use super::{HiddenPointer, Hold, HostKeysGrab, PointerCapture};

    pub fn close() {}

    pub fn grab(_: &gpui::Window) -> Option<HostKeysGrab> {
        None
    }

    pub fn hide_pointer(_: &gpui::Window) -> Option<Box<dyn HiddenPointer>> {
        None
    }

    pub fn capture_pointer(_: &gpui::Window, _: Hold) -> Option<Box<dyn PointerCapture>> {
        None
    }
}
