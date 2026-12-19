//! virt-oxide binary.
//!
//! `virt-oxide` shows the demo hosts from the mockups.
//! `virt-oxide --uri qemu:///system` lists real VMs from that host.
//!
//! Spike limits: the real host is queried once at startup on the UI thread,
//! and opening a real VM's tab still uses demo XML. Per-host worker threads
//! and live libvirt events come next.

use gpui::{
    App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use vo_core::library::{HostKind, HostNode};
use vo_libvirt::LibvirtHypervisor;
use vo_ui::{fixtures, main_window::MainWindow};

fn hosts_from_args() -> Vec<HostNode> {
    let args: Vec<String> = std::env::args().collect();
    let Some(uri) = args
        .iter()
        .position(|a| a == "--uri")
        .and_then(|i| args.get(i + 1))
    else {
        return fixtures::demo_hosts();
    };
    let kind = HostKind::from_uri(uri);
    match LibvirtHypervisor::open(uri).and_then(|h| HostNode::from_hypervisor(uri, kind, &h)) {
        Ok(node) => vec![node],
        Err(e) => {
            eprintln!("virt-oxide: cannot connect to {uri}: {e}");
            vec![HostNode::offline(uri, kind)]
        }
    }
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
                let view = cx.new(|cx| MainWindow::new(hosts, cx));
                let focus = view.read(cx).focus_handle();
                window.focus(&focus, cx);
                view
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
