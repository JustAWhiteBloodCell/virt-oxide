//! Screenshot tests for GPUI views.
//!
//! [`SnapContext`] renders a view with GPUI's headless renderer (no display,
//! no GPU needed: on Linux it uses Mesa's lavapipe software Vulkan), and
//! [`assert_snapshot!`] compares the image with an approved PNG under the
//! calling crate's `tests/snapshots/`.
//!
//! - Missing or different image: the test fails and writes `<name>.new.png`
//!   (and `<name>.diff.png` with changed pixels in red) next to the baseline.
//! - `UPDATE_SNAPSHOTS=1 cargo test` accepts the new images as baselines.
//!
//! Pixels are kept stable across machines by using only the fonts the caller
//! bundles (no system fonts) and by pinning Vulkan to lavapipe unless
//! `VO_SNAP_ANY_GPU=1` is set.

use std::borrow::Cow;
use std::path::Path;
use std::sync::{Arc, Once};

use gpui::{App, AppContext, Entity, HeadlessAppContext, Pixels, Render, Size, Window};
use image::{Rgba, RgbaImage};

/// How different two images may be and still match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tolerance {
    /// Largest per-channel difference that still counts as equal.
    pub channel: u8,
    /// How many pixels may differ beyond `channel`.
    pub max_pixels: u32,
}

impl Default for Tolerance {
    fn default() -> Self {
        Self {
            channel: 2,
            max_pixels: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Match,
    SizeChanged {
        expected: (u32, u32),
        actual: (u32, u32),
    },
    Differs {
        pixels: u32,
        diff: RgbaImage,
    },
}

/// Compares two images. Pure, so it is unit-tested without rendering.
pub fn compare(expected: &RgbaImage, actual: &RgbaImage, tol: Tolerance) -> Outcome {
    if expected.dimensions() != actual.dimensions() {
        return Outcome::SizeChanged {
            expected: expected.dimensions(),
            actual: actual.dimensions(),
        };
    }
    let mut diff = RgbaImage::new(expected.width(), expected.height());
    let mut pixels = 0u32;
    for ((x, y, e), a) in expected.enumerate_pixels().zip(actual.pixels()) {
        let differs =
            e.0.iter()
                .zip(a.0.iter())
                .any(|(p, q)| p.abs_diff(*q) > tol.channel);
        if differs {
            pixels += 1;
            diff.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        } else {
            // Dimmed greyscale of the original, so the red stands out.
            let l = ((e[0] as u32 * 3 + e[1] as u32 * 6 + e[2] as u32) / 10 / 3) as u8;
            diff.put_pixel(x, y, Rgba([l, l, l, 255]));
        }
    }
    if pixels <= tol.max_pixels {
        Outcome::Match
    } else {
        Outcome::Differs { pixels, diff }
    }
}

/// A headless GPUI app that renders views to images.
pub struct SnapContext {
    cx: HeadlessAppContext,
}

impl SnapContext {
    /// `fonts` are the only fonts text can use; `fallback` names the family
    /// used when a style names none.
    pub fn new(fonts: Vec<Cow<'static, [u8]>>, fallback: &str) -> Self {
        pin_software_vulkan();
        let text_system =
            Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts(fallback));
        let cx = HeadlessAppContext::with_platform(text_system, Arc::new(()), || {
            gpui_platform::current_headless_renderer()
        });
        cx.text_system()
            .add_fonts(fonts)
            .expect("bundled fonts load");
        // gpui-component probes for system fonts at init by resolving family
        // names, and GPUI panics when a name matches nothing and none of its
        // hard-coded fallbacks are installed either. A headless text system
        // has no fonts, so supply one of those fallbacks ("DejaVu Sans").
        // Views never draw with it: they use the caller's bundled fonts.
        cx.text_system()
            .add_fonts(vec![Cow::Borrowed(
                include_bytes!("../fonts/DejaVuSans.ttf").as_slice(),
            )])
            .expect("DejaVu Sans loads");
        Self { cx }
    }

    /// Runs `f` with the app, for setting globals such as a theme.
    pub fn update<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        self.cx.update(f)
    }

