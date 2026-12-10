//! The sound card side: a callback that takes samples from the ring
//! buffer, applies volume and balance, and feeds the analysis tap. It never
//! allocates or locks; settings arrive through atomics.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};

/// Shared between the player, the decoder thread and the output.
pub struct Shared {
    volume: AtomicU32,
    balance: AtomicU32,
    pub paused: AtomicBool,
    /// Set by the decoder to drop everything buffered (seek, stop).
    pub flush: AtomicBool,
    /// Frames taken from the ring (played or flushed).
    pub frames_read: AtomicU64,
    pub underruns: AtomicU64,
    pub rate: AtomicU32,
    /// New EQ settings for the output to take up.
    pub eq: std::sync::Mutex<Option<crate::EqSettings>>,
    /// Crossfade length, read by the decoder.
    pub crossfade_ms: AtomicU32,
}

impl Shared {
    pub fn new() -> Shared {
        Shared {
            volume: AtomicU32::new(0.8f32.to_bits()),
            balance: AtomicU32::new(0f32.to_bits()),
            paused: AtomicBool::new(true),
            flush: AtomicBool::new(false),
            frames_read: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            rate: AtomicU32::new(48000),
            eq: std::sync::Mutex::new(None),
            crossfade_ms: AtomicU32::new(0),
        }
    }
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }
    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed)
    }
    pub fn balance(&self) -> f32 {
        f32::from_bits(self.balance.load(Ordering::Relaxed))
    }
    pub fn set_balance(&self, b: f32) {
        self.balance.store(b.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed)
    }
}

/// Where the sound goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutputKind {
    /// The system's default output device.
    Device,
    /// Nowhere, at the pace of a real device (tests and headless runs).
    Null,
    /// Nowhere, as fast as possible (tests).
    NullFast,
}

struct Tap {
    shared: Arc<Shared>,
    ring: rtrb::Consumer<f32>,
    analysis: rtrb::Producer<f32>,
    limiter: Limiter,
    eq: crate::eq::Equalizer,
}

/// Eases loud peaks down instead of cutting them off flat (which is what
/// makes heavy bass crackle and strain speakers): the level drops at once
/// to keep peaks under `CEILING`, holds a twentieth of a second (longer
/// than the deepest bass wave, so the next peak needs no squeeze) for as
/// long as the music stays that loud, then comes back over a quarter second.
struct Limiter {
    gain: f32,
    release: f32,
    hold: u32,
    held: u32,
}

/// About -1 dB: a little room below full scale.
const CEILING: f32 = 0.89;

impl Limiter {
    fn new(rate: u32) -> Limiter {
        Limiter { gain: 1.0, release: 1.0 - (-1.0 / (0.25 * rate as f32)).exp(), hold: rate / 20, held: 0 }
    }

    #[inline]
    fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let peak = l.abs().max(r.abs()) * self.gain;
        if peak > CEILING {
            self.gain *= CEILING / peak;
            self.held = self.hold;
        } else if peak > CEILING * 0.9 {
            // Still loud: coming back now would only squeeze the next peak flat.
            self.held = self.hold;
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            self.gain += (1.0 - self.gain) * self.release;
        }
        (l * self.gain, r * self.gain)
    }
}

