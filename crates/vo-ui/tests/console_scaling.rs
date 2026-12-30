//! How the console fits the guest's screen, from the View menu as in
//! VMware Workstation (Will: "a scaling option that scales the viewport
//! for spice and vnc both"): Autofit Guest, Fit Guest Now, Stretch Guest
//! and Sharp Pixels, kept for each VM.

use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px};
use vo_core::library::{HostKind, HostNode};
use vo_core::scaling::{Scaling, Stretch};
use vo_libvirt::{FakeHypervisor, Hypervisor};
use vo_ui::fixtures;
use vo_ui::main_window::MainWindow;
use vo_vnc::fake::Input;

fn window(
    h: FakeHypervisor,
    cx: &mut TestAppContext,
) -> (Entity<MainWindow>, &mut VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(vo_ui::init_components);
    cx.update(vo_ui::bind_keys);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(
            vec![HostNode::connecting("This computer", HostKind::System)],
            cx,
        );
        w.attach_worker(
            0,
            move || Ok(Box::new(h.clone()) as Box<dyn Hypervisor>),
            None,
            cx,
        );
        w
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    (view, cx)
}

fn wait_until(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if f(cx) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for {what}"
        );
        // The guest is asked for a size once the console holds still.
        cx.executor().advance_clock(Duration::from_millis(300));
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens win11-dev (running, VNC) and waits for its picture.
fn open_console(view: &Entity<MainWindow>, cx: &mut VisualTestContext) {
    wait_until(cx, "domains", |cx| {
        view.read_with(cx, |w, _| !w.hosts()[0].vms.is_empty())
    });
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(cx, "console picture", |cx| {
        view.read_with(cx, |w, cx| {
            w.active_console()
                .is_some_and(|c| c.read(cx).has_picture() && c.read(cx).guest_size().is_some())
        })
    });
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// The console's size in device pixels.
fn console_area(cx: &mut VisualTestContext) -> (u16, u16) {
    let b = cx.debug_bounds("console").expect("console");
    let scale = cx.update(|window, _| window.scale_factor());
    (
        (f32::from(b.size.width) * scale) as u16,
        (f32::from(b.size.height) * scale) as u16,
    )
}

fn asked(h: &FakeHypervisor) -> Vec<(u16, u16)> {
    h.console_input("win11-dev")
        .iter()
        .filter_map(|i| match i {
            Input::DesktopSize { w, h } => Some((*w, *h)),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn a_vnc_guest_takes_the_consoles_size_where_its_display_can(cx: &mut TestAppContext) {
    let h = fixtures::local_system().with_resizable_vnc();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    wait_until(cx, "the guest at the console's size", |cx| {
        let want = console_area(cx);
        console.read_with(cx, |c, _| c.guest_size()) == Some(want)
            && asked(&h).last() == Some(&want)
    });
    // A bigger window: asked again.
    cx.simulate_resize(gpui::size(px(1500.), px(1000.)));
    wait_until(cx, "the guest at the new size", |cx| {
        let want = console_area(cx);
        console.read_with(cx, |c, _| c.guest_size()) == Some(want)
    });
}

#[gpui::test]
fn with_autofit_guest_off_the_guest_keeps_its_size_until_fit_guest_now(cx: &mut TestAppContext) {
    let h = fixtures::local_system().with_resizable_vnc();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    wait_until(cx, "autofit", |_| !asked(&h).is_empty());
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();

    click(cx, "menu-view");
    assert!(
        cx.debug_bounds("menu-item-fit-guest-now").is_some(),
        "listed while Autofit Guest is on, greyed out"
    );
    click(cx, "menu-item-autofit-guest");
    assert!(!view.read_with(cx, |w, _| w.active_scaling().autofit));
    let before = asked(&h).len();
    cx.simulate_resize(gpui::size(px(1500.), px(1000.)));
    for _ in 0..5 {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(asked(&h).len(), before, "not asked while off");

    click(cx, "menu-view");
    click(cx, "menu-item-fit-guest-now");
    wait_until(cx, "the guest at the console's size", |cx| {
        let want = console_area(cx);
        console.read_with(cx, |c, _| c.guest_size()) == Some(want)
    });
}

#[gpui::test]
fn stretch_guest_places_the_picture_as_chosen(cx: &mut TestAppContext) {
    // A display that can't change size: the picture is scaled instead.
    let h = fixtures::local_system();
    let (view, cx) = window(h, cx);
    cx.simulate_resize(gpui::size(px(1400.), px(900.)));
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    let area = cx.debug_bounds("console").unwrap();
    let picture = |cx: &mut VisualTestContext| console.read_with(cx, |c, _| c.picture_bounds());
    let close = |a: gpui::Pixels, b: gpui::Pixels| (f32::from(a) - f32::from(b)).abs() <= 1.;

    // Keep Aspect Ratio, the default: one side fills, 4:3 kept, centred.
    let p = picture(cx);
    assert!(close(p.size.height, area.size.height), "{p:?} in {area:?}");
    assert!((f32::from(p.size.width) / f32::from(p.size.height) - 4. / 3.).abs() < 0.01);
    assert!(close(p.center().x, area.center().x));

    // Free Stretch fills the console.
    click(cx, "menu-view");
    click(cx, "menu-item-stretch-guest");
    click(cx, "menu-item-free-stretch");
    assert_eq!(
        view.read_with(cx, |w, _| w.active_scaling().stretch),
        Stretch::Free
    );
    let p = picture(cx);
    assert!(close(p.size.width, area.size.width) && close(p.size.height, area.size.height));

    // Off: the guest's own pixels, centred.
    click(cx, "menu-view");
    click(cx, "menu-item-stretch-guest");
    click(cx, "menu-item-off");
    let scale = cx.update(|window, _| window.scale_factor());
    let p = picture(cx);
    assert!(close(p.size.width * scale, px(1024.)), "{p:?}");
    assert!(close(p.size.height * scale, px(768.)), "{p:?}");
    assert!(close(p.center().x, area.center().x) && close(p.center().y, area.center().y));
}

#[gpui::test]
fn sharp_pixels_scale_by_whole_numbers_without_blending(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h, cx);
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert_eq!(console.read_with(cx, |c, _| c.pixel_repeat()), Some((1, 1)));
    // This display can't take a size, so only the picture can scale.
    let autofit = view.read_with(cx, |w, cx| {
        w.menus(cx)
            .into_iter()
            .find(|m| m.title == "View")
            .and_then(|m| m.items.into_iter().find(|i| i.label == "Autofit Guest"))
            .expect("Autofit Guest")
    });
    assert!(
        !autofit.enabled,
        "greyed out for a display that can't resize"
    );

    click(cx, "menu-view");
    click(cx, "menu-item-sharp-pixels");
    assert!(view.read_with(cx, |w, _| w.active_scaling().sharp));
    // A window big enough for the 1024x768 guest twice over.
    let scale = cx.update(|window, _| window.scale_factor());
    cx.simulate_resize(gpui::size(px(2700. / scale), px(2000. / scale)));
    wait_until(cx, "pixels repeated", |cx| {
        console.read_with(cx, |c, _| c.pixel_repeat()) == Some((2, 2))
    });
    cx.run_until_parked();
    let p = console.read_with(cx, |c, _| c.picture_bounds());
    assert_eq!(
        (
            f32::from(p.size.width) * scale,
            f32::from(p.size.height) * scale
        ),
        (2048., 1536.),
        "exactly twice the guest"
    );
    let x = f32::from(p.origin.x) * scale;
    assert_eq!(x, x.round(), "the corner sits on a whole pixel");

    // Too small for twice: back to one copy.
    cx.simulate_resize(gpui::size(px(1500. / scale), px(1100. / scale)));
    wait_until(cx, "one copy again", |cx| {
        console.read_with(cx, |c, _| c.pixel_repeat()) == Some((1, 1))
    });
}

#[gpui::test]
fn each_vm_keeps_its_own_scaling_between_runs(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("vo-scaling-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = vo_core::prefs::Prefs::at(dir.join("settings"));
    let (view, cx) = window(fixtures::local_system().with_resizable_vnc(), cx);
    view.update(cx, |w, _| w.set_prefs(prefs.clone()));
    open_console(&view, cx);
    click(cx, "menu-view");
    click(cx, "menu-item-sharp-pixels");
    click(cx, "menu-view");
    click(cx, "menu-item-autofit-guest");
    let mine = Scaling {
        autofit: false,
        stretch: Stretch::KeepAspect,
        sharp: true,
    };
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert_eq!(console.read_with(cx, |c, _| c.scaling()), mine);

    let saved =
        vo_core::scaling::PerVm::decode(&prefs.get(vo_core::scaling::PREF).expect("remembered"));
    assert_eq!(saved.get("", "win11-dev"), mine);
    assert_eq!(
        saved.get("", "arch-gpu"),
        Scaling::default(),
        "only this VM"
    );

    // The next start reads them back, and the VM's console opens with them.
    let mut other = vo_core::scaling::PerVm::default();
    let free = Scaling {
        stretch: Stretch::Free,
        ..Scaling::default()
    };
    other.set("", "win11-dev", free);
    prefs.set(vo_core::scaling::PREF, &other.encode());
    view.update(cx, |w, cx| {
        w.set_prefs(prefs.clone());
        w.close_tab(0, cx);
    });
    cx.run_until_parked();
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert_eq!(console.read_with(cx, |c, _| c.scaling()), free);
    let _ = std::fs::remove_dir_all(&dir);
}
