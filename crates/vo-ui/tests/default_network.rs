//! A default network for each host (Will: "I want to be able to set a
//! default network"): set in Preferences > Networking or with "Use for new
//! VMs on this host" on the New VM wizard's Network page. New VMs and
//! Add Hardware's network adapter start on it.

use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::default_network::PREF;
use vo_core::host::{HostCommand, HostEvent};
use vo_core::prefs::Prefs;
use vo_model::NetSource;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::fixtures;
use vo_ui::main_window::{HostLink, MainWindow};
use vo_ui::preferences::{PrefValues, Preferences, PrefsHost, PrefsPage};
use vo_ui::settings::SettingsDialog;
use vo_ui::theme::UI_FONT;

struct Quiet;

impl HostLink for Quiet {
    fn send(&self, _: HostCommand) {}
}

struct Fixture<'a> {
    view: Entity<MainWindow>,
    cx: &'a mut VisualTestContext,
    prefs: Prefs,
    dir: std::path::PathBuf,
}

impl Drop for Fixture<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The demo library, its system host connected with the `default` and
/// `isolated` networks, its choices kept in a settings file of its own.
fn window<'a>(cx: &'a mut TestAppContext, tag: &str) -> Fixture<'a> {
    cx.update(vo_ui::init_components);
    cx.update(vo_ui::bind_keys);
    let dir = std::env::temp_dir().join(format!("vo-defnet-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = Prefs::at(dir.join("settings"));
    let p = prefs.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(Quiet));
        w.set_prefs(p);
        w.apply(0, HostEvent::Resources(fixtures::local_resources()), cx);
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
    Fixture {
        view,
        cx,
        prefs,
        dir,
    }
}

