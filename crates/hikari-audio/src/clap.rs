//! Two claps, told apart from speech, music and typing.
//!
//! A clap is a sudden, bright burst that dies away within about a tenth of a
//! second. Two of them between an eighth of a second and 0.7 seconds apart,
//! with quiet before the first and after the second, make a double clap.
//!
//! - Sudden: a frame much louder than the room and than the frame before.
//! - Bright: most of its energy high up, where the sample-to-sample change
//!   is large; voices and most music sit lower.
//! - Short: within 120 ms it falls to under a third of its peak. A spoken
//!   "t" or "k" is sudden and bright too, but a vowel follows it.
//! - Alone: anything loud just before, between or after (talking, typing a
//!   sentence, a third clap) and it doesn't count.

/// Samples per analysis frame: 8 ms at 16 kHz.
const FRAME: usize = 128;
/// Frames per second.
const FPS: f32 = 16_000.0 / FRAME as f32;

fn frames(seconds: f32) -> u64 {
    (seconds * FPS).round() as u64
}

/// How much louder than the room before it (the quieter of the two frames
/// before, so a clap that starts partway through a frame still counts).
const SUDDEN: f32 = 3.0;
/// It must fall under this share of its peak...
const DECAY_TO: f32 = 0.35;
/// ...within this long.
const DECAY_WITHIN: f32 = 0.15;
/// Between the two claps.
const GAP_MIN: f32 = 0.1;
const GAP_MAX: f32 = 0.8;
/// Quiet before the first, and after the second.
const QUIET_BEFORE: f32 = 0.25;
const QUIET_AFTER: f32 = 0.4;
/// After a clap, how long its echo in the room may ring on.
const RING: f32 = 0.3;
/// Sound only counts as noise once it has gone on this many frames without
/// turning into a clap: the first sliver of a clap is not noise.
const ONSET: u64 = 2;

/// The default `voice.clap_sensitivity`.
pub const DEFAULT_SENSITIVITY: f32 = 0.6;

/// What a clap must be, from how sensitive to be (0 to 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// How much louder than the room (in amplitude).
    pub over_floor: f32,
    /// Its loudest sample, at least.
    pub min_peak: f32,
    /// Sample-to-sample change over level: about 0.4 at 1 kHz, 0.77 at 2 kHz.
    pub bright: f32,
    /// How much over the room a frame must be to count as other noise that
    /// spoils a double clap.
    pub noise: f32,
}

impl Limits {
    pub fn new(sensitivity: f32) -> Self {
        let s = sensitivity.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * s;
        Self { over_floor: lerp(14.0, 5.0), min_peak: lerp(0.2, 0.02), bright: lerp(0.6, 0.3), noise: lerp(3.0, 8.0) }
    }
}

#[derive(Debug, Clone, Copy)]
struct Burst {
    start: u64,
    peak: f32,
}

#[derive(Debug)]
pub struct ClapDetector {
    limits: Limits,
    pending: Vec<f32>,
    frame: u64,
    floor: f32,
    prev: f32,
    prev2: f32,
    /// Loud frames not (yet) part of a clap: (first, last).
    noisy: Option<(u64, u64)>,
    /// A burst being watched to see if it dies away like a clap.
    burst: Option<Burst>,
    /// Claps so far, in a run with nothing else loud between.
    claps: Vec<u64>,
    /// The last frame with sound that wasn't part of a clap.
    last_noise: Option<u64>,
    /// A clap's echo may still be dying away until this frame.
    ring_until: u64,
}

impl Default for ClapDetector {
    fn default() -> Self {
        Self::new(DEFAULT_SENSITIVITY)
    }
}

impl ClapDetector {
    pub fn new(sensitivity: f32) -> Self {
        Self {
            limits: Limits::new(sensitivity),
            pending: Vec::new(),
            frame: 0,
            floor: 0.003,
            prev: 0.0,
            prev2: 0.0,
            noisy: None,
            burst: None,
            claps: Vec::new(),
            last_noise: None,
            ring_until: 0,
        }
    }

