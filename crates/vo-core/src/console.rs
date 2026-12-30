//! A VM console session: a thread that speaks VNC (or a [`vo_spice`]
//! session that speaks SPICE) to the VM's display while the UI takes
//! finished frames and sends keys and pointer moves.
//!
//! Frames are coalesced. The session keeps one framebuffer and emits
//! [`ConsoleEvent::Frame`] only when it goes from clean to dirty, so a slow
//! UI never falls behind a fast guest: it just gets the latest picture when
//! it calls [`Console::take_frame`].

use std::net::Shutdown;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use vo_vnc::socket::Socket;

/// How long a display gets to finish the VNC handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

use vo_vnc::{Client, Framebuffer, InputSender, ServerMessage, VncError};

pub use vo_libvirt::{Graphics, SpiceSockets};

/// The VM's display connection, handed from the host worker to whoever
/// starts the console. Taken once.
#[derive(Clone, Default)]
pub struct GraphicsSocket(Arc<Mutex<Option<Graphics>>>);

impl GraphicsSocket {
    pub fn new(graphics: Graphics) -> Self {
        Self(Arc::new(Mutex::new(Some(graphics))))
    }

    pub fn take(&self) -> Option<Graphics> {
        self.0.lock().expect("graphics socket").take()
    }
}

impl std::fmt::Debug for GraphicsSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GraphicsSocket")
    }
}

impl PartialEq for GraphicsSocket {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for GraphicsSocket {}

/// A VM's serial console stream, handed from the host worker to the UI.
/// Taken once.
#[derive(Clone, Default)]
pub struct SerialSocket(Arc<Mutex<Option<Socket>>>);

impl SerialSocket {
    pub fn new(stream: Socket) -> Self {
        Self(Arc::new(Mutex::new(Some(stream))))
    }

    pub fn take(&self) -> Option<Socket> {
        self.0.lock().expect("serial socket").take()
    }
}

impl std::fmt::Debug for SerialSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SerialSocket")
    }
}

impl PartialEq for SerialSocket {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for SerialSocket {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleEvent {
    /// The handshake finished; frames follow.
    Connected {
        name: String,
        width: u16,
        height: u16,
    },
    /// A new picture is ready for [`Console::take_frame`].
    Frame,
    Bell,
    /// The session ended: `None` when we hung up or the VM's display went
    /// away (it powered off), otherwise what went wrong.
    Closed(Option<String>),
    /// Text copied in the guest (SPICE with spice-vdagent), for the
    /// host's clipboard.
    Clipboard(String),
}

/// A copy of the guest's screen, 32-bit BGRA, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub bgra: Vec<u8>,
}

/// What changed on the guest's screen since the last
/// [`Console::take_update`]: its size and the changed tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub width: u16,
    pub height: u16,
    pub tiles: Vec<vo_vnc::damage::Tile>,
}

#[derive(Default)]
struct Shared {
    fb: Mutex<Option<Framebuffer>>,
    /// The parts of `fb` changed since the last update was taken. Locked
    /// after `fb`.
    damage: Mutex<vo_vnc::damage::Damage>,
    dirty: AtomicBool,
    input: Mutex<Option<InputSender>>,
    closing: AtomicBool,
}

/// Handle to a console session. Dropping it hangs up.
pub struct Console {
    shared: Arc<Shared>,
    socket: Option<Socket>,
    spice: Option<vo_spice::Session>,
    /// Whether copy and paste reaches across (the VM's setting).
    clipboard: Arc<AtomicBool>,
}

/// Plays a guest's sound on the host's default output device.
pub fn speaker() -> vo_spice::playback::SoundSink {
    use vo_audio::Command;
    use vo_spice::playback::Sound;
    let out = vo_audio::Speaker::new();
    Arc::new(move |s| {
        out.send(match s {
            Sound::Linked => return,
            Sound::Start { rate, channels } => Command::Start { rate, channels },
            Sound::Samples(pcm) => Command::Samples(pcm),
            Sound::Stop => Command::Stop,
            Sound::Volume(v) => Command::Volume(v),
            Sound::Mute(m) => Command::Mute(m),
        })
    })
}

