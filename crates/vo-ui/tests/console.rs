//! The console in a running VM's tab, end to end: a real host worker on the
//! fake hypervisor, whose VMs serve a fake VNC desktop.

use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_core::library::{HostKind, HostNode};
use vo_libvirt::{FakeHypervisor, Hypervisor};
use vo_model::PowerState;
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::main_window::{MainWindow, Power};
use vo_ui::{fixtures, theme::UI_FONT};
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
    view: &Entity<MainWindow>,
    cx: &mut VisualTestContext,
    what: &str,
    f: impl Fn(&MainWindow, &gpui::App) -> bool,
) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if view.read_with(cx, |w, cx| f(w, cx)) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_input(h: &FakeHypervisor, vm: &str, want: impl Fn(&[Input]) -> bool) {
    let start = Instant::now();
    while !want(&h.console_input(vm)) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "guest got {:?}",
            h.console_input(vm)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens win11-dev (running) and waits for its console to show a picture.
fn open_console(view: &Entity<MainWindow>, cx: &mut VisualTestContext) {
    wait_until(view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(view, cx, "console picture", |w, cx| {
        w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
}

fn key(down: bool, keysym: u32) -> Input {
    Input::Key { down, keysym }
}

#[gpui::test]
fn a_running_vm_opens_on_its_console(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert_eq!(
        console.read_with(cx, |c, _| c.guest_size()),
        Some((1024, 768))
    );
    assert!(
        cx.debug_bounds("console").is_some(),
        "console drawn in the tab"
    );
    assert!(
        cx.debug_bounds("summary-primary").is_none(),
        "instead of Summary"
    );
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some("Click in the console, type, or press Ctrl+G to send input to the VM".into())
    );
}

#[gpui::test]
fn ctrl_g_grabs_then_every_key_goes_to_the_guest_until_ctrl_alt(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);

    // Not grabbed: typing is the app's, not the guest's.
    cx.simulate_keystrokes("a");
    cx.simulate_keystrokes("ctrl-g");
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some(
            "Keyboard goes to the VM. Press Ctrl+Alt or click outside the VM to take it back"
                .into()
        )
    );

    cx.simulate_keystrokes("h shift-i enter");
    wait_for_input(&h, "win11-dev", |got| {
        got.iter()
            .filter(|i| matches!(i, Input::Key { down: true, .. }))
            .count()
            >= 4
    });
    let got = h.console_input("win11-dev");
    let downs: Vec<u32> = got
        .iter()
        .filter_map(|i| match i {
            Input::Key { down: true, keysym } => Some(*keysym),
            _ => None,
        })
        .collect();
    assert_eq!(downs, [0x68, 0xffe1, 0x49, 0xff0d], "h, Shift, I, Enter");

    // App shortcuts go to the guest while grabbed: Ctrl+W must not close the tab.
    cx.simulate_keystrokes("ctrl-w");
    assert_eq!(
        view.read_with(cx, |w, _| w.tab_titles().join(",")),
        "Home,win11-dev"
    );
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(true, 0x77)));
    assert!(
        h.console_input("win11-dev").contains(&key(true, 0xffe3)),
        "Ctrl went down"
    );

    // Ctrl+Alt releases, and lets go of what the guest saw held.
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    wait_for_input(&h, "win11-dev", |got| {
        got.last() == Some(&key(false, 0xffe3))
    });
    cx.simulate_modifiers_change(Modifiers::none());

    // Shortcuts are the app's again.
    cx.simulate_keystrokes("ctrl-w");
    assert_eq!(view.read_with(cx, |w, _| w.tab_titles().join(",")), "Home");
}

#[gpui::test]
fn the_release_keys_set_in_preferences_take_input_back(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    let mut keys = vo_core::hotkeys::Hotkeys::default();
    keys.release.shift = true;
    keys.set(vo_core::hotkeys::Hotkey::GrabInput, Some("ctrl-shift-g"));
    cx.update(|_, cx| vo_ui::hotkeys::set(keys, cx));
    open_console(&view, cx);
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some("Click in the console, type, or press Ctrl+Shift+G to send input to the VM".into())
    );
    cx.simulate_keystrokes("ctrl-g");
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(
        !console.read_with(cx, |c, _| c.grabbed()),
        "Ctrl+G is no longer it"
    );
    cx.simulate_keystrokes("ctrl-shift-g");
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some(
            "Keyboard goes to the VM. Press Ctrl+Alt+Shift or click outside the VM to take it back"
                .into()
        )
    );
    // Ctrl+Alt is the guest's now.
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(true, 0xffe9)));
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        shift: true,
        ..Default::default()
    });
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    cx.simulate_modifiers_change(Modifiers::none());
}

#[gpui::test]
fn clicking_in_the_console_grabs_and_clicks_in_the_guest(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    wait_for_input(&h, "win11-dev", |got| {
        got.iter()
            .any(|i| matches!(i, Input::Pointer { buttons: 1, .. }))
            && matches!(got.last(), Some(Input::Pointer { buttons: 0, .. }))
    });
    // The middle of the console is the middle of the guest's screen.
    let Some(Input::Pointer { x, y, .. }) = h.console_input("win11-dev").last().cloned() else {
        unreachable!()
    };
    assert!(
        (500..=524).contains(&x) && (372..=396).contains(&y),
        "({x}, {y})"
    );
}

#[gpui::test]
fn the_console_takes_nothing_until_a_click_captures_it(cx: &mut TestAppContext) {
    // Will: "it auto captures relative mouse input, no bueno. if i put my
    // mouse inside the console area it says ctrl+alt to release but
    // immediately its forwarding inside like its a touchscreen". As in
    // VMware: pointing sends nothing, a click captures mouse and keyboard,
    // Ctrl+Alt lets go.
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    let captures = watch_pointer_capture(cx);
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        !console.read_with(cx, |c, _| c.grabbed()),
        "pointing isn't a click"
    );
    assert!(
        !h.console_input("win11-dev")
            .iter()
            .any(|i| matches!(i, Input::Pointer { .. })),
        "the guest sees nothing of the pointer"
    );
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some("Click in the console, type, or press Ctrl+G to send input to the VM".into())
    );
    // Typing with the pointer elsewhere isn't the guest's either. (Typing
    // over the console grabs: `typing_with_the_pointer_over_the_console_
    // sends_the_keys_to_the_vm`.)
    let toolbar = cx.debug_bounds("tool-power-on").unwrap();
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.simulate_keystrokes("a");
    std::thread::sleep(Duration::from_millis(50));
    assert!(!h.console_input("win11-dev").contains(&key(true, 0x61)));
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());

    cx.simulate_click(b.center(), Modifiers::none());
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    // Will: "usb tablet is capturing my mouse". An absolute pointer
    // (VNC, a SPICE tablet) is never held: it follows the hand anyway.
    assert!(
        captures.borrow().is_empty(),
        "an absolute pointer isn't held in the console"
    );
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some(
            "Keyboard goes to the VM. Press Ctrl+Alt or click outside the VM to take it back"
                .into()
        )
    );
    // The pointer stays an arrow, not a crosshair (Will: "it shows a
    // crosshair when I'm clicking the VM despite abs positioning").
    assert_eq!(
        console.read_with(cx, |c, _| c.pointer_cursor()),
        gpui::CursorStyle::Arrow
    );
    wait_for_input(&h, "win11-dev", |got| {
        got.iter()
            .any(|i| matches!(i, Input::Pointer { buttons: 1, .. }))
    });
    // Typing doesn't let go: keys and the frames they cause leave the
    // console grabbed.
    for _ in 0..5 {
        cx.simulate_keystrokes("shift-\\ b enter backspace");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
        assert!(console.read_with(cx, |c, _| c.grabbed()), "still grabbed");
    }
    // Moving over the console moves the guest's pointer.
    let inside = b.center() + gpui::point(px(40.), px(30.));
    cx.simulate_mouse_move(inside, None, Modifiers::none());
    cx.run_until_parked();
    wait_for_input(&h, "win11-dev", |got| {
        got.iter()
            .any(|i| matches!(i, Input::Pointer { buttons: 0, x, y } if (*x, *y) != (512, 384)))
    });
    // Leaving the console: the pointer is the app's again and the guest
    // hears nothing of it, but the keyboard stays with the guest (Will:
    // "keyboard shouldnt lose focus as soon as i move my mouse outside").
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert!(
        console.read_with(cx, |c, _| c.grabbed()),
        "leaving the console keeps the keyboard"
    );
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        !h.console_input("win11-dev")
            .iter()
            .any(|i| matches!(i, Input::Pointer { y: 0, .. })),
        "nothing sent from outside the console"
    );

    // Ctrl+Alt lets go.
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    cx.simulate_modifiers_change(Modifiers::none());
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    assert!(captures.borrow().is_empty(), "never held");
    std::thread::sleep(Duration::from_millis(50));
    let before = h.console_input("win11-dev").len();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        h.console_input("win11-dev").len(),
        before,
        "nothing after release"
    );
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.simulate_keystrokes("ctrl-w");
    assert_eq!(view.read_with(cx, |w, _| w.tab_titles().join(",")), "Home");
}

