//! The console in a real desktop session: the real app, on a real X server
//! or Wayland compositor, with real VMs, driven by synthetic input the way
//! a hand drives it. The GPUI tests drive the console through a stand-in
//! platform, which can't show whether the host pointer is really held or
//! really free. This is what caught nothing before Will's mouse got
//! trapped by a USB tablet guest.
//!
//! What it holds the console to is written down in docs/console-input.md
//! (VMware Workstation's behaviour):
//!
//! - A guest with a USB tablet (absolute pointer): a click gives it the
//!   input, the host pointer is never held and leaves freely, and the
//!   keyboard stays with the VM until Ctrl+Alt. Pointing at the console
//!   again grabs nothing; typing there grabs (VMware's grab on key press).
//! - A guest with only a PS/2 mouse (relative pointer): a click locks the
//!   host pointer in the console until Ctrl+Alt, which lets it go.
//! - On Wayland, quitting after that exits cleanly.
//!
//! Runs when `VO_REAL_SESSION` is `x11` (an X server on `DISPLAY`, with a
//! window manager, driven with `xdotool`) or `wayland` (a wlroots
//! compositor such as sway on `WAYLAND_DISPLAY`, driven through a virtual
//! pointer and keyboard of the test's own, the app's protocol traffic read
//! with `WAYLAND_DEBUG`), and `VO_REAL_LIBVIRT` names the host. CI's
//! `console-session` job runs both. Otherwise it passes without
//! doing anything.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vo_core::firmware::FirmwareCaps;
use vo_core::new_vm::NewVm;
use vo_core::osinfo::OsDb;
use vo_libvirt::{Hypervisor, LibvirtHypervisor};
use vo_model::Firmware;

const TABLET: &str = "vo-session-tablet";
const MOUSE: &str = "vo-session-mouse";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Session {
    X11,
    Wayland,
}

fn session() -> Option<(Session, String)> {
    let s = match std::env::var("VO_REAL_SESSION").ok()?.as_str() {
        "x11" => Session::X11,
        "wayland" => Session::Wayland,
        other => panic!("VO_REAL_SESSION is x11 or wayland, not {other}"),
    };
    Some((s, std::env::var("VO_REAL_LIBVIRT").ok()?))
}

/// Two running VMs as New VM makes a Linux guest, booting Ubuntu's cloud
/// kernel and initrd (`ci/real-host.sh guest`; no disk: the initrd's
/// shell is enough). One keeps its USB tablet, one has it taken out,
/// leaving the PS/2 mouse. A tablet only counts once the guest drives it:
/// until then QEMU moves the PS/2 mouse, a relative pointer (firmware
/// screens, guests without USB HID drivers such as MINIX).
struct Vms(LibvirtHypervisor);

fn guest_files() -> (String, String) {
    let dir = std::env::var("VO_REAL_GUEST").unwrap_or_else(|_| "/var/lib/libvirt/boot".into());
    let kernel = format!("{dir}/vmlinuz");
    let initrd = format!("{dir}/initrd");
    assert!(
        std::path::Path::new(&kernel).exists() && std::path::Path::new(&initrd).exists(),
        "no guest kernel in {dir}: run ci/real-host.sh guest"
    );
    (kernel, initrd)
}

