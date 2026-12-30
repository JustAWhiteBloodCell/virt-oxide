//! The New Virtual Machine wizard (VMware's Typical path): installer ISO,
//! name and location, disk size, then a summary and Finish.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::{HostCommand, HostEvent};
use vo_core::osinfo::OsDb;
use vo_model::{DiskBus, Domain, Firmware};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::wizard::{InstallSource, NewVmWizard, WizardEvent, WizardHost, WizardStep};
use vo_ui::{fixtures, theme::UI_FONT};

fn local_host() -> WizardHost {
    WizardHost {
        index: 0,
        label: "This computer (qemu:///system)".into(),
        local: true,
        caps: fixtures::modern_caps(),
        resources: fixtures::local_resources(),
        vm_names: vec!["win11-dev".into(), "arch-gpu".into()],
    }
}

fn remote_host() -> WizardHost {
    WizardHost {
        index: 2,
        label: "homelab".into(),
        local: false,
        caps: fixtures::modern_caps(),
        resources: fixtures::local_resources(),
        vm_names: vec!["truenas".into()],
    }
}

fn wizard_with(
    cx: &mut TestAppContext,
    hosts: Vec<WizardHost>,
) -> (
    Entity<NewVmWizard>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<WizardEvent>>>,
) {
    cx.update(vo_ui::init_components);
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let w = NewVmWizard::new(Arc::new(OsDb::builtin()), hosts, 0, cx);
        cx.subscribe_self(move |_, ev: &WizardEvent, _| log.borrow_mut().push(ev.clone()))
            .detach();
        w
    });
    cx.run_until_parked();
    (view, cx, events)
}

fn wizard(
    cx: &mut TestAppContext,
) -> (
    Entity<NewVmWizard>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<WizardEvent>>>,
) {
    wizard_with(cx, vec![local_host(), remote_host()])
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn type_into(cx: &mut VisualTestContext, id: &'static str, text: &str) {
    click(cx, id);
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input(text);
    cx.run_until_parked();
}

/// Opens the dropdown `menu` (unless it is open), scrolls its list until
/// `item` shows and clicks it.
fn pick(cx: &mut VisualTestContext, menu: &'static str, item: &str) {
    let list: &'static str = Box::leak(format!("{menu}-list").into_boxed_str());
    let item: &'static str = Box::leak(item.to_owned().into_boxed_str());
    cx.run_until_parked();
    if cx.debug_bounds(list).is_none() {
        click(cx, menu);
    }
    for _ in 0..60 {
        let l = cx.debug_bounds(list).expect("the list is open");
        let i = cx
            .debug_bounds(item)
            .unwrap_or_else(|| panic!("{item} listed"));
        if i.center().y < l.bottom() && i.center().y > l.top() {
            break;
        }
        let dy = if i.center().y >= l.bottom() {
            -40.
        } else {
            40.
        };
        cx.simulate_event(gpui::ScrollEvent {
            position: l.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy))),
            ..Default::default()
        });
        cx.run_until_parked();
    }
    click(cx, item);
}

fn step(view: &Entity<NewVmWizard>, cx: &mut VisualTestContext) -> WizardStep {
    view.read_with(cx, |w, _| w.step())
}

#[gpui::test]
fn choosing_a_windows_11_iso_detects_it(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    assert_eq!(step(&view, cx), WizardStep::Install);
    type_into(cx, "iso-path", "/isos/Win11_24H2_English_x64.iso");
    let vm = view.read_with(cx, |w, _| w.vm().clone());
    assert_eq!(vm.os.short_id, "win11");
    assert_eq!(vm.firmware, Firmware::Uefi { secure_boot: true });
    assert!(vm.tpm);
    assert_eq!(vm.disk_bus, DiskBus::Sata);
    assert_eq!(vm.iso.as_deref(), Some("/isos/Win11_24H2_English_x64.iso"));
    assert!(cx.debug_bounds("os-detected").is_some(), "detection card");
}

#[gpui::test]
fn typical_path_creates_and_powers_on(cx: &mut TestAppContext) {
    let (view, cx, events) = wizard(cx);
    type_into(
        cx,
        "iso-path",
        "/isos/Fedora-Workstation-Live-x86_64-41-1.4.iso",
    );
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Name);
    assert!(cx.debug_bounds("pool-default").is_some());
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Disk);
    click(cx, "disk-preset-40");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Network);
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Ready);
    click(cx, "wizard-finish");

    let events = events.borrow();
    let [
        WizardEvent::Create {
            host,
            name,
            xml,
            volumes,
            power_on,
            ..
        },
    ] = events.as_slice()
    else {
        panic!("one Create event, got {events:?}");
    };
    assert_eq!(*host, 0);
    assert_eq!(name, "fedora41");
    assert!(power_on);
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].capacity, 40 << 30);
    let d = Domain::parse(xml).unwrap();
    assert_eq!(d.name(), "fedora41");
    assert_eq!(d.disks()[0].bus, DiskBus::Virtio);
    assert_eq!(
        d.disks()[0].source.as_deref(),
        Some("/var/lib/libvirt/images/fedora41.qcow2")
    );
    assert_eq!(
        d.disks()[1].source.as_deref(),
        Some("/isos/Fedora-Workstation-Live-x86_64-41-1.4.iso")
    );
}

#[gpui::test]
fn an_iso_is_needed_unless_installing_later(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Install);
    assert!(view.read_with(cx, |w, _| w.error().is_some()));
    click(cx, "install-later");
    assert!(view.read_with(cx, |w, _| w.error().is_none()));
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Name);
    assert_eq!(view.read_with(cx, |w, _| w.vm().iso.clone()), None);
}

