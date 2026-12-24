//! The user guide's screenshots (`docs/images/`), with numbered markers on
//! what the guide's text talks about.
//!
//! They are screenshot tests like any other: when the UI changes, they fail
//! until the new image is reviewed and accepted (`UPDATE_SNAPSHOTS=1`), and
//! a marker on an element that is no longer drawn fails at once, so the
//! guide can't point at something that has moved or gone. Each test's
//! markers are listed in the order of the guide's numbered list for that
//! picture.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Entity, Render, Window, px, size};
use vo_core::library::HostStatus;
use vo_core::osinfo::OsDb;
use vo_core::xml_history::XmlVersion;
use vo_libvirt::Hypervisor;
use vo_model::{Accel, Domain};
use vo_snap::{Marker, Side, SnapContext, mark};
use vo_ui::connections::{ConnRow, ConnectionManager};
use vo_ui::main_window::MainWindow;
use vo_ui::networks::NetworkEditor;
use vo_ui::preferences::{PrefValues, Preferences, PrefsPage};
use vo_ui::settings::{SettingsDialog, SettingsPage};
use vo_ui::snapshots::SnapshotManager;
use vo_ui::storage::StorageManager;
use vo_ui::wizard::{NewVmWizard, WizardHost};
use vo_ui::xml_history::XmlHistoryDialog;
use vo_ui::{fixtures, theme::UI_FONT};

/// Compares with `docs/images/<name>.png`.
macro_rules! assert_guide_image {
    ($name:expr, $image:expr) => {
        vo_snap::check(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/images"),
            $name,
            &$image,
            vo_snap::Tolerance::default(),
        )
    };
}

/// Renders the view `build` makes at `w`×`h` with `markers` on it, and
/// compares it with `docs/images/<name>.png`.
fn guide_image<V: Render + 'static>(
    name: &str,
    (w, h): (f32, f32),
    build: impl Fn(&mut Window, &mut gpui::Context<V>) -> V + 'static,
    markers: &[Marker],
) {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_marked(
        size(px(w), px(h)),
        move |window, cx: &mut App| -> Entity<V> {
            vo_ui::init_components(cx);
            cx.new(|cx| build(window, cx))
        },
        markers,
    );
    assert_guide_image!(name, image);
}

const MAIN: (f32, f32) = (1280., 800.);

#[test]
fn guide_main_window() {
    guide_image(
        "main_window",
        MAIN,
        |_, cx| {
            let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
            w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
            w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
            w
        },
        &[
            mark("menu-help").on(Side::Right),
            mark("tool-pop-out").on(Side::Right),
            mark("tool-search"),
            mark("library-add-host"),
            mark("library-vm-arch-gpu"),
            mark("tab-1").on(Side::Right),
            mark("summary-primary"),
            mark("summary-edit-settings"),
            mark("summary-xml-history"),
            mark("summary-autostart"),
        ],
    );
}

#[test]
fn guide_home() {
    guide_image(
        "home",
        MAIN,
        |_, cx| MainWindow::new(fixtures::demo_hosts(), cx),
        &[
            mark("home-new-vm").on(Side::Corner),
            mark("home-open-vm").on(Side::Corner),
            mark("home-networks").on(Side::Corner),
            mark("home-storage").on(Side::Corner),
            mark("home-connect").on(Side::Corner),
            mark("home-connections").on(Side::Corner),
        ],
    );
}

#[test]
fn guide_connection_manager() {
    let row = |host, label: &str, uri: &str, status, autoconnect| ConnRow {
        host,
        label: label.into(),
        uri: uri.into(),
        status,
        autoconnect,
    };
    guide_image(
        "connection_manager",
        (720., 420.),
        move |_, _| {
            ConnectionManager::new(vec![
                row(
                    0,
                    "This computer",
                    "qemu:///system",
                    HostStatus::Connected,
                    true,
                ),
                row(
                    1,
                    "nas",
                    "qemu+ssh://will@nas/system",
                    HostStatus::Disconnected,
                    false,
                ),
                row(
                    2,
                    "freebsd",
                    "bhyve+ssh://root@freebsd.lan/system",
                    HostStatus::Offline,
                    false,
                ),
            ])
        },
        &[
            mark("conn-connect-1").on(Side::Corner),
            mark("conn-auto-2"),
            mark("conn-add"),
        ],
    );
}

