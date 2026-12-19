//! Configuration history: every definition virt-oxide saved for a VM, what
//! restoring one would change, and putting it back.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::host::{HostCommand, HostEvent};
use vo_core::xml_history::XmlVersion;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::xml_history::{XmlHistoryDialog, XmlHistoryEvent};
use vo_ui::{fixtures, theme::UI_FONT};

const SIZE: (f32, f32) = (920., 600.);

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

fn with(xml: &str, f: impl FnOnce(&mut vo_model::Domain)) -> String {
    let mut d = vo_model::Domain::parse(xml).unwrap();
    f(&mut d);
    d.to_xml()
}

/// Original (8 vCPUs, 16 GiB) → 4 vCPUs → 4 vCPUs and 8 GiB (current).
fn history() -> (Vec<XmlVersion>, String) {
    let original = fixtures::ARCH_GPU_XML.to_owned();
    let fewer = with(&original, |d| d.set_vcpus(4));
    let smaller = with(&fewer, |d| d.set_memory_kib(8 * 1024 * 1024));
    let v = |id: &str, ms: u64, reason: &str, xml: &str| XmlVersion {
        id: id.into(),
        saved_ms: ms,
        reason: reason.into(),
        xml: xml.into(),
    };
    (
        vec![
            v(
                "1766150400000-000",
                1_766_150_400_000,
                "Settings saved",
                &smaller,
            ),
            v(
                "1766064000000-000",
                1_766_064_000_000,
                "Settings saved",
                &fewer,
            ),
            v(
                "1765977600000-000",
                1_765_977_600_000,
                "Original",
                &original,
            ),
        ],
        smaller,
    )
}

fn loaded(window: &mut gpui::Window, cx: &mut gpui::Context<XmlHistoryDialog>) -> XmlHistoryDialog {
    let _ = window;
    let (versions, current) = history();
    let mut d = XmlHistoryDialog::new("arch-gpu", false, true);
    d.set_history(versions, current, cx);
    d
}

fn dialog(
    cx: &mut TestAppContext,
) -> (
    Entity<XmlHistoryDialog>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<XmlHistoryEvent>>>,
) {
    cx.update(vo_ui::init_components);
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let d = loaded(window, cx);
        cx.subscribe_self(move |_, ev: &XmlHistoryEvent, _| log.borrow_mut().push(ev.clone()))
            .detach();
        d
    });
    cx.run_until_parked();
    (view, cx, events)
}

fn click(cx: &mut VisualTestContext, id: &str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(Box::leak(id.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{id} is not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn opens_on_the_version_before_the_current_one(cx: &mut TestAppContext) {
    let (view, cx, _) = dialog(cx);
    view.read_with(cx, |d, _| {
        assert_eq!(d.selected(), Some("1766064000000-000"));
        assert!(!d.is_current("1766064000000-000"));
        assert!(d.is_current("1766150400000-000"));
    });
}

#[gpui::test]
fn the_diff_shows_what_restoring_would_change(cx: &mut TestAppContext) {
    let (view, cx, _) = dialog(cx);
    view.read_with(cx, |d, _| {
        let lines = d.diff();
        let removed: Vec<&str> = lines
            .iter()
            .flatten()
            .filter(|l| l.change == vo_core::xml_history::Change::Removed)
            .map(|l| l.text.trim())
            .collect();
        let added: Vec<&str> = lines
            .iter()
            .flatten()
            .filter(|l| l.change == vo_core::xml_history::Change::Added)
            .map(|l| l.text.trim())
            .collect();
        assert_eq!(removed.len(), 2, "{removed:?}");
        assert!(removed.iter().all(|l| l.contains("8388608")), "{removed:?}");
        assert!(added.iter().all(|l| l.contains("16777216")), "{added:?}");
    });
}

#[gpui::test]
fn restoring_asks_the_host_and_waits(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx);
    click(cx, "xmlh-row-1765977600000-000");
    click(cx, "xmlh-restore");
    assert_eq!(
        *events.borrow(),
        [XmlHistoryEvent::Restore("1765977600000-000".into())]
    );
    view.read_with(cx, |d, _| assert!(d.busy()));
}

#[gpui::test]
fn the_current_version_cannot_be_restored(cx: &mut TestAppContext) {
    let (_, cx, events) = dialog(cx);
    click(cx, "xmlh-row-1766150400000-000");
    click(cx, "xmlh-restore");
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn the_switch_turns_history_off(cx: &mut TestAppContext) {
    let (view, cx, events) = dialog(cx);
    click(cx, "xmlh-keep");
    assert_eq!(*events.borrow(), [XmlHistoryEvent::SetEnabled(false)]);
    view.read_with(cx, |d, _| assert!(!d.enabled()));
}

#[test]
fn xml_history() {
    let mut s = snap();
    let image = s.render_view(size(px(SIZE.0), px(SIZE.1)), |window, cx| {
        vo_ui::init_components(cx);
        loaded(window, cx)
    });
    assert_snapshot!("xml_history", image);
}

#[test]
fn xml_history_empty_and_off() {
    let mut s = snap();
    let image = s.render_view(size(px(SIZE.0), px(SIZE.1)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = XmlHistoryDialog::new("arch-gpu", true, false);
        d.set_history(Vec::new(), fixtures::ARCH_GPU_XML.into(), cx);
        d
    });
    assert_snapshot!("xml_history_empty_off", image);
}

// The main window side.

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

#[gpui::test]
fn the_summary_opens_the_history_and_restores_through_the_host(cx: &mut TestAppContext) {
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w
    });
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
    sent.take();

    click(cx, "summary-xml-history");
    assert_eq!(
        sent.take(),
        [HostCommand::FetchXmlHistory("arch-gpu".into())]
    );
    let d = view
        .read_with(cx, |w, _| w.xml_history_dialog())
        .expect("dialog open");
    d.read_with(cx, |d, _| assert!(d.loading()));

    let (versions, current) = history();
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::XmlHistory {
                name: "arch-gpu".into(),
                versions: versions.clone(),
                current: current.clone(),
            },
            cx,
        )
    });
    d.read_with(cx, |d, _| assert_eq!(d.versions().len(), 3));

    click(cx, "xmlh-row-1765977600000-000");
    click(cx, "xmlh-restore");
    assert_eq!(
        sent.take(),
        [HostCommand::RestoreXml {
            name: "arch-gpu".into(),
            id: "1765977600000-000".into()
        }]
    );
    view.update(cx, |w, cx| {
        w.apply(
            0,
            HostEvent::Failed {
                name: "arch-gpu".into(),
                action: "restore an earlier configuration of",
                error: "boom".into(),
            },
            cx,
        )
    });
    d.read_with(cx, |d, _| {
        assert!(!d.busy());
        assert_eq!(
            d.error(),
            Some("Could not restore an earlier configuration of arch-gpu: boom")
        );
    });

    click(cx, "xmlh-close");
    assert!(view.read_with(cx, |w, _| w.xml_history_dialog()).is_none());
}
