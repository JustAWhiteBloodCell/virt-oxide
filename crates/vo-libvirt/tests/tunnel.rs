//! Remote consoles: libvirt can't pass a display socket over ssh, so the
//! console goes through `ssh -W` to the VNC port on the remote host.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;

use vo_libvirt::tunnel::{
    SshTarget, TunnelError, display_address, open_tunnel_with, tunnel_args, vnc_address,
};

#[test]
fn ssh_targets_come_from_libvirt_uris() {
    assert_eq!(
        SshTarget::from_uri("qemu+ssh://will@homelab:2222/system?keyfile=/home/will/.ssh/id_lab"),
        Some(SshTarget {
            user: Some("will".into()),
            host: "homelab".into(),
            port: Some(2222),
            keyfile: Some("/home/will/.ssh/id_lab".into()),
        })
    );
    assert_eq!(
        SshTarget::from_uri("qemu+ssh://[fd00::5]/system"),
        Some(SshTarget {
            user: None,
            host: "fd00::5".into(),
            port: None,
            keyfile: None,
        })
    );
    assert_eq!(SshTarget::from_uri("qemu:///system"), None);
    assert_eq!(SshTarget::from_uri("qemu+tcp://nas/system"), None);
}

#[test]
fn ssh_arguments_forward_stdio_to_the_vnc_port() {
    let t = SshTarget::from_uri("qemu+ssh://will@homelab:2222/system?keyfile=/k").unwrap();
    assert_eq!(
        tunnel_args(&t, "127.0.0.1", 5901),
        [
            "-o",
            "BatchMode=yes",
            "-p",
            "2222",
            "-i",
            "/k",
            "-W",
            "127.0.0.1:5901",
            "will@homelab",
        ]
    );
    let t = SshTarget::from_uri("qemu+ssh://[fd00::5]/system").unwrap();
    assert_eq!(
        tunnel_args(&t, "::1", 5900),
        ["-o", "BatchMode=yes", "-W", "[::1]:5900", "fd00::5"]
    );
}

const LIVE: &str = r#"<domain type='kvm'><name>k3s-node-1</name><devices>
  <graphics type='vnc' port='5901' autoport='yes' listen='0.0.0.0'>
    <listen type='address' address='0.0.0.0'/>
  </graphics></devices></domain>"#;

#[test]
fn the_vnc_address_comes_from_the_live_xml() {
    // Listening everywhere includes loopback, which the tunnel uses.
    assert_eq!(vnc_address(LIVE).unwrap(), ("127.0.0.1".into(), 5901));
    let lan = LIVE.replace("0.0.0.0", "192.168.1.20");
    assert_eq!(vnc_address(&lan).unwrap(), ("192.168.1.20".into(), 5901));
    let v6 = LIVE.replace("0.0.0.0", "::");
    assert_eq!(vnc_address(&v6).unwrap(), ("::1".into(), 5901));

    let spice = LIVE.replace("type='vnc'", "type='spice'");
    assert_eq!(
        vnc_address(&spice),
        Err(TunnelError::NotVnc("spice".into()))
    );
    // SPICE first, VNC second (a SPICE VM with a VNC display added).
    let both = LIVE.replace(
        "<devices>",
        "<devices><graphics type='spice' port='5900'><listen type='address' address='127.0.0.1'/></graphics>",
    );
    assert_eq!(vnc_address(&both).unwrap(), ("127.0.0.1".into(), 5901));
    let socket = r#"<domain><devices><graphics type='vnc' port='-1'>
        <listen type='socket' socket='/run/libvirt/qemu/vnc.sock'/></graphics></devices></domain>"#;
    assert!(matches!(
        vnc_address(socket),
        Err(TunnelError::UnixSocket(_))
    ));
    let none = "<domain><devices/></domain>";
    assert_eq!(vnc_address(none), Err(TunnelError::NoGraphics));
}

#[test]
fn a_local_only_display_says_why_ssh_cant_reach_it() {
    // The router VM: SPICE with listen type none never gets a port.
    let live = r#"<domain><devices><graphics type='spice'>
        <listen type='none'/><image compression='off'/></graphics></devices></domain>"#;
    let err = display_address(live, "spice").unwrap_err();
    assert_eq!(err, TunnelError::LocalOnly);
    assert!(err.to_string().contains("local connections only"));
}

