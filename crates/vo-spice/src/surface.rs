//! Pixel surfaces and the drawing operations SPICE's display channel asks
//! for. Everything is 32-bit BGRA, row by row, the layout GPUI uploads.

use std::sync::Arc;

/// A rectangle in surface pixels: left, top, width, height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Area {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// From SPICE's left/top/right/bottom edges.
    pub fn ltrb(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self::new(left, top, right - left, bottom - top)
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn intersect(&self, o: &Area) -> Area {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = (self.x + self.w).min(o.x + o.w);
        let b = (self.y + self.h).min(o.y + o.h);
        Area::new(x, y, (r - x).max(0), (b - y).max(0))
    }
}

/// A decoded image, BGRA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Image {
    /// From RGBA pixels, as the compression crate's decoders give them.
    pub fn from_rgba(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Arc<Self>> {
        if rgba.len() != width as usize * height as usize * 4 {
            return None;
        }
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        Some(Arc::new(Self {
            width,
            height,
            bgra: rgba,
        }))
    }

    fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.bgra[i],
            self.bgra[i + 1],
            self.bgra[i + 2],
            self.bgra[i + 3],
        ]
    }
}

/// How source pixels land on the surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    /// Replace (SPICE's OP_PUT).
    Copy,
    /// Skip source pixels of this BGR colour (DRAW_TRANSPARENT).
    Transparent(u32),
    /// Blend with a global alpha, times per-pixel alpha if `per_pixel`.
    Alpha { alpha: u8, per_pixel: bool },
}

/// A drawing surface. The primary one is what the console shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Surface {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// What changed since a view last took it.
    pub damage: vo_vnc::damage::Damage,
}

impl Surface {
    pub fn new(width: u32, height: u32) -> Self {
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        for p in bgra.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        Self {
            width,
            height,
            bgra,
            damage: vo_vnc::damage::Damage::new(width, height),
        }
    }

