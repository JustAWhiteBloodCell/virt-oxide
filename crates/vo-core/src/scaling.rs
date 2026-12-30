//! How a console fits the guest's screen into its tab, as VMware
//! Workstation's View menu sets it: Autofit Guest (the guest takes the
//! console's size), Stretch Guest (the picture is scaled without changing
//! the guest's resolution) and Fit Guest Now. Sharp Pixels, which VMware
//! doesn't have, scales by whole numbers only, with no smoothing, for
//! text-mode, BIOS and old guests' screens. Each VM keeps its own choices.

use std::collections::HashMap;

/// How the picture is scaled to the console (View > Stretch Guest).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Stretch {
    /// The guest's pixels as they are, centred; a screen bigger than the
    /// console shrinks to fit.
    Off,
    /// Scaled to fill the console as far as its shape allows, centred.
    #[default]
    KeepAspect,
    /// Scaled to fill the whole console, shape and all.
    Free,
}

impl Stretch {
    pub fn all() -> [Stretch; 3] {
        [Self::Off, Self::KeepAspect, Self::Free]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::KeepAspect => "Keep Aspect Ratio",
            Self::Free => "Free Stretch",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::KeepAspect => "keep",
            Self::Free => "free",
        }
    }

    fn from_name(s: &str) -> Option<Self> {
        Self::all().into_iter().find(|v| v.name() == s)
    }
}

/// One VM's console scaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Scaling {
    /// The guest is asked for a screen the console's size, whenever that
    /// changes (VMware's Autofit Guest).
    pub autofit: bool,
    pub stretch: Stretch,
    /// Whole-number scaling with no smoothing.
    pub sharp: bool,
}

impl Default for Scaling {
    fn default() -> Self {
        Self {
            autofit: true,
            stretch: Stretch::KeepAspect,
            sharp: false,
        }
    }
}

/// The most a sharp picture is blown up: each guest pixel is copied this
/// many times over before upload.
pub const MAX_SHARP: u32 = 8;

/// Where the picture goes in the console, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// For sharp scaling, how many times over each guest pixel is copied
    /// across and down, so the GPU draws the copies one to one and never
    /// blends neighbours. `(1, 1)` otherwise.
    pub repeat: (u32, u32),
}

/// Places a `gw`x`gh` guest screen in an `aw`x`ah` console (device
/// pixels) as `s` says. The picture's corner falls on a whole pixel.
pub fn place(aw: f32, ah: f32, gw: u32, gh: u32, s: Scaling) -> Placement {
    let (gwf, ghf) = (gw.max(1) as f32, gh.max(1) as f32);
    let fit = (aw / gwf).min(ah / ghf);
    let (mut sx, mut sy) = match s.stretch {
        Stretch::Off => (fit.min(1.), fit.min(1.)),
        Stretch::KeepAspect => (fit, fit),
        Stretch::Free => (aw / gwf, ah / ghf),
    };
    let mut repeat = (1, 1);
    if s.sharp {
        // Shrinking can't be done by whole numbers; it stays smooth.
        let whole = |v: f32| {
            if v >= 1. {
                v.floor().min(MAX_SHARP as f32)
            } else {
                v
            }
        };
        (sx, sy) = (whole(sx), whole(sy));
        let n = |v: f32| if v >= 1. { v as u32 } else { 1 };
        repeat = (n(sx), n(sy));
    }
    let (w, h) = (gwf * sx, ghf * sy);
    Placement {
        x: ((aw - w) / 2.).round(),
        y: ((ah - h) / 2.).round(),
        w,
        h,
        repeat,
    }
}

/// `bgra` (`w`x`h`) with each pixel copied `kx` times across and `ky`
/// times down.
pub fn repeat_pixels(bgra: &[u8], w: u32, h: u32, (kx, ky): (u32, u32)) -> Vec<u8> {
    if (kx, ky) == (1, 1) {
        return bgra.to_vec();
    }
    let (w, h, kx, ky) = (w as usize, h as usize, kx as usize, ky as usize);
    let mut out = Vec::with_capacity(w * h * kx * ky * 4);
    for row in bgra.chunks_exact(w * 4).take(h) {
        let start = out.len();
        for px in row.as_chunks::<4>().0 {
            for _ in 0..kx {
                out.extend_from_slice(px);
            }
        }
        let line = out.len() - start;
        for _ in 1..ky {
            out.extend_from_within(start..start + line);
        }
    }
    out
}

/// Undoes [`repeat_pixels`]: one pixel of each `kx`x`ky` block of a
/// `w`x`h` picture (the size before repeating).
pub fn unrepeat_pixels(bgra: &[u8], w: u32, h: u32, (kx, ky): (u32, u32)) -> Vec<u8> {
    if (kx, ky) == (1, 1) {
        return bgra.to_vec();
    }
    let (w, h, kx, ky) = (w as usize, h as usize, kx as usize, ky as usize);
    let stride = w * kx * 4;
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &bgra[y * ky * stride..][..stride];
        for x in 0..w {
            out.extend_from_slice(&row[x * kx * 4..][..4]);
        }
    }
    out
}

/// The settings key that holds every VM's choices.
pub const PREF: &str = "console_scaling";

/// Every VM's console scaling, by host URI and VM name. A VM not listed
/// has the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PerVm(HashMap<(String, String), Scaling>);

impl PerVm {
    pub fn get(&self, uri: &str, name: &str) -> Scaling {
        self.0
            .get(&(uri.to_owned(), name.to_owned()))
            .copied()
            .unwrap_or_default()
    }

