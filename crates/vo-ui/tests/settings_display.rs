//! VM Settings: Display and GPU. 3D acceleration (virgl, Venus) on a host
//! render node, PCI passthrough of whole cards, and the host checks.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::gpu::Level;
use vo_model::{Accel, Domain};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsEvent, SettingsPage};
use vo_ui::{fixtures, theme::UI_FONT};

fn dialog(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
    });
    cx.run_until_parked();
    (view, cx)
}

fn click(cx: &mut VisualTestContext, id: &str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(Box::leak(id.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{id} is not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn saved(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> Domain {
    let xml = view
        .read_with(cx, |d, _| d.pending_xml())
        .expect("there are changes to save");
    Domain::parse(&xml).unwrap()
}

#[gpui::test]
fn the_display_row_opens_the_page(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-display");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Display);
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[gpui::test]
fn virgl_renders_on_the_gpu_the_vm_does_not_take(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-display");
    click(cx, "settings-accel-virgl");
    let d3 = saved(&view, cx).display3d();
    assert_eq!(d3.accel, Accel::Virgl);
    // arch-gpu takes the AMD card, so the Intel iGPU renders.
    assert_eq!(d3.render_node.as_deref(), Some("/dev/dri/renderD128"));
    // The passed-through card is not offered.
    click(cx, "settings-render-0000:03:00.0");
    assert_eq!(
        saved(&view, cx).display3d().render_node.as_deref(),
        Some("/dev/dri/renderD128")
    );
    click(cx, "settings-accel-basic");
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[gpui::test]
fn venus_is_virgl_plus_vulkan(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-display");
    click(cx, "settings-accel-venus");
    assert_eq!(saved(&view, cx).display3d().accel, Accel::Venus);
    // The host's QEMU and Vulkan drivers are checked, not just named.
    view.read_with(cx, |d, _| {
        let checks = d.gpu_checks();
        assert!(
            checks
                .iter()
                .any(|c| c.level == Level::Ok && c.text == "QEMU 10.1.0 supports Venus."),
            "{checks:?}"
        );
        assert!(
            checks
                .iter()
                .any(|c| c.level == Level::Ok && c.text == "Vulkan driver on the host: radeon."),
            "{checks:?}"
        );
    });
}

/// Ubuntu's QEMU without qemu-system-modules-opengl: libvirt would give
/// the VM a 2D virtio-vga, which refuses `venus` at power on. Settings
/// says so before then, and offers to set the host up.
#[gpui::test]
fn venus_on_a_qemu_without_its_3d_display_says_so_and_offers_setup(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let mut resources = fixtures::local_resources();
    resources.qemu_3d = Some(vo_core::host::Qemu3d::default());
    let (view, cx) = cx.add_window_view(move |_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(resources)
    });
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    click(cx, "hardware-display");
    assert!(
        cx.debug_bounds("settings-setup-3d").is_none(),
        "nothing to set up for 2D"
    );
    click(cx, "settings-accel-venus");
    view.read_with(cx, |d, _| {
        let checks = d.gpu_checks();
        assert!(
            checks
                .iter()
                .any(|c| c.level == Level::Fail && c.text.contains("virtio-vga-gl")),
            "{checks:?}"
        );
    });
    click(cx, "settings-setup-3d");
    assert_eq!(*events.borrow(), [SettingsEvent::Setup3d]);
}

/// A QEMU with the GL display but older than 9.2: virgl yes, Venus no.
#[gpui::test]
fn venus_on_a_qemu_without_venus_is_refused_in_the_checks(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let mut resources = fixtures::local_resources();
    resources.qemu_3d = Some(vo_core::host::Qemu3d {
        gl: vec!["virtio-vga-gl".into()],
        venus: false,
        wrapper: true,
    });
    let (view, cx) = cx.add_window_view(move |_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(resources)
    });
    click(cx, "hardware-display");
    click(cx, "settings-accel-venus");
    let fails = |view: &Entity<SettingsDialog>, cx: &mut VisualTestContext| {
        view.read_with(cx, |d, _| {
            d.gpu_checks()
                .into_iter()
                .filter(|c| c.level == Level::Fail)
                .count()
        })
    };
    assert_eq!(fails(&view, cx), 1);
    click(cx, "settings-accel-virgl");
    assert_eq!(fails(&view, cx), 0, "virgl works");
}

/// Venus VMs run QEMU through virt-oxide's wrapper (which lets only them
/// start the render server). On a host without it yet, the VM couldn't
/// power on: the checks say so and offer setup. virgl doesn't need it.
#[gpui::test]
fn venus_on_a_host_without_the_qemu_wrapper_says_so_and_offers_setup(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let mut resources = fixtures::local_resources();
    resources.qemu_3d = Some(vo_core::host::Qemu3d {
        gl: vec!["virtio-vga-gl".into()],
        venus: true,
        wrapper: false,
    });
    let (view, cx) = cx.add_window_view(move |_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(resources)
    });
    click(cx, "hardware-display");
    click(cx, "settings-accel-venus");
    let fails = |view: &Entity<SettingsDialog>, cx: &mut VisualTestContext| {
        view.read_with(cx, |d, _| {
            d.gpu_checks()
                .into_iter()
                .filter(|c| c.level == Level::Fail)
                .map(|c| c.text.to_string())
                .collect::<Vec<_>>()
        })
    };
    let f = fails(&view, cx);
    assert!(
        f.len() == 1 && f[0].contains("sandbox") && f[0].contains("Set up 3D"),
        "{f:?}"
    );
    assert!(cx.debug_bounds("settings-setup-3d").is_some());
    click(cx, "settings-accel-virgl");
    assert!(fails(&view, cx).is_empty(), "virgl works");
}

/// Venus lowers the VM's security for now (its QEMU's seccomp sandbox
/// is loosened, and the guest drives the host's GPU driver): choosing it
/// says so, says not to use it for security research, and links to what
/// seccomp is. virgl and 2D don't.
#[gpui::test]
fn choosing_venus_says_it_lowers_the_vms_security(cx: &mut TestAppContext) {
    let (_view, cx) = dialog(cx);
    click(cx, "hardware-display");
    assert!(cx.debug_bounds("settings-venus-security").is_none());
    click(cx, "settings-accel-venus");
    assert!(cx.debug_bounds("settings-venus-security").is_some());
    click(cx, "settings-seccomp-docs");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some(vo_core::gpu::SECCOMP_DOCS_URL)
    );
    click(cx, "settings-accel-virgl");
    assert!(cx.debug_bounds("settings-venus-security").is_none());
}

#[gpui::test]
fn passthrough_takes_and_returns_the_whole_card(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-display");
    click(cx, "settings-pci-0000:03:00.0");
    assert!(saved(&view, cx).pci_hostdevs().is_empty());
    // With the card back on the host it can render.
    click(cx, "settings-accel-virgl");
    click(cx, "settings-render-0000:03:00.0");
    assert_eq!(
        saved(&view, cx).display3d().render_node.as_deref(),
        Some("/dev/dri/renderD129")
    );
    // Passing it through again moves rendering off it.
    click(cx, "settings-pci-0000:03:00.0");
    let d = saved(&view, cx);
    assert_eq!(d.pci_hostdevs(), vec!["0000:03:00.0", "0000:03:00.1"]);
    assert_eq!(
        d.display3d().render_node.as_deref(),
        Some("/dev/dri/renderD128")
    );
}

#[gpui::test]
fn checks_explain_the_rebind(cx: &mut TestAppContext) {
    let (view, _cx) = dialog(cx);
    view.read_with(_cx, |d, _| {
        let checks = d.gpu_checks();
        assert!(
            checks
                .iter()
                .any(|c| c.level == Level::Ok && c.text.contains("IOMMU group 14")),
            "{checks:?}"
        );
        assert!(
            checks
                .iter()
                .any(|c| c.level == Level::Warn && c.text.contains("amdgpu")),
            "{checks:?}"
        );
    });
}

#[gpui::test]
fn without_host_devices_passthrough_is_still_shown(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Display, cx);
        d
    });
    cx.run_until_parked();
    // The VM's own hostdevs can still be removed.
    click(cx, "settings-pci-0000:03:00.0");
    assert_eq!(saved(&view, cx).pci_hostdevs(), vec!["0000:03:00.1"]);
}

