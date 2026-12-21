//! Toolbar icons: Lucide (ISC, see `assets/icons/`), drawn from their SVG
//! in the theme's colour. Rasterized once per icon, colour and size, without
//! an asset source, so screenshot tests draw them like the app does.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, Corners, DevicePixels, Hsla, IntoElement, RenderImage, Styled, SvgSize, canvas, px, size,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Play,
    Pause,
    Power,
    Unplug,
    Camera,
    History,
    Monitor,
    Info,
    Keyboard,
    Maximize,
    Search,
    SidebarClose,
    SidebarOpen,
    PopOut,
    Terminal,
    Usb,
    Dock,
    Check,
    /// The app's own icon, in its own colours.
    Logo,
    /// The app's icon as one colour, as the tray shows it.
    TrayGlyph,
}

impl Icon {
    fn svg(self) -> &'static str {
        macro_rules! icon {
            ($file:literal) => {
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../assets/icons/",
                    $file
                ))
            };
        }
        match self {
            Self::Play => icon!("play.svg"),
            Self::Pause => icon!("pause.svg"),
            Self::Power => icon!("power.svg"),
            Self::Unplug => icon!("unplug.svg"),
            Self::Camera => icon!("camera.svg"),
            Self::History => icon!("clock-arrow-left.svg"),
            Self::Monitor => icon!("monitor.svg"),
            Self::Info => icon!("info.svg"),
            Self::Keyboard => icon!("keyboard.svg"),
            Self::Maximize => icon!("maximize.svg"),
            Self::Search => icon!("search.svg"),
            Self::SidebarClose => icon!("panel-left-close.svg"),
            Self::SidebarOpen => icon!("panel-left-open.svg"),
            Self::PopOut => icon!("square-arrow-out-up-right.svg"),
            Self::Usb => icon!("usb.svg"),
            Self::Terminal => icon!("square-terminal.svg"),
            Self::Dock => icon!("app-window.svg"),
            Self::Check => icon!("check.svg"),
            Self::Logo => include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../packaging/io.github.justawhitebloodcell.VirtOxide.svg"
            )),
            Self::TrayGlyph => crate::desktop_entry::TRAY_GLYPH,
        }
    }
}

thread_local! {
    /// By icon, colour and size in device pixels.
    static CACHE: RefCell<HashMap<(Icon, u32, u32), Arc<RenderImage>>> = RefCell::default();
}

fn hex(color: Hsla) -> (String, u32) {
    let c = gpui::Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    let rgb = (byte(c.r) << 16) | (byte(c.g) << 8) | byte(c.b);
    let alpha = byte(c.a);
    (format!("#{rgb:06x}"), (rgb << 8) | alpha)
}

/// `icon` rasterized `device_px` device pixels square.
fn raster(icon: Icon, color: Hsla, device_px: u32, cx: &App) -> Arc<RenderImage> {
    let (rgb, key) = hex(color);
    CACHE.with(|c| {
        c.borrow_mut()
            .entry((icon, key, device_px))
            .or_insert_with(|| {
                let svg = icon.svg().replace("currentColor", &rgb).replace(
                    "stroke-width=\"2\"",
                    &format!("stroke-width=\"2\" stroke-opacity=\"{}\"", color.a),
                );
                let r = cx.svg_renderer();
                let parsed = r
                    .parse_svg(svg.as_bytes())
                    .expect("bundled icons are valid SVG");
                let side = DevicePixels(device_px as i32);
                r.render_parsed(&parsed, SvgSize::ExactSize(size(side, side)))
                    .expect("bundled icons rasterize")
            })
            .clone()
    })
}

/// `icon` at `size` px in `color`. Rasterized at exactly the size it's
/// shown at on the window's display, so it's never scaled (scaling a
/// bitmap made thin strokes jagged).
pub fn icon(icon: Icon, side: f32, color: Hsla, _cx: &App) -> impl IntoElement + use<> {
    icon_element(icon, side, color)
}

/// [`icon`], for code without the app at hand.
pub fn icon_element(icon: Icon, side: f32, color: Hsla) -> impl IntoElement + use<> {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let device_px = (side * window.scale_factor()).round().max(1.) as u32;
            let image = raster(icon, color, device_px, cx);
            let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
        },
    )
    .size(px(side))
    .flex_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn icons_are_rasterized_at_the_size_they_are_shown(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            for px in [18, 23, 36] {
                let image = raster(Icon::Camera, gpui::white(), px, cx);
                let size = image.size(0);
                assert_eq!((size.width.0, size.height.0), (px as i32, px as i32));
            }
        });
    }
}
