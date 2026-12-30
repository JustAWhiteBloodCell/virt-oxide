//! A VM's live console inside its tab: the guest's screen, scaled as its
//! View menu choices say (`vo_core::scaling`), with keyboard and mouse
//! going to the guest while it has the grab. The scaling is the GPU's:
//! tiles of the guest's screen are uploaded as textures and GPUI's renderer
//! draws them at the console's size. Sharp Pixels uploads each tile with
//! its pixels repeated a whole number of times, since GPUI's renderer only
//! samples smoothly; drawn one to one, the copies never blend.
//!
//! Grabbing works like VMware Workstation: click in the console or press
//! Ctrl+G to send input to the VM, hold Ctrl+Alt to get it back (both can be
//! changed in Preferences > Hot Keys). Typing with the pointer over the
//! console grabs too, and the key typed reaches the VM (VMware's "Grab
//! keyboard and mouse input on key press"). Pointing alone
//! at the console sends it nothing. An absolute pointer (a USB tablet, VNC)
//! is never held: it moves the guest's while over the console and leaves
//! freely, and the keyboard stays with the guest until the release keys, a
//! click elsewhere, or another window coming to the front (unless
//! Preferences > Input says leaving lets go). A relative one is locked in the console while
//! grabbed, its motion sent to the guest (`host_keys`). While the
//! console has the grab every key goes to the guest, app shortcuts included,
//! and (unless Edit > Send System Keys to the VM is off) the desktop's own
//! shortcuts such as Super and Alt+Tab too (`host_keys`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt;
use gpui::{
    Action, Bounds, ClipboardItem, Context, Corners, EventEmitter, FocusHandle, Hitbox,
    HitboxBehavior, KeyDownEvent, KeyUpEvent, Keystroke, KeystrokeEvent, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, RenderImage, ScrollEvent, Window, canvas, div, point, prelude::*, px, size,
};
use vo_core::console::{Console, ConsoleEvent, Graphics};
use vo_core::scaling::Scaling;
use vo_vnc::damage::Tile;
use vo_vnc::keysym;

use crate::host_keys::{HostKeysGrab, PointerCapture};
use crate::theme::Theme;

/// What the console tells the main window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleViewEvent {
    /// The session ended; `Some` carries an error worth showing.
    Closed(Option<String>),
    /// The guest got or lost the keyboard; the status bar says how to
    /// switch.
    Grab(bool),
    /// What the console holds of the host (the pointer, the desktop's
    /// shortcuts) changed; the status bar says what is held.
    Holds,
}

/// Key context while the guest has the keyboard. App shortcuts are bound
/// with `!ConsoleGrabbed` so they reach the guest instead.
pub const GRABBED_CONTEXT: &str = "ConsoleGrabbed";

pub struct ConsoleView {
    theme: Theme,
    console: Console,
    name: String,
    /// Guest screen size, once connected.
    guest: Option<(u16, u16)>,
    /// The guest's screen as it is drawn: its size, and its tiles by
    /// position. Only tiles that change are replaced and uploaded again.
    picture: Option<Picture>,
    /// Tiles replaced since the last paint, to free from the GPU atlas.
    stale: Vec<Arc<RenderImage>>,
    /// Tiles turned into images so far (each is a GPU upload).
    uploaded: usize,
    /// Where the last frame was painted, for mapping the pointer.
    painted: Rc<Cell<Bounds<Pixels>>>,
    /// The picture's hitbox in the last frame, and the window it is in:
    /// whether the pointer is over the console and nothing covers it.
    hitbox: Rc<RefCell<Option<(gpui::WindowId, Hitbox)>>>,
    /// Watches every key press before the app's shortcuts, so one typed
    /// with the pointer over the console grabs.
    _typed: gpui::Subscription,
    grabbed: bool,
    buttons: u8,
    /// Keys the guest saw go down, by physical key, so key-up sends the
    /// same keysym and nothing stays stuck when the grab ends.
    held: HashMap<PhysicalKey, u32>,
    /// Modifier state as last sent to the guest.
    mods: Modifiers,
    focus: FocusHandle,
    /// The console's size in device pixels, as last laid out.
    area: Rc<Cell<(u32, u32)>>,
    /// How the picture fits the console (the VM's View menu choices).
    scaling: Scaling,
    /// The guest size last asked for, and the wait before asking again.
    asked: Option<(u32, u32)>,
    resize: Option<gpui::Task<()>>,
    /// Text being typed into the guest (VM > Type Text…).
    typing: Option<gpui::Task<()>>,
    /// Whether a grab takes the desktop's shortcuts too (the main
    /// window's preference).
    system_keys: Rc<Cell<bool>>,
    /// Whether the pointer leaving the console takes the keyboard back
    /// (the main window's preference, VMware's "Ungrab when cursor leaves
    /// window"). Off: the keyboard stays until the release keys, a click
    /// elsewhere, or another window coming to the front.
    release_on_leave: Rc<Cell<bool>>,
    /// The window a menu or dialog covers, if any (the main window's):
    /// keys typed there are the menu's or dialog's, not the guest's.
    covered: Rc<Cell<Option<gpui::WindowId>>>,
    /// Whether a grabbed tablet console hides the host pointer over its
    /// picture (the main window's preference), so only the guest's shows.
    hide_pointer: Rc<Cell<bool>>,
    /// The host pointer, hidden (never held) while that is on.
    hidden: Option<Box<dyn crate::host_keys::HiddenPointer>>,
    /// Whether the window was in front when last drawn: it going behind
    /// takes the keyboard back.
    was_active: bool,
    /// The desktop's shortcuts, held for the guest while grabbed.
    host_keys: Option<HostKeysGrab>,
    /// The host pointer, held in the console while grabbed: whether it
    /// is locked for relative motion, and whether it is hidden.
    captured: Option<(Box<dyn PointerCapture>, bool, bool)>,
    /// Where the host pointer was last seen, for relative motion.
    last: Option<Point<Pixels>>,
    /// Motion smaller than a guest pixel, carried to the next move.
    rest: (f32, f32),
    /// Polls a locked pointer's motion where the platform reports it.
    motion_poll: Option<gpui::Task<()>>,
}

