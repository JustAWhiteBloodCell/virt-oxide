//! A tiny SPICE server for tests: links each channel, draws a known
//! picture on the display channel, and records what arrives on inputs.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use vo_vnc::socket::Socket;

use shakenfist_spice_protocol::constants::{
    SpiceError, audio_data_mode, audio_fmt, bitmap_fmt, capabilities, cursor_server, cursor_type,
    display_client, display_server, inputs_client, main_client, main_server, playback_server,
};
use shakenfist_spice_protocol::link::{SpiceLinkReply, generate_ticket_keypair};
use shakenfist_spice_protocol::messages::MainInit;
use shakenfist_spice_protocol::messages::WireType;
use shakenfist_spice_protocol::messages::make_message;
use shakenfist_spice_protocol::messages::{
    BitmapHeader, BitmapPalette, BitmapPayload, Clip, DrawBase, DrawCopyBuilder, ImageDescriptor,
    ImagePayload, Rect, SpiceImage, SurfaceCreate,
};
use shakenfist_spice_protocol::messages::{
    CursorHeader, CursorInit, CursorInitHead, CursorMove, PlaybackMode, PlaybackStart,
    PlaybackVolume, SpiceCursor,
};

use crate::Sockets;

/// What the client sent on the inputs channel, decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    KeyDown(u32),
    KeyUp(u32),
    Position {
        x: u32,
        y: u32,
        buttons: u16,
    },
    Motion {
        dx: i32,
        dy: i32,
    },
    Press {
        button: u8,
        buttons: u16,
    },
    Release {
        button: u8,
        buttons: u16,
    },
    MouseModeRequest(u32),
    /// The client finished drawing an OpenGL frame (GL_DRAW_DONE).
    GlDrawDone,
    /// The client started talking to the guest agent.
    AgentStart,
    /// It announced its agent capabilities.
    AgentCaps,
    /// It sent the agent a monitor layout: (width, height, x, y) each.
    AgentMonitors(Vec<(u32, u32, i32, i32)>),
    /// It pasted this text into the guest.
    AgentClipboard(String),
}

/// Where the guest's cursor goes next.
type Moves = mpsc::Receiver<(i16, i16)>;

/// The picture: `width`x`height` filled with `background` (BGRX), with a
/// 2x2 bitmap at (1, 1): red, green / blue, white.
pub struct FakeSpice {
    pub width: u32,
    pub height: u32,
    pub background: u32,
    /// Mouse modes to offer: 1 server, 2 client, 3 both.
    pub mouse_modes: u32,
    /// Whether the guest runs spice-vdagent.
    pub agent: bool,
    /// Text the guest copies once the agent is up.
    pub guest_clipboard: Option<String>,
    /// As QEMU with no USB tablet: only server mouse mode at first, then
    /// spice-vdagent starts in the guest and client mode becomes possible.
    pub agent_connects_later: bool,
    log: Arc<Mutex<Vec<Input>>>,
    /// A 4x4 white guest cursor and where it starts, then where it moves.
    cursor: Option<((i16, i16), Moves)>,
    /// Stereo 48 kHz samples the guest plays once linked, at half volume.
    pub sound: Option<Vec<i16>>,
    /// Hand the picture over as a GPU buffer too, as QEMU does with
    /// SPICE OpenGL on: a memfd standing in for the dmabuf.
    pub gl_scanout: bool,
    /// Pads the GPU buffer past stride x height, as a tiled one is.
    pub gl_tiled: bool,
    /// How long the display waits after linking before it makes the
    /// screen, so other channels (the cursor's) speak first.
    pub display_delay: std::time::Duration,
}