#[gpui::test]
fn picking_the_os_by_hand(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    type_into(cx, "iso-path", "/isos/custom-build.iso");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().os.short_id.clone()),
        "generic"
    );
    assert!(cx.debug_bounds("os-unknown").is_some());
    click(cx, "os-win10");
    let vm = view.read_with(cx, |w, _| w.vm().clone());
    assert_eq!(vm.os.short_id, "win10");
    assert!(!vm.tpm);
    assert_eq!(vm.name, "win10");
}

#[gpui::test]
fn names_must_be_free_on_the_host(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    click(cx, "install-later");
    click(cx, "wizard-next");
    type_into(cx, "vm-name", "win11-dev");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Name);
    let error = view.read_with(cx, |w, _| w.error().map(str::to_owned));
    assert!(error.unwrap().contains("already exists"));
    type_into(cx, "vm-name", "win11-lab");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Disk);
    // A name typed by hand survives picking another OS.
    click(cx, "wizard-back");
    click(cx, "wizard-back");
    click(cx, "os-fedora41");
    assert_eq!(view.read_with(cx, |w, _| w.vm().name.clone()), "win11-lab");
}

#[gpui::test]
fn remote_hosts_browse_their_own_storage_too(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    assert!(cx.debug_bounds("iso-browse").is_some());
    click(cx, "install-later");
    click(cx, "wizard-host-1");
    assert_eq!(view.read_with(cx, |w, _| w.host().index), 2);
    click(cx, "install-iso");
    // Remote hosts browse the host's storage pools, like virt-manager.
    assert!(cx.debug_bounds("iso-browse").is_some());
}

#[gpui::test]
fn ctrl_n_opens_the_wizard(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    cx.update(vo_ui::bind_keys);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(Recorder::default()));
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    cx.simulate_keystrokes("ctrl-n");
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.new_vm_wizard().is_some()));
}

#[gpui::test]
fn cancel_closes(cx: &mut TestAppContext) {
    let (_, cx, events) = wizard(cx);
    click(cx, "wizard-cancel");
    assert_eq!(events.borrow().as_slice(), [WizardEvent::Cancel]);
}

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

#[gpui::test]
fn the_main_window_creates_the_vm_on_its_host(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w.set_os_db(Arc::new(OsDb::builtin()));
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w
    });
    click(cx, "home-new-vm");
    let wizard = view
        .read_with(cx, |w, _| w.new_vm_wizard())
        .expect("wizard open");
    type_into(cx, "iso-path", "/isos/Win11_24H2_English_x64.iso");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    assert_eq!(step(&wizard, cx), WizardStep::Ready);
    sent.0.borrow_mut().clear();
    click(cx, "wizard-finish");
    let cmds = sent.0.borrow().clone();
    match cmds.as_slice() {
        [
            HostCommand::Define { xml, volumes, .. },
            HostCommand::Start(name),
        ] => {
            assert_eq!(name, "win11");
            assert_eq!(Domain::parse(xml).unwrap().name(), "win11");
            assert_eq!(volumes[0].name, "win11.qcow2");
        }
        other => panic!("expected Define then Start, got {other:?}"),
    }
    assert!(view.read_with(cx, |w, _| w.new_vm_wizard().is_none()));
    assert_eq!(
        view.read_with(cx, |w, _| w.active_tab_title().to_owned()),
        "win11"
    );
}

#[gpui::test]
fn the_network_step_picks_what_the_adapter_joins(cx: &mut TestAppContext) {
    let (view, cx, events) = wizard(cx);
    click(cx, "install-later");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Network);
    let net = |view: &Entity<NewVmWizard>, cx: &mut VisualTestContext| {
        view.read_with(cx, |w, _| w.vm().network.clone())
    };
    assert_eq!(
        net(&view, cx),
        Some(vo_model::NetSource::Network("default".into())),
        "NAT by default"
    );
    click(cx, "wizard-net-bridge");
    type_into(cx, "wizard-net-name", "br-lan");
    assert_eq!(
        net(&view, cx),
        Some(vo_model::NetSource::Bridge("br-lan".into()))
    );
    click(cx, "wizard-net-direct");
    type_into(cx, "wizard-net-name", "enp5s0");
    assert_eq!(
        net(&view, cx),
        Some(vo_model::NetSource::Direct("enp5s0".into()))
    );
    pick(cx, "wizard-nic", "wizard-nic-e1000e");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().nic_model.clone()),
        "e1000e"
    );
    click(cx, "wizard-net-none");
    assert_eq!(net(&view, cx), None);
    assert!(
        cx.debug_bounds("wizard-nic").is_none(),
        "no adapter, no model"
    );
    // Going back to change the OS keeps the choice.
    click(cx, "wizard-back");
    click(cx, "wizard-back");
    click(cx, "wizard-back");
    click(cx, "os-other");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    assert_eq!(net(&view, cx), None);
    click(cx, "wizard-net-user");
    click(cx, "wizard-next");
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { xml, .. }] = events.as_slice() else {
        panic!("one Create event, got {events:?}");
    };
    let d = Domain::parse(xml).unwrap();
    assert_eq!(d.interfaces()[0].source, vo_model::NetSource::User);
}

#[gpui::test]
fn advanced_disk_options_pick_the_bus_and_format(cx: &mut TestAppContext) {
    let (view, cx, events) = wizard(cx);
    click(cx, "install-later");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Disk);
    assert!(cx.debug_bounds("disk-bus-scsi").is_none(), "folded away");
    click(cx, "disk-advanced");
    click(cx, "disk-bus-scsi");
    click(cx, "disk-format-raw");
    let vm = view.read_with(cx, |w, _| w.vm().clone());
    assert_eq!(vm.disk_bus, DiskBus::Scsi);
    assert_eq!(vm.disk_format, vo_core::new_vm::DiskFormat::Raw);
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { xml, volumes, .. }] = events.as_slice() else {
        panic!("one Create event, got {events:?}");
    };
    assert_eq!(volumes[0].format, "raw");
    assert_eq!(Domain::parse(xml).unwrap().disks()[0].bus, DiskBus::Scsi);
}