/// A stand-in for ssh that relays stdio to a local socket, so the tunnel
/// can be exercised without an ssh server.
#[test]
fn the_tunnel_relays_a_vnc_session() {
    let dir = std::env::temp_dir().join(format!("vo-tunnel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("vnc.sock");
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).unwrap();
    let script = dir.join("fake-ssh");
    let mut f = std::fs::File::create(&script).unwrap();
    // Python, not nc: whether `nc -U` exists depends on the distro.
    write!(
        f,
        r#"#!/usr/bin/env python3
import os, socket, sys, threading
s = socket.socket(socket.AF_UNIX)
s.connect({sock:?})
def up():
    while (b := os.read(0, 65536)):
        s.sendall(b)
    s.shutdown(socket.SHUT_WR)
threading.Thread(target=up, daemon=True).start()
while (b := s.recv(65536)):
    os.write(1, b)
"#,
        sock = sock.display().to_string()
    )
    .unwrap();
    drop(f);
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    std::thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        vo_vnc::fake::FakeDesktop::new("k3s-node-1", 32, 24).serve(s);
    });
    let t = SshTarget::from_uri("qemu+ssh://homelab/system").unwrap();
    let stream = open_tunnel_with(script.to_str().unwrap(), &t, "127.0.0.1", 5901).unwrap();
    let c = vo_vnc::Client::connect(stream).unwrap();
    assert_eq!((c.name(), c.width()), ("k3s-node-1", 32));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Relays a TCP connection to a fake VNC desktop that only speaks over a
/// UNIX socket, as bhyve's VNC server would be reached over TCP.
fn fake_vnc_over_tcp(name: &'static str, w: u16, h: u16) -> (u16, vo_vnc::Framebuffer) {
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let desktop = vo_vnc::fake::FakeDesktop::new(name, w, h);
    let fb = desktop.framebuffer();
    std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let (ours, theirs) = vo_vnc::socket::pair().unwrap();
        desktop.serve(theirs);
        let (mut a, mut b) = (tcp.try_clone().unwrap(), ours.try_clone().unwrap());
        std::thread::spawn(move || std::io::copy(&mut a, &mut b));
        let (mut a, mut b) = (ours, tcp);
        let _ = std::io::copy(&mut a, &mut b);
    });
    (port, fb)
}

#[test]
fn tcp_vnc_servers_are_relayed_like_libvirts_socket() {
    let (port, _) = fake_vnc_over_tcp("bhyve-vm", 40, 30);
    let stream = vo_libvirt::tunnel::open_tcp("127.0.0.1", port).unwrap();
    let c = vo_vnc::Client::connect(stream).unwrap();
    assert_eq!((c.name(), c.width(), c.height()), ("bhyve-vm", 40, 30));
}

#[test]
fn closed_tcp_ports_are_reported() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    // The listener is gone: nothing answers.
    assert!(vo_libvirt::tunnel::open_tcp("127.0.0.1", port).is_err());
}

#[test]
fn a_vnc_frame_makes_a_screenshot() {
    let (port, fb) = fake_vnc_over_tcp("bhyve-vm", 40, 30);
    let stream = vo_libvirt::tunnel::open_tcp("127.0.0.1", port).unwrap();
    let shot = vo_libvirt::screenshot_over_vnc(stream).unwrap();
    assert_eq!(shot.mime, "image/x-portable-pixmap");
    let header = b"P6\n40 30\n255\n";
    assert_eq!(&shot.data[..header.len()], header);
    assert_eq!(shot.data.len(), header.len() + 40 * 30 * 3);
    // Pixel (5, 7) in RGB order.
    let [b, g, r, _] = fb.pixel(5, 7);
    let i = header.len() + (7 * 40 + 5) * 3;
    assert_eq!(&shot.data[i..i + 3], &[r, g, b]);
}

#[test]
fn bhyve_vnc_address_from_its_live_xml() {
    // As libvirt's bhyve driver reports a running VM's framebuffer.
    let xml = "<domain type='bhyve'><name>alpine</name><devices>\
        <graphics type='vnc' port='5900' autoport='yes' listen='127.0.0.1'>\
        <listen type='address' address='127.0.0.1'/></graphics>\
        <video><model type='gop' heads='1' primary='yes'/></video></devices></domain>";
    assert_eq!(vnc_address(xml), Ok(("127.0.0.1".into(), 5900)));
}