impl Console {
    /// Starts a console on whatever kind of display the VM has.
    pub fn open(graphics: Graphics, emit: impl Fn(ConsoleEvent) + Send + Sync + 'static) -> Self {
        match graphics {
            Graphics::Vnc(stream) => Self::start(stream, emit),
            Graphics::Spice(s) => {
                // The guest's sound plays on the host, as in VMware.
                let sound = s.playback.is_some().then(speaker);
                Self::start_spice_with_sound(s, HANDSHAKE_TIMEOUT, sound, emit)
            }
        }
    }

    /// A SPICE console. Its events arrive as the VNC console's do.
    pub fn start_spice(
        s: SpiceSockets,
        handshake: Duration,
        emit: impl Fn(ConsoleEvent) + Send + Sync + 'static,
    ) -> Self {
        Self::start_spice_with_sound(s, handshake, None, emit)
    }

    /// A SPICE console whose guest's sound goes to `sound`.
    pub fn start_spice_with_sound(
        s: SpiceSockets,
        handshake: Duration,
        sound: Option<vo_spice::playback::SoundSink>,
        emit: impl Fn(ConsoleEvent) + Send + Sync + 'static,
    ) -> Self {
        let sockets = vo_spice::Sockets {
            main: s.main,
            display: s.display,
            inputs: s.inputs,
            cursor: Some(s.cursor),
            playback: s.playback,
        };
        let options = vo_spice::Options {
            handshake,
            local: s.local,
            sound,
            render_node: s.render_node,
        };
        let clipboard = Arc::new(AtomicBool::new(true));
        let shared = clipboard.clone();
        let session = vo_spice::Session::start(sockets, options, move |ev| {
            emit(match ev {
                vo_spice::Event::GuestClipboard(_) if !shared.load(Ordering::SeqCst) => return,
                vo_spice::Event::Connected { width, height } => ConsoleEvent::Connected {
                    name: String::new(),
                    width: width.min(u16::MAX as u32) as u16,
                    height: height.min(u16::MAX as u32) as u16,
                },
                vo_spice::Event::Frame => ConsoleEvent::Frame,
                vo_spice::Event::Closed(reason) => ConsoleEvent::Closed(reason),
                vo_spice::Event::GuestClipboard(text) => ConsoleEvent::Clipboard(text),
            })
        });
        Self {
            shared: Arc::default(),
            socket: None,
            spice: Some(session),
            clipboard,
        }
    }

    pub fn start(stream: Socket, emit: impl Fn(ConsoleEvent) + Send + 'static) -> Self {
        Self::start_with_timeout(stream, HANDSHAKE_TIMEOUT, emit)
    }

    /// Like [`Console::start`], giving up if the display hasn't finished
    /// the VNC handshake after `handshake`.
    pub fn start_with_timeout(
        stream: Socket,
        handshake: Duration,
        emit: impl Fn(ConsoleEvent) + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let socket = stream.try_clone().ok();
        let s = shared.clone();
        thread::Builder::new()
            .name("vo-console".into())
            .spawn(move || {
                let end = run(stream, handshake, &s, &emit);
                *s.input.lock().expect("console input") = None;
                let reason = match end {
                    Err(_) if s.closing.load(Ordering::SeqCst) => None,
                    Err(VncError::Closed) => None,
                    Err(VncError::TimedOut) => Some(format!(
                        "the VM's display didn't answer as VNC within {} seconds",
                        handshake.as_secs().max(1)
                    )),
                    Err(e) => Some(e.to_string()),
                    Ok(()) => None,
                };
                emit(ConsoleEvent::Closed(reason));
            })
            .expect("spawn console thread");
        Self {
            shared,
            socket,
            spice: None,
            clipboard: Arc::new(AtomicBool::new(true)),
        }
    }

