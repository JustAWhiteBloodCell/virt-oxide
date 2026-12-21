//! The Virtual Network Editor (VMware's Edit > Virtual Network Editor):
//! the network table, editing one network, and what OK sends to the host.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::{HostCommand, HostEvent};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::networks::{ModeChoice, NetworkEditor, NetworkEditorEvent};
use vo_ui::{fixtures, theme::UI_FONT};

const SIZE: (f32, f32) = (980., 660.);

fn editor(
    cx: &mut TestAppContext,
) -> (
    Entity<NetworkEditor>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<NetworkEditorEvent>>>,
) {
    cx.update(vo_ui::init_components);
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut e = NetworkEditor::new("This computer", window, cx);
        e.set_networks(fixtures::demo_networks(), fixtures::demo_nics(), cx);
        cx.subscribe_self(move |_, ev: &NetworkEditorEvent, _| log.borrow_mut().push(ev.clone()))
            .detach();
        e
    });
    cx.run_until_parked();
    (view, cx, events)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn applied(
    events: &Rc<RefCell<Vec<NetworkEditorEvent>>>,
) -> (Vec<vo_core::networks::NetworkPlan>, Vec<String>) {
    match events.borrow().last() {
        Some(NetworkEditorEvent::Apply { plans, deletes, .. }) => (plans.clone(), deletes.clone()),
        other => panic!("expected Apply, got {other:?}"),
    }
}

#[gpui::test]
fn opens_on_the_first_network_and_ok_with_no_changes_just_closes(cx: &mut TestAppContext) {
    let (view, cx, events) = editor(cx);
    view.read_with(cx, |e, _| assert_eq!(e.selected(), Some("default")));
    click(cx, "net-ok");
    let (plans, deletes) = applied(&events);
    assert!(plans.is_empty() && deletes.is_empty());
}

#[gpui::test]
fn switching_a_running_network_to_host_only_restarts_it(cx: &mut TestAppContext) {
    let (view, cx, events) = editor(cx);
    click(cx, "net-mode-hostonly");
    view.read_with(cx, |e, _| {
        assert_eq!(
            e.warning(),
            Some(
                "Saving restarts default. Running VMs on it lose their network until they are powered off and on again."
                    .into()
            )
        )
    });
    click(cx, "net-ok");
    let (plans, _) = applied(&events);
    assert_eq!(plans.len(), 1);
    assert!(plans[0].restart);
    let xml = plans[0].define.as_deref().unwrap();
    assert!(!xml.contains("<forward"), "{xml}");
    assert!(xml.contains("192.168.122.1"), "keeps its subnet");
}

#[gpui::test]
fn a_new_network_gets_free_defaults(cx: &mut TestAppContext) {
    let (view, cx, events) = editor(cx);
    click(cx, "net-add");
    view.read_with(cx, |e, _| {
        assert_eq!(e.selected(), Some("network1"));
        let n = e.network("network1").unwrap();
        assert_eq!(n.bridge(), Some("virbr2"));
        assert_eq!(n.ipv4().unwrap().to_string(), "192.168.100.0/24");
    });
    click(cx, "net-ok");
    let (plans, _) = applied(&events);
    assert_eq!(plans[0].name, "network1");
    assert!(plans[0].start);
}

#[gpui::test]
fn a_bad_subnet_blocks_ok(cx: &mut TestAppContext) {
    let (view, cx, events) = editor(cx);
    view.update_in(cx, |e, window, cx| {
        e.set_subnet_text("10.10.0.0/16", window, cx)
    });
    view.read_with(cx, |e, _| {
        assert_eq!(
            e.error(),
            Some("10.10.0.0/16 overlaps isolated (10.10.0.0/24).".into())
        )
    });
    click(cx, "net-ok");
    assert!(events.borrow().is_empty(), "OK does nothing while invalid");
    view.update_in(cx, |e, window, cx| {
        e.set_subnet_text("10.0.8.0/24", window, cx)
    });
    view.read_with(cx, |e, _| {
        assert_eq!(e.error(), None);
        let n = e.network("default").unwrap();
        assert_eq!(n.dhcp_range().unwrap().0.to_string(), "10.0.8.2");
    });
    view.update_in(cx, |e, window, cx| e.set_subnet_text("10.0.8", window, cx));
    view.read_with(cx, |e, _| {
        assert_eq!(
            e.error(),
            Some("Write the subnet as an address and a prefix, like 192.168.100.0/24.".into())
        )
    });
}

