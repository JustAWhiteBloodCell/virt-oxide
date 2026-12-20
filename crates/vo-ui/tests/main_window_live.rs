//! The main window driven by host events: live XML, live state, power
//! actions and errors.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::{HostCommand, HostEvent};
use vo_core::library::{HostKind, HostNode, HostStatus, VmNode};
use vo_libvirt::{Hypervisor, HypervisorError};
use vo_model::PowerState;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::{fixtures, theme::UI_FONT};

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl Recorder {
    fn take(&self) -> Vec<HostCommand> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder) {
    cx.update(vo_ui::bind_keys);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    (view, cx, sent)
}

fn open_arch(view: &Entity<MainWindow>, cx: &mut VisualTestContext) {
    view.update(cx, |w, cx| {
        w.request_open(0, "arch-gpu", cx);
        w.apply(
            0,
            HostEvent::Xml {
                name: "arch-gpu".into(),
                xml: fixtures::ARCH_GPU_XML.into(),
            },
            cx,
        );
    });
}

#[gpui::test]
fn ctrl_b_powers_on_the_selected_vm(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx);
    sent.take();
    cx.simulate_keystrokes("ctrl-b");
    assert_eq!(sent.take(), vec![HostCommand::Start("arch-gpu".into())]);
    // Shutting down a VM that is off does nothing.
    cx.simulate_keystrokes("ctrl-e");
    assert_eq!(sent.take(), vec![]);
}

#[gpui::test]
fn ctrl_e_shuts_down_and_ctrl_shift_p_pauses_then_resumes(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_vm("win11-dev", fixtures::WIN11_XML, cx));
    assert_eq!(
        sent.take(),
        vec![HostCommand::OpenConsole("win11-dev".into())]
    );
    cx.simulate_keystrokes("ctrl-e");
    cx.simulate_keystrokes("ctrl-shift-p");
    assert_eq!(
        sent.take(),
        vec![
            HostCommand::Shutdown("win11-dev".into()),
            HostCommand::Pause("win11-dev".into())
        ]
    );
    let mut vms = view.read_with(cx, |w, _| w.hosts()[0].vms.clone());
    vms.iter_mut()
        .find(|v| v.name == "win11-dev")
        .unwrap()
        .state = PowerState::Paused;
    view.update(cx, |w, cx| w.apply(0, HostEvent::Domains(vms), cx));
    cx.simulate_keystrokes("ctrl-shift-p");
    assert_eq!(sent.take(), vec![HostCommand::Resume("win11-dev".into())]);
}

#[gpui::test]
fn toolbar_and_summary_link_send_power_actions(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx);
    sent.take();
    cx.run_until_parked();
    let link = cx
        .debug_bounds("summary-primary")
        .expect("primary link drawn");
    cx.simulate_click(link.center(), Modifiers::none());
    let tool = cx.debug_bounds("tool-power-on").expect("toolbar drawn");
    cx.simulate_click(tool.center(), Modifiers::none());
    // Greyed out while the VM is off.
    let off = cx.debug_bounds("tool-power-off").expect("toolbar drawn");
    cx.simulate_click(off.center(), Modifiers::none());
    assert_eq!(
        sent.take(),
        vec![
            HostCommand::Start("arch-gpu".into()),
            HostCommand::Start("arch-gpu".into())
        ]
    );
}

#[gpui::test]
fn domains_event_updates_library_and_tab_state(cx: &mut TestAppContext) {
    let (view, cx, _sent) = window(cx);
    open_arch(&view, cx);
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Domains(vec![VmNode {
                name: "arch-gpu".into(),
                state: PowerState::Running,
                gpu: true,
                autostart: false,
            }]),
            cx,
        )
    });
    view.read_with(cx, |w, _| {
        assert_eq!(w.hosts()[0].vms.len(), 1);
        assert_eq!(w.hosts()[0].vms[0].state, PowerState::Running);
    });
}

