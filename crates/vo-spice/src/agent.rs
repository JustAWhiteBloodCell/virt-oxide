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

use shakenfist_spice_protocol::constants::main_client;
use shakenfist_spice_protocol::constants::vd_agent::{
    VD_AGENT_ANNOUNCE_CAPABILITIES, VD_AGENT_CAP_MONITORS_CONFIG, VD_AGENT_CAP_MOUSE_STATE,
    VD_AGENT_CAP_REPLY, VD_AGENT_MONITORS_CONFIG,
};
use shakenfist_spice_protocol::messages::WireType;
use shakenfist_spice_protocol::messages::vd_agent::{
    AnnounceCapabilities, MonConfig, MonitorsConfig, VdAgentMessageHeader,
};

use crate::wire::Sender;

#[derive(Default)]
pub(crate) struct Agent {
    /// The main channel, while the agent is up.
    sender: Option<Sender>,
    /// Messages the server lets us send it now.
    tokens: u32,
    caps_sent: bool,
    /// The guest's screen, and what the agent was last told.
    size: Option<(u32, u32)>,
    told: Option<(u32, u32)>,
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
        self.caps_sent = false;
        self.told = None;
        self.flush();
    }

    pub(crate) fn stop(&mut self) {
        self.sender = None;
    }

    pub(crate) fn add_tokens(&mut self, n: u32) {
        self.tokens = self.tokens.saturating_add(n);
        self.flush();
    }

    /// The guest's screen is now `width`x`height`.
    pub(crate) fn resized(&mut self, width: u32, height: u32) {
        self.size = Some((width, height));
        self.flush();
    }

    fn flush(&mut self) {
        if self.sender.is_none() {
            return;
        }
        if !self.caps_sent && self.tokens > 0 {
            let mut caps = AnnounceCapabilities {
                request: 1,
                caps: Vec::new(),
            };
            for c in [
                VD_AGENT_CAP_MOUSE_STATE,
                VD_AGENT_CAP_MONITORS_CONFIG,
                VD_AGENT_CAP_REPLY,
            ] {
                caps.set_capability(c);
            }
            let mut body = Vec::new();
            caps.write(&mut body);
            if !self.send(VD_AGENT_ANNOUNCE_CAPABILITIES, &body) {
                return;
            }
            self.caps_sent = true;
        }
        if let Some((width, height)) = self.size
            && self.told != self.size
            && self.tokens > 0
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
            if self.send(VD_AGENT_MONITORS_CONFIG, &body) {
                self.told = self.size;
            }
        }
    }

    fn send(&mut self, kind: u32, body: &[u8]) -> bool {
        let Some(main) = &self.sender else {
            return false;
        };
        let mut msg = Vec::with_capacity(VdAgentMessageHeader::SIZE + body.len());
        VdAgentMessageHeader::new(kind, body.len() as u32).write(&mut msg);
        msg.extend_from_slice(body);
        if main.send(main_client::AGENT_DATA, &msg).is_err() {
            self.sender = None;
            return false;
        }
        self.tokens -= 1;
        true
    }
}
