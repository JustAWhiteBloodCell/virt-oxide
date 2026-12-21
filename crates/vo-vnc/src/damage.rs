//! Which parts of a screen changed since they were last taken, in square
//! tiles, so a console copies and uploads only those instead of the whole
//! screen for every blink of a cursor.

/// The side of a tile, in pixels.
pub const TILE: u32 = 128;

/// A changed part of the screen: the area it covers (`x`, `y`, `w`, `h`)
/// and its pixels. The pixels reach a pixel further on each side (BGRA,
/// row by row, `w + 2` wide and `h + 2` high), taken from the neighbours,
/// or repeating the edge where the screen ends, so a scaled console blends
/// tile edges with the right pixels instead of showing seams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

/// The tiles of a `width`x`height` screen that changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Damage {
    width: u32,
    height: u32,
    cols: u32,
    dirty: Vec<bool>,
    count: usize,
}

impl Damage {
    /// A screen whose every tile is still to be taken.
    pub fn new(width: u32, height: u32) -> Self {
        let cols = width.div_ceil(TILE);
        let rows = height.div_ceil(TILE);
        let n = (cols * rows) as usize;
        Self {
            width,
            height,
            cols,
            dirty: vec![true; n],
            count: n,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Follows the screen to a new size; everything is new then.
    pub fn resize(&mut self, width: u32, height: u32) {
        if (width, height) != (self.width, self.height) {
            *self = Self::new(width, height);
        }
    }

    pub fn mark_all(&mut self) {
        self.dirty.fill(true);
        self.count = self.dirty.len();
    }

    /// Notes that the area at `(x, y)`, `w`x`h`, changed. Parts off the
    /// screen are ignored.
    pub fn mark(&mut self, x: i64, y: i64, w: i64, h: i64) {
        if w <= 0 || h <= 0 {
            return;
        }
        // A pixel further on each side: neighbouring tiles carry it.
        let (x0, y0) = ((x - 1).max(0), (y - 1).max(0));
        let x1 = (x + w + 1).min(i64::from(self.width));
        let y1 = (y + h + 1).min(i64::from(self.height));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let t = i64::from(TILE);
        for row in y0 / t..=(y1 - 1) / t {
            for col in x0 / t..=(x1 - 1) / t {
                let i = (row as u32 * self.cols + col as u32) as usize;
                if !self.dirty[i] {
                    self.dirty[i] = true;
                    self.count += 1;
                }
            }
        }
    }

    pub fn is_clean(&self) -> bool {
        self.count == 0
    }

    /// Copies the changed tiles out of `bgra` (the whole screen) and marks
    /// everything clean.
    pub fn take_tiles(&mut self, bgra: &[u8]) -> Vec<Tile> {
        let mut out = Vec::with_capacity(self.count);
        if self.count == 0 || bgra.len() < (self.width * self.height * 4) as usize {
            return out;
        }
        let stride = self.width as usize * 4;
        for (i, dirty) in self.dirty.iter_mut().enumerate() {
            if !std::mem::take(dirty) {
                continue;
            }
            let (col, row) = (i as u32 % self.cols, i as u32 / self.cols);
            let (x, y) = (col * TILE, row * TILE);
            let w = TILE.min(self.width - x);
            let h = TILE.min(self.height - y);
            let mut px = Vec::with_capacity(((w + 2) * (h + 2) * 4) as usize);
            let last_x = self.width as usize - 1;
            let last_y = self.height as usize - 1;
            for r in -1..=h as i64 {
                let row = (y as i64 + r).clamp(0, last_y as i64) as usize * stride;
                let left = (x as usize).saturating_sub(1);
                let right = (x + w) as usize;
                if x == 0 {
                    px.extend_from_slice(&bgra[row..row + 4]);
                }
                px.extend_from_slice(&bgra[row + left * 4..row + right.min(last_x + 1) * 4]);
                if right > last_x {
                    px.extend_from_slice(&bgra[row + last_x * 4..row + last_x * 4 + 4]);
                } else {
                    px.extend_from_slice(&bgra[row + right * 4..row + right * 4 + 4]);
                }
            }
            out.push(Tile {
                x,
                y,
                w,
                h,
                bgra: px,
            });
        }
        self.count = 0;
        out
    }
}
