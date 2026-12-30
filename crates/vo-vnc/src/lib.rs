//! A small RFB (VNC) client: enough for a VM console over a trusted local
//! socket or an SSH tunnel.
//!
//! Supported: RFB 3.8, security type None, Raw and CopyRect encodings, the
//! DesktopSize pseudo-encoding (guest resolution changes), key and pointer
//! events, with scancodes where the server takes QEMU's extended key event.
//! Where the server takes ExtendedDesktopSize (QEMU 6.0 on, with a display
//! device that can pass the size on, such as virtio-gpu) the client can ask
//! the guest for a resolution with SetDesktopSize. The pixel format is set
//! to 32-bit BGRX so frames go to the GPU without conversion.
//!
//! Reading blocks, so the console runs [`Client::read_message`] on its own
//! thread and sends input from the UI thread through an [`InputSender`].

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub mod damage;
pub mod fake;
pub mod keysym;
pub mod socket;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VncError {
    #[error("connection to the VM's display failed: {0}")]
    Io(String),
    /// The other end hung up (the VM powered off, or we closed it).
    #[error("the VM's display closed the connection")]
    Closed,
    /// A read timeout set on the socket ran out.
    #[error("the VM's display stopped answering")]
    TimedOut,
    #[error("not a VNC server (got {0:?})")]
    NotVnc(String),
    #[error("the VM's display asks for a password, which virt-oxide can't send yet")]
    NeedsPassword,
    #[error("the VM's display offers no security type virt-oxide supports")]
    NoSupportedSecurity,
    #[error("the VM's display refused the connection: {0}")]
    Refused(String),
    #[error("unexpected data from the VM's display: {0}")]
    Protocol(String),
}

impl From<io::Error> for VncError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionReset => Self::Closed,
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => Self::TimedOut,
            _ => Self::Io(e.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, VncError>;

const ENC_RAW: i32 = 0;
const ENC_COPYRECT: i32 = 1;
const ENC_DESKTOP_SIZE: i32 = -223;
/// QEMU's extended key event: the server takes raw scancodes too.
const ENC_EXT_KEY: i32 = -258;
/// ExtendedDesktopSize: the server says its screen layout, and takes
/// SetDesktopSize from the client.
const ENC_EXT_DESKTOP_SIZE: i32 = -308;

/// Pixel data of one rectangle of an update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RectData {
    /// BGRX pixels, row by row.
    Raw(Vec<u8>),
    CopyRect {
        src_x: u16,
        src_y: u16,
    },
    /// The guest changed resolution to `w` x `h`.
    DesktopSize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub data: RectData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMessage {
    Update(Vec<Rect>),
    Bell,
    /// The guest's clipboard (Latin-1 per RFB).
    CutText(String),
}

/// Sends input to the server; cheap to clone, usable from any thread.
#[derive(Clone)]
pub struct InputSender {
    w: Arc<Mutex<Box<dyn Write + Send>>>,
    /// The server said it takes scancodes (QEMU, bhyve).
    ext_keys: Arc<AtomicBool>,
    /// The screens of the server's last ExtendedDesktopSize, once it sent
    /// one: it takes SetDesktopSize then.
    screens: Arc<Mutex<Option<Vec<Screen>>>>,
    /// The server refused a SetDesktopSize: it can't resize this guest.
    refused: Arc<AtomicBool>,
}

/// One screen of an ExtendedDesktopSize layout, as RFB sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screen {
    pub id: u32,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub flags: u32,
}

impl InputSender {
    fn send(&self, msg: &[u8]) -> Result<()> {
        let mut w = self.w.lock().expect("vnc writer lock");
        w.write_all(msg)?;
        w.flush()?;
        Ok(())
    }

    /// The server offered QEMU's extended key events, so keys go as
    /// scancodes.
    pub fn extended_keys(&self) -> bool {
        self.ext_keys.load(Ordering::SeqCst)
    }

    /// A key press or release, as an X keysym (see [`keysym`]). Where the
    /// server takes scancodes the key's scancode goes along, as gtk-vnc
    /// sends it, so the server's own keymap setting doesn't apply.
    pub fn key(&self, down: bool, keysym: u32) -> Result<()> {
        if self.ext_keys.load(Ordering::SeqCst)
            && let Some(code) = keysym::scancode(keysym)
        {
            // XT keycode, with the high bit standing for the E0 prefix.
            let xt = (code & 0x7f) | if code >= 0x100 { 0x80 } else { 0 };
            let mut m = vec![255, 0, 0, down as u8];
            m.extend(keysym.to_be_bytes());
            m.extend(xt.to_be_bytes());
            return self.send(&m);
        }
        let mut m = vec![4, down as u8, 0, 0];
        m.extend(keysym.to_be_bytes());
        self.send(&m)
    }

