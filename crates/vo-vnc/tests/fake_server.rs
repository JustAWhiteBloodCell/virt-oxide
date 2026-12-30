//! The fake desktop that the fake hypervisor serves, driven by the real client.

use std::time::Duration;

use vo_vnc::fake::{FakeDesktop, Input};
use vo_vnc::{Client, Framebuffer, ServerMessage, keysym};

fn next_update(c: &mut Client, fb: &mut Framebuffer) {
    match c.read_message().unwrap() {
        ServerMessage::Update(rects) => rects.iter().for_each(|r| fb.apply(r)),
        other => panic!("expected an update, got {other:?}"),
    }
}

#[test]
fn serves_its_desktop_and_reacts_to_typing() {
    let (server, client) = vo_vnc::socket::pair().unwrap();
    let desktop = FakeDesktop::new("win11-dev", 64, 48);
    let input = desktop.input_log();
    let expected = desktop.framebuffer();
    desktop.serve(server);

    let mut c = Client::connect(client).unwrap();
    assert_eq!((c.width(), c.height(), c.name()), (64, 48, "win11-dev"));

    let mut fb = Framebuffer::new(64, 48);
    c.request_update(false).unwrap();
    next_update(&mut c, &mut fb);
    assert_eq!(fb, expected, "a full update paints the whole desktop");

    // An incremental request waits for a change; typing makes one.
    c.request_update(true).unwrap();
    c.key(true, 0x61).unwrap();
    c.key(false, 0x61).unwrap();
    next_update(&mut c, &mut fb);
    assert_ne!(fb, expected, "the typed key shows up on screen");

    c.pointer(1, 10, 20).unwrap();
    c.key(true, keysym::RETURN).unwrap();
    // Input is logged in order, once the server has read it.
    let want = vec![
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
            x: 10,
            y: 20,
        },
        Input::Key {
            down: true,
            keysym: keysym::RETURN,
        },
    ];
    for _ in 0..200 {
        if *input.lock().unwrap() == want {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(*input.lock().unwrap(), want);
}

#[test]
fn the_server_thread_ends_when_the_client_hangs_up() {
    let (server, client) = vo_vnc::socket::pair().unwrap();
    let handle = FakeDesktop::new("vm", 8, 8).serve(server);
    drop(Client::connect(client).unwrap());
    handle.join().unwrap();
}

#[test]
fn a_resizable_desktop_changes_to_the_size_asked_for() {
    let (server, client) = vo_vnc::socket::pair().unwrap();
    let desktop = FakeDesktop::new("arch", 64, 48).resizable();
    let input = desktop.input_log();
    desktop.serve(server);

    let mut c = Client::connect(client).unwrap();
    let mut fb = Framebuffer::new(64, 48);
    c.request_update(false).unwrap();
    next_update(&mut c, &mut fb); // the layout
    next_update(&mut c, &mut fb); // the picture
    assert!(c.input().can_set_desktop_size());

    assert!(c.input().set_desktop_size(100, 60).unwrap());
    c.request_update(true).unwrap();
    next_update(&mut c, &mut fb);
    assert_eq!((c.width(), c.height()), (100, 60));
    assert_eq!((fb.width(), fb.height()), (100, 60));
    c.request_update(false).unwrap();
    next_update(&mut c, &mut fb);
    assert_eq!(fb, FakeDesktop::new("arch", 100, 60).framebuffer());
    assert_eq!(
        *input.lock().unwrap(),
        vec![Input::DesktopSize { w: 100, h: 60 }]
    );
}

#[test]
fn a_fixed_desktop_never_offers_a_size() {
    let (server, client) = vo_vnc::socket::pair().unwrap();
    FakeDesktop::new("win", 64, 48).serve(server);
    let mut c = Client::connect(client).unwrap();
    let mut fb = Framebuffer::new(64, 48);
    c.request_update(false).unwrap();
    next_update(&mut c, &mut fb);
    assert!(!c.input().can_set_desktop_size());
}
