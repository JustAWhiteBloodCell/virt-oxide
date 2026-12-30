//! A small SPICE client for virt-oxide's VM console.
//!
//! libvirt hands over one connected socket per SPICE channel (main,
//! display, inputs, cursor), already past authentication. A [`Session`]
//! links them, keeps the screen in memory, and takes keys and pointer
//! input in the same form as the VNC console: X keysyms and an RFB-style
//! button mask. Wire types and image codecs come from the
//! `shakenfist-spice-protocol` and `shakenfist-spice-compression` crates
//! (Apache-2.0, from the ryll SPICE client).

mod agent;
pub mod cursor;
pub mod display;
#[cfg(target_os = "linux")]
mod egl;
pub mod fake;
pub mod gl;
pub mod gl_probe;
pub mod keymap;
pub mod playback;
pub mod surface;
mod wire;

use std::io;
use std::net::Shutdown;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use vo_vnc::socket::Socket;

use shakenfist_spice_protocol::constants::{
    ChannelType, MOUSE_MODE_CLIENT, capabilities, display_client, display_server,
    image_compression, inputs_client, main_client, main_server,
};
use shakenfist_spice_protocol::messages::MainInit;
use shakenfist_spice_protocol::messages::WireType;
use shakenfist_spice_protocol::messages::{KeyEvent, MouseButton, MouseMotion, MousePosition};

use crate::agent::Agent;
use crate::cursor::Cursor;
use crate::display::{Change, Display};
use crate::wire::{Channel, Sender};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the VM's display closed the connection")]
    Closed,
    #[error("the VM's display didn't answer as SPICE")]
    NotSpice,
    #[error("the VM's display stopped answering")]
    TimedOut,
    #[error("the VM's display refused the connection ({0})")]
    Refused(String),
    #[error("SPICE protocol error: {0}")]
    Protocol(String),
    #[error("connection to the VM's display failed: {0}")]
    Io(String),
    /// SPICE OpenGL frames the console can't show.
    #[error(
        "this VM's 3D frames can't be shown: {0}. To see the VM, untick Draw 3D with SPICE \
         OpenGL in VM Settings > Display and GPU (3D is then drawn off-screen) and power it \
         off and on"
    )]
    OpenGl(String),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::NotConnected => Self::Closed,
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => Self::TimedOut,
            _ => Self::Io(e.to_string()),
        }
    }
}

/// One socket per channel, each connected to the VM's SPICE display.
pub struct Sockets {
    pub main: Socket,
    pub display: Socket,
    pub inputs: Socket,
    pub cursor: Option<Socket>,
    /// The guest's sound, played through [`Options::sound`].
    pub playback: Option<Socket>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The guest's screen exists; frames follow.
    Connected { width: u32, height: u32 },
    /// A new picture is ready for [`Session::take_frame`].
    Frame,
    /// The session ended: `None` when we hung up or the VM went away.
    Closed(Option<String>),
    /// Text copied in the guest, for the host's clipboard. Needs
    /// spice-vdagent in the guest.
    GuestClipboard(String),
}

/// A copy of the guest's screen, BGRA, cursor included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// What changed on the guest's screen: its size and the changed tiles,
/// cursor included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub width: u32,
    pub height: u32,
    pub tiles: Vec<vo_vnc::damage::Tile>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Pointer {
    buttons: u8,
    x: u16,
    y: u16,
}

type Emit = Arc<dyn Fn(Event) + Send + Sync>;

struct Shared {
    display: Mutex<Display>,
    cursor: Mutex<Cursor>,
    /// Where the cursor was last drawn into an update, to wipe it there.
    drawn_cursor: Mutex<Option<(i64, i64, i64, i64)>>,
    dirty: AtomicBool,
    /// Set once `Connected` has been emitted (only the display thread
    /// emits it, and sets this after), so other threads that see it may
    /// say the picture changed.
    connected: AtomicBool,
    inputs: Mutex<Option<Sender>>,
    agent: Mutex<Agent>,
    client_mouse: AtomicBool,
    /// The view hides the host pointer, so the guest's cursor is drawn at
    /// the pointer even in client mouse mode.
    local_cursor: AtomicBool,
    pointer: Mutex<Pointer>,
    closing: AtomicBool,
    ended: AtomicBool,
    sockets: Mutex<Vec<Socket>>,
    emit: Emit,
}