#[test]
fn guide_preferences() {
    guide_image(
        "preferences",
        (820., 620.),
        |_, cx| {
            let mut p = Preferences::new(PrefValues::default(), cx);
            p.show(PrefsPage::HotKeys, cx);
            p
        },
        &[
            mark("prefs-page-workspace"),
            mark("prefs-release-ctrl"),
            mark("prefs-change-grab-input").on(Side::Corner),
            mark("prefs-ok").on(Side::Corner),
        ],
    );
}

#[test]
fn guide_console() {
    let host = Rc::new(fixtures::local_system());
    guide_image(
        "console",
        MAIN,
        move |_, cx| {
            let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
            w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
            let stream = host.open_graphics("win11-dev").unwrap();
            w.apply(
                0,
                vo_core::host::HostEvent::Console {
                    name: "win11-dev".into(),
                    socket: vo_core::console::GraphicsSocket::new(stream),
                },
                cx,
            );
            let console = w.active_console().expect("console opened");
            let start = Instant::now();
            while !console.read(cx).has_picture() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
            w
        },
        &[
            mark("tool-shut-down").on(Side::Below),
            mark("tool-summary").on(Side::Below),
            mark("tool-ctrl-alt-del").on(Side::Below),
            mark("tool-fullscreen").on(Side::Below),
            mark("tool-pop-out").on(Side::Below),
            mark("console").on(Side::Inside),
        ],
    );
}

#[test]
fn guide_vm_menu() {
    guide_image(
        "vm_menu",
        MAIN,
        |_, cx| {
            let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
            w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
            w.set_open_menu(Some("VM"), cx);
            w
        },
        &[
            mark("menu-item-restart-guest").on(Side::Right),
            mark("menu-item-send-key").on(Side::Right),
            mark("menu-item-type-text").on(Side::Right),
            mark("menu-item-serial-console").on(Side::Right),
            mark("menu-item-settings").on(Side::Right),
        ],
    );
}

#[test]
fn guide_palette() {
    guide_image(
        "palette",
        MAIN,
        |window, cx| {
            let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
            w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
            w.open_palette(window, cx);
            w
        },
        &[
            mark("palette-input").on(Side::Corner),
            mark("palette-row-0").on(Side::Right),
        ],
    );
}

#[test]
fn guide_new_vm() {
    let host = |index, label: &str, local, vms: &[&str]| WizardHost {
        index,
        label: label.into(),
        local,
        caps: fixtures::modern_caps(),
        resources: fixtures::local_resources(),
        vm_names: vms.iter().map(|v| v.to_string()).collect(),
    };
    guide_image(
        "new_vm",
        (920., 620.),
        move |window, cx| {
            let mut w = NewVmWizard::new(
                Arc::new(OsDb::builtin()),
                vec![
                    host(0, "This computer (qemu:///system)", true, &["win11-dev"]),
                    host(2, "homelab", false, &["truenas"]),
                ],
                0,
                cx,
            );
            w.set_iso(
                "/home/will/Downloads/Win11_24H2_English_x64.iso",
                window,
                cx,
            );
            w
        },
        &[
            mark("install-iso"),
            mark("iso-browse"),
            mark("install-disk"),
            mark("install-vmware"),
            mark("os-detected"),
            mark("wizard-help"),
            mark("wizard-next"),
        ],
    );
}

#[test]
fn guide_settings() {
    guide_image(
        "settings",
        (1040., 1000.),
        |_, cx| {
            let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
                .with_resources(fixtures::local_resources());
            d.show(SettingsPage::Display, cx);
            d.set_accel(Accel::Virgl, cx);
            d
        },
        &[
            mark("hardware-memory"),
            mark("hardware-firmware"),
            mark("settings-protocol-vnc"),
            mark("settings-video-virtio"),
            mark("settings-accel-virgl"),
            mark("settings-pci-0000:03:00.0"),
            mark("settings-help").on(Side::Corner),
            mark("settings-xml").on(Side::Corner),
            mark("settings-ok").on(Side::Corner),
        ],
    );
}

