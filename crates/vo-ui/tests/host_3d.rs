//! Set Up 3D Acceleration: the wizard that gets a host ready for Venus and
//! virgl, which out of the box don't work on SELinux or AppArmor hosts.
//! Opened from the Edit menu, from Settings' Display page, and by itself
//! when a VM's 3D stops it powering on.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::{HostCommand, HostEvent};
use vo_core::host_3d::{Probe, RenderNode, fix_script};
use vo_core::osinfo::OsDb;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::host_3d::{Host3dDialog, Host3dPage};
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::{fixtures, theme::UI_FONT};

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder) {
    cx.update(vo_ui::init_components);
    cx.update(vo_ui::bind_keys);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w.set_os_db(Arc::new(OsDb::builtin()));
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    (view, cx, sent)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Fedora as it comes: SELinux enforcing, no GL display package, no render
/// server, only lavapipe, the render node for the render group alone and
/// libvirt's seccomp sandbox on.
fn fresh_fedora() -> Probe {
    Probe {
        os: "fedora".into(),
        qemu: Some("/usr/bin/qemu-system-x86_64".into()),
        seccomp: None,
        user: Some("qemu".into()),
        groups: vec!["qemu".into(), "kvm".into()],
        render_nodes: vec![RenderNode {
            path: "/dev/dri/renderD128".into(),
            mode: 0o660,
            group: "render".into(),
            vendor: "0x1002".into(),
        }],
        vulkan: vec!["lvp".into()],
        selinux: Some(true),
        ..Default::default()
    }
}

/// The same host once set up.
fn set_up_fedora() -> Probe {
    Probe {
        root: true,
        gl_devices: vec!["virtio-gpu-gl-pci".into(), "virtio-vga-gl".into()],
        venus: true,
        // libvirt's sandbox stays on; the wrapper lets Venus VMs spawn.
        seccomp: Some(true),
        wrapper: true,
        groups: vec!["qemu".into(), "kvm".into(), "render".into()],
        render_server: Some("/usr/libexec/virgl_render_server".into()),
        vulkan: vec!["lvp".into(), "radeon".into()],
        selinux_module: Some(true),
        ..fresh_fedora()
    }
}

fn dialog(view: &Entity<MainWindow>, cx: &mut VisualTestContext) -> Entity<Host3dDialog> {
    view.read_with(cx, |w, _| w.host_3d_dialog())
        .expect("Set Up 3D is open")
}

#[gpui::test]
fn setting_up_3d_checks_the_host_and_runs_the_fix_as_root(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    click(cx, "menu-edit");
    click(cx, "menu-item-set-up-3d-acceleration");
    assert_eq!(*sent.0.borrow(), [HostCommand::Probe3d], "the host is read");
    assert!(cx.debug_bounds("host3d").is_some());
    assert!(
        cx.debug_bounds("host3d-next").is_none(),
        "nothing to fix yet"
    );

    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Host3d(Ok(fresh_fedora())), cx)
    });
    cx.run_until_parked();
    for step in [
        "host3d-step-gl-devices",
        "host3d-step-render-server",
        "host3d-step-vulkan",
        "host3d-step-render-access",
        "host3d-step-seccomp",
        "host3d-step-selinux",
    ] {
        assert!(cx.debug_bounds(step).is_some(), "{step} is listed");
    }
    assert!(
        cx.debug_bounds("host3d-step-apparmor").is_none(),
        "only the security system the host has"
    );

    click(cx, "host3d-next");
    let d = dialog(&view, cx);
    assert_eq!(d.read_with(cx, |d, _| d.page()), Host3dPage::Review);
    assert!(
        cx.debug_bounds("host3d-script").is_some(),
        "the commands are shown"
    );
    sent.0.borrow_mut().clear();
    click(cx, "host3d-apply");
    assert_eq!(
        *sent.0.borrow(),
        [HostCommand::Setup3d(fix_script(&fresh_fedora()))]
    );
    assert!(cx.debug_bounds("host3d-applying").is_some());
    // Pressed again while it runs: nothing more is sent.
    click(cx, "host3d-apply");
    assert_eq!(sent.0.borrow().len(), 1);

    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Host3dApplied(Ok(set_up_fedora())), cx)
    });
    cx.run_until_parked();
    assert_eq!(d.read_with(cx, |d, _| d.page()), Host3dPage::Done);
    assert!(cx.debug_bounds("host3d-done").is_some());
    assert!(
        d.read_with(cx, |d, _| d.steps())
            .iter()
            .all(|s| s.state == vo_core::host_3d::State::Ready)
    );
    click(cx, "host3d-close");
    assert!(view.read_with(cx, |w, _| w.host_3d_dialog()).is_none());
}