    /// Pointer position and buttons (bit 0 left, 1 middle, 2 right,
    /// 3/4 wheel up/down).
    pub fn pointer(&self, buttons: u8, x: u16, y: u16) -> Result<()> {
        let mut m = vec![5, buttons];
        m.extend(x.to_be_bytes());
        m.extend(y.to_be_bytes());
        self.send(&m)
    }

    /// Whether the server takes SetDesktopSize: it sent an
    /// ExtendedDesktopSize layout.
    pub fn can_set_desktop_size(&self) -> bool {
        !self.refused.load(Ordering::SeqCst) && self.screens.lock().expect("vnc screens").is_some()
    }

    /// Asks the guest for a `w` x `h` screen (SetDesktopSize), keeping the
    /// server's first screen's id and flags. Returns `false`, sending
    /// nothing, where the server doesn't take it.
    pub fn set_desktop_size(&self, w: u16, h: u16) -> Result<bool> {
        let first = match self.screens.lock().expect("vnc screens").as_deref() {
            Some([first, ..]) => *first,
            Some([]) => Screen {
                id: 0,
                x: 0,
                y: 0,
                w,
                h,
                flags: 0,
            },
            None => return Ok(false),
        };
        if self.refused.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let mut m = vec![251, 0];
        m.extend(w.to_be_bytes());
        m.extend(h.to_be_bytes());
        m.extend([1, 0]);
        m.extend(first.id.to_be_bytes());
        m.extend(0u16.to_be_bytes());
        m.extend(0u16.to_be_bytes());
        m.extend(w.to_be_bytes());
        m.extend(h.to_be_bytes());
        m.extend(first.flags.to_be_bytes());
        self.send(&m)?;
        Ok(true)
    }

    /// Asks for the area `w` x `h` at the origin; `incremental` means only
    /// what changed since the last update.
    pub fn request_update(&self, incremental: bool, w: u16, h: u16) -> Result<()> {
        let mut m = vec![3, incremental as u8, 0, 0, 0, 0];
        m.extend(w.to_be_bytes());
        m.extend(h.to_be_bytes());
        self.send(&m)
    }
}

pub struct Client {
    r: Box<dyn Read + Send>,
    input: InputSender,
    width: u16,
    height: u16,
    name: String,
}

/// A byte stream that can be split into a reading and a writing half.
pub trait Transport {
    fn split(self) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)>;
}

#[cfg(unix)]
impl Transport for crate::socket::Socket {
    fn split(self) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
        Ok((Box::new(self.try_clone()?), Box::new(self)))
    }
}

impl Transport for std::net::TcpStream {
    fn split(self) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
        self.set_nodelay(true)?;
        Ok((Box::new(self.try_clone()?), Box::new(self)))
    }
}

/// What the server said about its desktop.
struct Server {
    width: u16,
    height: u16,
    name: String,
}

fn shake_hands(r: &mut impl Read, w: &mut impl Write) -> Result<Server> {
    let mut version = [0u8; 12];
    r.read_exact(&mut version)?;
    if !version.starts_with(b"RFB ") {
        return Err(VncError::NotVnc(String::from_utf8_lossy(&version).into()));
    }
    w.write_all(b"RFB 003.008\n")?;

    let n = read_u8(r)?;
    if n == 0 {
        return Err(VncError::Refused(read_string(r)?));
    }
    let mut types = vec![0u8; n as usize];
    r.read_exact(&mut types)?;
    if !types.contains(&1) {
        return Err(if types.contains(&2) {
            VncError::NeedsPassword
        } else {
            VncError::NoSupportedSecurity
        });
    }
    w.write_all(&[1])?;
    if read_u32(r)? != 0 {
        return Err(VncError::Refused(
            read_string(r).unwrap_or_else(|_| "security handshake failed".into()),
        ));
    }

    w.write_all(&[1])?; // shared: don't kick other viewers
    let width = read_u16(r)?;
    let height = read_u16(r)?;
    let mut _server_format = [0u8; 16];
    r.read_exact(&mut _server_format)?;
    let name = read_string(r)?;

    // 32bpp, depth 24, little endian, true colour, BGRX in memory.
    let mut spf = vec![0u8, 0, 0, 0, 32, 24, 0, 1];
    spf.extend(255u16.to_be_bytes());
    spf.extend(255u16.to_be_bytes());
    spf.extend(255u16.to_be_bytes());
    spf.extend([16, 8, 0, 0, 0, 0]);
    w.write_all(&spf)?;
    let encs = [
        ENC_COPYRECT,
        ENC_RAW,
        ENC_DESKTOP_SIZE,
        ENC_EXT_KEY,
        ENC_EXT_DESKTOP_SIZE,
    ];
    let mut se = vec![2u8, 0];
    se.extend((encs.len() as u16).to_be_bytes());
    for e in encs {
        se.extend(e.to_be_bytes());
    }
    w.write_all(&se)?;
    w.flush()?;

    Ok(Server {
        width,
        height,
        name,
    })
}

