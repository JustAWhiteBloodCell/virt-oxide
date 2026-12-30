//! Restart, Reset and Delete from the VM menu, and renaming from Settings.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::host::{HostCommand, HostEvent};
use vo_core::library::VmNode;
use vo_model::PowerState;
use vo_ui::fixtures;
use vo_ui::main_window::{HostLink, MainWindow};

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder) {
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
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
    cx.run_until_parked();
    (view, cx, sent)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn open_arch(view: &Entity<MainWindow>, cx: &mut VisualTestContext, sent: &Recorder) {
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx)
    });
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
}

#[gpui::test]
fn restart_and_reset_go_to_a_running_vm(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_vm("win11-dev", fixtures::WIN11_XML, cx));
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    click(cx, "menu-vm");
    click(cx, "menu-item-restart-guest");
    click(cx, "menu-vm");
    click(cx, "menu-item-reset");
    assert_eq!(
        *sent.0.borrow(),
        vec![
            HostCommand::Reboot("win11-dev".into()),
            HostCommand::Reset("win11-dev".into())
        ]
    );
}

#[gpui::test]
fn delete_asks_which_disks_to_remove_too(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    let d = view
        .read_with(cx, |w, _| w.delete_dialog())
        .expect("dialog");
    d.read_with(cx, |d, _| assert_eq!(d.checked(), vec![true, false]));
    // Keep the disk, delete the ISO (for the sake of the test).
    click(cx, "delete-disk-0");
    click(cx, "delete-disk-1");
    click(cx, "delete-confirm");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::Delete {
            name: "arch-gpu".into(),
            disks: vec!["/var/lib/libvirt/images/archlinux-2026.12.01-x86_64.iso".into()],
        }]
    );
    view.read_with(cx, |w, _| {
        assert!(w.delete_dialog().is_none());
        assert_eq!(w.tab_titles(), ["Home"], "its tab closes");
    });
}

const ARCH_ZVOL: &str = "/dev/zvol/tank0/vms/arch-gpu";

/// arch-gpu with its hard disk on a ZFS volume.
fn arch_on_zvol() -> String {
    fixtures::ARCH_GPU_XML.replace("/var/lib/libvirt/images/arch-gpu.qcow2", ARCH_ZVOL)
}

fn zvol_snapshots(found: Result<Vec<String>, String>) -> HostEvent {
    HostEvent::DiskSnapshots {
        name: "arch-gpu".into(),
        found: vec![(ARCH_ZVOL.into(), found)],
    }
}

#[gpui::test]
fn a_zvol_with_zfs_snapshots_is_kept_and_the_vm_deleted_anyway(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    let xml = arch_on_zvol();
    view.update(cx, |w, cx| w.open_vm("arch-gpu", &xml, cx));
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::FetchDiskSnapshots {
            name: "arch-gpu".into(),
            paths: vec![ARCH_ZVOL.into()],
        }]
    );
    sent.0.borrow_mut().clear();
    click(cx, "delete-confirm");
    assert!(sent.0.borrow().is_empty(), "waits for the snapshots");
    view.update(cx, |w, cx| {
        w.apply(0, zvol_snapshots(Ok(vec!["2025-12-30".into()])), cx)
    });
    cx.run_until_parked();
    let d = view
        .read_with(cx, |w, _| w.delete_dialog())
        .expect("dialog");
    d.read_with(cx, |d, _| {
        assert_eq!(d.checked(), vec![false, false]);
        assert_eq!(d.kept(), vec![true, false]);
    });
    click(cx, "delete-disk-0");
    d.read_with(cx, |d, _| {
        assert_eq!(d.checked(), vec![false, false], "locked")
    });
    click(cx, "delete-confirm");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::Delete {
            name: "arch-gpu".into(),
            disks: vec![],
        }]
    );
}