#[gpui::test]
fn failures_show_in_the_status_bar(cx: &mut TestAppContext) {
    let (view, cx, _sent) = window(cx);
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error:
                    "libvirt: Requested operation is not valid: PCI device 0000:03:00.0 is in use"
                        .into(),
            },
            cx,
        );
        w.apply(
            2,
            HostEvent::Disconnected("libvirt: Cannot recv data: Connection reset by peer".into()),
            cx,
        );
    });
    view.read_with(cx, |w, _| {
        assert_eq!(w.hosts()[2].status, HostStatus::Offline);
        assert!(w.hosts()[2].vms.is_empty());
        assert_eq!(
            w.notice(),
            Some("homelab: libvirt: Cannot recv data: Connection reset by peer")
        );
    });
}

/// End to end through a real worker thread over the fake hypervisor.
#[gpui::test]
fn worker_thread_feeds_the_window(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(
            vec![HostNode::connecting("This computer", HostKind::System)],
            cx,
        );
        w.attach_worker(
            0,
            || Ok(Box::new(fixtures::local_system()) as Box<dyn Hypervisor>),
            None,
            cx,
        );
        w
    });
    let wait_for = |cx: &mut VisualTestContext, what: &str, f: &dyn Fn(&MainWindow) -> bool| {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if view.read_with(cx, |w, _| f(w)) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait_for(cx, "domains", &|w| w.hosts()[0].vms.len() == 4);
    assert_eq!(
        view.read_with(cx, |w, _| w.hosts()[0].status),
        HostStatus::Connected
    );
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    cx.run_until_parked();
    wait_for(cx, "xml", &|w| w.summary_loaded());
    view.update(cx, |w, cx| w.power(vo_ui::main_window::Power::On, cx));
    wait_for(cx, "power on", &|w| {
        w.hosts()[0]
            .vms
            .iter()
            .any(|v| v.name == "arch-gpu" && v.state == PowerState::Running)
    });
}

#[gpui::test]
fn unreachable_host_goes_offline(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(vec![HostNode::connecting("nas-box", HostKind::Ssh)], cx);
        w.attach_worker(
            0,
            || {
                Err(HypervisorError::Libvirt(
                    "Cannot recv data: ssh: connect to host nas-box port 22: No route to host"
                        .into(),
                ))
            },
            None,
            cx,
        );
        w
    });
    let start = Instant::now();
    while view.read_with(cx, |w, _| w.hosts()[0].status) != HostStatus::Offline {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

/// A VM tab whose XML is still on its way from a slow remote host.
#[test]
fn main_window_tab_loading() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(2, Rc::new(Recorder::default()));
        w.request_open(2, "truenas", cx);
        w
    });
    assert_snapshot!("main_window_tab_loading", image);
}

/// Power on failed; the host told us why.
#[test]
fn main_window_power_on_failed() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error: "PCI device 0000:03:00.0 is in use by driver amdgpu".into(),
            },
            cx,
        );
        w
    });
    assert_snapshot!("main_window_power_on_failed", image);
}

/// The running Windows VM: Power on greyed, Pause and Shut down live.
#[test]
fn main_window_win11_running() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w
    });
    assert_snapshot!("main_window_win11_running", image);
}

#[gpui::test]
fn ctrl_d_opens_settings_and_ok_saves_through_the_host(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx);
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Caps(Some(fixtures::modern_caps())), cx)
    });
    sent.take();
    cx.simulate_keystrokes("ctrl-d");
    let dialog = view
        .read_with(cx, |w, _| w.settings_dialog())
        .expect("settings open");
    dialog.update(cx, |d, cx| {
        d.set_vcpus(4, cx);
        d.select(vo_model::Firmware::Uefi { secure_boot: false }, cx);
    });
    cx.run_until_parked();
    let ok = cx.debug_bounds("settings-ok").expect("OK drawn");
    cx.simulate_click(ok.center(), Modifiers::none());
    let cmds = sent.take();
    let [
        HostCommand::Define {
            xml,
            snapshot_first,
            ..
        },
    ] = cmds.as_slice()
    else {
        panic!("expected one Define, got {cmds:?}")
    };
    assert_eq!(vo_model::Domain::parse(xml).unwrap().vcpus(), 4);
    assert_eq!(snapshot_first.as_deref(), Some("before-uefi-switch"));
    assert!(
        view.read_with(cx, |w, _| w.settings_dialog().is_none()),
        "closed after OK"
    );
}