    /// The newest picture, if it changed since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        if let Some(s) = &self.spice {
            return s.take_frame().map(|f| Frame {
                width: f.width as u16,
                height: f.height as u16,
                bgra: f.bgra,
            });
        }
        if !self.shared.dirty.swap(false, Ordering::SeqCst) {
            return None;
        }
        let fb = self.shared.fb.lock().expect("console framebuffer");
        fb.as_ref().map(|fb| Frame {
            width: fb.width(),
            height: fb.height(),
            bgra: fb.bgra().to_vec(),
        })
    }

    /// The parts of the screen that changed since the last call, if any:
    /// what a view keeps on screen needs only these copied and uploaded.
    pub fn take_update(&self) -> Option<Update> {
        if let Some(s) = &self.spice {
            return s.take_update().map(|u| Update {
                width: u.width as u16,
                height: u.height as u16,
                tiles: u.tiles,
            });
        }
        if !self.shared.dirty.swap(false, Ordering::SeqCst) {
            return None;
        }
        let fb = self.shared.fb.lock().expect("console framebuffer");
        let fb = fb.as_ref()?;
        let mut damage = self.shared.damage.lock().expect("console damage");
        damage.resize(u32::from(fb.width()), u32::from(fb.height()));
        Some(Update {
            width: fb.width(),
            height: fb.height(),
            tiles: damage.take_tiles(fb.bgra()),
        })
    }

    /// Whether pointer positions are absolute: always for VNC, and for
    /// SPICE in client mouse mode.
    pub fn absolute_pointer(&self) -> bool {
        self.spice.as_ref().is_none_or(|s| s.absolute_pointer())
    }

    /// Whether a frame is waiting for [`Console::take_frame`].
    pub fn has_frame(&self) -> bool {
        if let Some(s) = &self.spice {
            return s.has_frame();
        }
        self.shared.dirty.load(Ordering::SeqCst)
    }

    /// Asks the guest to make its screen `width`x`height` device pixels:
    /// SPICE through spice-vdagent, VNC with SetDesktopSize where the
    /// server takes it (QEMU with a display such as virtio-gpu). Otherwise
    /// nothing happens.
    pub fn request_resolution(&self, width: u32, height: u32) {
        if let Some(s) = &self.spice {
            return s.request_resolution(width, height);
        }
        if let Some(input) = self.input() {
            let clamp = |v: u32| v.clamp(1, u32::from(u16::MAX)) as u16;
            let _ = input.set_desktop_size(clamp(width), clamp(height));
        }
    }

    /// Whether [`Console::request_resolution`] can resize the guest now:
    /// spice-vdagent is up, or the VNC server takes SetDesktopSize.
    pub fn can_resize_guest(&self) -> bool {
        match &self.spice {
            Some(s) => s.agent_up(),
            None => self.input().is_some_and(|i| i.can_set_desktop_size()),
        }
    }

    /// Sends a key to the guest. Dropped if the session isn't up.
    /// Keys go to the guest as scancodes, whatever its keymap: a VNC
    /// server that offered extended key events, or SPICE (always).
    pub fn sends_scancodes(&self) -> bool {
        self.spice.is_some()
            || self
                .shared
                .input
                .lock()
                .expect("input lock")
                .as_ref()
                .is_some_and(|i| i.extended_keys())
    }

    pub fn key(&self, down: bool, keysym: u32) {
        if let Some(s) = &self.spice {
            return s.key(down, keysym);
        }
        if let Some(input) = self.input() {
            let _ = input.key(down, keysym);
        }
    }

    /// Sends the pointer position, in guest pixels, and held buttons.
    pub fn pointer(&self, buttons: u8, x: u16, y: u16) {
        if let Some(s) = &self.spice {
            return s.pointer(buttons, x, y);
        }
        if let Some(input) = self.input() {
            let _ = input.pointer(buttons, x, y);
        }
    }

    /// Whether the guest's cursor shows in the picture once the host
    /// pointer is hidden: the guest's own in server mouse mode, and for a
    /// SPICE tablet once the guest has sent its cursor shape (drawn at the
    /// pointer, see [`Console::draw_cursor_at_pointer`]). VNC: no.
    pub fn can_draw_guest_cursor(&self) -> bool {
        self.spice
            .as_ref()
            .is_some_and(|s| !s.absolute_pointer() || s.guest_cursor_known())
    }

    /// Whether a tablet guest's cursor still shows once the host pointer is
    /// hidden over the console: SPICE draws it at the pointer once the
    /// guest has sent its shape; a VNC guest draws its own in the picture
    /// (no cursor pseudo-encoding is asked for).
    pub fn guest_cursor_shows_without_host(&self) -> bool {
        self.spice.as_ref().is_none_or(|s| s.guest_cursor_known())
    }

    /// Draws a SPICE tablet guest's cursor where the pointer is, while the
    /// view hides the host pointer; or stops.
    pub fn draw_cursor_at_pointer(&self, on: bool) {
        if let Some(s) = &self.spice {
            s.draw_cursor_at_pointer(on);
        }
    }

    /// Moves a relative (SPICE server mode) guest pointer by `dx`, `dy`
    /// guest pixels, with `buttons` held. An absolute guest takes
    /// positions through [`Console::pointer`] instead.
    pub fn motion(&self, buttons: u8, dx: i32, dy: i32) {
        if let Some(s) = &self.spice {
            s.motion(buttons, dx, dy);
        }
    }

    /// Offers text copied on the host to the guest. Only SPICE guests
    /// running spice-vdagent take it; it's ignored otherwise.
    /// Nothing crosses while sharing is off.
    pub fn set_clipboard(&self, text: &str) {
        if !self.clipboard_shared() {
            return;
        }
        if let Some(s) = &self.spice {
            s.set_clipboard(text);
        }
    }

    /// Allows or stops copy and paste between host and guest, at once.
    pub fn set_clipboard_shared(&self, on: bool) {
        self.clipboard.store(on, Ordering::SeqCst);
    }

    pub fn clipboard_shared(&self) -> bool {
        self.clipboard.load(Ordering::SeqCst)
    }

    fn input(&self) -> Option<InputSender> {
        self.shared.input.lock().expect("console input").clone()
    }

    /// Hangs up. The session thread ends with `Closed(None)`.
    pub fn close(&self) {
        if let Some(s) = &self.spice {
            s.close();
        }
        self.shared.closing.store(true, Ordering::SeqCst);
        if let Some(s) = &self.socket {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.close();
    }
}