    pub fn set(&mut self, uri: &str, name: &str, s: Scaling) {
        let key = (uri.to_owned(), name.to_owned());
        if s == Scaling::default() {
            self.0.remove(&key);
        } else {
            self.0.insert(key, s);
        }
    }

    /// As the settings file keeps it: one entry per VM, tab-separated,
    /// each `autofit stretch sharp uri name`.
    pub fn encode(&self) -> String {
        let mut entries: Vec<String> = self
            .0
            .iter()
            .map(|((uri, name), s)| {
                format!(
                    "{} {} {} {uri} {name}",
                    if s.autofit { "fit" } else { "nofit" },
                    s.stretch.name(),
                    if s.sharp { "sharp" } else { "smooth" },
                )
            })
            .collect();
        entries.sort();
        entries.join("\t")
    }

    /// What [`PerVm::encode`] wrote; entries it can't read are skipped.
    pub fn decode(text: &str) -> Self {
        let mut map = HashMap::new();
        for entry in text.split('\t') {
            let mut parts = entry.splitn(5, ' ');
            let (Some(fit), Some(stretch), Some(sharp), Some(uri), Some(name)) = (
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
            ) else {
                continue;
            };
            let Some(stretch) = Stretch::from_name(stretch) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            map.insert(
                (uri.to_owned(), name.to_owned()),
                Scaling {
                    autofit: fit == "fit",
                    stretch,
                    sharp: sharp == "sharp",
                },
            );
        }
        Self(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keep() -> Scaling {
        Scaling::default()
    }

    #[test]
    fn keep_aspect_fills_one_side_and_centres_the_other() {
        let p = place(1600., 1000., 800, 600, keep());
        assert!((p.w - 1333.33).abs() < 0.01, "{p:?}");
        assert_eq!(p.h, 1000.);
        assert_eq!((p.x, p.y), (133., 0.));
        assert_eq!(p.repeat, (1, 1));
    }

    #[test]
    fn off_shows_the_guest_one_to_one_until_it_is_too_big() {
        let off = Scaling {
            stretch: Stretch::Off,
            ..keep()
        };
        let p = place(1600., 1000., 800, 600, off);
        assert_eq!((p.x, p.y, p.w, p.h), (400., 200., 800., 600.));
        let p = place(800., 500., 1600, 1200, off);
        assert!((p.w - 666.67).abs() < 0.01, "{p:?}");
        assert_eq!(p.h, 500.);
    }

    #[test]
    fn free_stretch_fills_the_console() {
        let free = Scaling {
            stretch: Stretch::Free,
            ..keep()
        };
        let p = place(1600., 1000., 800, 600, free);
        assert_eq!((p.x, p.y, p.w, p.h), (0., 0., 1600., 1000.));
    }

    #[test]
    fn sharp_scales_by_whole_numbers_and_repeats_pixels() {
        let sharp = Scaling {
            sharp: true,
            ..keep()
        };
        // 1000/400 = 2.5 across and down: 2.
        let p = place(1000., 1000., 400, 300, sharp);
        assert_eq!((p.w, p.h, p.repeat), (800., 600., (2, 2)));
        assert_eq!((p.x, p.y), (100., 200.));
        // Free stretch picks each side's own whole number.
        let p = place(
            1000.,
            1000.,
            400,
            300,
            Scaling {
                stretch: Stretch::Free,
                ..sharp
            },
        );
        assert_eq!((p.w, p.h, p.repeat), (800., 900., (2, 3)));
        // Too big to grow: it shrinks smoothly.
        let p = place(500., 500., 1000, 1000, sharp);
        assert_eq!((p.w, p.h, p.repeat), (500., 500., (1, 1)));
        // A tiny screen grows no more than MAX_SHARP times.
        let p = place(4000., 4000., 100, 100, sharp);
        assert_eq!(p.repeat, (MAX_SHARP, MAX_SHARP));
    }

    #[test]
    fn repeated_pixels_come_back_as_they_were() {
        let px: Vec<u8> = (0..2 * 2 * 4).map(|v| v as u8).collect();
        let big = repeat_pixels(&px, 2, 2, (3, 2));
        assert_eq!(big.len(), 6 * 4 * 4);
        // Row 0 is pixel 0 three times, then pixel 1 three times.
        assert_eq!(&big[..12], &[0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3]);
        assert_eq!(&big[12..16], &[4, 5, 6, 7]);
        // Row 1 repeats row 0.
        assert_eq!(&big[24..48], &big[..24]);
        assert_eq!(unrepeat_pixels(&big, 2, 2, (3, 2)), px);
    }

    #[test]
    fn each_vms_choices_are_kept_by_host_and_name() {
        let mut all = PerVm::default();
        let mine = Scaling {
            autofit: false,
            stretch: Stretch::Free,
            sharp: true,
        };
        all.set("qemu:///system", "dos 6.22", mine);
        all.set("qemu+ssh://h/system?keyfile=/k", "win", Scaling::default());
        let back = PerVm::decode(&all.encode());
        assert_eq!(back.get("qemu:///system", "dos 6.22"), mine);
        assert_eq!(back.get("qemu:///session", "dos 6.22"), Scaling::default());
        assert_eq!(back, all, "defaults aren't written");
        assert_eq!(PerVm::decode("junk\tfit what smooth u n"), PerVm::default());
    }
}
