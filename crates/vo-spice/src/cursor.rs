//! The cursor channel: the guest's pointer shape and, in server mouse
//! mode, where it is. Drawn over the screen when frames are taken.

use std::collections::HashMap;
use std::sync::Arc;

use shakenfist_spice_protocol::constants::{cursor_flags, cursor_server, cursor_type};
use shakenfist_spice_protocol::messages::WireType;
use shakenfist_spice_protocol::messages::{CursorInit, CursorMove, CursorSet, SpiceCursor};

use crate::surface::Image;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    pub image: Arc<Image>,
    pub hot_x: i32,
    pub hot_y: i32,
}

#[derive(Debug, Default)]
pub struct Cursor {
    pub shape: Option<Shape>,
    pub x: i32,
    pub y: i32,
    pub visible: bool,
    cache: HashMap<u64, Shape>,
}

impl Cursor {
    /// Applies a cursor-channel message; true if the picture changed.
    pub fn handle(&mut self, kind: u16, body: &[u8]) -> bool {
        match kind {
            cursor_server::INIT => {
                let Ok(i) = CursorInit::decode(body) else {
                    return false;
                };
                self.x = i32::from(i.head.x);
                self.y = i32::from(i.head.y);
                self.visible = i.head.visible != 0;
                self.set_shape(&i.cursor);
                true
            }
            cursor_server::SET => {
                let Ok(s) = CursorSet::decode(body) else {
                    return false;
                };
                self.x = i32::from(s.head.x);
                self.y = i32::from(s.head.y);
                self.visible = s.head.visible != 0;
                self.set_shape(&s.cursor);
                true
            }
            cursor_server::MOVE => {
                let Ok(m) = CursorMove::decode(body) else {
                    return false;
                };
                self.x = i32::from(m.x);
                self.y = i32::from(m.y);
                self.visible
            }
            cursor_server::HIDE => std::mem::replace(&mut self.visible, false),
            cursor_server::RESET => {
                self.visible = false;
                self.shape = None;
                self.cache.clear();
                true
            }
            cursor_server::INVALIDATE_ONE => {
                if body.len() >= 8 {
                    let id = u64::from_le_bytes(body[..8].try_into().expect("8 bytes"));
                    self.cache.remove(&id);
                }
                false
            }
            cursor_server::INVALIDATE_ALL => {
                self.cache.clear();
                false
            }
            _ => false,
        }
    }

    fn set_shape(&mut self, c: &SpiceCursor) {
        if c.flags & cursor_flags::NONE != 0 {
            self.shape = None;
            return;
        }
        let Some(h) = &c.header else {
            return;
        };
        if c.flags & cursor_flags::FROM_CACHE != 0 {
            self.shape = self.cache.get(&h.unique_id).cloned();
            return;
        }
        let image = decode(
            h.cursor_type,
            u32::from(h.width),
            u32::from(h.height),
            &c.data,
        );
        self.shape = image.map(|image| Shape {
            image,
            hot_x: i32::from(h.hot_spot_x),
            hot_y: i32::from(h.hot_spot_y),
        });
        if c.flags & cursor_flags::CACHE_ME != 0
            && let Some(s) = &self.shape
        {
            self.cache.insert(h.unique_id, s.clone());
        }
    }

    /// Where the cursor is drawn: x, y, width, height; `None` when hidden.
    pub fn area(&self) -> Option<(i64, i64, i64, i64)> {
        let shape = self.shape.as_ref().filter(|_| self.visible)?;
        Some((
            i64::from(self.x - shape.hot_x),
            i64::from(self.y - shape.hot_y),
            i64::from(shape.image.width),
            i64::from(shape.image.height),
        ))
    }

    /// Draws the cursor onto a BGRA frame.
    pub fn draw_on(&self, bgra: &mut [u8], width: u32, height: u32) {
        self.draw_on_part(bgra, 0, 0, width, height);
    }

    /// Draws the cursor onto the part of the screen at `(px, py)`,
    /// `width`x`height`, held in `bgra`.
    pub fn draw_on_part(&self, bgra: &mut [u8], px: i32, py: i32, width: u32, height: u32) {
        let Some(shape) = self.shape.as_ref().filter(|_| self.visible) else {
            return;
        };
        let img = &shape.image;
        let (ox, oy) = (self.x - shape.hot_x - px, self.y - shape.hot_y - py);
        for cy in 0..img.height as i32 {
            let y = oy + cy;
            if y < 0 || y >= height as i32 {
                continue;
            }
            for cx in 0..img.width as i32 {
                let x = ox + cx;
                if x < 0 || x >= width as i32 {
                    continue;
                }
                let s = (cy as usize * img.width as usize + cx as usize) * 4;
                let a = u32::from(img.bgra[s + 3]);
                if a == 0 {
                    continue;
                }
                let d = (y as usize * width as usize + x as usize) * 4;
                for c in 0..3 {
                    let v =
                        (u32::from(img.bgra[s + c]) * a + u32::from(bgra[d + c]) * (255 - a)) / 255;
                    bgra[d + c] = v as u8;
                }
            }
        }
    }
}

/// ALPHA (32-bit BGRA) and MONO (AND and XOR masks) cursors; the old
/// palette types are rare enough to leave out.
fn decode(kind: u8, w: u32, h: u32, data: &[u8]) -> Option<Arc<Image>> {
    let (wu, hu) = (w as usize, h as usize);
    if w == 0 || h == 0 || w > 512 || h > 512 {
        return None;
    }
    match kind {
        cursor_type::ALPHA => {
            let bgra = data.get(..wu * hu * 4)?.to_vec();
            Some(Arc::new(Image {
                width: w,
                height: h,
                bgra,
            }))
        }
        cursor_type::MONO => {
            let row = wu.div_ceil(8);
            let and = data.get(..row * hu)?;
            let xor = data.get(row * hu..row * hu * 2)?;
            let bit = |m: &[u8], x: usize, y: usize| m[y * row + x / 8] & (0x80 >> (x % 8)) != 0;
            let mut bgra = Vec::with_capacity(wu * hu * 4);
            for y in 0..hu {
                for x in 0..wu {
                    let px = match (bit(and, x, y), bit(xor, x, y)) {
                        (true, false) => [0, 0, 0, 0],
                        (false, false) => [0, 0, 0, 255],
                        (false, true) => [255, 255, 255, 255],
                        // "Invert the screen": black reads on most backgrounds.
                        (true, true) => [0, 0, 0, 255],
                    };
                    bgra.extend_from_slice(&px);
                }
            }
            Some(Arc::new(Image {
                width: w,
                height: h,
                bgra,
            }))
        }
        _ => None,
    }
}