impl EventEmitter<ConsoleViewEvent> for ConsoleView {}

impl ConsoleView {
    /// Starts a session on `graphics` (the VM's VNC or SPICE display).
    pub fn new(name: &str, graphics: Graphics, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let console = Console::open(graphics, move |ev| {
            let _ = tx.unbounded_send(ev);
        });
        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this.update(cx, |v, cx| v.apply(ev, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let me = cx.entity().downgrade();
        let typed = cx.intercept_keystrokes(move |ev, window, cx| {
            let _ = me.update(cx, |v, cx| v.typed(ev, window, cx));
        });
        Self {
            theme: Theme::dark(),
            console,
            name: name.to_owned(),
            guest: None,
            picture: None,
            stale: Vec::new(),
            uploaded: 0,
            painted: Rc::new(Cell::new(Bounds::default())),
            hitbox: Rc::new(RefCell::new(None)),
            _typed: typed,
            grabbed: false,
            buttons: 0,
            held: HashMap::new(),
            mods: Modifiers::default(),
            focus: cx.focus_handle(),
            area: Rc::new(Cell::new((0, 0))),
            scaling: Scaling::default(),
            asked: None,
            resize: None,
            typing: None,
            system_keys: Rc::new(Cell::new(true)),
            release_on_leave: Rc::new(Cell::new(false)),
            covered: Rc::new(Cell::new(None)),
            hide_pointer: Rc::new(Cell::new(false)),
            hidden: None,
            was_active: false,
            host_keys: None,
            captured: None,
            last: None,
            rest: (0., 0.),
            motion_poll: None,
        }
    }

    /// Shares the preference saying whether a grab takes the desktop's
    /// shortcuts (Super, Alt+Tab) for the guest.
    pub fn with_system_keys(mut self, on: Rc<Cell<bool>>) -> Self {
        self.system_keys = on;
        self
    }

    /// Shares the preference saying whether the pointer leaving the
    /// console takes the keyboard back.
    /// Shares the preference saying whether a grabbed tablet console hides
    /// the host pointer over it.
    pub fn with_hide_pointer(mut self, on: Rc<Cell<bool>>) -> Self {
        self.hide_pointer = on;
        self
    }

    /// Hides the host pointer while `over` the picture, if the preference
    /// is on, the console has input, its pointer is a tablet's (a relative
    /// one is hidden while locked already) and the guest's cursor shows
    /// instead; shows it otherwise. Never holds it.
    fn hide_host_pointer(&mut self, over: bool, window: &Window, cx: &mut Context<Self>) {
        let want = over
            && self.hide_pointer.get()
            && self.grabbed
            && !self.relative()
            && window.is_window_active()
            && self.console.guest_cursor_shows_without_host();
        match (&mut self.hidden, want) {
            (Some(h), true) => h.refresh(),
            (None, true) => {
                self.hidden = crate::host_keys::hide_pointer(window, cx);
                if self.hidden.is_some() {
                    log::info!("console: host pointer hidden");
                    self.console.draw_cursor_at_pointer(true);
                }
            }
            (Some(_), false) => self.show_host_pointer(),
            (None, false) => {}
        }
    }

    fn show_host_pointer(&mut self) {
        if self.hidden.take().is_some() {
            log::info!("console: host pointer shown");
            self.console.draw_cursor_at_pointer(false);
        }
    }

    pub fn with_release_on_leave(mut self, on: Rc<Cell<bool>>) -> Self {
        self.release_on_leave = on;
        self
    }

    /// Shares which window has a menu or dialog open over its consoles.
    pub fn with_covered(mut self, covered: Rc<Cell<Option<gpui::WindowId>>>) -> Self {
        self.covered = covered;
        self
    }

    /// Allows or stops copy and paste between the host and the guest (the
    /// VM's setting), from now on.
    pub fn set_clipboard_shared(&mut self, on: bool) {
        self.console.set_clipboard_shared(on);
    }

    pub fn clipboard_shared(&self) -> bool {
        self.console.clipboard_shared()
    }

    /// Takes or gives back what the console holds of the host, and tells
    /// the main window when that changed (its status bar says what is held).
    fn sync_host_keys(&mut self, window: &Window, cx: &mut Context<Self>) {
        let before = (self.holds_pointer(), self.holds_system_keys());
        self.hold_host(window, cx);
        if (self.holds_pointer(), self.holds_system_keys()) != before {
            cx.emit(ConsoleViewEvent::Holds);
        }
    }

    /// Holds the desktop's shortcuts while the guest has the keyboard, the
    /// preference is on and the window is in front; gives them back
    /// otherwise.
    fn hold_host(&mut self, window: &Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        let want = self.grabbed && self.system_keys.get() && active;
        if want != self.host_keys.is_some() {
            self.host_keys = if want {
                crate::host_keys::grab(window, cx)
            } else {
                None
            };
        }
        // A relative pointer is locked in the console while grabbed and in
        // front (the guest can switch modes mid-session), and hidden when
        // the guest's cursor shows in the picture instead. An absolute
        // pointer (a tablet, VNC) is never held: it follows the hand, so
        // holding it only traps the user.
        let relative = !self.console.absolute_pointer();
        let hide = self.console.can_draw_guest_cursor();
        let want = self.grabbed && active && relative;
        let held = self.captured.as_ref().map(|(_, r, h)| (*r, *h));
        if held != want.then_some((relative, hide)) {
            self.captured = None;
            self.motion_poll = None;
            self.last = None;
            if want {
                let hold = crate::host_keys::Hold {
                    area: self.painted.get(),
                    relative,
                    hide_cursor: hide,
                };
                self.captured = crate::host_keys::capture_pointer(window, hold, cx)
                    .map(|c| (c, relative, hide));
                log::info!(
                    "console: host pointer {}",
                    if self.captured.is_some() {
                        "locked"
                    } else {
                        "could not be locked"
                    }
                );
                if relative {
                    self.poll_motion(cx);
                }
            } else if held.is_some() {
                log::info!("console: host pointer let go");
            }
        }
    }

    /// Sends a locked pointer's motion, where the platform reports it
    /// rather than moving the pointer (Wayland), every few milliseconds.
    fn poll_motion(&mut self, cx: &mut Context<Self>) {
        self.motion_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(8))
                    .await;
                let more = this.update(cx, |v, _| {
                    let Some((c, true, _)) = v.captured.as_mut() else {
                        return false;
                    };
                    let Some((dx, dy)) = c.take_motion() else {
                        return false; // Motion arrives as pointer moves.
                    };
                    v.send_motion(dx as f32, dy as f32);
                    true
                });
                if !matches!(more, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// Moves a relative guest pointer by host logical pixels, scaled to
    /// the guest's pixels as the console shows them.
    fn send_motion(&mut self, dx: f32, dy: f32) {
        let (Some((gw, gh)), b) = (self.guest, self.painted.get()) else {
            return;
        };
        if b.size.width <= px(0.) || b.size.height <= px(0.) {
            return;
        }
        let sx = gw as f32 / f32::from(b.size.width);
        let sy = gh as f32 / f32::from(b.size.height);
        let (x, y) = (dx * sx + self.rest.0, dy * sy + self.rest.1);
        let (ix, iy) = (x.round(), y.round());
        self.rest = (x - ix, y - iy);
        if ix != 0. || iy != 0. {
            self.console.motion(self.buttons, ix as i32, iy as i32);
        }
    }

    /// Asks the guest to fit the console, as virt-viewer's auto resize
    /// does, once the size has held still for a moment (a window drag
    /// shouldn't send a resize per frame).
    fn fit_guest(&mut self, cx: &mut Context<Self>) {
        let area = self.area.get();
        if !self.scaling.autofit
            || area.0 == 0
            || area.1 == 0
            || self.asked == Some(area)
            || self.resize.is_some()
        {
            return;
        }
        self.resize = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.resize = None;
                let area = v.area.get();
                if v.scaling.autofit && v.asked != Some(area) {
                    v.asked = Some(area);
                    v.console.request_resolution(area.0, area.1);
                }
                // The size may have moved again while waiting.
                v.fit_guest(cx);
            });
        }));
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn scaling(&self) -> Scaling {
        self.scaling
    }

    /// Fits the picture as `s` says from the next frame. Turning Autofit
    /// Guest on asks the guest for the console's size again.
    pub fn set_scaling(&mut self, s: Scaling, cx: &mut Context<Self>) {
        if s.autofit && !self.scaling.autofit {
            self.asked = None;
        }
        self.scaling = s;
        self.fit_guest(cx);
        cx.notify();
    }

    /// Asks the guest once for a screen the console's size (View > Fit
    /// Guest Now).
    pub fn fit_guest_now(&mut self) {
        let area = self.area.get();
        if area.0 > 0 && area.1 > 0 {
            self.asked = Some(area);
            self.console.request_resolution(area.0, area.1);
        }
    }

    /// Whether the guest can be asked for a size now (Autofit Guest, Fit
    /// Guest Now).
    pub fn can_resize_guest(&self) -> bool {
        self.console.can_resize_guest()
    }

    /// Where the guest's picture was last drawn.
    pub fn picture_bounds(&self) -> Bounds<Pixels> {
        self.painted.get()
    }

    /// How many times over each guest pixel is uploaded across and down:
    /// more than once only with Sharp Pixels.
    pub fn pixel_repeat(&self) -> Option<(u32, u32)> {
        self.picture.as_ref().map(|p| p.repeat)
    }

    pub fn grabbed(&self) -> bool {
        self.grabbed
    }

    /// Whether the host pointer is held in the console right now (a
    /// relative mouse while grabbed). A tablet's pointer never is.
    pub fn holds_pointer(&self) -> bool {
        self.captured.is_some()
    }

    /// Whether the desktop's own shortcuts (Super, Alt+Tab) go to the
    /// guest right now, not only whether the preference allows it.
    pub fn holds_system_keys(&self) -> bool {
        self.host_keys.is_some()
    }

    /// The guest's screen size, once the console is connected.
    pub fn guest_size(&self) -> Option<(u16, u16)> {
        self.guest
    }

    /// Whether the guest's cursor shows in the picture, so the host
    /// pointer can be hidden while captured.
    /// Whether the host pointer is hidden over the console now
    /// (Preferences > Input).
    pub fn hides_host_pointer(&self) -> bool {
        self.hidden.is_some()
    }

    pub fn shows_guest_cursor(&self) -> bool {
        self.console.can_draw_guest_cursor()
    }

    /// Whether a picture of the guest is waiting to be drawn or drawn.
    pub fn has_picture(&self) -> bool {
        self.picture.is_some() || self.console.has_frame()
    }

    /// How many tiles of the guest's screen have been uploaded so far.
    /// A small change in the guest uploads only the tiles it touched.
    pub fn tiles_uploaded(&self) -> usize {
        self.uploaded
    }

    fn apply(&mut self, ev: ConsoleEvent, cx: &mut Context<Self>) {
        match ev {
            ConsoleEvent::Connected { width, height, .. } => self.guest = Some((width, height)),
            ConsoleEvent::Frame | ConsoleEvent::Bell => {}
            ConsoleEvent::Clipboard(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            ConsoleEvent::Closed(reason) => {
                self.show_host_pointer();
                self.grabbed = false;
                self.host_keys = None;
                self.captured = None;
                self.motion_poll = None;
                cx.emit(ConsoleViewEvent::Closed(reason));
            }
        }
        cx.notify();
    }

    /// Gives the guest the keyboard and mouse.
    pub fn grab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // Whatever the host copied last is there to paste in the guest.
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.console.set_clipboard(&text);
        }
        if !self.grabbed {
            self.grabbed = true;
            log::info!(
                "console: grabbed, {} pointer",
                if self.console.absolute_pointer() {
                    "absolute"
                } else {
                    "relative"
                }
            );
            // Modifiers already held (Ctrl of Ctrl+G) aren't the guest's.
            self.mods = window.modifiers();
            self.sync_host_keys(window, cx);
            cx.emit(ConsoleViewEvent::Grab(true));
            cx.notify();
        }
    }

    /// The host pointer's shape over the console: the plain arrow, as in
    /// VMware and virt-viewer, never a crosshair. With an absolute pointer
    /// it is the guest's pointer.
    pub fn pointer_cursor(&self) -> gpui::CursorStyle {
        gpui::CursorStyle::Arrow
    }

    /// Takes the keyboard back, releasing anything the guest saw go down.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        if !self.grabbed {
            return;
        }
        log::info!("console: released");
        if self.captured.is_some() {
            log::info!("console: host pointer let go");
        }
        self.show_host_pointer();
        self.grabbed = false;
        self.host_keys = None;
        self.captured = None;
        self.motion_poll = None;
        self.last = None;
        for (_, sym) in self.held.drain() {
            self.console.key(false, sym);
        }
        let none = Modifiers::default();
        send_modifiers(&self.console, self.mods, none);
        self.mods = none;
        if self.buttons != 0 {
            self.buttons = 0;
            self.send_pointer(self.painted.get().center());
        }
        cx.emit(ConsoleViewEvent::Grab(false));
        cx.notify();
    }

    /// Ctrl+Alt+Del for the guest, which the host would otherwise keep
    /// (VMware's Ctrl+Alt+Insert).
    pub fn send_ctrl_alt_del(&mut self) {
        self.send_keys(&vo_core::palette::SendKey::CtrlAltDel.keysyms());
    }

    /// Presses `syms` in order, then lets go in reverse.
    pub fn send_keys(&mut self, syms: &[u32]) {
        for s in syms {
            self.console.key(true, *s);
        }
        for s in syms.iter().rev() {
            self.console.key(false, *s);
        }
    }

    /// Types `text` into the guest key by key, holding Shift where a US
    /// keyboard needs it. Keys are spaced out: a guest's keyboard buffer
    /// (QEMU's PS/2 queue) drops what arrives faster than it reads.
    /// Replaces any typing still going.
    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        const SHIFT: u32 = 0xffe1;
        const PER_KEY: std::time::Duration = std::time::Duration::from_millis(12);
        let keys = vo_vnc::keysym::text_keys(text);
        self.typing = Some(cx.spawn(async move |this, cx| {
            for key in keys {
                let alive = this.update(cx, |v, _| {
                    if key.shift {
                        v.console.key(true, SHIFT);
                    }
                    v.console.key(true, key.keysym);
                    v.console.key(false, key.keysym);
                    if key.shift {
                        v.console.key(false, SHIFT);
                    }
                });
                if alive.is_err() {
                    return;
                }
                cx.background_executor().timer(PER_KEY).await;
            }
            let _ = this.update(cx, |v, _| v.typing = None);
        }));
    }

    /// Any key pressed in any window, before shortcuts see it. One
    /// pressed with the pointer over this console, while nothing covers
    /// it, grabs and goes to the guest as the first key it gets (VMware's
    /// "Grab keyboard and mouse input on key press"). App shortcuts go to
    /// the guest too, as they do while grabbed, except those that still
    /// work then (Send Ctrl+Alt+Del, Full Screen) and the grab shortcut,
    /// which grabs without typing itself. Modifiers alone never grab: the
    /// release keys are let go of over the console.
    fn typed(&mut self, ev: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if self.grabbed || k.is_modifier_key() || !self.pointer_over(window) {
            return;
        }
        if self.covered.get() == Some(window.window_handle().window_id()) {
            // A menu is open: Esc closes it rather than typing into the guest.
            return;
        }
        if console_shortcut(k, cx) {
            return;
        }
        cx.stop_propagation();
        self.grab(window, cx);
        // Modifiers held with the key are the guest's this time.
        let none = Modifiers::default();
        let held = window.modifiers();
        send_modifiers(&self.console, none, held);
        self.mods = held;
        self.press(k);
        self.hide_host_pointer(true, window, cx);
    }

    /// Whether the pointer is over the guest's picture in `window`, with no
    /// dialog or menu on top of it.
    fn pointer_over(&self, window: &Window) -> bool {
        self.hitbox.borrow().as_ref().is_some_and(|(id, hitbox)| {
            *id == window.window_handle().window_id()
                && hitbox.is_hovered_at(window.mouse_position(), window)
        })
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.grabbed {
            return;
        }
        cx.stop_propagation();
        self.press(&ev.keystroke);
    }

    /// Sends a key press to the guest.
    fn press(&mut self, k: &Keystroke) {
        // Modifier changes normally arrive on their own; catch up in case
        // the platform folded a press into this key. Never a release: GPUI
        // on Linux reports Shift+1 as `!` without Shift though Shift is
        // held, and the guest needs it held to type `!`.
        let pressed = self.mods | k.modifiers;
        send_modifiers(&self.console, self.mods, pressed);
        self.mods = pressed;
        let Some(sym) = keysym_for(&k.key, k.key_char.as_deref(), &k.modifiers) else {
            return;
        };
        // Auto-repeat arrives as more key-downs; the guest wants those too.
        // A repeat can come with another keysym (Shift pressed while `1`
        // is held repeats as `!`): the old one goes up first, or the guest
        // would never see it released.
        if let Some(old) = self.held.insert(PhysicalKey::of(&k.key), sym)
            && old != sym
        {
            self.console.key(false, old);
        }
        self.console.key(true, sym);
    }

    fn key_up(&mut self, ev: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.grabbed {
            return;
        }
        cx.stop_propagation();
        if let Some(sym) = self.held.remove(&PhysicalKey::of(&ev.keystroke.key)) {
            self.console.key(false, sym);
        }
    }

    fn modifiers_changed(
        &mut self,
        ev: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.grabbed {
            return;
        }
        let m = ev.modifiers;
        let release = crate::hotkeys::current(cx).release;
        if release.held(m.control, m.alt, m.shift, m.platform) {
            // Ctrl+Alt (VMware's, unless changed in Preferences > Hot
            // Keys). The guest may have seen some go down; release() lets
            // them go again.
            self.release(cx);
            return;
        }
        send_modifiers(&self.console, self.mods, m);
        self.mods = m;
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.grabbed && !self.painted.get().contains(&ev.position) {
            return;
        }
        // Otherwise the main window takes focus back as the click bubbles.
        cx.stop_propagation();
        let first = !self.grabbed;
        if first {
            // A click captures, as in VMware; the click itself goes to
            // the guest too.
            self.grab(window, cx);
            self.hide_host_pointer(true, window, cx);
        }
        self.buttons |= button_bit(ev.button);
        if self.relative() {
            self.console.motion(self.buttons, 0, 0);
        } else {
            self.send_pointer(ev.position);
        }
    }

    /// A button let go anywhere in the window: a drag that strayed out of
    /// the console ends where it is let go. Buttons the guest never saw go
    /// down (a click on the toolbar) are none of its business.
    fn mouse_up(&mut self, ev: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if !self.grabbed || self.buttons & button_bit(ev.button) == 0 {
            return;
        }
        self.buttons &= !button_bit(ev.button);
        if self.relative() {
            self.console.motion(self.buttons, 0, 0);
        } else {
            self.send_pointer(ev.position);
        }
    }

    /// Whether the guest takes relative motion (SPICE server mouse mode).
    fn relative(&self) -> bool {
        !self.console.absolute_pointer()
    }

    /// The pointer left the window. As leaving the console inside the
    /// window: an absolute pointer lets go only when Preferences say so
    /// (`release_on_leave`); a relative one is held in the console and
    /// can't leave.
    fn pointer_left_window(&mut self, cx: &mut Context<Self>) {
        self.show_host_pointer();
        if self.grabbed && self.release_on_leave.get() && !self.relative() && self.buttons == 0 {
            self.release(cx);
        }
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Pointing sends nothing: only a click (or Ctrl+G) captures.
        if !self.grabbed {
            return;
        }
        let area = self.painted.get();
        if !self.relative() {
            // An absolute pointer leaves freely and the guest hears
            // nothing of it outside. The keyboard stays with the guest
            // unless the preference says leaving lets go (VMware's
            // "Ungrab when cursor leaves window"). A drag that strays
            // outside keeps going, at the edge.
            let over = area.contains(&ev.position);
            self.hide_host_pointer(over, window, cx);
            if !over && self.buttons == 0 {
                if self.release_on_leave.get() {
                    self.release(cx);
                }
                return;
            }
            self.send_pointer(ev.position);
            return;
        }
        if let Some((c, true, _)) = &self.captured
            && c.reports_motion()
        {
            return; // Locked: the platform reports the motion (Wayland).
        }
        let last = self.last.replace(ev.position);
        if let Some(last) = last {
            self.send_motion(
                f32::from(ev.position.x - last.x),
                f32::from(ev.position.y - last.y),
            );
        }
        // Keep the host pointer away from the edges so motion never stops
        // (X11): put it back in the middle once it strays.
        let c = area.center();
        let far = (ev.position.x - c.x).abs() > area.size.width / 4.
            || (ev.position.y - c.y).abs() > area.size.height / 4.;
        if far
            && let Some((cap, ..)) = self.captured.as_mut()
            && cap.warp(c)
        {
            self.last = Some(c);
        }
    }

    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, _: &mut Context<Self>) {
        if !self.grabbed {
            return;
        }
        let dy = ev.delta.pixel_delta(px(20.)).y;
        if dy == px(0.) {
            return;
        }
        // RFB wheel: a press and release of button 4 (up) or 5 (down).
        let bit = if dy > px(0.) { 1 << 3 } else { 1 << 4 };
        if let Some((x, y)) = self.guest_point(ev.position) {
            self.console.pointer(self.buttons | bit, x, y);
            self.console.pointer(self.buttons, x, y);
        }
    }

    fn send_pointer(&self, at: Point<Pixels>) {
        if let Some((x, y)) = self.guest_point(at) {
            self.console.pointer(self.buttons, x, y);
        }
    }

    /// Window position to guest pixel, clamped to the guest's screen.
    fn guest_point(&self, at: Point<Pixels>) -> Option<(u16, u16)> {
        let (gw, gh) = self.guest?;
        let b = self.painted.get();
        if b.size.width <= px(0.) || b.size.height <= px(0.) {
            return None;
        }
        let fx = ((at.x - b.origin.x) / b.size.width).clamp(0., 1.);
        let fy = ((at.y - b.origin.y) / b.size.height).clamp(0., 1.);
        let x = (fx * gw as f32).min(gw.saturating_sub(1) as f32) as u16;
        let y = (fy * gh as f32).min(gh.saturating_sub(1) as f32) as u16;
        Some((x, y))
    }

    /// Uploads every tile again with its pixels repeated as the console's
    /// size now asks for Sharp Pixels, if that changed.
    fn repeat_tiles(&mut self) {
        let Some(picture) = self.picture.as_mut() else {
            return;
        };
        let (aw, ah) = self.area.get();
        let want = vo_core::scaling::place(
            aw as f32,
            ah as f32,
            picture.size.0,
            picture.size.1,
            self.scaling,
        )
        .repeat;
        if want == picture.repeat {
            return;
        }
        let old = std::mem::replace(&mut picture.repeat, want);
        for (place, image) in picture.tiles.values_mut() {
            let (w, h) = (place.image.2 as u32, place.image.3 as u32);
            let Some(bytes) = image.as_bytes(0) else {
                continue;
            };
            let raw = vo_core::scaling::unrepeat_pixels(bytes, w, h, old);
            let tile = Tile {
                x: 0,
                y: 0,
                w: w - 2,
                h: h - 2,
                bgra: raw,
            };
            let new = Arc::new(tile_image(tile, want));
            self.uploaded += 1;
            self.stale.push(std::mem::replace(image, new));
        }
    }

    /// Takes in what changed on the guest's screen, if anything.
    fn take_update(&mut self) {
        let Some(update) = self.console.take_update() else {
            return;
        };
        // The guest can change resolution; pointer mapping follows.
        self.guest = Some((update.width, update.height));
        let size = (u32::from(update.width), u32::from(update.height));
        if self.picture.is_none() {
            log::info!("console: the guest's picture arrived, {size:?}");
        }
        let picture = self.picture.get_or_insert_with(|| Picture {
            size,
            repeat: (1, 1),
            tiles: HashMap::new(),
        });
        if picture.size != size {
            picture.size = size;
            self.stale
                .extend(picture.tiles.drain().map(|(_, (_, image))| image));
        }
        for tile in update.tiles {
            let at = (tile.x, tile.y);
            let (x, y) = (i64::from(tile.x), i64::from(tile.y));
            let (w, h) = (i64::from(tile.w), i64::from(tile.h));
            let place = Place {
                area: (x, y, w, h),
                image: (x - 1, y - 1, w + 2, h + 2),
            };
            let image = Arc::new(tile_image(tile, picture.repeat));
            self.uploaded += 1;
            if let Some((_, old)) = picture.tiles.insert(at, (place, image)) {
                self.stale.push(old);
            }
        }
    }
}

