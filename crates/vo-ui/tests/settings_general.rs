//! VM Settings' General page: the VM's name, renamed with OK.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_model::Domain;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsEvent, SettingsPage};
use vo_ui::{fixtures, theme::UI_FONT};

type Events = Rc<RefCell<Vec<SettingsEvent>>>;

fn names() -> Vec<String> {
    ["arch-gpu", "debian-13-build", "win11-dev"]
        .map(String::from)
        .to_vec()
}

fn dialog(
    running: bool,
    cx: &mut TestAppContext,
) -> (Entity<SettingsDialog>, Events, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let events: Events = Rc::default();
    let seen = events.clone();
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_vm_names(names())
            .running(running)
    });
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    cx.run_until_parked();
    (view, events, cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Replaces what's in the name field with `text`, as typed.
fn type_name(cx: &mut VisualTestContext, text: &str) {
    click(cx, "vm-name-field");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input(text);
    cx.run_until_parked();
}

#[gpui::test]
fn a_vm_is_renamed_on_the_general_page(cx: &mut TestAppContext) {
    let (view, events, cx) = dialog(false, cx);
    click(cx, "hardware-general");
    assert!(cx.debug_bounds("vm-name-field").is_some());

    // A name another VM has is refused, and the page says why.
    type_name(cx, "debian-13-build");
    assert!(cx.debug_bounds("vm-name-problem").is_some());
    click(cx, "hardware-memory");
    click(cx, "settings-ok");
    assert!(
        events.borrow().is_empty(),
        "nothing saved under a taken name"
    );
    view.read_with(cx, |d, _| assert_eq!(d.page(), SettingsPage::General));

    type_name(cx, "  arch-workstation ");
    assert!(cx.debug_bounds("vm-name-problem").is_none());
    click(cx, "settings-ok");
    let evs = events.borrow().clone();
    let [SettingsEvent::Save { xml, rename, .. }] = evs.as_slice() else {
        panic!("expected one Save, got {evs:?}")
    };
    assert_eq!(rename.as_deref(), Some("arch-workstation"));
    let saved = Domain::parse(xml).unwrap();
    assert_eq!(saved.name(), "arch-workstation");
    assert_eq!(saved.uuid(), fixtures::arch_gpu().uuid(), "the same VM");
}

#[gpui::test]
fn a_running_vm_keeps_its_name(cx: &mut TestAppContext) {
    let (view, events, cx) = dialog(true, cx);
    click(cx, "hardware-general");
    assert!(cx.debug_bounds("vm-name-field").is_none());
    assert!(cx.debug_bounds("vm-name-running").is_some());
    view.update(cx, |d, cx| d.set_vcpus(4, cx));
    click(cx, "settings-ok");
    let evs = events.borrow().clone();
    let [SettingsEvent::Save { xml, rename, .. }] = evs.as_slice() else {
        panic!("expected one Save, got {evs:?}")
    };
    assert_eq!(*rename, None);
    assert_eq!(Domain::parse(xml).unwrap().name(), "arch-gpu");
}

#[gpui::test]
fn the_name_typed_in_the_xml_renames_the_vm(cx: &mut TestAppContext) {
    let (view, events, cx) = dialog(false, cx);
    click(cx, "hardware-general");
    click(cx, "settings-xml");
    let text = view.read_with(cx, |d, cx| d.xml_text(cx)).unwrap();
    click(cx, "settings-xml-editor");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input(&text.replacen("<name>arch-gpu</name>", "<name>arch-workstation</name>", 1));
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |d, _| d.xml_error().map(str::to_owned)),
        None
    );
    click(cx, "settings-xml");
    view.read_with(cx, |d, _| {
        assert_eq!(d.new_name(), Some("arch-workstation"))
    });
    click(cx, "settings-ok");
    let evs = events.borrow().clone();
    let [SettingsEvent::Save { rename, .. }] = evs.as_slice() else {
        panic!("expected one Save, got {evs:?}")
    };
    assert_eq!(rename.as_deref(), Some("arch-workstation"));
}

#[gpui::test]
fn a_running_vms_name_cant_be_changed_in_the_xml(cx: &mut TestAppContext) {
    let (view, _, cx) = dialog(true, cx);
    click(cx, "settings-xml");
    let text = view.read_with(cx, |d, cx| d.xml_text(cx)).unwrap();
    click(cx, "settings-xml-editor");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input(&text.replacen("<name>arch-gpu</name>", "<name>arch-workstation</name>", 1));
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |d, _| d.xml_error().map(str::to_owned)),
        Some("The name must stay arch-gpu while the VM is running.".into())
    );
}

#[test]
fn settings_general_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_vm_names(names());
        d.show(SettingsPage::General, cx);
        d.set_vm_name("debian-13-build", cx);
        d
    });
    assert_snapshot!("settings_general_page", image);
}

#[test]
fn settings_general_page_running() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_vm_names(names())
            .running(true);
        d.show(SettingsPage::General, cx);
        d
    });
    assert_snapshot!("settings_general_page_running", image);
}
