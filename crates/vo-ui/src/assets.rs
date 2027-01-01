//! Fonts bundled with the app, so it looks the same everywhere and so
//! screenshot tests never depend on what fonts a machine has.

use std::borrow::Cow;

/// The asset source the app runs with: the SVGs gpui-component draws its
/// own icons from, such as the buttons of a text editor's find bar (Ctrl+F).
/// Without it GPUI draws those icons as nothing.
pub use gpui_kit_assets::Assets as ComponentIcons;

pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    macro_rules! font {
        ($file:literal) => {
            Cow::Borrowed(
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../assets/fonts/",
                    $file
                ))
                .as_slice(),
            )
        };
    }
    vec![
        font!("Inter-Regular.ttf"),
        font!("Inter-Medium.ttf"),
        font!("Inter-SemiBold.ttf"),
        font!("Inter-Bold.ttf"),
        font!("JetBrainsMono-Regular.ttf"),
        font!("JetBrainsMono-Medium.ttf"),
    ]
}
