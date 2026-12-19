//! Connect to Host dialog (VMware's "Connect to Server").

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::connection::{Driver, Transport};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::connect::{ConnectDialog, ConnectEvent, Field, TestStatus};
use vo_ui::theme::UI_FONT;

fn snap() -> SnapContext {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    s.update(vo_ui::init_components);
    s
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
}

fn dialog(
    cx: &mut TestAppContext,
) -> (
    gpui::Entity<ConnectDialog>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<ConnectEvent>>>,
) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(ConnectDialog::new);
    let events: Rc<RefCell<Vec<ConnectEvent>>> = Rc::default();
    let seen = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &ConnectEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    cx.run_until_parked();
    (view, cx, events)
}

#[test]
fn connect_dialog_ssh_filled_in() {
    let mut s = snap();
    let image = s.render_view(size(px(720.), px(560.)), |window, cx| {
        let mut d = ConnectDialog::new(window, cx);
        d.set_transport(Transport::Ssh, cx);
        d.set_field(Field::User, "will", window, cx);
        d.set_field(Field::Host, "homelab.lan", window, cx);
        d.set_test_status(TestStatus::Ok("Connected · 3 VMs".into()), cx);
        d
    });
    assert_snapshot!("connect_dialog_ssh", image);
}

#[test]
fn connect_dialog_shows_what_is_wrong() {
    let mut s = snap();
    let image = s.render_view(size(px(720.), px(560.)), |window, cx| {
        let mut d = ConnectDialog::new(window, cx);
        d.set_transport(Transport::Ssh, cx);
        d.set_field(Field::Host, "home lab", window, cx);
        d
    });
    assert_snapshot!("connect_dialog_error", image);
}

#[gpui::test]
fn defaults_to_this_computer(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx);
    view.read_with(cx, |d, _| assert_eq!(d.uri(), Ok("qemu:///system".into())));
    click(cx, "connect-ok");
    assert_eq!(
        events.borrow().as_slice(),
        [ConnectEvent::Connect("qemu:///system".into())]
    );
}

#[gpui::test]
fn typing_builds_the_ssh_uri(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx);
    click(cx, "transport-ssh");
    cx.run_until_parked();
    click(cx, "field-host");
    cx.simulate_input("homelab.lan");
    click(cx, "field-user");
    cx.simulate_input("will");
    click(cx, "field-port");
    cx.simulate_input("2222");
    cx.run_until_parked();
    view.read_with(cx, |d, _| {
        assert_eq!(
            d.uri(),
            Ok("qemu+ssh://will@homelab.lan:2222/system".into())
        )
    });
    click(cx, "connect-test");
    click(cx, "connect-ok");
    assert_eq!(
        events.borrow().as_slice(),
        [
            ConnectEvent::Test("qemu+ssh://will@homelab.lan:2222/system".into()),
            ConnectEvent::Connect("qemu+ssh://will@homelab.lan:2222/system".into())
        ]
    );
    view.read_with(cx, |d, _| assert_eq!(*d.test_status(), TestStatus::Testing));
}

#[gpui::test]
fn invalid_form_does_not_connect(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx);
    view.update(cx, |d, cx| d.set_transport(Transport::Ssh, cx));
    cx.run_until_parked();
    click(cx, "connect-ok");
    click(cx, "connect-test");
    assert!(events.borrow().is_empty());
    click(cx, "connect-cancel");
    assert_eq!(events.borrow().as_slice(), [ConnectEvent::Close]);
}

#[gpui::test]
fn bad_port_text_is_an_error(cx: &mut TestAppContext) {
    let (view, cx, _events) = dialog(cx);
    view.update_in(cx, |d, window, cx| {
        d.set_transport(Transport::Ssh, cx);
        d.set_field(Field::Host, "nas", window, cx);
        d.set_field(Field::Port, "ssh", window, cx);
    });
    view.read_with(cx, |d, _| assert!(d.uri().is_err()));
}

#[test]
fn connect_dialog_bhyve_over_ssh() {
    let mut s = snap();
    let image = s.render_view(size(px(720.), px(560.)), |window, cx| {
        let mut d = ConnectDialog::new(window, cx);
        d.set_driver(Driver::Bhyve, cx);
        d.set_transport(Transport::Ssh, cx);
        d.set_field(Field::User, "will", window, cx);
        d.set_field(Field::Host, "freebsd.lan", window, cx);
        d
    });
    assert_snapshot!("connect_dialog_bhyve_ssh", image);
}

#[gpui::test]
fn bhyve_hosts_have_no_session(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx);
    click(cx, "transport-session");
    click(cx, "driver-bhyve");
    cx.run_until_parked();
    // The per-user choice goes away and the form falls back to the system instance.
    assert!(cx.debug_bounds("transport-session").is_none());
    view.read_with(cx, |d, _| assert_eq!(d.uri(), Ok("bhyve:///system".into())));
    click(cx, "connect-ok");
    assert_eq!(
        events.borrow().as_slice(),
        [ConnectEvent::Connect("bhyve:///system".into())]
    );
    click(cx, "driver-qemu");
    cx.run_until_parked();
    view.read_with(cx, |d, _| assert_eq!(d.uri(), Ok("qemu:///system".into())));
}

#[gpui::test]
fn editing_a_bhyve_host_keeps_bhyve(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|window, cx| {
        ConnectDialog::new(window, cx).with_uri("bhyve+ssh://will@freebsd.lan/system", window, cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |d, _| {
        assert_eq!(d.uri(), Ok("bhyve+ssh://will@freebsd.lan/system".into()))
    });
}
