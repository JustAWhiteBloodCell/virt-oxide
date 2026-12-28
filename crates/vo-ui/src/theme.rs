//! Colours, type and spacing from the mockups. One place, so a light theme
//! later is a second `Theme` value, not a hunt through views.

use gpui::{App, Global, Hsla, Pixels, px, rgb};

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
    /// Secondary text on a selected row.
    pub selection_muted: Hsla,
    pub info_bg: Hsla,
    pub info_border: Hsla,
    pub info_text: Hsla,
    pub warn_bg: Hsla,
    pub warn_border: Hsla,
    pub warn_text: Hsla,
    /// Settings a running VM takes at once: their marks, and the note
    /// saying so (background, border, text).
    pub hot: Hsla,
    pub hot_bg: Hsla,
    pub hot_border: Hsla,
    pub hot_text: Hsla,
    /// Settings a running VM only takes at its next power on.
    pub cold: Hsla,
    /// The backgrounds of settings a running VM takes at once, and of
    /// those it takes at its next power on.
    pub hot_tint: Hsla,
    pub cold_tint: Hsla,
    pub ok: Hsla,
    pub paused: Hsla,
    pub off: Hsla,
    pub gpu_badge_bg: Hsla,
    pub gpu_badge_text: Hsla,
    /// Errors that block (host checks, failed actions).
    pub fail: Hsla,
    /// Diff lines: (background, text).
    pub diff_removed: (Hsla, Hsla),
    pub diff_added: (Hsla, Hsla),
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
            selection_muted: rgb(0xaebbd8).into(),
            info_bg: rgb(0x14203a).into(),
            info_border: rgb(0x2f4a7a).into(),
            info_text: rgb(0xcfe0ff).into(),
            warn_bg: rgb(0x2a2213).into(),
            warn_border: rgb(0x5b4718).into(),
            warn_text: rgb(0xf3d38a).into(),
            hot: rgb(0xd29560).into(),
            hot_bg: rgb(0x261d15).into(),
            hot_border: rgb(0x654529).into(),
            hot_text: rgb(0xf1cfae).into(),
            cold: rgb(0x6c9bd2).into(),
            hot_tint: Hsla::from(rgb(0xe8803a)).alpha(0.22),
            cold_tint: Hsla::from(rgb(0x6c9bd2)).alpha(0.14),
            ok: rgb(0x4ade80).into(),
            paused: rgb(0xfbbf24).into(),
            off: rgb(0x6b7280).into(),
            gpu_badge_bg: rgb(0x3b2f63).into(),
            gpu_badge_text: rgb(0xc9b8ff).into(),
            fail: rgb(0xf87171).into(),
            diff_removed: (rgb(0x3a1d22).into(), rgb(0xffb4bc).into()),
            diff_added: (rgb(0x16321f).into(), rgb(0xa6f0bd).into()),
        }
    }

    /// The same layout in light colours: white panels on a cool grey,
    /// one blue for focus and selection.
    pub fn light() -> Self {
        Self {
            bg: rgb(0xf4f5f7).into(),
            bg_sunken: rgb(0xe8eaee).into(),
            chrome: rgb(0xffffff).into(),
            panel: rgb(0xeef0f3).into(),
            surface: rgb(0xffffff).into(),
            border: rgb(0xdfe2e8).into(),
            border_strong: rgb(0xc3c9d3).into(),
            text: rgb(0x16191f).into(),
            text_body: rgb(0x343a46).into(),
            text_muted: rgb(0x687180).into(),
            accent: rgb(0x2f6fe0).into(),
            accent_strong: rgb(0x2a63cc).into(),
            link: rgb(0x1f5bd0).into(),
            selection: rgb(0x3a74e2).into(),
            selection_muted: rgb(0xd9e5ff).into(),
            info_bg: rgb(0xe9f0ff).into(),
            info_border: rgb(0xb5cbf7).into(),
            info_text: rgb(0x1c3a78).into(),
            warn_bg: rgb(0xfff6df).into(),
            warn_border: rgb(0xedcf86).into(),
            warn_text: rgb(0x6e4a00).into(),
            hot: rgb(0xc0763a).into(),
            hot_bg: rgb(0xfdf2e7).into(),
            hot_border: rgb(0xecc49f).into(),
            hot_text: rgb(0x6b3c14).into(),
            cold: rgb(0x4677b8).into(),
            hot_tint: Hsla::from(rgb(0xf0883a)).alpha(0.2),
            cold_tint: Hsla::from(rgb(0x4677b8)).alpha(0.14),
            ok: rgb(0x16a34a).into(),
            paused: rgb(0xd28a06).into(),
            off: rgb(0x9aa1ad).into(),
            gpu_badge_bg: rgb(0xece6ff).into(),
            gpu_badge_text: rgb(0x5b3cc4).into(),
            fail: rgb(0xd92d2d).into(),
            diff_removed: (rgb(0xffe4e6).into(), rgb(0x8f1d2b).into()),
            diff_added: (rgb(0xdcf7e4).into(), rgb(0x14532d).into()),
        }
    }

    pub fn for_appearance(a: Appearance) -> Self {
        match a {
            Appearance::Dark => Self::dark(),
            Appearance::Light => Self::light(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    Dark,
    Light,
}

impl Appearance {
    /// As the settings file spells it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

/// What Preferences > Workspace > Appearance is set to: a look, or
/// whatever the desktop uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    /// Light or dark as the desktop is, and changing when it does.
    System,
    Light,
    #[default]
    Dark,
}

impl ThemeChoice {
    pub fn all() -> [Self; 3] {
        [Self::System, Self::Light, Self::Dark]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Use system setting",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// As the settings file spells it (`theme = system|light|dark`).
    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::all().into_iter().find(|c| c.name() == name)
    }
}

impl From<Appearance> for ThemeChoice {
    fn from(a: Appearance) -> Self {
        match a {
            Appearance::Dark => Self::Dark,
            Appearance::Light => Self::Light,
        }
    }
}

struct ActiveChoice(ThemeChoice);

impl Global for ActiveChoice {}

/// The appearance setting (dark unless set).
pub fn choice(cx: &App) -> ThemeChoice {
    cx.try_global::<ActiveChoice>()
        .map(|a| a.0)
        .unwrap_or_default()
}

/// The desktop's light or dark setting.
pub fn system_appearance(cx: &App) -> Appearance {
    match cx.window_appearance() {
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => Appearance::Dark,
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => Appearance::Light,
    }
}

/// The look in use: the one chosen, or the desktop's.
pub fn appearance(cx: &App) -> Appearance {
    match choice(cx) {
        ThemeChoice::System => system_appearance(cx),
        ThemeChoice::Light => Appearance::Light,
        ThemeChoice::Dark => Appearance::Dark,
    }
}

/// The colours every view draws with, read at each render.
pub fn active(cx: &App) -> Theme {
    Theme::for_appearance(appearance(cx))
}

/// Switches every window to `a`, text inputs included.
pub fn set_appearance(a: Appearance, cx: &mut App) {
    set_choice(a.into(), cx);
}

/// Uses `c` from now on, in every window.
pub fn set_choice(c: ThemeChoice, cx: &mut App) {
    cx.set_global(ActiveChoice(c));
    refresh(cx);
}

/// Redraws in the look now in use: after a change of setting, or of the
/// desktop's look while following it.
pub fn refresh(cx: &mut App) {
    let mode = match appearance(cx) {
        Appearance::Dark => gpui_component::ThemeMode::Dark,
        Appearance::Light => gpui_component::ThemeMode::Light,
    };
    if cx.has_global::<gpui_component::Theme>() {
        gpui_component::Theme::change(mode, None, cx);
    }
    cx.refresh_windows();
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