impl Shared {
    /// Ends the session once: hangs up every channel and says why.
    fn end(&self, why: Option<Error>) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        for s in self.sockets.lock().expect("sockets").iter() {
            let _ = s.shutdown(Shutdown::Both);
        }
        *self.inputs.lock().expect("inputs") = None;
        let reason = match why {
            _ if self.closing.load(Ordering::SeqCst) => None,
            None | Some(Error::Closed) => None,
            Some(e) => Some(e.to_string()),
        };
        (self.emit)(Event::Closed(reason));
    }

    /// Whether the guest's cursor is drawn into the picture: in server
    /// mouse mode, or when the view hides the host pointer.
    fn draws_cursor(&self) -> bool {
        !self.client_mouse.load(Ordering::SeqCst) || self.local_cursor.load(Ordering::SeqCst)
    }

    fn changed(&self) {
        if !self.dirty.swap(true, Ordering::SeqCst) {
            (self.emit)(Event::Frame);
        }
    }
}

/// Options for [`Session::start`].
#[derive(Clone)]
pub struct Options {
    /// How long the server gets to answer the handshake.
    pub handshake: Duration,
    /// Ask for uncompressed images: right for a local socket, wasteful
    /// over a network.
    pub local: bool,
    /// Where the guest's sound goes; without one it isn't fetched.
    pub sound: Option<playback::SoundSink>,
    /// The host render node a SPICE OpenGL VM draws on, so its GPU
    /// buffers are read through the GPU that made them.
    pub render_node: Option<String>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("handshake", &self.handshake)
            .field("local", &self.local)
            .field("sound", &self.sound.is_some())
            .field("render_node", &self.render_node)
            .finish()
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(10),
            local: true,
            sound: None,
            render_node: None,
        }
    }
}

/// A running SPICE console. Dropping it hangs up.
pub struct Session {
    shared: Arc<Shared>,
}

impl Session {
    pub fn start(
        sockets: Sockets,
        options: Options,
        emit: impl Fn(Event) + Send + Sync + 'static,
    ) -> Self {
        let mut all = vec![&sockets.main, &sockets.display, &sockets.inputs];
        all.extend(sockets.cursor.as_ref());
        all.extend(sockets.playback.as_ref());
        let clones = all.iter().filter_map(|s| s.try_clone().ok()).collect();
        let shared = Arc::new(Shared {
            display: Mutex::new(Display::new().with_render_node(options.render_node.clone())),
            cursor: Mutex::new(Cursor::default()),
            drawn_cursor: Mutex::new(None),
            dirty: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            inputs: Mutex::new(None),
            agent: Mutex::new(Agent::default()),
            client_mouse: AtomicBool::new(false),
            local_cursor: AtomicBool::new(false),
            pointer: Mutex::new(Pointer::default()),
            closing: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            sockets: Mutex::new(clones),
            emit: Arc::new(emit),
        });
        let s = shared.clone();
        thread::Builder::new()
            .name("vo-spice-main".into())
            .spawn(move || {
                let end = run_main(sockets, options, &s);
                s.end(end.err());
            })
            .expect("spawn SPICE main thread");
        Self { shared }
    }

