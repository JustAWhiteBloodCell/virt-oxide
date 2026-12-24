//! A VM console: the host worker opens the VM's display, and a console
//! thread speaks VNC to it while the UI takes frames and sends input.

use std::sync::mpsc;
use std::time::Duration;

use vo_core::console::{Console, ConsoleEvent};
use vo_core::host::{HostCommand, HostEvent, HostWorker};
use vo_libvirt::{FakeHypervisor, Hypervisor};
use vo_model::PowerState;
use vo_vnc::fake::Input;

const WIN11_UEFI: &str = include_str!("../../vo-model/tests/fixtures/win11-uefi.xml");
const ARCH_BIOS: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");
const WAIT: Duration = Duration::from_secs(5);

fn fake() -> FakeHypervisor {
    FakeHypervisor::new("qemu:///system")
        .with_domain(WIN11_UEFI, PowerState::Running)
        .with_domain(ARCH_BIOS, PowerState::ShutOff)
}

/// Asks a worker on `h` for `name`'s display and returns what it answered.
fn open(h: &FakeHypervisor, name: &str) -> HostEvent {
    let (tx, rx) = mpsc::channel();
    let h = h.clone();
    let w = HostWorker::spawn(
        move || Ok(Box::new(h.clone()) as Box<dyn Hypervisor>),
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    w.send(HostCommand::OpenConsole(name.into()));
    loop {
        let ev = rx.recv_timeout(WAIT).expect("worker answers");
        if matches!(
            ev,
            HostEvent::Console { .. }
                | HostEvent::Failed { .. }
                | HostEvent::NoVncDisplay { .. }
                | HostEvent::NoVideo { .. }
        ) {
            return ev;
        }
    }
}

fn start(h: &FakeHypervisor, name: &str) -> (Console, mpsc::Receiver<ConsoleEvent>) {
    let HostEvent::Console { name: got, socket } = open(h, name) else {
        panic!("no console for {name}");
    };
    assert_eq!(got, name);
    let stream = socket.take().expect("the socket is there to take once");
    assert!(socket.take().is_none());
    let (tx, rx) = mpsc::channel();
    let console = Console::open(stream, move |ev| {
        let _ = tx.send(ev);
    });
    (console, rx)
}

fn next(rx: &mpsc::Receiver<ConsoleEvent>) -> ConsoleEvent {
    rx.recv_timeout(WAIT).expect("console emits an event")
}

#[test]
fn shows_the_running_vms_screen() {
    let h = fake();
    let (console, rx) = start(&h, "win11-dev");
    assert_eq!(
        next(&rx),
        ConsoleEvent::Connected {
            name: "win11-dev".into(),
            width: 1024,
            height: 768,
        }
    );
    assert_eq!(next(&rx), ConsoleEvent::Frame);
    let frame = console.take_frame().expect("a frame is waiting");
    assert_eq!((frame.width, frame.height), (1024, 768));
    assert_eq!(frame.bgra.len(), 1024 * 768 * 4);
    assert_eq!(
        &frame.bgra[..4],
        &[0x5f, 0x3a, 0x1e, 255],
        "fake desktop blue"
    );
    assert!(console.take_frame().is_none(), "nothing new since");
}

#[test]
fn typing_reaches_the_guest_and_its_screen_updates() {
    let h = fake();
    let (console, rx) = start(&h, "win11-dev");
    next(&rx);
    next(&rx);
    let before = console.take_frame().unwrap();

    console.key(true, 0x61);
    console.key(false, 0x61);
    console.pointer(1, 5, 6);
    assert_eq!(next(&rx), ConsoleEvent::Frame);
    let after = console.take_frame().unwrap();
    assert_ne!(before.bgra, after.bgra);

    let want = [
        Input::Key {
            down: true,
            keysym: 0x61,
        },
        Input::Key {
            down: false,
            keysym: 0x61,
        },
        Input::Pointer {
            buttons: 1,
            x: 5,
            y: 6,
        },
    ];
    for _ in 0..200 {
        if h.console_input("win11-dev") == want {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(h.console_input("win11-dev"), want);
}

#[test]
fn closing_ends_the_session_quietly() {
    let h = fake();
    let (console, rx) = start(&h, "win11-dev");
    next(&rx);
    console.close();
    loop {
        match next(&rx) {
            ConsoleEvent::Closed(reason) => {
                assert_eq!(reason, None, "we hung up, so no error to show");
                break;
            }
            ConsoleEvent::Frame => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    // Input after closing is dropped, not a panic.
    console.key(true, 0x61);
}

#[test]
fn a_powered_off_vm_has_no_console() {
    let HostEvent::Failed {
        name,
        action,
        error,
    } = open(&fake(), "arch-gpu")
    else {
        panic!("expected a failure");
    };
    assert_eq!(name, "arch-gpu");
    assert_eq!(action, "open the console of");
    assert!(error.contains("not running"), "{error}");
}

#[test]
fn a_display_that_is_not_vnc_is_reported() {
    let (mine, theirs) = vo_vnc::socket::pair().unwrap();
    std::thread::spawn(move || {
        use std::io::Write;
        let mut s = theirs;
        // What a SPICE server would send first, roughly.
        let _ = s.write_all(b"REDQ\x02\x00\x00\x00\x02\x00\x00\x00");
    });
    let (tx, rx) = mpsc::channel();
    let _console = Console::start(mine, move |ev| {
        let _ = tx.send(ev);
    });
    match next(&rx) {
        ConsoleEvent::Closed(Some(reason)) => assert!(reason.contains("VNC"), "{reason}"),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn powering_off_closes_the_console() {
    let mut h = fake();
    let (_console, rx) = start(&h, "win11-dev");
    next(&rx);
    h.destroy("win11-dev").unwrap();
    loop {
        match next(&rx) {
            ConsoleEvent::Closed(reason) => {
                assert_eq!(reason, None, "a VM going away is not an error");
                break;
            }
            ConsoleEvent::Frame => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn a_spice_vm_gets_a_spice_console() {
    // virt-manager's default on Fedora: SPICE and no VNC.
    let h = fake().with_domain(
        &ARCH_BIOS.replace("<name>arch-gpu</name>", "<name>fedora</name>"),
        PowerState::Running,
    );
    let (console, rx) = start(&h, "fedora");
    assert!(matches!(
        next(&rx),
        ConsoleEvent::Connected {
            width: 1024,
            height: 768,
            ..
        }
    ));
    let end = std::time::Instant::now() + WAIT;
    let frame = loop {
        if let Some(f) = console.take_frame() {
            break f;
        }
        assert!(std::time::Instant::now() < end, "no frame");
        let _ = rx.recv_timeout(Duration::from_millis(50));
    };
    assert_eq!((frame.width, frame.height), (1024, 768));
}

#[test]
fn a_vm_whose_display_we_cant_show_says_so() {
    let h = fake().with_domain(
        &ARCH_BIOS
            .replace("<name>arch-gpu</name>", "<name>gl</name>")
            .replace("type='spice'", "type='egl-headless'"),
        PowerState::Running,
    );
    assert_eq!(
        open(&h, "gl"),
        HostEvent::NoVncDisplay {
            name: "gl".into(),
            kind: "egl-headless".into(),
        }
    );
}

#[test]
fn a_vm_with_no_video_card_has_no_screen_to_open() {
    // The router: SPICE, video model none. SPICE would connect and show
    // nothing; the worker says why instead.
    let h = fake().with_domain(
        include_str!("../../vo-model/tests/fixtures/router-no-video.xml"),
        PowerState::Running,
    );
    assert_eq!(
        open(&h, "router"),
        HostEvent::NoVideo {
            name: "router".into()
        }
    );
}

#[test]
fn a_display_that_never_speaks_vnc_times_out() {
    // SPICE waits for the client to speak first; so would we, forever.
    let (ours, _theirs) = vo_vnc::socket::pair().unwrap();
    let (tx, rx) = mpsc::channel();
    let _console = Console::start_with_timeout(ours, Duration::from_millis(200), move |ev| {
        let _ = tx.send(ev);
    });
    match next(&rx) {
        ConsoleEvent::Closed(Some(reason)) => {
            assert!(reason.contains("didn't answer"), "{reason}");
        }
        other => panic!("expected a timeout, got {other:?}"),
    }
}

#[test]
fn a_spice_console_shares_the_clipboard_both_ways() {
    let mut fake = vo_spice::fake::FakeSpice::new(64, 48);
    fake.agent = true;
    fake.guest_clipboard = Some("from the guest".into());
    let log = fake.input_log();
    let s = fake.serve();
    let sockets = vo_libvirt::SpiceSockets {
        main: s.main,
        display: s.display,
        inputs: s.inputs,
        cursor: s.cursor.expect("cursor channel"),
        playback: s.playback,
        local: true,
        render_node: None,
    };
    let (tx, rx) = mpsc::channel();
    let console = Console::start_spice(sockets, WAIT, move |ev| {
        let _ = tx.send(ev);
    });
    let end = std::time::Instant::now() + WAIT;
    loop {
        let ev = rx.recv_timeout(WAIT).expect("an event");
        if ev == ConsoleEvent::Clipboard("from the guest".into()) {
            break;
        }
        assert!(std::time::Instant::now() < end, "no clipboard");
    }
    console.set_clipboard("from the host");
    let want = vo_spice::fake::Input::AgentClipboard("from the host".into());
    while !log.lock().unwrap().contains(&want) {
        assert!(std::time::Instant::now() < end, "the guest never got it");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `virt-oxide --probe-gl`: on a VM whose SPICE display has OpenGL on, the
/// report shows the VM's settings, the scanout and its buffer.
#[cfg(target_os = "linux")]
#[test]
fn the_gl_probe_reports_a_spice_opengl_vms_scanout() {
    let xml = "<domain type='kvm'><name>gl-vm</name><memory unit='MiB'>512</memory>\
        <devices><graphics type='spice'><listen type='none'/><gl enable='yes'/></graphics>\
        <video><model type='virtio'><acceleration accel3d='yes'/></model></video>\
        </devices></domain>";
    let mut h = vo_libvirt::FakeHypervisor::new("qemu:///system")
        .with_domain(xml, vo_model::PowerState::Running);
    let report = vo_core::gl_probe::run(&mut h, "gl-vm", 1, false).unwrap();
    let text = report.join("\n");
    assert!(text.contains("SPICE OpenGL on, 3D Virgl"), "{text}");
    assert!(
        text.contains("1024x768, stride 4096, format XR24"),
        "{text}"
    );
    assert!(text.contains("GL_DRAW messages: 1"), "{text}");
    assert!(text.to_lowercase().contains("vulkan"), "{text}");
}

#[test]
fn with_clipboard_sharing_off_nothing_crosses_either_way() {
    let mut fake = vo_spice::fake::FakeSpice::new(64, 48);
    fake.agent = true;
    fake.guest_clipboard = Some("secret in the guest".into());
    let log = fake.input_log();
    let s = fake.serve();
    let sockets = vo_libvirt::SpiceSockets {
        main: s.main,
        display: s.display,
        inputs: s.inputs,
        cursor: s.cursor.expect("cursor channel"),
        playback: s.playback,
        local: true,
        render_node: None,
    };
    let (tx, rx) = mpsc::channel();
    let console = Console::start_spice(sockets, WAIT, move |ev| {
        let _ = tx.send(ev);
    });
    console.set_clipboard_shared(false);
    assert!(!console.clipboard_shared());
    // Until the display is up and a moment after, nothing from the guest.
    let end = std::time::Instant::now() + Duration::from_millis(1500);
    while std::time::Instant::now() < end {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) {
            assert!(
                !matches!(ev, ConsoleEvent::Clipboard(_)),
                "the guest's clipboard reached the host: {ev:?}"
            );
        }
    }
    console.set_clipboard("secret on the host");
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|i| matches!(i, vo_spice::fake::Input::AgentClipboard(_))),
        "the host's clipboard reached the guest"
    );
}

/// Will's first probe named only llvmpipe, the last device vulkaninfo
/// lists, though the host has a GPU: every device is reported, each with
/// its own extensions.
#[test]
fn the_gl_probe_reports_every_vulkan_device() {
    let text = "\
==========
VULKANINFO
==========

Device Properties and Extensions:
=================================
GPU0:
VkPhysicalDeviceProperties:
---------------------------
\tapiVersion        = 1.4.311
\tdeviceType        = PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
\tdeviceName        = AMD Radeon RX 7900 XTX (RADV NAVI31)

Device Extensions: count = 3
\tVK_EXT_external_memory_dma_buf   : extension revision 1
\tVK_EXT_image_drm_format_modifier : extension revision 2
\tVK_KHR_swapchain                 : extension revision 70

GPU1:
VkPhysicalDeviceProperties:
---------------------------
\tdeviceType        = PHYSICAL_DEVICE_TYPE_CPU
\tdeviceName        = llvmpipe (LLVM 23.1.5, 256 bits)

Device Extensions: count = 1
\tVK_KHR_swapchain                 : extension revision 70
";
    let d = vo_core::gl_probe::vulkan_devices(text);
    assert_eq!(d.len(), 2, "{d:?}");
    assert_eq!(d[0].name, "AMD Radeon RX 7900 XTX (RADV NAVI31)");
    assert_eq!(d[0].kind, "discrete gpu");
    assert!(d[0].dma_buf && d[0].modifiers);
    assert_eq!(d[1].kind, "cpu");
    assert!(!d[1].dma_buf && !d[1].modifiers);
}