#[gpui::test]
fn a_setup_that_fails_says_why_and_can_go_back(cx: &mut TestAppContext) {
    let (view, cx, _sent) = window(cx);
    view.update(cx, |w, cx| {
        w.open_host_3d(0, None, cx);
        w.apply(0, HostEvent::Host3d(Ok(fresh_fedora())), cx);
    });
    click(cx, "host3d-next");
    click(cx, "host3d-apply");
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Host3dApplied(Err(
                "Setup needs an administrator's password, and none was given.".into(),
            )),
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("host3d-failed").is_some());
    assert!(
        cx.debug_bounds("host3d-copy").is_some(),
        "the commands can be copied to run by hand"
    );
    assert!(cx.debug_bounds("host3d-recheck").is_some());
    click(cx, "host3d-back");
    let d = dialog(&view, cx);
    assert_eq!(d.read_with(cx, |d, _| d.page()), Host3dPage::Check);
    assert!(
        cx.debug_bounds("host3d-next").is_some(),
        "it can be tried again"
    );
}

/// What Will hit: libvirt gave a Venus VM a 2D virtio-vga because the
/// host's QEMU had no GL display, and QEMU refused `venus`.
#[gpui::test]
fn a_vm_whose_3d_stops_it_powering_on_opens_3d_setup(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error: "internal error: QEMU unexpectedly closed the monitor (vm='arch-gpu'): qemu-system-x86_64: -device {\"driver\":\"virtio-vga\",\"id\":\"ua-video0\",\"max_outputs\":1,\"blob\":true,\"venus\":true,\"hostmem\":4294967296}: Property 'virtio-vga.venus' not found".into(),
            },
            cx,
        );
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("host3d").is_some());
    assert!(
        cx.debug_bounds("host3d-reason").is_some(),
        "says why it opened"
    );
    assert!(sent.0.borrow().contains(&HostCommand::Probe3d));
}

#[gpui::test]
fn other_power_on_errors_do_not_open_3d_setup(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error: "Requested operation is not valid: network 'default' is not active".into(),
            },
            cx,
        );
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("host3d").is_none());
}

#[gpui::test]
fn a_ready_host_says_so_with_nothing_to_run(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| {
        w.open_host_3d(0, None, cx);
        w.apply(0, HostEvent::Host3d(Ok(set_up_fedora())), cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("host3d-summary").is_some());
    assert!(cx.debug_bounds("host3d-next").is_none());
}

fn snap(page: Host3dPage, probe: Probe, reason: Option<&str>) -> image::RgbaImage {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let reason = reason.map(str::to_owned);
    s.render_view(size(px(760.), px(600.)), move |_, cx| {
        let mut d = Host3dDialog::new("This computer (qemu:///system)".into(), true, reason);
        d.set_probe(Ok(probe), cx);
        if page == Host3dPage::Review {
            d.show_review(cx);
        }
        d
    })
}

#[test]
fn host_3d_check() {
    let image = snap(
        Host3dPage::Check,
        fresh_fedora(),
        Some(
            "arch-gpu couldn't power on: this host isn't set up for its 3D acceleration. QEMU said: Property 'virtio-vga.venus' not found",
        ),
    );
    assert_snapshot!("host_3d_check", image);
}

#[test]
fn host_3d_review() {
    assert_snapshot!(
        "host_3d_review",
        snap(Host3dPage::Review, fresh_fedora(), None)
    );
}

/// Setting up Venus lowers a VM's security: the review says so plainly
/// before anything runs (not for security research), and links to what
/// seccomp is.
#[gpui::test]
fn setting_up_venus_says_it_lowers_the_vms_security(cx: &mut TestAppContext) {
    let (view, cx, _sent) = window(cx);
    click(cx, "menu-edit");
    click(cx, "menu-item-set-up-3d-acceleration");
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Host3d(Ok(fresh_fedora())), cx)
    });
    cx.run_until_parked();
    click(cx, "host3d-next");
    assert!(cx.debug_bounds("host3d-venus-security").is_some());
    assert!(vo_core::gpu::VENUS_SECURITY.contains("security research"));
    click(cx, "host3d-seccomp-docs");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some(vo_core::gpu::SECCOMP_DOCS_URL)
    );
}