impl FakeSpice {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            background: 0x0020_4060,
            mouse_modes: 3,
            agent: false,
            guest_clipboard: None,
            agent_connects_later: false,
            log: Arc::default(),
            cursor: None,
            sound: None,
            gl_scanout: false,
            gl_tiled: false,
            display_delay: std::time::Duration::ZERO,
        }
    }

    /// Gives the guest a 4x4 white cursor at `(x, y)`, drawn by the guest
    /// side (as in server mouse mode). Send positions to move it.
    pub fn cursor_at(&mut self, x: i16, y: i16) -> mpsc::Sender<(i16, i16)> {
        let (tx, rx) = mpsc::channel();
        self.cursor = Some(((x, y), rx));
        tx
    }

    pub fn input_log(&self) -> Arc<Mutex<Vec<Input>>> {
        self.log.clone()
    }

    /// Serves on fresh socket pairs and returns the client ends.
    pub fn serve(self) -> Sockets {
        let pair = || vo_vnc::socket::pair().expect("socket pair");
        let (main_c, main_s) = pair();
        let (disp_c, disp_s) = pair();
        let (in_c, in_s) = pair();
        let (cur_c, cur_s) = pair();
        let (play_c, play_s) = pair();
        let log = self.log.clone();
        let modes = self.mouse_modes;
        let agent = self.agent.then(|| self.guest_clipboard.clone());
        let late = self.agent_connects_later;
        let main_log = log.clone();
        thread::spawn(move || {
            let _ = serve_main(main_s, modes, agent, late, &main_log);
        });
        let (w, h, bg) = (self.width, self.height, self.background);
        let gl = self.gl_scanout.then_some(self.gl_tiled);
        let disp_log = log.clone();
        let delay = self.display_delay;
        thread::spawn(move || {
            let _ = serve_display(disp_s, w, h, bg, gl, delay, &disp_log);
        });
        thread::spawn(move || {
            let _ = serve_inputs(in_s, &log);
        });
        let cursor = self.cursor;
        thread::spawn(move || {
            if accept(&cur_s).is_err() {
                return;
            }
            if let Some(((x, y), moves)) = cursor {
                let _ = serve_cursor(&cur_s, x, y, &moves);
            }
            // Then stay quiet until the client hangs up.
            let mut sink = [0u8; 64];
            let mut s = &cur_s;
            while matches!(s.read(&mut sink), Ok(n) if n > 0) {}
        });
        let sound = self.sound;
        thread::spawn(move || {
            if accept(&play_s).is_err() {
                return;
            }
            if let Some(pcm) = sound {
                let _ = serve_playback(&play_s, &pcm);
            }
            let mut sink = [0u8; 64];
            let mut s = &play_s;
            while matches!(s.read(&mut sink), Ok(n) if n > 0) {}
        });
        Sockets {
            main: main_c,
            display: disp_c,
            inputs: in_c,
            cursor: Some(cur_c),
            playback: Some(play_c),
        }
    }
}

fn serve_cursor(s: &Socket, x: i16, y: i16, moves: &Moves) -> std::io::Result<()> {
    let init = CursorInit {
        head: CursorInitHead {
            x,
            y,
            trail_length: 0,
            trail_frequency: 0,
            visible: 1,
        },
        cursor: SpiceCursor {
            flags: 0,
            header: Some(CursorHeader {
                unique_id: 1,
                cursor_type: cursor_type::ALPHA,
                width: 4,
                height: 4,
                hot_spot_x: 0,
                hot_spot_y: 0,
            }),
            data: [255u8; 4 * 4 * 4].to_vec(),
        },
    };
    let mut body = Vec::new();
    init.write(&mut body);
    send(s, cursor_server::INIT, &body)?;
    while let Ok((x, y)) = moves.recv() {
        let mut body = Vec::new();
        CursorMove { x, y }.write(&mut body);
        send(s, cursor_server::MOVE, &body)?;
    }
    Ok(())
}

fn serve_playback(s: &Socket, pcm: &[i16]) -> std::io::Result<()> {
    let mut body = Vec::new();
    PlaybackMode {
        time: 0,
        mode: audio_data_mode::RAW,
    }
    .write(&mut body);
    send(s, playback_server::MODE, &body)?;
    body.clear();
    PlaybackVolume {
        volumes: vec![u16::MAX / 2, u16::MAX / 2],
    }
    .write(&mut body);
    send(s, playback_server::VOLUME, &body)?;
    body.clear();
    PlaybackStart {
        channels: 2,
        format: audio_fmt::S16,
        frequency: 48_000,
        time: 0,
    }
    .write(&mut body);
    send(s, playback_server::START, &body)?;
    // QEMU sends 10 ms of sound a packet.
    for chunk in pcm.chunks(960) {
        let mut body = 0u32.to_le_bytes().to_vec();
        for v in chunk {
            body.extend_from_slice(&v.to_le_bytes());
        }
        send(s, playback_server::DATA, &body)?;
    }
    send(s, playback_server::STOP, &[])
}

