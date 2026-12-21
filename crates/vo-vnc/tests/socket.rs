//! The local socket pair consoles and tunnels use: a UNIX socket pair on
//! Linux and macOS, loopback TCP on Windows. Either way it carries bytes
//! both ways and its ends can be cloned for a reader and a writer.

use std::io::{Read, Write};

#[test]
fn a_socket_pair_carries_bytes_both_ways() {
    let (mut a, mut b) = vo_vnc::socket::pair().unwrap();
    a.write_all(b"ping").unwrap();
    let mut buf = [0; 4];
    b.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"ping");
    let mut writer = b.try_clone().unwrap();
    writer.write_all(b"pong").unwrap();
    a.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"pong");
    // Closing one end ends the other's reads.
    drop(writer);
    drop(b);
    assert_eq!(a.read(&mut buf).unwrap(), 0);
}