#[gpui::test]
fn edit_configuration_before_starting(cx: &mut TestAppContext) {
    let (view, cx, events) = wizard(cx);
    click(cx, "install-later");
    for _ in 0..3 {
        click(cx, "wizard-next");
    }
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Ready);
    click(cx, "customize");
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [
        WizardEvent::Create {
            customize,
            power_on,
            ..
        },
    ] = events.as_slice()
    else {
        panic!("one Create event, got {events:?}");
    };
    assert!(customize);
    assert!(power_on);
}

#[gpui::test]
fn customizing_opens_settings_and_starts_the_vm_after(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w.set_os_db(Arc::new(OsDb::builtin()));
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w
    });
    click(cx, "home-new-vm");
    click(cx, "install-later");
    for _ in 0..4 {
        click(cx, "wizard-next");
    }
    // The window is short, so the page scrolls to the checkbox.
    let page = cx.debug_bounds("wizard-page").expect("the page is drawn");
    cx.simulate_event(gpui::ScrollEvent {
        position: page.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-400.))),
        ..Default::default()
    });
    click(cx, "customize");
    sent.0.borrow_mut().clear();
    click(cx, "wizard-finish");
    let cmds = sent.0.borrow().clone();
    let [HostCommand::Define { xml, .. }] = cmds.as_slice() else {
        panic!("Define only, no Start yet: {cmds:?}");
    };
    let name = Domain::parse(xml).unwrap().name().to_owned();
    assert!(view.read_with(cx, |w, _| !w.settings_dialog().is_some()));
    // Once it's defined, Settings opens on it.
    let stored = xml.replacen(
        &format!("<name>{name}</name>"),
        &format!("<name>{name}</name>\n  <uuid>8a4f2c1e-1111-4222-8333-944455556666</uuid>"),
        1,
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Xml {
                name: name.clone(),
                xml: stored,
            },
            cx,
        )
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.settings_dialog().is_some()));
    sent.0.borrow_mut().clear();
    click(cx, "settings-cancel");
    let cmds = sent.0.borrow().clone();
    assert_eq!(
        cmds,
        [HostCommand::Start(name)],
        "starts once Settings closes"
    );
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

#[test]
fn wizard_install_detected() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_iso(
            "/home/will/Downloads/Win11_24H2_English_x64.iso",
            window,
            cx,
        );
        w
    });
    assert_snapshot!("wizard_install_detected", image);
}

#[test]
fn wizard_ready() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_iso(
            "/home/will/Downloads/Win11_24H2_English_x64.iso",
            window,
            cx,
        );
        w.go_to(WizardStep::Ready, cx);
        w
    });
    assert_snapshot!("wizard_ready", image);
}

#[test]
fn wizard_name() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_iso(
            "/home/will/Downloads/Fedora-Workstation-Live-x86_64-41-1.4.iso",
            window,
            cx,
        );
        w.go_to(WizardStep::Name, cx);
        w
    });
    assert_snapshot!("wizard_name", image);
}

#[test]
fn wizard_disk() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_iso(
            "/home/will/Downloads/Fedora-Workstation-Live-x86_64-41-1.4.iso",
            window,
            cx,
        );
        w.go_to(WizardStep::Disk, cx);
        w.show_advanced(cx);
        w
    });
    assert_snapshot!("wizard_disk", image);
}

#[test]
fn wizard_network() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_iso(
            "/home/will/Downloads/Fedora-Workstation-Live-x86_64-41-1.4.iso",
            window,
            cx,
        );
        w.set_network(Some(vo_model::NetSource::Bridge("br0".into())), cx);
        w.go_to(WizardStep::Network, cx);
        w
    });
    assert_snapshot!("wizard_network", image);
}

#[gpui::test]
fn booting_an_existing_disk_image(cx: &mut TestAppContext) {
    let (view, cx, events) = wizard(cx);
    click(cx, "install-disk");
    assert_eq!(
        view.read_with(cx, |w, _| w.source()),
        InstallSource::DiskImage
    );
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Install, "needs a path");
    type_into(cx, "disk-image-path", "/vms/ubuntu-24.04-server.qcow2");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().os.short_id.clone()),
        "ubuntu24.04",
        "guessed from the name"
    );
    click(cx, "wizard-next");
    assert!(cx.debug_bounds("pool-default").is_none(), "no new disk");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Network, "Disk step skipped");
    click(cx, "wizard-back");
    assert_eq!(step(&view, cx), WizardStep::Name);
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Ready);
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { xml, volumes, .. }] = events.as_slice() else {
        panic!("one Create event, got {events:?}");
    };
    assert!(volumes.is_empty());
    let d = Domain::parse(xml).unwrap();
    assert_eq!(
        d.disks()[0].source.as_deref(),
        Some("/vms/ubuntu-24.04-server.qcow2")
    );
}

/// A VMware VM folder with its .vmx, in a fresh temp dir.
fn vmware_folder(tag: &str) -> String {
    // Fixed names: the path shows in a screenshot.
    let dir = std::env::temp_dir().join(format!("vo-wizard-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let vmx = include_str!("../../vo-core/tests/fixtures/vmx/win11.vmx");
    let path = dir.join("Windows 11 x64.vmx");
    std::fs::write(&path, vmx).unwrap();
    path.to_string_lossy().into_owned()
}

#[gpui::test]
fn importing_a_vmware_vm(cx: &mut TestAppContext) {
    let vmx = vmware_folder("import");
    let dir = vmx.rsplit_once('/').unwrap().0.to_owned();
    let (view, cx, events) = wizard(cx);
    click(cx, "install-vmware");
    type_into(cx, "vmx-path", &vmx);
    assert!(cx.debug_bounds("vmx-found").is_some());
    assert!(
        cx.debug_bounds("os-win11").is_none(),
        "the .vmx says the OS"
    );
    let vm = view.read_with(cx, |w, _| w.vm().clone());
    assert_eq!(vm.name, "Windows 11 x64");
    assert_eq!(vm.memory_mib, 8192);
    assert!(vm.tpm);
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Name);
    assert!(
        cx.debug_bounds("pool-default").is_some(),
        "disks go to a pool"
    );
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Network);
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Ready);
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { volumes, xml, .. }] = events.as_slice() else {
        panic!("one Create event, got {events:?}");
    };
    assert_eq!(volumes.len(), 1);
    assert_eq!(
        volumes[0].source.as_deref(),
        Some(format!("{dir}/Windows 11 x64.vmdk").as_str())
    );
    assert_eq!(
        Domain::parse(xml).unwrap().disks()[0].source.as_deref(),
        Some("/var/lib/libvirt/images/Windows 11 x64.qcow2")
    );
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn a_file_that_is_not_a_vmx(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    click(cx, "install-vmware");
    type_into(cx, "vmx-path", "/etc/hostname");
    assert!(cx.debug_bounds("vmx-error").is_some());
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Install);
}