#[gpui::test]
fn summary_link_opens_settings_and_cancel_closes_it(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx);
    sent.take();
    cx.run_until_parked();
    let link = cx
        .debug_bounds("summary-edit-settings")
        .expect("link drawn");
    cx.simulate_click(link.center(), Modifiers::none());
    assert!(view.read_with(cx, |w, _| w.settings_dialog().is_some()));
    let cancel = cx.debug_bounds("settings-cancel").expect("Cancel drawn");
    cx.simulate_click(cancel.center(), Modifiers::none());
    assert!(view.read_with(cx, |w, _| w.settings_dialog().is_none()));
    assert_eq!(sent.take(), vec![]);
}

#[gpui::test]
fn connecting_asks_the_host_for_its_capabilities(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.apply(0, HostEvent::Connected, cx));
    assert_eq!(
        sent.take(),
        vec![HostCommand::FetchCaps, HostCommand::FetchResources]
    );
}

/// A new disk added in Settings reaches the host as a volume to create
/// before the definition is saved.
#[gpui::test]
fn new_disks_are_created_through_the_host(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    let resources = vo_core::host::HostResources {
        networks: vec![],
        pools: vec![vo_libvirt::PoolInfo {
            name: "default".into(),
            active: true,
            path: Some("/var/lib/libvirt/images".into()),
            available: 1 << 40,
            ..Default::default()
        }],
        pci: vec![],
        usb: vec![],
        ..Default::default()
    };
    view.update(cx, |w, cx| w.apply(0, HostEvent::Resources(resources), cx));
    open_arch(&view, cx);
    view.update(cx, |w, cx| w.open_settings(cx));
    let dialog = view.read_with(cx, |w, _| w.settings_dialog()).unwrap();
    sent.take();
    dialog.update(cx, |d, cx| {
        d.add_hard_disk(cx);
        d.ok(cx);
    });
    let cmds = sent.take();
    let [HostCommand::Define { xml, volumes, .. }] = cmds.as_slice() else {
        panic!("expected a Define, got {cmds:?}")
    };
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].name, "arch-gpu-1.qcow2");
    assert!(xml.contains("/var/lib/libvirt/images/arch-gpu-1.qcow2"));
}

#[test]
fn main_window_settings_open() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.open_settings(cx);
        w
    });
    assert_snapshot!("main_window_settings_open", image);
}

fn fake_connector() -> vo_ui::main_window::Connector {
    Rc::new(|uri: &str| {
        let uri = uri.to_owned();
        Box::new(move || {
            if uri.contains("unreachable") {
                return Err(HypervisorError::Libvirt(
                    "ssh: Could not resolve hostname unreachable".into(),
                ));
            }
            Ok(Box::new(
                vo_libvirt::FakeHypervisor::new(uri.clone())
                    .with_domain(&fixtures::minimal_domain("truenas"), PowerState::Running),
            ) as Box<dyn Hypervisor>)
        })
    })
}