    fn bounds(&self) -> Area {
        Area::new(0, 0, self.width as i32, self.height as i32)
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.bgra[i],
            self.bgra[i + 1],
            self.bgra[i + 2],
            self.bgra[i + 3],
        ]
    }

    /// A copy of part of the surface, as an image (for SURFACE images).
    pub fn snapshot(&self) -> Arc<Image> {
        Arc::new(Image {
            width: self.width,
            height: self.height,
            bgra: self.bgra.clone(),
        })
    }

    /// The parts of `bbox` inside `clip` (or all of it) and the surface,
    /// noted as changed: every drawing call paints exactly these.
    fn targets(&mut self, bbox: Area, clip: &[Area]) -> Vec<Area> {
        let bbox = bbox.intersect(&self.bounds());
        let out: Vec<Area> = if clip.is_empty() {
            vec![bbox].into_iter().filter(|a| !a.is_empty()).collect()
        } else {
            clip.iter()
                .map(|c| c.intersect(&bbox))
                .filter(|a| !a.is_empty())
                .collect()
        };
        for t in &out {
            self.damage
                .mark(t.x.into(), t.y.into(), t.w.into(), t.h.into());
        }
        out
    }

    /// Fills `bbox` (within `clip`) with a BGRX colour.
    pub fn fill(&mut self, bbox: Area, clip: &[Area], bgrx: u32) {
        let px = [bgrx as u8, (bgrx >> 8) as u8, (bgrx >> 16) as u8, 255];
        let stride = self.width as usize * 4;
        for t in self.targets(bbox, clip) {
            for y in t.y..t.y + t.h {
                let row = y as usize * stride;
                for x in t.x..t.x + t.w {
                    let i = row + x as usize * 4;
                    self.bgra[i..i + 4].copy_from_slice(&px);
                }
            }
        }
    }

    /// Inverts the colours in `bbox` (DRAW_INVERS).
    pub fn invert(&mut self, bbox: Area, clip: &[Area]) {
        let stride = self.width as usize * 4;
        for t in self.targets(bbox, clip) {
            for y in t.y..t.y + t.h {
                let row = y as usize * stride;
                for x in t.x..t.x + t.w {
                    let i = row + x as usize * 4;
                    for c in &mut self.bgra[i..i + 3] {
                        *c = !*c;
                    }
                }
            }
        }
    }

    /// Draws `src` (the part of `img` in `src` coordinates) into `bbox`,
    /// scaling with nearest neighbour if the sizes differ.
    pub fn draw(&mut self, bbox: Area, clip: &[Area], img: &Image, src: Area, blend: Blend) {
        let img_bounds = Area::new(0, 0, img.width as i32, img.height as i32);
        if bbox.is_empty() || src.is_empty() || src.intersect(&img_bounds) != src {
            return;
        }
        let stride = self.width as usize * 4;
        let same = bbox.w == src.w && bbox.h == src.h;
        for t in self.targets(bbox, clip) {
            for y in t.y..t.y + t.h {
                let sy = if same {
                    src.y + (y - bbox.y)
                } else {
                    src.y + ((y - bbox.y) as i64 * src.h as i64 / bbox.h as i64) as i32
                };
                let row = y as usize * stride;
                if same && blend == Blend::Copy {
                    let sx = src.x + (t.x - bbox.x);
                    let s = (sy as usize * img.width as usize + sx as usize) * 4;
                    let d = row + t.x as usize * 4;
                    let n = t.w as usize * 4;
                    self.bgra[d..d + n].copy_from_slice(&img.bgra[s..s + n]);
                    for p in self.bgra[d..d + n].as_chunks_mut::<4>().0 {
                        p[3] = 255;
                    }
                    continue;
                }
                for x in t.x..t.x + t.w {
                    let sx = if same {
                        src.x + (x - bbox.x)
                    } else {
                        src.x + ((x - bbox.x) as i64 * src.w as i64 / bbox.w as i64) as i32
                    };
                    let s = img.pixel(sx, sy);
                    let i = row + x as usize * 4;
                    let d = &mut self.bgra[i..i + 4];
                    match blend {
                        Blend::Copy => d.copy_from_slice(&[s[0], s[1], s[2], 255]),
                        Blend::Transparent(key) => {
                            let c =
                                u32::from(s[0]) | (u32::from(s[1]) << 8) | (u32::from(s[2]) << 16);
                            if c != key & 0xff_ffff {
                                d.copy_from_slice(&[s[0], s[1], s[2], 255]);
                            }
                        }
                        Blend::Alpha { alpha, per_pixel } => {
                            let a = if per_pixel {
                                u32::from(alpha) * u32::from(s[3]) / 255
                            } else {
                                u32::from(alpha)
                            };
                            for c in 0..3 {
                                d[c] = ((u32::from(s[c]) * a + u32::from(d[c]) * (255 - a)) / 255)
                                    as u8;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Moves pixels within the surface (COPY_BITS): `bbox` takes what was
    /// at `(src_x, src_y)`. Overlap is safe.
    pub fn copy_bits(&mut self, bbox: Area, clip: &[Area], src_x: i32, src_y: i32) {
        let src = Area::new(src_x, src_y, bbox.w, bbox.h);
        if src.intersect(&self.bounds()) != src {
            return;
        }
        // Only the pixels that move, not a copy of the whole screen per
        // scrolled line.
        let stride = self.width as usize * 4;
        let mut moved = Vec::with_capacity(src.w as usize * src.h as usize * 4);
        for y in src.y..src.y + src.h {
            let at = y as usize * stride + src.x as usize * 4;
            moved.extend_from_slice(&self.bgra[at..at + src.w as usize * 4]);
        }
        let snap = Image {
            width: src.w as u32,
            height: src.h as u32,
            bgra: moved,
        };
        let whole = Area::new(0, 0, src.w, src.h);
        self.draw(bbox, clip, &snap, whole, Blend::Copy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, px: impl Fn(u32, u32) -> [u8; 4]) -> Image {
        let mut bgra = Vec::new();
        for y in 0..h {
            for x in 0..w {
                bgra.extend_from_slice(&px(x, y));
            }
        }
        Image {
            width: w,
            height: h,
            bgra,
        }
    }

    #[test]
    fn fill_respects_clip_and_bounds() {
        let mut s = Surface::new(4, 4);
        s.fill(
            Area::new(-2, -2, 10, 10),
            &[Area::new(1, 1, 2, 1)],
            0x00ff_0000,
        );
        assert_eq!(s.pixel(1, 1), [0, 0, 255, 255]);
        assert_eq!(s.pixel(2, 1), [0, 0, 255, 255]);
        assert_eq!(s.pixel(0, 0), [0, 0, 0, 255]);
        assert_eq!(s.pixel(1, 2), [0, 0, 0, 255]);
    }

    #[test]
    fn draw_copies_and_scales() {
        let mut s = Surface::new(4, 4);
        let i = img(2, 2, |x, y| [x as u8 * 100, y as u8 * 100, 7, 0]);
        s.draw(
            Area::new(1, 1, 2, 2),
            &[],
            &i,
            Area::new(0, 0, 2, 2),
            Blend::Copy,
        );
        assert_eq!(s.pixel(2, 2), [100, 100, 7, 255], "alpha forced opaque");
        // Doubled: each source pixel covers 2x2.
        s.draw(
            Area::new(0, 0, 4, 4),
            &[],
            &i,
            Area::new(0, 0, 2, 2),
            Blend::Copy,
        );
        assert_eq!(s.pixel(1, 1), [0, 0, 7, 255]);
        assert_eq!(s.pixel(3, 0), [100, 0, 7, 255]);
    }

    #[test]
    fn transparent_and_alpha_blends() {
        let mut s = Surface::new(2, 1);
        s.fill(Area::new(0, 0, 2, 1), &[], 0x0000_00ff);
        let i = img(2, 1, |x, _| {
            if x == 0 {
                [1, 2, 3, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        s.draw(
            Area::new(0, 0, 2, 1),
            &[],
            &i,
            Area::new(0, 0, 2, 1),
            Blend::Transparent(0),
        );
        assert_eq!(s.pixel(0, 0), [1, 2, 3, 255]);
        assert_eq!(s.pixel(1, 0), [255, 0, 0, 255], "the key colour is skipped");
        let mut s = Surface::new(1, 1);
        let white = img(1, 1, |_, _| [255, 255, 255, 255]);
        s.draw(
            Area::new(0, 0, 1, 1),
            &[],
            &white,
            Area::new(0, 0, 1, 1),
            Blend::Alpha {
                alpha: 128,
                per_pixel: false,
            },
        );
        assert_eq!(s.pixel(0, 0)[0], 128);
    }

    #[test]
    fn copy_bits_scrolls_with_overlap() {
        let mut s = Surface::new(1, 3);
        for y in 0..3 {
            s.fill(Area::new(0, y, 1, 1), &[], y as u32 + 1);
        }
        // Scroll up by one: rows 0..2 take rows 1..3.
        s.copy_bits(Area::new(0, 0, 1, 2), &[], 0, 1);
        assert_eq!(s.pixel(0, 0)[0], 2);
        assert_eq!(s.pixel(0, 1)[0], 3);
    }

    #[test]
    fn rgba_images_become_bgra() {
        let i = Image::from_rgba(1, 1, vec![1, 2, 3, 4]).unwrap();
        assert_eq!(i.bgra, vec![3, 2, 1, 4]);
        assert!(Image::from_rgba(2, 2, vec![0; 4]).is_none());
    }
}