#[test]
fn wizard_vmware_import() {
    let vmx = vmware_folder("snap");
    let dir = vmx.rsplit_once('/').unwrap().0.to_owned();
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), move |window, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_vmx(&vmx, window, cx);
        w
    });
    std::fs::remove_dir_all(dir).ok();
    assert_snapshot!("wizard_vmware_import", image);
}

/// An .ova (tar: .ovf, then disks) in a fresh temp dir.
fn appliance(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!("vo-wizard-ova-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("debian-appliance-{tag}-{}.ova", std::process::id()));
    let mut b = tar::Builder::new(std::fs::File::create(&path).unwrap());
    for (name, data) in [
        (
            "Debian 12.ovf",
            include_bytes!("../../vo-core/tests/fixtures/ovf/debian12.ovf").as_slice(),
        ),
        ("Debian 12-disk1.vmdk", b"one".as_slice()),
        ("Debian 12-disk2.vmdk", b"two".as_slice()),
    ] {
        let mut h = tar::Header::new_ustar();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, name, data).unwrap();
    }
    b.finish().unwrap();
    path.to_string_lossy().into_owned()
}

#[gpui::test]
fn importing_an_ova_appliance(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let ova = appliance("main");
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w.set_os_db(Arc::new(OsDb::builtin()));
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w
    });
    click(cx, "home-new-vm");
    click(cx, "install-vmware");
    type_into(cx, "vmx-path", &ova);
    assert!(cx.debug_bounds("vmx-found").is_some(), "the .ovf was read");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    sent.0.borrow_mut().clear();
    click(cx, "wizard-finish");
    cx.run_until_parked();
    let cmds = sent.0.borrow().clone();
    let [
        HostCommand::Define { volumes, .. },
        HostCommand::Start(name),
    ] = cmds.as_slice()
    else {
        panic!("expected Define then Start after unpacking, got {cmds:?}");
    };
    assert_eq!(name, "Debian 12");
    assert_eq!(volumes.len(), 2);
    let unpacked = volumes[1].source.clone().unwrap();
    assert_eq!(std::fs::read(&unpacked).unwrap(), b"two", "unpacked first");
    // Once the VM is defined, the unpacked copies go.
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Xml {
                name: "Debian 12".into(),
                xml: fixtures::minimal_domain("Debian 12"),
            },
            cx,
        )
    });
    assert!(!std::path::Path::new(&unpacked).exists());
    std::fs::remove_dir_all(std::path::Path::new(&ova).parent().unwrap()).ok();
}

#[gpui::test]
fn help_explains_each_step(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    assert!(cx.debug_bounds("wizard-help-panel").is_none());
    click(cx, "wizard-help");
    assert!(cx.debug_bounds("wizard-help-panel").is_some());
    click(cx, "install-later");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Name);
    assert!(
        cx.debug_bounds("wizard-help-panel").is_some(),
        "on every step"
    );
    click(cx, "wizard-help");
    assert!(cx.debug_bounds("wizard-help-panel").is_none());
}

#[test]
fn wizard_help() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_iso(
            "/home/will/Downloads/Fedora-Workstation-Live-x86_64-41-1.4.iso",
            window,
            cx,
        );
        w.go_to(WizardStep::Network, cx);
        w.show_help(cx);
        w
    });
    assert_snapshot!("wizard_help", image);
}

/// A bhyve host's network step has no macvtap and bhyve's adapters.
#[gpui::test]
fn the_network_step_on_bhyve(cx: &mut TestAppContext) {
    let bhyve = WizardHost {
        index: 0,
        label: "freebsd (bhyve+ssh://freebsd/system)".into(),
        local: false,
        caps: fixtures::bhyve_caps(),
        resources: fixtures::local_resources(),
        vm_names: vec![],
    };
    let (_view, cx, _) = wizard_with(cx, vec![bhyve]);
    click(cx, "install-later");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    assert!(cx.debug_bounds("wizard-net-direct").is_none());
    click(cx, "wizard-nic");
    assert!(cx.debug_bounds("wizard-nic-e1000e").is_none());
    assert!(cx.debug_bounds("wizard-nic-e1000").is_some());
    click(cx, "wizard-net-bridge");
}

#[gpui::test]
fn other_os_still_offers_the_hosts_pools(cx: &mut TestAppContext) {
    let (_, cx, _) = wizard(cx);
    type_into(cx, "iso-path", "/isos/default-minix.iso");
    click(cx, "os-other");
    click(cx, "wizard-next");
    assert!(
        cx.debug_bounds("pool-default").is_some(),
        "the default pool"
    );
}

/// The main window with host 0 connected but its storage not listed yet.
fn window_before_storage(
    cx: &mut TestAppContext,
) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder) {
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w.set_os_db(Arc::new(OsDb::builtin()));
        w
    });
    cx.run_until_parked();
    (view, cx, sent)
}

