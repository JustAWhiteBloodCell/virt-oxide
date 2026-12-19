//! One SPICE channel over a socket: the link handshake, message framing,
//! and the housekeeping every channel shares (acks, pings, notifies).

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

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
pub struct Sender(Arc<Mutex<UnixStream>>);

impl Sender {
    pub fn send(&self, kind: u16, payload: &[u8]) -> Result<(), Error> {
        let msg = make_message(kind, payload);
        let mut s = self.0.lock().map_err(|_| Error::Closed)?;
        s.write_all(&msg)?;
        Ok(())
    }
}

pub struct Channel {
    reader: UnixStream,
    sender: Sender,
    buf: ReceiveBuffer,
    ack_window: u32,
    unacked: u32,
}

impl Channel {
    /// Links `stream` as channel `kind`/`id` of session `connection_id`
    /// (0 for the main channel) and authenticates with an empty ticket:
    /// libvirt hands over its sockets with auth already skipped.
    pub fn link(
        mut stream: UnixStream,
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
                let n = self.reader.read(&mut chunk)?;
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

    /// Hangs up both directions.
    pub fn shutdown_handle(&self) -> Option<UnixStream> {
        self.reader.try_clone().ok()
    }
}
