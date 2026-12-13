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

/// How much louder than the room a clap must be (in amplitude: 20 dB).
const OVER_FLOOR: f32 = 10.0;
/// Its loudest sample, at least.
const MIN_PEAK: f32 = 0.12;
/// How much louder than the frame before.
const SUDDEN: f32 = 3.0;
/// Sample-to-sample change over level: about 0.4 at 1 kHz, 0.77 at 2 kHz.
const BRIGHT: f32 = 0.55;
/// It must fall under this share of its peak...
const DECAY_TO: f32 = 0.3;
/// ...within this long.
const DECAY_WITHIN: f32 = 0.12;
/// Between the two claps.
const GAP_MIN: f32 = 0.12;
const GAP_MAX: f32 = 0.7;
/// Quiet before the first, and after the second.
const QUIET_BEFORE: f32 = 0.3;
const QUIET_AFTER: f32 = 0.35;
/// A frame this much over the room counts as noise that spoils a double clap.
const NOISE: f32 = 4.0;
/// After a clap, how long its echo in the room may ring on.
const RING: f32 = 0.3;

#[derive(Debug, Clone, Copy)]
struct Burst {
    start: u64,
    peak: f32,
}

#[derive(Debug, Default)]
pub struct ClapDetector {
    pending: Vec<f32>,
    frame: u64,
    floor: f32,
    prev: f32,
    /// A burst being watched to see if it dies away like a clap.
    burst: Option<Burst>,
    /// Claps so far, in a run with nothing else loud between.
    claps: Vec<u64>,
    /// The last frame with sound that wasn't part of a clap.
    last_noise: Option<u64>,
    /// A clap's echo may still be dying away until this frame.
    ring_until: u64,
}

impl ClapDetector {
    pub fn new() -> Self {
        Self { floor: 0.003, ..Self::default() }
    }

    /// Forget everything heard (while Hikari makes a sound itself).
    pub fn reset(&mut self) {
        self.burst = None;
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
        let prev = self.prev;
        self.prev = rms;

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
        } else if rms > self.floor * OVER_FLOOR && peak >= MIN_PEAK && rms > prev * SUDDEN && bright >= BRIGHT {
            self.burst = Some(Burst { start: now, peak: rms });
        } else if rms > self.floor * NOISE && now > self.ring_until {
            self.last_noise = Some(now);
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
        let mut d = ClapDetector::new();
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

    #[test]
    fn again_after_a_while() {
        let n = &mut Noise(11);
        let pair = |n: &mut Noise| [clap(n, 0.8), silence(n, 0.3), clap(n, 0.8), silence(n, 1.0)].concat();
        assert_eq!(run(&[silence(n, 1.0), pair(n), pair(n)]), 2);
    }
}