#[gpui::test]
fn the_keyboard_stays_with_the_vm_when_the_pointer_leaves(cx: &mut TestAppContext) {
    // Will: "i click inside the vm. i start typing. as soon as i move my
    // mouse outside the screen, it removes keyboard focus YEESH". After a
    // click the keyboard stays with the guest wherever the pointer goes,
    // until the release keys, a click elsewhere in the app, or another
    // window coming to the front. The pointer itself is free and the guest
    // hears nothing of it outside the console.
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    cx.update(|window, _| window.activate_window());
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    let hint = |cx: &mut VisualTestContext| view.read_with(cx, |w, cx| w.console_hint(cx));
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(
        hint(cx).as_deref(),
        Some("Keyboard goes to the VM. Press Ctrl+Alt or click outside the VM to take it back")
    );

    // Out of the console, over the toolbar, and out of the window.
    let toolbar = cx.debug_bounds("tool-power-on").unwrap();
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.run_until_parked();
    let outside = gpui::point(px(-40.), px(-40.));
    cx.simulate_mouse_move(outside, None, Modifiers::none());
    cx.run_until_parked();
    assert!(
        console.read_with(cx, |c, _| c.grabbed()),
        "the pointer leaving doesn't take the keyboard back"
    );
    std::thread::sleep(Duration::from_millis(50));
    let pointers = |h: &FakeHypervisor| {
        h.console_input("win11-dev")
            .iter()
            .filter(|i| matches!(i, Input::Pointer { .. }))
            .count()
    };
    let before = pointers(&h);
    cx.simulate_keystrokes("h i");
    wait_for_input(&h, "win11-dev", |got| {
        got.contains(&key(true, 0x68)) && got.contains(&key(true, 0x69))
    });
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        pointers(&h),
        before,
        "nothing sent from outside the console"
    );
    assert!(console.read_with(cx, |c, _| c.grabbed()));

    // Coming back over the console moves the guest's pointer again, with
    // no click needed.
    cx.simulate_mouse_move(
        b.center() + gpui::point(px(30.), px(20.)),
        None,
        Modifiers::none(),
    );
    cx.run_until_parked();
    wait_for_input(&h, "win11-dev", |got| {
        got.iter()
            .filter(|i| matches!(i, Input::Pointer { .. }))
            .count()
            > before
    });

    // The release keys take it back.
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    cx.simulate_modifiers_change(Modifiers::none());
    assert!(!console.read_with(cx, |c, _| c.grabbed()));

    // So does a click elsewhere in the app.
    cx.simulate_click(b.center(), Modifiers::none());
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    let row = cx.debug_bounds("library-vm-win11-dev").unwrap();
    cx.simulate_click(row.center(), Modifiers::none());
    assert!(!console.read_with(cx, |c, _| c.grabbed()));

    // And another window coming to the front.
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    cx.run_until_parked();
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(
        !console.read_with(cx, |c, _| c.grabbed()),
        "switching to another window takes the keyboard back"
    );
    assert_eq!(
        hint(cx).as_deref(),
        Some("Click in the console, type, or press Ctrl+G to send input to the VM")
    );
    std::thread::sleep(Duration::from_millis(50));
    let after = h.console_input("win11-dev").len();
    cx.update(|window, _| window.activate_window());
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.simulate_keystrokes("x");
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        h.console_input("win11-dev").len(),
        after,
        "coming back to the window needs a click (or typing over the console) again"
    );
}

#[gpui::test]
fn leaving_the_console_lets_go_when_preferences_say_so(cx: &mut TestAppContext) {
    // VMware's "Ungrab when cursor leaves window", off unless asked for.
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    assert!(
        !view.read_with(cx, |w, _| w.release_on_leave()),
        "off by default"
    );
    view.update(cx, |w, cx| w.set_release_on_leave(true, cx));
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some(
            "Keyboard goes to the VM. Move the pointer out or press Ctrl+Alt to take it back"
                .into()
        )
    );
    // A drag that strays outside keeps going.
    let toolbar = cx.debug_bounds("tool-power-on").unwrap();
    cx.simulate_mouse_down(b.center(), gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        toolbar.center(),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(console.read_with(cx, |c, _| c.grabbed()), "mid-drag");
    cx.simulate_mouse_up(toolbar.center(), gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert!(
        !console.read_with(cx, |c, _| c.grabbed()),
        "leaving lets go when asked to"
    );
}

/// Will: "When I type into the VM while my mouse is over it, it should take
/// focus". VMware's "Grab keyboard and mouse input on key press": with the
/// pointer over the VM's display, the first key pressed grabs, and that key
/// reaches the guest, with the modifiers it was pressed with.
#[gpui::test]
fn typing_with_the_pointer_over_the_console_sends_the_keys_to_the_vm(cx: &mut TestAppContext) {
    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, ModifiersChangedEvent};
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    cx.update(|window, _| window.activate_window());
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    let keys = |h: &FakeHypervisor| -> Vec<(bool, u32)> {
        h.console_input("win11-dev")
            .into_iter()
            .filter_map(|i| match i {
                Input::Key { down, keysym } => Some((down, keysym)),
                _ => None,
            })
            .collect()
    };

    // Typing with the pointer elsewhere is the app's, as before.
    let toolbar = cx.debug_bounds("tool-power-on").unwrap();
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.simulate_keystrokes("a");
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    assert!(keys(&h).is_empty(), "nothing typed from the toolbar");

    // Pointing alone takes nothing.
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some("Click in the console, type, or press Ctrl+G to send input to the VM".into())
    );

    // Shift+1 as a real Linux keyboard sends it: Shift first, on its own,
    // then `!` without Shift. Shift alone grabs nothing; the `!` grabs and
    // reaches the guest with Shift held.
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    cx.simulate_event(ModifiersChangedEvent {
        modifiers: shift,
        capslock: Default::default(),
    });
    cx.run_until_parked();
    assert!(
        !console.read_with(cx, |c, _| c.grabbed()),
        "a modifier alone doesn't grab"
    );
    let bang = Keystroke {
        modifiers: Modifiers::none(),
        key: "!".into(),
        key_char: Some("!".into()),
    };
    cx.simulate_event(KeyDownEvent {
        keystroke: bang.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    assert!(
        console.read_with(cx, |c, _| c.grabbed()),
        "a key pressed over the console grabs"
    );
    cx.simulate_event(KeyUpEvent { keystroke: bang });
    cx.simulate_event(ModifiersChangedEvent {
        modifiers: Modifiers::none(),
        capslock: Default::default(),
    });
    cx.run_until_parked();
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(false, 0xffe1)));
    assert_eq!(
        keys(&h),
        [(true, 0xffe1), (true, 0x21), (false, 0x21), (false, 0xffe1)],
        "Shift down, !, ! up, Shift up: the first key isn't lost"
    );
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some(
            "Keyboard goes to the VM. Press Ctrl+Alt or click outside the VM to take it back"
                .into()
        )
    );

    // The release keys let go, and holding or letting go of them over the
    // console doesn't grab again.
    let ctrl_alt = Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    };
    cx.simulate_modifiers_change(ctrl_alt);
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: ctrl_alt,
            key: "alt".into(),
            key_char: None,
        },
        is_held: true,
        prefer_character_input: false,
    });
    cx.simulate_modifiers_change(Modifiers::none());
    cx.run_until_parked();
    assert!(
        !console.read_with(cx, |c, _| c.grabbed()),
        "the release keys don't grab again"
    );

    // App shortcuts go to the VM too, as VMware sends accelerator keys to
    // the VM: Ctrl+W doesn't close the tab.
    let before = keys(&h).len();
    cx.simulate_keystrokes("ctrl-w");
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(
        view.read_with(cx, |w, _| w.tab_titles().join(",")),
        "Home,win11-dev"
    );
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(true, 0x77)));
    assert_eq!(
        keys(&h)[before..][..2],
        [(true, 0xffe3), (true, 0x77)],
        "Ctrl, then W"
    );
}

/// The grab shortcut itself grabs without typing a G, and Full Screen
/// (a console shortcut) still works over an ungrabbed console.
#[gpui::test]
fn the_grab_shortcut_over_the_console_grabs_without_typing_it(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_keystrokes("ctrl-g");
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    cx.simulate_keystrokes("x");
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(true, 0x78)));
    assert!(
        !h.console_input("win11-dev").contains(&key(true, 0x67)),
        "no G typed"
    );
}