impl Drop for ConsoleView {
    fn drop(&mut self) {
        self.console.close();
    }
}

/// Which key on the keyboard a GPUI key name stands for. GPUI names a
/// key by what it types with the modifiers held at that moment: `!` goes
/// down with Shift and comes up as `1` once Shift is let go first, which
/// people do all the time typing fast. Keyed by name, that release found
/// nothing and the guest kept the key down (Will: "keys get stuck").
/// Keys with a PC scancode go by it; others by name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum PhysicalKey {
    Scancode(u32),
    Name(String),
}

impl PhysicalKey {
    fn of(key: &str) -> Self {
        match keysym::for_key(key, false).and_then(keysym::scancode) {
            Some(code) => PhysicalKey::Scancode(code),
            None => PhysicalKey::Name(key.to_owned()),
        }
    }
}

/// The keysym for a key press, preferring the character the user's layout
/// produced (so a German keyboard types German) unless Ctrl or Alt is held.
pub fn keysym_for(key: &str, key_char: Option<&str>, mods: &Modifiers) -> Option<u32> {
    if !mods.control
        && !mods.alt
        && let Some(c) = key_char
    {
        {
            let mut chars = c.chars();
            if let (Some(ch), None) = (chars.next(), chars.next())
                && !ch.is_control()
            {
                let cp = ch as u32;
                return Some(if cp < 0x100 { cp } else { 0x0100_0000 + cp });
            }
        }
    }
    keysym::for_key(key, mods.shift)
}