fn wait_until(
    view: &Entity<MainWindow>,
    cx: &mut VisualTestContext,
    what: &str,
    f: impl Fn(&MainWindow, &gpui::App) -> bool,
) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if view.read_with(cx, |w, cx| f(w, cx)) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn plus_host_connects_and_saves_a_remote_host(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(vo_ui::init_components);
    let dir = std::env::temp_dir().join(format!("vo-ui-hosts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("hosts");
    let path = file.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(Vec::new(), cx);
        w.set_connector(fake_connector());
        w.set_hosts_file(vo_core::connection::HostsFile::at(path));
        w
    });
    cx.run_until_parked();
    let plus = cx.debug_bounds("library-add-host").expect("+ Host drawn");
    cx.simulate_click(plus.center(), Modifiers::none());
    let dialog = view
        .read_with(cx, |w, _| w.connect_dialog())
        .expect("dialog open");
    dialog.update_in(cx, |d, window, cx| {
        d.set_transport(vo_core::connection::Transport::Ssh, cx);
        d.set_field(vo_ui::connect::Field::User, "will", window, cx);
        d.set_field(vo_ui::connect::Field::Host, "homelab.lan", window, cx);
    });
    cx.run_until_parked();

    // Test connection runs off the UI thread and reports back in the dialog.
    let test = cx.debug_bounds("connect-test").expect("Test drawn");
    cx.simulate_click(test.center(), Modifiers::none());
    wait_until(&view, cx, "test result", |w, cx| {
        w.connect_dialog().is_some_and(|d| {
            *d.read(cx).test_status() == vo_ui::connect::TestStatus::Ok("Connected · 1 VM".into())
        })
    });

    let ok = cx.debug_bounds("connect-ok").expect("Connect drawn");
    cx.simulate_click(ok.center(), Modifiers::none());
    assert!(view.read_with(cx, |w, _| w.connect_dialog().is_none()));
    wait_until(&view, cx, "host online", |w, _| {
        w.hosts().len() == 1 && w.hosts()[0].status == HostStatus::Connected
    });
    view.read_with(cx, |w, _| {
        assert_eq!(w.hosts()[0].label, "homelab.lan");
        assert_eq!(w.hosts()[0].vms[0].name, "truenas");
    });
    let saved = vo_core::connection::HostsFile::at(file.clone())
        .load()
        .unwrap();
    assert_eq!(saved, ["qemu+ssh://will@homelab.lan/system"]);

    // Adding it again doesn't duplicate it.
    view.update(cx, |w, cx| {
        w.add_host("qemu+ssh://will@homelab.lan/system", true, cx)
    });
    view.read_with(cx, |w, _| {
        assert_eq!(w.hosts().len(), 1);
        assert_eq!(w.notice(), Some("homelab.lan is already in the library"));
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn failed_test_shows_the_reason(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(Vec::new(), cx);
        w.set_connector(fake_connector());
        w
    });
    view.update_in(cx, |w, window, cx| w.open_connect(window, cx));
    let dialog = view.read_with(cx, |w, _| w.connect_dialog()).unwrap();
    dialog.update_in(cx, |d, window, cx| {
        d.set_transport(vo_core::connection::Transport::Ssh, cx);
        d.set_field(vo_ui::connect::Field::Host, "unreachable", window, cx);
    });
    cx.run_until_parked();
    let test = cx.debug_bounds("connect-test").expect("Test drawn");
    cx.simulate_click(test.center(), Modifiers::none());
    wait_until(&view, cx, "failure", |w, cx| {
        w.connect_dialog().is_some_and(|d| {
            matches!(d.read(cx).test_status(), vo_ui::connect::TestStatus::Failed(m) if m.contains("Could not resolve"))
        })
    });
}

#[gpui::test]
fn home_button_opens_connect(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| MainWindow::new(fixtures::demo_hosts(), cx));
    cx.run_until_parked();
    let b = cx.debug_bounds("home-connect").expect("Home button drawn");
    cx.simulate_click(b.center(), Modifiers::none());
    assert!(view.read_with(cx, |w, _| w.connect_dialog().is_some()));
}

