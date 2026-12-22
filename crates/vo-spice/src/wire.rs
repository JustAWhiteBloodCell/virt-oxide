//! One SPICE channel over a socket: the link handshake, message framing,
//! and the housekeeping every channel shares (acks, pings, notifies).

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use vo_vnc::socket::Socket;

use shakenfist_spice_protocol::constants::{
    AUTH_MECHANISM_SPICE, ChannelType, SpiceError, capabilities,
};
use shakenfist_spice_protocol::link::{SpiceLinkMess, SpiceLinkReply, encrypt_password};
use shakenfist_spice_protocol::messages::{ReceiveBuffer, make_message};

use crate::Error;

/// Common to every channel, client and server side.
const SET_ACK: u16 = 3;
const PING: u16 = 4;
const WAIT_FOR_CHANNELS: u16 = 5;
const DISCONNECTING: u16 = 6;
const NOTIFY: u16 = 7;
const ACK_SYNC: u16 = 1;
const ACK: u16 = 2;
const PONG: u16 = 3;

/// The largest message we accept (a full-HD raw bitmap is ~8 MiB).
const MAX_MESSAGE: usize = 64 << 20;

/// Sends on a channel; cloneable so the UI thread can send input while
/// the channel's own thread reads.
#[derive(Clone)]
pub struct Sender(Arc<Mutex<Socket>>);

impl Sender {
    pub fn send(&self, kind: u16, payload: &[u8]) -> Result<(), Error> {
        let msg = make_message(kind, payload);
        let mut s = self.0.lock().map_err(|_| Error::Closed)?;
        s.write_all(&msg)?;
        Ok(())
    }
}

pub struct Channel {
    reader: Socket,
    sender: Sender,
    buf: ReceiveBuffer,
    ack_window: u32,
    unacked: u32,
    /// Descriptors the server passed alongside its messages (SPICE OpenGL
    /// hands over GPU buffers this way), oldest first.
    fds: std::collections::VecDeque<Fd>,
}

#[cfg(unix)]
pub type Fd = std::os::fd::OwnedFd;
#[cfg(not(unix))]
pub type Fd = ();

