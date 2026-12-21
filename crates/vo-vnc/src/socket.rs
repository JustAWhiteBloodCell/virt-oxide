//! The local stream a console or serial port talks over.
//!
//! On Linux and macOS it's a UNIX socket: libvirt hands us one for a local
//! display, and `pair()` joins two ends for ssh tunnels and the fakes. Windows
//! has no socket pairs in `std` (and libvirt can't pass it a descriptor), so
//! there the pair is two ends of a loopback TCP connection.

#[cfg(unix)]
pub type Socket = std::os::unix::net::UnixStream;

#[cfg(not(unix))]
pub type Socket = std::net::TcpStream;

/// Two connected ends.
#[cfg(unix)]
pub fn pair() -> std::io::Result<(Socket, Socket)> {
    Socket::pair()
}

/// Two connected ends, over loopback.
#[cfg(not(unix))]
pub fn pair() -> std::io::Result<(Socket, Socket)> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let ours = Socket::connect(listener.local_addr()?)?;
    let (theirs, _) = listener.accept()?;
    ours.set_nodelay(true)?;
    theirs.set_nodelay(true)?;
    Ok((ours, theirs))
}
