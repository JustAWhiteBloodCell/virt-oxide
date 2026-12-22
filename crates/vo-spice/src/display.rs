//! The display channel: surfaces, draw commands, images and video streams.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use shakenfist_spice_compression::{
    GlzDictionary, JpegDecoder, JpegDecoderRsDecoder, decompress_glz, decompress_lz,
    decompress_spice_lz4, quic_decode,
    video::{VideoDecoder, for_stream},
};
use shakenfist_spice_protocol::constants::{
    IMAGE_FLAGS_CACHE_ME, IMAGE_FLAGS_CACHE_REPLACE_ME, ImageType, bitmap_flags, bitmap_fmt,
    clip_type, display_client, display_server, stream_flags,
};
use shakenfist_spice_protocol::messages::WireType;
use shakenfist_spice_protocol::messages::{
    BitmapPayload, Clip, DisplayInit, DrawBase, DrawCopy, ImagePayload, PreferredCompression, Rect,
    SpiceAlphaBlend, SpiceBrush, SpiceFill, SpiceImage, SpiceOpaque, SpicePoint, SpiceTransparent,
    StreamCreate, StreamDataRef, StreamDataSizedRef, SurfaceCreate, SurfaceDestroy,
};
use shakenfist_spice_protocol::reader::BoundedReader;

use crate::Error;
use crate::surface::{Area, Blend, Image, Surface};
use crate::wire::Channel;

const SURFACE_PRIMARY: u32 = 1;
const ALPHA_SRC_HAS_ALPHA: u16 = 2;

/// What a display message did to the primary surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Nothing visible.
    None,
    /// New primary surface of this size (also the first one).
    Resized(u32, u32),
    /// Pixels changed.
    Drawn,
}

struct Stream {
    surface: u32,
    top_down: bool,
    dest: Area,
    clip: Vec<Area>,
    decoder: Option<Box<dyn VideoDecoder>>,
}

/// Display state, separate from the socket so tests can feed it messages.
pub struct Display {
    surfaces: HashMap<u32, Surface>,
    primary: Option<u32>,
    cache: HashMap<u64, Arc<Image>>,
    glz: GlzDictionary,
    streams: HashMap<u32, Stream>,
    jpeg: Arc<dyn JpegDecoder>,
    /// SPICE OpenGL's buffer, while the guest draws with it.
    gl: Option<crate::gl::Scanout>,
    /// The last scanout's size, format and orientation, as logged.
    gl_shape: Option<(u32, u32, u32, bool)>,
    /// Reads GPU buffers back through the GPU that made them.
    gpu: crate::gl::Gpu,
    runtime: tokio::runtime::Runtime,
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

impl Display {
    pub fn new() -> Self {
        Self {
            surfaces: HashMap::new(),
            primary: None,
            cache: HashMap::new(),
            glz: GlzDictionary::new(),
            streams: HashMap::new(),
            jpeg: Arc::new(JpegDecoderRsDecoder::new()),
            gl: None,
            gl_shape: None,
            gpu: crate::gl::Gpu::new(None),
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .expect("a current-thread runtime"),
        }
    }

    /// The first messages a display channel sends: our cache sizes, and
    /// the image compression we'd like.
    pub fn greet(channel: &Channel, compression: u8) -> Result<(), Error> {
        let mut init = Vec::new();
        DisplayInit {
            cache_id: 1,
            cache_size: 32 << 20,
            glz_dict_id: 1,
            glz_dict_window: 8 << 20,
        }
        .write(&mut init);
        channel.send(display_client::INIT, &init)?;
        let mut pref = Vec::new();
        PreferredCompression {
            image_compression: compression,
        }
        .write(&mut pref);
        channel.send(display_client::PREFERRED_COMPRESSION, &pref)
    }

    pub fn primary(&self) -> Option<&Surface> {
        self.surfaces.get(&self.primary?)
    }

    pub fn primary_mut(&mut self) -> Option<&mut Surface> {
        self.surfaces.get_mut(&self.primary?)
    }

    /// GPU buffers are read through `node` (`/dev/dri/renderD128`), the
    /// render node the VM draws on; without one, the first GPU EGL lists.
    pub fn with_render_node(mut self, node: Option<String>) -> Self {
        self.gpu = crate::gl::Gpu::new(node);
        self
    }

