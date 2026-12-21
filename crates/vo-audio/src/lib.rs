//! Plays a VM's sound on the host.
//!
//! The guest's sound arrives as interleaved 16-bit samples in its own
//! format (usually 48 kHz stereo). A [`Buffer`] turns them into the
//! output device's format, and a [`Speaker`] plays it on the host's
//! default output device through cpal (ALSA, which PipeWire and
//! PulseAudio serve, on Linux; CoreAudio on macOS; WASAPI on Windows).

use std::collections::VecDeque;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// How much sound may wait to be played before the oldest is dropped, in
/// seconds: enough to ride over a hiccup, short enough to stay in step
/// with the picture.
pub const MAX_DELAY: f32 = 0.2;

/// The guest's sound turned into the output device's format, waiting to
/// be played.
#[derive(Debug, Clone)]
pub struct Buffer {
    from_rate: u32,
    from_channels: u16,
    to_rate: u32,
    to_channels: u16,
    /// Where the next output frame falls between the last two input
    /// frames, for resampling.
    pos: f64,
    /// The last input frame, to resample across pushes.
    last: Vec<f32>,
    out: VecDeque<f32>,
    volume: f32,
    muted: bool,
}

impl Buffer {
    /// A buffer for a device playing `rate` frames a second of `channels`.
    pub fn new(rate: u32, channels: u16) -> Self {
        Self {
            from_rate: rate,
            from_channels: channels,
            to_rate: rate.max(1),
            to_channels: channels.max(1),
            pos: 0.,
            last: Vec::new(),
            out: VecDeque::new(),
            volume: 1.,
            muted: false,
        }
    }

    /// The guest's sound from now on is `rate` frames a second of
    /// `channels`. Anything still waiting is dropped.
    pub fn start(&mut self, rate: u32, channels: u16) {
        self.from_rate = rate.max(1);
        self.from_channels = channels.max(1);
        self.pos = 0.;
        self.last.clear();
        self.out.clear();
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0., 1.);
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Output samples waiting to be played.
    pub fn len(&self) -> usize {
        self.out.len()
    }

    pub fn is_empty(&self) -> bool {
        self.out.is_empty()
    }

    /// Takes the guest's next interleaved samples.
    pub fn push(&mut self, pcm: &[i16]) {
        let from = self.from_channels as usize;
        let step = f64::from(self.from_rate) / f64::from(self.to_rate);
        for frame in pcm.chunks_exact(from) {
            let frame: Vec<f32> = frame.iter().map(|&s| f32::from(s) / 32768.).collect();
            if self.from_rate == self.to_rate {
                self.emit(&frame);
                continue;
            }
            if self.last.is_empty() {
                // Output starts from the first frame on.
                self.last = frame;
                continue;
            }
            // Output frames between the last input frame and this one.
            while self.pos < 1. {
                let t = self.pos as f32;
                let mixed: Vec<f32> = (0..from)
                    .map(|c| self.last[c] + (frame[c] - self.last[c]) * t)
                    .collect();
                self.emit(&mixed);
                self.pos += step;
            }
            self.pos -= 1.;
            self.last = frame;
        }
        let max = (MAX_DELAY * self.to_rate as f32) as usize * self.to_channels as usize;
        if self.out.len() > max {
            let extra = self.out.len() - max;
            self.out.drain(..extra);
        }
    }

    /// One frame in the device's channels: the same channels where both
    /// have them, mono mixed from the first two, and stereo repeated into
    /// any further speakers.
    fn emit(&mut self, frame: &[f32]) {
        let to = self.to_channels as usize;
        if to == 1 && frame.len() > 1 {
            self.out.push_back((frame[0] + frame[1]) / 2.);
            return;
        }
        for c in 0..to {
            self.out.push_back(frame[c % frame.len()]);
        }
    }

    /// Fills `out` with the next samples at the guest's volume, and
    /// silence once there are none.
    pub fn fill(&mut self, out: &mut [f32]) {
        let gain = if self.muted { 0. } else { self.volume };
        for s in out {
            *s = self.out.pop_front().unwrap_or(0.) * gain;
        }
    }
}

/// What the guest's sound card does, as the console hears it.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Start { rate: u32, channels: u16 },
    Samples(Vec<i16>),
    Stop,
    Volume(f32),
    Mute(bool),
}

/// Plays one VM's sound on the host's default output device. Nothing is
/// opened until the guest starts playing, and the device is let go a
/// little after it stops. Without a device the sound is dropped.
#[derive(Clone)]
pub struct Speaker {
    tx: mpsc::Sender<Command>,
}

impl Default for Speaker {
    fn default() -> Self {
        Self::new()
    }
}

impl Speaker {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("vo-audio".into())
            .spawn(move || run(&rx));
        Self { tx }
    }

    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }
}

/// How long a stopped guest keeps the device open, in case it plays again.
const LINGER: Duration = Duration::from_secs(2);

fn run(rx: &mpsc::Receiver<Command>) {
    let mut out: Option<Output> = None;
    let mut stopped = false;
    let mut volume = 1.;
    let mut muted = false;
    loop {
        let c = match rx.recv_timeout(LINGER) {
            Ok(c) => c,
            Err(RecvTimeoutError::Timeout) => {
                if stopped && out.as_ref().is_none_or(|o| o.idle()) {
                    out = None;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match c {
            Command::Start { rate, channels } => {
                stopped = false;
                if out.is_none() {
                    out = Output::open();
                }
                if let Some(o) = &out {
                    let mut b = o.buffer.lock().expect("sound buffer");
                    b.start(rate, channels);
                    b.set_volume(volume);
                    b.set_muted(muted);
                }
            }
            Command::Samples(pcm) => {
                if let Some(o) = &out {
                    o.buffer.lock().expect("sound buffer").push(&pcm);
                }
            }
            Command::Stop => stopped = true,
            Command::Volume(v) => {
                volume = v;
                if let Some(o) = &out {
                    o.buffer.lock().expect("sound buffer").set_volume(v);
                }
            }
            Command::Mute(m) => {
                muted = m;
                if let Some(o) = &out {
                    o.buffer.lock().expect("sound buffer").set_muted(m);
                }
            }
        }
    }
}

/// An open output stream and the buffer it plays from.
struct Output {
    buffer: Arc<Mutex<Buffer>>,
    _stream: cpal::Stream,
}

impl Output {
    fn open() -> Option<Self> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let device = cpal::default_host().default_output_device()?;
        let supported = device.default_output_config().ok()?;
        let config: cpal::StreamConfig = supported.config();
        let buffer = Arc::new(Mutex::new(Buffer::new(config.sample_rate, config.channels)));
        let b = buffer.clone();
        let err = |e| log::warn!("sound output: {e}");
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(
                config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    b.lock().expect("sound buffer").fill(data);
                },
                err,
                None,
            ),
            cpal::SampleFormat::I16 => {
                let mut scratch = Vec::new();
                device.build_output_stream(
                    config,
                    move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                        scratch.resize(data.len(), 0.);
                        b.lock().expect("sound buffer").fill(&mut scratch);
                        for (d, s) in data.iter_mut().zip(&scratch) {
                            *d = (s.clamp(-1., 1.) * 32767.) as i16;
                        }
                    },
                    err,
                    None,
                )
            }
            other => {
                log::warn!("sound output: unsupported sample format {other}");
                return None;
            }
        }
        .map_err(|e| log::warn!("sound output: {e}"))
        .ok()?;
        stream.play().ok()?;
        Some(Self {
            buffer,
            _stream: stream,
        })
    }

    fn idle(&self) -> bool {
        self.buffer.lock().expect("sound buffer").is_empty()
    }
}
