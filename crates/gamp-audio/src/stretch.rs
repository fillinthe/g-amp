//! Playback speed that keeps the pitch, for podcasts and audiobooks
//! (WSOLA: Hann-windowed frames overlap-added at 50%, each one taken from
//! where the input best continues the last). Passes audio straight through
//! at 1.0x.

use std::f32::consts::TAU;

/// Coarse search step, in frames: the mono downmix is box-summed by this
/// much, then the best match is refined at full resolution.
const STEP: usize = 4;

pub struct Stretch {
    speed: f32,
    /// Frames between output frames (half a window).
    half: usize,
    /// How far, in frames, the search looks either side of the nominal spot.
    seek: usize,
    window: Vec<f32>,
    /// Buffered input, interleaved; `buf[0]` is input frame `base`.
    buf: Vec<f32>,
    base: usize,
    /// Start of the last frame taken from the input.
    prev: Option<usize>,
    /// Where the next frame would start with no search.
    next: f64,
    /// Second half of the last frame, already windowed.
    tail: Vec<f32>,
    out: Vec<f32>,
    target: Vec<f32>,
    region: Vec<f32>,
    target_dec: Vec<f32>,
    region_dec: Vec<f32>,
}

impl Stretch {
    /// Stereo at `rate` Hz.
    pub fn new(rate: u32) -> Stretch {
        let round4 = |frames: u32| ((frames as usize) / STEP * STEP).max(STEP);
        let half = round4(rate * 12 / 1000); // 24 ms windows
        let seek = round4(rate / 100); // ±10 ms
        let n = half * 2;
        let window = (0..n).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).collect();
        Stretch {
            speed: 1.0,
            half,
            seek,
            window,
            buf: Vec::new(),
            base: 0,
            prev: None,
            next: 0.0,
            tail: vec![0.0; n],
            out: vec![0.0; n],
            target: Vec::new(),
            region: Vec::new(),
            target_dec: Vec::new(),
            region_dec: Vec::new(),
        }
    }

    /// 0.5 to 3.0; the next frame uses it.
    pub fn set_speed(&mut self, speed: f32) {
        let s = if speed.is_finite() { speed.clamp(0.5, 3.0) } else { 1.0 };
        self.speed = if (s - 1.0).abs() < 1e-3 { 1.0 } else { s };
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// At 1.0x with nothing buffered: `push` hands the input on untouched.
    pub fn is_passthrough(&self) -> bool {
        self.speed == 1.0 && self.prev.is_none() && self.buf.is_empty()
    }

    /// Feeds interleaved stereo; `emit` gets the sped-up audio as it is ready.
    pub fn push(&mut self, input: &[f32], mut emit: impl FnMut(&[f32])) {
        if self.speed == 1.0 {
            // Back to normal: the last frame's tail and the samples it fades
            // into sum to the input itself, so carry on from there unwindowed.
            let from = self.prev.map_or(self.base, |p| p + self.half) - self.base;
            if from * 2 < self.buf.len() {
                emit(&self.buf[from * 2..]);
            }
            self.reset();
            emit(input);
            return;
        }
        self.buf.extend_from_slice(input);
        let n = self.half * 2;
        loop {
            let nominal = self.next.round() as usize;
            let (lo, hi) = match self.prev {
                Some(_) => (nominal.saturating_sub(self.seek).max(self.base), nominal + self.seek),
                None => (nominal, nominal),
            };
            if self.base + self.buf.len() / 2 < hi + n {
                break;
            }
            let c = match self.prev {
                Some(p) => self.best_match(p + self.half, lo, hi),
                None => {
                    // First frame: fade in against itself, so it starts at full level.
                    let ci = nominal - self.base;
                    for i in 0..self.half * 2 {
                        self.tail[i] = self.window[self.half + i / 2] * self.buf[ci * 2 + i];
                    }
                    nominal
                }
            };
            let ci = c - self.base;
            for i in 0..self.half * 2 {
                let w = i / 2;
                self.out[i] = self.tail[i] + self.window[w] * self.buf[ci * 2 + i];
                self.tail[i] = self.window[self.half + w] * self.buf[(ci + self.half) * 2 + i];
            }
            emit(&self.out[..self.half * 2]);
            self.prev = Some(c);
            self.next += self.half as f64 * self.speed as f64;
        }
        // Keep what the next frame's search and target can still reach.
        let keep = match self.prev {
            Some(p) => (p + self.half).min((self.next.round() as usize).saturating_sub(self.seek)),
            None => self.base,
        };
        let keep = keep.max(self.base);
        self.buf.drain(..(keep - self.base) * 2);
        self.base = keep;
    }

    /// Drops buffered audio (seek, flush). Back to passthrough if at 1.0x.
    pub fn reset(&mut self) {
        self.buf.clear();
        self.base = 0;
        self.prev = None;
        self.next = 0.0;
    }

    /// Start of the frame in `lo..=hi` whose first half best matches the
    /// input at `target` (where the last frame naturally continues).
    fn best_match(&mut self, target: usize, lo: usize, hi: usize) -> usize {
        let mono = |buf: &[f32], from: usize, len: usize, into: &mut Vec<f32>| {
            into.clear();
            into.extend(buf[from * 2..(from + len) * 2].chunks_exact(2).map(|f| f[0] + f[1]));
        };
        let decimate = |from: &[f32], into: &mut Vec<f32>| {
            into.clear();
            into.extend(from.chunks_exact(STEP).map(|c| c.iter().sum::<f32>()));
        };
        mono(&self.buf, target - self.base, self.half, &mut self.target);
        mono(&self.buf, lo - self.base, hi - lo + self.half, &mut self.region);
        decimate(&self.target, &mut self.target_dec);
        decimate(&self.region, &mut self.region_dec);

        let coarse = (0..=(hi - lo) / STEP)
            .map(|k| (k * STEP, score(&self.target_dec, &self.region_dec[k..])))
            .fold((0, f32::MIN), |best, cand| if cand.1 > best.1 { cand } else { best })
            .0;
        let fine = (coarse.saturating_sub(STEP - 1)..=(coarse + STEP - 1).min(hi - lo))
            .map(|off| (off, score(&self.target, &self.region[off..])))
            .fold((coarse, f32::MIN), |best, cand| if cand.1 > best.1 { cand } else { best })
            .0;
        lo + fine
    }
}

