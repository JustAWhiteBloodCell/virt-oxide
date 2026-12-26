//! An image in a folder QEMU can't get into (a private home folder under
//! qemu:///system): caught before the VM is created or after power on
//! fails, then copied into a pool or let through.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::{HostCommand, HostEvent};
use vo_core::osinfo::OsDb;
use vo_model::Domain;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::path_access::PathAccess;
use vo_ui::{fixtures, theme::UI_FONT};

const ISO: &str = "/home/aaron/Downloads/iso/archlinux-2026.12.01-x86_64.iso";

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

/// Everything under /home/aaron is out of reach until it's granted.
#[derive(Clone, Default)]
struct Fake {
    granted: Rc<RefCell<Vec<PathBuf>>>,
}

impl PathAccess for Fake {
    fn blocked(&self, path: &Path) -> Vec<PathBuf> {
        let home = PathBuf::from("/home/aaron");
        if path.starts_with(&home) && !self.granted.borrow().contains(&home) {
            vec![home]
        } else {
            Vec::new()
        }
    }

    fn grant(&self, dirs: &[PathBuf]) -> Result<(), String> {
        self.granted.borrow_mut().extend(dirs.iter().cloned());
        Ok(())
    }

    fn user(&self) -> String {
        "qemu".into()
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder, Fake) {
    cx.update(vo_ui::init_components);
    cx.update(vo_ui::bind_keys);
    let sent = Recorder::default();
    let fake = Fake::default();
    let (link, access) = (sent.clone(), fake.clone());
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w.set_os_db(Arc::new(OsDb::builtin()));
        w.set_path_access(Rc::new(access));
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w
    });
    (view, cx, sent, fake)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn create_from_home_iso(cx: &mut VisualTestContext) {
    click(cx, "home-new-vm");
    click(cx, "iso-path");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input(ISO);
    for _ in 0..4 {
        click(cx, "wizard-next");
    }
    click(cx, "wizard-finish");
}

#[gpui::test]
fn copying_the_iso_into_the_pool_before_creating(cx: &mut TestAppContext) {
    let (view, cx, sent, fake) = window(cx);
    create_from_home_iso(cx);
    assert!(cx.debug_bounds("path-access").is_some(), "asked first");
    assert!(sent.0.borrow().is_empty(), "nothing created yet");
    click(cx, "path-access-copy");
    let cmds = sent.0.borrow().clone();
    let [
        HostCommand::Define { xml, volumes, .. },
        HostCommand::Start(name),
    ] = cmds.as_slice()
    else {
        panic!("Define then Start, got {cmds:?}");
    };
    assert_eq!(name, "archlinux");
    let copy = volumes
        .iter()
        .find(|v| v.source.as_deref() == Some(ISO))
        .expect("the ISO is copied");
    assert_eq!(
        (copy.pool.as_str(), copy.name.as_str(), copy.format.as_str()),
        ("default", "archlinux-2026.12.01-x86_64.iso", "raw")
    );
    let d = Domain::parse(xml).unwrap();
    assert!(
        d.disks().iter().any(|d| d.source.as_deref()
            == Some("/var/lib/libvirt/images/archlinux-2026.12.01-x86_64.iso")),
        "{xml}"
    );
    assert!(fake.granted.borrow().is_empty());
    assert!(cx.debug_bounds("path-access").is_none());
    assert!(view.read_with(cx, |w, _| w.new_vm_wizard().is_none()));
}

#[gpui::test]
fn letting_qemu_through_keeps_the_iso_where_it_is(cx: &mut TestAppContext) {
    let (_view, cx, sent, fake) = window(cx);
    create_from_home_iso(cx);
    click(cx, "path-access-allow");
    assert_eq!(*fake.granted.borrow(), [PathBuf::from("/home/aaron")]);
    let cmds = sent.0.borrow().clone();
    let [HostCommand::Define { xml, .. }, HostCommand::Start(_)] = cmds.as_slice() else {
        panic!("Define then Start, got {cmds:?}");
    };
    assert!(xml.contains(ISO));
}

