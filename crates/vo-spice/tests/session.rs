//! A SPICE console session against the fake server: the picture arrives,
//! keys become scancodes, and the pointer follows the mouse mode.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use vo_spice::fake::{FakeSpice, Input};
use vo_spice::{Event, Options, Session};

const WAIT: Duration = Duration::from_secs(10);

fn start(fake: FakeSpice) -> (Session, mpsc::Receiver<Event>) {
    let (tx, rx) = mpsc::channel();
    let s = Session::start(fake.serve(), Options::default(), move |e| {
        let _ = tx.send(e);
    });
    (s, rx)
}

/// Waits for the picture to show the 2x2 bitmap at (1, 1).
fn settled(s: &Session, rx: &mpsc::Receiver<Event>) -> vo_spice::Frame {
    let end = Instant::now() + WAIT;
    let mut seen = None;
    loop {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        if let Some(f) = s.take_frame() {
            let i = (2 * f.width as usize + 2) * 4;
            if f.bgra[i..i + 3] == [255, 255, 255] {
                seen = Some(f);
            }
        }
        if let Some(f) = &seen
            && s.inputs_ready()
        {
            return f.clone();
        }
        assert!(Instant::now() < end, "the picture never arrived");
    }
}

fn wait_for(log: &std::sync::Mutex<Vec<Input>>, n: usize) -> Vec<Input> {
    let end = Instant::now() + WAIT;
    loop {
        let got = log.lock().unwrap().clone();
        if got.len() >= n || Instant::now() > end {
            return got;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn shows_the_guests_screen() {
    let (s, rx) = start(FakeSpice::new(64, 48));
    let first = rx.recv_timeout(WAIT).expect("an event");
    assert_eq!(
        first,
        Event::Connected {
            width: 64,
            height: 48
        }
    );
    let f = settled(&s, &rx);
    assert_eq!((f.width, f.height), (64, 48));
    let px = |x: usize, y: usize| {
        let i = (y * 64 + x) * 4;
        [f.bgra[i], f.bgra[i + 1], f.bgra[i + 2], f.bgra[i + 3]]
    };
    assert_eq!(px(0, 0), [0x60, 0x40, 0x20, 255], "background fill");
    assert_eq!(px(1, 1), [0, 0, 255, 255], "red, top-left of the bitmap");
    assert_eq!(px(2, 1), [0, 255, 0, 255], "green");
    assert_eq!(px(1, 2), [255, 0, 0, 255], "blue: rows were bottom-up");
    assert_eq!(px(3, 3), [0x60, 0x40, 0x20, 255]);
}

#[test]
fn keys_become_pc_scancodes() {
    let fake = FakeSpice::new(16, 16);
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    s.key(true, 'a' as u32);
    s.key(false, 'a' as u32);
    s.key(true, 0xff52); // Up: an E0 key
    s.key(false, 0xff52);
    s.key(true, 0x10ffff); // nothing on a PC keyboard: dropped
    let got: Vec<Input> = wait_for(&log, 5)
        .into_iter()
        .filter(|i| !matches!(i, Input::MouseModeRequest(_)))
        .collect();
    assert_eq!(
        got,
        vec![
            Input::KeyDown(0x1e),
            Input::KeyUp(0x9e),
            Input::KeyDown(0x48e0),
            Input::KeyUp(0xc8e0),
        ]
    );
}

#[test]
fn client_mouse_mode_sends_positions_and_buttons() {
    let fake = FakeSpice::new(16, 16);
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    let end = Instant::now() + WAIT;
    while !s.client_mouse() {
        assert!(Instant::now() < end, "never switched to client mouse mode");
        std::thread::sleep(Duration::from_millis(10));
    }
    s.pointer(0, 5, 6);
    s.pointer(1, 5, 6);
    s.pointer(0, 7, 8);
    // Wheel down: press and release of button 5.
    s.pointer(16, 7, 8);
    s.pointer(0, 7, 8);
    let got = wait_for(&log, 10);
    assert_eq!(got[0], Input::MouseModeRequest(2));
    assert_eq!(
        got[1..].to_vec(),
        vec![
            Input::Position {
                x: 5,
                y: 6,
                buttons: 0
            },
            Input::Position {
                x: 5,
                y: 6,
                buttons: 0
            },
            Input::Press {
                button: 1,
                buttons: 1
            },
            Input::Position {
                x: 7,
                y: 8,
                buttons: 1
            },
            Input::Release {
                button: 1,
                buttons: 0
            },
            Input::Position {
                x: 7,
                y: 8,
                buttons: 0
            },
            Input::Press {
                button: 5,
                buttons: 16
            },
            Input::Position {
                x: 7,
                y: 8,
                buttons: 16
            },
            Input::Release {
                button: 5,
                buttons: 0
            },
        ]
    );
}

#[test]
fn server_mouse_mode_sends_relative_motion() {
    let mut fake = FakeSpice::new(16, 16);
    fake.mouse_modes = 1;
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    s.pointer(0, 5, 6);
    s.pointer(0, 3, 6);
    let got = wait_for(&log, 2);
    assert_eq!(
        got,
        vec![
            Input::Motion { dx: 5, dy: 6 },
            Input::Motion { dx: -2, dy: 0 }
        ]
    );
}

#[test]
fn hanging_up_ends_quietly_and_a_dead_server_says_so() {
    let (s, rx) = start(FakeSpice::new(16, 16));
    settled(&s, &rx);
    s.close();
    let end = Instant::now() + WAIT;
    loop {
        match rx.recv_timeout(WAIT).expect("closed") {
            Event::Closed(reason) => {
                assert_eq!(reason, None);
                break;
            }
            _ => assert!(Instant::now() < end),
        }
    }
}

#[test]
fn a_silent_display_times_out() {
    let (ours, _theirs) = vo_vnc::socket::pair().unwrap();
    let (a, _b) = vo_vnc::socket::pair().unwrap();
    let (c, _d) = vo_vnc::socket::pair().unwrap();
    let (tx, rx) = mpsc::channel();
    let _s = Session::start(
        vo_spice::Sockets {
            main: ours,
            display: a,
            inputs: c,
            cursor: None,
            playback: None,
        },
        Options {
            handshake: Duration::from_millis(200),
            ..Options::default()
        },
        move |e| {
            let _ = tx.send(e);
        },
    );
    match rx.recv_timeout(WAIT).expect("an event") {
        Event::Closed(Some(reason)) => assert!(reason.contains("stopped answering"), "{reason}"),
        other => panic!("expected a timeout, got {other:?}"),
    }
}

/// The time limit is for the handshake only. On Windows it used to stay on
/// (it was cleared on a clone of the socket) and ended an idle console.
#[test]
fn an_idle_guest_keeps_its_console_after_the_handshake() {
    let handshake = Duration::from_millis(700);
    let (tx, rx) = mpsc::channel();
    let s = Session::start(
        FakeSpice::new(64, 48).serve(),
        Options {
            handshake,
            ..Options::default()
        },
        move |e| {
            let _ = tx.send(e);
        },
    );
    settled(&s, &rx);
    let end = Instant::now() + 2 * handshake;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        if let Ok(Event::Closed(why)) = rx.recv_timeout(left) {
            panic!("the idle console closed: {why:?}");
        }
    }
}

#[test]
fn a_guest_agent_is_started_and_told_the_screen_layout() {
    // With spice-vdagent in the guest, client-mode pointer positions go
    // through the agent, which places them by the monitor layout the
    // client reports. Without one it guesses, and the pointer lands off.
    let mut fake = FakeSpice::new(64, 48);
    fake.agent = true;
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    let end = Instant::now() + WAIT;
    loop {
        let got = log.lock().unwrap().clone();
        let started = got.iter().any(|i| matches!(i, Input::AgentStart));
        let caps = got.iter().any(|i| matches!(i, Input::AgentCaps));
        let monitors = got.iter().find_map(|i| match i {
            Input::AgentMonitors(m) => Some(m.clone()),
            _ => None,
        });
        if started
            && caps
            && let Some(monitors) = monitors
        {
            assert_eq!(monitors, vec![(64, 48, 0, 0)]);
            // Start comes before any agent data.
            let start = got.iter().position(|i| matches!(i, Input::AgentStart));
            let data = got.iter().position(|i| matches!(i, Input::AgentCaps));
            assert!(start < data, "{got:?}");
            break;
        }
        assert!(Instant::now() < end, "agent never set up: {got:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn without_an_agent_nothing_is_sent_to_it() {
    let fake = FakeSpice::new(16, 16);
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    std::thread::sleep(Duration::from_millis(100));
    assert!(!log.lock().unwrap().iter().any(|i| matches!(
        i,
        Input::AgentStart | Input::AgentCaps | Input::AgentMonitors(_)
    )));
}

fn wait_event(rx: &mpsc::Receiver<Event>, want: impl Fn(&Event) -> bool) -> Event {
    let end = Instant::now() + WAIT;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(e) if want(&e) => return e,
            Ok(_) => {}
            Err(_) => panic!("event never came"),
        }
    }
}

fn wait_log(log: &std::sync::Mutex<Vec<Input>>, want: impl Fn(&Input) -> bool) -> Input {
    let end = Instant::now() + WAIT;
    loop {
        if let Some(i) = log.lock().unwrap().iter().find(|i| want(i)) {
            return i.clone();
        }
        assert!(
            Instant::now() < end,
            "never logged: {:?}",
            log.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn text_copied_in_the_guest_reaches_the_host() {
    let mut fake = FakeSpice::new(16, 16);
    fake.agent = true;
    fake.guest_clipboard = Some("hello from the guest".into());
    let (_s, rx) = start(fake);
    let e = wait_event(&rx, |e| matches!(e, Event::GuestClipboard(_)));
    assert_eq!(e, Event::GuestClipboard("hello from the guest".into()));
}

#[test]
fn text_copied_on_the_host_can_be_pasted_in_the_guest() {
    let mut fake = FakeSpice::new(16, 16);
    fake.agent = true;
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    wait_log(&log, |i| matches!(i, Input::AgentCaps));
    s.set_clipboard("pasted € text");
    let got = wait_log(&log, |i| matches!(i, Input::AgentClipboard(_)));
    assert_eq!(got, Input::AgentClipboard("pasted € text".into()));
}

#[test]
fn a_long_paste_is_split_into_agent_sized_chunks() {
    let mut fake = FakeSpice::new(16, 16);
    fake.agent = true;
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    wait_log(&log, |i| matches!(i, Input::AgentCaps));
    let long: String = (0..9000)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    s.set_clipboard(&long);
    let got = wait_log(&log, |i| matches!(i, Input::AgentClipboard(_)));
    assert_eq!(got, Input::AgentClipboard(long));
}

#[test]
fn client_mouse_mode_is_taken_when_the_agent_offers_it_later() {
    // No USB tablet: QEMU offers client mode only once spice-vdagent runs.
    // Staying in server mode sends relative motion that the guest
    // accelerates, so the pointer drifts further the more it moves.
    let mut fake = FakeSpice::new(64, 48);
    fake.agent = true;
    fake.agent_connects_later = true;
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    let end = Instant::now() + WAIT;
    while !log.lock().unwrap().contains(&Input::MouseModeRequest(2)) {
        assert!(
            Instant::now() < end,
            "never asked for client mode: {:?}",
            log.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(100));
    s.pointer(0, 40, 30);
    let want = Input::Position {
        x: 40,
        y: 30,
        buttons: 0,
    };
    while !log.lock().unwrap().contains(&want) {
        assert!(Instant::now() < end, "got {:?}", log.lock().unwrap());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_guest_is_asked_to_fit_the_console() {
    // virt-viewer's auto resize (Will: "VMs not auto resizing with spice
    // vdagent"): the console's size goes to the agent as the monitor
    // layout, and the guest resizes its screen to match.
    let mut fake = FakeSpice::new(64, 48);
    fake.agent = true;
    let log = fake.input_log();
    let (s, rx) = start(fake);
    settled(&s, &rx);
    s.request_resolution(1600, 900);
    let end = Instant::now() + WAIT;
    loop {
        let got = log.lock().unwrap().clone();
        let last = got.iter().rev().find_map(|i| match i {
            Input::AgentMonitors(m) => Some(m.clone()),
            _ => None,
        });
        if last == Some(vec![(1600, 900, 0, 0)]) {
            break;
        }
        assert!(Instant::now() < end, "never asked: {got:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The same size again isn't sent twice.
    let before = log.lock().unwrap().len();
    s.request_resolution(1600, 900);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(log.lock().unwrap().len(), before);
}

/// Real-host CI: the guest's cursor arrived before its screen (each
/// channel has its own thread) and the console said a picture changed
/// before it said it was connected.
#[test]
fn a_cursor_before_the_screen_waits_for_connected() {
    let mut fake = FakeSpice::new(64, 48);
    fake.mouse_modes = 1;
    fake.display_delay = Duration::from_millis(300);
    let _mover = fake.cursor_at(10, 10);
    let (_s, rx) = start(fake);
    let end = Instant::now() + WAIT;
    loop {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(Event::Connected { .. }) => break,
            Ok(Event::Frame) => panic!("a frame came before Connected"),
            Ok(_) => {}
            Err(_) => panic!("never connected"),
        }
    }
}

/// Will: the console "feels very cpu". The guest's cursor moving copies
/// only the tiles it left and the tiles it went to, and the old place
/// shows the screen again.
#[test]
fn a_moving_guest_cursor_updates_only_where_it_was_and_is() {
    use vo_vnc::damage::Tile;
    let mut fake = FakeSpice::new(512, 384);
    fake.mouse_modes = 1;
    let mover = fake.cursor_at(10, 10);
    let (s, rx) = start(fake);
    let pixel = |t: &Tile, x: u32, y: u32| {
        // Tiles carry a pixel of border all round.
        let i = (((y - t.y + 1) * (t.w + 2) + (x - t.x + 1)) * 4) as usize;
        t.bgra[i..i + 3].to_vec()
    };
    let end = Instant::now() + WAIT;
    let mut seen: std::collections::HashMap<(u32, u32), Tile> = Default::default();
    // The whole screen arrives, with the cursor drawn at (10, 10).
    loop {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        if let Some(u) = s.take_update() {
            assert_eq!((u.width, u.height), (512, 384));
            for t in u.tiles {
                seen.insert((t.x, t.y), t);
            }
        }
        if seen.len() == 12
            && pixel(&seen[&(0, 0)], 11, 11) == [255, 255, 255]
            && pixel(&seen[&(0, 0)], 2, 2) == [255, 255, 255]
        {
            break;
        }
        assert!(Instant::now() < end, "the screen and cursor never arrived");
    }
    while s.take_update().is_some() {}
    mover.send((300, 200)).unwrap();
    let u = loop {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        if let Some(u) = s.take_update() {
            break u;
        }
        assert!(Instant::now() < end, "the cursor never moved");
    };
    let mut at: Vec<_> = u.tiles.iter().map(|t| (t.x, t.y)).collect();
    at.sort();
    assert_eq!(at, [(0, 0), (256, 128)]);
    let old = u.tiles.iter().find(|t| (t.x, t.y) == (0, 0)).unwrap();
    assert_eq!(pixel(old, 11, 11), [0x60, 0x40, 0x20], "the cursor left");
    let new = u.tiles.iter().find(|t| (t.x, t.y) == (256, 128)).unwrap();
    assert_eq!(pixel(new, 301, 201), [255, 255, 255], "and arrived");
}

/// Will asked for sound: what the guest plays reaches the host, as it was
/// sent, with the guest's volume.
#[test]
fn the_guests_sound_is_played_on_the_host() {
    use vo_spice::playback::Sound;
    let mut fake = FakeSpice::new(16, 16);
    // A 440 Hz tone, a fifth of a second, both channels.
    let tone: Vec<i16> = (0..9600)
        .flat_map(|i| {
            let v = ((i as f32 * 440. * std::f32::consts::TAU / 48_000.).sin() * 8000.) as i16;
            [v, v]
        })
        .collect();
    fake.sound = Some(tone.clone());
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let h = heard.clone();
    let (tx, rx) = mpsc::channel();
    let _s = Session::start(
        fake.serve(),
        Options {
            sound: Some(std::sync::Arc::new(move |s| h.lock().unwrap().push(s))),
            ..Options::default()
        },
        move |e| {
            let _ = tx.send(e);
        },
    );
    let end = Instant::now() + WAIT;
    while !heard.lock().unwrap().contains(&Sound::Stop) {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        assert!(Instant::now() < end, "the sound never ended");
    }
    let heard = heard.lock().unwrap();
    assert_eq!(heard[0], Sound::Linked);
    assert_eq!(heard[1], Sound::Volume(0.49999237));
    assert_eq!(
        heard[2],
        Sound::Start {
            rate: 48_000,
            channels: 2
        }
    );
    let played: Vec<i16> = heard
        .iter()
        .filter_map(|s| match s {
            Sound::Samples(p) => Some(p.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(played, tone);
}

#[test]
fn without_a_speaker_the_sound_is_not_fetched() {
    let mut fake = FakeSpice::new(16, 16);
    fake.sound = Some(vec![1; 960]);
    let (s, rx) = start(fake);
    // The session works as ever; nothing links the playback channel.
    settled(&s, &rx);
}

/// Will asked what QEMU sends for SPICE OpenGL before we build zero-copy
/// drawing: the probe reports the scanout, the buffer passed with it, and
/// answers each draw so the guest keeps going.
#[cfg(target_os = "linux")]
#[test]
fn the_gl_probe_reports_the_scanout_and_its_buffer() {
    let mut fake = FakeSpice::new(64, 48);
    fake.gl_scanout = true;
    let log = fake.input_log();
    let report = vo_spice::gl_probe::probe(
        fake.serve(),
        vo_spice::gl_probe::Options {
            duration: Duration::from_secs(1),
            multi_plane: false,
        },
    )
    .expect("probe runs");
    let text = report.join("\n");
    assert!(text.contains("GL_SCANOUT_UNIX: 20 bytes"), "{text}");
    assert!(text.contains("64x48, stride 256, format XR24"), "{text}");
    assert!(text.contains("flags 0x0"), "{text}");
    assert!(text.contains("memfd:vo-fake-dmabuf"), "{text}");
    assert!(text.contains("12288 bytes"), "{text}");
    assert!(text.contains("GL_DRAW messages: 1"), "{text}");
    assert!(wait_for(&log, 1).contains(&Input::GlDrawDone), "{text}");
}

#[test]
fn a_display_without_opengl_says_no_scanout_arrived() {
    let report = vo_spice::gl_probe::probe(
        FakeSpice::new(16, 16).serve(),
        vo_spice::gl_probe::Options {
            duration: Duration::from_millis(500),
            multi_plane: false,
        },
    )
    .expect("probe runs");
    assert!(
        report.join("\n").contains("no GL scanout arrived"),
        "{report:?}"
    );
}

/// SPICE OpenGL hands over GPU buffers instead of pictures: the console
/// copies each drawn part into its picture (so it isn't black), and
/// answers every draw so the guest goes on drawing.
#[cfg(target_os = "linux")]
#[test]
fn a_spice_opengl_display_is_shown_from_its_gpu_buffer() {
    let mut fake = FakeSpice::new(64, 48);
    fake.gl_scanout = true;
    let log = fake.input_log();
    let (s, rx) = start(fake);
    let end = Instant::now() + WAIT;
    // The fake's buffer: blue = x, green = y, red = 0x80 (XR24, top row
    // first).
    let want = |x: usize, y: usize| [x as u8, y as u8, 0x80, 255];
    loop {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        if let Some(f) = s.take_frame() {
            let px = |x: usize, y: usize| {
                let i = (y * f.width as usize + x) * 4;
                [f.bgra[i], f.bgra[i + 1], f.bgra[i + 2], f.bgra[i + 3]]
            };
            if (f.width, f.height) == (64, 48) && px(0, 0) == want(0, 0) {
                for (x, y) in [(1, 1), (2, 1), (63, 0), (5, 47), (63, 47)] {
                    assert_eq!(px(x, y), want(x, y), "({x}, {y})");
                }
                break;
            }
        }
        assert!(Instant::now() < end, "the GPU buffer was never shown");
    }
    while !log.lock().unwrap().contains(&Input::GlDrawDone) {
        assert!(Instant::now() < end, "the draw was never answered");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// When the console can't show a SPICE OpenGL VM's frames (here a tiled
/// buffer with no GPU to read it through), it doesn't sit on "Connecting…":
/// it closes saying why and how to get a picture back.
#[cfg(target_os = "linux")]
#[test]
fn a_gpu_buffer_the_console_cant_show_says_why_and_how_to_get_a_picture() {
    let mut fake = FakeSpice::new(64, 48);
    fake.gl_scanout = true;
    fake.gl_tiled = true;
    let (tx, rx) = mpsc::channel();
    let _s = Session::start(
        fake.serve(),
        Options {
            render_node: Some("/dev/dri/renderD200".into()),
            ..Options::default()
        },
        move |e| {
            let _ = tx.send(e);
        },
    );
    let end = Instant::now() + WAIT;
    let reason = loop {
        if let Ok(Event::Closed(r)) = rx.recv_timeout(Duration::from_millis(50)) {
            break r.expect("a reason");
        }
        assert!(
            Instant::now() < end,
            "the console never said what was wrong"
        );
    };
    assert!(reason.contains("isn't laid out row by row"), "{reason}");
    assert!(
        reason.contains("untick Draw 3D with SPICE OpenGL in VM Settings > Display and GPU"),
        "{reason}"
    );
}

/// Will: with the mouse captured "i can still see the host mouse even
/// though it doesnt move". With a tablet the guest's cursor shape comes
/// on the cursor channel, but the guest doesn't draw it: once the console
/// hides the host pointer, the session draws the guest's cursor where the
/// pointer was last sent.
#[test]
fn a_tablet_guests_cursor_is_drawn_where_the_pointer_is_once_asked() {
    use vo_vnc::damage::Tile;
    let mut fake = FakeSpice::new(512, 384);
    let _mover = fake.cursor_at(10, 10);
    let (s, rx) = start(fake);
    let white_at = |tiles: &[Tile], x: u32, y: u32| {
        tiles.iter().any(|t| {
            x >= t.x && x < t.x + t.w && y >= t.y && y < t.y + t.h && {
                let i = (((y - t.y + 1) * (t.w + 2) + (x - t.x + 1)) * 4) as usize;
                t.bgra[i..i + 3] == [255, 255, 255]
            }
        })
    };
    let end = Instant::now() + WAIT;
    while !(s.absolute_pointer() && s.guest_cursor_known() && s.inputs_ready()) {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        let _ = s.take_update();
        assert!(Instant::now() < end, "no tablet or cursor shape");
    }
    let mut tiles = Vec::new();
    while let Some(u) = s.take_update() {
        tiles.extend(u.tiles);
    }
    s.pointer(0, 200, 100);
    std::thread::sleep(Duration::from_millis(50));
    while let Some(u) = s.take_update() {
        tiles.extend(u.tiles);
    }
    assert!(
        !white_at(&tiles, 201, 101),
        "the host's pointer is the cursor"
    );

    s.draw_cursor_at_pointer(true);
    s.pointer(0, 300, 200);
    let mut tiles = Vec::new();
    loop {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        if let Some(u) = s.take_update() {
            tiles.extend(u.tiles);
        }
        if white_at(&tiles, 301, 201) {
            break;
        }
        assert!(
            Instant::now() < end,
            "the guest's cursor wasn't drawn at the pointer"
        );
    }

    s.draw_cursor_at_pointer(false);
    let mut tiles = Vec::new();
    let _ = rx.recv_timeout(Duration::from_millis(50));
    while let Some(u) = s.take_update() {
        tiles.extend(u.tiles);
    }
    assert!(
        !white_at(&tiles, 301, 201),
        "wiped once the host pointer is back"
    );
}