/// A Venus VM on a host whose QEMU wrapper is missing or out of date
/// starts, but Venus can't (its render server is killed), and nothing says
/// why. Powering it on opens Set Up 3D instead, saying so; a host with the
/// current wrapper powers it on.
#[gpui::test]
fn powering_on_a_venus_vm_without_the_current_wrapper_opens_3d_setup(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    let mut venus = fixtures::arch_gpu();
    venus.set_display3d(&vo_model::Display3d {
        accel: vo_model::Accel::Venus,
        render_node: None,
    });
    let xml = venus.to_xml();
    let mut stale = fixtures::local_resources();
    stale.qemu_3d.as_mut().unwrap().wrapper = false;
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Resources(stale), cx);
        w.open_vm("arch-gpu", &xml, cx);
        w.power(vo_ui::main_window::Power::On, cx);
    });
    cx.run_until_parked();
    assert!(
        !sent
            .0
            .borrow()
            .contains(&HostCommand::Start("arch-gpu".into())),
        "{:?}",
        sent.0.borrow()
    );
    assert!(cx.debug_bounds("host3d").is_some());
    assert!(cx.debug_bounds("host3d-reason").is_some(), "says why");

    // With the current wrapper it powers on.
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w.power(vo_ui::main_window::Power::On, cx);
    });
    assert!(
        sent.0
            .borrow()
            .contains(&HostCommand::Start("arch-gpu".into()))
    );
}

/// Will: "it should have documentation around it and the 3d setup wizard
/// should link the wiki". Help, on every page, opens the wiki's page.
#[gpui::test]
fn every_page_of_3d_setup_has_help(cx: &mut TestAppContext) {
    let (view, cx, _sent) = window(cx);
    view.update(cx, |w, cx| {
        w.open_host_3d(0, None, cx);
        w.apply(0, HostEvent::Host3d(Ok(fresh_fedora())), cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("host3d-help").is_some(), "on Check");
    click(cx, "host3d-next");
    assert!(cx.debug_bounds("host3d-help").is_some(), "on Review");
    click(cx, "host3d-apply");
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Host3dApplied(Err("sudo wants a password.".into())),
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("host3d-help").is_some(), "on Done");
    click(cx, "host3d-help");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some(vo_core::host_3d::SETUP_DOCS_URL)
    );
}

/// After running it by hand, Check Again on the failed Done page reads the
/// host again.
#[gpui::test]
fn check_again_after_a_failed_setup_reads_the_host_again(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| {
        w.open_host_3d(0, None, cx);
        w.apply(0, HostEvent::Host3d(Ok(fresh_fedora())), cx);
    });
    click(cx, "host3d-next");
    click(cx, "host3d-apply");
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Host3dApplied(Err("sudo wants a password.".into())),
            cx,
        )
    });
    sent.0.borrow_mut().clear();
    click(cx, "host3d-recheck");
    let d = dialog(&view, cx);
    assert_eq!(d.read_with(cx, |d, _| d.page()), Host3dPage::Check);
    assert_eq!(*sent.0.borrow(), [HostCommand::Probe3d]);
}

/// Set Up stopped because sudo on a remote host wants a password: the
/// steps to run it by hand, with Copy Commands and Check Again beside them.
#[test]
fn host_3d_needs_a_password() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(760.), px(600.)), move |_, cx| {
        let mut d = Host3dDialog::new("vm-host (qemu+ssh)".into(), false, None);
        d.set_probe(Ok(fresh_fedora()), cx);
        d.set_applied(
            Err(vo_core::host_3d::by_hand_steps(
                "qemu+ssh://will@vm-host/system",
                "sudo on this host wants a password, which virt-oxide can't type over ssh.",
            )),
            cx,
        );
        d
    });
    assert_snapshot!("host_3d_needs_a_password", image);
}

/// Esc is Cancel or Close (`tests/escape.rs`). Review has neither, so Esc
/// leaves it be, above all while the fix runs as root.
#[gpui::test]
fn esc_leaves_the_review_page_and_a_running_fix_alone(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    cx.update(|window, cx| window.focus(&view.read(cx).focus_handle(), cx));
    click(cx, "menu-edit");
    click(cx, "menu-item-set-up-3d-acceleration");
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Host3d(Ok(fresh_fedora())), cx)
    });
    click(cx, "host3d-next");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let d = dialog(&view, cx);
    assert_eq!(d.read_with(cx, |d, _| d.page()), Host3dPage::Review);
    click(cx, "host3d-apply");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("host3d-applying").is_some(),
        "still running"
    );
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Host3dApplied(Ok(set_up_fedora())), cx)
    });
    cx.run_until_parked();
    assert_eq!(d.read_with(cx, |d, _| d.page()), Host3dPage::Done);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.host_3d_dialog()).is_none());
    assert_eq!(
        sent.0.borrow().len(),
        2,
        "the probe and the fix only: {:?}",
        sent.0.borrow()
    );
}