#[test]
fn settings_display_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources());
        d.show(SettingsPage::Display, cx);
        d.set_accel(Accel::Virgl, cx);
        d
    });
    assert_snapshot!("settings_display_page", image);
}

#[test]
fn settings_display_venus() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources());
        d.show(SettingsPage::Display, cx);
        d.set_accel(Accel::Venus, cx);
        d
    });
    assert_snapshot!("settings_display_venus", image);
}

fn ticked(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |d, _| d.spice_gl())
}

/// SPICE OpenGL is a clearly named switch under 3D. Will wanted it on
/// whenever virgl or Venus is, now the console shows its frames; it can
/// still be unticked.
#[gpui::test]
fn spice_opengl_comes_on_with_3d_and_can_be_unticked(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-display");
    assert!(
        cx.debug_bounds("settings-spice-gl").is_none(),
        "2D has no OpenGL"
    );
    click(cx, "settings-accel-virgl");
    assert!(ticked(&view, cx));
    let d = saved(&view, cx);
    assert!(d.spice_gl(), "{}", d.to_xml());
    assert!(!d.to_xml().contains("egl-headless"), "{}", d.to_xml());
    assert_eq!(
        d.display3d().render_node.as_deref(),
        Some("/dev/dri/renderD128")
    );
    assert!(
        cx.debug_bounds("settings-spice-gl-black").is_none(),
        "no warning that the console goes black: it shows the frames"
    );

    click(cx, "settings-spice-gl");
    assert!(
        !saved(&view, cx).spice_gl(),
        "unticked, 3D is drawn off-screen"
    );
    // Moving between virgl and Venus keeps what was picked.
    click(cx, "settings-accel-venus");
    assert!(!ticked(&view, cx));
    click(cx, "settings-spice-gl");
    click(cx, "settings-accel-virgl");
    assert!(ticked(&view, cx));
    // Back to 2D takes OpenGL with it.
    click(cx, "settings-accel-basic");
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
    assert!(!ticked(&view, cx));
}

