//! A tiny VNC server with a made-up desktop, for the fake hypervisor: demo
//! mode and tests get a working console without a VM.
//!
//! It speaks just what [`crate::Client`] asks for: security None, a BGRX
//! pixel format and Raw updates, and, if [`FakeDesktop::resizable`],
//! ExtendedDesktopSize with SetDesktopSize as QEMU does with virtio-gpu.
//! Each key press draws a block on the "screen", so input visibly
//! round-trips.

use crate::socket::Socket;
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::{Framebuffer, Rect, RectData};

/// Input the server received, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Key {
        down: bool,
        keysym: u32,
    },
    Pointer {
        buttons: u8,
        x: u16,
        y: u16,
    },
    /// SetDesktopSize: the client asked for a `w` x `h` screen.
    DesktopSize {
        w: u16,
        h: u16,
    },
}

pub type InputLog = Arc<Mutex<Vec<Input>>>;

const BACKGROUND: [u8; 3] = [0x5f, 0x3a, 0x1e]; // BGR of #1e3a5f
const PANEL: [u8; 3] = [0x2a, 0x1e, 0x14];
const INK: [u8; 3] = [0xe8, 0xe8, 0xe8];

pub struct FakeDesktop {
    name: String,
    fb: Framebuffer,
    input: InputLog,
    typed: u32,
    resizable: bool,
}

impl FakeDesktop {
    pub fn new(name: &str, width: u16, height: u16) -> Self {
        Self {
            name: name.to_owned(),
            fb: desktop(width, height),
            input: Arc::default(),
            typed: 0,
            resizable: false,
        }
    }

    /// Takes SetDesktopSize and changes to the size asked for, as a guest
    /// with a virtio-gpu display does under QEMU.
    pub fn resizable(mut self) -> Self {
        self.resizable = true;
        self
    }

    /// The desktop as it looks before any input.
    pub fn framebuffer(&self) -> Framebuffer {
        self.fb.clone()
    }

    pub fn input_log(&self) -> InputLog {
        self.input.clone()
    }

    /// Records input into `log` instead of a fresh one.
    pub fn with_input_log(mut self, log: InputLog) -> Self {
        self.input = log;
        self
    }

    /// Serves one client on its own thread until it disconnects.
    pub fn serve(self, stream: Socket) -> JoinHandle<()> {
        thread::Builder::new()
            .name(format!("fake-vnc {}", self.name))
            .spawn(move || {
                let _ = self.run(stream);
            })
            .expect("spawn fake VNC server")
    }