    /// The newest picture, if it changed since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        if !self.shared.dirty.swap(false, Ordering::SeqCst) {
            return None;
        }
        let display = self.shared.display.lock().expect("display");
        let p = display.primary()?;
        let mut frame = Frame {
            width: p.width,
            height: p.height,
            bgra: p.bgra.clone(),
        };
        drop(display);
        // In client mouse mode the host's own pointer is the cursor,
        // unless the view hid it.
        if self.shared.draws_cursor() {
            self.shared.cursor.lock().expect("cursor").draw_on(
                &mut frame.bgra,
                frame.width,
                frame.height,
            );
        }
        Some(frame)
    }

    /// The parts of the guest's screen that changed since the last update,
    /// with the guest's cursor drawn in when the guest draws it (server
    /// mouse mode); `None` when nothing changed.
    pub fn take_update(&self) -> Option<Update> {
        if !self.shared.dirty.swap(false, Ordering::SeqCst) {
            return None;
        }
        let mut display = self.shared.display.lock().expect("display");
        let p = display.primary_mut()?;
        let cursor = self.shared.cursor.lock().expect("cursor");
        let mut drawn = self.shared.drawn_cursor.lock().expect("drawn cursor");
        // The cursor moves over the screen without changing it, so where it
        // was and where it is now have to be taken again.
        let area = if self.shared.draws_cursor() {
            cursor.area()
        } else {
            None
        };
        if *drawn != area {
            for (x, y, w, h) in drawn.iter().chain(area.iter()) {
                p.damage.mark(*x, *y, *w, *h);
            }
            *drawn = area;
        }
        let (width, height) = (p.width, p.height);
        let mut tiles = p.damage.take_tiles(&p.bgra);
        drop(display);
        if let Some((x, y, w, h)) = area {
            for t in &mut tiles {
                // Tiles carry a pixel of border all round.
                let (tx, ty) = (i64::from(t.x) - 1, i64::from(t.y) - 1);
                let (tw, th) = (i64::from(t.w) + 2, i64::from(t.h) + 2);
                if x < tx + tw && x + w > tx && y < ty + th && y + h > ty {
                    cursor.draw_on_part(&mut t.bgra, tx as i32, ty as i32, t.w + 2, t.h + 2);
                }
            }
        }
        Some(Update {
            width,
            height,
            tiles,
        })
    }

    /// Whether the guest takes absolute pointer positions (SPICE's client
    /// mouse mode: a tablet or the agent), so the host's pointer can move
    /// over it freely instead of being trapped.
    pub fn absolute_pointer(&self) -> bool {
        self.shared.client_mouse.load(Ordering::SeqCst)
    }

    /// Asks the guest, through spice-vdagent, to make its screen
    /// `width`x`height` device pixels, as virt-viewer's auto resize does.
    /// Without the agent nothing happens.
    pub fn request_resolution(&self, width: u32, height: u32) {
        self.shared.agent.lock().expect("agent").want(width, height);
    }

    /// Whether spice-vdagent is up in the guest, so
    /// [`Session::request_resolution`] can resize it.
    pub fn agent_up(&self) -> bool {
        self.shared.agent.lock().expect("agent").is_up()
    }

    /// Whether a frame is waiting for [`Session::take_frame`].
    pub fn has_frame(&self) -> bool {
        self.shared.dirty.load(Ordering::SeqCst)
    }

    /// Whether keys and pointer moves reach the guest yet (the inputs
    /// channel has linked). Earlier input is dropped.
    pub fn inputs_ready(&self) -> bool {
        self.shared.inputs.lock().expect("inputs").is_some()
    }

    /// Whether the guest has sent a cursor shape to show, which the view
    /// can have drawn in place of the host pointer.
    pub fn guest_cursor_known(&self) -> bool {
        self.shared.cursor.lock().expect("cursor").area().is_some()
    }

    /// Draws the guest's cursor where the pointer was last sent (client
    /// mouse mode), for a view that hides the host pointer; or stops.
    pub fn draw_cursor_at_pointer(&self, on: bool) {
        if self.shared.local_cursor.swap(on, Ordering::SeqCst) != on {
            if on {
                let p = *self.shared.pointer.lock().expect("pointer");
                let mut c = self.shared.cursor.lock().expect("cursor");
                c.x = i32::from(p.x);
                c.y = i32::from(p.y);
            }
            self.shared.changed();
        }
    }

    /// Whether the guest follows the host pointer (a tablet), so the
    /// view should show its own cursor.
    pub fn client_mouse(&self) -> bool {
        self.shared.client_mouse.load(Ordering::SeqCst)
    }

    /// Sends a key, by X keysym. Keys a PC keyboard doesn't have are
    /// dropped.
    pub fn key(&self, down: bool, keysym: u32) {
        let Some(code) = keymap::scancode(keysym) else {
            return;
        };
        let mut body = Vec::new();
        KeyEvent {
            scancode: keymap::wire(code, down),
        }
        .write(&mut body);
        let kind = if down {
            inputs_client::KEY_DOWN
        } else {
            inputs_client::KEY_UP
        };
        self.send_input(kind, &body);
    }

    /// Pointer position in guest pixels and held buttons, as an RFB mask
    /// (1 left, 2 middle, 4 right, 8 wheel up, 16 wheel down), which is
    /// also SPICE's button state.
    pub fn pointer(&self, buttons: u8, x: u16, y: u16) {
        let mut p = self.shared.pointer.lock().expect("pointer");
        let old = *p;
        let mut body = Vec::new();
        if self.shared.client_mouse.load(Ordering::SeqCst) {
            MousePosition {
                x: u32::from(x),
                y: u32::from(y),
                buttons_state: u16::from(old.buttons),
                display_id: 0,
            }
            .write(&mut body);
            self.send_input(inputs_client::MOUSE_POSITION, &body);
            if self.shared.local_cursor.load(Ordering::SeqCst) && (x, y) != (old.x, old.y) {
                let mut c = self.shared.cursor.lock().expect("cursor");
                c.x = i32::from(x);
                c.y = i32::from(y);
                drop(c);
                self.shared.changed();
            }
        } else if (x, y) != (old.x, old.y) {
            MouseMotion {
                dx: i32::from(x) - i32::from(old.x),
                dy: i32::from(y) - i32::from(old.y),
                buttons_state: u16::from(old.buttons),
            }
            .write(&mut body);
            self.send_input(inputs_client::MOUSE_MOTION, &body);
        }
        self.send_buttons(old.buttons, buttons);
        *p = Pointer { buttons, x, y };
    }

    /// Relative motion in guest pixels and held buttons, for a guest in
    /// server mouse mode with the host pointer locked: the guest moves its
    /// pointer by this much, wherever it is.
    pub fn motion(&self, buttons: u8, dx: i32, dy: i32) {
        let mut p = self.shared.pointer.lock().expect("pointer");
        if dx != 0 || dy != 0 {
            let mut body = Vec::new();
            MouseMotion {
                dx,
                dy,
                buttons_state: u16::from(p.buttons),
            }
            .write(&mut body);
            self.send_input(inputs_client::MOUSE_MOTION, &body);
        }
        self.send_buttons(p.buttons, buttons);
        p.buttons = buttons;
    }

    /// Presses and releases what changed from `old` to `buttons`.
    fn send_buttons(&self, old: u8, buttons: u8) {
        let mut state = old;
        for bit in 0..5u8 {
            let mask = 1 << bit;
            if (old ^ buttons) & mask == 0 {
                continue;
            }
            state ^= mask;
            let mut body = Vec::new();
            MouseButton {
                button: bit + 1,
                buttons_state: u16::from(state),
            }
            .write(&mut body);
            let kind = if buttons & mask != 0 {
                inputs_client::MOUSE_PRESS
            } else {
                inputs_client::MOUSE_RELEASE
            };
            self.send_input(kind, &body);
        }
    }

    fn send_input(&self, kind: u16, body: &[u8]) {
        let inputs = self.shared.inputs.lock().expect("inputs").clone();
        if let Some(i) = inputs {
            let _ = i.send(kind, body);
        }
    }

    /// Offers text the host copied to the guest, for its next paste.
    /// Does nothing without spice-vdagent in the guest.
    pub fn set_clipboard(&self, text: &str) {
        self.shared.agent.lock().expect("agent").host_copied(text);
    }

    /// Hangs up. The session ends with `Closed(None)`.
    pub fn close(&self) {
        self.shared.closing.store(true, Ordering::SeqCst);
        self.shared.end(None);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

fn run_main(sockets: Sockets, options: Options, shared: &Arc<Shared>) -> Result<(), Error> {
    let Sockets {
        main,
        display,
        inputs,
        cursor,
        playback,
    } = sockets;
    // Best effort: macOS refuses socket options once the peer has closed.
    let _ = main.set_read_timeout(Some(options.handshake));
    let mut ch = Channel::link(main, 0, ChannelType::Main, 0, 0)?;
    let init = loop {
        let (kind, body) = ch.next()?;
        if kind == main_server::INIT {
            break MainInit::decode(&body).map_err(|e| Error::Protocol(e.to_string()))?;
        }
    };
    ch.set_read_timeout(None);
    let session = init.session_id;
    let mut asked_client = init.supported_mouse_modes & MOUSE_MODE_CLIENT != 0;
    if asked_client {
        ch.send(
            main_client::MOUSE_MODE_REQUEST,
            &MOUSE_MODE_CLIENT.to_le_bytes(),
        )?;
    }
    shared.client_mouse.store(
        init.current_mouse_mode == MOUSE_MODE_CLIENT,
        Ordering::SeqCst,
    );
    ch.send(main_client::ATTACH_CHANNELS, &[])?;
    if init.agent_connected != 0 {
        let tokens = init.agent_tokens;
        shared
            .agent
            .lock()
            .expect("agent")
            .start(ch.sender(), tokens);
    }

    let compression = if options.local {
        image_compression::OFF
    } else {
        image_compression::AUTO_GLZ
    };
    spawn("vo-spice-display", shared, move |s| {
        run_display(display, session, compression, s)
    });
    spawn("vo-spice-inputs", shared, move |s| {
        run_inputs(inputs, session, s)
    });
    if let Some(c) = cursor {
        // A cursor channel failing is no reason to drop the console.
        let s = shared.clone();
        thread::Builder::new()
            .name("vo-spice-cursor".into())
            .spawn(move || {
                let _ = run_cursor(c, session, &s);
            })
            .expect("spawn SPICE thread");
    }
    if let (Some(p), Some(sink)) = (playback, options.sound.clone()) {
        // Nor is sound failing (a VM without a sound card has no channel).
        thread::Builder::new()
            .name("vo-spice-playback".into())
            .spawn(move || {
                let _ = playback::run(p, session, &sink);
            })
            .expect("spawn SPICE thread");
    }

    loop {
        let (kind, body) = ch.next()?;
        if kind == main_server::MOUSE_MODE && body.len() >= 4 {
            let supported = u16::from_le_bytes([body[0], body[1]]);
            let current = u16::from_le_bytes([body[2], body[3]]);
            // Client mode turns up later when the guest has no tablet and
            // spice-vdagent starts: take it, as at connect. Server mode
            // sends relative motion that the guest accelerates, so the
            // pointer drifts. Ask once per offer, in case it's refused.
            let offers_client = u32::from(supported) & MOUSE_MODE_CLIENT != 0;
            if offers_client && u32::from(current) != MOUSE_MODE_CLIENT && !asked_client {
                ch.send(
                    main_client::MOUSE_MODE_REQUEST,
                    &MOUSE_MODE_CLIENT.to_le_bytes(),
                )?;
            }
            asked_client = offers_client;
            shared
                .client_mouse
                .store(u32::from(current) == MOUSE_MODE_CLIENT, Ordering::SeqCst);
            if shared.connected.load(Ordering::SeqCst) {
                shared.changed();
            }
        }
        let word = || {
            body.get(..4)
                .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
        };
        match kind {
            main_server::AGENT_CONNECTED => {
                // Without the tokens capability, a fresh agent window.
                shared.agent.lock().expect("agent").start(ch.sender(), 10);
            }
            main_server::AGENT_CONNECTED_TOKENS => {
                let tokens = word().unwrap_or(10);
                shared
                    .agent
                    .lock()
                    .expect("agent")
                    .start(ch.sender(), tokens);
            }
            main_server::AGENT_DISCONNECTED => shared.agent.lock().expect("agent").stop(),
            main_server::AGENT_DATA => {
                let replies = shared.agent.lock().expect("agent").data(&body);
                for r in replies {
                    if let agent::Reply::GuestClipboard(text) = r {
                        (shared.emit)(Event::GuestClipboard(text));
                    }
                }
            }
            main_server::AGENT_TOKEN => {
                if let Some(n) = word() {
                    shared.agent.lock().expect("agent").add_tokens(n);
                }
            }
            _ => {}
        }
    }
}

fn spawn(
    name: &str,
    shared: &Arc<Shared>,
    f: impl FnOnce(&Arc<Shared>) -> Result<(), Error> + Send + 'static,
) {
    let s = shared.clone();
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let end = f(&s);
            s.end(end.err());
        })
        .expect("spawn SPICE thread");
}