    /// GL_SCANOUT_UNIX: the guest now draws into the GPU buffer `fd`.
    /// The primary surface takes its size; GL_DRAWs copy into it. A buffer
    /// that can't be shown is an error: the console would show nothing.
    pub fn gl_scanout(
        &mut self,
        body: &[u8],
        fd: Option<crate::wire::Fd>,
    ) -> Result<Change, Error> {
        self.gl = None;
        let Some(layout) = crate::gl::Layout::decode(body) else {
            // No buffer (the guest stopped using OpenGL): 2D drawing goes on.
            return Ok(Change::None);
        };
        let fd = fd.ok_or_else(|| Error::OpenGl("SPICE passed no GPU buffer".into()))?;
        // A guest sends a new scanout for nearly every frame: say only
        // when what it looks like changes.
        let shape = (
            layout.width,
            layout.height,
            layout.fourcc,
            layout.bottom_row_first,
        );
        if self.gl_shape != Some(shape) {
            self.gl_shape = Some(shape);
            log::info!(
                "SPICE OpenGL scanout: {}x{}, stride {}, {}{}",
                layout.width,
                layout.height,
                layout.stride,
                crate::gl_probe::fourcc(layout.fourcc),
                if layout.bottom_row_first {
                    ", bottom row first"
                } else {
                    ""
                }
            );
        }
        self.gl = Some(crate::gl::Scanout::new(layout, fd, &mut self.gpu).map_err(Error::OpenGl)?);
        let size = (layout.width, layout.height);
        if self.primary().map(|p| (p.width, p.height)) == Some(size) {
            return Ok(Change::None);
        }
        let id = self.primary.unwrap_or(0);
        self.surfaces.insert(id, Surface::new(size.0, size.1));
        self.primary = Some(id);
        Ok(Change::Resized(size.0, size.1))
    }

    /// GL_DRAW: copies the part the guest drew from the GPU buffer.
    pub fn gl_draw(&mut self, body: &[u8]) -> Result<Change, Error> {
        let (Some(gl), Some(area)) = (&self.gl, crate::gl::decode_draw(body)) else {
            return Ok(Change::None);
        };
        let Some(surface) = self.primary.and_then(|id| self.surfaces.get_mut(&id)) else {
            return Ok(Change::None);
        };
        gl.copy_into(surface, area, &mut self.gpu)
            .map_err(Error::OpenGl)?;
        Ok(Change::Drawn)
    }