    /// Opens a window of `size` (logical pixels), lets it settle, and
    /// returns the rendered frame.
    pub fn render<V: Render + 'static>(
        &mut self,
        size: Size<Pixels>,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
    ) -> RgbaImage {
        let window = self
            .cx
            .open_window(size, build)
            .expect("open headless window");
        self.cx.run_until_parked();
        self.cx
            .capture_screenshot(window.into())
            .expect("capture screenshot")
    }

    /// Like [`Self::render`], then sends the window `events` (a pointer
    /// over a button, a press) and returns the frame drawn after them.
    pub fn render_after<V: Render + 'static>(
        &mut self,
        size: Size<Pixels>,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
        events: Vec<gpui::PlatformInput>,
    ) -> RgbaImage {
        let window = self
            .cx
            .open_window(size, build)
            .expect("open headless window");
        self.cx.run_until_parked();
        for event in events {
            self.cx
                .update_window(window.into(), |_, window, cx| {
                    window.dispatch_event(event, cx);
                    window.refresh();
                })
                .expect("window is open");
            self.cx.run_until_parked();
        }
        self.cx
            .capture_screenshot(window.into())
            .expect("capture screenshot")
    }

    /// Like [`Self::render`] but builds the view with `cx.new`.
    pub fn render_view<V: Render + 'static>(
        &mut self,
        size: Size<Pixels>,
        view: impl FnOnce(&mut Window, &mut gpui::Context<V>) -> V + 'static,
    ) -> RgbaImage {
        self.render(size, |window, cx| cx.new(|cx| view(window, cx)))
    }
}

static PIN: Once = Once::new();

fn pin_software_vulkan() {
    PIN.call_once(|| {
        if std::env::var_os("VO_SNAP_ANY_GPU").is_some()
            || std::env::var_os("VK_ICD_FILENAMES").is_some()
        {
            return;
        }
        let icd = ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d"]
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flatten()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("lvp_icd"))
            });
        let Some(icd) = icd else {
            panic!(
                "vo-snap needs Mesa's lavapipe for stable screenshots. Install mesa-vulkan-drivers \
                 (Debian/Ubuntu), vulkan-swrast (Arch) or mesa-vulkan-drivers (Fedora), \
                 or set VO_SNAP_ANY_GPU=1 to use your GPU (baselines may then differ)."
            );
        };
        // SAFETY: runs once, before the renderer (the only reader) starts.
        unsafe { std::env::set_var("VK_ICD_FILENAMES", icd) };
    });
}

/// Compares `image` with `<dir>/<name>.png`. Use [`assert_snapshot!`].
pub fn check(dir: &str, name: &str, image: &RgbaImage, tol: Tolerance) {
    let dir = Path::new(dir);
    std::fs::create_dir_all(dir).expect("create snapshot dir");
    let baseline = dir.join(format!("{name}.png"));
    let new = dir.join(format!("{name}.new.png"));
    let diff_path = dir.join(format!("{name}.diff.png"));
    let update = std::env::var_os("UPDATE_SNAPSHOTS").is_some_and(|v| v != "0");

    let _ = std::fs::remove_file(&diff_path);
    if update {
        image.save(&baseline).expect("write baseline");
        let _ = std::fs::remove_file(&new);
        return;
    }
    let Ok(expected) = image::open(&baseline).map(|i| i.to_rgba8()) else {
        image.save(&new).expect("write new snapshot");
        panic!(
            "no approved snapshot for '{name}'. Review {} and run with UPDATE_SNAPSHOTS=1 to accept it.",
            show(&new)
        );
    };
    match compare(&expected, image, tol) {
        Outcome::Match => {
            let _ = std::fs::remove_file(&new);
        }
        Outcome::SizeChanged { expected, actual } => {
            image.save(&new).expect("write new snapshot");
            panic!(
                "snapshot '{name}' changed size from {expected:?} to {actual:?}. See {}",
                show(&new)
            );
        }
        Outcome::Differs { pixels, diff } => {
            image.save(&new).expect("write new snapshot");
            diff.save(&diff_path).expect("write diff");
            panic!(
                "snapshot '{name}' differs in {pixels} pixels. See {} and {}",
                show(&new),
                show(&diff_path)
            );
        }
    }
}

fn show(p: &Path) -> String {
    p.display().to_string()
}

/// `assert_snapshot!("name", image)` compares with
/// `tests/snapshots/name.png` in the calling crate.
#[macro_export]
macro_rules! assert_snapshot {
    ($name:expr, $image:expr) => {
        $crate::assert_snapshot!($name, $image, $crate::Tolerance::default())
    };
    ($name:expr, $image:expr, $tol:expr) => {
        $crate::check(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/snapshots"),
            $name,
            &$image,
            $tol,
        )
    };
}