#[gpui::test]
fn a_spice_opengl_vm_opens_ticked_and_can_be_switched_off(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let mut domain = fixtures::arch_gpu();
    domain.set_display3d(&vo_model::Display3d {
        accel: Accel::Virgl,
        render_node: Some("/dev/dri/renderD128".into()),
    });
    assert!(domain.set_spice_gl(true));
    let (view, cx) = cx.add_window_view(move |_, cx| {
        SettingsDialog::new(domain, fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
    });
    view.update(cx, |d, cx| d.show(SettingsPage::Display, cx));
    assert!(ticked(&view, cx));
    assert_eq!(
        view.read_with(cx, |d, _| d.pending_xml()),
        None,
        "untouched"
    );
    click(cx, "settings-spice-gl");
    let d = saved(&view, cx);
    assert!(!d.spice_gl());
    assert!(d.to_xml().contains("egl-headless"), "{}", d.to_xml());
}

/// GPU buffers can't cross the network, so a VM on a remote host keeps
/// rendering off-screen.
#[gpui::test]
fn spice_opengl_cannot_be_ticked_for_a_remote_host(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx).with_resources(
            vo_core::host::HostResources {
                remote: true,
                ..fixtures::local_resources()
            },
        )
    });
    view.update(cx, |d, cx| d.show(SettingsPage::Display, cx));
    click(cx, "settings-accel-virgl");
    assert!(!ticked(&view, cx), "not ticked with 3D on a remote host");
    click(cx, "settings-spice-gl");
    assert!(!ticked(&view, cx));
    assert!(!saved(&view, cx).spice_gl());
}