    /// Applies one display-channel message.
    pub fn handle(&mut self, kind: u16, body: &[u8]) -> Result<Change, Error> {
        let bad = |e: &dyn std::fmt::Display| Error::Protocol(format!("display {kind}: {e}"));
        match kind {
            display_server::SURFACE_CREATE => {
                let s = SurfaceCreate::decode(body).map_err(|e| bad(&e))?;
                if s.width == 0 || s.height == 0 || s.width > 16384 || s.height > 16384 {
                    return Err(bad(&format!("surface of {}x{}", s.width, s.height)));
                }
                self.surfaces
                    .insert(s.surface_id, Surface::new(s.width, s.height));
                if s.flags & SURFACE_PRIMARY != 0 {
                    self.primary = Some(s.surface_id);
                    return Ok(Change::Resized(s.width, s.height));
                }
                Ok(Change::None)
            }
            display_server::SURFACE_DESTROY => {
                let s = SurfaceDestroy::decode(body).map_err(|e| bad(&e))?;
                self.surfaces.remove(&s.surface_id);
                if self.primary == Some(s.surface_id) {
                    self.primary = None;
                }
                Ok(Change::None)
            }
            display_server::DRAW_FILL => {
                let (base, rest) = self.base(body)?;
                let (fill, _) = SpiceFill::read(rest).map_err(|e| bad(&e))?;
                if let SpiceBrush::Solid { color } = fill.brush {
                    self.on(&base, |s, bbox, clip| s.fill(bbox, clip, color));
                }
                Ok(self.drawn(&base))
            }
            display_server::DRAW_BLACKNESS | display_server::DRAW_WHITENESS => {
                let (base, _) = self.base(body)?;
                let color = if kind == display_server::DRAW_BLACKNESS {
                    0
                } else {
                    0xff_ffff
                };
                self.on(&base, |s, bbox, clip| s.fill(bbox, clip, color));
                Ok(self.drawn(&base))
            }
            display_server::DRAW_INVERS => {
                let (base, _) = self.base(body)?;
                self.on(&base, |s, bbox, clip| s.invert(bbox, clip));
                Ok(self.drawn(&base))
            }
            display_server::COPY_BITS => {
                let (base, rest) = self.base(body)?;
                let p = SpicePoint::decode(rest).map_err(|e| bad(&e))?;
                self.on(&base, |s, bbox, clip| s.copy_bits(bbox, clip, p.x, p.y));
                Ok(self.drawn(&base))
            }
            display_server::DRAW_COPY | display_server::DRAW_BLEND => {
                let draw = DrawCopy::decode(body).map_err(|e| bad(&e))?;
                if let Some(img) = draw.src_bitmap.as_ref().and_then(|i| self.image(i)) {
                    let src = area(&draw.src_area);
                    self.on(&draw.base, |s, bbox, clip| {
                        s.draw(bbox, clip, &img, src, Blend::Copy)
                    });
                }
                Ok(self.drawn(&draw.base))
            }
            display_server::DRAW_OPAQUE => {
                let (base, rest) = self.base(body)?;
                let (op, _) = SpiceOpaque::read(rest).map_err(|e| bad(&e))?;
                let src = Area::ltrb(
                    op.src_left as i32,
                    op.src_top as i32,
                    op.src_right as i32,
                    op.src_bottom as i32,
                );
                if let Some(img) = self.image_at(body, op.src_bitmap) {
                    self.on(&base, |s, bbox, clip| {
                        s.draw(bbox, clip, &img, src, Blend::Copy)
                    });
                }
                Ok(self.drawn(&base))
            }
            display_server::DRAW_TRANSPARENT => {
                let (base, rest) = self.base(body)?;
                let op = SpiceTransparent::read(rest).map_err(|e| bad(&e))?;
                let src = Area::ltrb(
                    op.src_left as i32,
                    op.src_top as i32,
                    op.src_right as i32,
                    op.src_bottom as i32,
                );
                if let Some(img) = self.image_at(body, op.src_bitmap) {
                    let key = op.src_color;
                    self.on(&base, |s, bbox, clip| {
                        s.draw(bbox, clip, &img, src, Blend::Transparent(key))
                    });
                }
                Ok(self.drawn(&base))
            }
            display_server::DRAW_ALPHA_BLEND => {
                let (base, rest) = self.base(body)?;
                let op = SpiceAlphaBlend::read(rest).map_err(|e| bad(&e))?;
                let src = Area::ltrb(
                    op.src_left as i32,
                    op.src_top as i32,
                    op.src_right as i32,
                    op.src_bottom as i32,
                );
                if let Some(img) = self.image_at(body, op.src_bitmap) {
                    let blend = Blend::Alpha {
                        alpha: op.alpha,
                        per_pixel: op.alpha_flags & ALPHA_SRC_HAS_ALPHA != 0,
                    };
                    self.on(&base, |s, bbox, clip| s.draw(bbox, clip, &img, src, blend));
                }
                Ok(self.drawn(&base))
            }
            display_server::STREAM_CREATE => {
                let c = StreamCreate::decode(body).map_err(|e| bad(&e))?;
                self.streams.insert(
                    c.id,
                    Stream {
                        surface: c.surface_id,
                        top_down: c.flags & stream_flags::TOP_DOWN != 0,
                        dest: area(&c.dest),
                        clip: clip_areas(&c.clip),
                        decoder: for_stream(c.codec_type, self.jpeg.clone()).ok(),
                    },
                );
                Ok(Change::None)
            }
            display_server::STREAM_DATA | display_server::STREAM_DATA_SIZED => {
                let mut r = BoundedReader::new(body);
                let (id, data, dest) = if kind == display_server::STREAM_DATA {
                    let d = StreamDataRef::read(&mut r).map_err(|e| bad(&e))?;
                    (d.base.id, d.data, None)
                } else {
                    let d = StreamDataSizedRef::read(&mut r).map_err(|e| bad(&e))?;
                    (d.base.id, d.data, Some(area(&d.dest)))
                };
                self.stream_frame(id, data, dest)
            }
            display_server::STREAM_CLIP => {
                let mut r = BoundedReader::new(body);
                let id = r.read_u32().map_err(|e| bad(&e))?;
                let clip = Clip::read(&mut r).map_err(|e| bad(&e))?;
                if let Some(s) = self.streams.get_mut(&id) {
                    s.clip = clip_areas(&clip);
                }
                Ok(Change::None)
            }
            display_server::STREAM_DESTROY => {
                if body.len() >= 4 {
                    let id = u32::from_le_bytes(body[..4].try_into().expect("4 bytes"));
                    self.streams.remove(&id);
                }
                Ok(Change::None)
            }
            display_server::STREAM_DESTROY_ALL => {
                self.streams.clear();
                Ok(Change::None)
            }
            display_server::INVALIDATE_LIST => {
                let mut r = BoundedReader::new(body);
                let n = r.read_u16().map_err(|e| bad(&e))?;
                for _ in 0..n {
                    let _kind = r.read_u8().map_err(|e| bad(&e))?;
                    let id = r.read_u64().map_err(|e| bad(&e))?;
                    self.cache.remove(&id);
                }
                Ok(Change::None)
            }
            display_server::INVAL_ALL_PIXMAPS => {
                self.cache.clear();
                Ok(Change::None)
            }
            display_server::RESET => {
                self.cache.clear();
                self.glz.clear();
                self.streams.clear();
                Ok(Change::None)
            }
            // MARK, MODE, MONITORS_CONFIG, palettes, the drawing ops a
            // client without COMPOSITE never gets (ROP3, STROKE, TEXT),
            // and anything new: nothing to do.
            _ => Ok(Change::None),
        }
    }

