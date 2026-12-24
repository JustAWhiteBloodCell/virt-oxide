//! Popping a VM tab out into a window of its own, and bringing it back:
//! a real host worker on the fake hypervisor, whose VMs serve a fake VNC
//! desktop.

use std::time::{Duration, Instant};

use gpui::AppContext as _;
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use vo_core::library::{HostKind, HostNode};
use vo_libvirt::{FakeHypervisor, Hypervisor};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::fixtures;
use vo_ui::main_window::MainWindow;
use vo_ui::pop_out::PopOutWindow;
use vo_ui::theme::UI_FONT;
use vo_vnc::fake::Input;

fn window(
    h: FakeHypervisor,
    cx: &mut TestAppContext,
) -> (Entity<MainWindow>, &mut VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(vo_ui::bind_keys);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(
            vec![HostNode::connecting("This computer", HostKind::System)],
            cx,
        );
        w.attach_worker(
            0,
            move || Ok(Box::new(h.clone()) as Box<dyn Hypervisor>),
            None,
            cx,
        );
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    (view, cx)
}

fn wait_until(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if f(cx) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens win11-dev (running) and waits for its console to show a picture.
fn open_console(view: &Entity<MainWindow>, cx: &mut VisualTestContext) {
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(cx, "console picture", |cx| {
        view.read_with(cx, |w, cx| {
            w.active_console().is_some_and(|c| c.read(cx).has_picture())
        })
    });
}

/// Pops the open tab out and returns its window's test context.
fn pop_out(view: &Entity<MainWindow>, cx: &mut VisualTestContext) -> VisualTestContext {
    cx.debug_bounds("tool-pop-out").expect("pop-out button");
    let at = cx.debug_bounds("tool-pop-out").unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    let handle = view
        .read_with(cx, |w, _| w.popped_out(0, "win11-dev"))
        .expect("popped out");
    VisualTestContext::from_window(handle.into(), cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id}"))
        .center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn popping_out_moves_the_console_into_its_own_window(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let before = cx.windows().len();
    let mut pop = pop_out(&view, cx);
    assert_eq!(cx.windows().len(), before + 1, "a new window");
    // The tab stays, saying where its VM went.
    assert_eq!(
        view.read_with(cx, |w, _| w
            .tab_titles()
            .iter()
            .map(|t| t.to_string())
            .collect::<Vec<_>>()),
        ["Home", "win11-dev"]
    );
    assert!(view.read_with(cx, |w, _| w.active_console()).is_none());
    assert!(cx.debug_bounds("popped-out").is_some());
    assert!(cx.debug_bounds("console").is_none());
    // The pop-out shows the live console.
    assert!(pop.debug_bounds("console").is_some());
    let handle = view
        .read_with(cx, |w, _| w.popped_out(0, "win11-dev"))
        .unwrap();
    assert_eq!(
        handle
            .update(cx, |p, _, _| vo_ui::pop_out::title(p.name()))
            .unwrap(),
        "win11-dev · virt-oxide"
    );
}

#[gpui::test]
fn the_pop_out_sends_ctrl_alt_del_to_its_guest(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let mut pop = pop_out(&view, cx);
    click(&mut pop, "pop-ctrl-alt-del");
    let start = Instant::now();
    while !h.console_input("win11-dev").contains(&Input::Key {
        down: true,
        keysym: 0xffff,
    }) {
        assert!(start.elapsed() < Duration::from_secs(5), "no Ctrl+Alt+Del");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn the_pop_out_says_how_to_send_input_and_take_it_back(cx: &mut TestAppContext) {
    // Will: "the popout window also needs to have a little thing saying
    // the ctrl+alt or whatever hotkey ting". The pop-out shows the main
    // window's status-bar hint for its console.
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let mut pop = pop_out(&view, cx);
    let hint = |cx: &mut VisualTestContext| {
        view.read_with(cx, |w, cx| {
            let c = w.console_of(0, "win11-dev").expect("console");
            w.input_hint(c.read(cx), cx)
        })
    };
    let shown = pop
        .debug_bounds("pop-console-hint")
        .expect("the hint under the pop-out's console");
    assert!(shown.size.width > px(0.));
    assert_eq!(
        hint(cx),
        "Click in the console, type, or press Ctrl+G to send input to the VM"
    );

    let b = pop.debug_bounds("console").unwrap();
    pop.simulate_click(b.center(), gpui::Modifiers::none());
    pop.run_until_parked();
    let said = hint(cx);
    assert!(said.starts_with("Keyboard goes to the VM"), "{said}");
    assert!(said.contains("Press Ctrl+Alt"), "{said}");
    assert!(pop.debug_bounds("pop-console-hint").is_some());

    pop.simulate_modifiers_change(gpui::Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    pop.simulate_modifiers_change(gpui::Modifiers::none());
    assert_eq!(
        hint(cx),
        "Click in the console, type, or press Ctrl+G to send input to the VM"
    );
}

#[gpui::test]
fn bring_back_returns_the_console_to_its_tab(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let mut pop = pop_out(&view, cx);
    let windows = cx.windows().len();
    click(&mut pop, "pop-dock");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), windows - 1, "the pop-out closed");
    assert!(
        view.read_with(cx, |w, _| w.popped_out(0, "win11-dev"))
            .is_none()
    );
    assert!(view.read_with(cx, |w, _| w.active_console()).is_some());
    assert!(cx.debug_bounds("console").is_some());
}

#[gpui::test]
fn closing_the_pop_out_window_brings_the_vm_back(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let mut pop = pop_out(&view, cx);
    assert!(pop.simulate_close(), "the window may close");
    cx.run_until_parked();
    assert!(
        view.read_with(cx, |w, _| w.popped_out(0, "win11-dev"))
            .is_none()
    );
    assert!(view.read_with(cx, |w, _| w.active_console()).is_some());
}

#[gpui::test]
fn closing_the_tab_closes_its_pop_out(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let _pop = pop_out(&view, cx);
    let windows = cx.windows().len();
    view.update(cx, |w, cx| w.close_tab(0, cx));
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), windows - 1);
}

#[gpui::test]
fn the_tab_can_show_its_window_or_bring_it_back(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let _pop = pop_out(&view, cx);
    click(cx, "popped-out-dock");
    assert!(
        view.read_with(cx, |w, _| w.popped_out(0, "win11-dev"))
            .is_none()
    );
    assert!(cx.debug_bounds("console").is_some());
}

#[gpui::test]
fn a_powered_off_vm_pops_out_with_a_power_on_button(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    cx.run_until_parked();
    let at = cx.debug_bounds("tool-pop-out").unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    let handle = view
        .read_with(cx, |w, _| w.popped_out(0, "arch-gpu"))
        .expect("popped out");
    let mut pop = VisualTestContext::from_window(handle.into(), cx);
    assert!(pop.debug_bounds("pop-powered-off").is_some());
    // No console, so no hint about its input.
    assert!(pop.debug_bounds("pop-console-hint").is_none());
    click(&mut pop, "pop-power-on");
    // Powering on from the pop-out opens the console there.
    wait_until(&mut pop, "console in the pop-out", |pop| {
        pop.debug_bounds("console").is_some()
    });
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

/// Keeps the main window alive next to the pop-out it feeds.
struct Both {
    _main: Entity<MainWindow>,
    pop: Entity<PopOutWindow>,
}

impl gpui::Render for Both {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        self.pop.clone()
    }
}

/// win11-dev's console, popped out.
#[test]
fn pop_out_window() {
    let mut s = snap();
    let h = fixtures::local_system();
    let image = s.render_view(size(px(1024.), px(700.)), move |_, cx| {
        let main = cx.new(|cx| {
            let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
            w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
            let stream = h.open_graphics("win11-dev").unwrap();
            w.apply(
                0,
                vo_core::host::HostEvent::Console {
                    name: "win11-dev".into(),
                    socket: vo_core::console::GraphicsSocket::new(stream),
                },
                cx,
            );
            let console = w.active_console().expect("console opened");
            let start = Instant::now();
            while !console.read(cx).has_picture() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
            w
        });
        let pop = cx.new(|cx| PopOutWindow::new(main.downgrade(), 0, "win11-dev".into(), cx));
        Both { _main: main, pop }
    });
    assert_snapshot!("pop_out_window", image);
}

#[gpui::test]
fn a_vms_window_comes_back_at_its_last_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(vo_ui::bind_keys);
    let dir = std::env::temp_dir().join(format!("vo-popout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = vo_core::prefs::Prefs::at(dir.join("settings"));
    let key = "pop_out qemu:///system win11-dev";
    prefs.set(key, "windowed 40 50 900 640");
    let p = prefs.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(Vec::new(), cx);
        w.set_prefs(p);
        w.set_connector(std::rc::Rc::new(|_: &str| {
            Box::new(|| Ok(Box::new(fixtures::local_system()) as Box<dyn Hypervisor>))
        }));
        w.add_host("qemu:///system", false, cx);
        w
    });
    open_console(&view, cx);
    let mut pwin = pop_out(&view, cx);
    let size_now = pwin.update(|window, _| window.window_bounds().get_bounds().size);
    assert_eq!(size_now, size(px(900.), px(640.)), "where it was left");
    pwin.simulate_resize(size(px(1000.), px(700.)));
    pwin.run_until_parked();
    let saved = prefs.get(key).unwrap();
    assert!(saved.ends_with("1000 700"), "{saved}");
}