#[test]
fn guide_snapshot_manager() {
    guide_image(
        "snapshot_manager",
        (920., 600.),
        |window, cx| {
            let mut m = SnapshotManager::new("win11-dev", true, window, cx);
            m.set_tree(fixtures::win11_snapshots(), cx);
            m.select(Some("Drivers installed".into()), cx);
            m
        },
        &[
            mark("snap-tree").on(Side::Inside),
            mark("snap-here"),
            mark("snap-goto"),
            mark("snap-take"),
            mark("snap-delete"),
        ],
    );
}

#[test]
fn guide_xml_history() {
    let version = |id: &str, saved_ms, xml: String| XmlVersion {
        id: id.into(),
        saved_ms,
        reason: "Settings saved".into(),
        xml,
    };
    guide_image(
        "xml_history",
        (920., 600.),
        move |_, cx| {
            let original = fixtures::ARCH_GPU_XML.to_owned();
            let mut d = Domain::parse(&original).unwrap();
            d.set_vcpus(4);
            let fewer = d.to_xml();
            let versions = vec![
                version("1766150400000-000", 1_766_150_400_000, fewer.clone()),
                version("1765977600000-000", 1_765_977_600_000, original),
            ];
            let mut h = XmlHistoryDialog::new("arch-gpu", false, true);
            h.set_history(versions, fewer, cx);
            h.select("1765977600000-000", cx);
            h
        },
        &[
            mark("xmlh-list").on(Side::Inside),
            mark("xmlh-diff").on(Side::Inside),
            mark("xmlh-restore").on(Side::Corner),
            mark("xmlh-keep"),
        ],
    );
}

#[test]
fn guide_network_editor() {
    guide_image(
        "network_editor",
        (980., 660.),
        |window, cx| {
            let mut e = NetworkEditor::new("This computer", window, cx);
            e.set_networks(fixtures::demo_networks(), fixtures::demo_nics(), cx);
            e
        },
        &[
            mark("net-table").on(Side::Inside),
            mark("net-add").on(Side::Corner),
            mark("net-remove").on(Side::Corner),
            mark("net-mode-nat"),
            mark("net-subnet"),
            mark("net-dhcp"),
            mark("net-ok"),
        ],
    );
}

#[test]
fn guide_storage_manager() {
    guide_image(
        "storage_manager",
        (980., 660.),
        |window, cx| {
            let mut m = StorageManager::new("This computer", window, cx);
            m.set_storage(fixtures::demo_storage(), cx);
            m.select_volume("old-backup.raw", cx);
            m
        },
        &[
            mark("sto-pool-default").on(Side::Right),
            mark("sto-table").on(Side::Inside),
            mark("sto-new").on(Side::Corner),
            mark("sto-expand").on(Side::Corner),
            mark("sto-convert").on(Side::Corner),
            mark("sto-compact").on(Side::Corner),
            mark("sto-delete").on(Side::Corner),
        ],
    );
}

/// A marker on something that isn't drawn fails, so the guide's numbers
/// can't point at a button that has moved or gone.
#[test]
#[should_panic(expected = "marked element 'home-no-such-button' is not drawn")]
fn a_marker_on_something_not_drawn_fails() {
    guide_image(
        "home",
        MAIN,
        |_, cx| MainWindow::new(fixtures::demo_hosts(), cx),
        &[mark("home-no-such-button")],
    );
}

/// The guide warns, as the app does, that Venus lowers a VM's security,
/// not to use it for security research, and links to seccomp's docs.
#[test]
fn the_guide_says_venus_lowers_a_vms_security() {
    let guide =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/guide.md"))
            .unwrap();
    assert!(guide.contains("Venus lowers the VM's security"), "{guide}");
    assert!(guide.contains("security research"));
    assert!(guide.contains(vo_core::gpu::SECCOMP_DOCS_URL));
}