fn run_display(
    stream: Socket,
    session: u32,
    compression: u8,
    shared: &Arc<Shared>,
) -> Result<(), Error> {
    let caps = capabilities::DISPLAY_SIZED_STREAM
        | capabilities::DISPLAY_MONITORS_CONFIG
        | capabilities::DISPLAY_PREF_COMPRESSION
        | capabilities::DISPLAY_LZ4_COMPRESSION
        | capabilities::DISPLAY_MULTI_CODEC
        | capabilities::DISPLAY_CODEC_MJPEG;
    // SPICE OpenGL's GPU buffers come as file descriptors, which only a
    // local Linux socket carries.
    #[cfg(target_os = "linux")]
    let caps = caps | gl_probe::CAP_GL_SCANOUT;
    let mut ch = Channel::link(stream, session, ChannelType::Display, 0, caps)?;
    Display::greet(&ch, compression)?;
    loop {
        let (kind, body) = ch.next()?;
        let change = match kind {
            display_server::GL_SCANOUT_UNIX => {
                // A scanout with a pixel format has its buffer passed
                // after it (none when the guest stops using OpenGL).
                let fd = match gl::Layout::fourcc_of(&body) {
                    0 => None,
                    _ => ch.read_passed_fd()?,
                };
                shared
                    .display
                    .lock()
                    .expect("display")
                    .gl_scanout(&body, fd)?
            }
            display_server::GL_DRAW => {
                let change = shared.display.lock().expect("display").gl_draw(&body);
                let change = match change {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ch.send(display_client::GL_DRAW_DONE, &[]);
                        return Err(e);
                    }
                };
                // Answered even when nothing could be shown, or the guest
                // waits for it and stops drawing.
                ch.send(display_client::GL_DRAW_DONE, &[])?;
                change
            }
            _ => shared
                .display
                .lock()
                .expect("display")
                .handle(kind, &body)?,
        };
        match change {
            Change::None => {}
            Change::Resized(width, height) => {
                shared.agent.lock().expect("agent").resized(width, height);
                if !shared.connected.load(Ordering::SeqCst) {
                    (shared.emit)(Event::Connected { width, height });
                    shared.connected.store(true, Ordering::SeqCst);
                }
                shared.changed();
            }
            Change::Drawn => shared.changed(),
        }
    }
}