    /// Forget everything heard (while Hikari makes a sound itself).
    pub fn reset(&mut self) {
        self.burst = None;
        self.noisy = None;
        self.claps.clear();
        self.last_noise = Some(self.frame);
    }

    /// Feed 16 kHz audio; true when a double clap has just been heard.
    pub fn feed(&mut self, audio: &[f32]) -> bool {
        self.pending.extend_from_slice(audio);
        let mut heard = false;
        let mut at = 0;
        while self.pending.len() - at >= FRAME {
            let f: Vec<f32> = self.pending[at..at + FRAME].to_vec();
            heard |= self.frame(&f);
            at += FRAME;
        }
        self.pending.drain(..at);
        heard
    }

    fn frame(&mut self, f: &[f32]) -> bool {
        self.frame += 1;
        let now = self.frame;
        let rms = (f.iter().map(|s| s * s).sum::<f32>() / f.len() as f32).sqrt();
        let peak = f.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let diff = (f.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / (f.len() - 1) as f32).sqrt();
        let bright = if rms > 0.0 { diff / rms } else { 0.0 };
        let before = self.prev.min(self.prev2);
        self.prev2 = self.prev;
        self.prev = rms;
        let l = self.limits;

        if let Some(b) = self.burst {
            if rms < b.peak * DECAY_TO {
                // It died away: a clap.
                self.burst = None;
                self.ring_until = now + frames(RING);
                self.clap(b.start);
            } else if now - b.start > frames(DECAY_WITHIN) {
                // It went on: a voice, music, a door.
                self.burst = None;
                self.claps.clear();
                self.last_noise = Some(now);
            } else {
                self.burst = Some(Burst { peak: b.peak.max(rms), ..b });
            }
        } else if rms > self.floor * l.over_floor && peak >= l.min_peak && rms > before * SUDDEN && bright >= l.bright {
            // Started by the frame or two just before, which weren't noise.
            let start = self.noisy.take().map_or(now, |(first, _)| first.max(now.saturating_sub(ONSET)));
            self.burst = Some(Burst { start, peak: rms });
        } else if rms > self.floor * l.noise && now > self.ring_until {
            self.noisy = Some(self.noisy.map_or((now, now), |(first, _)| (first, now)));
        }
        // Loud, and it hasn't turned into a clap: noise.
        if let Some((first, last)) = self.noisy
            && self.burst.is_none()
            && now >= first + ONSET
        {
            self.noisy = None;
            self.last_noise = Some(last);
            self.claps.clear();
        }

        // Two claps and then quiet.
        if self.burst.is_none()
            && self.claps.len() == 2
            && now - self.claps[1] >= frames(QUIET_AFTER)
            && self.last_noise.is_none_or(|n| n < self.claps[1])
        {
            self.claps.clear();
            return true;
        }

        // The room's level: falls quickly, rises slowly, ignores claps.
        if self.burst.is_none() && now > self.ring_until {
            self.floor = if rms < self.floor { self.floor * 0.9 + rms * 0.1 } else { self.floor * 0.998 + rms * 0.002 };
            self.floor = self.floor.max(1e-4);
        }
        false
    }

    /// A clap began at `start`.
    fn clap(&mut self, start: u64) {
        match self.claps.last().copied() {
            None => {
                let quiet = self.last_noise.is_none_or(|n| start.saturating_sub(n) >= frames(QUIET_BEFORE));
                if quiet {
                    self.claps.push(start);
                }
            }
            Some(first) if self.claps.len() == 1 => {
                let gap = start - first;
                if (frames(GAP_MIN)..=frames(GAP_MAX)).contains(&gap) {
                    self.claps.push(start);
                } else if gap > frames(GAP_MAX) {
                    // Too slow: this may be the first of a new pair.
                    self.claps = vec![start];
                } else {
                    self.claps.clear();
                }
            }
            // A third clap: not a double clap.
            Some(_) => {
                self.claps.clear();
                self.last_noise = Some(start);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Repeatable noise in -1..1.
    struct Noise(u64);
    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as f32 / (1u64 << 31) as f32) * 2.0 - 1.0
        }
    }

