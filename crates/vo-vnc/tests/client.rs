//! The client against a scripted fake server on a socket pair.

use std::io::{Read, Write};
use std::thread;
use std::time::Duration;
use vo_vnc::socket::Socket;

use vo_vnc::{Client, Framebuffer, Rect, RectData, ServerMessage, VncError, keysym};

fn read_n(s: &mut Socket, n: usize) -> Vec<u8> {
    let mut b = vec![0; n];
    s.read_exact(&mut b).unwrap();
    b
}

/// Server side of the RFB 3.8 handshake with security type None, a 4x2
/// desktop called "win11-dev". Returns the client's init messages.
fn serve_handshake(s: &mut Socket) {
    s.write_all(b"RFB 003.008\n").unwrap();
    assert_eq!(read_n(s, 12), b"RFB 003.008\n");
    s.write_all(&[1, 1]).unwrap(); // one type: None
    assert_eq!(read_n(s, 1), [1]);
    s.write_all(&0u32.to_be_bytes()).unwrap(); // SecurityResult OK
    assert_eq!(read_n(s, 1), [1], "shared flag");
    let mut init = Vec::new();
    init.extend(4u16.to_be_bytes());
    init.extend(2u16.to_be_bytes());
    // Server pixel format: 32bpp, depth 24, big endian, true colour.
    init.extend([32, 24, 1, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0]);
    let name = b"win11-dev";
    init.extend((name.len() as u32).to_be_bytes());
    init.extend(name);
    s.write_all(&init).unwrap();
}