fn key() -> &'static Vec<u8> {
    static KEY: OnceLock<Vec<u8>> = OnceLock::new();
    KEY.get_or_init(|| generate_ticket_keypair().expect("RSA key").1)
}

/// Server side of the link handshake.
fn accept(s: &Socket) -> std::io::Result<()> {
    let mut s = s;
    let mut header = [0u8; 16];
    s.read_exact(&mut header)?;
    let size = u32::from_le_bytes(header[12..16].try_into().expect("4 bytes")) as usize;
    let mut body = vec![0u8; size];
    s.read_exact(&mut body)?;
    let reply = SpiceLinkReply {
        error: SpiceError::Ok,
        pub_key: key().clone(),
        common_caps: vec![capabilities::DEFAULT_COMMON],
        channel_caps: vec![0],
    };
    s.write_all(&reply.serialize().expect("link reply"))?;
    let mut ticket = [0u8; 4 + 128];
    s.read_exact(&mut ticket)?;
    s.write_all(&0u32.to_le_bytes())
}

fn read_msg(s: &Socket) -> std::io::Result<(u16, Vec<u8>)> {
    let mut s = s;
    let mut h = [0u8; 6];
    s.read_exact(&mut h)?;
    let kind = u16::from_le_bytes([h[0], h[1]]);
    let size = u32::from_le_bytes(h[2..6].try_into().expect("4 bytes")) as usize;
    let mut body = vec![0u8; size];
    s.read_exact(&mut body)?;
    Ok((kind, body))
}

fn send(s: &Socket, kind: u16, body: &[u8]) -> std::io::Result<()> {
    let mut s = s;
    s.write_all(&make_message(kind, body))
}

/// Sends one agent message to the client, in one chunk.
fn to_client(s: &Socket, kind: u32, body: &[u8]) -> std::io::Result<()> {
    let mut msg = Vec::new();
    msg.extend_from_slice(&1u32.to_le_bytes());
    msg.extend_from_slice(&kind.to_le_bytes());
    msg.extend_from_slice(&0u64.to_le_bytes());
    msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
    msg.extend_from_slice(body);
    send(s, main_server::AGENT_DATA, &msg)
}

