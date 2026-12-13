//! Loudness by frequency band, for drawing what the speakers are playing.

/// Samples per analysis window: 64 ms at 16 kHz.
pub const WINDOW: usize = 1024;
/// Bands reported.
pub const BANDS: usize = 24;
const RATE: f32 = 16_000.0;
const LOW_HZ: f32 = 50.0;
const HIGH_HZ: f32 = 7_500.0;

/// The loudness of each of [`BANDS`] bands, spaced evenly in pitch from 50 Hz
/// to 7.5 kHz, as 0 (−70 dB or quieter) to 1 (−10 dB and louder). Uses the
/// last [`WINDOW`] samples; fewer are padded with silence.
pub fn bands(samples: &[f32]) -> Vec<f32> {
    let start = samples.len().saturating_sub(WINDOW);
    let mut re = vec![0.0f32; WINDOW];
    let mut im = vec![0.0f32; WINDOW];
    for (i, s) in samples[start..].iter().enumerate() {
        // Hann window.
        let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (WINDOW - 1) as f32).cos();
        re[i] = s * w;
    }
    fft(&mut re, &mut im);
    let bin_hz = RATE / WINDOW as f32;
    // Magnitude per bin, scaled so a full-scale sine reads about 0 dB.
    let mag: Vec<f32> = (0..WINDOW / 2).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt() * 4.0 / WINDOW as f32).collect();
    (0..BANDS)
        .map(|b| {
            let edge = |i: usize| LOW_HZ * (HIGH_HZ / LOW_HZ).powf(i as f32 / BANDS as f32);
            let (lo, hi) = (edge(b), edge(b + 1));
            let (k0, k1) = ((lo / bin_hz).floor() as usize, ((hi / bin_hz).ceil() as usize).max(1));
            let peak = mag[k0.min(WINDOW / 2 - 1)..k1.min(WINDOW / 2)].iter().fold(0.0f32, |m, v| m.max(*v));
            let db = 20.0 * peak.max(1e-7).log10();
            ((db + 70.0) / 60.0).clamp(0.0, 1.0)
        })
        .collect()
}

/// In-place radix-2 FFT; the length must be a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * c - im[b] * s;
                let ti = re[b] * s + im[b] * c;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, amp: f32) -> Vec<f32> {
        (0..WINDOW).map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / RATE).sin()).collect()
    }

    #[test]
    fn a_tone_lights_its_band() {
        for hz in [100.0, 1000.0, 5000.0] {
            let b = bands(&sine(hz, 0.5));
            let loudest = b.iter().enumerate().max_by(|x, y| x.1.total_cmp(y.1)).unwrap().0;
            let edge = |i: usize| LOW_HZ * (HIGH_HZ / LOW_HZ).powf(i as f32 / BANDS as f32);
            assert!(edge(loudest) <= hz * 1.25 && hz <= edge(loudest + 1) * 1.25, "{hz} Hz → band {loudest}");
            assert!(b[loudest] > 0.8, "{b:?}");
        }
        assert!(bands(&[0.0; WINDOW]).iter().all(|v| *v == 0.0));
        assert_eq!(bands(&[]).len(), BANDS);
    }
}