#[gpui::test]
fn a_failed_power_on_offers_the_same_fix_and_retries(cx: &mut TestAppContext) {
    let (view, cx, sent, fake) = window(cx);
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error: format!(
                    "internal error: process exited while connecting to monitor: qemu-system-x86_64: -blockdev {{}}: Could not open '{ISO}': Permission denied"
                ),
            },
            cx,
        );
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("path-access").is_some());
    click(cx, "path-access-allow");
    assert_eq!(*fake.granted.borrow(), [PathBuf::from("/home/aaron")]);
    assert_eq!(
        *sent.0.borrow(),
        [HostCommand::Start("arch-gpu".into())],
        "powers on again"
    );
}

#[gpui::test]
fn a_failed_power_on_can_copy_the_iso_too(cx: &mut TestAppContext) {
    let (view, cx, sent, _) = window(cx);
    let xml = fixtures::ARCH_GPU_XML.replace(
        "/var/lib/libvirt/images/archlinux-2026.12.01-x86_64.iso",
        ISO,
    );
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", &xml, cx);
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error: format!("Could not open '{ISO}': Permission denied"),
            },
            cx,
        );
    });
    click(cx, "path-access-copy");
    let cmds = sent.0.borrow().clone();
    let [
        HostCommand::Define { xml, volumes, .. },
        HostCommand::Start(name),
    ] = cmds.as_slice()
    else {
        panic!("Define then Start, got {cmds:?}");
    };
    assert_eq!(name, "arch-gpu");
    assert_eq!(volumes.len(), 1);
    assert!(!xml.contains(ISO), "{xml}");
}

#[gpui::test]
fn paths_qemu_can_reach_go_straight_through(cx: &mut TestAppContext) {
    let (_view, cx, sent, _) = window(cx);
    click(cx, "home-new-vm");
    click(cx, "iso-path");
    cx.simulate_input("/var/lib/libvirt/images/arch.iso");
    for _ in 0..4 {
        click(cx, "wizard-next");
    }
    click(cx, "wizard-finish");
    assert!(cx.debug_bounds("path-access").is_none());
    assert_eq!(sent.0.borrow().len(), 2);
}

#[test]
fn path_access_dialog() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(640.), px(420.)), |_, _| {
        vo_ui::path_access::PathAccessDialog::new(
            "qemu".into(),
            vec![PathBuf::from(ISO)],
            vec![PathBuf::from("/home/aaron")],
            Some("default".into()),
            "Create Anyway",
        )
    });
    assert_snapshot!("path_access_dialog", image);
}

/// Esc is Cancel (`tests/escape.rs`), and this question has none when
/// leaving it would create the VM anyway: Esc leaves it open.
#[gpui::test]
fn esc_doesnt_create_anyway(cx: &mut TestAppContext) {
    let (view, cx, sent, _) = window(cx);
    cx.update(|window, cx| window.focus(&view.read(cx).focus_handle(), cx));
    create_from_home_iso(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("path-access").is_some(), "still asking");
    assert!(sent.0.borrow().is_empty(), "nothing created");
}

/// After a failed power on, leaving is Cancel, and so is Esc.
#[gpui::test]
fn esc_cancels_the_power_on_fix(cx: &mut TestAppContext) {
    let (view, cx, sent, fake) = window(cx);
    view.update(cx, |w, cx| {
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "power on",
                error: format!(
                    "internal error: process exited while connecting to monitor: qemu-system-x86_64: -blockdev {{}}: Could not open '{ISO}': Permission denied"
                ),
            },
            cx,
        );
    });
    cx.update(|window, cx| window.focus(&view.read(cx).focus_handle(), cx));
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
    assert!(cx.debug_bounds("path-access").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("path-access").is_none());
    assert!(sent.0.borrow().is_empty(), "{:?}", sent.0.borrow());
    assert!(fake.granted.borrow().is_empty());
}
