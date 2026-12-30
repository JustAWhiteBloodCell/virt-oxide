//! The menu bar: click a title, pick an item, and it runs.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::host::HostCommand;
use vo_ui::fixtures;
use vo_ui::main_window::{HostLink, MainWindow};

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<HostCommand>>>);

impl HostLink for Recorder {
    fn send(&self, cmd: HostCommand) {
        self.0.borrow_mut().push(cmd);
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Recorder) {
    cx.update(vo_ui::bind_keys);
    cx.update(vo_ui::init_components);
    let sent = Recorder::default();
    let link = sent.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.set_link(0, Rc::new(link));
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
    (view, cx, sent)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn clicking_a_title_opens_its_menu_and_again_closes_it(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    assert!(cx.debug_bounds("menu-item-quit").is_none());
    click(cx, "menu-file");
    assert_eq!(view.read_with(cx, |w, _| w.open_menu()), Some("File"));
    assert!(cx.debug_bounds("menu-item-quit").is_some());
    click(cx, "menu-file");
    assert_eq!(view.read_with(cx, |w, _| w.open_menu()), None);
}

#[gpui::test]
fn an_item_runs_its_command_and_closes_the_menu(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    sent.0.borrow_mut().clear();
    click(cx, "menu-vm");
    click(cx, "menu-item-power-on");
    assert_eq!(
        *sent.0.borrow(),
        vec![HostCommand::Start("arch-gpu".into())]
    );
    assert_eq!(view.read_with(cx, |w, _| w.open_menu()), None);
}

#[gpui::test]
fn greyed_out_items_do_nothing(cx: &mut TestAppContext) {
    let (view, cx, sent) = window(cx);
    click(cx, "menu-vm");
    click(cx, "menu-item-power-on");
    assert!(sent.0.borrow().is_empty());
    assert_eq!(
        view.read_with(cx, |w, _| w.open_menu()),
        Some("VM"),
        "stays open, like a disabled item in any menu"
    );
}

#[gpui::test]
fn the_tabs_menu_switches_tabs(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    view.update(cx, |w, cx| {
        w.request_open(0, "arch-gpu", cx);
        w.select_tab(None, cx);
    });
    click(cx, "menu-tabs");
    click(cx, "menu-item-arch-gpu");
    assert_eq!(
        view.read_with(cx, |w, _| w.active_tab_title().to_owned()),
        "arch-gpu"
    );
}

#[gpui::test]
fn edit_opens_the_palette_and_help_says_what_this_is(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    click(cx, "menu-edit");
    click(cx, "menu-item-command-palette");
    assert!(view.read_with(cx, |w, _| w.palette()).is_some());
    view.update(cx, |w, cx| w.close_palette(cx));
    click(cx, "menu-help");
    click(cx, "menu-item-about-virt-oxide");
    assert!(view.read_with(cx, |w, _| w.about_dialog()).is_some());
}

#[gpui::test]
fn about_links_open_the_project_and_the_fsf_donation_page(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    click(cx, "menu-help");
    click(cx, "menu-item-about-virt-oxide");
    click(cx, "about-project-link");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/JustAWhiteBloodCell/virt-oxide")
    );
    click(cx, "about-donate-link");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://my.fsf.org/donate")
    );
    assert!(
        view.read_with(cx, |w, _| w.about_dialog()).is_some(),
        "following a link leaves About open"
    );
    click(cx, "about-close");
    assert!(view.read_with(cx, |w, _| w.about_dialog()).is_none());
}

#[gpui::test]
fn clicking_elsewhere_closes_the_menu(cx: &mut TestAppContext) {
    let (view, cx, _) = window(cx);
    click(cx, "menu-view");
    // The toolbar's search box, well clear of the dropdown.
    click(cx, "tool-search");
    assert_eq!(view.read_with(cx, |w, _| w.open_menu()), None);
}

#[test]
fn main_window_vm_menu() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.set_open_menu(Some("VM"), cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_vm_menu", image);
}

#[test]
fn about_dialog() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(480.), gpui::px(350.)), |_, cx| {
        vo_ui::init_components(cx);
        vo_ui::about::AboutDialog::with_version("13")
    });
    vo_snap::assert_snapshot!("about_dialog", image);
}

#[test]
fn main_window_send_key_menu() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.set_open_menu(Some("VM"), cx);
        w.set_open_submenu(Some("send-key"), cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_send_key_menu", image);
}

#[test]
fn main_window_stretch_guest_menu() {
    let mut s = vo_snap::SnapContext::new(vo_ui::assets::fonts(), vo_ui::theme::UI_FONT);
    let image = s.render_view(gpui::size(gpui::px(1280.), gpui::px(800.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        w.set_open_menu(Some("View"), cx);
        w.set_open_submenu(Some("stretch-guest"), cx);
        w
    });
    vo_snap::assert_snapshot!("main_window_stretch_guest_menu", image);
}
