//! Buttons answer the pointer: they lighten under it and dim while
//! pressed, so a click visibly lands (Will: "buttons are still generally
//! lacking feedback").

use gpui::{
    AppContext, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, PlatformInput, point, px,
    size,
};
use std::sync::Arc;
use vo_core::osinfo::OsDb;
use vo_snap::SnapContext;
use vo_ui::theme::UI_FONT;
use vo_ui::wizard::{NewVmWizard, WizardHost};

fn wizard(_: &mut gpui::Window, cx: &mut gpui::App) -> gpui::Entity<NewVmWizard> {
    vo_ui::init_components(cx);
    let host = WizardHost {
        index: 0,
        label: "This computer".into(),
        local: true,
        caps: vo_ui::fixtures::modern_caps(),
        resources: vo_ui::fixtures::local_resources(),
        vm_names: vec![],
    };
    cx.new(|cx| NewVmWizard::new(Arc::new(OsDb::builtin()), vec![host], 0, cx))
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

fn moved(x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: point(px(x), px(y)),
        pressed_button: None,
        modifiers: Modifiers::none(),
    })
}

fn pressed(x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: point(px(x), px(y)),
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    })
}

/// The colour just inside a button's left edge, clear of its label.
fn fill(img: &image::RgbaImage, x: f32, y: f32) -> [u8; 4] {
    img.get_pixel((x * 2.) as u32, (y * 2.) as u32).0
}

#[test]
fn buttons_lighten_under_the_pointer_and_dim_when_pressed() {
    // The New VM wizard's Next (primary) and Cancel buttons, 920x620.
    let at = size(px(920.), px(620.));
    for (name, x, y) in [("Next", 766., 590.), ("Cancel", 836., 590.)] {
        let rest = snap().render(at, wizard);
        let over = snap().render_after(at, wizard, vec![moved(x + 10., y)]);
        let down = snap().render_after(at, wizard, vec![moved(x + 10., y), pressed(x + 10., y)]);
        assert_ne!(fill(&rest, x, y), fill(&over, x, y), "{name}: hover shows");
        assert_ne!(fill(&over, x, y), fill(&down, x, y), "{name}: press shows");
    }
}