/// Whether `k` is bound to a shortcut that works while a console has the
/// grab (see `hotkeys::contexts`), or to the grab shortcut.
fn console_shortcut(k: &Keystroke, cx: &gpui::App) -> bool {
    let ours: [&dyn Action; 5] = [
        &crate::GrabConsole,
        &crate::SendCtrlAltDel,
        &crate::ToggleFullScreen,
        &crate::NextVm,
        &crate::PreviousVm,
    ];
    cx.key_bindings().borrow().bindings().any(|b| {
        b.match_keystrokes(std::slice::from_ref(k)) == Some(false)
            && ours.iter().any(|a| b.action().partial_eq(*a))
    })
}

fn send_modifiers(console: &Console, from: Modifiers, to: Modifiers) {
    let pairs = [
        (from.shift, to.shift, "shift"),
        (from.control, to.control, "control"),
        (from.alt, to.alt, "alt"),
        (from.platform, to.platform, "platform"),
    ];
    for (was, is, key) in pairs {
        if was != is
            && let Some(sym) = keysym::for_key(key, false)
        {
            console.key(is, sym);
        }
    }
}

fn button_bit(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 4,
        MouseButton::Navigate(_) => 0,
    }
}

/// The guest's screen as drawn: its size and its tiles, each with its
/// place on the screen.
struct Picture {
    size: (u32, u32),
    /// How many times over each pixel is repeated in the tiles' images
    /// (Sharp Pixels).
    repeat: (u32, u32),
    tiles: HashMap<(u32, u32), (Place, Arc<RenderImage>)>,
}