/// Normalized cross-correlation of `t` with the start of `c`.
fn score(t: &[f32], c: &[f32]) -> f32 {
    let (dot, energy) = t.iter().zip(c).fold((0.0, 0.0), |(d, e), (a, b)| (d + a * b, e + b * b));
    dot / (energy + 1e-9f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48000;

    fn sine(seconds: f32, amp: f32) -> Vec<f32> {
        let frames = (RATE as f32 * seconds) as usize;
        (0..frames)
            .flat_map(|i| {
                let v = (TAU * 440.0 * i as f32 / RATE as f32).sin() * amp;
                [v, v]
            })
            .collect()
    }

    fn run(s: &mut Stretch, input: &[f32], out: &mut Vec<f32>) {
        for chunk in input.chunks(2 * 1000) {
            s.push(chunk, |o| out.extend_from_slice(o));
        }
    }

    fn max_jump(out: &[f32]) -> f32 {
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn stretch_normal_speed_is_bit_exact() {
        let mut s = Stretch::new(RATE);
        assert!(s.is_passthrough());
        let input: Vec<f32> = (0..10_000).map(|i| ((i * 7919) % 1000) as f32 / 1000.0 - 0.5).collect();
        let mut out = Vec::new();
        run(&mut s, &input, &mut out);
        assert_eq!(out, input);

        // From another speed back to 1.0: passthrough again.
        s.set_speed(1.5);
        assert!(!s.is_passthrough() && s.speed() == 1.5);
        run(&mut s, &input, &mut Vec::new());
        s.set_speed(1.0);
        run(&mut s, &[0.25, -0.25], &mut Vec::new());
        assert!(s.is_passthrough());
        let mut out = Vec::new();
        run(&mut s, &input, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn stretch_keeps_length_pitch_and_smoothness() {
        let input = sine(10.0, 0.5);
        for speed in [1.5f32, 0.75] {
            let mut s = Stretch::new(RATE);
            s.set_speed(speed);
            let mut out = Vec::new();
            run(&mut s, &input, &mut out);
            let frames = out.len() / 2;
            let want = input.len() as f32 / 2.0 / speed;
            assert!((frames as f32 / want - 1.0).abs() < 0.02, "{speed}x: {frames} frames, want {want}");

            let left: Vec<f32> = out.iter().step_by(2).copied().collect();
            let crossings = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            let hz = crossings as f32 / (frames as f32 / RATE as f32);
            assert!((hz / 440.0 - 1.0).abs() < 0.02, "{speed}x: {hz} Hz");

            let jump = max_jump(&out);
            assert!(jump < 0.1, "{speed}x: jump {jump}");
        }
    }

    #[test]
    fn stretch_speed_changes_without_clicks() {
        let input = sine(6.0, 0.5);
        let second = 2 * RATE as usize;
        let mut s = Stretch::new(RATE);
        let mut out = Vec::new();
        for (speed, part) in [(1.0, 0..second), (1.5, second..3 * second), (0.75, 3 * second..5 * second), (1.0, 5 * second..6 * second)] {
            s.set_speed(speed);
            run(&mut s, &input[part], &mut out);
        }
        assert!(s.is_passthrough());
        let jump = max_jump(&out);
        assert!(jump < 0.1, "jump {jump}");
    }

    #[test]
    fn stretch_is_cheap() {
        let input = sine(60.0, 0.5);
        let mut s = Stretch::new(RATE);
        s.set_speed(2.0);
        let mut frames = 0;
        let start = std::time::Instant::now();
        for chunk in input.chunks(2 * 1024) {
            s.push(chunk, |o| frames += o.len() / 2);
        }
        let took = start.elapsed();
        eprintln!("60 s of stereo at 2.0x: {took:?}, {frames} frames out");
        assert!(frames > 0);
        // Debug builds are far slower; only time the release build.
        if !cfg!(debug_assertions) {
            assert!(took.as_secs_f32() < 0.5, "{took:?}");
        }
    }
}
