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
//! [`SnapContext::render_marked`] draws numbered markers on the elements a
//! user guide talks about, found by their `debug_selector`.
//!
//! Pixels are kept stable across machines by using only the fonts the caller
//! bundles (no system fonts) and by pinning Vulkan to lavapipe unless
//! `VO_SNAP_ANY_GPU=1` is set.

use std::borrow::Cow;
use std::path::Path;
use std::sync::{Arc, Once};

use gpui::{
    App, AppContext, Bounds, Entity, HeadlessAppContext, Hsla, IntoElement, ParentElement, Pixels,
    Render, Size, Styled, Window, WindowBounds, WindowOptions, div, point, px,
};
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
    fonts: Vec<Cow<'static, [u8]>>,
    fallback: String,
}

impl SnapContext {
    /// `fonts` are the only fonts text can use; `fallback` names the family
    /// used when a style names none.
    pub fn new(fonts: Vec<Cow<'static, [u8]>>, fallback: &str) -> Self {
        Self::with_assets(fonts, fallback, ())
    }

    /// Like [`Self::new`], with `assets` as the asset source SVG icons are
    /// drawn from, as the app's.
    pub fn with_assets(
        fonts: Vec<Cow<'static, [u8]>>,
        fallback: &str,
        assets: impl gpui::AssetSource,
    ) -> Self {
        pin_software_vulkan();
        let text_system =
            Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts(fallback));
        let cx = HeadlessAppContext::with_platform(text_system, Arc::new(assets), || {
            gpui_platform::current_headless_renderer()
        });
        cx.text_system()
            .add_fonts(fonts.clone())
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
        Self {
            cx,
            fonts,
            fallback: fallback.to_owned(),
        }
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

impl SnapContext {
    /// Renders the view `build` makes, with a numbered marker on each
    /// element in `markers` (by `debug_selector`), numbered from 1 in
    /// order. For user-guide screenshots, where the text refers to the
    /// numbers. Panics if a marked element isn't drawn, so the guide can't
    /// point at something that has gone.
    ///
    /// The headless renderer keeps no element bounds, so the view is first
    /// laid out in a test window with the same fonts, size and options to
    /// find them, then built again and drawn with the markers on top.
    pub fn render_marked<V: Render + 'static>(
        &mut self,
        size: Size<Pixels>,
        build: impl Fn(&mut Window, &mut App) -> Entity<V> + 'static,
        markers: &[Marker],
    ) -> RgbaImage {
        let build = std::rc::Rc::new(build);
        let selectors: Vec<_> = markers.iter().map(|m| m.selector).collect();
        let bounds = self.find_bounds(size, build.clone(), &selectors);
        let marks: Vec<Mark> = bounds
            .into_iter()
            .zip(markers)
            .enumerate()
            .map(|(i, (bounds, m))| Mark {
                number: i + 1,
                bounds,
                side: m.side,
            })
            .collect();
        self.render(size, move |window, cx| {
            let inner = build(window, cx);
            cx.new(|_| Marked { inner, marks, size })
        })
    }

    fn find_bounds<V: Render + 'static>(
        &self,
        size: Size<Pixels>,
        build: std::rc::Rc<impl Fn(&mut Window, &mut App) -> Entity<V> + 'static>,
        selectors: &[&'static str],
    ) -> Vec<Bounds<Pixels>> {
        let text = Arc::new(
            gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts(&self.fallback),
        );
        let cx =
            gpui::TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text);
        cx.text_system()
            .add_fonts(self.fonts.clone())
            .expect("bundled fonts load");
        cx.text_system()
            .add_fonts(vec![Cow::Borrowed(
                include_bytes!("../fonts/DejaVuSans.ttf").as_slice(),
            )])
            .expect("DejaVu Sans loads");
        cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: point(px(0.), px(0.)),
                        size,
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                move |window, cx| {
                    let inner = build(window, cx);
                    cx.new(|_| Marked {
                        inner,
                        marks: Vec::new(),
                        size,
                    })
                },
            )
            .detach()
        });
        cx.run_until_parked();
        let window = *cx.windows().first().expect("layout window opened");
        let vcx = gpui::VisualTestContext::from_window(window, &cx).into_mut();
        vcx.run_until_parked();
        let found = selectors
            .iter()
            .map(|sel| {
                vcx.debug_bounds(sel)
                    .unwrap_or_else(|| panic!("marked element '{sel}' is not drawn"))
            })
            .collect();
        cx.quit();
        found
    }
}

