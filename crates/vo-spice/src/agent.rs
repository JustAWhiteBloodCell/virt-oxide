//! The guest agent (spice-vdagent), reached through the main channel.
//!
//! When the guest runs the agent, the server hands client-mode pointer
//! positions to it rather than to a tablet, and the agent places them by
//! the monitor layout the client reports. virt-viewer always reports it; a
//! client that doesn't leaves the agent guessing from its own idea of the
//! screen, which is off under display scaling. So once the agent is up we
//! announce our capabilities and send the guest's screen as one monitor at
//! its current size, which changes nothing in the guest but where the
//! pointer lands.
//!
//! The agent also shares the clipboard, text only: when the guest copies,
//! it offers ("grabs"), we ask for the text, and it arrives as
//! [`crate::Event::GuestClipboard`]; when the host copies, we offer, and
//! the agent asks when something in the guest pastes.
//!
//! Agent messages travel in chunks of at most 2 KiB of AGENT_DATA, each
//! costing a token the server hands out; chunks wait in a queue for tokens.

use std::collections::VecDeque;

use shakenfist_spice_protocol::constants::main_client;
use shakenfist_spice_protocol::constants::vd_agent::{
    VD_AGENT_ANNOUNCE_CAPABILITIES, VD_AGENT_CAP_CLIPBOARD_BY_DEMAND, VD_AGENT_CAP_MONITORS_CONFIG,
    VD_AGENT_CAP_MOUSE_STATE, VD_AGENT_CAP_REPLY, VD_AGENT_CLIPBOARD, VD_AGENT_CLIPBOARD_GRAB,
    VD_AGENT_CLIPBOARD_REQUEST, VD_AGENT_CLIPBOARD_UTF8_TEXT, VD_AGENT_MAX_DATA_SIZE,
    VD_AGENT_MONITORS_CONFIG,
};
use shakenfist_spice_protocol::messages::WireType;
use shakenfist_spice_protocol::messages::vd_agent::{
    AnnounceCapabilities, MonConfig, MonitorsConfig, VdAgentMessageHeader,
};

use crate::wire::Sender;

/// What an agent message asks of the session.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reply {
    None,
    /// The guest copied this text.
    GuestClipboard(String),
}

#[derive(Default)]
pub(crate) struct Agent {
    /// The main channel, while the agent is up.
    sender: Option<Sender>,
    /// Messages the server lets us send it now.
    tokens: u32,
    /// AGENT_DATA bodies waiting for tokens.
    queue: VecDeque<Vec<u8>>,
    caps_sent: bool,
    /// The guest's screen, and what the agent was last told.
    size: Option<(u32, u32)>,
    told: Option<(u32, u32)>,
    /// The size the console asked for, which wins over the guest's own.
    wanted: Option<(u32, u32)>,
    /// Agent data received so far, cut into whole messages.
    incoming: Vec<u8>,
    /// Text the host copied, given to the guest when it pastes.
    host_text: Option<String>,
    /// Text the guest copied last, so it isn't offered straight back.
    guest_text: Option<String>,
}

impl Agent {
    /// The agent is up (at connect, or when it starts later): start talking.
    pub(crate) fn start(&mut self, main: Sender, tokens: u32) {
        // We take whatever the agent sends, so give it unlimited tokens.
        if main
            .send(main_client::AGENT_START, &u32::MAX.to_le_bytes())
            .is_err()
        {
            return;
        }
        self.sender = Some(main);
        self.tokens = tokens;
        self.queue.clear();
        self.incoming.clear();
        self.caps_sent = false;
        self.told = None;
        self.flush();
    }

    /// Whether the agent is up, so it can resize the guest.
    pub(crate) fn is_up(&self) -> bool {
        self.sender.is_some()
    }

    pub(crate) fn stop(&mut self) {
        self.sender = None;
        self.queue.clear();
    }

    pub(crate) fn add_tokens(&mut self, n: u32) {
        self.tokens = self.tokens.saturating_add(n);
        self.flush();
    }

    /// The guest's screen is now `width`x`height`. Until the console asks
    /// for a size of its own, that is the layout the agent hears.
    pub(crate) fn resized(&mut self, width: u32, height: u32) {
        if self.wanted.is_none() {
            self.size = Some((width, height));
            self.flush();
        }
    }

    /// The console wants the guest's screen to be `width`x`height`: the
    /// agent hears it as the monitor layout and resizes the guest.
    pub(crate) fn want(&mut self, width: u32, height: u32) {
        self.wanted = Some((width, height));
        self.size = Some((width, height));
        self.flush();
    }

    /// The host copied `text`: offer it to the guest.
    pub(crate) fn host_copied(&mut self, text: &str) {
        if self.guest_text.as_deref() == Some(text) || self.host_text.as_deref() == Some(text) {
            return;
        }
        self.host_text = Some(text.to_owned());
        self.message(
            VD_AGENT_CLIPBOARD_GRAB,
            &VD_AGENT_CLIPBOARD_UTF8_TEXT.to_le_bytes(),
        );
        self.drain();
    }