#[gpui::test]
fn a_zvol_whose_snapshots_cant_be_read_stays_ticked(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    let xml = arch_on_zvol();
    view.update(cx, |w, cx| w.open_vm("arch-gpu", &xml, cx));
    cx.run_until_parked();
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    view.update(cx, |w, cx| {
        w.apply(0, zvol_snapshots(Err("zfs: command not found".into())), cx)
    });
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    click(cx, "delete-confirm");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::Delete {
            name: "arch-gpu".into(),
            disks: vec![ARCH_ZVOL.into()],
        }]
    );
}

#[gpui::test]
fn cancel_deletes_nothing(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    click(cx, "delete-cancel");
    assert!(sent.0.borrow().is_empty());
    assert!(view.read_with(cx, |w, _| w.delete_dialog()).is_none());
}

/// Clicks the VM name field in Settings and replaces what's in it.
fn type_name(cx: &mut VisualTestContext, text: &str) {
    click(cx, "vm-name");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn open_settings_name(view: &Entity<MainWindow>, cx: &mut VisualTestContext) {
    view.update(cx, |w, cx| w.open_settings(cx));
    cx.run_until_parked();
    click(cx, "hardware-name");
}

#[gpui::test]
fn a_running_vm_cant_be_deleted_or_renamed(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_vm("win11-dev", fixtures::WIN11_XML, cx));
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    click(cx, "menu-vm");
    click(cx, "menu-item-delete");
    view.read_with(cx, |w, _| assert!(w.delete_dialog().is_none()));
    // Settings shows its name greyed out, with no field to type in.
    open_settings_name(&view, cx);
    assert!(cx.debug_bounds("vm-name-running").is_some());
    type_name(cx, "win11-renamed");
    click(cx, "settings-ok");
    assert!(
        !sent
            .0
            .borrow()
            .iter()
            .any(|c| matches!(c, HostCommand::Rename { .. })),
        "{:?}",
        sent.0.borrow()
    );
}

#[gpui::test]
fn the_vm_menu_has_no_rename(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    click(cx, "menu-vm");
    assert!(cx.debug_bounds("menu-item-clone").is_some());
    assert!(cx.debug_bounds("menu-item-rename").is_none());
}

#[gpui::test]
fn rename_checks_the_name_then_renames_and_the_tab_follows(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    open_settings_name(&view, cx);
    type_name(cx, "debian-13-build");
    assert!(cx.debug_bounds("vm-name-problem").is_some());
    let d = view
        .read_with(cx, |w, _| w.settings_dialog())
        .expect("settings");
    d.read_with(cx, |d, _| {
        assert_eq!(
            d.name_problem().as_deref(),
            Some("There's already a VM called debian-13-build")
        )
    });
    click(cx, "settings-ok");
    assert!(sent.0.borrow().is_empty(), "a taken name isn't sent");
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_some());
    type_name(cx, "arch-workstation");
    assert!(cx.debug_bounds("vm-name-problem").is_none());
    click(cx, "settings-ok");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::Rename {
            name: "arch-gpu".into(),
            new_name: "arch-workstation".into(),
        }]
    );
    assert!(view.read_with(cx, |w, _| w.settings_dialog()).is_none());
    // The host lists it under the new name: the tab follows.
    let mut vms: Vec<VmNode> = view.read_with(cx, |w, _| w.hosts()[0].vms.clone());
    for v in &mut vms {
        if v.name == "arch-gpu" {
            v.name = "arch-workstation".into();
        }
    }
    vms.sort_by(|a, b| a.name.cmp(&b.name));
    view.update(cx, |w, cx| w.apply(0, HostEvent::Domains(vms), cx));
    assert_eq!(
        view.read_with(cx, |w, _| w.active_tab_title().to_owned()),
        "arch-workstation"
    );
    let _ = PowerState::ShutOff;
}