impl Client {
    pub fn connect(stream: impl Transport) -> Result<Self> {
        let (r, w) = stream.split()?;
        Self::connect_split(r, w)
    }

    /// Connects, giving the server `handshake` to answer each step. After
    /// that a quiet guest may stay quiet for as long as it likes.
    pub fn connect_within(
        stream: crate::socket::Socket,
        handshake: std::time::Duration,
    ) -> Result<Self> {
        #[cfg(not(unix))]
        stream.set_nodelay(true)?;
        let mut w = stream.try_clone()?;
        let mut r = stream;
        // Set and cleared on the very handle that reads: on Windows a
        // timeout set on a clone doesn't apply to the original.
        // Best effort: macOS refuses socket options (EINVAL) once the other
        // end has closed, and then the reads end at once anyway.
        let _ = r.set_read_timeout(Some(handshake));
        let server = shake_hands(&mut r, &mut w)?;
        let _ = r.set_read_timeout(None);
        Ok(Self::new(Box::new(r), Box::new(w), server))
    }

    /// Handshakes over separate read and write halves, such as an
    /// `ssh -W` child's stdout and stdin.
    pub fn connect_split(
        mut r: Box<dyn Read + Send>,
        mut w: Box<dyn Write + Send>,
    ) -> Result<Self> {
        let server = shake_hands(&mut r, &mut w)?;
        Ok(Self::new(r, w, server))
    }

    fn new(r: Box<dyn Read + Send>, w: Box<dyn Write + Send>, server: Server) -> Self {
        Self {
            r,
            input: InputSender {
                w: Arc::new(Mutex::new(w)),
                ext_keys: Arc::new(AtomicBool::new(false)),
                screens: Arc::new(Mutex::new(None)),
                refused: Arc::new(AtomicBool::new(false)),
            },
            width: server.width,
            height: server.height,
            name: server.name,
        }
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    /// The desktop name the server reports (QEMU uses the VM name).
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn input(&self) -> InputSender {
        self.input.clone()
    }

    pub fn request_update(&self, incremental: bool) -> Result<()> {
        self.input
            .request_update(incremental, self.width, self.height)
    }

    pub fn key(&self, down: bool, keysym: u32) -> Result<()> {
        self.input.key(down, keysym)
    }

    pub fn pointer(&self, buttons: u8, x: u16, y: u16) -> Result<()> {
        self.input.pointer(buttons, x, y)
    }

    /// Blocks for the next server message.
    pub fn read_message(&mut self) -> Result<ServerMessage> {
        let r = &mut self.r;
        match read_u8(r)? {
            0 => {
                read_u8(r)?;
                let n = read_u16(r)?;
                let mut rects = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let (x, y, w, h) = (read_u16(r)?, read_u16(r)?, read_u16(r)?, read_u16(r)?);
                    let enc = read_u32(r)? as i32;
                    let data = match enc {
                        ENC_RAW => {
                            let mut px = vec![0u8; w as usize * h as usize * 4];
                            r.read_exact(&mut px)?;
                            RectData::Raw(px)
                        }
                        ENC_COPYRECT => RectData::CopyRect {
                            src_x: read_u16(r)?,
                            src_y: read_u16(r)?,
                        },
                        ENC_DESKTOP_SIZE => {
                            self.width = w;
                            self.height = h;
                            RectData::DesktopSize
                        }
                        ENC_EXT_KEY => {
                            // Only an acknowledgement; nothing to draw.
                            self.input.ext_keys.store(true, Ordering::SeqCst);
                            continue;
                        }
                        ENC_EXT_DESKTOP_SIZE => {
                            // x is why it was sent, y whether a request of
                            // ours worked; w x h is the screen.
                            let n = read_u8(r)?;
                            let mut pad = [0u8; 3];
                            r.read_exact(&mut pad)?;
                            let mut screens = Vec::with_capacity(n as usize);
                            for _ in 0..n {
                                screens.push(Screen {
                                    id: read_u32(r)?,
                                    x: read_u16(r)?,
                                    y: read_u16(r)?,
                                    w: read_u16(r)?,
                                    h: read_u16(r)?,
                                    flags: read_u32(r)?,
                                });
                            }
                            // A request of ours refused (x 1; y 1 prohibited,
                            // 2 out of resources, 3 invalid layout): the
                            // server can't resize this guest, so stop asking.
                            // QEMU answers 4, forwarded to the guest.
                            if x == 1 && matches!(y, 1..=3) {
                                self.input.refused.store(true, Ordering::SeqCst);
                            }
                            *self.input.screens.lock().expect("vnc screens") = Some(screens);
                            if (w, h) == (self.width, self.height) {
                                continue;
                            }
                            self.width = w;
                            self.height = h;
                            RectData::DesktopSize
                        }
                        other => {
                            return Err(VncError::Protocol(format!(
                                "encoding {other} not requested"
                            )));
                        }
                    };
                    rects.push(Rect { x, y, w, h, data });
                }
                Ok(ServerMessage::Update(rects))
            }
            1 => {
                // SetColourMapEntries: not used with true colour; skip it.
                read_u8(r)?;
                read_u16(r)?;
                let n = read_u16(r)?;
                let mut skip = vec![0u8; n as usize * 6];
                r.read_exact(&mut skip)?;
                self.read_message()
            }
            2 => Ok(ServerMessage::Bell),
            3 => {
                let mut pad = [0u8; 3];
                r.read_exact(&mut pad)?;
                let len = read_u32(r)? as usize;
                let mut text = vec![0u8; len];
                r.read_exact(&mut text)?;
                Ok(ServerMessage::CutText(
                    text.iter().map(|&b| b as char).collect(),
                ))
            }
            t => Err(VncError::Protocol(format!("message type {t}"))),
        }
    }
}