#[test]
fn handshake_then_negotiates_bgrx_and_encodings() {
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let t = thread::spawn(move || {
        serve_handshake(&mut server);
        // SetPixelFormat: 32bpp, depth 24, little endian, true colour,
        // r at 16, g at 8, b at 0: BGRX in memory.
        let spf = read_n(&mut server, 20);
        assert_eq!(spf[0], 0);
        assert_eq!(
            &spf[4..],
            &[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]
        );
        // SetEncodings: CopyRect, Raw, DesktopSize, then the extensions.
        let head = read_n(&mut server, 4);
        assert_eq!(head[0], 2);
        let n = u16::from_be_bytes([head[2], head[3]]) as usize;
        let encs: Vec<i32> = read_n(&mut server, 4 * n)
            .chunks(4)
            .map(|c| i32::from_be_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(
            encs,
            [1, 0, -223, -258, -308],
            "and QEMU's extended key event and ExtendedDesktopSize"
        );
    });
    let c = Client::connect(client).unwrap();
    assert_eq!((c.width(), c.height()), (4, 2));
    assert_eq!(c.name(), "win11-dev");
    t.join().unwrap();
}

#[test]
fn refuses_passwords_it_cannot_do_yet_with_a_clear_error() {
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let t = thread::spawn(move || {
        server.write_all(b"RFB 003.008\n").unwrap();
        read_n(&mut server, 12);
        server.write_all(&[1, 2]).unwrap(); // only VNC Authentication
    });
    let err = Client::connect(client).err().unwrap();
    assert_eq!(err, VncError::NeedsPassword);
    assert!(err.to_string().contains("password"));
    t.join().unwrap();
}

#[test]
fn security_failure_reason_is_reported() {
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let t = thread::spawn(move || {
        server.write_all(b"RFB 003.008\n").unwrap();
        read_n(&mut server, 12);
        let reason = b"Too many connections";
        server.write_all(&[0]).unwrap();
        server
            .write_all(&(reason.len() as u32).to_be_bytes())
            .unwrap();
        server.write_all(reason).unwrap();
    });
    assert_eq!(
        Client::connect(client).err().unwrap(),
        VncError::Refused("Too many connections".into())
    );
    t.join().unwrap();
}

#[test]
fn reads_raw_and_copyrect_updates_into_the_framebuffer() {
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let t = thread::spawn(move || {
        serve_handshake(&mut server);
        read_n(&mut server, 20);
        let head = read_n(&mut server, 4);
        read_n(
            &mut server,
            4 * u16::from_be_bytes([head[2], head[3]]) as usize,
        );
        // FramebufferUpdateRequest, non-incremental, whole screen.
        assert_eq!(read_n(&mut server, 10), [3, 0, 0, 0, 0, 0, 0, 4, 0, 2]);
        let mut m = vec![0u8, 0];
        m.extend(2u16.to_be_bytes());
        // Raw 2x1 at (0,0): red, green (BGRX).
        m.extend([0, 0, 0, 0, 0, 2, 0, 1]);
        m.extend(0i32.to_be_bytes());
        m.extend([0, 0, 255, 0, 0, 255, 0, 0]);
        // CopyRect 2x1 to (2,1) from (0,0).
        m.extend([0, 2, 0, 1, 0, 2, 0, 1]);
        m.extend(1i32.to_be_bytes());
        m.extend([0, 0, 0, 0]);
        server.write_all(&m).unwrap();
        // Bell, then a DesktopSize change to 8x6.
        server.write_all(&[2]).unwrap();
        let mut r = vec![0u8, 0, 0, 1];
        r.extend([0, 0, 0, 0, 0, 8, 0, 6]);
        r.extend((-223i32).to_be_bytes());
        server.write_all(&r).unwrap();
    });
    let mut c = Client::connect(client).unwrap();
    let mut fb = Framebuffer::new(c.width(), c.height());
    c.request_update(false).unwrap();
    let ServerMessage::Update(rects) = c.read_message().unwrap() else {
        panic!("expected an update")
    };
    assert_eq!(rects.len(), 2);
    assert!(matches!(
        rects[1],
        Rect {
            x: 2,
            y: 1,
            w: 2,
            h: 1,
            data: RectData::CopyRect { src_x: 0, src_y: 0 }
        }
    ));
    for r in &rects {
        fb.apply(r);
    }
    // Row 0: red, green, black, black. Row 1: black, black, red, green.
    assert_eq!(fb.pixel(0, 0), [0, 0, 255, 255]);
    assert_eq!(fb.pixel(1, 0), [0, 255, 0, 255]);
    assert_eq!(fb.pixel(2, 1), [0, 0, 255, 255]);
    assert_eq!(fb.pixel(3, 1), [0, 255, 0, 255]);
    assert_eq!(fb.pixel(0, 1), [0, 0, 0, 255]);
    assert_eq!(c.read_message().unwrap(), ServerMessage::Bell);
    let ServerMessage::Update(rects) = c.read_message().unwrap() else {
        panic!("expected a resize")
    };
    fb.apply(&rects[0]);
    assert_eq!((fb.width(), fb.height()), (8, 6));
    assert_eq!((c.width(), c.height()), (8, 6));
    t.join().unwrap();
}

#[test]
fn sends_keys_and_pointer_events() {
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let t = thread::spawn(move || {
        serve_handshake(&mut server);
        read_n(&mut server, 20);
        let head = read_n(&mut server, 4);
        read_n(
            &mut server,
            4 * u16::from_be_bytes([head[2], head[3]]) as usize,
        );
        assert_eq!(read_n(&mut server, 8), [4, 1, 0, 0, 0, 0, 0xff, 0x0d]);
        assert_eq!(read_n(&mut server, 8), [4, 0, 0, 0, 0, 0, 0xff, 0x0d]);
        assert_eq!(read_n(&mut server, 6), [5, 0b001, 0, 3, 0, 1]);
    });
    let c = Client::connect(client).unwrap();
    c.key(true, keysym::RETURN).unwrap();
    c.key(false, keysym::RETURN).unwrap();
    c.pointer(0b001, 3, 1).unwrap();
    t.join().unwrap();
}

/// Servers that take raw scancodes (QEMU, bhyve) get them, so their own
/// keymap (say `keymap='en-gb'` on the VM) can't change what keys type.
#[test]
fn sends_scancodes_once_the_server_offers_extended_key_events() {
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let t = thread::spawn(move || {
        serve_handshake(&mut server);
        read_n(&mut server, 20);
        let head = read_n(&mut server, 4);
        read_n(
            &mut server,
            4 * u16::from_be_bytes([head[2], head[3]]) as usize,
        );
        // Before the server says yes: a plain key event.
        assert_eq!(read_n(&mut server, 8), [4, 1, 0, 0, 0, 0, 0, b'|']);
        // The server acknowledges with the pseudo-rectangle.
        let mut m = vec![0u8, 0, 0, 1];
        m.extend([0, 0, 0, 0, 0, 4, 0, 2]);
        m.extend((-258i32).to_be_bytes());
        server.write_all(&m).unwrap();
        // QEMU client message 255, subtype 0, down, keysym, XT keycode.
        let mut want = vec![255u8, 0, 0, 1];
        want.extend((b'|' as u32).to_be_bytes());
        want.extend(0x2bu32.to_be_bytes());
        assert_eq!(read_n(&mut server, 12), want, "| is the backslash key");
        let mut want = vec![255u8, 0, 0, 0];
        want.extend(0xffffu32.to_be_bytes());
        want.extend(0xd3u32.to_be_bytes());
        assert_eq!(read_n(&mut server, 12), want, "E0 keys set the high bit");
        // A keysym with no PC key still goes as a plain key event.
        assert_eq!(read_n(&mut server, 8), [4, 1, 0, 0, 0, 0, 0x20, 0xac]);
    });
    let mut c = Client::connect(client).unwrap();
    c.key(true, b'|' as u32).unwrap();
    let ServerMessage::Update(rects) = c.read_message().unwrap() else {
        panic!("expected an update")
    };
    assert!(rects.is_empty(), "nothing to draw");
    c.key(true, b'|' as u32).unwrap();
    c.key(false, 0xffff).unwrap();
    c.key(true, 0x20ac).unwrap();
    t.join().unwrap();
}

#[test]
fn backspace_and_shifted_symbols_have_scancodes() {
    use vo_vnc::keysym::scancode;
    assert_eq!(scancode(0xff08), Some(0x0e), "BackSpace");
    assert_eq!(scancode(b'|' as u32), Some(0x2b));
    assert_eq!(scancode(b'"' as u32), Some(0x28));
    assert_eq!(scancode(0xffff), Some(0x153), "Delete has an E0 prefix");
    assert_eq!(scancode(0x20ac), None);
}

#[test]
fn keysyms_for_gpui_key_names() {
    use vo_vnc::keysym::for_key;
    assert_eq!(for_key("a", false), Some(0x61));
    assert_eq!(for_key("a", true), Some(0x41));
    assert_eq!(for_key("1", true), Some(0x21), "shift-1 is !");
    assert_eq!(for_key("enter", false), Some(0xff0d));
    assert_eq!(for_key("escape", false), Some(0xff1b));
    assert_eq!(for_key("backspace", false), Some(0xff08));
    assert_eq!(for_key("tab", false), Some(0xff09));
    assert_eq!(for_key("space", false), Some(0x20));
    assert_eq!(for_key("left", false), Some(0xff51));
    assert_eq!(for_key("f1", false), Some(0xffbe));
    assert_eq!(for_key("f12", false), Some(0xffc9));
    assert_eq!(for_key("delete", false), Some(0xffff));
    assert_eq!(for_key("-", true), Some(0x5f));
    assert_eq!(for_key("nonsense", false), None);
}

/// The time limit is for the handshake only. On Windows it used to stay on
/// (it was cleared on a clone of the socket) and ended an idle console.
#[test]
fn an_idle_guest_keeps_its_console_after_the_handshake() {
    let limit = Duration::from_millis(300);
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let t = thread::spawn(move || {
        serve_handshake(&mut server);
        thread::sleep(limit * 3);
        server.write_all(&[2]).unwrap(); // Bell
        server
    });
    let mut c = Client::connect_within(client, limit).unwrap();
    assert_eq!(c.read_message().unwrap(), ServerMessage::Bell);
    drop(t.join().unwrap());
}

#[test]
fn a_display_that_never_answers_times_out() {
    let (_server, client) = vo_vnc::socket::pair().unwrap();
    let end = Client::connect_within(client, Duration::from_millis(100));
    assert!(matches!(end, Err(VncError::TimedOut)));
}

#[test]
fn asks_for_a_desktop_size_only_once_the_server_takes_it() {
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let t = thread::spawn(move || {
        serve_handshake(&mut server);
        read_n(&mut server, 20);
        let head = read_n(&mut server, 4);
        read_n(
            &mut server,
            4 * u16::from_be_bytes([head[2], head[3]]) as usize,
        );
        // ExtendedDesktopSize, sent by the server for itself: the same
        // 4x2 screen, one screen with id 7 and flags 3.
        let mut m = vec![0u8, 0];
        m.extend(1u16.to_be_bytes());
        m.extend([0, 0, 0, 0, 0, 4, 0, 2]);
        m.extend((-308i32).to_be_bytes());
        m.extend([1, 0, 0, 0]);
        m.extend(7u32.to_be_bytes());
        m.extend([0, 0, 0, 0, 0, 4, 0, 2]);
        m.extend(3u32.to_be_bytes());
        server.write_all(&m).unwrap();
        // SetDesktopSize 1280x800, keeping the screen's id and flags.
        let mut want = vec![251, 0];
        want.extend(1280u16.to_be_bytes());
        want.extend(800u16.to_be_bytes());
        want.extend([1, 0]);
        want.extend(7u32.to_be_bytes());
        want.extend([0, 0, 0, 0]);
        want.extend(1280u16.to_be_bytes());
        want.extend(800u16.to_be_bytes());
        want.extend(3u32.to_be_bytes());
        assert_eq!(read_n(&mut server, want.len()), want);
        // The guest took it: a layout at the new size.
        let mut m = vec![0u8, 0];
        m.extend(1u16.to_be_bytes());
        m.extend([0, 1, 0, 0]);
        m.extend(1280u16.to_be_bytes());
        m.extend(800u16.to_be_bytes());
        m.extend((-308i32).to_be_bytes());
        m.extend([1, 0, 0, 0]);
        m.extend(7u32.to_be_bytes());
        m.extend([0, 0, 0, 0]);
        m.extend(1280u16.to_be_bytes());
        m.extend(800u16.to_be_bytes());
        m.extend(3u32.to_be_bytes());
        server.write_all(&m).unwrap();
    });
    let mut c = Client::connect(client).unwrap();
    let input = c.input();
    assert!(!input.can_set_desktop_size());
    assert!(
        !input.set_desktop_size(1280, 800).unwrap(),
        "nothing is sent before the server says it takes it"
    );
    // The same size: nothing to redraw.
    assert_eq!(c.read_message().unwrap(), ServerMessage::Update(vec![]));
    assert!(input.can_set_desktop_size());
    assert!(input.set_desktop_size(1280, 800).unwrap());
    let ServerMessage::Update(rects) = c.read_message().unwrap() else {
        panic!("expected the new layout")
    };
    assert_eq!(rects.len(), 1);
    assert_eq!(rects[0].data, RectData::DesktopSize);
    assert_eq!((c.width(), c.height()), (1280, 800));
    t.join().unwrap();
}

#[test]
fn stops_asking_for_sizes_once_the_server_refuses_one() {
    let (mut server, client) = vo_vnc::socket::pair().unwrap();
    let layout = |why: u16, status: u16| {
        let mut m = vec![0u8, 0];
        m.extend(1u16.to_be_bytes());
        m.extend(why.to_be_bytes());
        m.extend(status.to_be_bytes());
        m.extend([0, 4, 0, 2]);
        m.extend((-308i32).to_be_bytes());
        m.extend([1, 0, 0, 0]);
        m.extend(0u32.to_be_bytes());
        m.extend([0, 0, 0, 0, 0, 4, 0, 2]);
        m.extend(0u32.to_be_bytes());
        m
    };
    let t = thread::spawn(move || {
        serve_handshake(&mut server);
        read_n(&mut server, 20);
        let head = read_n(&mut server, 4);
        read_n(
            &mut server,
            4 * u16::from_be_bytes([head[2], head[3]]) as usize,
        );
        server.write_all(&layout(0, 0)).unwrap();
        // Forwarded to the guest (QEMU's answer): still asking.
        read_n(&mut server, 24);
        server.write_all(&layout(1, 4)).unwrap();
        // SetDesktopSize, refused: "resize is administratively prohibited".
        read_n(&mut server, 24);
        server.write_all(&layout(1, 1)).unwrap();
        // A layout the server sends for itself later changes nothing.
        server.write_all(&layout(0, 0)).unwrap();
    });
    let mut c = Client::connect(client).unwrap();
    let input = c.input();
    c.read_message().unwrap();
    assert!(input.set_desktop_size(1280, 800).unwrap());
    c.read_message().unwrap();
    assert!(input.can_set_desktop_size(), "forwarded isn't refused");
    assert!(input.set_desktop_size(1280, 800).unwrap());
    c.read_message().unwrap();
    assert!(
        !input.can_set_desktop_size(),
        "refused once, not asked again"
    );
    c.read_message().unwrap();
    assert!(!input.can_set_desktop_size());
    assert!(!input.set_desktop_size(1280, 800).unwrap());
    t.join().unwrap();
}