/// After a rename, the tab's definition is read again under the new name,
/// so the next save doesn't send the old name with the same UUID (libvirt:
/// "domain 'default-psp' is already defined with uuid …").
#[gpui::test]
fn settings_saved_after_a_rename_keep_the_new_name(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    open_settings_name(&view, cx);
    type_name(cx, "arch-workstation");
    click(cx, "settings-ok");
    sent.0.borrow_mut().clear();
    let mut vms: Vec<VmNode> = view.read_with(cx, |w, _| w.hosts()[0].vms.clone());
    for v in &mut vms {
        if v.name == "arch-gpu" {
            v.name = "arch-workstation".into();
        }
    }
    vms.sort_by(|a, b| a.name.cmp(&b.name));
    view.update(cx, |w, cx| w.apply(0, HostEvent::Domains(vms), cx));
    cx.run_until_parked();
    assert!(
        sent.0
            .borrow()
            .contains(&HostCommand::FetchXml("arch-workstation".into())),
        "{:?}",
        sent.0.borrow()
    );
    // The host answers with the definition under its new name.
    let xml = fixtures::ARCH_GPU_XML.replacen(
        "<name>arch-gpu</name>",
        "<name>arch-workstation</name>",
        1,
    );
    assert_ne!(xml, fixtures::ARCH_GPU_XML);
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Xml {
                name: "arch-workstation".into(),
                xml,
            },
            cx,
        )
    });
    sent.0.borrow_mut().clear();
    view.update(cx, |w, cx| w.open_settings(cx));
    cx.run_until_parked();
    click(cx, "hardware-processors");
    click(cx, "cpu-plus");
    click(cx, "settings-ok");
    let sent = sent.0.borrow();
    let [HostCommand::Define { xml, .. }] = sent.as_slice() else {
        panic!("expected one Define, got {sent:?}")
    };
    assert_eq!(
        vo_model::Domain::parse(xml).unwrap().name(),
        "arch-workstation"
    );
}

#[gpui::test]
fn other_changes_are_saved_before_the_rename(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    open_settings_name(&view, cx);
    type_name(cx, "arch-workstation");
    click(cx, "hardware-processors");
    click(cx, "cpu-plus");
    click(cx, "settings-ok");
    let sent = sent.0.borrow();
    let [
        HostCommand::Define { xml, .. },
        HostCommand::Rename { name, new_name },
    ] = sent.as_slice()
    else {
        panic!("expected Define then Rename, got {sent:?}")
    };
    let d = vo_model::Domain::parse(xml).unwrap();
    assert_eq!(d.name(), "arch-gpu", "saved under the name libvirt knows");
    assert_eq!(
        (name.as_str(), new_name.as_str()),
        ("arch-gpu", "arch-workstation")
    );
}

#[test]
fn main_window_delete_vm() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.open_delete(cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_delete_vm", image);
}

#[test]
fn main_window_delete_vm_zvol_with_snapshots() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("arch-gpu", &arch_on_zvol(), cx);
        w.open_delete(cx);
        w.apply(0, zvol_snapshots(Ok(vec!["2025-12-30".into()])), cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_delete_vm_zvol_with_snapshots", image);
}

#[gpui::test]
fn right_clicking_a_library_vm_shows_its_vm_menu(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    let b = cx.debug_bounds("library-vm-arch-gpu").expect("listed");
    cx.simulate_mouse_down(b.center(), gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(b.center(), gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.context_menu_open()));
    assert_eq!(
        view.read_with(cx, |w, _| w.active_tab_title().to_owned()),
        "arch-gpu"
    );
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::FetchXml("arch-gpu".into())]
    );
    click(cx, "menu-item-delete");
    assert!(!view.read_with(cx, |w, _| w.context_menu_open()));
    let d = view
        .read_with(cx, |w, _| w.delete_dialog())
        .expect("dialog");
    // Its configuration is still on its way: nothing to tick yet.
    d.read_with(cx, |d, _| assert!(d.checked().is_empty()));
    click(cx, "delete-confirm");
    assert!(
        view.read_with(cx, |w, _| w.delete_dialog()).is_some(),
        "waits for the disks"
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Xml {
                name: "arch-gpu".into(),
                xml: fixtures::ARCH_GPU_XML.into(),
            },
            cx,
        )
    });
    cx.run_until_parked();
    d.read_with(cx, |d, _| assert_eq!(d.checked(), vec![true, false]));
}

