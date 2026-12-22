//! Processors page: the count, and under Advanced its split into
//! processors × cores per processor × threads per core. libvirt refuses a
//! topology that doesn't multiply out to the count ("CPU topology doesn't
//! match maximum vcpu count"), so the two never disagree.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_model::{Domain, Topology};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsEvent, SettingsPage};
use vo_ui::{fixtures, theme::UI_FONT};

fn topo(sockets: u32, cores: u32, threads: u32) -> Topology {
    Topology {
        sockets,
        dies: 1,
        clusters: 1,
        cores,
        threads,
    }
}

/// A VM made elsewhere with a topology: 1 processor × 4 cores × 2 threads.
fn with_topology() -> Domain {
    let mut d = fixtures::arch_gpu();
    d.set_topology(topo(1, 4, 2));
    d
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
}

/// Opens Settings on the Processors page and clicks OK at the end of
/// `act`, returning what was saved.
fn edit_and_save(
    cx: &mut TestAppContext,
    domain: Domain,
    act: impl FnOnce(&mut VisualTestContext),
) -> Domain {
    let events: Rc<RefCell<Vec<SettingsEvent>>> = Rc::default();
    let seen = events.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut d = SettingsDialog::new(domain, fixtures::modern_caps(), cx);
        d.show(SettingsPage::Processors, cx);
        d
    });
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    cx.run_until_parked();
    act(cx);
    cx.run_until_parked();
    click(cx, "settings-ok");
    let evs = events.borrow().clone();
    let [SettingsEvent::Save { xml, .. }] = evs.as_slice() else {
        panic!("expected one Save, got {evs:?}")
    };
    Domain::parse(xml).unwrap()
}

#[gpui::test]
fn changing_only_the_count_keeps_the_topology_matching_it(cx: &mut TestAppContext) {
    let saved = edit_and_save(cx, with_topology(), |cx| {
        click(cx, "cpu-preset-16");
        cx.run_until_parked();
        let note = cx
            .debug_bounds("cpu-topology-note")
            .expect("the page says the topology changed");
        assert!(note.size.width > px(0.));
    });
    assert_eq!(saved.vcpus(), 16);
    assert_eq!(saved.topology(), Some(topo(1, 8, 2)));
}

#[gpui::test]
fn the_page_says_how_the_topology_changed(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut d = SettingsDialog::new(with_topology(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Processors, cx);
        d
    });
    cx.run_until_parked();
    view.read_with(cx, |d, _| assert_eq!(d.topology_note(), None));
    click(cx, "cpu-plus");
    view.read_with(cx, |d, _| {
        assert_eq!(d.vcpus(), 9);
        assert_eq!(d.topology(), topo(1, 9, 1));
        assert_eq!(
            d.topology_note(),
            Some("Topology changed to 1 processor × 9 cores × 1 thread to make 9 processors.")
        );
    });
    // Fitted from the VM's own layout, not the last one: threads come back.
    click(cx, "cpu-plus");
    view.read_with(cx, |d, _| assert_eq!(d.topology(), topo(1, 5, 2)));
    // Back to where it was: nothing to say.
    click(cx, "cpu-minus");
    click(cx, "cpu-minus");
    view.read_with(cx, |d, _| {
        assert_eq!(d.vcpus(), 8);
        assert_eq!(d.topology_note(), None);
        assert_eq!(d.pending_xml(), None, "nothing changed");
    });
}

#[gpui::test]
fn advanced_sets_processors_cores_and_threads_and_the_count_follows(cx: &mut TestAppContext) {
    let saved = edit_and_save(cx, fixtures::arch_gpu(), |cx| {
        assert!(cx.debug_bounds("cpu-topology").is_none(), "behind Advanced");
        click(cx, "cpu-advanced");
        cx.run_until_parked();
        // A VM without a topology starts as 8 processors of one core.
        for _ in 0..7 {
            click(cx, "cpu-sockets-minus");
        }
        click(cx, "cpu-cores-plus");
        click(cx, "cpu-cores-plus");
        click(cx, "cpu-threads-plus");
    });
    assert_eq!(saved.topology(), Some(topo(1, 3, 2)));
    assert_eq!(saved.vcpus(), 6);
}

#[gpui::test]
fn nothing_goes_below_one(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut d = SettingsDialog::new(with_topology(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Processors, cx);
        d.show_cpu_advanced(true, cx);
        d
    });
    cx.run_until_parked();
    for id in [
        "cpu-sockets-minus",
        "cpu-threads-minus",
        "cpu-threads-minus",
    ] {
        click(cx, id);
    }
    view.read_with(cx, |d, _| {
        assert_eq!(d.topology(), topo(1, 4, 1));
        assert_eq!(d.vcpus(), 4);
    });
}

#[gpui::test]
fn a_topology_past_the_most_vcpus_is_not_taken(cx: &mut TestAppContext) {
    let (view, cx) = cx
        .add_window_view(|_, cx| SettingsDialog::new(with_topology(), fixtures::modern_caps(), cx));
    view.update(cx, |d, cx| d.set_topology(topo(64, 64, 2), cx));
    view.read_with(cx, |d, _| {
        assert_eq!(d.topology(), topo(1, 4, 2));
        assert_eq!(d.vcpus(), 8);
    });
}

#[gpui::test]
fn a_vm_without_a_topology_is_saved_without_one(cx: &mut TestAppContext) {
    let saved = edit_and_save(cx, fixtures::arch_gpu(), |cx| click(cx, "cpu-preset-4"));
    assert_eq!(saved.vcpus(), 4);
    assert_eq!(saved.topology(), None);
}

#[test]
fn settings_processors_advanced() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        let mut d = SettingsDialog::new(with_topology(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Processors, cx);
        d.show_cpu_advanced(true, cx);
        d.set_vcpus(12, cx);
        d
    });
    assert_snapshot!("settings_processors_advanced", image);
}
