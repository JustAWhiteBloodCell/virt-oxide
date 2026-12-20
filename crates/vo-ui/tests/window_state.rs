//! The main window comes back at the size and place it was left (Will:
//! "it should also try to remember its last window size").

use gpui::{Bounds, TestAppContext, WindowBounds, point, px, size};
use vo_ui::main_window::MainWindow;
use vo_ui::window_state::{KEY, decode, encode};

#[test]
fn bounds_round_trip_through_the_settings_file() {
    let b = Bounds {
        origin: point(px(120.), px(80.)),
        size: size(px(1400.), px(900.)),
    };
    for w in [WindowBounds::Windowed(b), WindowBounds::Maximized(b)] {
        assert_eq!(decode(&encode(&w)), Some(w));
    }
    assert_eq!(
        encode(&WindowBounds::Fullscreen(b)),
        "maximized 120 80 1400 900"
    );
    for bad in [
        "",
        "windowed 1 2 3",
        "tiled 0 0 800 600",
        "windowed 0 0 20 20",
    ] {
        assert_eq!(decode(bad), None, "{bad:?}");
    }
}

#[gpui::test]
fn resizing_the_window_is_remembered(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let dir = std::env::temp_dir().join(format!("vo-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = vo_core::prefs::Prefs::at(dir.join("settings"));
    let p = prefs.clone();
    let (_view, cx) = cx.add_window_view(move |window, cx| {
        let mut w = MainWindow::new(Vec::new(), cx);
        w.set_prefs(p);
        w.remember_window_bounds(window, cx);
        w
    });
    cx.simulate_resize(size(px(1111.), px(777.)));
    cx.run_until_parked();
    let saved = prefs.get(KEY).expect("saved");
    let b = decode(&saved).expect("readable").get_bounds();
    assert_eq!(b.size, size(px(1111.), px(777.)), "{saved}");
}

fn connector() -> vo_ui::main_window::Connector {
    std::rc::Rc::new(|uri: &str| {
        let uri = uri.to_owned();
        Box::new(move || {
            Ok(Box::new(
                vo_libvirt::FakeHypervisor::new(uri.clone())
                    .with_domain(
                        &vo_ui::fixtures::minimal_domain("web"),
                        vo_model::PowerState::ShutOff,
                    )
                    .with_domain(
                        &vo_ui::fixtures::minimal_domain("db"),
                        vo_model::PowerState::ShutOff,
                    ),
            ) as Box<dyn vo_libvirt::Hypervisor>)
        })
    })
}

fn wait<T: 'static>(
    view: &gpui::Entity<T>,
    cx: &mut gpui::VisualTestContext,
    what: &str,
    f: impl Fn(&T) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !view.read_with(cx, |v, _| f(v)) {
        assert!(std::time::Instant::now() < deadline, "{what}");
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[gpui::test]
fn open_tabs_come_back_at_the_next_start(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(vo_ui::init_components);
    let dir = std::env::temp_dir().join(format!("vo-tabs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = vo_core::prefs::Prefs::at(dir.join("settings"));
    fn start<'a>(
        cx: &'a mut TestAppContext,
        prefs: &vo_core::prefs::Prefs,
    ) -> (gpui::Entity<MainWindow>, &'a mut gpui::VisualTestContext) {
        let p = prefs.clone();
        cx.add_window_view(move |_, cx| {
            let mut w = MainWindow::new(Vec::new(), cx);
            w.set_prefs(p);
            w.set_connector(connector());
            w.add_host("qemu:///system", false, cx);
            w
        })
    }
    let (view, vcx) = start(cx, &prefs);
    wait(&view, vcx, "connected", |w| !w.hosts()[0].vms.is_empty());
    view.update(vcx, |w, cx| {
        w.request_open(0, "web", cx);
        w.request_open(0, "db", cx);
        w.close_tab(0, cx);
    });
    // The next start: only "db" was left open.
    let (view, vcx) = start(cx, &prefs);
    wait(&view, vcx, "the tab comes back", |w| {
        w.tab_titles().len() == 2
    });
    assert_eq!(
        view.read_with(vcx, |w, _| w.tab_titles().join(",")),
        "Home,db"
    );
    assert_eq!(
        view.read_with(vcx, |w, _| w.active_tab_title().to_owned()),
        "Home",
        "it opens on Home"
    );
}
