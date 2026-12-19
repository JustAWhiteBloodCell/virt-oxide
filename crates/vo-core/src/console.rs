//! A VM console session: a thread that speaks VNC to the VM's display while
//! the UI takes finished frames and sends keys and pointer moves.
//!
//! Frames are coalesced. The session keeps one framebuffer and emits
//! [`ConsoleEvent::Frame`] only when it goes from clean to dirty, so a slow
//! UI never falls behind a fast guest: it just gets the latest picture when
//! it calls [`Console::take_frame`].

use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// How long a display gets to finish the VNC handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

use vo_vnc::{Client, Framebuffer, InputSender, ServerMessage, VncError};

/// The VM's display socket, handed from the host worker to whoever starts
/// the console. Taken once.
#[derive(Clone, Default)]
pub struct GraphicsSocket(Arc<Mutex<Option<UnixStream>>>);

impl GraphicsSocket {
    pub fn new(stream: UnixStream) -> Self {
        Self(Arc::new(Mutex::new(Some(stream))))
    }

    pub fn take(&self) -> Option<UnixStream> {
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
}

/// A copy of the guest's screen, 32-bit BGRA, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub bgra: Vec<u8>,
}

#[derive(Default)]
struct Shared {
    fb: Mutex<Option<Framebuffer>>,
    dirty: AtomicBool,
    input: Mutex<Option<InputSender>>,
    closing: AtomicBool,
}

/// Handle to a console session. Dropping it hangs up.
pub struct Console {
    shared: Arc<Shared>,
    socket: Option<UnixStream>,
}

impl Console {
    pub fn start(stream: UnixStream, emit: impl Fn(ConsoleEvent) + Send + 'static) -> Self {
        Self::start_with_timeout(stream, HANDSHAKE_TIMEOUT, emit)
    }

    /// Like [`Console::start`], giving up if the display hasn't finished
    /// the VNC handshake after `handshake`.
    pub fn start_with_timeout(
        stream: UnixStream,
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
        Self { shared, socket }
    }

    /// The newest picture, if it changed since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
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

    /// Whether a frame is waiting for [`Console::take_frame`].
    pub fn has_frame(&self) -> bool {
        self.shared.dirty.load(Ordering::SeqCst)
    }

    /// Sends a key to the guest. Dropped if the session isn't up.
    pub fn key(&self, down: bool, keysym: u32) {
        if let Some(input) = self.input() {
            let _ = input.key(down, keysym);
        }
    }

    /// Sends the pointer position, in guest pixels, and held buttons.
    pub fn pointer(&self, buttons: u8, x: u16, y: u16) {
        if let Some(input) = self.input() {
            let _ = input.pointer(buttons, x, y);
        }
    }

    fn input(&self) -> Option<InputSender> {
        self.shared.input.lock().expect("console input").clone()
    }

    /// Hangs up. The session thread ends with `Closed(None)`.
    pub fn close(&self) {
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
    stream: UnixStream,
    handshake: Duration,
    shared: &Shared,
    emit: &impl Fn(ConsoleEvent),
) -> Result<(), VncError> {
    // A display that isn't VNC (SPICE waits for the client to speak
    // first) would otherwise leave us waiting forever.
    stream.set_read_timeout(Some(handshake))?;
    let timer = stream.try_clone()?;
    let mut client = Client::connect(stream)?;
    timer.set_read_timeout(None)?;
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
                    for r in &rects {
                        fb.apply(r);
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
