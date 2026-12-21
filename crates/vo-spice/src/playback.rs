//! The playback channel: the guest's sound, as raw 16-bit PCM handed to
//! whatever plays it on the host.

use std::sync::Arc;

use shakenfist_spice_protocol::constants::{
    ChannelType, audio_data_mode, audio_fmt, capabilities, playback_server,
};
use shakenfist_spice_protocol::messages::WireType;
use shakenfist_spice_protocol::messages::{
    PlaybackMode, PlaybackMute, PlaybackPacketRef, PlaybackStart, PlaybackVolume,
};
use vo_vnc::socket::Socket;

use crate::Error;
use crate::wire::Channel;

/// What the guest's sound card is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum Sound {
    /// The server took the playback channel: the VM has a sound card
    /// whose sound will come here.
    Linked,
    /// Sound starts: interleaved signed 16-bit samples follow, `rate`
    /// frames a second, `channels` samples a frame.
    Start { rate: u32, channels: u16 },
    /// The next samples, interleaved.
    Samples(Vec<i16>),
    /// The guest stopped playing.
    Stop,
    /// The guest's own volume control, 0 to 1.
    Volume(f32),
    /// The guest's own mute switch.
    Mute(bool),
}

/// Where the guest's sound goes.
pub type SoundSink = Arc<dyn Fn(Sound) + Send + Sync>;

/// Links the playback channel and passes its sound to `sink` until the
/// server hangs up.
pub(crate) fn run(stream: Socket, session: u32, sink: &SoundSink) -> Result<(), Error> {
    // No codec caps: the server then sends raw PCM, which needs no
    // decoder. VOLUME: QEMU leaves the guest's volume to the client.
    let mut ch = Channel::link(
        stream,
        session,
        ChannelType::Playback,
        0,
        capabilities::PLAYBACK_VOLUME,
    )?;
    sink(Sound::Linked);
    let mut raw = true;
    let mut playing = false;
    loop {
        let (kind, body) = ch.next()?;
        match kind {
            playback_server::MODE => {
                if let Ok(m) = PlaybackMode::decode(&body) {
                    raw = m.mode == audio_data_mode::RAW;
                }
            }
            playback_server::START => {
                let Ok(s) = PlaybackStart::decode(&body) else {
                    continue;
                };
                playing = s.format == audio_fmt::S16 && (1..=8).contains(&s.channels);
                if playing {
                    sink(Sound::Start {
                        rate: s.frequency,
                        channels: s.channels as u16,
                    });
                }
            }
            playback_server::DATA if playing && raw => {
                if let Ok(p) = PlaybackPacketRef::decode(&body) {
                    let pcm = p
                        .data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| i16::from_le_bytes(*b))
                        .collect();
                    sink(Sound::Samples(pcm));
                }
            }
            playback_server::STOP => {
                if std::mem::take(&mut playing) {
                    sink(Sound::Stop);
                }
            }
            playback_server::VOLUME => {
                if let Ok(v) = PlaybackVolume::decode(&body)
                    && let Some(&first) = v.volumes.first()
                {
                    sink(Sound::Volume(f32::from(first) / f32::from(u16::MAX)));
                }
            }
            playback_server::MUTE => {
                if let Ok(m) = PlaybackMute::decode(&body) {
                    sink(Sound::Mute(m.mute));
                }
            }
            _ => {}
        }
    }
}
