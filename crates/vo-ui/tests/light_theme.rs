//! The light theme: switched from the command palette, remembered, and the
//! main views drawn in it.

use std::rc::Rc;

use gpui::{TestAppContext, px, size};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::MainWindow;
use vo_ui::settings::{SettingsDialog, SettingsPage};
use vo_ui::theme::{Appearance, UI_FONT, appearance, set_appearance};
use vo_ui::{fixtures, main_window::HostLink};

struct Nowhere;

impl HostLink for Nowhere {
    fn send(&self, _: vo_core::host::HostCommand) {}
}

#[gpui::test]
fn the_palette_switches_theme_and_it_is_remembered(cx: &mut TestAppContext) {
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
    let dir = std::env::temp_dir().join(format!("vo-theme-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = vo_core::prefs::Prefs::at(dir.join("settings"));
    let p = prefs.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(Nowhere));
        w.set_prefs(p);
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    assert_eq!(cx.update(|_, cx| appearance(cx)), Appearance::Dark);
    cx.simulate_keystrokes("ctrl-k");
    cx.simulate_input("theme");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| appearance(cx)), Appearance::Light);
    assert_eq!(prefs.get("theme").as_deref(), Some("light"));
    view.update(cx, |w, cx| w.toggle_theme(cx));
    assert_eq!(cx.update(|_, cx| appearance(cx)), Appearance::Dark);
    assert_eq!(prefs.get("theme").as_deref(), Some("dark"));
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

#[test]
fn main_window_light() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        set_appearance(Appearance::Light, cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.open_vm("arch-gpu", fixtures::ARCH_GPU_XML, cx);
        w
    });
    assert_snapshot!("main_window_light", image);
}

#[test]
fn settings_display_page_light() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        set_appearance(Appearance::Light, cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources());
        d.show(SettingsPage::Display, cx);
        d.set_accel(vo_model::Accel::Virgl, cx);
        d
    });
    assert_snapshot!("settings_display_page_light", image);
}

#[test]
fn main_window_palette_light() {
    let mut s = snap();
    let image = s.render_view(size(px(1280.), px(800.)), |window, cx| {
        vo_ui::init_components(cx);
        set_appearance(Appearance::Light, cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.open_palette(window, cx);
        w
    });
    assert_snapshot!("main_window_palette_light", image);
}

#[test]
fn settings_network_page_running_light() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        set_appearance(Appearance::Light, cx);
        let mut vm = fixtures::arch_gpu();
        vm.replace_device_xml(
            "interface",
            0,
            "<interface type='network'><mac address='52:54:00:12:34:56'/>\
             <source network='default'/><model type='virtio'/></interface>",
        )
        .unwrap();
        let mut d = SettingsDialog::new(vm, fixtures::modern_caps(), cx)
            .running(true)
            .tints(true);
        d.show(SettingsPage::Network(0), cx);
        let nic = vo_model::Interface {
            source: vo_model::NetSource::Bridge("br0".into()),
            ..d.interfaces()[0].clone()
        };
        d.set_interface(nic, cx);
        d
    });
    assert_snapshot!("settings_network_page_running_light", image);
}

#[test]
fn settings_memory_page_running_light() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        set_appearance(Appearance::Light, cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .running(true)
            .tints(true);
        d.show(SettingsPage::Memory, cx);
        d
    });
    assert_snapshot!("settings_memory_page_running_light", image);
}