    /// A chunk of AGENT_DATA from the server.
    pub(crate) fn data(&mut self, chunk: &[u8]) -> Vec<Reply> {
        self.incoming.extend_from_slice(chunk);
        let mut out = Vec::new();
        while self.incoming.len() >= VdAgentMessageHeader::SIZE {
            let size =
                u32::from_le_bytes(self.incoming[16..20].try_into().expect("4 bytes")) as usize;
            if self.incoming.len() < VdAgentMessageHeader::SIZE + size {
                break;
            }
            let msg: Vec<u8> = self
                .incoming
                .drain(..VdAgentMessageHeader::SIZE + size)
                .collect();
            let kind = u32::from_le_bytes(msg[4..8].try_into().expect("4 bytes"));
            out.push(self.handle(kind, &msg[VdAgentMessageHeader::SIZE..]));
        }
        self.drain();
        out
    }

    fn handle(&mut self, kind: u32, body: &[u8]) -> Reply {
        let word = |i: usize| {
            body.get(i..i + 4)
                .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
        };
        match kind {
            VD_AGENT_CLIPBOARD_GRAB => {
                // Any text type will do; we ask for UTF-8.
                let offers_text =
                    (0..body.len() / 4).any(|i| word(i * 4) == Some(VD_AGENT_CLIPBOARD_UTF8_TEXT));
                if offers_text {
                    self.message(
                        VD_AGENT_CLIPBOARD_REQUEST,
                        &VD_AGENT_CLIPBOARD_UTF8_TEXT.to_le_bytes(),
                    );
                }
                Reply::None
            }
            VD_AGENT_CLIPBOARD if word(0) == Some(VD_AGENT_CLIPBOARD_UTF8_TEXT) => {
                let text = String::from_utf8_lossy(&body[4..])
                    .trim_end_matches('\0')
                    .to_owned();
                self.guest_text = Some(text.clone());
                self.host_text = None;
                Reply::GuestClipboard(text)
            }
            VD_AGENT_CLIPBOARD_REQUEST if word(0) == Some(VD_AGENT_CLIPBOARD_UTF8_TEXT) => {
                if let Some(text) = self.host_text.clone() {
                    let mut b = VD_AGENT_CLIPBOARD_UTF8_TEXT.to_le_bytes().to_vec();
                    b.extend_from_slice(text.as_bytes());
                    self.message(VD_AGENT_CLIPBOARD, &b);
                }
                Reply::None
            }
            _ => Reply::None,
        }
    }

    fn flush(&mut self) {
        if self.sender.is_none() {
            return;
        }
        if !self.caps_sent {
            let mut caps = AnnounceCapabilities {
                request: 1,
                caps: Vec::new(),
            };
            for c in [
                VD_AGENT_CAP_MOUSE_STATE,
                VD_AGENT_CAP_MONITORS_CONFIG,
                VD_AGENT_CAP_REPLY,
                VD_AGENT_CAP_CLIPBOARD_BY_DEMAND,
            ] {
                caps.set_capability(c);
            }
            let mut body = Vec::new();
            caps.write(&mut body);
            self.message(VD_AGENT_ANNOUNCE_CAPABILITIES, &body);
            self.caps_sent = true;
        }
        if let Some((width, height)) = self.size
            && self.told != self.size
        {
            let mut body = Vec::new();
            MonitorsConfig {
                flags: 0,
                monitors: vec![MonConfig {
                    height,
                    width,
                    depth: 32,
                    x: 0,
                    y: 0,
                }],
                physical_sizes: Vec::new(),
            }
            .write(&mut body);
            self.message(VD_AGENT_MONITORS_CONFIG, &body);
            self.told = self.size;
        }
        self.drain();
    }

    /// Queues one agent message, cut into AGENT_DATA chunks.
    fn message(&mut self, kind: u32, body: &[u8]) {
        if self.sender.is_none() {
            return;
        }
        let mut msg = Vec::with_capacity(VdAgentMessageHeader::SIZE + body.len());
        VdAgentMessageHeader::new(kind, body.len() as u32).write(&mut msg);
        msg.extend_from_slice(body);
        for chunk in msg.chunks(VD_AGENT_MAX_DATA_SIZE as usize) {
            self.queue.push_back(chunk.to_vec());
        }
    }

    /// Sends queued chunks while there are tokens for them.
    fn drain(&mut self) {
        while self.tokens > 0
            && let Some(chunk) = self.queue.front()
        {
            let Some(main) = &self.sender else {
                return;
            };
            if main.send(main_client::AGENT_DATA, chunk).is_err() {
                self.stop();
                return;
            }
            self.queue.pop_front();
            self.tokens -= 1;
        }
    }
}