#[gpui::test]
fn reservations_change_without_a_restart(cx: &mut TestAppContext) {
    let (view, cx, events) = editor(cx);
    view.update(cx, |e, cx| {
        e.add_reservation("52:54:00:aa:bb:cc", "192.168.122.11", "arch-gpu", cx)
            .unwrap();
        assert_eq!(
            e.add_reservation("nonsense", "192.168.122.12", "", cx),
            Err("“nonsense” is not a MAC address like 52:54:00:12:34:56.".into())
        );
    });
    click(cx, "net-reservation-remove-192.168.122.10");
    view.read_with(cx, |e, _| assert_eq!(e.warning(), None));
    click(cx, "net-ok");
    let (plans, _) = applied(&events);
    assert_eq!(plans[0].define, None);
    assert_eq!(plans[0].add_hosts.len(), 1);
    assert_eq!(plans[0].remove_hosts.len(), 1);
}

#[gpui::test]
fn bridged_picks_a_host_bridge(cx: &mut TestAppContext) {
    let (view, cx, events) = editor(cx);
    click(cx, "net-row-isolated");
    click(cx, "net-mode-bridged");
    view.read_with(cx, |e, _| {
        assert_eq!(
            e.error(),
            Some("Pick the host bridge to connect to.".into())
        )
    });
    // Only bridges are offered: not NICs, libvirt's own bridges or taps.
    assert!(cx.debug_bounds("net-nic-enp5s0").is_none());
    assert!(cx.debug_bounds("net-nic-virbr0").is_none());
    click(cx, "net-nic-br0");
    view.read_with(cx, |e, _| {
        assert_eq!(e.error(), None);
        assert_eq!(
            e.network("isolated").unwrap().mode(),
            vo_model::network::NetworkMode::Bridge("br0".into())
        );
    });
    click(cx, "net-ok");
    let (plans, _) = applied(&events);
    assert!(!plans[0].restart, "isolated isn't running");
    let _ = ModeChoice::Macvtap;
}

#[gpui::test]
fn remove_then_ok_deletes(cx: &mut TestAppContext) {
    let (view, cx, events) = editor(cx);
    click(cx, "net-row-isolated");
    click(cx, "net-remove");
    view.read_with(cx, |e, _| {
        assert!(e.network("isolated").is_none());
        assert_eq!(e.selected(), Some("default"));
    });
    click(cx, "net-ok");
    assert_eq!(applied(&events).1, ["isolated"]);
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

fn render(
    f: impl FnOnce(&mut NetworkEditor, &mut gpui::Window, &mut gpui::Context<NetworkEditor>) + 'static,
) -> image::RgbaImage {
    let mut s = snap();
    s.render_view(size(px(SIZE.0), px(SIZE.1)), move |window, cx| {
        vo_ui::init_components(cx);
        let mut e = NetworkEditor::new("This computer", window, cx);
        e.set_networks(fixtures::demo_networks(), fixtures::demo_nics(), cx);
        f(&mut e, window, cx);
        e
    })
}

#[test]
fn network_editor() {
    assert_snapshot!("network_editor", render(|_, _, _| {}));
}

#[test]
fn network_editor_restart_warning() {
    assert_snapshot!(
        "network_editor_restart_warning",
        render(|e, window, cx| e.set_mode(ModeChoice::HostOnly, window, cx))
    );
}

#[test]
fn network_editor_bridged() {
    assert_snapshot!(
        "network_editor_bridged",
        render(|e, window, cx| e.select("lan", window, cx))
    );
}

// The main window side.

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

#[gpui::test]
fn home_opens_the_editor_and_ok_goes_through_the_host(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w
    });
    click(cx, "home-networks");
    assert_eq!(*sent.0.borrow(), [HostCommand::FetchNetworks]);
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Networks {
                list: fixtures::demo_networks(),
                nics: fixtures::demo_nics(),
                notes: Vec::new(),
            },
            cx,
        )
    });
    let e = view
        .read_with(cx, |w, _| w.network_editor())
        .expect("editor open");
    e.read_with(cx, |e, _| assert_eq!(e.selected(), Some("default")));
    click(cx, "net-row-isolated");
    click(cx, "net-remove");
    click(cx, "net-ok");
    assert_eq!(
        sent.0.borrow()[1..],
        [HostCommand::DeleteNetwork("isolated".into())]
    );
    // Stays open, saving, until the host answers.
    assert!(view.read_with(cx, |w, _| w.network_editor()).is_some());
    let mut left = fixtures::demo_networks();
    left.retain(|n| !n.xml.contains("<name>isolated</name>"));
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Networks {
                list: left,
                nics: fixtures::demo_nics(),
                notes: Vec::new(),
            },
            cx,
        )
    });
    assert!(view.read_with(cx, |w, _| w.network_editor()).is_none());
}