/// `agent`: `None` without one, else what the guest copies.
fn serve_main(
    s: Socket,
    modes: u32,
    agent: Option<Option<String>>,
    late: bool,
    log: &Mutex<Vec<Input>>,
) -> std::io::Result<()> {
    use shakenfist_spice_protocol::constants::vd_agent as va;
    let guest_copy = agent.clone().flatten();
    let agent = agent.is_some();
    // Client agent data arrives in chunks; whole messages are cut from this.
    let mut pending: Vec<u8> = Vec::new();
    accept(&s)?;
    // Ack every two messages, like a real server asks for.
    let mut set_ack = 1u32.to_le_bytes().to_vec();
    set_ack.extend_from_slice(&2u32.to_le_bytes());
    send(&s, 3, &set_ack)?;
    let mut init = Vec::new();
    MainInit {
        session_id: 42,
        display_channels_hint: 1,
        supported_mouse_modes: if late { 1 } else { modes },
        current_mouse_mode: 1,
        agent_connected: u32::from(agent && !late),
        agent_tokens: if agent && !late { 10 } else { 0 },
        multi_media_time: 0,
        ram_hint: 0,
    }
    .write(&mut init);
    send(&s, main_server::INIT, &init)?;
    if late {
        // The agent comes up: tokens for it, and client mode on offer.
        send(
            &s,
            main_server::AGENT_CONNECTED_TOKENS,
            &10u32.to_le_bytes(),
        )?;
        let mut m = (modes as u16).to_le_bytes().to_vec();
        m.extend_from_slice(&1u16.to_le_bytes());
        send(&s, main_server::MOUSE_MODE, &m)?;
    }
    loop {
        let (kind, body) = read_msg(&s)?;
        if kind == main_client::MOUSE_MODE_REQUEST && body.len() >= 4 {
            let mode = u32::from_le_bytes(body[..4].try_into().expect("4 bytes"));
            log.lock().expect("log").push(Input::MouseModeRequest(mode));
            let mut m = (modes as u16).to_le_bytes().to_vec();
            m.extend_from_slice(&(mode as u16).to_le_bytes());
            send(&s, main_server::MOUSE_MODE, &m)?;
        }
        if kind == main_client::AGENT_START {
            log.lock().expect("log").push(Input::AgentStart);
            // The agent says what it can do, and copies if asked to.
            let mut caps = 0u32.to_le_bytes().to_vec();
            caps.extend_from_slice(&(1u32 << va::VD_AGENT_CAP_CLIPBOARD_BY_DEMAND).to_le_bytes());
            to_client(&s, va::VD_AGENT_ANNOUNCE_CAPABILITIES, &caps)?;
            if guest_copy.is_some() {
                to_client(
                    &s,
                    va::VD_AGENT_CLIPBOARD_GRAB,
                    &va::VD_AGENT_CLIPBOARD_UTF8_TEXT.to_le_bytes(),
                )?;
            }
        }
        if kind == main_client::AGENT_DATA {
            pending.extend_from_slice(&body);
        }
        while pending.len() >= 20 {
            let size = u32::from_le_bytes(pending[16..20].try_into().expect("4")) as usize;
            if pending.len() < 20 + size {
                break;
            }
            let msg: Vec<u8> = pending.drain(..20 + size).collect();
            let kind = u32::from_le_bytes(msg[4..8].try_into().expect("4"));
            let data = &msg[20..];
            let d32 = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().expect("4"));
            match kind {
                va::VD_AGENT_ANNOUNCE_CAPABILITIES => {
                    log.lock().expect("log").push(Input::AgentCaps)
                }
                va::VD_AGENT_CLIPBOARD_GRAB => {
                    // The client has text: ask for it.
                    to_client(
                        &s,
                        va::VD_AGENT_CLIPBOARD_REQUEST,
                        &va::VD_AGENT_CLIPBOARD_UTF8_TEXT.to_le_bytes(),
                    )?;
                }
                va::VD_AGENT_CLIPBOARD_REQUEST => {
                    if let Some(text) = &guest_copy {
                        let mut b = va::VD_AGENT_CLIPBOARD_UTF8_TEXT.to_le_bytes().to_vec();
                        b.extend_from_slice(text.as_bytes());
                        to_client(&s, va::VD_AGENT_CLIPBOARD, &b)?;
                    }
                }
                va::VD_AGENT_CLIPBOARD => {
                    let text = String::from_utf8_lossy(&data[4..]).into_owned();
                    log.lock().expect("log").push(Input::AgentClipboard(text));
                }
                va::VD_AGENT_MONITORS_CONFIG => {
                    let n = d32(0) as usize;
                    let monitors = (0..n)
                        .map(|m| {
                            let o = 8 + m * 20;
                            (d32(o + 4), d32(o), d32(o + 12) as i32, d32(o + 16) as i32)
                        })
                        .collect();
                    log.lock()
                        .expect("log")
                        .push(Input::AgentMonitors(monitors));
                }
                _ => {}
            }
        }
    }
}