/// A dialog over the console keeps its keys: typing in the command palette
/// with the pointer where the console is behind it doesn't grab.
#[gpui::test]
fn typing_in_a_dialog_over_the_console_stays_in_the_dialog(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.update(|window, cx| view.update(cx, |w, cx| w.open_palette(window, cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("p o w");
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    assert!(
        !h.console_input("win11-dev")
            .iter()
            .any(|i| matches!(i, Input::Key { .. })),
        "the guest got none of it"
    );
}

#[gpui::test]
fn powering_off_returns_the_tab_to_summary_and_power_on_reconnects(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    view.update(cx, |w, cx| w.power(Power::Off, cx));
    wait_until(&view, cx, "console closed", |w, _| {
        w.active_console().is_none()
    });
    wait_until(&view, cx, "off", |w, _| {
        w.hosts()[0]
            .vms
            .iter()
            .any(|v| v.name == "win11-dev" && v.state == PowerState::ShutOff)
    });
    assert!(cx.debug_bounds("summary-primary").is_some());
    assert_eq!(
        view.read_with(cx, |w, _| w.notice().map(str::to_owned)),
        None
    );
    assert!(
        view.read_with(cx, |w, _| !w.has_screenshot(0, "win11-dev")),
        "no stale screenshot of a powered-off VM"
    );

    view.update(cx, |w, cx| w.power(Power::On, cx));
    wait_until(&view, cx, "console back", |w, cx| {
        w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
}

#[gpui::test]
fn toolbar_switches_between_console_and_summary(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let summary = cx.debug_bounds("tool-summary").expect("Summary button");
    cx.simulate_click(summary.center(), Modifiers::none());
    assert!(cx.debug_bounds("summary-primary").is_some());
    let console = cx.debug_bounds("tool-console").expect("Console button");
    cx.simulate_click(console.center(), Modifiers::none());
    assert!(cx.debug_bounds("console").is_some());
    // Summary's "Open console" link goes back too.
    view.update(cx, |w, cx| w.show_summary(cx));
    cx.run_until_parked();
    let link = cx.debug_bounds("summary-primary").unwrap();
    cx.simulate_click(link.center(), Modifiers::none());
    assert!(cx.debug_bounds("console").is_some());
}

/// Double-clicking the live screen on Summary opens the console; a single
/// click doesn't.
#[gpui::test]
fn double_clicking_the_summary_screen_opens_the_console(cx: &mut TestAppContext) {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent};
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    view.update(cx, |w, cx| w.show_summary(cx));
    cx.run_until_parked();
    let at = cx
        .debug_bounds("summary-screen")
        .expect("the screen on Summary")
        .center();
    let click = |cx: &mut VisualTestContext, click_count: usize| {
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
        });
        cx.run_until_parked();
    };
    click(cx, 1);
    assert!(
        cx.debug_bounds("console").is_none(),
        "one click stays on Summary"
    );
    click(cx, 2);
    assert!(cx.debug_bounds("console").is_some());
}

#[gpui::test]
fn ctrl_alt_del_reaches_the_guest_from_the_toolbar_and_ctrl_alt_insert(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let cad = [
        key(true, 0xffe3),
        key(true, 0xffe9),
        key(true, 0xffff),
        key(false, 0xffff),
        key(false, 0xffe9),
        key(false, 0xffe3),
    ];
    let b = cx
        .debug_bounds("tool-ctrl-alt-del")
        .expect("button while a console shows");
    cx.simulate_click(b.center(), Modifiers::none());
    wait_for_input(&h, "win11-dev", |got| got == cad);
    cx.simulate_keystrokes("ctrl-alt-insert");
    wait_for_input(&h, "win11-dev", |got| got.len() == 12 && got[6..] == cad);
}

#[gpui::test]
fn vm_send_key_opens_beside_the_item_and_sends_ctrl_alt_f3(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        let b = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} not drawn"));
        cx.simulate_click(b.center(), Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "menu-vm");
    assert!(cx.debug_bounds("menu-item-ctrl-alt-f3").is_none());
    let parent = cx.debug_bounds("menu-item-send-key").expect("Send Key");
    // Pointing at it opens the submenu beside it.
    cx.simulate_mouse_move(parent.center(), None, Modifiers::none());
    cx.run_until_parked();
    let f3 = cx
        .debug_bounds("menu-item-ctrl-alt-f3")
        .expect("submenu open");
    assert!(
        f3.left() >= parent.right() - px(8.),
        "{f3:?} beside {parent:?}"
    );
    // Moving on to another item closes it.
    let settings = cx.debug_bounds("menu-item-settings").unwrap();
    cx.simulate_mouse_move(settings.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("menu-item-ctrl-alt-f3").is_none());
    // Clicking the item opens it too; then pick F3.
    click(cx, "menu-item-send-key");
    click(cx, "menu-item-ctrl-alt-f3");
    assert!(
        view.read_with(cx, |w, _| w.open_menu().is_none()),
        "menu closed"
    );
    wait_for_input(&h, "win11-dev", |got| {
        got == [
            key(true, 0xffe3),
            key(true, 0xffe9),
            key(true, 0xffc0),
            key(false, 0xffc0),
            key(false, 0xffe9),
            key(false, 0xffe3),
        ]
    });
}

#[gpui::test]
fn a_powered_off_vm_has_no_console_or_toggle(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "xml", |w, _| w.summary_loaded());
    assert!(view.read_with(cx, |w, _| w.active_console().is_none()));
    assert!(cx.debug_bounds("tool-console").is_none());
    assert!(cx.debug_bounds("tool-summary").is_none());
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

/// The running Windows VM's console showing the fake desktop.
#[test]
fn main_window_console() {
    let mut s = snap();
    let h = fixtures::local_system();
    let image = s.render_view(size(px(1280.), px(800.)), move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        w.open_vm("win11-dev", fixtures::WIN11_XML, cx);
        let stream = h.open_graphics("win11-dev").unwrap();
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
    });
    assert_snapshot!("main_window_console", image);
}

#[gpui::test]
fn going_to_a_snapshot_reconnects_the_console(cx: &mut TestAppContext) {
    let mut h = fixtures::local_system();
    h.create_snapshot("win11-dev", "Clean install", "").unwrap();
    cx.update(vo_ui::init_components);
    let (view, cx) = window(h, cx);
    open_console(&view, cx);
    let first = view
        .read_with(cx, |w, _| w.active_console())
        .unwrap()
        .entity_id();
    view.update_in(cx, |w, window, cx| w.open_snapshots(false, window, cx));
    wait_until(&view, cx, "the tree", |w, cx| {
        w.snapshot_manager()
            .is_some_and(|m| m.read(cx).tree().is_some())
    });
    let m = view.read_with(cx, |w, _| w.snapshot_manager()).unwrap();
    m.update(cx, |m, cx| {
        m.select(Some("Clean install".into()), cx);
        m.ask_revert(cx);
        m.confirm(cx);
    });
    wait_until(&view, cx, "a fresh console", |w, cx| {
        w.active_console()
            .is_some_and(|c| c.entity_id() != first && c.read(cx).has_picture())
    });
    assert_eq!(
        view.read_with(cx, |w, _| w.notice().map(str::to_owned)),
        None
    );
}

#[gpui::test]
fn tab_goes_to_the_guest_not_to_focus_navigation(cx: &mut TestAppContext) {
    // The app's text inputs bind Tab to move focus; the console must win.
    cx.update(vo_ui::init_components);
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_keystrokes("tab shift-tab");
    wait_for_input(&h, "win11-dev", |got| {
        got.iter()
            .filter(|i| {
                matches!(
                    i,
                    Input::Key {
                        down: true,
                        keysym: 0xff09
                    }
                )
            })
            .count()
            >= 2
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(
        console.read_with(cx, |c, _| c.grabbed()),
        "focus stayed put"
    );
}

#[gpui::test]
fn text_copied_in_a_spice_guest_lands_on_the_host_clipboard(cx: &mut TestAppContext) {
    // arch-gpu has a SPICE display; its guest runs spice-vdagent.
    let h = fixtures::local_system()
        .with_domain(fixtures::ARCH_GPU_XML, PowerState::Running)
        .with_guest_clipboard("copied in arch");
    let (view, cx) = window(h, cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "the guest's clipboard", |_, cx| {
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref() == Some("copied in arch")
    });
}

#[gpui::test]
fn full_screen_shows_just_the_console_until_ctrl_alt_enter(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    let b = cx.debug_bounds("tool-fullscreen").expect("toolbar button");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.full_screen()));
    assert!(cx.debug_bounds("console").is_some());
    for chrome in ["menu-file", "tool-fullscreen", "tab-home"] {
        assert!(cx.debug_bounds(chrome).is_none(), "{chrome} hidden");
    }
    cx.simulate_keystrokes("ctrl-alt-enter");
    cx.run_until_parked();
    assert!(!view.read_with(cx, |w, _| w.full_screen()));
    assert!(cx.debug_bounds("menu-file").is_some());
}

#[gpui::test]
fn leaving_the_console_leaves_full_screen(cx: &mut TestAppContext) {
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    view.update_in(cx, |w, window, cx| w.toggle_full_screen(window, cx));
    view.update(cx, |w, cx| w.select_tab(None, cx));
    cx.run_until_parked();
    assert!(!view.read_with(cx, |w, _| w.full_screen()));
}