fn click(cx: &mut VisualTestContext, id: &str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(Box::leak(id.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn type_into(cx: &mut VisualTestContext, id: &str, text: &str) {
    click(cx, id);
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input(text);
    cx.run_until_parked();
}

/// What the open New VM wizard's adapter joins.
fn wizard_network(f: &mut Fixture) -> Option<NetSource> {
    let w = f
        .view
        .read_with(f.cx, |w, _| w.new_vm_wizard())
        .expect("the wizard is open");
    w.read_with(f.cx, |w, _| w.vm().network.clone())
}

/// Opens New VM and goes to its Network page.
fn wizard_to_network(f: &mut Fixture) {
    f.view.update(f.cx, |w, cx| w.open_new_vm(cx));
    click(f.cx, "install-later");
    click(f.cx, "wizard-next");
    click(f.cx, "wizard-next");
    click(f.cx, "wizard-next");
    assert!(f.cx.debug_bounds("wizard-net-default").is_some());
}

#[gpui::test]
fn preferences_networking_sets_what_new_vms_join_on_each_host(cx: &mut TestAppContext) {
    let mut f = window(cx, "prefs");
    f.view
        .update_in(f.cx, |w, window, cx| w.open_preferences(window, cx));
    click(f.cx, "prefs-page-networking");
    // The system host is first.
    click(f.cx, "prefs-net-0-network-isolated");
    click(f.cx, "prefs-ok");
    assert_eq!(
        f.prefs.get(PREF).as_deref(),
        Some("qemu:///system network:isolated")
    );
    assert_eq!(
        f.view.read_with(f.cx, |w, _| w.default_network(0)),
        Some(Some(NetSource::Network("isolated".into())))
    );
    wizard_to_network(&mut f);
    assert_eq!(
        wizard_network(&mut f),
        Some(NetSource::Network("isolated".into()))
    );
}

#[gpui::test]
fn preferences_networking_takes_a_bridge_by_name(cx: &mut TestAppContext) {
    let f = window(cx, "bridge");
    f.view
        .update_in(f.cx, |w, window, cx| w.open_preferences(window, cx));
    click(f.cx, "prefs-page-networking");
    click(f.cx, "prefs-net-0-bridge");
    type_into(f.cx, "prefs-net-0-name", "br-lan");
    click(f.cx, "prefs-ok");
    assert_eq!(
        f.view.read_with(f.cx, |w, _| w.default_network(0)),
        Some(Some(NetSource::Bridge("br-lan".into())))
    );
    // Automatic again.
    f.view
        .update_in(f.cx, |w, window, cx| w.open_preferences(window, cx));
    click(f.cx, "prefs-page-networking");
    click(f.cx, "prefs-net-0-auto");
    click(f.cx, "prefs-ok");
    assert_eq!(f.view.read_with(f.cx, |w, _| w.default_network(0)), None);
    assert_eq!(f.prefs.get(PREF).as_deref(), Some(""));
}

#[gpui::test]
fn cancel_in_preferences_keeps_the_default_network(cx: &mut TestAppContext) {
    let f = window(cx, "cancel");
    f.view
        .update_in(f.cx, |w, window, cx| w.open_preferences(window, cx));
    click(f.cx, "prefs-page-networking");
    click(f.cx, "prefs-net-0-none");
    click(f.cx, "prefs-cancel");
    assert_eq!(f.view.read_with(f.cx, |w, _| w.default_network(0)), None);
    assert_eq!(f.prefs.get(PREF), None);
}

#[gpui::test]
fn the_wizard_keeps_its_network_for_new_vms_on_the_host(cx: &mut TestAppContext) {
    let mut f = window(cx, "wizard");
    wizard_to_network(&mut f);
    click(f.cx, "wizard-net-network");
    click(f.cx, "wizard-net-name-isolated");
    click(f.cx, "wizard-net-default");
    assert_eq!(
        f.view.read_with(f.cx, |w, _| w.default_network(0)),
        Some(Some(NetSource::Network("isolated".into())))
    );
    assert_eq!(
        f.prefs.get(PREF).as_deref(),
        Some("qemu:///system network:isolated")
    );
    click(f.cx, "wizard-cancel");
    // The next new VM starts on it, and unticking makes the host automatic.
    wizard_to_network(&mut f);
    assert_eq!(
        wizard_network(&mut f),
        Some(NetSource::Network("isolated".into()))
    );
    click(f.cx, "wizard-net-default");
    assert_eq!(f.view.read_with(f.cx, |w, _| w.default_network(0)), None);
    // A settings file read at the next start has it too.
    click(f.cx, "wizard-net-default");
    let again = Prefs::at(f.prefs.path());
    let (view, cx) = f.cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_prefs(again);
        w
    });
    assert_eq!(
        view.read_with(cx, |w, _| w.default_network(0)),
        Some(Some(NetSource::Network("isolated".into())))
    );
}

#[gpui::test]
fn add_hardware_puts_a_new_adapter_on_the_default_network(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::win11(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
            .with_default_network(Some(Some(NetSource::Bridge("br-lan".into()))))
    });
    view.update(cx, |s, cx| s.add_network(cx));
    let last = view.read_with(cx, |s, _| s.interfaces().last().unwrap().source.clone());
    assert_eq!(last, NetSource::Bridge("br-lan".into()));
    // No default set: libvirt's NAT network where it runs.
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::win11(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
    });
    view.update(cx, |s, cx| s.add_network(cx));
    let last = view.read_with(cx, |s, _| s.interfaces().last().unwrap().source.clone());
    assert_eq!(last, NetSource::Network("default".into()));
    // Where it doesn't, the host's first running network, as for a new VM.
    let mut resources = fixtures::local_resources();
    resources.networks[0].active = false;
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::win11(), fixtures::modern_caps(), cx)
            .with_resources(resources)
    });
    view.update(cx, |s, cx| s.add_network(cx));
    let last = view.read_with(cx, |s, _| s.interfaces().last().unwrap().source.clone());
    assert_eq!(last, NetSource::Network("isolated".into()));
}

/// The Networking page: a connected host with a bridge set, and one that
/// isn't connected.
#[test]
fn preferences_networking() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    s.update(vo_ui::init_components);
    let image = s.render_view(size(px(820.), px(860.)), |_, cx| {
        let mut values = PrefValues::default();
        values.default_networks.set(
            "qemu:///system",
            Some(Some(NetSource::Bridge("br-lan".into()))),
        );
        let mut p = Preferences::new(values, cx);
        p.set_hosts(vec![
            PrefsHost {
                uri: "qemu:///system".into(),
                label: "This computer (qemu:///system)".into(),
                connected: true,
                networks: Some(fixtures::local_resources().networks),
                driver: Some(vo_core::connection::Driver::Qemu),
            },
            PrefsHost {
                uri: "qemu+ssh://root@homelab/system".into(),
                label: "homelab".into(),
                connected: false,
                networks: None,
                driver: None,
            },
        ]);
        p.show(PrefsPage::Networking, cx);
        p
    });
    assert_snapshot!("preferences_networking", image);
}
