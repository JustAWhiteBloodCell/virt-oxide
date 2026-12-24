//! The serial console of a running VM, end to end: a real host worker on
//! the fake hypervisor, whose VMs run a getty that echoes.

use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::library::{HostKind, HostNode};
use vo_libvirt::Hypervisor;
use vo_ui::fixtures;
use vo_ui::main_window::MainWindow;

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext) {
    window_on(fixtures::local_system(), cx)
}

fn window_on(
    h: vo_libvirt::FakeHypervisor,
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

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// VM > Serial Console, the way a person gets to it.
fn pick_serial_console(cx: &mut VisualTestContext) {
    click(cx, "menu-vm");
    click(cx, "menu-item-serial-console");
}

fn running_toolbar(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("tool-summary").is_some() || cx.debug_bounds("tool-console").is_some()
}

fn screen(view: &Entity<MainWindow>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |w, cx| {
        w.active_serial()
            .map(|s| s.read(cx).text())
            .unwrap_or_default()
    })
}

#[gpui::test]
fn the_serial_console_shows_the_guest_and_takes_typing(cx: &mut TestAppContext) {
    let (view, cx) = window(cx);
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(cx, "toolbar", running_toolbar);
    pick_serial_console(cx);
    wait_until(cx, "login prompt", |cx| {
        screen(&view, cx).contains("win11-dev login:")
    });
    assert!(cx.debug_bounds("serial-console").is_some());
    assert!(view.read_with(cx, |w, _| w.active_console()).is_none());
    // Typing goes to the guest once the console has focus.
    let at = cx.debug_bounds("serial-console").unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    cx.simulate_keystrokes("r o o t enter");
    wait_until(cx, "echo", |cx| screen(&view, cx).contains("login: root"));
    // Back to the graphical console from the same menu item.
    pick_serial_console(cx);
    assert!(view.read_with(cx, |w, _| w.active_serial()).is_none());
}

#[gpui::test]
fn the_toolbar_has_one_button_to_switch_views_and_none_for_serial(cx: &mut TestAppContext) {
    // Will: "i dont like how it has both of these here. i kind of want, at
    // most, something i can press to swtich between consoles".
    let (view, cx) = window(cx);
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(cx, "toolbar", running_toolbar);
    assert!(cx.debug_bounds("tool-serial").is_none());
    pick_serial_console(cx);
    wait_until(cx, "login prompt", |cx| {
        screen(&view, cx).contains("win11-dev login:")
    });
    // On the serial console the toolbar still offers one way back, and
    // only one.
    assert!(cx.debug_bounds("tool-serial").is_none());
    assert!(cx.debug_bounds("tool-summary").is_none());
    click(cx, "tool-console");
    assert!(view.read_with(cx, |w, _| w.active_serial()).is_none());
    assert!(cx.debug_bounds("serial-console").is_none());
}

#[gpui::test]
fn a_powered_off_vm_has_no_serial_console_to_open(cx: &mut TestAppContext) {
    let (view, cx) = window(cx);
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("tool-serial").is_none());
    pick_serial_console(cx);
    assert!(cx.debug_bounds("serial-connecting").is_none());
    assert!(cx.debug_bounds("serial-console").is_none());
}

#[gpui::test]
fn powering_off_leaves_the_serial_console_for_the_summary(cx: &mut TestAppContext) {
    // Will: "when i powered off the vm it stayed on the serial console
    // failed screen instead of going back to the summary".
    let (view, cx) = window(cx);
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(cx, "toolbar", running_toolbar);
    pick_serial_console(cx);
    wait_until(cx, "login prompt", |cx| {
        screen(&view, cx).contains("win11-dev login:")
    });
    view.update(cx, |w, cx| w.power(vo_ui::main_window::Power::Off, cx));
    wait_until(cx, "the summary", |cx| {
        cx.debug_bounds("summary-primary").is_some()
    });
    assert!(cx.debug_bounds("serial-console").is_none());
    assert!(cx.debug_bounds("serial-connecting").is_none());
    // Powered on again, it opens on its display, not a stale serial page.
    view.update(cx, |w, cx| w.power(vo_ui::main_window::Power::On, cx));
    wait_until(cx, "running", running_toolbar);
    assert!(cx.debug_bounds("serial-connecting").is_none());
    assert!(view.read_with(cx, |w, _| w.active_serial()).is_none());
}

