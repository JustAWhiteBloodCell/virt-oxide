//! The Memory page's field takes typed amounts in any unit, and says why it
//! won't take what it can't.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_model::Domain;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsEvent};
use vo_ui::{fixtures, theme::UI_FONT};

const MIB: u64 = 1024;
const GIB: u64 = 1024 * MIB;

fn dialog(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
    });
    cx.run_until_parked();
    (view, cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Clicks the memory field and replaces what's in it.
fn type_memory(cx: &mut VisualTestContext, text: &str) {
    click(cx, "memory-value");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn kib(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> u64 {
    view.read_with(cx, |d, _| d.memory_kib())
}

fn field(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |d, cx| d.memory_field_text(cx))
}

fn error(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |d, _| d.memory_error())
}

#[gpui::test]
fn memory_can_be_typed_in_gib_mib_or_gb(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    assert_eq!(
        field(&view, cx),
        "16 GiB",
        "the field shows the VM's memory"
    );
    type_memory(cx, "6 GB");
    assert_eq!(kib(&view, cx), 6 * GIB);
    type_memory(cx, "1536");
    assert_eq!(kib(&view, cx), 1536 * MIB, "a bare number is MiB");
    type_memory(cx, "2.5GiB");
    assert_eq!(kib(&view, cx), 2 * GIB + GIB / 2);
    assert_eq!(error(&view, cx), None);
    let xml = view
        .read_with(cx, |d, _| d.pending_xml())
        .expect("a change");
    assert_eq!(Domain::parse(&xml).unwrap().memory_kib(), 2 * GIB + GIB / 2);
}

#[gpui::test]
fn the_buttons_and_quick_picks_show_in_the_memory_field(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "memory-preset-4");
    assert_eq!(field(&view, cx), "4 GiB");
    click(cx, "memory-plus");
    assert_eq!(field(&view, cx), "4608 MiB");
    type_memory(cx, "3 GB");
    click(cx, "memory-plus");
    assert_eq!(
        kib(&view, cx),
        3 * GIB + 512 * MIB,
        "steps from what was typed"
    );
    assert_eq!(field(&view, cx), "3584 MiB");
}

#[gpui::test]
fn what_isnt_memory_is_explained_and_not_saved(cx: &mut TestAppContext) {
    let events: Rc<RefCell<Vec<SettingsEvent>>> = Rc::default();
    let seen = events.clone();
    let (view, cx) = dialog(cx);
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    type_memory(cx, "8 GiB");
    type_memory(cx, "lots");
    let why = error(&view, cx).expect("an error for text that isn't an amount");
    assert!(why.contains("isn't an amount"), "{why}");
    assert!(
        cx.debug_bounds("memory-error").is_some(),
        "the reason is shown"
    );
    assert_eq!(kib(&view, cx), 8 * GIB, "the last good amount stands");

    type_memory(cx, "4 GHz");
    assert!(error(&view, cx).unwrap().contains("GHz"));

    type_memory(cx, "8");
    let why = error(&view, cx).unwrap();
    assert!(why.contains("Did you mean 8 GiB?"), "{why}");

    type_memory(cx, "20 TiB");
    assert!(error(&view, cx).unwrap().contains("16 TiB"));

    click(cx, "settings-ok");
    assert!(
        events.borrow().is_empty(),
        "OK doesn't save while the field is wrong"
    );

    type_memory(cx, "12 GiB");
    assert_eq!(error(&view, cx), None);
    assert!(cx.debug_bounds("memory-error").is_none());
    click(cx, "settings-ok");
    let evs = events.borrow().clone();
    let [SettingsEvent::Save { xml, .. }] = evs.as_slice() else {
        panic!("expected one Save, got {evs:?}")
    };
    assert_eq!(Domain::parse(xml).unwrap().memory_kib(), 12 * GIB);
}

#[gpui::test]
fn the_field_tidies_what_was_typed_on_enter(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    type_memory(cx, "4gb");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(field(&view, cx), "4 GiB");
    type_memory(cx, "nope");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(field(&view, cx), "nope", "wrong text is left to be fixed");
}

#[gpui::test]
fn more_memory_than_the_host_has_is_cautioned_but_allowed(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    assert!(cx.debug_bounds("memory-warning").is_none());
    type_memory(cx, "64 GiB");
    assert_eq!(
        kib(&view, cx),
        64 * GIB,
        "overcommitting is the user's call"
    );
    assert!(cx.debug_bounds("memory-warning").is_some());
    let w = view.read_with(cx, |d, _| d.memory_warning()).unwrap();
    assert!(w.contains("32 GiB"), "{w}");
    type_memory(cx, "8 GiB");
    assert!(cx.debug_bounds("memory-warning").is_none());
}

/// The Memory page explaining a typed amount it can't use.
#[test]
fn settings_memory_typed_error() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.set_memory_text("8", cx);
        d
    });
    assert_snapshot!("settings_memory_typed_error", image);
}

/// The Memory page cautioning about more memory than the host has.
#[test]
fn settings_memory_over_host() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources());
        d.set_memory_text("48 GiB", cx);
        d
    });
    assert_snapshot!("settings_memory_over_host", image);
}