#[gpui::test]
fn storage_that_arrives_after_the_wizard_opens_is_offered(cx: &mut TestAppContext) {
    // Will: "no active storage pool", then "it suddenly started working".
    let (view, cx, sent) = window_before_storage(cx);
    click(cx, "home-new-vm");
    assert!(
        sent.0.borrow().contains(&HostCommand::FetchResources),
        "the wizard asks for the host's storage"
    );
    type_into(cx, "iso-path", "/isos/minix.iso");
    click(cx, "wizard-next");
    assert!(
        cx.debug_bounds("pool-loading").is_some(),
        "says it's looking"
    );
    assert!(cx.debug_bounds("pool-none").is_none());
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("pool-default").is_some());
    assert!(cx.debug_bounds("pool-loading").is_none());
}

fn host_with_pools(pools: Vec<vo_libvirt::PoolInfo>) -> WizardHost {
    let mut h = local_host();
    h.resources.pools = pools;
    h
}

#[gpui::test]
fn an_inactive_default_pool_is_started_for_the_disk(cx: &mut TestAppContext) {
    let mut pool = fixtures::local_resources().pools[0].clone();
    pool.active = false;
    let dir = pool.path.clone().unwrap();
    let (_, cx, events) = wizard_with(cx, vec![host_with_pools(vec![pool])]);
    type_into(cx, "iso-path", "/isos/minix.iso");
    click(cx, "wizard-next");
    assert!(cx.debug_bounds("pool-default").is_some());
    for _ in 0..3 {
        click(cx, "wizard-next");
    }
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { volumes, .. }] = events.as_slice() else {
        panic!("one Create, got {events:?}")
    };
    assert_eq!(volumes[0].pool, "default");
    assert_eq!(volumes[0].pool_dir.as_deref(), Some(dir.as_str()));
}

#[gpui::test]
fn a_host_without_pools_gets_a_default_one(cx: &mut TestAppContext) {
    let (_, cx, events) = wizard_with(cx, vec![host_with_pools(Vec::new())]);
    type_into(cx, "iso-path", "/isos/minix.iso");
    click(cx, "wizard-next");
    assert!(cx.debug_bounds("pool-default").is_some());
    assert!(cx.debug_bounds("pool-will-create").is_some(), "says so");
    for _ in 0..3 {
        click(cx, "wizard-next");
    }
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { volumes, xml, .. }] = events.as_slice() else {
        panic!("one Create, got {events:?}")
    };
    assert_eq!(volumes[0].pool, "default");
    assert_eq!(
        volumes[0].pool_dir.as_deref(),
        Some("/var/lib/libvirt/images")
    );
    assert!(xml.contains("/var/lib/libvirt/images/"));
}

const QEMU_DEVICE_HELP: &str =
    include_str!("../../vo-core/tests/fixtures/qemu/device-help-8.2.txt");

#[gpui::test]
fn every_adapter_the_hosts_qemu_has_can_be_picked(cx: &mut TestAppContext) {
    // Will: "i need to be able to choose any available network adapter
    // for my qemu-kvm version".
    let mut host = local_host();
    host.resources.nic_models = vo_core::nic::parse_device_help(QEMU_DEVICE_HELP);
    let (view, cx, _) = wizard_with(cx, vec![host]);
    type_into(cx, "iso-path", "/isos/Win11_24H2_English_x64.iso");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Network);
    click(cx, "wizard-nic");
    for m in ["virtio", "e1000e", "igb", "pcnet", "ne2k_pci", "tulip"] {
        let id = format!("wizard-nic-{m}");
        assert!(
            cx.debug_bounds(Box::leak(id.into_boxed_str())).is_some(),
            "{m} offered"
        );
    }
    pick(cx, "wizard-nic", "wizard-nic-vmxnet3");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().nic_model.clone()),
        "vmxnet3"
    );
    click(cx, "wizard-next");
    click(cx, "wizard-finish");
}

#[test]
fn wizard_network_all_adapters() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut host = local_host();
        host.resources.nic_models = vo_core::nic::parse_device_help(QEMU_DEVICE_HELP);
        let mut w = NewVmWizard::new(Arc::new(OsDb::builtin()), vec![host], 0, cx);
        w.set_iso(
            "/home/will/Downloads/Fedora-Workstation-Live-x86_64-41-1.4.iso",
            window,
            cx,
        );
        w.go_to(WizardStep::Network, cx);
        w
    });
    assert_snapshot!("wizard_network_all_adapters", image);
}

#[gpui::test]
fn the_adapter_is_picked_from_an_alphabetical_dropdown(cx: &mut TestAppContext) {
    // Will: "i want a drop down, lexicographical".
    let mut host = local_host();
    host.resources.nic_models = vo_core::nic::parse_device_help(QEMU_DEVICE_HELP);
    let (view, cx, _) = wizard_with(cx, vec![host]);
    type_into(cx, "iso-path", "/isos/Win11_24H2_English_x64.iso");
    for _ in 0..3 {
        click(cx, "wizard-next");
    }
    assert_eq!(step(&view, cx), WizardStep::Network);
    // One closed box, not a wall of buttons.
    assert!(cx.debug_bounds("wizard-nic").is_some());
    assert!(cx.debug_bounds("wizard-nic-list").is_none());
    assert!(cx.debug_bounds("wizard-nic-igb").is_none());
    click(cx, "wizard-nic");
    assert!(cx.debug_bounds("wizard-nic-list").is_some());
    let mut last = None;
    for m in [
        "e1000", "e1000e", "igb", "ne2k_pci", "pcnet", "rtl8139", "tulip", "virtio", "vmxnet3",
    ] {
        let id: &'static str = Box::leak(format!("wizard-nic-{m}").into_boxed_str());
        let y = cx.debug_bounds(id).unwrap_or_else(|| panic!("{m}")).top();
        assert!(last.is_none_or(|l| l < y), "{m} comes after the one before");
        last = Some(y);
    }
    // Clicking the box again shuts it, so does clicking elsewhere.
    click(cx, "wizard-nic");
    assert!(cx.debug_bounds("wizard-nic-list").is_none());
    click(cx, "wizard-nic");
    click(cx, "wizard-net-bridge");
    assert!(cx.debug_bounds("wizard-nic-list").is_none());
    // Picking one chooses it and shuts the list.
    pick(cx, "wizard-nic", "wizard-nic-igb");
    assert_eq!(view.read_with(cx, |w, _| w.vm().nic_model.clone()), "igb");
    assert!(cx.debug_bounds("wizard-nic-list").is_none());
}

