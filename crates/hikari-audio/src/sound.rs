//! Chimes made in code, WAV files and resampling.

use crate::protocol::Sound;
use std::f32::consts::TAU;
use std::path::Path;

/// Sample rate of the chimes.
pub const CHIME_RATE: u32 = 22_050;

/// A soft tone: a sine with a short attack and a smooth decay.
fn tone(out: &mut Vec<f32>, freq: f32, ms: u32, gain: f32) {
    let n = (CHIME_RATE * ms / 1000) as usize;
    let attack = (CHIME_RATE as usize / 200).max(1);
    for i in 0..n {
        let t = i as f32 / CHIME_RATE as f32;
        let env = if i < attack { i as f32 / attack as f32 } else { (-((i - attack) as f32) / n as f32 * 4.0).exp() };
        // A little second harmonic makes it bell-like rather than a test tone.
        let s = (TAU * freq * t).sin() + 0.25 * (TAU * 2.0 * freq * t).sin();
        out.push(s * env * gain * 0.8);
    }
}

fn gap(out: &mut Vec<f32>, ms: u32) {
    out.extend(std::iter::repeat_n(0.0, (CHIME_RATE * ms / 1000) as usize));
}

/// The samples for `sound` at [`CHIME_RATE`].
pub fn chime(sound: Sound) -> Vec<f32> {
    let mut v = Vec::new();
    match sound {
        Sound::Wake => {
            tone(&mut v, 880.0, 90, 0.22);
            tone(&mut v, 1318.5, 140, 0.22);
        }
        Sound::Done => {
            tone(&mut v, 1046.5, 90, 0.16);
            tone(&mut v, 784.0, 160, 0.16);
        }
        Sound::Error => {
            tone(&mut v, 440.0, 140, 0.22);
            tone(&mut v, 349.2, 220, 0.22);
        }
        Sound::Alarm => {
            for _ in 0..3 {
                tone(&mut v, 1174.7, 120, 0.35);
                gap(&mut v, 40);
                tone(&mut v, 1568.0, 160, 0.35);
                gap(&mut v, 160);
            }
        }
        Sound::Boot => {
            // A soft rising arpeggio that rings on: C, G, C, E.
            for (f, ms) in [(523.3, 110), (784.0, 110), (1046.5, 120), (1318.5, 520)] {
                tone(&mut v, f, ms, 0.17);
            }
        }
        Sound::Blip => tone(&mut v, 1760.0, 45, 0.1),
    }
    gap(&mut v, 30);
    v
}

/// Linear-interpolation resampling; good enough for speech going into a recogniser.
pub fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let n = ((samples.len() as f64) / ratio).floor() as usize;
    (0..n)
        .map(|i| {
            let pos = i as f64 * ratio;
            let j = pos.floor() as usize;
            let frac = (pos - j as f64) as f32;
            let a = samples[j.min(samples.len() - 1)];
            let b = samples[(j + 1).min(samples.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

/// Read a 16-bit PCM or 32-bit float WAV file as mono samples and its rate.
pub fn read_wav(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_wav(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn parse_wav(b: &[u8]) -> Result<(Vec<f32>, u32), String> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let (mut format, mut channels, mut rate, mut bits) = (0u16, 0u16, 0u32, 0u16);
    let mut i = 12;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let len = u32_at(i + 4) as usize;
        let body = i + 8;
        let end = (body + len).min(b.len());
        if id == b"fmt " && len >= 16 {
            format = u16_at(body);
            channels = u16_at(body + 2).max(1);
            rate = u32_at(body + 4);
            bits = u16_at(body + 14);
            if format == 0xFFFE && len >= 26 {
                format = u16_at(body + 24);
            }
        } else if id == b"data" {
            let data = &b[body..end];
            let ch = channels as usize;
            let frames: Vec<f32> = match (format, bits) {
                (1, 16) => data.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c) as f32 / 32768.0).collect(),
                (3, 32) => data.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect(),
                _ => return Err(format!("unsupported WAV format {format} with {bits}-bit samples")),
            };
            let mono = frames.chunks(ch).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect();
            return Ok((mono, rate));
        }
        i = body + len + (len & 1);
    }
    Err("no audio data in the WAV file".into())
}

/// Write mono samples as a 16-bit WAV file.
pub fn write_wav(path: &Path, samples: &[f32], rate: u32) -> Result<(), String> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chimes_are_short_and_quiet() {
        for s in [Sound::Wake, Sound::Done, Sound::Error, Sound::Alarm, Sound::Boot] {
            let v = chime(s);
            let secs = v.len() as f32 / CHIME_RATE as f32;
            assert!(secs > 0.1 && secs < 1.5, "{s:?} {secs}");
            assert!(v.iter().all(|x| x.abs() <= 0.5), "{s:?}");
        }
    }

    #[test]
    fn wav_round_trip_and_resample() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let samples: Vec<f32> = (0..4410).map(|i| (i as f32 / 20.0).sin() * 0.5).collect();
        write_wav(&path, &samples, 44_100).unwrap();
        let (back, rate) = read_wav(&path).unwrap();
        assert_eq!(rate, 44_100);
        assert_eq!(back.len(), samples.len());
        assert!((back[100] - samples[100]).abs() < 0.001);
        let down = resample(&back, 44_100, 16_000);
        assert_eq!(down.len(), 1600);
        assert!(read_wav(&dir.path().join("missing.wav")).is_err());
        assert!(parse_wav(b"RIFF....WAVEjunk").is_err());
    }
}