fn run_inputs(stream: Socket, session: u32, shared: &Arc<Shared>) -> Result<(), Error> {
    let mut ch = Channel::link(stream, session, ChannelType::Inputs, 0, 0)?;
    *shared.inputs.lock().expect("inputs") = Some(ch.sender());
    loop {
        // INIT, KEY_MODIFIERS and MOUSE_MOTION_ACK need no answer.
        ch.next()?;
    }
}

fn run_cursor(stream: Socket, session: u32, shared: &Arc<Shared>) -> Result<(), Error> {
    let mut ch = Channel::link(stream, session, ChannelType::Cursor, 0, 0)?;
    loop {
        let (kind, body) = ch.next()?;
        // The pointer is read first: `Session::pointer` takes the pointer
        // lock before the cursor's.
        let p = *shared.pointer.lock().expect("pointer");
        let mut cursor = shared.cursor.lock().expect("cursor");
        let changed = cursor.handle(kind, &body);
        if shared.client_mouse.load(Ordering::SeqCst) && shared.local_cursor.load(Ordering::SeqCst)
        {
            // Drawn where the host pointer is, not where the server says.
            cursor.x = i32::from(p.x);
            cursor.y = i32::from(p.y);
        }
        drop(cursor);
        // Not before the screen: a picture comes after Connected.
        if changed && shared.draws_cursor() && shared.connected.load(Ordering::SeqCst) {
            shared.changed();
        }
    }
}