fn right_click(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id}"))
        .center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn right_clicking_a_tab_pops_it_out_and_brings_it_back(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    // Pop out a tab that isn't the one showing.
    view.update(cx, |w, cx| w.select_tab(None, cx));
    cx.run_until_parked();
    let before = cx.windows().len();
    right_click(cx, "tab-0");
    click(cx, "tab-menu-pop-out");
    assert_eq!(cx.windows().len(), before + 1, "a new window");
    let handle = view
        .read_with(cx, |w, _| w.popped_out(0, "win11-dev"))
        .expect("popped out");
    let mut pop = VisualTestContext::from_window(handle.into(), cx);
    assert!(pop.debug_bounds("console").is_some());
    // The same item brings it back.
    right_click(cx, "tab-0");
    click(cx, "tab-menu-pop-out");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), before, "the pop-out closed");
    assert!(
        view.read_with(cx, |w, _| w.popped_out(0, "win11-dev"))
            .is_none()
    );
    assert_eq!(
        view.read_with(cx, |w, _| w.active_tab_title().to_owned()),
        "win11-dev"
    );
}

#[gpui::test]
fn bringing_a_console_back_after_closing_the_main_window_reopens_it(cx: &mut TestAppContext) {
    // Will: only the pop-out was open (the main window closed to the
    // tray), and its "bring back to tab" button made the app quit and
    // crash. The console goes back to its tab in the main window, which
    // opens again, as the tray opens it.
    let (view, cx) = window(fixtures::local_system(), cx);
    view.update(cx, |w, cx| w.set_tray(true, cx));
    let shown = std::rc::Rc::new(std::cell::Cell::new(0));
    let opens = shown.clone();
    let main = view.clone();
    view.update(cx, |w, _| {
        w.set_show_window(std::rc::Rc::new(move |cx: &mut gpui::App| {
            opens.set(opens.get() + 1);
            let main = main.clone();
            cx.open_window(gpui::WindowOptions::default(), |_, _| main)
                .detach();
        }))
    });
    open_console(&view, cx);
    let mut pop = pop_out(&view, cx);
    cx.update(|window, cx| view.update(cx, |w, _| w.hide_to_tray(window)));
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "only the pop-out is open");

    click(&mut pop, "pop-dock");
    cx.run_until_parked();
    assert_eq!(shown.get(), 1, "the main window opens again");
    let windows = cx.windows();
    assert_eq!(windows.len(), 1, "the pop-out closed");
    assert!(
        view.read_with(cx, |w, _| w.popped_out(0, "win11-dev"))
            .is_none()
    );
    let mut main = VisualTestContext::from_window(windows[0], cx);
    main.run_until_parked();
    assert_eq!(
        view.read_with(&main, |w, _| w.active_tab_title().to_owned()),
        "win11-dev"
    );
    assert!(main.debug_bounds("console").is_some(), "its console shows");
}