#[test]
fn settings_display_spice_gl() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources());
        d.show(SettingsPage::Display, cx);
        d.set_accel(Accel::Virgl, cx);
        d.set_spice_gl(true, cx);
        d
    });
    assert_snapshot!("settings_display_spice_gl", image);
}

const ROUTER_XML: &str = include_str!("../../vo-model/tests/fixtures/router-no-video.xml");

fn dialog_with(
    cx: &mut TestAppContext,
    domain: Domain,
    caps: vo_core::firmware::FirmwareCaps,
) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(domain, caps, cx).with_resources(fixtures::local_resources())
    });
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn picking_vnc_makes_the_console_display_vnc(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-display");
    assert_eq!(
        view.read_with(cx, |d, _| d.display_protocol()).as_deref(),
        Some("spice")
    );
    click(cx, "settings-protocol-vnc");
    assert_eq!(saved(&view, cx).displays(), vec!["vnc".to_owned()]);
    click(cx, "settings-protocol-spice");
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[gpui::test]
fn a_protocol_the_hosts_qemu_lacks_cannot_be_picked(cx: &mut TestAppContext) {
    let mut caps = fixtures::modern_caps();
    caps.spice = false;
    let (view, cx) = dialog_with(cx, fixtures::arch_gpu(), caps);
    click(cx, "hardware-display");
    click(cx, "settings-protocol-vnc");
    click(cx, "settings-protocol-spice");
    assert_eq!(saved(&view, cx).displays(), vec!["vnc".to_owned()]);
}

#[gpui::test]
fn the_video_card_offers_what_the_host_lists(cx: &mut TestAppContext) {
    let mut caps = fixtures::modern_caps();
    caps.video_models = ["vga", "virtio", "none"].map(String::from).to_vec();
    let (view, cx) = dialog_with(cx, fixtures::arch_gpu(), caps);
    click(cx, "hardware-display");
    assert!(cx.debug_bounds("settings-video-vga").is_some());
    assert!(cx.debug_bounds("settings-video-qxl").is_none());
    click(cx, "settings-video-vga");
    assert_eq!(saved(&view, cx).video_model().as_deref(), Some("vga"));
}

#[gpui::test]
fn no_video_card_says_the_serial_console_is_its_console(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-display");
    assert!(cx.debug_bounds("settings-no-video-note").is_none());
    click(cx, "settings-video-none");
    assert!(cx.debug_bounds("settings-no-video-note").is_some());
    assert!(!saved(&view, cx).has_video());
}

#[gpui::test]
fn giving_the_router_a_video_card_gives_it_a_screen(cx: &mut TestAppContext) {
    let router = Domain::parse(ROUTER_XML).unwrap();
    let (view, cx) = dialog_with(cx, router, fixtures::modern_caps());
    click(cx, "hardware-display");
    assert!(cx.debug_bounds("settings-no-video-note").is_some());
    click(cx, "settings-video-virtio");
    let d = saved(&view, cx);
    assert!(d.has_video());
    assert_eq!(d.display_protocol().as_deref(), Some("spice"));
}

#[gpui::test]
fn a_card_other_than_virtio_turns_3d_off(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-display");
    click(cx, "settings-accel-virgl");
    assert_eq!(
        view.read_with(cx, |d, _| d.video_model()).as_deref(),
        Some("virtio")
    );
    click(cx, "settings-video-qxl");
    let d = saved(&view, cx);
    assert_eq!(d.display3d().accel, Accel::Basic);
    assert_eq!(d.video_model().as_deref(), Some("qxl"));
}

#[test]
fn settings_display_no_video() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(
            Domain::parse(ROUTER_XML).unwrap(),
            fixtures::modern_caps(),
            cx,
        )
        .with_resources(fixtures::local_resources());
        d.show(SettingsPage::Display, cx);
        d
    });
    assert_snapshot!("settings_display_no_video", image);
}
