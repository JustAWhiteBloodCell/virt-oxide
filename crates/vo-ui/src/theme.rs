//! Colours, type and spacing from the mockups. One place, so a light theme
//! later is a second `Theme` value, not a hunt through views.

use gpui::{Hsla, Pixels, px, rgb};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub bg: Hsla,
    pub bg_sunken: Hsla,
    pub chrome: Hsla,
    pub panel: Hsla,
    pub surface: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text_body: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_strong: Hsla,
    pub link: Hsla,
    pub selection: Hsla,
    pub info_bg: Hsla,
    pub info_border: Hsla,
    pub info_text: Hsla,
    pub warn_bg: Hsla,
    pub warn_border: Hsla,
    pub warn_text: Hsla,
    pub ok: Hsla,
    pub paused: Hsla,
    pub off: Hsla,
    pub gpu_badge_bg: Hsla,
    pub gpu_badge_text: Hsla,
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            bg: rgb(0x15171c).into(),
            bg_sunken: rgb(0x0c0d10).into(),
            chrome: rgb(0x101216).into(),
            panel: rgb(0x181a20).into(),
            surface: rgb(0x1a1d23).into(),
            border: rgb(0x23262d).into(),
            border_strong: rgb(0x363b46).into(),
            text: rgb(0xe6e9ef).into(),
            text_body: rgb(0xc9ced8).into(),
            text_muted: rgb(0x8b93a3).into(),
            accent: rgb(0x4f8cff).into(),
            accent_strong: rgb(0x3b6fe0).into(),
            link: rgb(0x8ab4ff).into(),
            selection: rgb(0x2a3550).into(),
            info_bg: rgb(0x14203a).into(),
            info_border: rgb(0x2f4a7a).into(),
            info_text: rgb(0xcfe0ff).into(),
            warn_bg: rgb(0x2a2213).into(),
            warn_border: rgb(0x5b4718).into(),
            warn_text: rgb(0xf3d38a).into(),
            ok: rgb(0x4ade80).into(),
            paused: rgb(0xfbbf24).into(),
            off: rgb(0x6b7280).into(),
            gpu_badge_bg: rgb(0x3b2f63).into(),
            gpu_badge_text: rgb(0xc9b8ff).into(),
        }
    }
}

pub const UI_FONT: &str = "Inter";
pub const MONO_FONT: &str = "JetBrains Mono";

pub fn text_sm() -> Pixels {
    px(13.)
}
pub fn text_xs() -> Pixels {
    px(12.)
}
pub fn text_caps() -> Pixels {
    px(11.)
}
