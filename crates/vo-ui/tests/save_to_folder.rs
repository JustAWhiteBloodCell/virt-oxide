//! VM > Save to Folder: pick a folder and the open powered-off VM is saved
//! there; File > Open on its .xml brings it back.

use std::cell::RefCell;
use std::path::PathBuf;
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

fn save(cx: &mut VisualTestContext) {
    click(cx, "menu-vm");
    click(cx, "menu-item-save-to-folder");
}

#[gpui::test]
fn save_to_folder_asks_where_then_saves_the_open_vm(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open(&view, cx, &sent, "arch-gpu", fixtures::ARCH_GPU_XML);
    save(cx);
    assert!(cx.did_prompt_for_paths(), "a folder chooser opens");
    cx.simulate_path_prompt_response(|o| {
        assert!(o.directories && !o.files && !o.multiple);
        Some(vec![PathBuf::from("/mnt/backup")])
    });
    cx.run_until_parked();
    assert_eq!(
        *sent.0.borrow(),
        [HostCommand::SaveToFolder {
            name: "arch-gpu".into(),
            parent: "/mnt/backup".into(),
        }]
    );
    assert_eq!(notice(&view, cx).as_deref(), Some("Saving arch-gpu…"));
    let mut saved = |fresh_uefi| {
        let ev = HostEvent::Saved {
            name: "arch-gpu".into(),
            folder: "/mnt/backup/arch-gpu".into(),
            fresh_uefi,
        };
        view.update(cx, |w, cx| w.apply(0, ev, cx));
        notice(&view, cx).unwrap()
    };
    assert_eq!(
        saved(false),
        "Saved arch-gpu to /mnt/backup/arch-gpu. File > Open brings it back."
    );
    assert!(saved(true).contains("UEFI settings couldn't be read"));
}

#[gpui::test]
fn cancelling_the_folder_chooser_saves_nothing(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open(&view, cx, &sent, "arch-gpu", fixtures::ARCH_GPU_XML);
    save(cx);
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    assert!(sent.0.borrow().is_empty());
    assert_eq!(notice(&view, cx), None);
}

#[gpui::test]
fn a_running_vm_is_not_offered_for_saving(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    open(&view, cx, &sent, "win11-dev", fixtures::WIN11_XML);
    save(cx);
    assert!(!cx.did_prompt_for_paths(), "greyed out: no chooser");
    assert!(sent.0.borrow().is_empty());
}

#[gpui::test]
fn opening_a_saved_vm_copies_it_in_and_shows_it(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("vo-ui-saved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("web.xml");
    let xml = fixtures::ARCH_GPU_XML.replace("<name>arch-gpu</name>", "<name>web</name>");
    let mut d = vo_model::Domain::parse(&xml).unwrap();
    d.set_saved(true);
    std::fs::write(&path, d.to_xml()).unwrap();
    let path = path.to_string_lossy().into_owned();

    let (view, cx, sent) = window(cx);
    sent.0.borrow_mut().clear();
    cx.update(|window, cx| view.update(cx, |w, cx| w.open_vm_path(&path, window, cx)));
    cx.run_until_parked();
    assert_eq!(
        *sent.0.borrow(),
        [HostCommand::OpenSaved(path)],
        "not defined as it is: its disks are copied in first"
    );
    assert_eq!(notice(&view, cx).as_deref(), Some("Opening web…"));
    let ev = HostEvent::Opened {
        name: "web".into(),
        xml,
    };
    view.update(cx, |w, cx| w.apply(0, ev, cx));
    assert!(notice(&view, cx).unwrap().starts_with("Opened web."));
    assert_eq!(
        view.read_with(cx, |w, _| w.active_tab_title().to_owned()),
        "web",
        "it opens in a tab"
    );
    std::fs::remove_dir_all(&dir).ok();
}