#[gpui::test]
fn a_relative_mouse_is_captured_by_a_click_and_moves_by_what_the_hand_moves(
    cx: &mut TestAppContext,
) {
    // A SPICE guest with no tablet or agent only takes mouse movements.
    // Pointing still sends nothing; a click locks the host pointer and the
    // guest gets the motion, also where the platform reports it itself
    // (a locked pointer on Wayland never moves).
    let h = fixtures::local_system()
        .with_domain(fixtures::ARCH_GPU_XML, PowerState::Running)
        .with_server_mouse_only();
    let (view, cx) = window(h.clone(), cx);
    let captures = watch_pointer_capture(cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "console picture", |w, cx| {
        w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    let moved = |h: &FakeHypervisor| {
        h.spice_input("arch-gpu")
            .iter()
            .filter(|i| matches!(i, vo_spice::fake::Input::Motion { .. }))
            .count()
    };
    assert_eq!(moved(&h), 0, "pointing moves nothing in the guest");

    cx.simulate_click(b.center(), Modifiers::none());
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(
        captures.borrow().as_slice(),
        [(true, true, true)],
        "locked, relative, host pointer hidden (the guest draws its own)"
    );
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)),
        Some("Mouse and keyboard go to the VM. Press Ctrl+Alt to take them back".into()),
        "the pointer is held, so the hint says so"
    );
    cx.simulate_keystrokes("a b c");
    cx.run_until_parked();
    assert!(console.read_with(cx, |c, _| c.grabbed()), "typing keeps it");

    // Motion the platform reports for the locked pointer reaches the guest.
    cx.update(|_, _| PENDING_MOTION.with(|m| m.set((12.0, -7.0))));
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        let got = h.spice_input("arch-gpu");
        let (dx, dy) = got.iter().fold((0, 0), |(x, y), i| match i {
            vo_spice::fake::Input::Motion { dx, dy } => (x + dx, y + dy),
            _ => (x, y),
        });
        if (dx, dy) != (0, 0) {
            // In guest pixels: the console shows the guest scaled.
            let (gw, gh) = console.read_with(cx, |c, _| c.guest_size()).unwrap();
            let shown = (f32::from(b.size.width) / f32::from(gw))
                .min(f32::from(b.size.height) / f32::from(gh));
            let scale = 1.0 / shown;
            let want = ((12.0 * scale).round() as i32, (-7.0 * scale).round() as i32);
            assert!(
                (dx - want.0).abs() <= 1 && (dy - want.1).abs() <= 1,
                "{dx},{dy} vs {want:?}"
            );
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "no motion: {got:?}"
        );
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(10));
    }

    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    cx.simulate_modifiers_change(Modifiers::none());
    assert!(!console.read_with(cx, |c, _| c.grabbed()), "given back");
    assert_eq!(
        captures.borrow().last(),
        Some(&(false, true, true)),
        "shown again"
    );
}

#[gpui::test]
fn the_guest_resizes_to_fit_the_console(cx: &mut TestAppContext) {
    // virt-viewer's auto resize (Will: "VMs not auto resizing with spice
    // vdagent"): with the agent, the guest is asked for a screen the size
    // of the console, in device pixels, and asked again when it changes.
    let h = fixtures::local_system()
        .with_domain(fixtures::ARCH_GPU_XML, PowerState::Running)
        .with_guest_clipboard("x");
    let (view, cx) = window(h.clone(), cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    let asked = |h: &vo_libvirt::FakeHypervisor| {
        h.spice_input("arch-gpu")
            .iter()
            .rev()
            .find_map(|i| match i {
                vo_spice::fake::Input::AgentMonitors(m) => Some(m[0]),
                _ => None,
            })
    };
    let fits = |cx: &mut VisualTestContext, h: &vo_libvirt::FakeHypervisor| {
        let Some(b) = cx.debug_bounds("console") else {
            return false;
        };
        let scale = cx.update(|window, _| window.scale_factor());
        let want = (
            (f32::from(b.size.width) * scale) as u32,
            (f32::from(b.size.height) * scale) as u32,
        );
        asked(h).map(|(w, h, _, _)| (w, h)) == Some(want)
    };
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !fits(cx, &h) {
        assert!(std::time::Instant::now() < end, "asked {:?}", asked(&h));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // A bigger window: asked again.
    cx.simulate_resize(gpui::size(gpui::px(1500.), gpui::px(1000.)));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !fits(cx, &h) {
        assert!(std::time::Instant::now() < end, "asked {:?}", asked(&h));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// What a real keyboard sends for Shift+A, in the order Linux desktops
/// deliver it: Shift's modifier change first, then the key with its
/// shifted character, then the releases (Shift first, as people do).
#[gpui::test]
fn shift_typed_on_a_real_keyboard_reaches_the_guest(cx: &mut TestAppContext) {
    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, ModifiersChangedEvent};
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    cx.simulate_keystrokes("ctrl-g");
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    let a = Keystroke {
        modifiers: shift,
        key: "a".into(),
        key_char: Some("A".into()),
    };
    cx.simulate_event(ModifiersChangedEvent {
        modifiers: shift,
        capslock: Default::default(),
    });
    cx.simulate_event(KeyDownEvent {
        keystroke: a.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(ModifiersChangedEvent {
        modifiers: Modifiers::none(),
        capslock: Default::default(),
    });
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::none(),
            ..a
        },
    });
    cx.run_until_parked();
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(false, 0x41)));
    let keys: Vec<(bool, u32)> = h
        .console_input("win11-dev")
        .into_iter()
        .filter_map(|i| match i {
            Input::Key { down, keysym } => Some((down, keysym)),
            _ => None,
        })
        .filter(|(_, k)| *k != 0x67 && *k != 0xffe3) // the Ctrl+G grab
        .collect();
    assert_eq!(
        keys,
        [(true, 0xffe1), (true, 0x41), (false, 0xffe1), (false, 0x41)],
        "Shift down, A, Shift up, A up"
    );
}

/// GPUI on Linux reports Shift+1 as the key `!` *without* Shift (it keeps
/// Shift only for letters). Shift is still held, and the guest, which
/// gets scancodes, needs it to type `!` (Will: "symbols don't work: \,
/// `, 1-0, -=").
#[gpui::test]
fn shifted_symbols_keep_shift_held_in_the_guest(cx: &mut TestAppContext) {
    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, ModifiersChangedEvent};
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    cx.simulate_keystrokes("ctrl-g");
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    cx.simulate_event(ModifiersChangedEvent {
        modifiers: shift,
        capslock: Default::default(),
    });
    for (name, sym) in [("!", 0x21), ("|", 0x7c), ("~", 0x7e), ("+", 0x2b)] {
        // As gpui_platform_linux builds it: shifted key, no Shift.
        let k = Keystroke {
            modifiers: Modifiers::none(),
            key: name.into(),
            key_char: Some(name.into()),
        };
        cx.simulate_event(KeyDownEvent {
            keystroke: k.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke: k });
        cx.run_until_parked();
        wait_for_input(&h, "win11-dev", |got| got.contains(&key(false, sym)));
    }
    cx.simulate_event(ModifiersChangedEvent {
        modifiers: Modifiers::none(),
        capslock: Default::default(),
    });
    cx.run_until_parked();
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(false, 0xffe1)));
    let keys: Vec<(bool, u32)> = h
        .console_input("win11-dev")
        .into_iter()
        .filter_map(|i| match i {
            Input::Key { down, keysym } => Some((down, keysym)),
            _ => None,
        })
        .filter(|(_, k)| *k != 0x67 && *k != 0xffe3)
        .collect();
    assert_eq!(
        keys,
        [
            (true, 0xffe1),
            (true, 0x21),
            (false, 0x21),
            (true, 0x7c),
            (false, 0x7c),
            (true, 0x7e),
            (false, 0x7e),
            (true, 0x2b),
            (false, 0x2b),
            (false, 0xffe1),
        ],
        "Shift stays down through every symbol"
    );
}

