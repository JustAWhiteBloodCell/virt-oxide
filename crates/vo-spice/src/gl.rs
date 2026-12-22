//! SPICE OpenGL scanout, shown by copying. With OpenGL on, SPICE hands the
//! client the guest's GPU buffer (a dmabuf) and says which parts were drawn;
//! the console reads those parts back (through the GPU that made the
//! buffer, see [`crate::egl`], or straight from memory when the buffer is
//! laid out row by row) into its picture, so it shows the guest like any
//! other display. Drawing straight from the GPU (no copy) is still to come.
//!
//! Buffers are only passed on Linux; elsewhere nothing here is reached.
#![cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, unused_variables, clippy::needless_return)
)]

use crate::surface::{Area, Surface};

/// DRM fourccs: B, G, R, X/A in memory.
const XR24: u32 = u32::from_le_bytes(*b"XR24");
const AR24: u32 = u32::from_le_bytes(*b"AR24");
/// R, G, B, X/A in memory.
const XB24: u32 = u32::from_le_bytes(*b"XB24");
const AB24: u32 = u32::from_le_bytes(*b"AB24");
/// SPICE_GL_SCANOUT_FLAGS_Y0TOP.
const Y0_TOP: u32 = 1;

/// What a GL_SCANOUT_UNIX message says about the buffer passed with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub fourcc: u32,
    /// The buffer's first row is the bottom of the picture. That is what
    /// SPICE's Y0TOP flag means in practice: spice-gtk, the reference
    /// viewer, draws a flagged buffer's first row at the bottom (GL's
    /// origin) and flips an unflagged one, and reading it the other way
    /// turned Will's guest upside down.
    pub bottom_row_first: bool,
}

impl Layout {
    /// The pixel format a scanout message names; 0 means no buffer follows.
    pub fn fourcc_of(body: &[u8]) -> u32 {
        body.get(12..16)
            .map_or(0, |b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    pub fn decode(body: &[u8]) -> Option<Self> {
        let u = |i: usize| Some(u32::from_le_bytes(body.get(i..i + 4)?.try_into().ok()?));
        let l = Self {
            width: u(0)?,
            height: u(4)?,
            stride: u(8)?,
            fourcc: u(12)?,
            bottom_row_first: u(16)? & Y0_TOP != 0,
        };
        let sane = (1..=16384).contains(&l.width)
            && (1..=16384).contains(&l.height)
            && l.stride >= l.width * 4;
        sane.then_some(l)
    }

    fn swap_red_blue(&self) -> Option<bool> {
        match self.fourcc {
            XR24 | AR24 => Some(false),
            XB24 | AB24 => Some(true),
            _ => None,
        }
    }
}

/// A GL_DRAW message: the part of the buffer the guest drew.
pub fn decode_draw(body: &[u8]) -> Option<Area> {
    let u = |i: usize| Some(u32::from_le_bytes(body.get(i..i + 4)?.try_into().ok()?) as i32);
    Some(Area::new(u(0)?, u(4)?, u(8)?, u(12)?))
}

/// The GPU that reads buffers back, opened when the first one arrives.
pub struct Gpu {
    node: Option<String>,
    #[cfg(target_os = "linux")]
    egl: Option<Result<crate::egl::Egl, String>>,
}

impl Gpu {
    /// Reads through the GPU with render node `node`, or the first one.
    pub fn new(node: Option<String>) -> Self {
        Self {
            node,
            #[cfg(target_os = "linux")]
            egl: None,
        }
    }

    #[cfg(target_os = "linux")]
    fn egl(&mut self) -> Result<&mut crate::egl::Egl, String> {
        let node = self.node.clone();
        let egl = self.egl.get_or_insert_with(|| {
            let e = crate::egl::Egl::open(node.as_deref());
            if let Ok(e) = &e {
                log::info!("SPICE OpenGL buffers are read through {}", e.node);
            }
            e
        });
        egl.as_mut().map_err(|e| e.clone())
    }
}

/// The scanout buffer, ready to read.
pub struct Scanout {
    pub layout: Layout,
    #[cfg(target_os = "linux")]
    source: Source,
}

#[cfg(target_os = "linux")]
enum Source {
    /// Imported into the GPU that made it.
    Gpu,
    /// Mapped: only right for a buffer laid out row by row.
    Mapped(Map),
}

impl std::fmt::Debug for Scanout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scanout")
            .field("layout", &self.layout)
            .finish()
    }
}