/// Where a tile goes, in guest pixels (x, y, width, height): the area it
/// covers, and the slightly larger area its image holds.
#[derive(Clone, Copy)]
struct Place {
    area: (i64, i64, i64, i64),
    image: (i64, i64, i64, i64),
}

/// A tile's image, its pixels repeated `repeat` times across and down.
fn tile_image(t: Tile, repeat: (u32, u32)) -> RenderImage {
    let (w, h) = (t.w + 2, t.h + 2);
    let bgra = vo_core::scaling::repeat_pixels(&t.bgra, w, h, repeat);
    // The session keeps BGRA, which is what GPUI uploads as-is.
    let buf = image::RgbaImage::from_raw(w * repeat.0, h * repeat.1, bgra)
        .expect("tile size matches its pixels");
    RenderImage::new(vec![image::Frame::new(buf)])
}

/// Where a `w`x`h` guest screen goes in `outer`, as `scaling` says, with
/// its corner on a whole device pixel.
fn fit(outer: Bounds<Pixels>, w: u32, h: u32, scaling: Scaling, scale: f32) -> Bounds<Pixels> {
    let (ox, oy) = (
        f32::from(outer.origin.x) * scale,
        f32::from(outer.origin.y) * scale,
    );
    let p = vo_core::scaling::place(
        f32::from(outer.size.width) * scale,
        f32::from(outer.size.height) * scale,
        w,
        h,
        scaling,
    );
    Bounds {
        origin: point(
            px((ox + p.x).round() / scale),
            px((oy + p.y).round() / scale),
        ),
        size: size(px(p.w / scale), px(p.h / scale)),
    }
}