#[test]
fn wizard_network_adapter_dropdown() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(620.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut host = local_host();
        host.resources.nic_models = vo_core::nic::parse_device_help(QEMU_DEVICE_HELP);
        let mut w = NewVmWizard::new(Arc::new(OsDb::builtin()), vec![host], 0, cx);
        w.set_iso(
            "/home/will/Downloads/Fedora-Workstation-Live-x86_64-41-1.4.iso",
            window,
            cx,
        );
        w.go_to(WizardStep::Network, cx);
        w.set_nic_menu(true, cx);
        w
    });
    assert_snapshot!("wizard_network_adapter_dropdown", image);
}

/// Will: DOS and Windows 9x run best under QEMU's emulator, not KVM, and
/// that's the wizard's choice for them; Advanced on the last step can
/// still pick KVM, a 32-bit PC and another CPU.
#[gpui::test]
fn windows_98_is_emulated_and_advanced_picks_the_engine_arch_and_cpu(cx: &mut TestAppContext) {
    let (view, cx, events) = wizard(cx);
    type_into(cx, "iso-path", "/isos/Windows 98 SE.iso");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().os.short_id.clone()),
        "win98"
    );
    let vm = view.read_with(cx, |w, _| w.vm().clone());
    assert_eq!(vm.domain_type, "qemu");
    assert_eq!(vm.cpu_model.as_deref(), Some("pentium3"));
    for _ in 0..4 {
        click(cx, "wizard-next");
    }
    assert_eq!(step(&view, cx), WizardStep::Ready);
    assert!(cx.debug_bounds("engine-kvm").is_none(), "folded away");
    click(cx, "engine-advanced");
    click(cx, "engine-kvm");
    assert!(view.read_with(cx, |w, _| w.vm().is_kvm()));
    assert!(
        view.read_with(cx, |w, _| w.vm().warnings())
            .iter()
            .any(|w| w.contains("Windows protection error")),
        "KVM is cautioned for 9x"
    );
    click(cx, "engine-tcg");
    click(cx, "arch-i686");
    click(cx, "cpu-pentium2");
    let vm = view.read_with(cx, |w, _| w.vm().clone());
    assert!(!vm.is_kvm());
    assert_eq!(vm.arch, "i686");
    assert_eq!(vm.cpu_model.as_deref(), Some("pentium2"));
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { xml, .. }] = events.as_slice() else {
        panic!("one Create event, got {events:?}");
    };
    assert!(xml.starts_with("<domain type=\"qemu\""), "{xml}");
    assert!(xml.contains("arch=\"i686\""), "{xml}");
    assert!(xml.contains(">pentium2</model>"), "{xml}");
}

/// A modern guest offers the same choices, KVM first.
#[gpui::test]
fn a_modern_guest_can_be_emulated_from_advanced(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    click(cx, "install-later");
    view.update(cx, |w, cx| w.go_to(WizardStep::Ready, cx));
    click(cx, "engine-advanced");
    assert!(view.read_with(cx, |w, _| w.vm().is_kvm()));
    click(cx, "engine-tcg");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().domain_type.clone()),
        "qemu"
    );
    click(cx, "cpu-best");
    assert_eq!(view.read_with(cx, |w, _| w.vm().cpu_model.clone()), None);
}

/// DOS installs from floppies: an image given as the installer goes in
/// the floppy drive, which the VM boots first.
#[gpui::test]
fn a_dos_boot_floppy_goes_in_the_floppy_drive(cx: &mut TestAppContext) {
    let (view, cx, events) = wizard(cx);
    type_into(cx, "iso-path", "/isos/dos622-disk1.img");
    view.update(cx, |w, cx| w.pick_os(Some("msdos6.22".into()), cx));
    let vm = view.read_with(cx, |w, _| w.vm().clone());
    assert_eq!(vm.floppy.as_deref(), Some("/isos/dos622-disk1.img"));
    assert_eq!(vm.iso, None);
    view.update(cx, |w, cx| w.finish(cx));
    let events = events.borrow();
    let [WizardEvent::Create { xml, .. }] = events.as_slice() else {
        panic!("one Create event, got {events:?}");
    };
    let d = Domain::parse(xml).unwrap();
    let fd = d
        .disks()
        .into_iter()
        .find(|d| d.device == vo_model::DiskDevice::Floppy)
        .expect("a floppy drive");
    assert_eq!(fd.source.as_deref(), Some("/isos/dos622-disk1.img"));
}

#[test]
fn wizard_ready_windows_98_advanced() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(1000.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_iso("/home/will/isos/Windows 98 SE.iso", window, cx);
        w.go_to(WizardStep::Ready, cx);
        w.show_engine_advanced(cx);
        w
    });
    assert_snapshot!("wizard_ready_windows_98_advanced", image);
}

fn zfs_pool() -> vo_libvirt::PoolInfo {
    vo_libvirt::PoolInfo {
        name: "zvols".into(),
        active: true,
        path: Some("/dev/zvol/tank0/vms".into()),
        available: 1 << 42,
        kind: "zfs".into(),
        ..Default::default()
    }
}

