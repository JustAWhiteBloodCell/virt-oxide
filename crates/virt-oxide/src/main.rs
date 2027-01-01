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

use vo_core::instance::{InstanceError, Launch, Request};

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

/// `--probe-gl VM`: prints the probe's report; the exit code says
/// whether it ran.
fn probe_gl(args: &[String], at: usize) -> i32 {
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let Some(vm) = args.get(at + 1) else {
        eprintln!("--probe-gl needs a VM name");
        return 2;
    };
    let uri = value("--uri").unwrap_or_else(|| "qemu:///system".into());
    let seconds = value("--seconds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let multi_plane = args.iter().any(|a| a == "--multi-plane");
    let mut hv = match LibvirtHypervisor::open(&uri) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("can't connect to {uri}: {e}");
            return 1;
        }
    };
    println!(
        "virt-oxide {} GL probe on {uri}, {seconds} s",
        env!("CARGO_PKG_VERSION_MAJOR")
    );
    println!("(use the VM in the meantime so it draws; nothing is changed)");
    match vo_core::gl_probe::run(&mut hv, vm, seconds, multi_plane) {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// Warnings, plus which GPU GPUI draws with (a handful of lines at
/// start), so a slow window can be told apart from software rendering.
const LOG_FILTER: &str = "warn,gpui_renderer_wgpu::wgpu_context=info";

fn main() {
    // Outside a package, give the desktop our icon to show.
    #[cfg(target_os = "linux")]
    let _ = vo_ui::desktop_entry::install_for_user_here();
    if std::env::args()
        .skip(1)
        .any(|a| a == "--version" || a == "-V")
    {
        println!("virt-oxide {}", env!("CARGO_PKG_VERSION_MAJOR"));
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--probe-gl") {
        std::process::exit(probe_gl(&args, i));
    }
    if std::env::args().skip(1).any(|a| a == "--help" || a == "-h") {
        println!(
            "Usage: virt-oxide [--uri URI ...] [--open VM] [--demo]\n\
             \x20      virt-oxide --probe-gl VM [--uri URI] [--seconds N] [--multi-plane]\n\n\
             Opens the hosts you've added, or just the given libvirt URIs.\n\
             --open VM opens that VM of the first host once it is listed.\n\
             --demo shows example hosts without touching libvirt.\n\
             --probe-gl reports what VM's SPICE OpenGL display hands over\n\
             (default host qemu:///system, for 10 seconds)."
        );
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(LOG_FILTER)).init();
    let mode = mode_from_args();
    let open_vm = {
        let args: Vec<String> = std::env::args().skip(1).collect();
        args.windows(2)
            .find(|w| w[0] == "--open")
            .map(|w| w[1].clone())
    };
    // Launched again while running (say, closed to the tray): the running
    // one shows its window, and this one goes. `--uri` and `--demo` open
    // hosts of their own, so they still start their own window.
    let instance = match (&mode, vo_core::instance::default_dir()) {
        (Mode::Saved, Some(dir)) => {
            let request = match &open_vm {
                Some(vm) => Request::Open(vm.clone()),
                None => Request::Show,
            };
            match vo_core::instance::claim(&dir, &request) {
                Ok(Launch::Handed) => return,
                Ok(Launch::Primary(p)) => Some(p),
                Err(e @ InstanceError::NotAnswering) => {
                    eprintln!("virt-oxide: {e}");
                    std::process::exit(1);
                }
                Err(e) => {
                    eprintln!("virt-oxide: can't check for a running virt-oxide: {e}");
                    None
                }
            }
        }
        _ => None,
    };
    // The app quits when asked (File > Quit, the tray, or closing the
    // main window without a tray), not when its last window closes: with a
    // tray it runs on with none, and bringing a pop-out back reopens the
    // main window after the pop-out has gone.
    let app = gpui_platform::application()
        .with_assets(vo_ui::assets::ComponentIcons)
        .with_quit_mode(gpui::QuitMode::Explicit);
    app.run(move |cx: &mut App| {
        cx.text_system()
            .add_fonts(vo_ui::assets::fonts())
            .expect("bundled fonts load");
        vo_ui::init_components(cx);
        let prefs = vo_core::prefs::Prefs::default_location();
        let look = prefs
            .as_ref()
            .and_then(|p| p.get("theme"))
            .and_then(|t| vo_ui::theme::ThemeChoice::from_name(&t))
            .unwrap_or_default();
        vo_ui::theme::set_choice(look, cx);
        // Preferences > Hot Keys, else VMware's.
        let keys = prefs
            .as_ref()
            .map(vo_ui::preferences::saved_hotkeys)
            .unwrap_or_default();
        vo_ui::hotkeys::set(keys, cx);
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
        // Put up once to learn whether the desktop shows tray icons; the
        // window takes it down again if Preferences says only while hidden.
        let (icon, tray_requests) = tray::Icon::new();
        let has_tray = vo_ui::main_window::TrayControl::put_up(&icon);
        let icon: Rc<dyn vo_ui::main_window::TrayControl> = Rc::new(icon);
        let view = cx.new(|cx| {
            let mut w = build(mode, cx);
            if let Some(p) = prefs {
                w.set_prefs(p);
            }
            w.set_tray(has_tray, cx);
            w.set_tray_control(icon.clone());
            w.start_screenshot_refresh(cx);
            w.start_usage_refresh(cx);
            w.load_system_os_db(cx);
            if let Some(name) = &open_vm {
                w.open_when_listed(0, name);
            }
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
                            view.update(cx, |w, cx| {
                                w.remember_window_bounds(window, cx);
                                w.window_opened();
                            });
                            // "Use system setting" follows the desktop as it
                            // switches between light and dark.
                            window
                                .observe_window_appearance(|_, cx| vo_ui::theme::refresh(cx))
                                .detach();
                            let focus = view.read(cx).focus_handle();
                            window.focus(&focus, cx);
                            // Closing the window keeps the app running behind
                            // the tray icon, or quits (pop-out windows go with
                            // it), as Preferences says; without a tray, it quits.
                            let closing = view.clone();
                            window.on_window_should_close(cx, move |_, cx| {
                                if closing.update(cx, |w, _| w.window_closing())
                                    == vo_ui::main_window::OnClose::Quit
                                {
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
        let open = Rc::new(open);
        let show = open.clone();
        view.update(cx, |w, _| w.set_show_window(show));
        open(cx);
        if let Some(instance) = instance {
            let view = view.clone();
            let open = open.clone();
            cx.spawn(async move |cx| {
                let _lock = &instance;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
                    while let Ok(req) = instance.requests.try_recv() {
                        let view = view.clone();
                        cx.update(|cx| {
                            open(cx);
                            if let Request::Open(vm) = req {
                                view.update(cx, |w, cx| w.request_open(0, &vm, cx));
                            }
                        });
                    }
                }
            })
            .detach();
        }
        if has_tray {
            let view = view.clone();
            let requests = tray_requests;
            cx.spawn(async move |cx| {
                let _icon = icon;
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