    fn base<'a>(&self, body: &'a [u8]) -> Result<(DrawBase, &'a [u8]), Error> {
        let mut r = BoundedReader::new(body);
        let base = DrawBase::read(&mut r).map_err(|e| Error::Protocol(e.to_string()))?;
        Ok((base, &body[r.position()..]))
    }

    /// Runs `f` on the draw's target surface.
    fn on(&mut self, base: &DrawBase, f: impl FnOnce(&mut Surface, Area, &[Area])) {
        if let Some(s) = self.surfaces.get_mut(&base.surface_id) {
            f(s, area(&base.bbox), &clip_areas(&base.clip));
        }
    }

    fn drawn(&self, base: &DrawBase) -> Change {
        if Some(base.surface_id) == self.primary {
            Change::Drawn
        } else {
            Change::None
        }
    }

    fn image_at(&mut self, body: &[u8], offset: u32) -> Option<Arc<Image>> {
        let offset = offset as usize;
        if offset == 0 || offset >= body.len() {
            return None;
        }
        let img = SpiceImage::decode(&body[offset..]).ok()?;
        self.image(&img)
    }

    /// Decodes (or looks up) an image, caching it if the server says to.
    fn image(&mut self, img: &SpiceImage) -> Option<Arc<Image>> {
        let d = &img.descriptor;
        let decoded = match (&img.payload, ImageType::from_u8(d.image_type)) {
            (ImagePayload::FromCache, _) => return self.cache.get(&d.image_id).cloned(),
            (ImagePayload::Bitmap(b), _) => bitmap(b),
            (ImagePayload::Jpeg(j), _) => self
                .jpeg
                .decode(&j.data)
                .and_then(|j| Image::from_rgba(j.width, j.height, j.rgba)),
            (ImagePayload::Lz4(l), _) => {
                decompress_spice_lz4(&l.data, d.width as usize, d.height as usize)
                    .and_then(|i| Image::from_rgba(i.width, i.height, i.pixels))
            }
            (ImagePayload::Other(data), Some(ImageType::Surface)) => {
                let id = u32::from_le_bytes(data.get(..4)?.try_into().ok()?);
                self.surfaces.get(&id).map(Surface::snapshot)
            }
            (ImagePayload::Other(data), Some(ImageType::Quic)) => {
                let body = sized(data)?;
                quic_decode(body, d.width, d.height)
                    .and_then(|rgba| Image::from_rgba(d.width, d.height, rgba))
            }
            (ImagePayload::Other(data), Some(ImageType::LzRgb)) => decompress_lz(sized(data)?)
                .ok()
                .and_then(|i| Image::from_rgba(i.width, i.height, i.pixels)),
            (ImagePayload::Other(data), Some(ImageType::GlzRgb)) => self.glz(sized(data)?),
            (ImagePayload::Other(data), Some(ImageType::ZlibGlzRgb)) => {
                let glz_size = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
                let zlib_size = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
                let zlib = data.get(8..8 + zlib_size)?;
                // Refuse a bomb: GLZ is never bigger than raw pixels.
                if glz_size > (d.width as usize * d.height as usize * 4) + 4096 {
                    return None;
                }
                let mut glz = Vec::with_capacity(glz_size);
                flate2::read::ZlibDecoder::new(zlib)
                    .take(glz_size as u64)
                    .read_to_end(&mut glz)
                    .ok()?;
                self.glz(&glz)
            }
            _ => None,
        }?;
        if d.flags & (IMAGE_FLAGS_CACHE_ME | IMAGE_FLAGS_CACHE_REPLACE_ME) != 0 {
            self.cache.insert(d.image_id, decoded.clone());
        }
        Some(decoded)
    }