fn base(x: i32, y: i32, w: i32, h: i32) -> DrawBase {
    DrawBase {
        surface_id: 0,
        bbox: Rect {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        clip: Clip::none(),
    }
}

fn serve_display(
    s: Socket,
    w: u32,
    h: u32,
    bg: u32,
    gl: Option<bool>,
    delay: std::time::Duration,
    log: &Mutex<Vec<Input>>,
) -> std::io::Result<()> {
    accept(&s)?;
    thread::sleep(delay);
    let mut surface = Vec::new();
    SurfaceCreate {
        surface_id: 0,
        width: w,
        height: h,
        format: 32,
        flags: 1,
    }
    .write(&mut surface);
    send(&s, display_server::SURFACE_CREATE, &surface)?;
    // DRAW_FILL: base, solid brush, OP_PUT, no mask.
    let mut fill = Vec::new();
    base(0, 0, w as i32, h as i32).write(&mut fill);
    fill.push(1);
    fill.extend_from_slice(&bg.to_le_bytes());
    fill.extend_from_slice(&8u16.to_le_bytes());
    fill.extend_from_slice(&[0u8; 13]);
    send(&s, display_server::DRAW_FILL, &fill)?;
    // A 2x2 bottom-up bitmap: the first row in memory is the bottom one.
    let pixels: Vec<u8> = [
        [255, 0, 0, 0],     // blue
        [255, 255, 255, 0], // white
        [0, 0, 255, 0],     // red
        [0, 255, 0, 0],     // green
    ]
    .concat();
    let image = SpiceImage {
        descriptor: ImageDescriptor {
            image_id: 7,
            image_type: 0,
            flags: 0,
            width: 2,
            height: 2,
        },
        payload: ImagePayload::Bitmap(BitmapPayload {
            header: BitmapHeader {
                format: bitmap_fmt::BIT32,
                flags: 0,
                x: 2,
                y: 2,
                stride: 8,
                palette: BitmapPalette::None,
            },
            data: pixels,
        }),
    };
    let b = base(1, 1, 2, 2);
    let copy = DrawCopyBuilder::new(
        &b,
        &image,
        Rect {
            left: 0,
            top: 0,
            right: 2,
            bottom: 2,
        },
    )
    .build();
    send(&s, display_server::DRAW_COPY, &copy)?;
    if let Some(tiled) = gl {
        send_gl_scanout(&s, w, h, tiled)?;
    }
    // Keep reading (init, preferences, acks) until the client hangs up.
    loop {
        let (kind, _) = read_msg(&s)?;
        if kind == display_client::GL_DRAW_DONE {
            log.lock().expect("input log").push(Input::GlDrawDone);
        }
    }
}

/// GL_SCANOUT_UNIX with a buffer the size of the screen, then one GL_DRAW
/// of all of it. (memfd stands in for a dmabuf; both are Linux only.)
#[cfg(target_os = "linux")]
fn send_gl_scanout(s: &Socket, w: u32, h: u32, tiled: bool) -> std::io::Result<()> {
    use std::os::fd::{AsFd, FromRawFd, OwnedFd};
    // SAFETY: a fresh memfd that this function owns.
    let fd = unsafe {
        let fd = libc::memfd_create(c"vo-fake-dmabuf".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd)
    };
    // Blue = x, green = y, red = 0x80, top row first (XR24 is B, G, R, X
    // in memory).
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            pixels.extend_from_slice(&[x as u8, y as u8, 0x80, 0]);
        }
    }
    if tiled {
        pixels.resize(pixels.len() + 4096, 0);
    }
    std::io::Write::write_all(&mut std::fs::File::from(fd.try_clone()?), &pixels)?;
    let mut body = Vec::new();
    // width, height, stride, DRM fourcc XR24, flags: none, so the first
    // row is the top one (as spice-gtk reads it).
    for v in [w, h, w * 4, 0x3432_5258, 0] {
        body.extend_from_slice(&v.to_le_bytes());
    }
    // As spice-server does: the message, then the buffer on its own with
    // one filler byte (spice-gtk reads it back with a 1-byte recvmsg).
    send(s, display_server::GL_SCANOUT_UNIX, &body)?;
    crate::wire::send_with_fds(s, b"@", &[fd.as_fd()])?;
    let mut draw = Vec::new();
    for v in [0, 0, w, h] {
        draw.extend_from_slice(&v.to_le_bytes());
    }
    send(s, display_server::GL_DRAW, &draw)
}

#[cfg(not(target_os = "linux"))]
fn send_gl_scanout(_: &Socket, _: u32, _: u32, _: bool) -> std::io::Result<()> {
    Ok(())
}

fn serve_inputs(s: Socket, log: &Mutex<Vec<Input>>) -> std::io::Result<()> {
    accept(&s)?;
    loop {
        let (kind, b) = read_msg(&s)?;
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().expect("4 bytes"));
        let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let ev = match kind {
            inputs_client::KEY_DOWN => Input::KeyDown(u32_at(0)),
            inputs_client::KEY_UP => Input::KeyUp(u32_at(0)),
            inputs_client::MOUSE_POSITION => Input::Position {
                x: u32_at(0),
                y: u32_at(4),
                buttons: u16_at(8),
            },
            inputs_client::MOUSE_MOTION => Input::Motion {
                dx: u32_at(0) as i32,
                dy: u32_at(4) as i32,
            },
            inputs_client::MOUSE_PRESS => Input::Press {
                button: b[0],
                buttons: u16_at(1),
            },
            inputs_client::MOUSE_RELEASE => Input::Release {
                button: b[0],
                buttons: u16_at(1),
            },
            _ => continue,
        };
        log.lock().expect("log").push(ev);
    }
}
