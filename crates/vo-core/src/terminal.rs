//! A small terminal screen for serial consoles: a grid of characters, a
//! cursor, and the escape sequences a Linux console, getty and a shell
//! use (cursor moves, erasing, scrolling). Colours and other attributes
//! are dropped.

use std::collections::VecDeque;

/// Lines kept above the screen.
const SCROLLBACK: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    Csi(String),
    /// An operating-system command (window title…), skipped to BEL or ST.
    Osc {
        esc: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Terminal {
    cols: usize,
    rows: usize,
    grid: Vec<Vec<char>>,
    scrollback: VecDeque<String>,
    col: usize,
    row: usize,
    /// Wrapping is due before the next character (the cursor sits past
    /// the last column).
    wrap: bool,
    state: State,
    utf8: Vec<u8>,
}

impl Terminal {
    pub fn new(cols: usize, rows: usize) -> Self {
        let (cols, rows) = (cols.max(1), rows.max(1));
        Self {
            cols,
            rows,
            grid: vec![vec![' '; cols]; rows],
            scrollback: VecDeque::new(),
            col: 0,
            row: 0,
            wrap: false,
            state: State::Ground,
            utf8: Vec::new(),
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// The screen's lines, top to bottom, padded to the width.
    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.grid.iter().map(|r| r.iter().collect())
    }

    /// Lines that scrolled off the top, oldest first.
    pub fn scrollback(&self) -> Vec<String> {
        self.scrollback.iter().cloned().collect()
    }

    /// (column, row) of the cursor.
    pub fn cursor(&self) -> (usize, usize) {
        (self.col.min(self.cols - 1), self.row)
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.byte(b);
        }
    }

    fn byte(&mut self, b: u8) {
        match std::mem::replace(&mut self.state, State::Ground) {
            State::Ground => self.ground(b),
            State::Escape => match b {
                b'[' => self.state = State::Csi(String::new()),
                b']' => self.state = State::Osc { esc: false },
                b'c' => *self = Self::new(self.cols, self.rows),
                b'D' => self.line_feed(),
                b'M' => self.row = self.row.saturating_sub(1),
                b'E' => {
                    self.col = 0;
                    self.line_feed();
                }
                // Charset selection and the like take one more byte.
                b'(' | b')' | b'#' | b'%' => self.state = State::Csi("skip1".into()),
                _ => {}
            },
            State::Csi(p) if p == "skip1" => {}
            State::Csi(mut p) => {
                if (0x40..=0x7e).contains(&b) {
                    self.csi(&p, b);
                } else {
                    p.push(b as char);
                    if p.len() < 64 {
                        self.state = State::Csi(p);
                    }
                }
            }
            State::Osc { esc } => match b {
                0x07 => {}
                b'\\' if esc => {}
                0x1b => self.state = State::Osc { esc: true },
                _ => self.state = State::Osc { esc: false },
            },
        }
    }

    fn ground(&mut self, b: u8) {
        match b {
            0x1b => {
                self.utf8.clear();
                self.state = State::Escape;
            }
            b'\r' => {
                self.col = 0;
                self.wrap = false;
            }
            b'\n' | 0x0b | 0x0c => self.line_feed(),
            0x08 => {
                self.col = self.col.saturating_sub(1);
                self.wrap = false;
            }
            b'\t' => {
                self.col = ((self.col / 8 + 1) * 8).min(self.cols - 1);
            }
            0x00..=0x1f | 0x7f => {}
            _ => {
                self.utf8.push(b);
                match std::str::from_utf8(&self.utf8) {
                    Ok(s) => {
                        let c = s.chars().next().unwrap_or(' ');
                        self.utf8.clear();
                        self.put(c);
                    }
                    Err(e) if e.error_len().is_some() || self.utf8.len() >= 4 => {
                        self.utf8.clear();
                        self.put('\u{fffd}');
                    }
                    Err(_) => {} // more bytes to come
                }
            }
        }
    }

    fn put(&mut self, c: char) {
        if self.wrap {
            self.col = 0;
            self.line_feed();
            self.wrap = false;
        }
        self.grid[self.row][self.col] = c;
        if self.col + 1 == self.cols {
            self.wrap = true;
        } else {
            self.col += 1;
        }
    }

    fn line_feed(&mut self) {
        self.wrap = false;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        let top = self.grid.remove(0);
        self.scrollback.push_back(top.iter().collect());
        if self.scrollback.len() > SCROLLBACK {
            self.scrollback.pop_front();
        }
        self.grid.push(vec![' '; self.cols]);
    }

    fn csi(&mut self, params: &str, cmd: u8) {
        let private = params.starts_with('?');
        let nums: Vec<usize> = params
            .trim_start_matches('?')
            .split(';')
            .map(|n| n.parse().unwrap_or(0))
            .collect();
        let n =
            |i: usize, default: usize| nums.get(i).copied().filter(|&v| v > 0).unwrap_or(default);
        self.wrap = false;
        match cmd {
            b'A' => self.row = self.row.saturating_sub(n(0, 1)),
            b'B' => self.row = (self.row + n(0, 1)).min(self.rows - 1),
            b'C' => self.col = (self.col + n(0, 1)).min(self.cols - 1),
            b'D' => self.col = self.col.saturating_sub(n(0, 1)),
            b'G' => self.col = (n(0, 1) - 1).min(self.cols - 1),
            b'd' => self.row = (n(0, 1) - 1).min(self.rows - 1),
            b'H' | b'f' => {
                self.row = (n(0, 1) - 1).min(self.rows - 1);
                self.col = (n(1, 1) - 1).min(self.cols - 1);
            }
            b'J' => {
                let (r, c) = (self.row, self.col);
                match nums.first().copied().unwrap_or(0) {
                    0 => {
                        self.clear(r, c, self.cols);
                        for row in r + 1..self.rows {
                            self.clear(row, 0, self.cols);
                        }
                    }
                    1 => {
                        for row in 0..r {
                            self.clear(row, 0, self.cols);
                        }
                        self.clear(r, 0, c + 1);
                    }
                    _ => {
                        for row in 0..self.rows {
                            self.clear(row, 0, self.cols);
                        }
                    }
                }
            }
            b'K' => {
                let (r, c) = (self.row, self.col);
                match nums.first().copied().unwrap_or(0) {
                    0 => self.clear(r, c, self.cols),
                    1 => self.clear(r, 0, c + 1),
                    _ => self.clear(r, 0, self.cols),
                }
            }
            b'P' => {
                let line = &mut self.grid[self.row];
                for _ in 0..n(0, 1).min(self.cols - self.col) {
                    line.remove(self.col);
                    line.push(' ');
                }
            }
            b'@' => {
                let line = &mut self.grid[self.row];
                for _ in 0..n(0, 1).min(self.cols - self.col) {
                    line.insert(self.col, ' ');
                    line.pop();
                }
            }
            b'X' => {
                let (r, c) = (self.row, self.col);
                self.clear(r, c, (c + n(0, 1)).min(self.cols));
            }
            // Colours, modes, scroll regions: nothing to draw.
            b'm' | b'h' | b'l' | b'r' | b'n' | b'c' | b'q' | b't' => {
                let _ = private;
            }
            _ => {}
        }
    }

    fn clear(&mut self, row: usize, from: usize, to: usize) {
        for c in &mut self.grid[row][from.min(self.cols)..to.min(self.cols)] {
            *c = ' ';
        }
    }
}

/// The bytes a key sends to a serial console, as a VT100 would.
pub fn key_bytes(key: &str, key_char: Option<&str>, ctrl: bool) -> Option<Vec<u8>> {
    let named: Option<&[u8]> = match key {
        "enter" => Some(b"\r"),
        "backspace" => Some(b"\x7f"),
        "tab" => Some(b"\t"),
        "escape" => Some(b"\x1b"),
        "up" => Some(b"\x1b[A"),
        "down" => Some(b"\x1b[B"),
        "right" => Some(b"\x1b[C"),
        "left" => Some(b"\x1b[D"),
        "home" => Some(b"\x1b[H"),
        "end" => Some(b"\x1b[F"),
        "delete" => Some(b"\x1b[3~"),
        "pageup" => Some(b"\x1b[5~"),
        "pagedown" => Some(b"\x1b[6~"),
        _ => None,
    };
    if let Some(b) = named {
        return Some(b.to_vec());
    }
    if ctrl && key.len() == 1 {
        let c = key.as_bytes()[0].to_ascii_lowercase();
        if c.is_ascii_lowercase() {
            return Some(vec![c - b'a' + 1]);
        }
    }
    key_char.map(|s| s.as_bytes().to_vec())
}