/// A fake guest desktop: a blue gradient with a light "window" in it.
fn fake_screen() -> std::sync::Arc<vo_core::host::Thumbnail> {
    let (w, h) = (640u32, 360u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let in_window = (160..480).contains(&x) && (90..270).contains(&y);
            let px = if in_window {
                [232, 236, 242, 255]
            } else {
                [20, (60 + y * 80 / h) as u8, (120 + x * 100 / w) as u8, 255]
            };
            rgba.extend_from_slice(&px);
        }
    }
    std::sync::Arc::new(vo_core::host::Thumbnail {
        width: w,
        height: h,
        rgba,
    })
}

#[gpui::test]
fn opening_a_running_vm_asks_for_its_screen(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    assert_eq!(
        sent.take(),
        vec![
            HostCommand::FetchXml("win11-dev".into()),
            HostCommand::Screenshot("win11-dev".into()),
            HostCommand::OpenConsole("win11-dev".into())
        ]
    );
    // A powered-off VM has no screen to ask for.
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    assert_eq!(sent.take(), vec![HostCommand::FetchXml("arch-gpu".into())]);
}

#[test]
fn main_window_running_vm_with_screenshot() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.apply(
            0,
            HostEvent::Screenshot {
                name: "win11-dev".into(),
                image: Some(fake_screen()),
            },
            cx,
        );
        w
    });
    assert_snapshot!("main_window_running_vm_with_screenshot", image);
}

/// A VM whose only display the console can't show (egl-headless here):
/// the Summary says why and offers to add a VNC display.
#[gpui::test]
fn an_unshowable_display_offers_to_add_a_vnc_display(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    let spice =
        fixtures::WIN11_XML.replace("</devices>", "<graphics type='egl-headless'/></devices>");
    view.update(cx, |w, cx| w.open_vm("win11-dev", &spice, cx));
    assert_eq!(
        sent.take(),
        vec![HostCommand::OpenConsole("win11-dev".into())]
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::NoVncDisplay {
                name: "win11-dev".into(),
                kind: "egl-headless".into(),
            },
            cx,
        )
    });
    cx.run_until_parked();
    // It doesn't keep retrying while the VM runs.
    assert_eq!(sent.take(), vec![]);
    let button = cx
        .debug_bounds("summary-add-vnc")
        .expect("the Add a VNC display button is drawn");
    cx.simulate_click(button.center(), Modifiers::none());
    let cmds = sent.take();
    let [HostCommand::Define { xml, .. }] = &cmds[..] else {
        panic!("expected one Define, got {cmds:?}");
    };
    let d = vo_model::Domain::parse(xml).unwrap();
    assert_eq!(d.displays(), vec!["egl-headless", "vnc"]);
    // The host stores it; the button gives way to "power off and on".
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Xml {
                name: "win11-dev".into(),
                xml: xml.clone(),
            },
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("summary-add-vnc").is_none());
    assert!(cx.debug_bounds("summary-no-vnc").is_some());
}

#[test]
fn main_window_no_console_display() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        let spice =
            fixtures::WIN11_XML.replace("</devices>", "<graphics type='egl-headless'/></devices>");
        w.open_vm("win11-dev", &spice, cx);
        w.apply(
            0,
            HostEvent::NoVncDisplay {
                name: "win11-dev".into(),
                kind: "egl-headless".into(),
            },
            cx,
        );
        w
    });
    assert_snapshot!("main_window_no_console_display", image);
}

/// A headless VM (no display, no video) has no screen: asking QEMU for
/// one only fills the log with "There is no console" errors.
#[gpui::test]
fn a_headless_vm_is_not_asked_for_screenshots(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_vm("win11-dev", fixtures::WIN11_XML, cx));
    sent.take();
    view.update(cx, |w, cx| w.refresh_active_screenshot(cx));
    assert!(
        !sent
            .take()
            .iter()
            .any(|c| matches!(c, HostCommand::Screenshot(_))),
        "no screenshot for a VM with no display"
    );
    // With a display, it asks.
    let shown = fixtures::WIN11_XML.replace(
        "</devices>",
        "<graphics type='vnc'/><video><model type='virtio'/></video></devices>",
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Xml {
                name: "win11-dev".into(),
                xml: shown,
            },
            cx,
        );
        w.refresh_active_screenshot(cx)
    });
    assert!(
        sent.take()
            .contains(&HostCommand::Screenshot("win11-dev".into()))
    );
}

