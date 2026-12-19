//! virt-oxide binary.
//!
//! `virt-oxide` shows the demo hosts from the mockups, backed by in-memory
//! hypervisors, so every button works without touching a real host.
//! `virt-oxide --uri qemu:///system [--uri qemu+ssh://host/system ...]`
//! connects to real hosts.
//!
//! Each host gets its own worker thread that owns the libvirt connection;
//! the UI thread never calls libvirt.

use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use vo_core::library::{HostKind, HostNode, host_label_for_uri};
use vo_libvirt::{FakeHypervisor, Hypervisor, HypervisorError, LibvirtHypervisor};
use vo_ui::{fixtures, main_window::MainWindow};

/// How often workers re-list domains to catch changes made with virsh or
/// another client.
const POLL: Duration = Duration::from_secs(2);

enum HostSpec {
    Real(String),
    Demo(Option<FakeHypervisor>),
}

fn hosts_from_args() -> Vec<(HostNode, HostSpec)> {
    let args: Vec<String> = std::env::args().collect();
    let uris: Vec<&String> = args
        .windows(2)
        .filter(|w| w[0] == "--uri")
        .map(|w| &w[1])
        .collect();
    if uris.is_empty() {
        let demo = |label: &str, kind, h: Option<FakeHypervisor>| {
            (HostNode::connecting(label, kind), HostSpec::Demo(h))
        };
        return vec![
            demo(
                "This computer",
                HostKind::System,
                Some(fixtures::local_system()),
            ),
            demo(
                "This computer",
                HostKind::Session,
                Some(fixtures::local_session()),
            ),
            demo("homelab", HostKind::Ssh, Some(fixtures::homelab())),
            demo("nas-box", HostKind::Ssh, None),
        ];
    }
    uris.into_iter()
        .map(|uri| {
            let node = HostNode::connecting(&host_label_for_uri(uri), HostKind::from_uri(uri));
            (node, HostSpec::Real(uri.clone()))
        })
        .collect()
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let hosts = hosts_from_args();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.text_system()
            .add_fonts(vo_ui::assets::fonts())
            .expect("bundled fonts load");
        vo_ui::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("virt-oxide".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| {
                    let (nodes, specs): (Vec<_>, Vec<_>) = hosts.into_iter().unzip();
                    let mut w = MainWindow::new(nodes, cx);
                    for (i, spec) in specs.into_iter().enumerate() {
                        match spec {
                            HostSpec::Real(uri) => w.attach_worker(
                                i,
                                move || {
                                    LibvirtHypervisor::open(&uri)
                                        .map(|h| Box::new(h) as Box<dyn Hypervisor>)
                                },
                                Some(POLL),
                                cx,
                            ),
                            HostSpec::Demo(fake) => w.attach_worker(
                                i,
                                move || match &fake {
                                    Some(h) => Ok(Box::new(h.clone()) as Box<dyn Hypervisor>),
                                    None => Err(HypervisorError::Libvirt(
                                        "demo host nas-box is unreachable".into(),
                                    )),
                                },
                                None,
                                cx,
                            ),
                        }
                    }
                    w
                });
                let focus = view.read(cx).focus_handle();
                window.focus(&focus, cx);
                view
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