    fn run(mut self, mut s: Socket) -> io::Result<()> {
        s.write_all(b"RFB 003.008\n")?;
        read_n(&mut s, 12)?;
        s.write_all(&[1, 1])?;
        read_n(&mut s, 1)?;
        s.write_all(&0u32.to_be_bytes())?;
        read_n(&mut s, 1)?; // shared flag
        let mut init = Vec::new();
        init.extend(self.fb.width().to_be_bytes());
        init.extend(self.fb.height().to_be_bytes());
        init.extend([32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]);
        init.extend((self.name.len() as u32).to_be_bytes());
        init.extend(self.name.as_bytes());
        s.write_all(&init)?;

        // An incremental request that is waiting for something to change.
        let mut waiting = false;
        let mut dirty: Option<(u16, u16, u16, u16)> = None;
        // The screen layout to tell the client before its next update:
        // why (0 the server, 1 this client asked) and whether it worked.
        let mut layout: Option<(u16, u16)> = None;
        loop {
            match read_n(&mut s, 1)?[0] {
                0 => {
                    read_n(&mut s, 19)?;
                }
                2 => {
                    let head = read_n(&mut s, 3)?;
                    let n = u16::from_be_bytes([head[1], head[2]]) as usize;
                    let encs = read_n(&mut s, 4 * n)?;
                    let ext = encs
                        .chunks(4)
                        .any(|c| i32::from_be_bytes([c[0], c[1], c[2], c[3]]) == -308);
                    if self.resizable && ext {
                        layout = Some((0, 0));
                    }
                }
                251 => {
                    let m = read_n(&mut s, 7)?;
                    let (w, h) = (
                        u16::from_be_bytes([m[1], m[2]]),
                        u16::from_be_bytes([m[3], m[4]]),
                    );
                    read_n(&mut s, 16 * m[5] as usize)?;
                    self.log(Input::DesktopSize { w, h });
                    if w > 0 && h > 0 {
                        self.fb = desktop(w, h);
                        self.typed = 0;
                        dirty = None;
                    }
                    if waiting {
                        waiting = false;
                        self.send_layout(&mut s, (1, 0))?;
                    } else {
                        layout = Some((1, 0));
                    }
                }
                3 => {
                    let req = read_n(&mut s, 9)?;
                    // A new layout comes first, then the whole picture.
                    let mut full = req[0] == 0;
                    if let Some(why) = layout.take() {
                        self.send_layout(&mut s, why)?;
                        full = true;
                    }
                    if full {
                        let (w, h) = (self.fb.width(), self.fb.height());
                        self.send(&mut s, (0, 0, w, h))?;
                    } else if let Some(area) = dirty.take() {
                        self.send(&mut s, area)?;
                    } else {
                        waiting = true;
                    }
                }
                4 => {
                    let m = read_n(&mut s, 7)?;
                    let down = m[0] != 0;
                    let keysym = u32::from_be_bytes([m[3], m[4], m[5], m[6]]);
                    self.log(Input::Key { down, keysym });
                    if down {
                        let area = self.type_block();
                        if waiting {
                            waiting = false;
                            self.send(&mut s, area)?;
                        } else {
                            dirty = Some(union(dirty, area));
                        }
                    }
                }
                5 => {
                    let m = read_n(&mut s, 5)?;
                    self.log(Input::Pointer {
                        buttons: m[0],
                        x: u16::from_be_bytes([m[1], m[2]]),
                        y: u16::from_be_bytes([m[3], m[4]]),
                    });
                }
                6 => {
                    let m = read_n(&mut s, 7)?;
                    let len = u32::from_be_bytes([m[3], m[4], m[5], m[6]]) as usize;
                    read_n(&mut s, len)?;
                }
                t => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("client message type {t}"),
                    ));
                }
            }
        }
    }

    fn log(&self, input: Input) {
        self.input.lock().expect("input log").push(input);
    }

    /// Draws the next "character" block inside the panel; returns its area.
    fn type_block(&mut self) -> (u16, u16, u16, u16) {
        let (w, h) = (self.fb.width(), self.fb.height());
        let cell = (w / 64).max(2);
        let cols = ((w / 2) / (cell * 2)).max(1) as u32;
        let (col, row) = (self.typed % cols, self.typed / cols);
        self.typed += 1;
        let x = w / 4 + cell / 2 + col as u16 * cell * 2;
        let y = (h / 4 + cell / 2 + row as u16 * cell * 3) % h.max(1);
        let (bw, bh) = (cell.min(w - x), (cell * 2).min(h - y));
        fill(&mut self.fb, x, y, bw, bh, INK);
        (x, y, bw, bh)
    }

    /// An update holding only the ExtendedDesktopSize layout: one screen
    /// covering the desktop.
    fn send_layout(&self, s: &mut Socket, (why, status): (u16, u16)) -> io::Result<()> {
        let (w, h) = (self.fb.width(), self.fb.height());
        let mut m = vec![0u8, 0];
        m.extend(1u16.to_be_bytes());
        for v in [why, status, w, h] {
            m.extend(v.to_be_bytes());
        }
        m.extend((-308i32).to_be_bytes());
        m.extend([1, 0, 0, 0]);
        m.extend(0u32.to_be_bytes());
        for v in [0, 0, w, h] {
            m.extend(v.to_be_bytes());
        }
        m.extend(0u32.to_be_bytes());
        s.write_all(&m)
    }

    fn send(&self, s: &mut Socket, (x, y, w, h): (u16, u16, u16, u16)) -> io::Result<()> {
        let mut m = vec![0u8, 0];
        m.extend(1u16.to_be_bytes());
        for v in [x, y, w, h] {
            m.extend(v.to_be_bytes());
        }
        m.extend(0i32.to_be_bytes());
        let stride = self.fb.width() as usize * 4;
        for row in y as usize..(y + h) as usize {
            let start = row * stride + x as usize * 4;
            m.extend_from_slice(&self.fb.bgra()[start..start + w as usize * 4]);
        }
        s.write_all(&m)
    }
}

/// The made-up desktop at `width` x `height`.
fn desktop(width: u16, height: u16) -> Framebuffer {
    let mut fb = Framebuffer::new(width, height);
    fill(&mut fb, 0, 0, width, height, BACKGROUND);
    // A "terminal window" in the middle.
    let (pw, ph) = (width / 2, height / 2);
    fill(&mut fb, width / 4, height / 4, pw, ph, PANEL);
    fb
}

fn fill(fb: &mut Framebuffer, x: u16, y: u16, w: u16, h: u16, bgr: [u8; 3]) {
    let px: Vec<u8> = (0..w as usize * h as usize)
        .flat_map(|_| [bgr[0], bgr[1], bgr[2], 0])
        .collect();
    fb.apply(&Rect {
        x,
        y,
        w,
        h,
        data: RectData::Raw(px),
    });
}

fn union(a: Option<(u16, u16, u16, u16)>, b: (u16, u16, u16, u16)) -> (u16, u16, u16, u16) {
    let Some(a) = a else { return b };
    let (x0, y0) = (a.0.min(b.0), a.1.min(b.1));
    let x1 = (a.0 + a.2).max(b.0 + b.2);
    let y1 = (a.1 + a.3).max(b.1 + b.3);
    (x0, y0, x1 - x0, y1 - y0)
}

fn read_n(s: &mut Socket, n: usize) -> io::Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    s.read_exact(&mut b)?;
    Ok(b)
}