    fn glz(&mut self, data: &[u8]) -> Option<Arc<Image>> {
        let img = self
            .runtime
            .block_on(decompress_glz(data, &self.glz))
            .ok()?;
        // GLZ images form the dictionary later images refer back to.
        self.glz.insert(img.image_id, img.pixels.clone());
        if img.win_head_dist > 0 {
            self.glz
                .evict_older_than(img.image_id.saturating_sub(u64::from(img.win_head_dist)));
        }
        Image::from_rgba(img.width, img.height, img.pixels)
    }

    fn stream_frame(&mut self, id: u32, data: &[u8], dest: Option<Area>) -> Result<Change, Error> {
        let Some(stream) = self.streams.get_mut(&id) else {
            return Ok(Change::None);
        };
        if let Some(d) = dest {
            stream.dest = d;
        }
        let Some(decoder) = stream.decoder.as_mut() else {
            return Ok(Change::None);
        };
        let Ok(Some(frame)) = decoder.decode(data) else {
            return Ok(Change::None);
        };
        let Some(mut img) = Image::from_rgba(frame.width, frame.height, frame.rgba) else {
            return Ok(Change::None);
        };
        if !stream.top_down {
            let img = Arc::make_mut(&mut img);
            let row = img.width as usize * 4;
            let h = img.height as usize;
            for y in 0..h / 2 {
                let (a, b) = img.bgra.split_at_mut((h - 1 - y) * row);
                a[y * row..(y + 1) * row].swap_with_slice(&mut b[..row]);
            }
        }
        let (dest, clip, surface) = (stream.dest, stream.clip.clone(), stream.surface);
        let src = Area::new(0, 0, img.width as i32, img.height as i32);
        if let Some(s) = self.surfaces.get_mut(&surface) {
            s.draw(dest, &clip, &img, src, Blend::Copy);
        }
        Ok(if Some(surface) == self.primary {
            Change::Drawn
        } else {
            Change::None
        })
    }
}

fn area(r: &Rect) -> Area {
    Area::ltrb(r.left, r.top, r.right, r.bottom)
}

fn clip_areas(c: &Clip) -> Vec<Area> {
    if c.clip_type == clip_type::RECTS {
        // An empty list means "clipped away entirely": a 0x0 rectangle
        // keeps that meaning (no clip would mean "draw everywhere").
        if c.rects.is_empty() {
            return vec![Area::default()];
        }
        c.rects.iter().map(area).collect()
    } else {
        Vec::new()
    }
}

/// Image data that starts with its own u32 length.
fn sized(data: &[u8]) -> Option<&[u8]> {
    let n = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    data.get(4..4 + n).or_else(|| data.get(4..))
}

/// A raw bitmap: 32-bit, RGBA, 24-bit or 16-bit (5-5-5) rows.
fn bitmap(b: &BitmapPayload) -> Option<Arc<Image>> {
    let h = &b.header;
    let (w, ht, stride) = (h.x as usize, h.y as usize, h.stride as usize);
    let bpp = match h.format {
        bitmap_fmt::BIT32 | bitmap_fmt::RGBA => 4,
        bitmap_fmt::BIT24 => 3,
        bitmap_fmt::BIT16 => 2,
        _ => return None,
    };
    if w == 0 || ht == 0 || w * bpp > stride || b.data.len() < stride * ht || w * ht > 1 << 26 {
        return None;
    }
    let top_down = h.flags & bitmap_flags::TOP_DOWN != 0;
    let mut bgra = Vec::with_capacity(w * ht * 4);
    for y in 0..ht {
        let sy = if top_down { y } else { ht - 1 - y };
        let row = &b.data[sy * stride..sy * stride + w * bpp];
        for px in row.chunks_exact(bpp) {
            match bpp {
                4 => bgra.extend_from_slice(&[
                    px[0],
                    px[1],
                    px[2],
                    if h.format == bitmap_fmt::RGBA {
                        px[3]
                    } else {
                        255
                    },
                ]),
                3 => bgra.extend_from_slice(&[px[0], px[1], px[2], 255]),
                _ => {
                    let v = u16::from_le_bytes([px[0], px[1]]);
                    let c = |s: u16| (((v >> s) & 0x1f) as u32 * 255 / 31) as u8;
                    bgra.extend_from_slice(&[c(0), c(5), c(10), 255]);
                }
            }
        }
    }
    Some(Arc::new(Image {
        width: w as u32,
        height: ht as u32,
        bgra,
    }))
}