/// The guest's screen, kept as BGRA with opaque alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Framebuffer {
    width: u16,
    height: u16,
    bgra: Vec<u8>,
}

impl Framebuffer {
    pub fn new(width: u16, height: u16) -> Self {
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Self {
            width,
            height,
            bgra,
        }
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    pub fn bgra(&self) -> &[u8] {
        &self.bgra
    }

    /// One pixel as `[b, g, r, a]`.
    pub fn pixel(&self, x: u16, y: u16) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.bgra[i],
            self.bgra[i + 1],
            self.bgra[i + 2],
            self.bgra[i + 3],
        ]
    }

    /// Applies one rectangle. Out-of-range rectangles are clipped.
    pub fn apply(&mut self, rect: &Rect) {
        let stride = self.width as usize * 4;
        match &rect.data {
            RectData::DesktopSize => *self = Self::new(rect.w, rect.h),
            RectData::Raw(px) => {
                let (w, h) = self.clip(rect.x, rect.y, rect.w, rect.h);
                for row in 0..h {
                    let src = &px[row * rect.w as usize * 4..][..w * 4];
                    let dst = (rect.y as usize + row) * stride + rect.x as usize * 4;
                    let dst = &mut self.bgra[dst..dst + w * 4];
                    dst.copy_from_slice(src);
                    for p in dst.as_chunks_mut::<4>().0 {
                        p[3] = 255;
                    }
                }
            }
            RectData::CopyRect { src_x, src_y } => {
                let (w, h) = self.clip(rect.x, rect.y, rect.w, rect.h);
                let (sw, sh) = self.clip(*src_x, *src_y, rect.w, rect.h);
                let (w, h) = (w.min(sw), h.min(sh));
                // Copy via a scratch buffer so overlapping moves are safe.
                let mut tmp = Vec::with_capacity(w * h * 4);
                for row in 0..h {
                    let s = (*src_y as usize + row) * stride + *src_x as usize * 4;
                    tmp.extend_from_slice(&self.bgra[s..s + w * 4]);
                }
                for row in 0..h {
                    let d = (rect.y as usize + row) * stride + rect.x as usize * 4;
                    self.bgra[d..d + w * 4].copy_from_slice(&tmp[row * w * 4..][..w * 4]);
                }
            }
        }
    }

    fn clip(&self, x: u16, y: u16, w: u16, h: u16) -> (usize, usize) {
        let w = (w as usize).min((self.width as usize).saturating_sub(x as usize));
        let h = (h as usize).min((self.height as usize).saturating_sub(y as usize));
        (w, h)
    }
}

fn read_u8(r: &mut dyn Read) -> Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_u16(r: &mut dyn Read) -> Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

fn read_u32(r: &mut dyn Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}

fn read_string(r: &mut dyn Read) -> Result<String> {
    let len = read_u32(r)? as usize;
    if len > 1 << 20 {
        return Err(VncError::Protocol("string too long".into()));
    }
    let mut b = vec![0u8; len];
    r.read_exact(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}