fn run(
    stream: Socket,
    handshake: Duration,
    shared: &Shared,
    emit: &impl Fn(ConsoleEvent),
) -> Result<(), VncError> {
    // A display that isn't VNC (SPICE waits for the client to speak
    // first) would otherwise leave us waiting forever.
    let mut client = Client::connect_within(stream, handshake)?;
    let (width, height) = (client.width(), client.height());
    *shared.fb.lock().expect("console framebuffer") = Some(Framebuffer::new(width, height));
    *shared.input.lock().expect("console input") = Some(client.input());
    emit(ConsoleEvent::Connected {
        name: client.name().to_owned(),
        width,
        height,
    });
    client.request_update(false)?;
    loop {
        match client.read_message()? {
            ServerMessage::Update(rects) => {
                {
                    let mut fb = shared.fb.lock().expect("console framebuffer");
                    let fb = fb.get_or_insert_with(|| Framebuffer::new(width, height));
                    let mut damage = shared.damage.lock().expect("console damage");
                    for r in &rects {
                        fb.apply(r);
                        damage.resize(u32::from(fb.width()), u32::from(fb.height()));
                        if r.data != vo_vnc::RectData::DesktopSize {
                            damage.mark(r.x.into(), r.y.into(), r.w.into(), r.h.into());
                        }
                    }
                }
                if !shared.dirty.swap(true, Ordering::SeqCst) {
                    emit(ConsoleEvent::Frame);
                }
                // A resize needs a full picture at the new size.
                let resized = rects
                    .iter()
                    .any(|r| r.data == vo_vnc::RectData::DesktopSize);
                client.request_update(!resized)?;
            }
            ServerMessage::Bell => emit(ConsoleEvent::Bell),
            ServerMessage::CutText(_) => {}
        }
    }
}