#[gpui::test]
fn the_right_click_menu_closes_when_clicking_elsewhere(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    let b = cx.debug_bounds("library-vm-arch-gpu").expect("listed");
    cx.simulate_mouse_down(b.center(), gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(b.center(), gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    click(cx, "tool-search");
    assert!(!view.read_with(cx, |w, _| w.context_menu_open()));
}

#[gpui::test]
fn a_running_vm_opens_on_a_connecting_console_not_its_summary(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    cx.run_until_parked();
    assert!(
        sent.0
            .borrow()
            .contains(&HostCommand::OpenConsole("win11-dev".into())),
        "{:?}",
        sent.0.borrow()
    );
    assert!(cx.debug_bounds("console-connecting").is_some());
    assert!(
        cx.debug_bounds("summary-primary").is_none(),
        "no flash of Summary"
    );
    // If the console can't open, Summary it is.
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Failed {
                name: "win11-dev".into(),
                action: HostCommand::OpenConsole(String::new()).verb(),
                error: "no".into(),
            },
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("console-connecting").is_none());
}

#[gpui::test]
fn the_summary_switches_start_with_host(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    click(cx, "summary-autostart");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [HostCommand::SetAutostart {
            name: "arch-gpu".into(),
            on: true
        }]
    );
    // Once the host lists it as autostarting, the box is ticked and a
    // click turns it off.
    view.update(cx, |w, cx| {
        let mut vms = w.hosts()[0].vms.clone();
        vms.iter_mut()
            .filter(|v| v.name == "arch-gpu")
            .for_each(|v| v.autostart = true);
        w.apply(0, HostEvent::Domains(vms), cx);
    });
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    click(cx, "summary-autostart");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [HostCommand::SetAutostart {
            name: "arch-gpu".into(),
            on: false
        }]
    );
}

#[gpui::test]
fn clone_suggests_a_name_then_opens_the_clone_once_listed(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    click(cx, "menu-vm");
    click(cx, "menu-item-clone");
    let d = view
        .read_with(cx, |w, _| w.rename_dialog())
        .expect("dialog");
    assert_eq!(
        d.read_with(cx, |d, _| d.text().to_owned()),
        "arch-gpu-clone"
    );
    click(cx, "rename-confirm");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::Clone {
            name: "arch-gpu".into(),
            new_name: "arch-gpu-clone".into(),
        }]
    );
    assert!(view.read_with(cx, |w, _| w.rename_dialog()).is_none());
    // Once the host lists the clone, it opens in a tab.
    let mut vms: Vec<VmNode> = view.read_with(cx, |w, _| w.hosts()[0].vms.clone());
    let mut copy = vms.iter().find(|v| v.name == "arch-gpu").unwrap().clone();
    copy.name = "arch-gpu-clone".into();
    vms.push(copy);
    vms.sort_by(|a, b| a.name.cmp(&b.name));
    view.update(cx, |w, cx| w.apply(0, HostEvent::Domains(vms), cx));
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |w, _| w.active_tab_title().to_owned()),
        "arch-gpu-clone"
    );
}

#[gpui::test]
fn a_running_vm_cant_be_cloned(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| w.open_vm("win11-dev", fixtures::WIN11_XML, cx));
    cx.run_until_parked();
    view.update_in(cx, |w, window, cx| w.open_clone(window, cx));
    assert!(view.read_with(cx, |w, _| w.rename_dialog()).is_none());
}

#[test]
fn main_window_clone_vm() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render(gpui::size(gpui::px(1280.), gpui::px(800.)), |window, cx| {
        vo_ui::init_components(cx);
        cx.new(|cx| {
            let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
            w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
            w.open_clone(window, cx);
            w
        })
    });
    vo_snap::assert_snapshot!("main_window_clone_vm", image);
}