    fn silence(n: &mut Noise, seconds: f32) -> Vec<f32> {
        (0..(seconds * 16_000.0) as usize).map(|_| n.next() * 0.002).collect()
    }

    /// A clap: bright noise dying away over about 30 ms, then a faint tail.
    fn clap(n: &mut Noise, loud: f32) -> Vec<f32> {
        (0..(0.06 * 16_000.0) as usize)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                n.next() * loud * (-t / 0.008).exp() + n.next() * 0.002
            })
            .collect()
    }

    /// A vowel: a low buzz that starts at once and lasts.
    fn vowel(seconds: f32) -> Vec<f32> {
        (0..(seconds * 16_000.0) as usize)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                0.3 * ((t * 140.0 * std::f32::consts::TAU).sin() + 0.5 * (t * 280.0 * std::f32::consts::TAU).sin())
            })
            .collect()
    }

    fn run(parts: &[Vec<f32>]) -> usize {
        let mut d = ClapDetector::default();
        let all: Vec<f32> = parts.concat();
        all.chunks(512).filter(|c| d.feed(c)).count()
    }

    #[test]
    fn two_claps() {
        let n = &mut Noise(7);
        let heard = run(&[silence(n, 1.0), clap(n, 0.8), silence(n, 0.25), clap(n, 0.7), silence(n, 0.8)]);
        assert_eq!(heard, 1);
    }

    #[test]
    fn not_one_clap_or_three() {
        let n = &mut Noise(8);
        assert_eq!(run(&[silence(n, 1.0), clap(n, 0.8), silence(n, 1.5)]), 0);
        let three = [
            silence(n, 1.0),
            clap(n, 0.8),
            silence(n, 0.25),
            clap(n, 0.8),
            silence(n, 0.25),
            clap(n, 0.8),
            silence(n, 1.0),
        ];
        assert_eq!(run(&three), 0);
    }

    #[test]
    fn not_too_far_apart_or_too_close() {
        let n = &mut Noise(9);
        assert_eq!(run(&[silence(n, 1.0), clap(n, 0.8), silence(n, 1.2), clap(n, 0.8), silence(n, 1.0)]), 0);
        assert_eq!(run(&[silence(n, 1.0), clap(n, 0.8), clap(n, 0.8), silence(n, 1.0)]), 0);
    }

    #[test]
    fn not_speech_or_quiet_taps() {
        let n = &mut Noise(10);
        // A sharp "t" straight into a vowel, twice.
        let mut ta = clap(n, 0.5)[..160].to_vec();
        ta.extend(vowel(0.25));
        assert_eq!(run(&[silence(n, 1.0), ta.clone(), silence(n, 0.2), ta, silence(n, 1.0)]), 0);
        // Soft taps, like keys.
        assert_eq!(run(&[silence(n, 1.0), clap(n, 0.05), silence(n, 0.25), clap(n, 0.05), silence(n, 1.0)]), 0);
        // Claps over talking.
        let mut talk = vowel(0.6);
        talk.extend(clap(n, 0.8));
        talk.extend(vowel(0.2));
        talk.extend(clap(n, 0.8));
        talk.extend(vowel(0.6));
        assert_eq!(run(&[silence(n, 1.0), talk, silence(n, 1.0)]), 0);
    }

    #[test]
    fn in_a_room_that_echoes() {
        let n = &mut Noise(12);
        // The clap, and the room carrying it on 15 dB down for a few tenths of a second.
        let echoing = |n: &mut Noise| -> Vec<f32> {
            (0..(0.4 * 16_000.0) as usize)
                .map(|i| {
                    let t = i as f32 / 16_000.0;
                    n.next() * (0.8 * (-t / 0.008).exp() + 0.14 * (-t / 0.06).exp()) + n.next() * 0.002
                })
                .collect()
        };
        assert_eq!(run(&[silence(n, 1.0), echoing(n), echoing(n), silence(n, 1.0)]), 1);
    }

    /// A clap as a laptop's microphone hears it from across a desk: rising
    /// over a millisecond or two, mostly between 1 and 3 kHz, `loud` at its
    /// peak, ringing on a little in the room.
    fn real_clap(n: &mut Noise, loud: f32) -> Vec<f32> {
        let (mut hp, mut lp, mut last) = (0.0f32, 0.0f32, 0.0f32);
        let raw: Vec<f32> = (0..(0.12 * 16_000.0) as usize)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                let x = n.next();
                // About 700 Hz high-pass, then 3 kHz low-pass.
                hp = 0.76 * (hp + x - last);
                last = x;
                lp += 0.7 * (hp - lp);
                let env = (t / 0.0015).min(1.0) * ((-t / 0.012).exp() + 0.12 * (-t / 0.05).exp());
                lp * env
            })
            .collect();
        let peak = raw.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        raw.iter().map(|v| v / peak * loud + n.next() * 0.002).collect()
    }

    #[test]
    fn real_claps_quieter_and_duller() {
        for (seed, loud, offset) in [(20, 0.25, 0.0), (21, 0.15, 0.0031), (22, 0.12, 0.0057), (23, 0.3, 0.0013)] {
            let n = &mut Noise(seed);
            let heard = run(&[
                silence(n, 1.0 + offset),
                real_clap(n, loud),
                silence(n, 0.2),
                real_clap(n, loud * 0.8),
                silence(n, 0.8),
            ]);
            assert_eq!(heard, 1, "claps {loud} loud, {offset} s off the frames");
        }
    }

    #[test]
    fn real_claps_in_a_room_with_a_fan() {
        let n = &mut Noise(24);
        let fan =
            |n: &mut Noise, s: f32| -> Vec<f32> { (0..(s * 16_000.0) as usize).map(|_| n.next() * 0.015).collect() };
        let mix = |a: Vec<f32>, n: &mut Noise| -> Vec<f32> { a.into_iter().map(|v| v + n.next() * 0.015).collect() };
        let (c1, c2) = (real_clap(n, 0.3), real_clap(n, 0.3));
        let heard = run(&[fan(n, 3.0), mix(c1, n), fan(n, 0.25), mix(c2, n), fan(n, 1.0)]);
        assert_eq!(heard, 1);
    }

    #[test]
    fn claps_wherever_they_fall_but_never_taps() {
        let mut seed = 100;
        for loud in [0.1, 0.18, 0.35, 0.7] {
            for k in 0..16 {
                seed += 1;
                let n = &mut Noise(seed);
                let offset = k as f32 * 0.0005;
                let pair = [
                    silence(n, 1.0 + offset),
                    real_clap(n, loud),
                    silence(n, 0.15 + offset),
                    real_clap(n, loud),
                    silence(n, 0.8),
                ];
                assert_eq!(run(&pair), 1, "claps {loud} loud, {offset} s off the frames");
                // Two key taps: short clicks, much quieter.
                let taps = [silence(n, 1.0 + offset), clap(n, 0.015), silence(n, 0.3), clap(n, 0.015), silence(n, 0.8)];
                assert_eq!(run(&taps), 0, "taps {offset} s off the frames");
            }
        }
    }

    #[test]
    fn again_after_a_while() {
        let n = &mut Noise(11);
        let pair = |n: &mut Noise| [clap(n, 0.8), silence(n, 0.3), clap(n, 0.8), silence(n, 1.0)].concat();
        assert_eq!(run(&[silence(n, 1.0), pair(n), pair(n)]), 2);
    }
}
