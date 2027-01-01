//! VM Settings' XML editor: the whole VM's definition, or the XML of the
//! device whose page is open, checked as it is typed and saved with OK.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_model::{DiskBus, Domain};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsEvent, SettingsPage};
use vo_ui::{fixtures, theme::UI_FONT};

type Events = Rc<RefCell<Vec<SettingsEvent>>>;

fn dialog(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, Events, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let events: Events = Rc::default();
    let seen = events.clone();
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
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

/// Replaces everything in the XML editor with `text`, as typed.
fn retype(cx: &mut VisualTestContext, text: &str) {
    click(cx, "settings-xml-editor");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn editor_text(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |d, cx| d.xml_text(cx))
        .expect("the XML editor is open")
}

fn saved(events: &Events) -> Domain {
    let evs = events.borrow();
    let [SettingsEvent::Save { xml, .. }] = evs.as_slice() else {
        panic!("expected one Save, got {evs:?}")
    };
    Domain::parse(xml).unwrap()
}

#[gpui::test]
fn the_xml_editor_edits_the_device_whose_page_is_open(cx: &mut TestAppContext) {
    let (view, events, cx) = dialog(cx);
    click(cx, "hardware-disk-1");
    click(cx, "settings-xml");
    let cd = editor_text(&view, cx);
    assert!(cd.starts_with("<disk"), "only the CD drive's XML: {cd}");
    let edited = cd
        .replace("dev=\"hdc\"", "dev=\"sdc\"")
        .replace("bus=\"ide\"", "bus=\"sata\"");
    retype(cx, &edited);
    assert!(cx.debug_bounds("settings-xml-error").is_none());
    click(cx, "settings-ok");
    let d = saved(&events);
    assert_eq!(d.disks()[1].target, "sdc");
    assert_eq!(d.disks()[1].bus, DiskBus::Sata);
    assert_eq!(d.disks().len(), 2);
}

#[gpui::test]
fn the_xml_editor_edits_the_whole_vm_on_other_pages(cx: &mut TestAppContext) {
    let (view, events, cx) = dialog(cx);
    click(cx, "settings-xml");
    let xml = editor_text(&view, cx);
    assert!(xml.starts_with("<domain"), "{xml}");
    let mem = Domain::parse(&xml).unwrap().memory_kib();
    let edited = Domain::parse(&xml).unwrap();
    let mut edited = edited;
    edited.set_memory_kib(mem * 2);
    retype(cx, &edited.to_xml());
    assert_eq!(view.read_with(cx, |d, _| d.memory_kib()), mem * 2);

    // Back on the pages, they show what the XML says.
    click(cx, "settings-xml");
    assert!(view.read_with(cx, |d, cx| d.xml_text(cx)).is_none());
    click(cx, "settings-ok");
    assert_eq!(saved(&events).memory_kib(), mem * 2);
}

#[gpui::test]
fn broken_xml_is_explained_and_never_saved(cx: &mut TestAppContext) {
    let (view, events, cx) = dialog(cx);
    click(cx, "hardware-network-0");
    click(cx, "settings-xml");
    retype(cx, "<interface type=\"network\">");
    assert!(cx.debug_bounds("settings-xml-error").is_some());
    click(cx, "settings-ok");
    assert!(
        events.borrow().is_empty(),
        "OK saves nothing while the XML is broken"
    );
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);

    // A different kind of device in its place is refused too.
    retype(cx, "<disk type=\"file\" device=\"disk\"/>");
    assert!(cx.debug_bounds("settings-xml-error").is_some());
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[gpui::test]
fn renaming_in_the_xml_is_refused(cx: &mut TestAppContext) {
    let (view, _, cx) = dialog(cx);
    click(cx, "settings-xml");
    let xml = editor_text(&view, cx);
    let name = Domain::parse(&xml).unwrap().name().to_owned();
    retype(
        cx,
        &xml.replace(&format!("<name>{name}</name>"), "<name>other</name>"),
    );
    assert!(cx.debug_bounds("settings-xml-error").is_some());
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[test]
fn settings_xml_editor() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |window, cx| {
        vo_ui::init_components(cx);
        // As the app starts: text inputs follow the dark theme.
        vo_ui::theme::set_appearance(vo_ui::theme::Appearance::Dark, cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Disk(0), cx);
        d.show_xml(true, window, cx);
        d
    });
    assert_snapshot!("settings_xml_editor", image);
}

/// The find bar (Ctrl+F) draws its buttons from gpui-component's icon SVGs:
/// the app's asset source must have every one, or they draw as nothing.
#[test]
fn the_find_bar_icons_are_bundled() {
    use gpui::AssetSource;
    use gpui_component::{IconName, IconNamed};
    for icon in [
        IconName::CaseSensitive,
        IconName::WholeWord,
        IconName::Replace,
        IconName::ChevronLeft,
        IconName::ChevronRight,
        IconName::Close,
    ] {
        let path = icon.path();
        let svg = vo_ui::assets::ComponentIcons
            .load(&path)
            .unwrap_or_else(|e| panic!("{path}: {e}"))
            .unwrap_or_else(|| panic!("{path} is bundled"));
        assert!(svg.starts_with(b"<svg"), "{path} is an SVG");
    }
}

/// With the app's asset source, a find bar icon draws: not a blank square.
#[test]
fn the_find_bar_icons_draw() {
    use gpui::{IntoElement, ParentElement, Render, Styled, div};
    use gpui_component::{Icon, IconName};
    struct Glyph;
    impl Render for Glyph {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div().size_full().bg(gpui::white()).child(
                Icon::new(IconName::CaseSensitive)
                    .size_8()
                    .text_color(gpui::black()),
            )
        }
    }
    let inked = |image: &image::RgbaImage| image.pixels().filter(|p| p.0[0] < 128).count();
    let mut with = vo_snap::SnapContext::with_assets(
        vo_ui::assets::fonts(),
        UI_FONT,
        vo_ui::assets::ComponentIcons,
    );
    let drawn = with.render_view(size(px(40.), px(40.)), |_, _| Glyph);
    assert!(inked(&drawn) > 20, "the icon draws");
    // Without it, as before: nothing.
    let mut without = vo_snap::SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    assert_eq!(
        inked(&without.render_view(size(px(40.), px(40.)), |_, _| Glyph)),
        0
    );
}