fn stats(sec: u64, cpu_ns: u64) -> vo_libvirt::DomainStats {
    vo_libvirt::DomainStats {
        at_ns: sec * 1_000_000_000,
        cpu_ns,
        vcpus: 4,
        memory_kib: 8 << 20,
        memory_used_kib: Some(2 << 20),
        disk_read: sec << 20,
        disk_write: 0,
        net_rx: sec * (100 << 10),
        net_tx: 0,
    }
}

#[gpui::test]
fn a_running_vms_summary_graphs_its_usage(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.open_vm("win11-dev", fixtures::WIN11_XML, cx));
    view.update(cx, |w, cx| w.show_summary(cx));
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    view.update(cx, |w, _| w.refresh_usage());
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::FetchStats("win11-dev".into())]
    );
    for s in 0..5 {
        view.update(cx, |w, cx| {
            w.apply(
                0,
                HostEvent::Stats {
                    name: "win11-dev".into(),
                    stats: Some(stats(s, s * 2_000_000_000)),
                },
                cx,
            )
        });
    }
    cx.run_until_parked();
    assert!(cx.debug_bounds("usage").is_some());
    assert_eq!(
        view.read_with(cx, |w, _| w.usage_text(0, "win11-dev")),
        vec![
            "50%".to_owned(),
            "25% of 8 GiB".to_owned(),
            "1.0 MiB/s".to_owned(),
            "100.0 KiB/s".to_owned()
        ]
    );
}

#[gpui::test]
fn a_powered_off_vm_has_no_usage_to_fetch_or_show(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    view.update(cx, |w, _| w.refresh_usage());
    assert!(sent.0.borrow().is_empty());
    assert!(cx.debug_bounds("usage").is_none());
}

#[test]
fn main_window_usage_graphs() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.show_summary(cx);
        let mut cpu = 0;
        for s in 0..40u64 {
            // A load that rises and falls.
            cpu += (s % 20) * 200_000_000;
            w.apply(
                0,
                HostEvent::Stats {
                    name: "win11-dev".into(),
                    stats: Some(stats(s, cpu)),
                },
                cx,
            );
        }
        w
    });
    vo_snap::assert_snapshot!("main_window_usage_graphs", image);
}

#[gpui::test]
fn the_usb_button_plugs_host_devices_into_the_open_vm(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
    });
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    click(cx, "tool-usb");
    assert!(cx.debug_bounds("usb-item-1050-0407").is_some());
    click(cx, "usb-item-046d-c52b");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::SetUsb {
            name: "win11-dev".into(),
            vendor: 0x046d,
            product: 0xc52b,
            on: true,
        }]
    );
    assert!(cx.debug_bounds("usb-item-046d-c52b").is_none(), "closed");
    // Once plugged in (the host sends the new definition), it's ticked and
    // a click unplugs it.
    let mut d = vo_model::Domain::parse(fixtures::WIN11_XML).unwrap();
    d.add_usb_hostdev(0x046d, 0xc52b);
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Xml {
                name: "win11-dev".into(),
                xml: d.to_xml(),
            },
            cx,
        )
    });
    sent.0.borrow_mut().clear();
    click(cx, "tool-usb");
    click(cx, "usb-item-046d-c52b");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::SetUsb {
            name: "win11-dev".into(),
            vendor: 0x046d,
            product: 0xc52b,
            on: false,
        }]
    );
}

/// The host's resources with only its Logitech receiver plugged in.
fn resources_with_one_usb_device() -> vo_core::host::HostResources {
    let mut r = fixtures::local_resources();
    r.usb.retain(|d| d.vendor_id == 0x046d);
    r
}

#[gpui::test]
fn the_usb_menu_follows_devices_plugged_in_and_out_while_it_is_open(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Resources(resources_with_one_usb_device()), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
    });
    cx.run_until_parked();
    click(cx, "tool-usb");
    assert!(cx.debug_bounds("usb-item-1050-0407").is_none());
    // The YubiKey is plugged in.
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::UsbDevices(fixtures::host_usb()), cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("usb-item-1050-0407").is_some());
    // And pulled out again.
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::UsbDevices(resources_with_one_usb_device().usb),
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("usb-item-1050-0407").is_none());
    assert!(cx.debug_bounds("usb-item-046d-c52b").is_some());
}

