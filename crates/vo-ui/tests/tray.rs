//! Minimize to Tray: the window goes, the app keeps running (consoles,
//! open tabs), and the tray brings the same window back.

use gpui::{Modifiers, TestAppContext, WindowOptions};
use vo_ui::fixtures;
use vo_ui::main_window::MainWindow;

#[gpui::test]
fn the_window_hides_to_the_tray_and_comes_back_as_it_was(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(vo_ui::init_components);
    let (view, vcx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_tray(true, cx);
        w
    });
    view.update(vcx, |w, cx| w.request_open(0, "win11-dev", cx));
    vcx.run_until_parked();
    // File > Minimize to Tray.
    let file = vcx.debug_bounds("menu-file").expect("menu bar");
    vcx.simulate_click(file.center(), Modifiers::none());
    vcx.run_until_parked();
    let item = vcx
        .debug_bounds("menu-item-minimize-to-tray")
        .expect("the item is in File");
    vcx.simulate_click(item.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.windows().is_empty(), "the window is gone");
    // Its state lives on, and the tray opens it again.
    let tabs = view.read_with(cx, |w, _| w.tab_titles().join(","));
    assert_eq!(tabs, "Home,win11-dev");
    let back = view.clone();
    let opened = cx.update(|cx| cx.open_window(WindowOptions::default(), |_, _| back));
    cx.run_until_parked();
    drop(opened);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(view.read_with(cx, |w, _| w.tab_titles().join(",")), tabs);
}

#[gpui::test]
fn without_a_tray_the_window_stays(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, vcx) = cx.add_window_view(|_, cx| MainWindow::new(fixtures::demo_hosts(), cx));
    view.update_in(vcx, |w, window, _| w.hide_to_tray(window));
    vcx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "nowhere to bring it back from");
}

/// The tray icon is a one-colour glyph like the panel's other icons, not
/// the full-colour app icon, and it is drawn with fills alone: GNOME's
/// symbolic recolouring paints every shape's fill, so a stroked outline
/// would come out as a solid blob.
#[test]
fn the_tray_icon_is_a_monochrome_glyph_the_panel_can_recolour() {
    use vo_ui::desktop_entry::TRAY_GLYPH;
    assert_eq!(vo_ui::TRAY_ICON, format!("{}-symbolic", vo_ui::APP_ID));
    for banned in ["Gradient", "stroke", "opacity", "<image", "<mask", "rgb("] {
        assert!(!TRAY_GLYPH.contains(banned), "the glyph has {banned}");
    }
    // Its one colour is the panel's text colour: KDE's stylesheet class,
    // with the default only in the stylesheet itself.
    let body = TRAY_GLYPH
        .split_once("</style>")
        .expect("KDE colour-scheme stylesheet")
        .1;
    assert!(!body.contains('#'), "a fixed colour outside the stylesheet");
    let shapes = body.matches("<path").count();
    assert!(shapes > 0);
    assert_eq!(body.matches("fill=\"currentColor\"").count(), shapes);
    assert_eq!(body.matches("class=\"ColorScheme-Text\"").count(), shapes);
    assert!(
        TRAY_GLYPH.contains("viewBox=\"0 0 16 16\""),
        "drawn on 16 px"
    );
}

/// The glyph as panels show it: light on a dark panel, dark on a light
/// one, at the sizes panels use.
#[test]
fn tray_glyph() {
    use gpui::{IntoElement, ParentElement, Render, Styled, div, px, rgb};
    use vo_ui::icons::{Icon, icon_element};

    struct Panels;
    impl Render for Panels {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let bar = |bg: u32, fg: u32| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .px(px(16.))
                    .h(px(48.))
                    .bg(rgb(bg))
                    .children(
                        [16., 22., 24., 32.]
                            .map(|s| icon_element(Icon::TrayGlyph, s, rgb(fg).into())),
                    )
            };
            div()
                .size_full()
                .child(bar(0x1e1e1e, 0xeeeeee))
                .child(bar(0xf2f2f2, 0x232629))
        }
    }
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(px(200.), px(96.)), |_, _| Panels);
    vo_snap::assert_snapshot!("tray_glyph", image);
}