/// Will: "if it's a zvol then I guess you shouldn't allow me to choose
/// qcow2".
#[gpui::test]
fn a_zfs_pool_offers_no_qcow2_and_gets_a_block_device(cx: &mut TestAppContext) {
    let dir = fixtures::local_resources().pools[0].clone();
    let (view, cx, events) = wizard_with(cx, vec![host_with_pools(vec![dir, zfs_pool()])]);
    type_into(cx, "iso-path", "/isos/minix.iso");
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "disk-advanced");
    // Picked while the disk was still going to a folder.
    click(cx, "disk-format-qcow2");
    click(cx, "wizard-back");
    click(cx, "pool-zvols");
    click(cx, "wizard-next");
    assert_eq!(step(&view, cx), WizardStep::Disk);
    assert!(cx.debug_bounds("disk-bus-virtio").is_some());
    assert!(cx.debug_bounds("disk-format-qcow2").is_none());
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { xml, volumes, .. }] = events.as_slice() else {
        panic!("one Create, got {events:?}")
    };
    assert_eq!(volumes[0].format, "raw");
    assert!(!volumes[0].name.contains('.'), "{}", volumes[0].name);
    assert!(
        xml.contains("<disk type=\"block\" device=\"disk\""),
        "{xml}"
    );
    assert!(xml.contains("<source dev=\"/dev/zvol/tank0/vms/"), "{xml}");
}

/// libvirt can't make a named volume in these: they hold what's there.
#[gpui::test]
fn pools_that_cant_make_disks_are_not_offered(cx: &mut TestAppContext) {
    let dir = fixtures::local_resources().pools[0].clone();
    let mut iscsi = zfs_pool();
    iscsi.name = "san".into();
    iscsi.kind = "iscsi".into();
    iscsi.path = Some("/dev/disk/by-path".into());
    let (_, cx, _) = wizard_with(cx, vec![host_with_pools(vec![dir, iscsi])]);
    type_into(cx, "iso-path", "/isos/minix.iso");
    click(cx, "wizard-next");
    assert!(cx.debug_bounds("pool-default").is_some());
    assert!(cx.debug_bounds("pool-san").is_none());
}

#[gpui::test]
fn firmware_the_host_reports_after_the_wizard_opens_is_used(cx: &mut TestAppContext) {
    // CI's real hosts: New VM opened as soon as the host connected, before
    // it had said what firmware it has, made Windows 11 a BIOS VM.
    let (view, cx, sent) = window_before_storage(cx);
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx)
    });
    click(cx, "home-new-vm");
    type_into(cx, "iso-path", "/isos/Win11_24H2_English_x64.iso");
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Caps(Some(fixtures::modern_caps())), cx)
    });
    cx.run_until_parked();
    for _ in 0..4 {
        click(cx, "wizard-next");
    }
    sent.0.borrow_mut().clear();
    click(cx, "wizard-finish");
    let cmds = sent.0.borrow().clone();
    let Some(HostCommand::Define { xml, .. }) = cmds.first() else {
        panic!("expected Define, got {cmds:?}");
    };
    assert_eq!(
        Domain::parse(xml).unwrap().firmware(),
        vo_model::Firmware::Uefi { secure_boot: true },
        "{xml}"
    );
}

#[gpui::test]
fn a_vm_the_host_could_not_make_says_why_not_that_it_cant_power_on(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(Recorder::default()));
        w
    });
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Failed {
                name: "fedora41".into(),
                action: HostCommand::define(String::new()).verb(),
                error: "lvcreate failed: Volume group \"vg0\" has insufficient free space".into(),
            },
            cx,
        );
        w.apply(
            0,
            HostEvent::Failed {
                name: "fedora41".into(),
                action: HostCommand::Start(String::new()).verb(),
                error: "no domain named fedora41".into(),
            },
            cx,
        );
    });
    let notice = view.read_with(cx, |w, _| w.notice().map(str::to_owned));
    assert!(
        notice
            .as_deref()
            .is_some_and(|n| n.contains("insufficient free space")),
        "{notice:?}"
    );
}

#[gpui::test]
fn other_picks_a_type_then_any_version_the_os_database_has(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    click(cx, "install-later");
    assert!(cx.debug_bounds("os-versions").is_none(), "shut until Other");
    click(cx, "os-win10");
    click(cx, "os-other");
    assert!(view.read_with(cx, |w, _| w.other_open()));
    assert_eq!(view.read_with(cx, |w, _| w.os().map(str::to_owned)), None);
    assert_eq!(
        view.read_with(cx, |w, _| w.os_kind()),
        vo_core::osinfo::OsKind::Windows,
        "opens on the type of the OS picked before"
    );
    // Versions the chips don't offer.
    assert_eq!(
        view.read_with(cx, |w, _| w.os_versions()),
        ["win11", "win10", "winme", "win98", "win95", "win3.1"]
    );
    click(cx, "os-version-win98");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().os.short_id.clone()),
        "win98"
    );
    click(cx, "os-kind-other");
    assert_eq!(
        view.read_with(cx, |w, _| w.os_versions()),
        ["freedos1.3", "msdos6.22"]
    );
    click(cx, "os-kind-linux");
    type_into(cx, "os-search", "deb");
    assert_eq!(view.read_with(cx, |w, _| w.os_versions()), ["debian13"]);
    click(cx, "os-version-debian13");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().os.short_id.clone()),
        "debian13"
    );
    click(cx, "os-version-none");
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().os.short_id.clone()),
        "generic"
    );
    // A chip shuts the lists.
    click(cx, "os-fedora41");
    assert!(cx.debug_bounds("os-versions").is_none());
    assert_eq!(
        view.read_with(cx, |w, _| w.vm().os.short_id.clone()),
        "fedora41"
    );
}

