//! A probe of SPICE OpenGL scanout: links a display channel that says it
//! takes GPU buffers and reports what the server hands over (the buffer's
//! size, pixel format and layout, and which driver made it), so we can tell
//! whether the host's Vulkan could show it without copying.
//!
//! Run from the app as `virt-oxide --probe-gl <vm>`.

use std::time::{Duration, Instant};

use shakenfist_spice_protocol::constants::{
    ChannelType, capabilities, display_client, display_server, image_compression, main_client,
    main_server,
};
use shakenfist_spice_protocol::messages::{MainInit, WireType};

use crate::display::Display;
use crate::wire::Channel;
use crate::{Error, Sockets};

/// SPICE_DISPLAY_CAP_GL_SCANOUT (spice-protocol's `protocol.h`).
pub const CAP_GL_SCANOUT: u32 = 1 << 7;
/// The bit after CODEC_H265, which newer spice-protocol may use for
/// multi-plane GL scanout (GL_SCANOUT2_UNIX, with a modifier). A guess:
/// the probe only offers it when asked.
pub const CAP_MULTI_PLANE_GUESS: u32 = 1 << 15;

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// How long to watch.
    pub duration: Duration,
    /// Also offer [`CAP_MULTI_PLANE_GUESS`].
    pub multi_plane: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            duration: Duration::from_secs(10),
            multi_plane: false,
        }
    }
}

/// Watches the display for `options.duration` and returns what it saw,
/// one line each.
pub fn probe(sockets: Sockets, options: Options) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let mut main = Channel::link(sockets.main, 0, ChannelType::Main, 0, 0)?;
    let init = loop {
        let (kind, body) = main.next()?;
        if kind == main_server::INIT {
            break MainInit::decode(&body).map_err(|e| Error::Protocol(e.to_string()))?;
        }
    };
    main.send(main_client::ATTACH_CHANNELS, &[])?;
    // Keep the main channel answered while we watch.
    std::thread::spawn(move || while main.next().is_ok() {});

    let mut caps = capabilities::DISPLAY_SIZED_STREAM
        | capabilities::DISPLAY_MONITORS_CONFIG
        | capabilities::DISPLAY_PREF_COMPRESSION
        | CAP_GL_SCANOUT;
    if options.multi_plane {
        caps |= CAP_MULTI_PLANE_GUESS;
    }
    out.push(format!("display caps offered: {caps:#x}"));
    let mut ch = Channel::link(
        sockets.display,
        init.session_id,
        ChannelType::Display,
        0,
        caps,
    )?;
    Display::greet(&ch, image_compression::OFF)?;
    ch.set_read_timeout(Some(Duration::from_millis(250)));

    let end = Instant::now() + options.duration;
    let mut draws = 0u32;
    let mut other: std::collections::BTreeMap<u16, u32> = Default::default();
    while Instant::now() < end {
        let (kind, body) = match ch.next() {
            Ok(m) => m,
            Err(Error::TimedOut) => continue,
            Err(e) => {
                out.push(format!("display channel ended: {e}"));
                break;
            }
        };
        match kind {
            display_server::GL_SCANOUT_UNIX | display_server::GL_SCANOUT2_UNIX => {
                let name = if kind == display_server::GL_SCANOUT_UNIX {
                    "GL_SCANOUT_UNIX"
                } else {
                    "GL_SCANOUT2_UNIX"
                };
                out.push(format!("{name}: {} bytes: {}", body.len(), hex(&body)));
                if kind == display_server::GL_SCANOUT_UNIX && body.len() >= 20 {
                    let u = |i: usize| u32::from_le_bytes(body[i..i + 4].try_into().expect("4"));
                    out.push(format!(
                        "  {}x{}, stride {}, format {} ({:#010x}), flags {:#x}{}",
                        u(0),
                        u(4),
                        u(8),
                        fourcc(u(12)),
                        u(12),
                        u(16),
                        if u(16) & 1 != 0 { " (y0 top)" } else { "" }
                    ));
                    out.push(
                        "  no modifier in this message: the buffer's memory layout is unknown"
                            .into(),
                    );
                }
                // Each buffer comes after the message, on its own with a
                // filler byte (none when no pixel format is named).
                let (fourcc, planes) = if kind == display_server::GL_SCANOUT_UNIX {
                    (crate::gl::Layout::fourcc_of(&body), 1)
                } else {
                    let f = body
                        .get(8..12)
                        .map_or(0, |b| u32::from_le_bytes(b.try_into().expect("4")));
                    (f, body.get(16).copied().unwrap_or(1).clamp(1, 4))
                };
                let mut fds = 0;
                for _ in 0..if fourcc == 0 { 0 } else { planes } {
                    if let Some(fd) = ch.read_passed_fd()? {
                        fds += 1;
                        out.push(format!("  buffer: {}", describe_fd(&fd)));
                    }
                }
                if fds == 0 {
                    out.push("  no buffer was passed with it".into());
                }
            }
            display_server::GL_DRAW => {
                draws += 1;
                if draws <= 3 {
                    out.push(format!("GL_DRAW {}", hex(&body)));
                }
                ch.send(display_client::GL_DRAW_DONE, &[])?;
            }
            k => *other.entry(k).or_default() += 1,
        }
    }
    out.push(format!("GL_DRAW messages: {draws}"));
    if !other.is_empty() {
        out.push(format!("other display messages (type: count): {other:?}"));
    }
    if !out.iter().any(|l| l.starts_with("GL_SCANOUT")) {
        out.push(
            "no GL scanout arrived: the VM's SPICE display may not have OpenGL on, \
             or the guest hasn't drawn with it yet"
                .into(),
        );
    }
    Ok(out)
}

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A DRM fourcc as its four letters.
pub fn fourcc(v: u32) -> String {
    v.to_le_bytes()
        .iter()
        .map(|&c| if c.is_ascii_graphic() { c as char } else { '?' })
        .collect()
}

/// What the kernel says about a passed descriptor: what it is, its size,
/// and for a dmabuf the driver that exported it.
#[cfg(target_os = "linux")]
fn describe_fd(fd: &crate::wire::Fd) -> String {
    use std::os::fd::AsRawFd;
    let n = fd.as_raw_fd();
    let target = std::fs::read_link(format!("/proc/self/fd/{n}"))
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{n}")).unwrap_or_default();
    let field = |k: &str| {
        info.lines()
            .find_map(|l| l.strip_prefix(k))
            .map(|v| v.trim().to_owned())
    };
    let size = std::fs::File::from(fd.try_clone().expect("dup"))
        .metadata()
        .map(|m| m.len())
        .unwrap_or(0);
    let mut s = format!("{target}, {size} bytes");
    if let Some(e) = field("exp_name:") {
        s += &format!(", exported by {e}");
    }
    s
}

#[cfg(not(target_os = "linux"))]
fn describe_fd(_: &crate::wire::Fd) -> String {
    "passed".into()
}
