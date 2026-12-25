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

/// Records what the window asks of the tray icon.
#[derive(Default)]
struct FakeIcon {
    up: std::cell::Cell<bool>,
    /// The desktop shows tray icons.
    shown: bool,
}

impl vo_ui::main_window::TrayControl for FakeIcon {
    fn put_up(&self) -> bool {
        if self.shown {
            self.up.set(true);
        }
        self.shown
    }

    fn take_down(&self) {
        self.up.set(false);
    }
}

fn with_icon(
    cx: &mut TestAppContext,
    tag: &str,
    settings: &str,
    shown: bool,
) -> (
    gpui::Entity<MainWindow>,
    std::rc::Rc<FakeIcon>,
    std::path::PathBuf,
) {
    cx.update(vo_ui::init_components);
    let dir = std::env::temp_dir().join(format!("vo-tray-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings"), settings).unwrap();
    let prefs = vo_core::prefs::Prefs::at(dir.join("settings"));
    let icon = std::rc::Rc::new(FakeIcon {
        up: std::cell::Cell::new(shown),
        shown,
    });
    let control = icon.clone();
    let (view, _) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_prefs(prefs);
        w.set_tray(shown, cx);
        w.set_tray_control(control);
        w.window_opened();
        w
    });
    (view, icon, dir)
}

#[gpui::test]
fn by_default_the_icon_stays_up_and_closing_keeps_the_app_running(cx: &mut TestAppContext) {
    use vo_ui::main_window::OnClose;
    let (view, icon, dir) = with_icon(cx, "default", "", true);
    assert!(icon.up.get(), "the icon is up with the window open");
    let closing = view.update(cx, |w, _| w.window_closing());
    assert_eq!(closing, OnClose::KeepRunning);
    assert!(icon.up.get());
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn the_icon_can_show_only_while_the_window_is_closed(cx: &mut TestAppContext) {
    use vo_ui::main_window::OnClose;
    let (view, icon, dir) = with_icon(cx, "hidden", "tray_icon = while_hidden\n", true);
    assert!(!icon.up.get(), "no icon while the window is open");
    // Closing it puts the icon up to bring it back with.
    let closing = view.update(cx, |w, _| w.window_closing());
    assert_eq!(closing, OnClose::KeepRunning);
    assert!(icon.up.get());
    // Opened again from the icon (or by launching virt-oxide again).
    view.update(cx, |w, _| w.window_opened());
    assert!(!icon.up.get());
    // File > Minimize to Tray does the same.
    let main = cx.windows()[0];
    gpui::AppContext::update_window(cx, main, |_, window, cx| {
        view.update(cx, |w, _| w.hide_to_tray(window));
    })
    .unwrap();
    cx.run_until_parked();
    assert!(icon.up.get());
    assert!(cx.windows().is_empty(), "the window is gone");
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn closing_the_window_can_quit(cx: &mut TestAppContext) {
    use vo_ui::main_window::OnClose;
    let (view, icon, dir) = with_icon(cx, "quit", "close_window = quit\n", true);
    assert_eq!(view.update(cx, |w, _| w.window_closing()), OnClose::Quit);
    assert!(icon.up.get(), "the icon still shows while running");
    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn closing_quits_when_the_desktop_shows_no_tray_icons(cx: &mut TestAppContext) {
    use vo_ui::main_window::OnClose;
    let (view, _icon, dir) = with_icon(cx, "none", "tray_icon = while_hidden\n", false);
    assert_eq!(
        view.update(cx, |w, _| w.window_closing()),
        OnClose::Quit,
        "nothing to bring it back from"
    );
    let _ = std::fs::remove_dir_all(dir);
}