#[gpui::test]
fn a_failed_save_keeps_the_editor_open_with_the_error(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w
    });
    click(cx, "home-networks");
    let networks = |view: &Entity<MainWindow>, cx: &mut VisualTestContext| {
        view.update(cx, |w, cx| {
            w.apply(
                0,
                HostEvent::Networks {
                    list: fixtures::demo_networks(),
                    nics: fixtures::demo_nics(),
                    notes: Vec::new(),
                },
                cx,
            )
        })
    };
    networks(&view, cx);
    click(cx, "net-mode-hostonly");
    click(cx, "net-ok");
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Failed {
                name: "default".into(),
                action: "save the network",
                error: "dnsmasq: unknown user or group: libvirt-dnsmasq".into(),
            },
            cx,
        )
    });
    networks(&view, cx);
    let e = view
        .read_with(cx, |w, _| w.network_editor())
        .expect("still open after the failure");
    e.read_with(cx, |e, _| {
        let err = e.error_text().expect("shows the error");
        assert!(err.contains("libvirt-dnsmasq"), "{err}");
        assert!(!e.is_busy());
    });
}

#[gpui::test]
fn the_running_box_starts_and_stops_networks(cx: &mut TestAppContext) {
    let (view, cx, events) = editor(cx);
    click(cx, "net-running");
    view.read_with(cx, |e, _| {
        assert_eq!(
            e.warning(),
            Some("Saving stops default. VMs on it lose their network.".into())
        )
    });
    click(cx, "net-row-isolated");
    click(cx, "net-running");
    click(cx, "net-ok");
    let (plans, _) = applied(&events);
    let by = |n: &str| plans.iter().find(|p| p.name == n).cloned().unwrap();
    assert!(by("default").stop);
    assert!(by("isolated").start);
}

/// FreeBSD has no macvtap: a bhyve host's editor doesn't offer it.
#[gpui::test]
fn bhyve_hosts_offer_no_macvtap(cx: &mut TestAppContext) {
    let (view, cx, _) = editor(cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("net-mode-macvtap").is_some(), "QEMU has it");
    view.update(cx, |e, cx| {
        e.set_driver(vo_core::connection::Driver::Bhyve, cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("net-mode-macvtap").is_none());
    assert!(cx.debug_bounds("net-mode-bridged").is_some());
}

/// A bridged network whose bridge the host doesn't have says so: its VMs
/// won't start until the bridge exists.
#[gpui::test]
fn a_missing_host_bridge_is_pointed_out(cx: &mut TestAppContext) {
    let (view, cx, _) = editor(cx);
    click(cx, "net-row-lan");
    assert!(
        cx.debug_bounds("net-missing-bridge").is_none(),
        "br0 is there"
    );
    let nics: Vec<_> = fixtures::demo_nics()
        .into_iter()
        .filter(|n| n.name != "br0")
        .collect();
    view.update(cx, |e, cx| {
        e.set_networks(fixtures::demo_networks(), nics, cx)
    });
    click(cx, "net-row-lan");
    assert!(cx.debug_bounds("net-missing-bridge").is_some());
}

/// What the host says about its networks (pf on FreeBSD) shows above the
/// details until it's fixed.
#[gpui::test]
fn host_notes_show_in_the_editor(cx: &mut TestAppContext) {
    let (view, cx, _) = editor(cx);
    assert!(cx.debug_bounds("net-host-note-0").is_none());
    view.update(cx, |e, cx| e.set_notes(vec!["pf is off".into()], cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("net-host-note-0").is_some());
}

#[gpui::test]
fn host_notes_arrive_with_the_networks(cx: &mut TestAppContext) {
    let (view, cx, _) = editor(cx);
    view.update(cx, |e, cx| e.set_notes(vec!["pf is off".into()], cx));
    view.update(cx, |e, cx| e.set_notes(Vec::new(), cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("net-host-note-0").is_none());
}