impl Vms {
    fn start(uri: &str) -> Self {
        let mut hv = LibvirtHypervisor::open(uri).expect("VO_REAL_LIBVIRT connects");
        let caps = FirmwareCaps::from_domcaps_xml(&hv.domain_capabilities().unwrap()).unwrap();
        let os = OsDb::builtin().profile("fedora41").unwrap();
        let (kernel, initrd) = guest_files();
        for name in [TABLET, MOUSE] {
            let _ = hv.destroy(name);
            let _ = hv.undefine(name);
            let mut vm = NewVm::new(&os, &caps, &[]);
            vm.name = name.into();
            vm.firmware = Firmware::Bios;
            vm.tpm = false;
            vm.disk_gib = 0;
            vm.network = None;
            vm.memory_mib = 1024;
            let mut xml = vm.to_xml().replace(
                "</os>",
                &format!(
                    "<kernel>{kernel}</kernel><initrd>{initrd}</initrd>\
                     <cmdline>console=tty0 quiet</cmdline></os>"
                ),
            );
            if name == MOUSE {
                xml = xml.replace("<input type=\"tablet\" bus=\"usb\" />", "");
                xml = xml.replace("<input type=\"tablet\" bus=\"usb\"/>", "");
                assert!(!xml.contains("tablet"), "{xml}");
                // Nor a SPICE agent channel: SPICE gives positions (client
                // mouse mode) to an agent too.
                if let Some(at) = xml.find("<channel type=\"spicevmc\">") {
                    let end = at + xml[at..].find("</channel>").unwrap() + "</channel>".len();
                    xml.replace_range(at..end, "");
                }
                assert!(!xml.contains("com.redhat.spice.0"), "{xml}");
                // Nor VMware's mouse: on a KVM host a Linux guest drives
                // QEMU's vmmouse, an absolute pointer.
                assert!(xml.contains("<features>"), "{xml}");
                xml = xml.replacen("<features>", "<features><vmport state=\"off\"/>", 1);
            }
            hv.define_xml(&xml).expect("libvirt takes the VM");
            hv.start(name).expect("the VM starts");
        }
        // The guest's kernel takes the tablet over from the PS/2 mouse.
        let start = Instant::now();
        loop {
            let mice = run(
                "virsh",
                &[
                    "-c",
                    uri,
                    "qemu-monitor-command",
                    TABLET,
                    "--hmp",
                    "info mice",
                ],
            );
            if mice
                .lines()
                .any(|l| l.starts_with('*') && l.contains("Tablet"))
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(180),
                "the guest never drove its tablet:\n{mice}"
            );
            std::thread::sleep(Duration::from_secs(1));
        }
        Self(hv)
    }
}

impl Drop for Vms {
    fn drop(&mut self) {
        for name in [TABLET, MOUSE] {
            let _ = self.0.destroy(name);
            let _ = self.0.undefine(name);
        }
    }
}

/// The real app, opened on one VM, with what it logs about the console
/// (and, on Wayland, its pointer-constraint protocol traffic) collected.
struct App {
    child: Child,
    lines: Arc<Mutex<Vec<String>>>,
    _home: std::path::PathBuf,
}