/// libvirt's bhyve driver can't pause or snapshot: once the host says it
/// is bhyve, those tools are greyed out and their shortcuts do nothing.
#[gpui::test]
fn bhyve_hosts_have_no_pause_or_snapshots(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Caps(Some(fixtures::bhyve_caps())), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
    });
    sent.take();
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-shift-p");
    let pause = cx.debug_bounds("tool-pause").expect("toolbar drawn");
    cx.simulate_click(pause.center(), Modifiers::none());
    cx.simulate_keystrokes("ctrl-m");
    let snap = cx.debug_bounds("tool-snapshot").expect("toolbar drawn");
    cx.simulate_click(snap.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(sent.take(), vec![]);
    view.read_with(cx, |w, _| assert!(w.snapshot_manager().is_none()));
    // Shutting down still works.
    cx.simulate_keystrokes("ctrl-e");
    assert_eq!(sent.take(), vec![HostCommand::Shutdown("win11-dev".into())]);
}

#[gpui::test]
fn a_long_error_opens_in_full_and_copies(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    let error = format!(
        "internal error: process exited while connecting to monitor: {} Could not open '/home/aaron/Downloads/iso/archlinux.iso': Permission denied",
        "-blockdev {\"driver\":\"file\"} ".repeat(8)
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error: error.clone(),
            },
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("notice-panel").is_none());
    let b = cx.debug_bounds("notice-details").expect("Details button");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("notice-panel").is_some());
    let b = cx.debug_bounds("notice-copy").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert!(copied.ends_with("Permission denied"), "{copied}");
    assert!(copied.contains("Could not power on arch-gpu"), "{copied}");
    let b = cx.debug_bounds("notice-dismiss").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("notice-panel").is_none());
    assert_eq!(
        view.read_with(cx, |w, _| w.notice().map(str::to_owned)),
        None
    );
}

#[test]
fn main_window_error_details() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error: "internal error: process exited while connecting to monitor: 2026-12-20T16:30:54.444005Z qemu-system-x86_64: -blockdev {\"driver\":\"file\",\"filename\":\"/home/will/Downloads/iso/archlinux-2026.12.01-x86_64.iso\",\"node-name\":\"libvirt-1-storage\",\"read-only\":true}: Could not open '/home/will/Downloads/iso/archlinux-2026.12.01-x86_64.iso': Permission denied".into(),
            },
            cx,
        );
        w.show_notice_details(cx);
        w
    });
    assert_snapshot!("main_window_error_details", image);
}

#[gpui::test]
fn a_vm_that_shuts_down_gets_its_installer_ejected(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    let list = |state| {
        HostEvent::Domains(vec![VmNode {
            name: "fresh".into(),
            state,
            gpu: false,
            autostart: false,
        }])
    };
    view.update(cx, |w, cx| w.apply(0, list(PowerState::Running), cx));
    // Still running (a reboot): nothing.
    view.update(cx, |w, cx| w.apply(0, list(PowerState::Running), cx));
    assert!(
        !sent
            .take()
            .iter()
            .any(|c| matches!(c, HostCommand::FinishInstall(_)))
    );
    view.update(cx, |w, cx| w.apply(0, list(PowerState::ShutOff), cx));
    let finished: Vec<HostCommand> = sent
        .take()
        .into_iter()
        .filter(|c| matches!(c, HostCommand::FinishInstall(_)))
        .collect();
    assert_eq!(finished, [HostCommand::FinishInstall("fresh".into())]);
}