/// Typing fast, Shift often comes up before the key it shifted. GPUI on
/// Linux names the key by what it types at that moment, so `!` goes down
/// and `1` comes up; `[` goes up after `{`. The guest still gets every key
/// released (Will: "sometimes keys get stuck in engaged mode").
#[gpui::test]
fn a_key_released_after_shift_is_released_in_the_guest(cx: &mut TestAppContext) {
    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, ModifiersChangedEvent};
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    cx.simulate_keystrokes("ctrl-g");
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    let named = |name: &str| Keystroke {
        modifiers: Modifiers::none(),
        key: name.into(),
        key_char: Some(name.into()),
    };
    for (down, up) in [("!", "1"), ("{", "[")] {
        cx.simulate_event(ModifiersChangedEvent {
            modifiers: shift,
            capslock: Default::default(),
        });
        cx.simulate_event(KeyDownEvent {
            keystroke: named(down),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(ModifiersChangedEvent {
            modifiers: Modifiers::none(),
            capslock: Default::default(),
        });
        cx.simulate_event(KeyUpEvent {
            keystroke: named(up),
        });
    }
    // `1` held, Shift pressed: the repeats come as `!`, the release as `1`.
    cx.simulate_event(KeyDownEvent {
        keystroke: named("1"),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(ModifiersChangedEvent {
        modifiers: shift,
        capslock: Default::default(),
    });
    cx.simulate_event(KeyDownEvent {
        keystroke: named("!"),
        is_held: true,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent {
        keystroke: named("1"),
    });
    cx.simulate_event(ModifiersChangedEvent {
        modifiers: Modifiers::none(),
        capslock: Default::default(),
    });
    cx.run_until_parked();
    let want = [
        (true, 0xffe1),
        (true, 0x21),
        (false, 0xffe1),
        (false, 0x21),
        (true, 0xffe1),
        (true, 0x7b),
        (false, 0xffe1),
        (false, 0x7b),
        (true, 0x31),
        (true, 0xffe1),
        (false, 0x31),
        (true, 0x21),
        (false, 0x21),
        (false, 0xffe1),
    ];
    let keys = |got: &[Input]| -> Vec<(bool, u32)> {
        got.iter()
            .filter_map(|i| match i {
                Input::Key { down, keysym } => Some((*down, *keysym)),
                _ => None,
            })
            .filter(|(_, k)| *k != 0x67 && *k != 0xffe3) // the Ctrl+G grab
            .collect()
    };
    wait_for_input(&h, "win11-dev", |got| keys(got).len() >= want.len());
    assert_eq!(
        keys(&h.console_input("win11-dev")),
        want,
        "every key that went down came up"
    );
}

/// Keeps the clock moving (typing is paced) until the guest has `want`.
fn wait_for_typing(cx: &mut VisualTestContext, h: &FakeHypervisor, want: &[(bool, u32)]) {
    let start = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        let got: Vec<(bool, u32)> = h
            .console_input("win11-dev")
            .into_iter()
            .filter_map(|i| match i {
                Input::Key { down, keysym } => Some((down, keysym)),
                _ => None,
            })
            .collect();
        if got == want {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "guest got {got:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn pasted_text_is_typed_into_the_guest(cx: &mut TestAppContext) {
    // Will: "i should be able to paste misc text (some menu item to send
    // text, allow me to paste, and type it all in 4 me)".
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("Hi |x\n".into()));
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        cx.run_until_parked();
        let b = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} not drawn"));
        cx.simulate_click(b.center(), Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "menu-vm");
    click(cx, "menu-item-type-text");
    // What's on the clipboard is already in the box.
    let dialog = view
        .read_with(cx, |w, _| w.type_text_dialog())
        .expect("Type Text dialog open");
    assert_eq!(dialog.read_with(cx, |d, _| d.text().to_owned()), "Hi |x\n");
    // Cancel types nothing.
    click(cx, "type-text-cancel");
    assert!(view.read_with(cx, |w, _| w.type_text_dialog().is_none()));
    // It can be edited before it's typed.
    click(cx, "menu-vm");
    click(cx, "menu-item-type-text");
    click(cx, "type-text-input");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input("A!");
    cx.run_until_parked();
    click(cx, "type-text-confirm");
    assert!(view.read_with(cx, |w, _| w.type_text_dialog().is_none()));
    const SHIFT: u32 = 0xffe1;
    wait_for_typing(
        cx,
        &h,
        &[
            (true, SHIFT),
            (true, 'A' as u32),
            (false, 'A' as u32),
            (false, SHIFT),
            (true, SHIFT),
            (true, '!' as u32),
            (false, '!' as u32),
            (false, SHIFT),
        ],
    );
}

#[gpui::test]
fn a_long_paste_is_typed_in_full_and_in_order(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let text = "sudo dnf install -y spice-vdagent && echo \"done: $((6*7))\"\n".repeat(4);
    view.update_in(cx, |w, window, cx| w.open_type_text(window, cx));
    let dialog = view.read_with(cx, |w, _| w.type_text_dialog()).unwrap();
    dialog.update_in(cx, |d, window, cx| d.set_text(&text, window, cx));
    cx.run_until_parked();
    let b = cx.debug_bounds("type-text-confirm").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    let mut want = Vec::new();
    for key in vo_vnc::keysym::text_keys(&text) {
        if key.shift {
            want.push((true, 0xffe1));
        }
        want.extend([(true, key.keysym), (false, key.keysym)]);
        if key.shift {
            want.push((false, 0xffe1));
        }
    }
    wait_for_typing(cx, &h, &want);
}

#[test]
fn type_text_dialog() {
    let mut s = snap();
    let image = s.render_view(size(px(520.), px(340.)), |window, cx| {
        vo_ui::init_components(cx);
        let mut d = vo_ui::vm_dialogs::TypeTextDialog::new("win11-dev", "", window, cx);
        d.set_text(
            "sudo dnf install -y spice-vdagent\nsudo systemctl enable --now spice-vdagentd\n",
            window,
            cx,
        );
        d
    });
    assert_snapshot!("type_text_dialog", image);
}

#[gpui::test]
fn a_small_change_in_the_guest_uploads_only_what_changed(cx: &mut TestAppContext) {
    // Will: the console "feels a touch sluggish, feels very cpu". A key's
    // echo shouldn't copy and upload the whole screen.
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    // The first picture is the whole 1024x768 screen: 8x6 tiles.
    wait_until(&view, cx, "the whole first picture", |_, cx| {
        console.read(cx).tiles_uploaded() >= 48
    });
    let before = console.read_with(cx, |c, _| c.tiles_uploaded());
    assert_eq!(before, 48, "the first picture is uploaded once");
    // A key press makes the fake desktop draw one small block.
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_keystrokes("a");
    wait_until(&view, cx, "the echo", |_, cx| {
        console.read(cx).tiles_uploaded() > before
    });
    let echo = console.read_with(cx, |c, _| c.tiles_uploaded()) - before;
    assert!(echo <= 4, "{echo} tiles uploaded for one character");
}

/// Will asked about OpenGL scanout. A VM made elsewhere with SPICE OpenGL
/// hands its screen over as GPU buffers and the console stays black; the
/// console says so and switches it to off-screen 3D, which it can show.
#[gpui::test]
fn a_spice_opengl_vm_is_offered_off_screen_3d_the_console_can_show(cx: &mut TestAppContext) {
    // On a remote host: GPU buffers can't cross the network, so the
    // console has nothing to show.
    let mut h = vo_libvirt::FakeHypervisor::new("qemu+ssh://box/system")
        .with_domain(fixtures::WIN11_XML, PowerState::Running);
    let gl_xml = fixtures::WIN11_XML.replace(
        "</devices>",
        "<graphics type='spice'><listen type='none'/><gl enable='yes'/></graphics>\n\
         <video><model type='virtio'><acceleration accel3d='yes'/></model></video>\n</devices>",
    );
    h.define_xml(&gl_xml).unwrap();
    let (view, cx) = window(h.clone(), cx);
    wait_until(&view, cx, "domains and resources", |w, _| {
        !w.hosts()[0].vms.is_empty() && w.host_is_remote(0)
    });
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(&view, cx, "the console and its config", |w, _| {
        w.active_console().is_some() && w.active_config().is_some()
    });
    assert!(cx.debug_bounds("console-spice-gl").is_some());
    let switch = cx.debug_bounds("console-spice-gl-switch").expect("switch");
    cx.simulate_click(switch.center(), Modifiers::none());
    // It takes effect at the next power on; until then, the note says so.
    wait_until(&view, cx, "the new config", |w, _| {
        w.active_config()
            .is_some_and(|d| !d.spice_gl() && d.displays().iter().any(|k| k == "egl-headless"))
    });
    assert!(cx.debug_bounds("console-spice-gl-switch").is_none());
    assert!(cx.debug_bounds("console-spice-gl").is_some());
}

/// On this computer the console shows SPICE OpenGL frames itself, so
/// there's nothing to warn about.
#[gpui::test]
fn a_spice_opengl_vm_on_this_computer_opens_on_its_console_with_no_note(cx: &mut TestAppContext) {
    let mut h = fixtures::local_system();
    let gl_xml = fixtures::WIN11_XML.replace(
        "</devices>",
        "<graphics type='spice'><listen type='none'/><gl enable='yes'/></graphics>\n\
         <video><model type='virtio'><acceleration accel3d='yes'/></model></video>\n</devices>",
    );
    h.define_xml(&gl_xml).unwrap();
    let (view, cx) = window(h.clone(), cx);
    wait_until(&view, cx, "domains and resources", |w, _| {
        !w.hosts()[0].vms.is_empty() && w.host_resources_known(0)
    });
    view.update(cx, |w, cx| w.request_open(0, "win11-dev", cx));
    wait_until(&view, cx, "the console and its config", |w, _| {
        w.active_console().is_some() && w.active_config().is_some_and(|d| d.spice_gl())
    });
    assert!(cx.debug_bounds("console-spice-gl").is_none());
}

#[test]
fn main_window_console_spice_gl_note() {
    let mut s = snap();
    let h = fixtures::local_system();
    let gl_xml = fixtures::WIN11_XML.replace(
        "</devices>",
        "<graphics type='spice'><listen type='none'/><gl enable='yes'/></graphics>\n</devices>",
    );
    let image = s.render_view(size(px(1280.), px(800.)), move |_, cx| {
        let mut w = MainWindow::new(fixtures::demo_hosts(), cx);
        // A remote host's: its GPU buffers can't reach the console.
        w.apply(
            0,
            vo_core::host::HostEvent::Resources(vo_core::host::HostResources {
                remote: true,
                ..Default::default()
            }),
            cx,
        );
        w.open_vm("win11-dev", &gl_xml, cx);
        let stream = h.open_graphics("win11-dev").unwrap();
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
    });
    assert_snapshot!("main_window_console_spice_gl_note", image);
}

/// Counts the host keyboard grabs that are held, in place of the desktop's.
fn watch_host_keys(cx: &mut VisualTestContext) -> std::rc::Rc<std::cell::Cell<i32>> {
    struct Held(std::rc::Rc<std::cell::Cell<i32>>);
    impl Drop for Held {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }
    let held = std::rc::Rc::new(std::cell::Cell::new(0));
    let h = held.clone();
    // The window is in front, as it is when Will clicks in it.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.update(|_, cx| {
        vo_ui::host_keys::set_grabber(cx, move |_| {
            h.set(h.get() + 1);
            Some(vo_ui::host_keys::HostKeysGrab::new(Held(h.clone())))
        })
    });
    held
}

#[gpui::test]
fn the_desktops_shortcuts_go_to_the_guest_while_the_console_has_the_grab(cx: &mut TestAppContext) {
    // Will: "when we are inside the console we should optionally
    // (preference) suppress input into the host so that i dont open the
    // start menu or w/e".
    let (view, cx) = window(fixtures::local_system(), cx);
    let held = watch_host_keys(cx);
    open_console(&view, cx);
    assert!(view.read_with(cx, |w, _| w.system_keys()), "on by default");
    assert_eq!(held.get(), 0, "not before the console has the grab");

    cx.simulate_keystrokes("ctrl-g");
    assert_eq!(held.get(), 1, "Super and Alt+Tab are the guest's");

    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    cx.simulate_modifiers_change(Modifiers::none());
    assert_eq!(held.get(), 0, "Ctrl+Alt gives them back to the desktop");

    // Another window coming to the front gives them back too.
    cx.simulate_keystrokes("ctrl-g");
    assert_eq!(held.get(), 1);
    cx.deactivate_window();
    cx.run_until_parked();
    assert_eq!(
        held.get(),
        0,
        "the desktop's again once the window is behind"
    );
}

#[gpui::test]
fn the_status_bar_says_only_what_the_vm_really_has_of_a_tablet_console(cx: &mut TestAppContext) {
    // Will: "the wording on 'Ctrl+alt to release input' is still a bit
    // silly. it thinks its capturing but its clearly not captured?" With
    // a tablet the pointer moves freely, so the hint speaks of the
    // keyboard alone, says when Super and Alt+Tab go to the VM, and how
    // to get them back.
    let (view, cx) = window(fixtures::local_system(), cx);
    let captures = watch_pointer_capture(cx);
    let held = watch_host_keys(cx);
    open_console(&view, cx);
    let hint = |cx: &mut VisualTestContext| view.read_with(cx, |w, cx| w.console_hint(cx));
    assert_eq!(
        hint(cx).as_deref(),
        Some("Click in the console, type, or press Ctrl+G to send input to the VM")
    );

    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    assert!(captures.borrow().is_empty(), "the pointer is free");
    assert_eq!(held.get(), 1);
    let said = hint(cx).unwrap();
    assert_eq!(
        said,
        "Keyboard goes to the VM, Super and Alt+Tab included. Press Ctrl+Alt or click \
         outside the VM to take it back"
    );
    assert!(!said.contains("mouse") && !said.contains("input"), "{said}");
    let shown = cx
        .debug_bounds("status-console-hint")
        .expect("the hint in the status bar");
    assert!(shown.size.width > px(0.));

    // Leaving Super and Alt+Tab with the desktop says so at once.
    view.update(cx, |w, cx| w.toggle_system_keys(cx));
    cx.run_until_parked();
    assert_eq!(held.get(), 0);
    assert_eq!(
        hint(cx).as_deref(),
        Some("Keyboard goes to the VM. Press Ctrl+Alt or click outside the VM to take it back")
    );
    view.update(cx, |w, cx| w.toggle_system_keys(cx));
    cx.run_until_parked();
    assert_eq!(held.get(), 1);
    assert!(hint(cx).unwrap().contains("Super and Alt+Tab included"));

    // Another window in front gets them back, with the keyboard, and the
    // hint stops claiming them.
    cx.deactivate_window();
    cx.run_until_parked();
    assert_eq!(held.get(), 0);
    assert_eq!(
        hint(cx).as_deref(),
        Some("Click in the console, type, or press Ctrl+G to send input to the VM")
    );
}

#[gpui::test]
fn a_held_mouse_is_named_in_the_status_bar_with_the_way_out(cx: &mut TestAppContext) {
    // VMware: "To release input, press Ctrl+Alt." Only a relative mouse
    // is held in the console, so only then does the hint name the mouse.
    let h = fixtures::local_system()
        .with_domain(fixtures::ARCH_GPU_XML, PowerState::Running)
        .with_server_mouse_only();
    let (view, cx) = window(h, cx);
    let captures = watch_pointer_capture(cx);
    let held = watch_host_keys(cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "console picture", |w, cx| {
        w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    assert_eq!(captures.borrow().len(), 1, "held");
    assert_eq!(held.get(), 1);
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)).as_deref(),
        Some(
            "Mouse and keyboard go to the VM, Super and Alt+Tab included. Press Ctrl+Alt to \
             take them back"
        )
    );
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    cx.simulate_modifiers_change(Modifiers::none());
    assert_eq!(
        view.read_with(cx, |w, cx| w.console_hint(cx)).as_deref(),
        Some("Click in the console, type, or press Ctrl+G to send input to the VM")
    );
}