#[gpui::test]
fn an_open_settings_usb_page_shows_a_device_plugged_in_meanwhile(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    let mut d = vo_model::Domain::parse(fixtures::ARCH_GPU_XML).unwrap();
    d.add_usb_hostdev(0x046d, 0xc52b);
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Resources(resources_with_one_usb_device()), cx);
        w.open_vm("arch-gpu", &d.to_xml(), cx);
        w.open_settings(cx);
    });
    cx.run_until_parked();
    click(cx, "hardware-usb");
    assert!(cx.debug_bounds("settings-usb-1050-0407").is_none());
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::UsbDevices(fixtures::host_usb()), cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-usb-1050-0407").is_some());
    // Everything unplugged: the passed-through receiver stays, as not
    // plugged in now, and the YubiKey goes.
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::UsbDevices(Vec::new()), cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-usb-1050-0407").is_none());
    assert!(cx.debug_bounds("settings-usb-046d-c52b").is_some());
    let dialog = view.read_with(cx, |w, _| w.settings_dialog()).unwrap();
    assert!(dialog.read_with(cx, |d, _| d.pending_xml()).is_none());
}

#[gpui::test]
fn the_usb_menu_opens_under_its_button_wherever_the_button_is_clicked(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| {
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("tool-usb").expect("drawn");
    // Near the button's bottom-right corner, not its middle.
    let at = button.bottom_right() - gpui::point(gpui::px(3.), gpui::px(3.));
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    let menu = cx.debug_bounds("usb-menu").expect("the USB menu opened");
    assert_eq!(
        menu.left(),
        button.left(),
        "menu {menu:?} button {button:?}"
    );
    assert_eq!(
        menu.top(),
        button.bottom(),
        "menu {menu:?} button {button:?}"
    );
}

/// With color coding on, a running VM's Settings are tinted; shut it down
/// with them open and the tints go, start it and they're back.
#[gpui::test]
fn settings_tints_follow_the_vm_starting_and_stopping(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| {
        w.set_settings_tints(true, cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
    });
    cx.run_until_parked();
    view.update(cx, |w, cx| w.open_settings(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("swap-legend").is_some());
    let set = |view: &Entity<MainWindow>, cx: &mut VisualTestContext, state: PowerState| {
        let mut vms: Vec<VmNode> = view.read_with(cx, |w, _| w.hosts()[0].vms.clone());
        for v in &mut vms {
            if v.name == "win11-dev" {
                v.state = state;
            }
        }
        view.update(cx, |w, cx| w.apply(0, HostEvent::Domains(vms), cx));
        cx.run_until_parked();
    };
    set(&view, cx, PowerState::ShutOff);
    assert!(cx.debug_bounds("swap-legend").is_none());
    set(&view, cx, PowerState::Running);
    assert!(cx.debug_bounds("swap-legend").is_some());
}

#[gpui::test]
fn a_renamed_vm_keeps_its_console_scaling(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open_arch(&view, cx, &sent);
    view.update(cx, |w, cx| w.change_scaling(|s| s.sharp = true, cx));
    open_settings_name(&view, cx);
    type_name(cx, "arch-workstation");
    click(cx, "settings-ok");
    let mut vms: Vec<VmNode> = view.read_with(cx, |w, _| w.hosts()[0].vms.clone());
    for v in &mut vms {
        if v.name == "arch-gpu" {
            v.name = "arch-workstation".into();
        }
    }
    vms.sort_by(|a, b| a.name.cmp(&b.name));
    view.update(cx, |w, cx| w.apply(0, HostEvent::Domains(vms), cx));
    assert_eq!(
        view.read_with(cx, |w, _| w.active_tab_title().to_owned()),
        "arch-workstation"
    );
    assert!(view.read_with(cx, |w, _| w.active_scaling().sharp));
}