impl Scanout {
    /// Gets `fd`, as `layout` describes it, ready to read: through the GPU
    /// if it will take it, else mapped if it is laid out row by row.
    #[cfg(target_os = "linux")]
    pub fn new(layout: Layout, fd: crate::wire::Fd, gpu: &mut Gpu) -> Result<Self, String> {
        use std::os::fd::AsFd;
        if layout.swap_red_blue().is_none() {
            return Err(format!(
                "the GPU buffer's pixel format ({}) isn't one the console reads",
                crate::gl_probe::fourcc(layout.fourcc)
            ));
        }
        let through_gpu = gpu.egl().and_then(|egl| {
            egl.import(&crate::egl::Buffer {
                fd: fd.as_fd(),
                width: layout.width,
                height: layout.height,
                stride: layout.stride,
                fourcc: layout.fourcc,
            })
        });
        let why_not = match through_gpu {
            Ok(()) => {
                return Ok(Self {
                    layout,
                    source: Source::Gpu,
                });
            }
            Err(e) => e,
        };
        // Row by row, the buffer is exactly stride x height; a tiled one
        // is padded out (Will's 1280x800 AMD buffer: 4,620,288 bytes, not
        // 4,096,000).
        let len = layout.stride as usize * layout.height as usize;
        let size = std::fs::File::from(fd.try_clone().map_err(|e| e.to_string())?)
            .metadata()
            .map(|m| m.len() as usize)
            .unwrap_or(0);
        // A dmabuf's size isn't in its metadata: ask where it ends.
        let size = if size == 0 { seek_end(&fd) } else { size };
        if size != len {
            return Err(format!(
                "{why_not}; and the buffer isn't laid out row by row ({size} bytes for \
                 {}x{}), so it can't be read from memory",
                layout.width, layout.height
            ));
        }
        log::info!("SPICE OpenGL buffer read from memory ({why_not})");
        Ok(Self {
            layout,
            source: Source::Mapped(Map::new(fd, len)?),
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn new(_: Layout, _: crate::wire::Fd, _: &mut Gpu) -> Result<Self, String> {
        Err("GPU buffers are only passed on Linux".into())
    }

    /// Copies `area` of the buffer into `surface` (the same size), and
    /// marks it changed.
    pub fn copy_into(
        &self,
        surface: &mut Surface,
        area: Area,
        gpu: &mut Gpu,
    ) -> Result<(), String> {
        let l = self.layout;
        if (surface.width, surface.height) != (l.width, l.height) {
            return Ok(());
        }
        let a = area.intersect(&Area::new(0, 0, l.width as i32, l.height as i32));
        if a.is_empty() {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        {
            // Rows of the buffer, in memory order, that hold the area: the
            // same rows on screen, or counted up from the bottom.
            let first = if l.bottom_row_first {
                l.height as i32 - a.y - a.h
            } else {
                a.y
            };
            let (x, w) = (a.x as usize, a.w as usize);
            let row = w * 4;
            let mut put = |i: usize, from: &[u8], swap: bool| {
                let y = if l.bottom_row_first {
                    (a.y + a.h) as usize - 1 - i
                } else {
                    a.y as usize + i
                };
                let d = (y * l.width as usize + x) * 4;
                let to = &mut surface.bgra[d..d + row];
                to.copy_from_slice(from);
                for p in to.as_chunks_mut::<4>().0 {
                    if swap {
                        p.swap(0, 2);
                    }
                    p[3] = 255;
                }
            };
            match &self.source {
                Source::Gpu => {
                    let mut rgba = vec![0u8; row * a.h as usize];
                    gpu.egl()?.read(a.x, first, a.w, a.h, &mut rgba)?;
                    for (i, from) in rgba.chunks_exact(row).enumerate() {
                        put(i, from, true);
                    }
                }
                Source::Mapped(map) => {
                    let swap = l.swap_red_blue().unwrap_or(false);
                    let src = map.begin_read();
                    for i in 0..a.h as usize {
                        let s = (first as usize + i) * l.stride as usize + x * 4;
                        put(i, &src[s..s + row], swap);
                    }
                    map.end_read();
                }
            }
            surface
                .damage
                .mark(a.x.into(), a.y.into(), a.w.into(), a.h.into());
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn seek_end(fd: &crate::wire::Fd) -> usize {
    use std::os::fd::AsRawFd;
    // SAFETY: a dmabuf reports its size this way; the offset isn't used.
    let end = unsafe { libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_END) };
    end.max(0) as usize
}

/// A read-only mapping of a dmabuf (or a memfd standing in for one).
#[cfg(target_os = "linux")]
struct Map {
    fd: crate::wire::Fd,
    ptr: *const u8,
    len: usize,
}

// SAFETY: the mapping is read-only and owned by this value alone.
#[cfg(target_os = "linux")]
unsafe impl Send for Map {}

#[cfg(target_os = "linux")]
const DMA_BUF_IOCTL_SYNC: libc::c_ulong = 0x4008_6200;
#[cfg(target_os = "linux")]
const DMA_BUF_SYNC_READ: u64 = 1;
#[cfg(target_os = "linux")]
const DMA_BUF_SYNC_END: u64 = 4;

#[cfg(target_os = "linux")]
impl Map {
    fn new(fd: crate::wire::Fd, len: usize) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        // SAFETY: maps `len` bytes of a descriptor we own, read-only.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(format!(
                "the GPU buffer couldn't be mapped: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self {
            fd,
            ptr: ptr as *const u8,
            len,
        })
    }

    fn sync(&self, flags: u64) {
        use std::os::fd::AsRawFd;
        // SAFETY: DMA_BUF_IOCTL_SYNC takes a pointer to a u64 of flags. On
        // a memfd it fails harmlessly.
        unsafe {
            libc::ioctl(self.fd.as_raw_fd(), DMA_BUF_IOCTL_SYNC, &flags);
        }
    }

    /// The mapped bytes, with the GPU's writes made visible.
    fn begin_read(&self) -> &[u8] {
        self.sync(DMA_BUF_SYNC_READ);
        // SAFETY: `ptr` maps `len` readable bytes until drop.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn end_read(&self) {
        self.sync(DMA_BUF_SYNC_READ | DMA_BUF_SYNC_END);
    }
}

#[cfg(target_os = "linux")]
impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: unmaps what `new` mapped.
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
    }
}