#[gpui::test]
fn a_vm_without_a_serial_port_has_its_serial_console_greyed_out(cx: &mut TestAppContext) {
    // Will: "the button should be grayed out if we have no console".
    let h = fixtures::local_system().with_domain(
        &fixtures::minimal_domain("no-serial"),
        vo_model::PowerState::Running,
    );
    let (view, cx) = window_on(h, cx);
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "no-serial", cx));
    wait_until(cx, "toolbar", running_toolbar);
    // Greyed out once its configuration shows it has no serial port.
    wait_until(cx, "greyed out", |cx| {
        !view.read_with(cx, |w, _| w.serial_available())
    });
    pick_serial_console(cx);
    assert!(
        cx.debug_bounds("serial-connecting").is_none(),
        "nothing to open"
    );
    assert!(cx.debug_bounds("serial-console").is_none());
    // win11-dev has one.
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(cx, "win11-dev's configuration", |cx| {
        view.read_with(cx, |w, _| w.active_config().is_some())
    });
    assert!(view.read_with(cx, |w, _| w.serial_available()));
}

#[test]
fn serial_console_screen() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(800.), gpui::px(520.)), |_, cx| {
        let (ours, _guest) = vo_vnc::socket::pair().unwrap();
        let mut v = vo_ui::serial::SerialView::new("fedora-41", ours, cx);
        v.feed(
            b"\r\nFedora Linux 41 (Server Edition)\r\nKernel 6.11.4-301.fc41.x86_64 on an x86_64 (ttyS0)\r\n\r\n\
              Web console: https://fedora-41:9090/\r\n\r\nfedora-41 login: root\r\nPassword: \r\n\
              Last login: Sat Dec 19 21:04:11 on ttyS0\r\n[root@fedora-41 ~]# uptime\r\n \
              10:31:02 up 3 days,  2:14,  1 user,  load average: 0.08, 0.03, 0.01\r\n[root@fedora-41 ~]# ",
            cx,
        );
        v
    });
    vo_snap::assert_snapshot!("serial_console", image);
}

const ROUTER_XML: &str = include_str!("../../vo-model/tests/fixtures/router-no-video.xml");

#[gpui::test]
fn a_vm_with_no_video_card_opens_on_its_serial_console(cx: &mut TestAppContext) {
    // Will's router: SPICE, but video model none, so no screen to show.
    let h = fixtures::local_system().with_domain(ROUTER_XML, vo_model::PowerState::Running);
    let (view, cx) = window_on(h, cx);
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "router", cx));
    wait_until(cx, "login prompt", |cx| {
        screen(&view, cx).contains("router login:")
    });
    assert!(cx.debug_bounds("serial-console").is_some());
    assert!(view.read_with(cx, |w, _| w.active_console()).is_none());
    assert!(cx.debug_bounds("console-connecting").is_none());
    // Not an error: the serial console is simply its console.
    assert_eq!(
        view.read_with(cx, |w, _| w.notice().map(str::to_owned)),
        None
    );
    // Summary says why.
    view.update(cx, |w, cx| w.show_summary(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("summary-no-video").is_some());
    // Console goes back to the serial console, not a black screen.
    view.update(cx, |w, cx| w.show_console(cx));
    wait_until(cx, "serial console again", |cx| {
        cx.debug_bounds("serial-console").is_some()
    });
    assert!(view.read_with(cx, |w, _| w.active_console()).is_none());
}

#[gpui::test]
fn a_vm_with_no_video_card_or_serial_port_says_it_has_no_console(cx: &mut TestAppContext) {
    let start = ROUTER_XML.find("<serial").unwrap();
    let end = ROUTER_XML.find("</console>").unwrap() + "</console>".len();
    let xml = format!("{}{}", &ROUTER_XML[..start], &ROUTER_XML[end..]);
    let h = fixtures::local_system().with_domain(&xml, vo_model::PowerState::Running);
    let (view, cx) = window_on(h, cx);
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "router", cx));
    wait_until(cx, "the note", |cx| {
        cx.debug_bounds("summary-no-video").is_some()
    });
    assert!(cx.debug_bounds("serial-connecting").is_none());
    assert!(cx.debug_bounds("console-connecting").is_none());
    assert!(view.read_with(cx, |w, _| w.active_console()).is_none());
}