impl Render for ConsoleView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let active = window.is_window_active();
        if self.grabbed && !self.focus.is_focused(window) {
            // Focus went elsewhere (a dialog, a click in the Library).
            self.release(cx);
        } else if self.grabbed && self.was_active && !active {
            // Another window came to the front: the keyboard is the
            // desktop's again, and coming back needs a click, as in VMware.
            self.release(cx);
        }
        self.was_active = active;
        self.sync_host_keys(window, cx);
        self.take_update();
        self.repeat_tiles();
        self.fit_guest(cx);
        for old in self.stale.drain(..) {
            let _ = window.drop_image(old);
        }
        let t = &self.theme;
        let picture = self.picture.as_ref().map(|p| {
            let tiles: Vec<_> = p.tiles.values().cloned().collect();
            (p.size, p.repeat, tiles)
        });
        let painted = self.painted.clone();
        let hitbox = self.hitbox.clone();
        let area = self.area.clone();
        let scaling = self.scaling;
        let me = cx.entity().downgrade();
        div()
            .id("console")
            .debug_selector(|| "console".into())
            .key_context(if self.grabbed {
                GRABBED_CONTEXT
            } else {
                "Console"
            })
            .track_focus(&self.focus)
            .flex_1()
            .size_full()
            .min_h_0()
            .bg(gpui::black())
            .cursor(self.pointer_cursor())
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_any_mouse_down(cx.listener(Self::mouse_down))
            // Moves and button releases anywhere in the window: a captured
            // pointer pushing past the console's edge still moves the
            // guest's to that edge, and a drag that strays outside ends
            // where the button is let go.
            .child({
                let me = me.clone();
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let m = me.clone();
                        let left = me.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Bubble {
                                let _ = m.update(cx, |v, cx| v.mouse_move(ev, window, cx));
                            }
                        });
                        let m = me.clone();
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                let _ = m.update(cx, |v, cx| v.mouse_up(ev, window, cx));
                            }
                        });
                        // Leaving the window from the console (it reaches
                        // the window's edges) moves over nothing else.
                        window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Bubble {
                                let _ = left.update(cx, |v, cx| v.pointer_left_window(cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_0()
            })
            .on_scroll(cx.listener(Self::scroll))
            .map(|d| match picture {
                Some((size, repeat, tiles)) => d.child(
                    canvas(
                        move |bounds, window, app| {
                            let scale = window.scale_factor();
                            let now = (
                                (f32::from(bounds.size.width) * scale) as u32,
                                (f32::from(bounds.size.height) * scale) as u32,
                            );
                            if area.replace(now) != now {
                                // Ask the guest to fit, once it holds still,
                                // and upload sharp pixels again if the new
                                // size repeats them differently.
                                let again = vo_core::scaling::place(
                                    now.0 as f32,
                                    now.1 as f32,
                                    size.0,
                                    size.1,
                                    scaling,
                                )
                                .repeat
                                    != repeat;
                                let me = me.clone();
                                app.defer(move |cx| {
                                    let _ = me.update(cx, |v, cx| {
                                        v.fit_guest(cx);
                                        if again {
                                            cx.notify();
                                        }
                                    });
                                });
                            }
                            let fitted = fit(bounds, size.0, size.1, scaling, scale);
                            painted.set(fitted);
                            let hit = window.insert_hitbox(fitted, HitboxBehavior::Normal);
                            hitbox.replace(Some((window.window_handle().window_id(), hit)));
                            (tiles, fitted)
                        },
                        move |_, (tiles, fitted), window, _| {
                            let sx = f32::from(fitted.size.width) / size.0 as f32;
                            let sy = f32::from(fitted.size.height) / size.1 as f32;
                            // Edges are worked out from the screen's origin so
                            // neighbouring tiles meet without a seam.
                            let ex = |v: i64| fitted.origin.x + px(v as f32 * sx);
                            let ey = |v: i64| fitted.origin.y + px(v as f32 * sy);
                            let rect = |(x, y, w, h): (i64, i64, i64, i64)| {
                                Bounds::from_corners(
                                    point(ex(x), ey(y)),
                                    point(ex(x + w), ey(y + h)),
                                )
                            };
                            for (place, image) in tiles {
                                // Only the tile's own area is drawn; its border
                                // pixels are there for blending.
                                let _ = window.paint_image(
                                    rect(place.area),
                                    rect(place.image),
                                    Corners::default(),
                                    image,
                                    0,
                                    false,
                                );
                            }
                        },
                    )
                    .size_full(),
                ),
                None => d
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(t.text_muted)
                    .child(format!("Connecting to {}'s display…", self.name)),
            })
    }
}