impl Channel {
    /// Links `stream` as channel `kind`/`id` of session `connection_id`
    /// (0 for the main channel) and authenticates with an empty ticket:
    /// libvirt hands over its sockets with auth already skipped.
    pub fn link(
        mut stream: Socket,
        connection_id: u32,
        kind: ChannelType,
        id: u8,
        channel_caps: u32,
    ) -> Result<Self, Error> {
        let mess = SpiceLinkMess::new(
            connection_id,
            kind,
            id,
            capabilities::DEFAULT_COMMON,
            channel_caps,
        );
        stream.write_all(&mess.serialize())?;
        let mut header = [0u8; 16];
        stream.read_exact(&mut header)?;
        if &header[..4] != b"REDQ" {
            return Err(Error::NotSpice);
        }
        let size = u32::from_le_bytes(header[12..16].try_into().expect("4 bytes")) as usize;
        if size > 4096 {
            return Err(Error::Protocol(format!("link reply of {size} bytes")));
        }
        let mut reply = header.to_vec();
        reply.resize(16 + size, 0);
        stream.read_exact(&mut reply[16..])?;
        let reply = SpiceLinkReply::parse(&reply).map_err(|e| Error::Protocol(e.to_string()))?;
        if reply.error != SpiceError::Ok {
            return Err(Error::Refused(format!("{:?}", reply.error)));
        }
        stream.write_all(&AUTH_MECHANISM_SPICE.to_le_bytes())?;
        let ticket =
            encrypt_password(&reply.pub_key, "").map_err(|e| Error::Protocol(e.to_string()))?;
        stream.write_all(&ticket)?;
        let mut result = [0u8; 4];
        stream.read_exact(&mut result)?;
        let code = u32::from_le_bytes(result);
        if code != 0 {
            return Err(Error::Refused(format!("{:?}", SpiceError::from_u32(code))));
        }
        let writer = stream.try_clone()?;
        Ok(Self {
            reader: stream,
            sender: Sender(Arc::new(Mutex::new(writer))),
            buf: ReceiveBuffer::new(),
            ack_window: 0,
            unacked: 0,
            fds: Default::default(),
        })
    }

    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }

    pub fn send(&self, kind: u16, payload: &[u8]) -> Result<(), Error> {
        self.sender.send(kind, payload)
    }

    /// The next message for this channel's own handler, after answering
    /// acks and pings. `Err(Closed)` when the server hangs up.
    pub fn next(&mut self) -> Result<(u16, Vec<u8>), Error> {
        loop {
            let msg = loop {
                if let Some(m) = self
                    .buf
                    .take_message(MAX_MESSAGE)
                    .map_err(|e| Error::Protocol(e.to_string()))?
                {
                    break m;
                }
                let mut chunk = [0u8; 256 * 1024];
                let n = read_with_fds(&mut self.reader, &mut chunk, &mut self.fds)?;
                if n == 0 {
                    return Err(Error::Closed);
                }
                self.buf.extend_from_slice(&chunk[..n]);
            };
            let kind = msg.header.message_type;
            let body = msg.payload();
            if self.ack_window > 0 {
                self.unacked += 1;
                if self.unacked >= self.ack_window {
                    self.unacked = 0;
                    self.send(ACK, &[])?;
                }
            }
            match kind {
                SET_ACK if body.len() >= 8 => {
                    self.ack_window = u32::from_le_bytes(body[4..8].try_into().expect("4 bytes"));
                    self.unacked = 0;
                    self.send(ACK_SYNC, &body[..4])?;
                }
                PING if body.len() >= 12 => self.send(PONG, &body[..12])?,
                DISCONNECTING => return Err(Error::Closed),
                NOTIFY | WAIT_FOR_CHANNELS | SET_ACK | PING => {}
                _ => return Ok((kind, body.to_vec())),
            }
        }
    }

    /// How long `next` waits before `Err(TimedOut)`; `None` waits forever.
    /// Set on the very handle that reads: on Windows a timeout set on a
    /// `try_clone` of a socket doesn't apply to the original.
    pub fn set_read_timeout(&self, timeout: Option<std::time::Duration>) {
        // Best effort: macOS refuses socket options once the peer has closed.
        let _ = self.reader.set_read_timeout(timeout);
    }

    /// The descriptor the server passes right after the message just
    /// returned (a GL scanout's GPU buffer). spice-server sends it on its
    /// own with one filler byte, which this reads past.
    pub fn read_passed_fd(&mut self) -> Result<Option<Fd>, Error> {
        while self.buf.is_empty() {
            let mut chunk = [0u8; 256 * 1024];
            let n = read_with_fds(&mut self.reader, &mut chunk, &mut self.fds)?;
            if n == 0 {
                return Err(Error::Closed);
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
        let rest = self.buf.unconsumed()[1..].to_vec();
        self.buf = ReceiveBuffer::new();
        self.buf.extend_from_slice(&rest);
        Ok(self.fds.pop_front())
    }

    /// The oldest descriptor the server passed and nobody took yet.
    pub fn take_fd(&mut self) -> Option<Fd> {
        self.fds.pop_front()
    }

    /// Hangs up both directions.
    pub fn shutdown_handle(&self) -> Option<Socket> {
        self.reader.try_clone().ok()
    }
}

/// Received descriptors close on exec where the kernel can do it at once.
#[cfg(target_os = "linux")]
const RECV_FLAGS: libc::c_int = libc::MSG_CMSG_CLOEXEC;
#[cfg(all(unix, not(target_os = "linux")))]
const RECV_FLAGS: libc::c_int = 0;

/// Reads like `Read::read`, keeping any descriptors passed with the bytes.
#[cfg(unix)]
pub fn read_with_fds(
    s: &mut Socket,
    buf: &mut [u8],
    fds: &mut std::collections::VecDeque<Fd>,
) -> std::io::Result<usize> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    // Room for a few descriptors (a multi-plane buffer passes up to four).
    let mut space = [0u64; 16];
    // SAFETY: msghdr is plain data; zeroed is a valid empty header.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = space.as_mut_ptr().cast();
    msg.msg_controllen = std::mem::size_of_val(&space) as _;
    let n = loop {
        // SAFETY: msg points at live buffers sized as declared above.
        let n = unsafe { libc::recvmsg(s.as_raw_fd(), &mut msg, RECV_FLAGS) };
        if n >= 0 {
            break n as usize;
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e);
        }
    };
    // SAFETY: walking the control messages recvmsg just filled in.
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(c).cast::<libc::c_int>();
                let len = (*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                for i in 0..len / std::mem::size_of::<libc::c_int>() {
                    let fd = std::ptr::read_unaligned(data.add(i));
                    fds.push_back(std::os::fd::OwnedFd::from_raw_fd(fd));
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
    }
    Ok(n)
}

#[cfg(not(unix))]
pub fn read_with_fds(
    s: &mut Socket,
    buf: &mut [u8],
    _fds: &mut std::collections::VecDeque<Fd>,
) -> std::io::Result<usize> {
    s.read(buf)
}

/// Sends `bytes` with `fds` passed alongside (the server side of SPICE
/// OpenGL, for the fake).
#[cfg(target_os = "linux")]
pub fn send_with_fds(
    s: &Socket,
    bytes: &[u8],
    fds: &[std::os::fd::BorrowedFd<'_>],
) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let mut iov = libc::iovec {
        iov_base: bytes.as_ptr() as *mut _,
        iov_len: bytes.len(),
    };
    let mut space = [0u64; 16];
    // SAFETY: as in read_with_fds; the control buffer holds up to 16 fds.
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        let len = std::mem::size_of_val(fds) as u32;
        msg.msg_control = space.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(len) as _;
        let c = libc::CMSG_FIRSTHDR(&msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(len) as _;
        let data = libc::CMSG_DATA(c).cast::<libc::c_int>();
        for (i, fd) in fds.iter().enumerate() {
            std::ptr::write_unaligned(data.add(i), fd.as_raw_fd());
        }
        let n = libc::sendmsg(s.as_raw_fd(), &msg, 0);
        if n < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // The rest, if the kernel took only part.
        let mut w = s;
        std::io::Write::write_all(&mut w, &bytes[n as usize..])?;
    }
    Ok(())
}
