//! "Open a Virtual Machine" (Home, File menu, Ctrl+O): pick a VMware .vmx
//! or .ova and the New VM wizard imports it, or pick a libvirt domain .xml
//! and it is defined on this computer.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::host::{HostCommand, HostEvent};
use vo_core::osinfo::OsDb;
use vo_model::Domain;
use vo_ui::fixtures;
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::wizard::InstallSource;

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder) {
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
    cx.run_until_parked();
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

fn choose(cx: &mut VisualTestContext, path: &str) {
    assert!(cx.did_prompt_for_paths(), "a file chooser opens");
    let path = PathBuf::from(path);
    cx.simulate_path_prompt_response(move |o| {
        assert!(o.files && !o.multiple);
        Some(vec![path])
    });
    cx.run_until_parked();
}

fn temp_file(tag: &str, name: &str, text: &str) -> String {
    let dir = std::env::temp_dir().join(format!("vo-open-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().into_owned()
}

#[gpui::test]
fn open_a_virtual_machine_imports_the_vmx_you_pick(cx: &mut TestAppContext) {
    let vmx = temp_file(
        "vmx",
        "Windows 11 x64.vmx",
        include_str!("../../vo-core/tests/fixtures/vmx/win11.vmx"),
    );
    let (view, cx, _) = window(cx);
    click(cx, "home-open-vm");
    choose(cx, &vmx);
    let wizard = view
        .read_with(cx, |w, _| w.new_vm_wizard())
        .expect("the wizard opens to import it");
    wizard.read_with(cx, |w, _| {
        assert_eq!(w.source(), InstallSource::Vmware);
        assert_eq!(w.path(), vmx);
        assert_eq!(w.vm().name, "Windows 11 x64");
    });
}

#[gpui::test]
fn cancelling_the_chooser_leaves_home_as_it_was(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    click(cx, "home-open-vm");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.new_vm_wizard().is_none()));
    assert!(sent.0.borrow().is_empty());
}

#[gpui::test]
fn open_a_virtual_machine_defines_a_libvirt_xml(cx: &mut TestAppContext) {
    let xml = temp_file(
        "xml",
        "fedora.xml",
        "<domain type='kvm'><name>fedora-imported</name><memory unit='MiB'>2048</memory>\
         <vcpu>2</vcpu><os><type arch='x86_64' machine='q35'>hvm</type></os></domain>",
    );
    let (view, cx, sent) = window(cx);
    sent.0.borrow_mut().clear();
    click(cx, "home-open-vm");
    choose(cx, &xml);
    let cmds = sent.0.borrow().clone();
    let Some(HostCommand::Define { xml, .. }) = cmds.first() else {
        panic!("expected Define, got {cmds:?}");
    };
    assert_eq!(Domain::parse(xml).unwrap().name(), "fedora-imported");
    assert!(view.read_with(cx, |w, _| w.new_vm_wizard().is_none()));
}

#[gpui::test]
fn a_file_that_is_not_a_vm_says_so(cx: &mut TestAppContext) {
    let bad = temp_file("bad", "notes.xml", "<notes>hello</notes>");
    let (view, cx, sent) = window(cx);
    sent.0.borrow_mut().clear();
    click(cx, "home-open-vm");
    choose(cx, &bad);
    assert!(sent.0.borrow().is_empty());
    let notice = view.read_with(cx, |w, _| w.notice().map(str::to_owned));
    assert!(
        notice.as_deref().is_some_and(|n| n.contains("notes.xml")),
        "got {notice:?}"
    );
}

#[gpui::test]
fn ctrl_o_and_the_file_menu_open_a_vm_too(cx: &mut TestAppContext) {
    cx.update(vo_ui::bind_keys);
    let (view, cx, _) = window(cx);
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    cx.simulate_keystrokes("ctrl-o");
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "Ctrl+O opens the chooser");
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    let file = vo_core::menu::menus(&vo_core::menu::MenuContext::default())
        .into_iter()
        .find(|m| m.title == "File")
        .unwrap();
    assert_eq!(file.items[1].label, "Open…");
    assert_eq!(file.items[1].command, vo_core::palette::Command::OpenVm);
}

#[gpui::test]
fn open_a_virtual_machine_imports_an_ovf_you_pick(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("vo-open-ovf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ovf = dir.join("Debian 12.ovf");
    std::fs::write(
        &ovf,
        include_str!("../../vo-core/tests/fixtures/ovf/debian12.ovf"),
    )
    .unwrap();
    std::fs::write(dir.join("Debian 12-disk1.vmdk"), b"KDMV one").unwrap();
    std::fs::write(dir.join("Debian 12-disk2.vmdk"), b"KDMV two").unwrap();
    let ovf = ovf.to_string_lossy().into_owned();
    let (view, cx, _) = window(cx);
    click(cx, "home-open-vm");
    choose(cx, &ovf);
    let wizard = view
        .read_with(cx, |w, _| w.new_vm_wizard())
        .expect("the wizard opens to import it");
    wizard.read_with(cx, |w, _| {
        assert_eq!(w.source(), InstallSource::Vmware);
        assert_eq!(w.path(), ovf);
        assert_eq!(w.vm().name, "Debian 12");
        assert_eq!(w.vm().memory_mib, 4096);
    });
    std::fs::remove_dir_all(&dir).ok();
}
