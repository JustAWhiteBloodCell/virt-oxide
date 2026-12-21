//! File > Export to OVF, as in VMware Workstation: pick where to save the
//! open powered-off VM and it is exported there as an .ova (or an .ovf
//! with its disks beside it).

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::host::{HostCommand, HostEvent};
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
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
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

fn open(
    view: &Entity<MainWindow>,
    cx: &mut VisualTestContext,
    sent: &Recorder,
    name: &str,
    xml: &str,
) {
    view.update(cx, |w, cx| w.open_vm(name, xml, cx));
    cx.run_until_parked();
    sent.0.borrow_mut().clear();
}

fn notice(view: &Entity<MainWindow>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |w, _| w.notice().map(str::to_owned))
}

#[gpui::test]
fn export_to_ovf_asks_where_then_exports_the_open_vm(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open(&view, cx, &sent, "arch-gpu", fixtures::ARCH_GPU_XML);
    click(cx, "menu-file");
    click(cx, "menu-item-export-to-ovf");
    assert!(cx.did_prompt_for_new_path(), "a save dialog opens");
    let dir = std::env::temp_dir();
    let chosen = dir.join("arch-gpu");
    cx.simulate_new_path_selection(move |_| Some(chosen));
    cx.run_until_parked();
    assert_eq!(
        *sent.0.borrow(),
        [HostCommand::Export {
            name: "arch-gpu".into(),
            dest: dir.join("arch-gpu.ova").to_string_lossy().into_owned(),
        }],
        "a name with no extension becomes an .ova"
    );
    assert_eq!(notice(&view, cx).as_deref(), Some("Exporting arch-gpu…"));

    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Exporting {
                name: "arch-gpu".into(),
                status: "Exporting arch-gpu: disk 1 of 1…".into(),
            },
            cx,
        )
    });
    assert_eq!(
        notice(&view, cx).as_deref(),
        Some("Exporting arch-gpu: disk 1 of 1…")
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Exported {
                name: "arch-gpu".into(),
                path: "/home/will/arch-gpu.ova".into(),
            },
            cx,
        )
    });
    assert_eq!(
        notice(&view, cx).as_deref(),
        Some("Exported arch-gpu to /home/will/arch-gpu.ova")
    );
}

#[gpui::test]
fn an_ovf_name_exports_side_by_side_files(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open(&view, cx, &sent, "arch-gpu", fixtures::ARCH_GPU_XML);
    click(cx, "menu-file");
    click(cx, "menu-item-export-to-ovf");
    cx.simulate_new_path_selection(|_| Some("/home/will/vms/arch.ovf".into()));
    cx.run_until_parked();
    assert_eq!(
        *sent.0.borrow(),
        [HostCommand::Export {
            name: "arch-gpu".into(),
            dest: "/home/will/vms/arch.ovf".into(),
        }]
    );
}

#[gpui::test]
fn cancelling_the_save_dialog_exports_nothing(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open(&view, cx, &sent, "arch-gpu", fixtures::ARCH_GPU_XML);
    click(cx, "menu-file");
    click(cx, "menu-item-export-to-ovf");
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert!(sent.0.borrow().is_empty());
    assert!(view.read_with(cx, |w, _| w.notice().is_none()));
}

#[gpui::test]
fn a_running_vm_is_not_offered_for_export(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open(&view, cx, &sent, "win11-dev", fixtures::WIN11_XML);
    click(cx, "menu-file");
    click(cx, "menu-item-export-to-ovf");
    assert!(!cx.did_prompt_for_new_path(), "greyed out: no dialog");
    assert!(sent.0.borrow().is_empty());
}
