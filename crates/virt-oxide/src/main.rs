//! virt-oxide binary.
//!
//! - `virt-oxide` opens the hosts saved with Connect to Host
//!   (`~/.config/virt-oxide/hosts`), or `qemu:///system` the first time.
//! - `virt-oxide --uri URI [--uri URI ...]` opens just those hosts.
//! - `virt-oxide --demo` shows the in-memory hosts from the mockups.
//!
//! Each host gets its own worker thread that owns the libvirt connection;
//! the UI thread never calls libvirt.

use std::rc::Rc;

use gpui::{
    App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use vo_core::connection::HostsFile;
use vo_core::library::{HostKind, HostNode};
use vo_libvirt::{FakeHypervisor, Hypervisor, HypervisorError, LibvirtHypervisor};
use vo_ui::fixtures;
use vo_ui::main_window::{ConnectFn, Connector, MainWindow};

use vo_ui::APP_ID;

enum Mode {
    Demo,
    /// URIs from the command line; nothing is saved.
    Uris(Vec<String>),
    Saved,
}

fn mode_from_args() -> Mode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--demo") {
        return Mode::Demo;
    }
    let uris: Vec<String> = args
        .windows(2)
        .filter(|w| w[0] == "--uri")
        .map(|w| w[1].clone())
        .collect();
    if uris.is_empty() {
        Mode::Saved
    } else {
        Mode::Uris(uris)
    }
}

fn libvirt_connector() -> Connector {
    Rc::new(|uri: &str| -> ConnectFn {
        let uri = uri.to_owned();
        Box::new(move || LibvirtHypervisor::open(&uri).map(|h| Box::new(h) as Box<dyn Hypervisor>))
    })
}

fn build(mode: Mode, cx: &mut gpui::Context<MainWindow>) -> MainWindow {
    match mode {
        Mode::Demo => {
            let demo: [(&str, HostKind, Option<FakeHypervisor>); 4] = [
                (
                    "This computer",
                    HostKind::System,
                    Some(fixtures::local_system()),
                ),
                (
                    "This computer",
                    HostKind::Session,
                    Some(fixtures::local_session()),
                ),
                ("homelab", HostKind::Ssh, Some(fixtures::homelab())),
                ("nas-box", HostKind::Ssh, None),
            ];
            let nodes = demo
                .iter()
                .map(|(label, kind, _)| HostNode::connecting(label, *kind))
                .collect();
            let mut w = MainWindow::new(nodes, cx);
            w.set_connector(libvirt_connector());
            for (i, (_, _, fake)) in demo.into_iter().enumerate() {
                w.attach_worker(
                    i,
                    move || match &fake {
                        Some(h) => Ok(Box::new(h.clone()) as Box<dyn Hypervisor>),
                        None => Err(HypervisorError::Libvirt(
                            "demo host nas-box is unreachable".into(),
                        )),
                    },
                    None,
                    cx,
                );
            }
            w
        }
        Mode::Uris(uris) => {
            let mut w = MainWindow::new(Vec::new(), cx);
            w.set_connector(libvirt_connector());
            if let Some(h) = vo_core::xml_history::XmlHistory::default_location() {
                w.set_xml_history(h);
            }
            for uri in uris {
                w.add_host(&uri, false, cx);
            }
            w
        }
        Mode::Saved => {
            let mut w = MainWindow::new(Vec::new(), cx);
            w.set_connector(libvirt_connector());
            if let Some(h) = vo_core::xml_history::XmlHistory::default_location() {
                w.set_xml_history(h);
            }
            let file = HostsFile::default_location();
            let mut uris = match file.as_ref().map(HostsFile::load) {
                Some(Ok(uris)) => uris,
                Some(Err(e)) => {
                    eprintln!("virt-oxide: cannot read saved hosts: {e}");
                    Vec::new()
                }
                None => Vec::new(),
            };
            if uris.is_empty() {
                // Like virt-manager's autoconnect: the local system host.
                uris.push("qemu:///system".into());
            }
            for uri in &uris {
                w.add_host(uri, false, cx);
            }
            if let Some(file) = file {
                w.set_hosts_file(file);
            }
            w
        }
    }
}

fn main() {
    // Outside a package, give the desktop our icon to show.
    let _ = vo_ui::desktop_entry::install_for_user_here();
    if std::env::args()
        .skip(1)
        .any(|a| a == "--version" || a == "-V")
    {
        println!("virt-oxide {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if std::env::args().skip(1).any(|a| a == "--help" || a == "-h") {
        println!(
            "Usage: virt-oxide [--uri URI ...] [--demo]\n\n\
             Opens the hosts you've added, or just the given libvirt URIs.\n\
             --demo shows example hosts without touching libvirt."
        );
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let mode = mode_from_args();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.text_system()
            .add_fonts(vo_ui::assets::fonts())
            .expect("bundled fonts load");
        vo_ui::init_components(cx);
        vo_ui::bind_keys(cx);
        let prefs = vo_core::prefs::Prefs::default_location();
        let look = prefs
            .as_ref()
            .and_then(|p| p.get("theme"))
            .and_then(|t| vo_ui::theme::Appearance::from_name(&t))
            .unwrap_or_default();
        vo_ui::theme::set_appearance(look, cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Matches the desktop file, so docks show its icon and name.
                app_id: Some(APP_ID.into()),
                titlebar: Some(TitlebarOptions {
                    title: Some("virt-oxide".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| {
                    let mut w = build(mode, cx);
                    if let Some(p) = prefs {
                        w.set_prefs(p);
                    }
                    w.start_screenshot_refresh(cx);
                    w.start_usage_refresh(cx);
                    w.load_system_os_db(cx);
                    if let Some(a) = vo_ui::path_access::LocalAccess::detect() {
                        w.set_path_access(std::rc::Rc::new(a));
                    }
                    w
                });
                let focus = view.read(cx).focus_handle();
                window.focus(&focus, cx);
                // Pop-out windows go with the main one.
                window.on_window_should_close(cx, |_, cx| {
                    cx.quit();
                    true
                });
                view
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
