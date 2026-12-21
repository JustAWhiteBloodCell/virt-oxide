//! virt-oxide binary.
//!
//! - `virt-oxide` opens the hosts saved with Connect to Host
//!   (`~/.config/virt-oxide/hosts`), or `qemu:///system` the first time.
//! - `virt-oxide --uri URI [--uri URI ...]` opens just those hosts.
//! - `virt-oxide --demo` shows the in-memory hosts from the mockups.
//!
//! Each host gets its own worker thread that owns the libvirt connection;
//! the UI thread never calls libvirt.

use std::cell::RefCell;
use std::rc::Rc;

#[cfg(target_os = "linux")]
mod tray;
#[cfg(not(target_os = "linux"))]
#[path = "tray_none.rs"]
mod tray;

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use vo_core::connection::{HostsFile, SavedHost};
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
            let mut saved = match file.as_ref().map(HostsFile::entries) {
                Some(Ok(hosts)) => hosts,
                Some(Err(e)) => {
                    eprintln!("virt-oxide: cannot read saved hosts: {e}");
                    Vec::new()
                }
                None => Vec::new(),
            };
            if saved.is_empty() {
                // Like virt-manager's autoconnect: the local system host.
                saved.push(SavedHost::new("qemu:///system"));
            }
            for h in &saved {
                w.add_saved_host(h, cx);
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
    #[cfg(target_os = "linux")]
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
        // Where the window was left last time, else centred.
        let saved = prefs
            .as_ref()
            .and_then(|p| p.get(vo_ui::window_state::KEY))
            .and_then(|s| vo_ui::window_state::decode(&s));
        let first = saved.unwrap_or_else(|| {
            WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(800.)), cx))
        });
        let options = move |bounds: WindowBounds| WindowOptions {
            window_bounds: Some(bounds),
            // Matches the desktop file, so docks show its icon and name.
            app_id: Some(APP_ID.into()),
            titlebar: Some(TitlebarOptions {
                title: Some("virt-oxide".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let tray = tray::spawn();
        let has_tray = tray.is_some();
        let view = cx.new(|cx| {
            let mut w = build(mode, cx);
            if let Some(p) = prefs {
                w.set_prefs(p);
            }
            w.set_tray(has_tray, cx);
            w.start_screenshot_refresh(cx);
            w.start_usage_refresh(cx);
            w.load_system_os_db(cx);
            if let Some(a) = vo_ui::path_access::LocalAccess::detect() {
                w.set_path_access(std::rc::Rc::new(a));
            }
            w
        });
        // The main window, while it's open; the tray can close and reopen
        // it around the same view.
        let shown: Rc<RefCell<Option<gpui::AnyWindowHandle>>> = Rc::default();
        let open = {
            let view = view.clone();
            let shown = shown.clone();
            move |cx: &mut App| {
                if let Some(w) = *shown.borrow()
                    && w.update(cx, |_, window, _| window.activate_window())
                        .is_ok()
                {
                    return;
                }
                let view = view.clone();
                let shown = shown.clone();
                cx.spawn(async move |cx| {
                    let handle = cx.update(|cx| {
                        // Reopened from the tray: where it was when hidden.
                        let bounds = view.read(cx).saved_window_bounds().unwrap_or(first);
                        cx.open_window(options(bounds), move |window, cx| {
                            view.update(cx, |w, cx| w.remember_window_bounds(window, cx));
                            let focus = view.read(cx).focus_handle();
                            window.focus(&focus, cx);
                            // With a tray, closing the window keeps the app
                            // running behind it; without one, it quits
                            // (pop-out windows go with it).
                            window.on_window_should_close(cx, move |_, cx| {
                                if !has_tray {
                                    cx.quit();
                                }
                                true
                            });
                            view
                        })
                    });
                    if let Ok(h) = handle.await {
                        *shown.borrow_mut() = Some(h.into());
                    }
                })
                .detach();
            }
        };
        open(cx);
        if let Some((handle, requests)) = tray {
            let view = view.clone();
            cx.spawn(async move |cx| {
                let _handle = handle;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
                    while let Ok(req) = requests.try_recv() {
                        let view = view.clone();
                        cx.update(|cx| match req {
                            tray::TrayRequest::Show => open(cx),
                            tray::TrayRequest::NewVm => {
                                open(cx);
                                view.update(cx, |w, cx| w.open_new_vm(cx));
                            }
                            tray::TrayRequest::Quit => cx.quit(),
                        });
                    }
                }
            })
            .detach();
        }
        cx.activate(true);
    });
}