#[test]
fn wizard_install_other() {
    let mut s = snap();
    let image = s.render_view(size(px(920.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = NewVmWizard::new(
            Arc::new(OsDb::builtin()),
            vec![local_host(), remote_host()],
            0,
            cx,
        );
        w.set_source(InstallSource::Later, cx);
        w.pick_other(cx);
        w.pick_os_kind(vo_core::osinfo::OsKind::Windows, cx);
        w.pick_os(Some("win98".into()), cx);
        w
    });
    assert_snapshot!("wizard_install_other", image);
}

#[gpui::test]
fn a_detected_iso_shuts_other_and_shows_as_its_chip(cx: &mut TestAppContext) {
    let (view, cx, _) = wizard(cx);
    click(cx, "os-other");
    assert!(view.read_with(cx, |w, _| w.other_open()));
    type_into(cx, "iso-path", "/isos/Win11_24H2_English_x64.iso");
    assert!(!view.read_with(cx, |w, _| w.other_open()));
    assert!(cx.debug_bounds("os-versions").is_none());
    assert_eq!(
        view.read_with(cx, |w, _| w.os().map(str::to_owned)),
        Some("win11".into())
    );
}

#[gpui::test]
fn many_hosts_wrap_and_the_page_scrolls_to_every_one(cx: &mut TestAppContext) {
    let hosts: Vec<WizardHost> = (0..24)
        .map(|i| WizardHost {
            index: i,
            label: format!("lab-server-{i:02}.example.net"),
            ..remote_host()
        })
        .collect();
    let (view, cx, _) = wizard_with(cx, hosts);
    cx.simulate_resize(size(px(900.), px(560.)));
    cx.run_until_parked();
    let page = cx.debug_bounds("wizard-page").expect("page drawn");
    // Every host's chip stays inside the page sideways: they wrap.
    for i in 0..24 {
        let id: &'static str = Box::leak(format!("wizard-host-{i}").into_boxed_str());
        let b = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} drawn"));
        assert!(
            b.left() >= page.left() && b.right() <= page.right(),
            "{id} {b:?} runs off {page:?}"
        );
    }
    // The page scrolls down to the end, and the last host can be picked.
    cx.simulate_event(gpui::ScrollEvent {
        position: page.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-5000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    click(cx, "wizard-host-23");
    assert_eq!(view.read_with(cx, |w, _| w.host().index), 23);
}

/// "its not picking up uefi firmware on my aarch64 laptop": an aarch64
/// host's New VM makes an aarch64 UEFI VM, and Advanced offers no x86 PC
/// or CPU model for it.
#[gpui::test]
fn an_aarch64_host_makes_an_aarch64_uefi_vm(cx: &mut TestAppContext) {
    let arm = WizardHost {
        index: 0,
        label: "This computer (qemu:///system)".into(),
        local: true,
        caps: fixtures::aarch64_caps(),
        resources: fixtures::local_resources(),
        vm_names: vec![],
    };
    let (view, cx, events) = wizard_with(cx, vec![arm]);
    type_into(
        cx,
        "iso-path",
        "/isos/Fedora-Workstation-Live-aarch64-41.iso",
    );
    for _ in 0..4 {
        click(cx, "wizard-next");
    }
    assert_eq!(step(&view, cx), WizardStep::Ready);
    click(cx, "engine-advanced");
    assert!(cx.debug_bounds("engine-tcg").is_some());
    assert!(cx.debug_bounds("arch-i686").is_none(), "no 32-bit PC");
    assert!(
        cx.debug_bounds("cpu-pentium3").is_none(),
        "no x86 CPU models"
    );
    click(cx, "wizard-finish");
    let events = events.borrow();
    let [WizardEvent::Create { xml, .. }] = events.as_slice() else {
        panic!("one Create event, got {events:?}");
    };
    assert!(xml.contains("arch=\"aarch64\""), "{xml}");
    assert!(xml.contains("machine=\"virt-10.0\""), "{xml}");
    assert_eq!(
        Domain::parse(xml).unwrap().firmware(),
        Firmware::Uefi { secure_boot: false }
    );
}

/// A 32-bit PC picked under Advanced on an x86 host doesn't follow the VM
/// to an aarch64 host, and the aarch64 disk step has no IDE.
#[gpui::test]
fn moving_to_an_aarch64_host_drops_the_picked_pc(cx: &mut TestAppContext) {
    let arm = WizardHost {
        index: 1,
        label: "macbookair".into(),
        local: false,
        caps: fixtures::aarch64_caps(),
        resources: fixtures::local_resources(),
        vm_names: vec![],
    };
    let (view, cx, _) = wizard_with(cx, vec![local_host(), arm]);
    click(cx, "install-later");
    for _ in 0..4 {
        click(cx, "wizard-next");
    }
    assert_eq!(step(&view, cx), WizardStep::Ready);
    click(cx, "engine-advanced");
    click(cx, "arch-i686");
    click(cx, "cpu-pentium3");
    assert_eq!(view.read_with(cx, |w, _| w.vm().arch.clone()), "i686");
    for _ in 0..4 {
        click(cx, "wizard-back");
    }
    while cx.debug_bounds("disk-advanced").is_none() {
        click(cx, "wizard-next");
    }
    click(cx, "disk-advanced");
    click(cx, "disk-bus-ide");
    while cx.debug_bounds("wizard-host-1").is_none() {
        click(cx, "wizard-back");
    }
    click(cx, "wizard-host-1");
    let vm = view.read_with(cx, |w, _| w.vm().clone());
    assert_eq!(vm.arch, "aarch64");
    assert_eq!(vm.cpu_model, None, "no Pentium III on ARM");
    assert_ne!(vm.disk_bus, DiskBus::Ide, "virt has no IDE");
    assert!(vm.machine.starts_with("virt"), "{}", vm.machine);
    while cx.debug_bounds("disk-advanced").is_none() {
        click(cx, "wizard-next");
    }
    if cx.debug_bounds("disk-bus-sata").is_none() {
        click(cx, "disk-advanced");
    }
    assert!(cx.debug_bounds("disk-bus-sata").is_some());
    assert!(cx.debug_bounds("disk-bus-ide").is_none(), "virt has no IDE");
}