impl Tap {
    /// Fills `out` (interleaved, `channels` per frame) with up to its length
    /// in frames.
    #[inline]
    fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T], channels: usize) {
        let s = &self.shared;
        if s.flush.load(Ordering::Acquire) {
            let n = self.ring.slots();
            if let Ok(chunk) = self.ring.read_chunk(n) {
                chunk.commit_all();
            }
            s.frames_read.fetch_add((n / 2) as u64, Ordering::AcqRel);
            s.flush.store(false, Ordering::Release);
        }
        // Never waits: a change held up now is taken on the next callback.
        if let Some(eq) = s.eq.try_lock().ok().and_then(|mut e| e.take()) {
            self.eq.set(eq);
        }
        let silence = T::from_sample(0.0f32);
        if s.paused.load(Ordering::Relaxed) {
            out.iter_mut().for_each(|o| *o = silence);
            return;
        }
        let vol = s.volume();
        let vol = vol * vol; // the slider feels linear to the ear
        let bal = s.balance();
        let (gl, gr) = (vol * (1.0 - bal.max(0.0)), vol * (1.0 + bal.min(0.0)));
        let mut played = 0u64;
        let mut starved = false;
        for frame in out.chunks_mut(channels) {
            let (l, r) = match (self.ring.pop(), self.ring.pop()) {
                (Ok(l), Ok(r)) => {
                    played += 1;
                    (l, r)
                }
                _ => {
                    starved = true;
                    (0.0, 0.0)
                }
            };
            let mut lr = [l, r];
            self.eq.process(&mut lr);
            let [l, r] = lr;
            let _ = self.analysis.push((l + r) * 0.5);
            let (l, r) = self.limiter.run(l * gl, r * gr);
            if channels == 1 {
                frame[0] = T::from_sample((l + r) * 0.5);
            } else {
                frame[0] = T::from_sample(l);
                frame[1] = T::from_sample(r);
                frame[2..].iter_mut().for_each(|o| *o = silence);
            }
        }
        if played > 0 {
            s.frames_read.fetch_add(played, Ordering::AcqRel);
            if starved {
                s.underruns.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// How long the output stays open after playback stops or pauses.
const REST_AFTER: Duration = Duration::from_secs(5);

/// Starts the output; returns its sample rate. The stream lives on its
/// own thread for the life of the program.
pub fn start(kind: OutputKind, shared: Arc<Shared>, ring: rtrb::Consumer<f32>, analysis: rtrb::Producer<f32>) -> anyhow::Result<u32> {
    let mut tap = Tap { shared: shared.clone(), ring, analysis, limiter: Limiter::new(48000), eq: crate::eq::Equalizer::new(48000, Default::default()) };
    if kind != OutputKind::Device {
        let rate = 48000;
        shared.rate.store(rate, Ordering::Relaxed);
        std::thread::Builder::new().name("gamp-null-output".into()).spawn(move || null_output(tap, rate, kind == OutputKind::NullFast))?;
        return Ok(rate);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let shared_out = shared.clone();
    std::thread::Builder::new().name("gamp-output".into()).spawn(move || {
        let result = (|| -> anyhow::Result<(cpal::Stream, u32)> {
            let host = cpal::default_host();
            let device = host.default_output_device().ok_or_else(|| anyhow::anyhow!("no sound output device"))?;
            let config = device.default_output_config()?;
            let rate = config.sample_rate();
            let channels = config.channels() as usize;
            tap.limiter = Limiter::new(rate);
            tap.eq.set_rate(rate);
            let mut stream_config: cpal::StreamConfig = config.config();
            // About 20 ms per callback: responsive, gentle on the CPU.
            stream_config.buffer_size = cpal::BufferSize::Default;
            macro_rules! build {
                ($t:ty) => {{
                    let mut tap = tap;
                    device.build_output_stream(
                        stream_config,
                        move |data: &mut [$t], _| tap.fill(data, channels),
                        |e| log::warn!("audio output: {e}"),
                        None,
                    )?
                }};
            }
            let stream = match config.sample_format() {
                cpal::SampleFormat::F32 => build!(f32),
                cpal::SampleFormat::I16 => build!(i16),
                cpal::SampleFormat::U16 => build!(u16),
                cpal::SampleFormat::I32 => build!(i32),
                cpal::SampleFormat::F64 => build!(f64),
                other => anyhow::bail!("unsupported output format {other:?}"),
            };
            stream.play()?;
            Ok((stream, rate))
        })();
        match result {
            Ok((stream, rate)) => {
                let _ = tx.send(Ok(rate));
                // An open output keeps the computer awake (macOS and Windows
                // both count it as playing), so it rests while nothing plays.
                let (mut on, mut active) = (true, Instant::now());
                loop {
                    std::thread::park_timeout(Duration::from_millis(50));
                    // A flush (stop, seek, new track) needs the output to take it.
                    if !shared_out.paused.load(Ordering::Relaxed) || shared_out.flush.load(Ordering::Acquire) {
                        active = Instant::now();
                    }
                    let want = active.elapsed() < REST_AFTER;
                    if want != on {
                        let r = if want { stream.play() } else { stream.pause() };
                        if let Err(e) = r {
                            log::warn!("audio output: {e}");
                        }
                        on = want;
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(Err(e));
            }
        }
    })?;
    let rate = rx.recv()??;
    shared.rate.store(rate, Ordering::Relaxed);
    Ok(rate)
}

fn null_output(mut tap: Tap, rate: u32, fast: bool) {
    let block = (rate / 100) as usize; // 10 ms
    let mut buf = vec![0f32; block * 2];
    loop {
        tap.fill(&mut buf, 2);
        std::thread::sleep(if fast { Duration::from_micros(200) } else { Duration::from_millis(10) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bass note far over full scale comes out under it, with no flat tops.
    #[test]
    fn the_limiter_eases_peaks_under_full_scale() {
        let mut lim = Limiter::new(48000);
        let mut top = 0f32;
        let mut flat = 0;
        let mut last = 0f32;
        for i in 0..48000 {
            let x = 1.8 * (std::f32::consts::TAU * 50.0 * i as f32 / 48000.0).sin();
            let (y, _) = lim.run(x, x);
            top = top.max(y.abs());
            if i > 4800 && y == last {
                flat += 1;
            }
            last = y;
        }
        assert!(top <= CEILING + 1e-3, "{top}");
        assert!(flat < 10, "{flat} samples held flat");
        // Quiet music passes untouched.
        let mut lim = Limiter::new(48000);
        assert_eq!(lim.run(0.5, -0.4), (0.5, -0.4));
    }
}