impl App {
    fn open(session: Session, uri: &str, vm: &str) -> Self {
        let home = std::env::temp_dir().join(format!("vo-session-home-{vm}"));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_virt-oxide"));
        cmd.args(["--uri", uri, "--open", vm])
            // A fresh profile: no saved window, tabs or hosts.
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("RUST_LOG", "warn,vo_ui::console=info")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        match session {
            Session::X11 => {
                cmd.env_remove("WAYLAND_DISPLAY");
            }
            Session::Wayland => {
                cmd.env_remove("DISPLAY").env("WAYLAND_DEBUG", "client");
            }
        }
        let mut child = cmd.spawn().expect("virt-oxide starts");
        let lines = Arc::new(Mutex::new(Vec::new()));
        let keep = lines.clone();
        let err = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                // WAYLAND_DEBUG prints every request: keep what matters.
                if line.contains("console:")
                    || line.contains("pointer_constraints")
                    || line.contains("locked_pointer")
                    || line.contains("confined_pointer")
                    || line.contains("ERROR")
                    || line.contains("panicked")
                {
                    keep.lock().unwrap().push(line);
                }
            }
        });
        Self {
            child,
            lines,
            _home: home,
        }
    }

    fn log(&self) -> String {
        self.lines.lock().unwrap().join("\n")
    }

    fn count(&self, needle: &str) -> usize {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains(needle))
            .count()
    }

    /// Waits for the app to quit, and checks it exited by itself with
    /// success, not killed by a signal.
    fn exits_cleanly(mut self, secs: u64) {
        let start = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(
                start.elapsed() < Duration::from_secs(secs),
                "the app didn't quit; it logged:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(
            status.success(),
            "the app quit with {status}; it logged:\n{}",
            self.log()
        );
    }

    fn wait_for(&self, needle: &str, secs: u64) {
        self.wait_for_count(needle, 1, secs);
    }

    fn wait_for_count(&self, needle: &str, n: usize, secs: u64) {
        let start = Instant::now();
        while self.count(needle) < n {
            assert!(
                start.elapsed() < Duration::from_secs(secs),
                "the app never logged {needle:?}; it logged:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What QEMU says drives `vm`'s pointer: its mice (`*` is the active one)
/// and SPICE's mouse mode (client takes positions, server motion).
fn qemu_pointer(uri: &str, vm: &str) -> String {
    let hmp = |cmd: &str| {
        std::process::Command::new("virsh")
            .args(["-c", uri, "qemu-monitor-command", vm, "--hmp", cmd])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default()
    };
    let spice = hmp("info spice");
    let mode = spice
        .lines()
        .find(|l| l.contains("mouse-mode"))
        .unwrap_or("mouse-mode: ?")
        .trim();
    format!(
        "QEMU for {vm}: {} | {mode}",
        hmp("info mice").replace('\n', " ")
    )
}

fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{program}: {e}"));
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn settle() {
    std::thread::sleep(Duration::from_millis(500));
}

// X11 ---------------------------------------------------------------------

/// The app's window: x, y, width, height.
fn x11_window() -> (i32, i32, i32, i32) {
    let id = run(
        "xdotool",
        &["search", "--sync", "--onlyvisible", "--name", "virt-oxide"],
    );
    let id = id.lines().next().expect("a virt-oxide window").to_owned();
    let geo = run("xdotool", &["getwindowgeometry", "--shell", &id]);
    let get = |k: &str| -> i32 {
        geo.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| panic!("{k} in {geo}"))
    };
    (get("X"), get("Y"), get("WIDTH"), get("HEIGHT"))
}

fn x11_pointer() -> (i32, i32) {
    let s = run("xdotool", &["getmouselocation", "--shell"]);
    let get = |k: &str| -> i32 {
        s.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .and_then(|v| v.parse().ok())
            .unwrap()
    };
    (get("X"), get("Y"))
}

/// Opens `vm`, waits for its picture and clicks in the middle of the
/// console, where the guest's screen is.
fn x11_click_into(uri: &str, vm: &str) -> (App, (i32, i32, i32, i32)) {
    let app = App::open(Session::X11, uri, vm);
    let win = x11_window();
    app.wait_for("picture arrived", 90);
    settle();
    let (x, y, w, h) = win;
    let (cx, cy) = (x + w / 2 + w / 8, y + h / 2);
    run(
        "xdotool",
        &["mousemove", &cx.to_string(), &cy.to_string(), "click", "1"],
    );
    app.wait_for("console: grabbed", 10);
    settle();
    (app, win)
}

fn inside((x, y, w, h): (i32, i32, i32, i32), (px, py): (i32, i32)) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}

fn x11(uri: &str) {
    // A USB tablet: the pointer leaves the console freely, and leaving lets
    // the guest's input go.
    {
        let (app, win) = x11_click_into(uri, TABLET);
        assert!(
            app.log().contains("absolute pointer"),
            "{}\n{}",
            qemu_pointer(uri, TABLET),
            app.log()
        );
        run("xdotool", &["mousemove", "2", "2"]);
        settle();
        let at = x11_pointer();
        assert!(
            !inside(win, at),
            "a tablet guest held the pointer in the window {win:?}: it is at {at:?}\n{}",
            app.log()
        );
        assert_eq!(at, (2, 2), "the pointer went where the hand moved it");
        assert_eq!(app.count("host pointer locked"), 0, "{}", app.log());
        // The keyboard stays with the VM until Ctrl+Alt (Preferences can
        // make leaving let go; off by default).
        assert_eq!(app.count("console: released"), 0, "{}", app.log());
        run("xdotool", &["key", "ctrl+alt"]);
        app.wait_for("console: released", 5);
        // Back over the console: pointing grabs nothing, typing grabs.
        let (x, y, w, h) = win;
        let (cx, cy) = (x + w / 2 + w / 8, y + h / 2);
        run("xdotool", &["mousemove", &cx.to_string(), &cy.to_string()]);
        settle();
        assert_eq!(app.count("console: grabbed"), 1, "{}", app.log());
        run("xdotool", &["key", "a"]);
        app.wait_for_count("console: grabbed", 2, 5);
        run("xdotool", &["key", "ctrl+alt"]);
        app.wait_for_count("console: released", 2, 5);
    }
    // A PS/2 mouse: the pointer is held in the console until Ctrl+Alt.
    {
        let (app, win) = x11_click_into(uri, MOUSE);
        assert!(
            app.log().contains("relative pointer"),
            "{}\n{}",
            qemu_pointer(uri, MOUSE),
            app.log()
        );
        app.wait_for("host pointer locked", 5);
        run("xdotool", &["mousemove", "2", "2"]);
        settle();
        let at = x11_pointer();
        assert!(
            inside(win, at),
            "the pointer left a grabbed console with a relative mouse: {at:?}\n{}",
            app.log()
        );
        run("xdotool", &["key", "ctrl+alt"]);
        app.wait_for("console: released", 5);
        app.wait_for("host pointer let go", 5);
        run("xdotool", &["mousemove", "2", "2"]);
        settle();
        assert_eq!(x11_pointer(), (2, 2), "Ctrl+Alt let the pointer go");
    }
}

// Wayland -----------------------------------------------------------------

/// A pointer of our own in the compositor (wlroots' virtual pointer),
/// alive for the whole test: a device that comes and goes with each
/// command, as `wlrctl` makes, takes the seat's pointer away in between.
struct Pointer {
    conn: wayland_client::Connection,
    queue: wayland_client::EventQueue<WlState>,
    ptr: wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    time: u32,
}

struct WlState;

wayland_client::delegate_noop!(WlState: ignore wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1);
wayland_client::delegate_noop!(WlState: ignore wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1);

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for WlState
{
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_registry::WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

/// The output the test session has (ci: sway's headless output).
const OUTPUT: (u32, u32) = (1920, 1080);

impl Pointer {
    fn new() -> Self {
        use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Manager;
        let conn = wayland_client::Connection::connect_to_env().expect("WAYLAND_DISPLAY");
        let (globals, mut queue) =
            wayland_client::globals::registry_queue_init::<WlState>(&conn).unwrap();
        let qh = queue.handle();
        let manager: Manager = globals
            .bind(&qh, 1..=2, ())
            .expect("a wlroots compositor (virtual pointers)");
        let ptr = manager.create_virtual_pointer(None, &qh, ());
        queue.roundtrip(&mut WlState).unwrap();
        Self {
            conn,
            queue,
            ptr,
            time: 0,
        }
    }

    fn tick(&mut self) -> u32 {
        self.time += 10;
        self.time
    }

    fn flush(&mut self) {
        self.ptr.frame();
        self.queue.roundtrip(&mut WlState).unwrap();
        self.conn.flush().unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }

    fn move_to(&mut self, x: u32, y: u32) {
        let t = self.tick();
        self.ptr.motion_absolute(t, x, y, OUTPUT.0, OUTPUT.1);
        self.flush();
    }

    fn click(&mut self) {
        use wayland_client::protocol::wl_pointer::ButtonState;
        const BTN_LEFT: u32 = 0x110;
        let t = self.tick();
        self.ptr.button(t, BTN_LEFT, ButtonState::Pressed);
        self.flush();
        let t = self.tick();
        self.ptr.button(t, BTN_LEFT, ButtonState::Released);
        self.flush();
    }
}

/// A keyboard of our own in the compositor, alive for the whole test: the
/// seat needs one for a window to have the keyboard (and be active), and
/// one that comes and goes per command (as `wtype` makes) takes it away.
struct Keyboard {
    conn: wayland_client::Connection,
    queue: wayland_client::EventQueue<WlState>,
    kb: wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    time: u32,
}

wayland_client::delegate_noop!(WlState: ignore wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
wayland_client::delegate_noop!(WlState: ignore wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);
wayland_client::delegate_noop!(WlState: ignore wayland_client::protocol::wl_seat::WlSeat);

/// Linux input key codes (`KEY_*`).
const KEY_LEFTCTRL: u32 = 29;
const KEY_LEFTALT: u32 = 56;
const KEY_A: u32 = 30;
const KEY_Q: u32 = 16;

impl Keyboard {
    fn new() -> Self {
        use std::io::Write;
        use std::os::fd::AsFd;
        use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Manager;
        let conn = wayland_client::Connection::connect_to_env().expect("WAYLAND_DISPLAY");
        let (globals, mut queue) =
            wayland_client::globals::registry_queue_init::<WlState>(&conn).unwrap();
        let qh = queue.handle();
        let seat: wayland_client::protocol::wl_seat::WlSeat =
            globals.bind(&qh, 1..=7, ()).expect("a seat");
        let manager: Manager = globals
            .bind(&qh, 1..=1, ())
            .expect("a compositor with virtual keyboards");
        let kb = manager.create_virtual_keyboard(&seat, &qh, ());
        // A US keymap, as text, from a file the compositor maps.
        let ctx = xkbcommon::xkb::Context::new(xkbcommon::xkb::CONTEXT_NO_FLAGS);
        let keymap = xkbcommon::xkb::Keymap::new_from_names(
            &ctx,
            "",
            "",
            "us",
            "",
            None,
            xkbcommon::xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("the US keymap compiles");
        let text = keymap.get_as_string(xkbcommon::xkb::KEYMAP_FORMAT_TEXT_V1);
        let path = std::env::temp_dir().join("vo-session-keymap");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(text.as_bytes()).unwrap();
        f.write_all(&[0]).unwrap();
        let f = std::fs::File::open(&path).unwrap();
        kb.keymap(1, f.as_fd(), text.len() as u32 + 1);
        queue.roundtrip(&mut WlState).unwrap();
        Self {
            conn,
            queue,
            kb,
            time: 0,
        }
    }

    fn send(&mut self, key: u32, down: bool, mods: u32) {
        self.time += 10;
        self.kb.key(self.time, key, u32::from(down));
        self.kb.modifiers(mods, 0, 0, 0);
        self.queue.roundtrip(&mut WlState).unwrap();
        self.conn.flush().unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }

    /// Presses and lets go of Ctrl+Alt, VMware's key for getting the
    /// mouse and keyboard back.
    fn ctrl_alt(&mut self) {
        const CTRL: u32 = 1 << 2;
        const ALT: u32 = 1 << 3;
        self.send(KEY_LEFTCTRL, true, CTRL);
        self.send(KEY_LEFTALT, true, CTRL | ALT);
        self.send(KEY_LEFTALT, false, CTRL);
        self.send(KEY_LEFTCTRL, false, 0);
    }
}

/// Opens `vm` (sway gives the only window the whole output), waits for
/// its picture and clicks right of the middle: the console, past the
/// library.
fn wayland_click_into(uri: &str, vm: &str, pointer: &mut Pointer) -> App {
    let app = App::open(Session::Wayland, uri, vm);
    app.wait_for("picture arrived", 90);
    settle();
    let (x, y) = (OUTPUT.0 * 5 / 8, OUTPUT.1 / 2);
    pointer.move_to(x - 10, y);
    pointer.move_to(x, y);
    pointer.click();
    app.wait_for("console: grabbed", 10);
    settle();
    app
}

fn wayland(uri: &str) {
    let mut keyboard = Keyboard::new();
    let mut pointer = Pointer::new();
    {
        let app = wayland_click_into(uri, TABLET, &mut pointer);
        assert!(
            app.log().contains("absolute pointer"),
            "{}\n{}",
            qemu_pointer(uri, TABLET),
            app.log()
        );
        pointer.move_to(OUTPUT.0 * 3 / 4, OUTPUT.1 / 3);
        settle();
        assert_eq!(
            app.count(".lock_pointer(") + app.count(".confine_pointer("),
            0,
            "a tablet guest asked the compositor to hold the pointer:\n{}",
            app.log()
        );
        // The keyboard stays with the VM until Ctrl+Alt (Preferences can
        // make leaving let go; off by default).
        assert_eq!(app.count("console: released"), 0, "{}", app.log());
        keyboard.ctrl_alt();
        app.wait_for("console: released", 5);
        // Back over the console: pointing grabs nothing, typing grabs.
        pointer.move_to(OUTPUT.0 * 5 / 8, OUTPUT.1 / 2);
        settle();
        assert_eq!(app.count("console: grabbed"), 1, "{}", app.log());
        keyboard.send(KEY_A, true, 0);
        keyboard.send(KEY_A, false, 0);
        app.wait_for_count("console: grabbed", 2, 5);
        keyboard.ctrl_alt();
        app.wait_for_count("console: released", 2, 5);
    }
    {
        let app = wayland_click_into(uri, MOUSE, &mut pointer);
        assert!(
            app.log().contains("relative pointer"),
            "{}\n{}",
            qemu_pointer(uri, MOUSE),
            app.log()
        );
        app.wait_for(".lock_pointer(", 5);
        app.wait_for("host pointer locked", 5);
        keyboard.ctrl_alt();
        app.wait_for("console: released", 5);
        // The lock is destroyed: the compositor lets the pointer go.
        let start = Instant::now();
        while !app
            .lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("zwp_locked_pointer_v1") && l.contains("destroy"))
        {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "Ctrl+Alt didn't give the pointer back:\n{}",
                app.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        // Quitting after the console held the pointer and the keyboard
        // exits cleanly (Will's app crashed on its way out).
        pointer.move_to(OUTPUT.0 / 8, OUTPUT.1 / 2);
        settle();
        const CTRL: u32 = 1 << 2;
        keyboard.send(KEY_LEFTCTRL, true, CTRL);
        keyboard.send(KEY_Q, true, CTRL);
        keyboard.send(KEY_Q, false, CTRL);
        keyboard.send(KEY_LEFTCTRL, false, 0);
        app.exits_cleanly(10);
    }
}

#[test]
fn the_console_holds_the_pointer_only_for_a_relative_mouse_and_lets_go_as_vmware_does() {
    let Some((session, uri)) = session() else {
        eprintln!("VO_REAL_SESSION or VO_REAL_LIBVIRT unset: skipped");
        return;
    };
    let _vms = Vms::start(&uri);
    match session {
        Session::X11 => x11(&uri),
        Session::Wayland => wayland(&uri),
    }
}