#[gpui::test]
fn system_keys_can_be_left_with_the_desktop_and_that_is_remembered(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("vo-system-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prefs = vo_core::prefs::Prefs::at(dir.join("settings"));
    let (view, cx) = window(fixtures::local_system(), cx);
    view.update(cx, |w, _| w.set_prefs(prefs.clone()));
    let held = watch_host_keys(cx);
    open_console(&view, cx);

    view.update(cx, |w, cx| w.toggle_system_keys(cx));
    assert!(!view.read_with(cx, |w, _| w.system_keys()));
    assert_eq!(prefs.get("system_keys").as_deref(), Some("false"));
    cx.simulate_keystrokes("ctrl-g");
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(held.get(), 0, "the desktop keeps its shortcuts");

    // Turning it back on takes them at once, without grabbing again.
    view.update(cx, |w, cx| w.toggle_system_keys(cx));
    cx.run_until_parked();
    assert_eq!(held.get(), 1);
    assert_eq!(prefs.get("system_keys").as_deref(), Some("true"));

    // The next start reads the choice back.
    prefs.set("system_keys", "false");
    view.update(cx, |w, _| w.set_prefs(prefs.clone()));
    assert!(!view.read_with(cx, |w, _| w.system_keys()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_vm_with_clipboard_sharing_off_keeps_its_clipboard_to_itself(cx: &mut TestAppContext) {
    let xml = fixtures::ARCH_GPU_XML.replace(
        "<graphics type='spice' autoport='yes'/>",
        "<graphics type='spice' autoport='yes'><clipboard copypaste='no'/></graphics>",
    );
    assert_ne!(xml, fixtures::ARCH_GPU_XML);
    let h = fixtures::local_system()
        .with_domain(&xml, PowerState::Running)
        .with_guest_clipboard("copied in arch");
    let (view, cx) = window(h, cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("on the host".into()));
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "the console", |w, _| {
        w.active_console().is_some()
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    wait_until(&view, cx, "the guest's screen", |_, cx| {
        console.read(cx).guest_size().is_some()
    });
    assert!(!console.read_with(cx, |c, _| c.clipboard_shared()));
    let end = Instant::now() + Duration::from_millis(1000);
    while Instant::now() < end {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("on the host"),
        "the guest's clipboard stayed in the guest"
    );
}

#[gpui::test]
fn switching_clipboard_sharing_off_in_settings_stops_it_at_once(cx: &mut TestAppContext) {
    let h = fixtures::local_system()
        .with_domain(fixtures::ARCH_GPU_XML, PowerState::Running)
        .with_guest_clipboard("copied in arch");
    let (view, cx) = window(h, cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "the guest's clipboard", |_, cx| {
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref() == Some("copied in arch")
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(console.read_with(cx, |c, _| c.clipboard_shared()));

    view.update(cx, |w, cx| w.open_settings(cx));
    let dialog = view.read_with(cx, |w, _| w.settings_dialog()).unwrap();
    dialog.update(cx, |d, cx| {
        d.show(vo_ui::settings::SettingsPage::Integration, cx)
    });
    cx.run_until_parked();
    let b = cx
        .debug_bounds("settings-clipboard")
        .expect("the clipboard row");
    cx.simulate_click(b.center(), Modifiers::none());
    dialog.update(cx, |d, cx| d.ok(cx));
    wait_until(&view, cx, "sharing to stop", |_, cx| {
        !console.read(cx).clipboard_shared()
    });
    // It is what the host now has for the VM, not only the console's say.
    assert!(view.read_with(cx, |w, _| !w.active_config().unwrap().clipboard_shared()));
}

thread_local! {
    /// Motion the fake platform reports for a locked pointer, once.
    static PENDING_MOTION: std::cell::Cell<(f64, f64)> = const { std::cell::Cell::new((0.0, 0.0)) };
}

/// Each pointer capture as (held, relative, host pointer hidden): `held`
/// is `true` when taken and `false` when let go.
type CaptureLog = std::rc::Rc<std::cell::RefCell<Vec<(bool, bool, bool)>>>;

/// Records each pointer capture in place of the desktop's.
fn watch_pointer_capture(cx: &mut VisualTestContext) -> CaptureLog {
    struct Held(CaptureLog, bool, bool);
    impl vo_ui::host_keys::PointerCapture for Held {
        fn take_motion(&mut self) -> Option<(f64, f64)> {
            Some(PENDING_MOTION.with(|m| m.replace((0.0, 0.0))))
        }
        fn reports_motion(&self) -> bool {
            self.1
        }
    }
    impl Drop for Held {
        fn drop(&mut self) {
            self.0.borrow_mut().push((false, self.1, self.2));
        }
    }
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let l = log.clone();
    cx.update(|window, cx| {
        window.activate_window();
        vo_ui::host_keys::set_pointer_capturer(cx, move |_, hold| {
            l.borrow_mut().push((true, hold.relative, hold.hide_cursor));
            Some(Box::new(Held(l.clone(), hold.relative, hold.hide_cursor))
                as Box<dyn vo_ui::host_keys::PointerCapture>)
        })
    });
    cx.run_until_parked();
    log
}

/// The console reaches the window's right and bottom edges, so a pointer
/// leaving it there leaves the window without moving over anything else of
/// it: the window only hears that the pointer left. That lets a tablet go
/// too. Found by the real X11 session test (`virt-oxide/tests/session.rs`):
/// the keyboard stayed with the guest after the pointer left.
#[gpui::test]
fn leaving_the_window_from_the_console_lets_go_only_when_preferences_say_so(
    cx: &mut TestAppContext,
) {
    // Leaving the window is leaving the console too: it keeps the grab
    // unless Preferences say leaving lets go (Will's choice), and then
    // it lets go as leaving the console inside the window does.
    let h = fixtures::local_system()
        .with_domain(fixtures::ARCH_GPU_XML, PowerState::Running)
        .with_guest_cursor();
    let (view, cx) = window(h.clone(), cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "console picture", |w, cx| {
        w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    wait_until(&view, cx, "the guest's cursor shape", |_, cx| {
        console.read(cx).shows_guest_cursor()
    });
    let b = cx.debug_bounds("console").unwrap();
    // The last move the window heard was over the guest's picture (a
    // quick hand, or a picture that fills the console to the edge).
    let edge = gpui::point(b.center().x + px(40.), b.center().y);
    let leave = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_click(b.center(), Modifiers::none());
        assert!(console.read_with(cx, |c, _| c.grabbed()));
        cx.simulate_mouse_move(edge, None, Modifiers::none());
        cx.run_until_parked();
        assert!(console.read_with(cx, |c, _| c.grabbed()), "still inside");
        cx.simulate_event(gpui::MouseExitEvent {
            position: edge,
            pressed_button: None,
            modifiers: Modifiers::none(),
        });
        cx.run_until_parked();
        console.read_with(cx, |c, _| c.grabbed())
    };
    assert!(leave(cx), "by default the keyboard stays with the VM");
    view.update(cx, |w, cx| w.set_release_on_leave(true, cx));
    console.update(cx, |c, cx| c.release(cx));
    assert!(!leave(cx), "with Preferences saying so, leaving lets go");
}

#[gpui::test]
fn a_usb_tablet_never_traps_the_host_pointer(cx: &mut TestAppContext) {
    // Will: "seems like fucking usb tablet is capturing my fucking mouse".
    // A SPICE guest with a USB tablet takes absolute positions, so a click
    // gives it the keyboard and pointer without holding the host pointer:
    // it moves the guest's while over the console, leaves freely, and
    // leaving lets go. The host pointer is never hidden for it.
    let h = fixtures::local_system()
        .with_domain(fixtures::ARCH_GPU_XML, PowerState::Running)
        .with_guest_cursor();
    let (view, cx) = window(h.clone(), cx);
    let captures = watch_pointer_capture(cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "console picture", |w, cx| {
        w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    wait_until(&view, cx, "the guest's cursor shape", |_, cx| {
        console.read(cx).shows_guest_cursor()
    });
    let positions = |h: &FakeHypervisor| {
        h.spice_input("arch-gpu")
            .iter()
            .filter(|i| matches!(i, vo_spice::fake::Input::Position { .. }))
            .count()
    };
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(positions(&h), 0, "pointing alone sends nothing");

    cx.simulate_click(b.center(), Modifiers::none());
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert!(captures.borrow().is_empty(), "the host pointer is not held");
    let start = Instant::now();
    while positions(&h) == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the click didn't arrive"
        );
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }

    // The pointer leaves freely; the guest hears nothing of it outside,
    // and the keyboard stays with the guest.
    let toolbar = cx.debug_bounds("tool-power-on").unwrap();
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    let after = positions(&h);
    cx.simulate_mouse_move(
        toolbar.center() + gpui::point(px(5.), px(0.)),
        None,
        Modifiers::none(),
    );
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(positions(&h), after, "nothing sent from outside");
    assert!(
        console.read_with(cx, |c, _| c.grabbed()),
        "leaving keeps the keyboard"
    );
    assert!(captures.borrow().is_empty());
    // Once Ctrl+Alt lets go, coming back needs a click again.
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    cx.simulate_modifiers_change(Modifiers::none());
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(positions(&h), after, "coming back needs a click again");
    assert!(captures.borrow().is_empty());
}

/// Counts how often the host pointer is hidden right now: +1 while a hide
/// is held, back down when it is let go.
fn watch_pointer_hiding(cx: &mut VisualTestContext) -> std::rc::Rc<std::cell::Cell<i32>> {
    struct Hidden(std::rc::Rc<std::cell::Cell<i32>>);
    impl vo_ui::host_keys::HiddenPointer for Hidden {}
    impl Drop for Hidden {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }
    let n = std::rc::Rc::new(std::cell::Cell::new(0));
    let m = n.clone();
    cx.update(|window, cx| {
        window.activate_window();
        vo_ui::host_keys::set_pointer_hider(cx, move |_| {
            m.set(m.get() + 1);
            Some(Box::new(Hidden(m.clone())) as Box<dyn vo_ui::host_keys::HiddenPointer>)
        })
    });
    cx.run_until_parked();
    n
}

/// Will: "can we also have an option to suppress host cursor icon when
/// sending usb touchscreen position? like i can see both haiku and my
/// hosts". With Preferences > Input's option on, a grabbed tablet console
/// hides the host pointer while it is over the picture, so only the
/// guest's shows. It is never held: leaving shows it again, as do the
/// release keys, a click elsewhere and switching windows.
#[gpui::test]
fn with_the_option_on_a_tablet_console_hides_the_host_pointer_while_over_it(
    cx: &mut TestAppContext,
) {
    let h = fixtures::local_system()
        .with_domain(fixtures::ARCH_GPU_XML, PowerState::Running)
        .with_guest_cursor();
    let (view, cx) = window(h.clone(), cx);
    let captures = watch_pointer_capture(cx);
    let hidden = watch_pointer_hiding(cx);
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "console picture", |w, cx| {
        w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    wait_until(&view, cx, "the guest's cursor shape", |_, cx| {
        console.read(cx).shows_guest_cursor()
    });
    let b = cx.debug_bounds("console").unwrap();
    let toolbar = cx.debug_bounds("tool-power-on").unwrap();

    // Off unless asked for: today's behaviour.
    assert!(!view.read_with(cx, |w, _| w.hide_host_pointer()));
    cx.simulate_click(b.center(), Modifiers::none());
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(hidden.get(), 0, "off by default");
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    cx.simulate_modifiers_change(Modifiers::none());

    view.update(cx, |w, cx| w.set_hide_host_pointer(true, cx));
    // Pointing alone hides nothing: the console doesn't have input.
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(hidden.get(), 0);
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(hidden.get(), 1, "hidden over a grabbed tablet console");
    assert!(console.read_with(cx, |c, _| c.hides_host_pointer()));

    // Out of the console it shows, and comes back hidden over it.
    cx.simulate_mouse_move(toolbar.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(hidden.get(), 0, "shown outside the console");
    assert!(console.read_with(cx, |c, _| c.grabbed()), "keyboard kept");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(hidden.get(), 1);

    // The release keys show it.
    cx.simulate_modifiers_change(Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    });
    cx.simulate_modifiers_change(Modifiers::none());
    cx.run_until_parked();
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(hidden.get(), 0, "Ctrl+Alt shows it");

    // So does a click elsewhere in the app.
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(hidden.get(), 1);
    let row = cx.debug_bounds("library-vm-arch-gpu").unwrap();
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(hidden.get(), 0, "a click elsewhere shows it");

    // And another window coming to the front.
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    cx.run_until_parked();
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(hidden.get(), 1);
    cx.deactivate_window();
    cx.run_until_parked();
    assert_eq!(hidden.get(), 0, "switching windows shows it");

    assert!(
        captures.borrow().is_empty(),
        "the host pointer is never held for a tablet"
    );
}

/// Hiding the host pointer when the guest's cursor isn't in the picture
/// would leave no pointer at all, so the option waits for it.
#[gpui::test]
fn the_option_doesnt_hide_the_pointer_for_a_console_without_a_tablet_cursor(
    cx: &mut TestAppContext,
) {
    // A SPICE tablet guest that hasn't sent its cursor shape.
    let h = fixtures::local_system().with_domain(fixtures::ARCH_GPU_XML, PowerState::Running);
    let (view, cx) = window(h.clone(), cx);
    let hidden = watch_pointer_hiding(cx);
    view.update(cx, |w, cx| w.set_hide_host_pointer(true, cx));
    wait_until(&view, cx, "domains", |w, _| !w.hosts()[0].vms.is_empty());
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "console picture", |w, cx| {
        w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(!console.read_with(cx, |c, _| c.shows_guest_cursor()));
    let b = cx.debug_bounds("console").unwrap();
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    assert_eq!(hidden.get(), 0, "no guest cursor to show instead");
}

/// Esc closes menus and dialogs (`tests/escape.rs`), but while the console
/// has the keyboard it is the guest's.
#[gpui::test]
fn esc_goes_to_a_grabbed_console_not_to_a_menu(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    cx.simulate_keystrokes("ctrl-g");
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(console.read_with(cx, |c, _| c.grabbed()));
    view.update(cx, |w, cx| {
        w.open_tab_menu(0, gpui::point(px(10.), px(10.)), cx)
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.tab_menu_open()), "menu open");
    assert!(console.read_with(cx, |c, _| c.grabbed()), "still grabbed");
    cx.simulate_keystrokes("escape");
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(true, 0xff1b)));
    assert!(view.read_with(cx, |w, _| w.tab_menu_open()), "menu stays");
    assert!(console.read_with(cx, |c, _| c.grabbed()));
}

/// With a menu open, Esc over a console that hasn't the keyboard closes
/// the menu; it doesn't grab the console and type Esc into the guest.
#[gpui::test]
fn esc_over_an_ungrabbed_console_closes_an_open_menu(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    let at = cx.debug_bounds("console").expect("console drawn").center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    view.update(cx, |w, cx| {
        w.open_tab_menu(0, gpui::point(px(10.), px(10.)), cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!view.read_with(cx, |w, _| w.tab_menu_open()), "menu closed");
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(!console.read_with(cx, |c, _| c.grabbed()));
    std::thread::sleep(Duration::from_millis(50));
    assert!(!h.console_input("win11-dev").contains(&key(true, 0xff1b)));
    // With the menu gone, typing over the console is the guest's again.
    cx.simulate_keystrokes("escape");
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(true, 0xff1b)));
}

/// win11-dev and arch-gpu both running, each open on its console, with
/// arch-gpu's tab showing.
fn two_consoles(
    h: FakeHypervisor,
    cx: &mut TestAppContext,
) -> (Entity<MainWindow>, &mut VisualTestContext) {
    let (view, cx) = window(h, cx);
    open_console(&view, cx);
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "arch-gpu's console", |w, cx| {
        w.active_tab() == Some(1) && w.active_console().is_some_and(|c| c.read(cx).has_picture())
    });
    (view, cx)
}

#[gpui::test]
fn ctrl_tab_goes_round_the_tabs_but_reaches_a_grabbed_guest(cx: &mut TestAppContext) {
    let h = fixtures::local_system().with_domain(fixtures::ARCH_GPU_XML, PowerState::Running);
    let (view, cx) = two_consoles(h.clone(), cx);
    let active = |view: &Entity<MainWindow>, cx: &mut VisualTestContext| {
        view.read_with(cx, |w, _| w.active_tab())
    };
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(active(&view, cx), None, "after the last tab is Home");
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(active(&view, cx), Some(0));
    cx.simulate_keystrokes("ctrl-shift-tab");
    assert_eq!(active(&view, cx), None);
    cx.simulate_keystrokes("ctrl-shift-tab");
    assert_eq!(active(&view, cx), Some(1));

    // Grabbed, Ctrl+Tab is the guest's (switching windows in it).
    cx.simulate_keystrokes("ctrl-shift-tab");
    assert_eq!(active(&view, cx), Some(0), "win11-dev, with a VNC display");
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(active(&view, cx), Some(0), "the tab stayed");
    wait_for_input(&h, "win11-dev", |got| got.contains(&key(true, 0xff09)));
}

#[gpui::test]
fn ctrl_alt_arrows_switch_powered_on_vms_in_full_screen(cx: &mut TestAppContext) {
    let h = fixtures::local_system().with_domain(fixtures::ARCH_GPU_XML, PowerState::Running);
    let (view, cx) = two_consoles(h, cx);
    let active = |view: &Entity<MainWindow>, cx: &mut VisualTestContext| {
        view.read_with(cx, |w, _| w.active_tab())
    };
    // Not full screen: nothing happens, as in VMware.
    cx.simulate_keystrokes("ctrl-alt-right");
    assert_eq!(active(&view, cx), Some(1));

    cx.simulate_keystrokes("ctrl-alt-enter");
    assert!(view.read_with(cx, |w, _| w.full_screen()));
    cx.simulate_keystrokes("ctrl-alt-right");
    assert_eq!(active(&view, cx), Some(0), "round to the first");
    assert!(
        view.read_with(cx, |w, _| w.full_screen()),
        "still full screen"
    );
    cx.simulate_keystrokes("ctrl-alt-left");
    assert_eq!(active(&view, cx), Some(1));

    // The grabbed guest being left lets go of the keyboard.
    cx.simulate_keystrokes("ctrl-g");
    let arch = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(arch.read_with(cx, |c, _| c.grabbed()));
    cx.simulate_keystrokes("ctrl-alt-right");
    assert_eq!(active(&view, cx), Some(0));
    assert!(!arch.read_with(cx, |c, _| c.grabbed()));
    assert!(view.read_with(cx, |w, _| w.full_screen()));

    // With the pointer over the console (where it is in full screen),
    // pressing them again switches instead of grabbing and typing them.
    let b = cx.debug_bounds("console").expect("console drawn");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-alt-right");
    assert_eq!(active(&view, cx), Some(1));
    cx.simulate_keystrokes("ctrl-alt-left");
    assert_eq!(active(&view, cx), Some(0));
    let win = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(!win.read_with(cx, |c, _| c.grabbed()), "nothing grabbed");
    assert!(!arch.read_with(cx, |c, _| c.grabbed()), "nothing grabbed");
}

#[gpui::test]
fn ctrl_alt_arrows_skip_a_vm_that_is_off(cx: &mut TestAppContext) {
    // arch-gpu is off: its tab shows Summary, so there's nowhere to go.
    let (view, cx) = window(fixtures::local_system(), cx);
    open_console(&view, cx);
    view.update(cx, |w, cx| w.request_open(0, "arch-gpu", cx));
    wait_until(&view, cx, "arch-gpu's tab", |w, _| {
        w.active_tab() == Some(1)
    });
    view.update(cx, |w, cx| w.select_tab(Some(0), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-alt-enter");
    assert!(view.read_with(cx, |w, _| w.full_screen()));
    cx.simulate_keystrokes("ctrl-alt-right ctrl-alt-left");
    assert_eq!(view.read_with(cx, |w, _| w.active_tab()), Some(0));
    assert!(view.read_with(cx, |w, _| w.full_screen()));
}

/// Tab moves between a dialog's controls (`tests/tab_keys.rs`), but while
/// the console has the keyboard it is the guest's.
#[gpui::test]
fn tab_goes_to_a_grabbed_console(cx: &mut TestAppContext) {
    let h = fixtures::local_system();
    let (view, cx) = window(h.clone(), cx);
    open_console(&view, cx);
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_keystrokes("tab shift-tab");
    wait_for_input(&h, "win11-dev", |got| {
        got.iter().filter(|i| **i == key(true, 0xff09)).count() == 2
    });
    let console = view.read_with(cx, |w, _| w.active_console()).unwrap();
    assert!(console.read_with(cx, |c, _| c.grabbed()));
}