/// What [`SnapContext::render_marked`] marks: an element, by its
/// `debug_selector`, and which side of it the number goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub selector: &'static str,
    pub side: Side,
}

/// Where a marker's number sits, outside the element's outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    /// To the left, or the right when there's no room on the left.
    #[default]
    Auto,
    Left,
    Right,
    Above,
    Below,
    /// On the outline's top-right corner, for buttons in a row.
    Corner,
    /// Inside the top-right corner, for large areas such as a console.
    Inside,
}

/// Marks the element drawn with `selector`, its number on the left.
pub fn mark(selector: &'static str) -> Marker {
    Marker {
        selector,
        side: Side::Auto,
    }
}

impl Marker {
    /// Puts the number on `side`, where it covers nothing.
    pub fn on(self, side: Side) -> Self {
        Self { side, ..self }
    }
}

/// A numbered marker on a guide screenshot.
#[derive(Clone, Copy)]
struct Mark {
    number: usize,
    bounds: Bounds<Pixels>,
    side: Side,
}

/// The view, with its markers drawn on top.
struct Marked<V> {
    inner: Entity<V>,
    marks: Vec<Mark>,
    size: Size<Pixels>,
}

/// Marker colour: an orange the app itself doesn't use, so a marker never
/// reads as part of the UI.
const MARK: Hsla = Hsla {
    h: 18. / 360.,
    s: 0.95,
    l: 0.55,
    a: 1.,
};
const BADGE: f32 = 22.;

impl<V: Render> Render for Marked<V> {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let size = self.size;
        let marks = self.marks.clone();
        div()
            .size_full()
            .relative()
            .child(self.inner.clone())
            .children(marks.into_iter().map(move |m| {
                let b = m.bounds;
                // The badge sits just outside the outline, beside the
                // middle of the side asked for, kept inside the window.
                let gap = px(BADGE + 5.);
                let side = match m.side {
                    Side::Auto if b.left() >= gap => Side::Left,
                    Side::Auto => Side::Right,
                    s => s,
                };
                let (left, top) = match side {
                    Side::Left | Side::Auto => (b.left() - gap, b.center().y - px(BADGE / 2.)),
                    Side::Right => (b.right() + px(5.), b.center().y - px(BADGE / 2.)),
                    Side::Above => (b.center().x - px(BADGE / 2.), b.top() - gap),
                    Side::Below => (b.center().x - px(BADGE / 2.), b.bottom() + px(5.)),
                    Side::Corner => (b.right() - px(BADGE / 2.), b.top() - px(BADGE / 2.)),
                    Side::Inside => (b.right() - px(BADGE + 10.), b.top() + px(10.)),
                };
                let left = left.max(px(1.)).min(size.width - px(BADGE + 1.));
                let top = top.max(px(1.)).min(size.height - px(BADGE + 1.));
                gpui::deferred(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .child(
                            div()
                                .absolute()
                                .left(b.left() - px(2.))
                                .top(b.top() - px(2.))
                                .w(b.size.width + px(4.))
                                .h(b.size.height + px(4.))
                                .border_2()
                                .border_color(MARK)
                                .rounded(px(4.)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(left)
                                .top(top)
                                .size(px(BADGE))
                                .rounded_full()
                                .bg(MARK)
                                .border_2()
                                .border_color(gpui::white())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.))
                                .line_height(px(12.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(gpui::white())
                                .child(m.number.to_string()),
                        ),
                )
                .with_priority(10_000)
            }))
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
