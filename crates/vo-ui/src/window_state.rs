//! The main window's size, place and maximized state, remembered between
//! runs as VMware does: `window = windowed|maximized X Y W H` in the
//! settings file.

use gpui::{Bounds, WindowBounds, point, px, size};

/// The settings key.
pub const KEY: &str = "window";

/// `bounds` as the settings file keeps it. Full screen is remembered as
/// maximized: the next start shouldn't cover the screen.
pub fn encode(bounds: &WindowBounds) -> String {
    let (kind, b) = match bounds {
        WindowBounds::Windowed(b) => ("windowed", b),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => ("maximized", b),
    };
    format!(
        "{kind} {} {} {} {}",
        f32::from(b.origin.x).round(),
        f32::from(b.origin.y).round(),
        f32::from(b.size.width).round(),
        f32::from(b.size.height).round()
    )
}

/// The bounds [`encode`] wrote, or `None` for anything else (an old or
/// hand-edited file), so the window falls back to its default.
pub fn decode(text: &str) -> Option<WindowBounds> {
    let mut parts = text.split_whitespace();
    let kind = parts.next()?;
    let n: Vec<f32> = parts.map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [x, y, w, h] = n[..] else {
        return None;
    };
    // A window too small to use was a mistake, not a choice.
    if w < 400. || h < 300. {
        return None;
    }
    let b = Bounds {
        origin: point(px(x), px(y)),
        size: size(px(w), px(h)),
    };
    match kind {
        "windowed" => Some(WindowBounds::Windowed(b)),
        "maximized" => Some(WindowBounds::Maximized(b)),
        _ => None,
    }
}
