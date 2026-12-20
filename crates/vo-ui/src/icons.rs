//! Toolbar icons: Lucide (ISC, see `assets/icons/`), drawn from their SVG
//! in the theme's colour. Rasterized once per icon and colour, without
//! an asset source, so screenshot tests draw them like the app does.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, Hsla, ImageSource, IntoElement, ObjectFit, RenderImage, Styled, StyledImage, img, px,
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
        }
    }
}

thread_local! {
    static CACHE: RefCell<HashMap<(Icon, u32), Arc<RenderImage>>> = RefCell::default();
}

fn hex(color: Hsla) -> (String, u32) {
    let c = gpui::Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    let rgb = (byte(c.r) << 16) | (byte(c.g) << 8) | byte(c.b);
    let alpha = byte(c.a);
    (format!("#{rgb:06x}"), (rgb << 8) | alpha)
}

/// `icon` at `size` px in `color`.
pub fn icon(icon: Icon, size: f32, color: Hsla, cx: &App) -> impl IntoElement + use<> {
    let (rgb, key) = hex(color);
    let image = CACHE.with(|c| {
        c.borrow_mut()
            .entry((icon, key))
            .or_insert_with(|| {
                let svg = icon.svg().replace("currentColor", &rgb).replace(
                    "stroke-width=\"2\"",
                    &format!("stroke-width=\"2\" stroke-opacity=\"{}\"", color.a),
                );
                cx.svg_renderer()
                    .render_single_frame(svg.as_bytes(), 2.)
                    .expect("bundled icons are valid SVG")
            })
            .clone()
    });
    img(ImageSource::Render(image))
        .size(px(size))
        .flex_none()
        .object_fit(ObjectFit::Contain)
}
