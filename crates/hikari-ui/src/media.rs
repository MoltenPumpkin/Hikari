//! The now-playing panel on the Core HUD: the song, its progress, and a
//! scope that shows how Hikari keeps the music out of what it hears.
//!
//! The scope reads left to right. The music the speakers play comes in as a
//! wave built from its live spectrum; with echo cancellation on, its mirror
//! image (the anti-phase copy the canceller subtracts) chases it, the two
//! meet at the canceller and what is left, the line Hikari actually hears,
//! goes on nearly flat. Without echo cancellation the music passes through,
//! dimmed, behind a gate that only the wake word opens; on headphones nothing
//! reaches the microphone at all.

use crate::anim::ease_out_cubic;
use crate::hud::{self, Anchor, Label, color, glow_stroke};
use hikari_core::color::Rgba;
use hikari_core::ipc::{Media, MediaLevels, MusicGuard};
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path};
use iced::{Point, Size};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Frequency bands the worker sends.
pub const BANDS: usize = 24;
/// Levels older than this fade out (the HUD hid, or the music stopped).
const STALE: Duration = Duration::from_millis(600);

/// What the panel shows, smoothed for drawing.
#[derive(Debug, Default)]
pub struct MediaState {
    pub media: Option<Media>,
    bands: [f32; BANDS],
    target: [f32; BANDS],
    level: f32,
    target_level: f32,
    heard: f32,
    target_heard: f32,
    /// The quietest the microphone has been lately: the music left over,
    /// without your voice on top.
    floor: Option<f32>,
    last_levels: Option<Instant>,
    /// Scrolls the waves.
    phase: f32,
    /// Panel fade, 0..1.
    shown: f32,
}

impl MediaState {
    pub fn set_media(&mut self, media: Option<Media>) {
        self.media = media;
    }

    pub fn set_levels(&mut self, l: &MediaLevels, now: Instant) {
        for (t, b) in self.target.iter_mut().zip(l.bands.iter().chain(std::iter::repeat(&0.0))) {
            *t = b.clamp(0.0, 1.0);
        }
        self.target_level = l.level.clamp(0.0, 1.0);
        self.target_heard = l.heard.clamp(0.0, 1.0);
        if self.last_levels.is_none_or(|t| now.duration_since(t) > STALE) {
            // Starting again: no ramp from silence for the microphone, or the
            // leftover-music estimate would start too low.
            self.heard = self.target_heard;
            self.floor = None;
        }
        self.last_levels = Some(now);
    }

    pub fn update(&mut self, dt: f32, now: Instant) {
        if self.last_levels.is_none_or(|t| now.duration_since(t) > STALE) {
            self.target = [0.0; BANDS];
            self.target_level = 0.0;
            self.target_heard = 0.0;
        }
        // Quick to rise, slower to fall, like a meter.
        let follow = |v: &mut f32, t: f32| {
            let rate = if t > *v { 18.0 } else { 6.0 };
            *v += (t - *v) * (1.0 - (-rate * dt).exp());
        };
        for (v, t) in self.bands.iter_mut().zip(self.target) {
            follow(v, t);
        }
        follow(&mut self.level, self.target_level);
        follow(&mut self.heard, self.target_heard);
        // Down at once, up slowly: speaking doesn't count as music getting through.
        // Within 6 dB it is the music changing; far above, it is you.
        self.floor = match self.floor {
            None if self.target_heard > 0.0 => Some(self.target_heard),
            None => None,
            Some(f) if self.heard <= f => Some(self.heard),
            Some(f) => {
                let rate = if self.heard < 2.0 * f { 2.0 } else { 0.08 };
                Some(f + (self.heard - f) * (1.0 - (-rate * dt).exp()))
            }
        };
        let playing = self.media.as_ref().is_some_and(|m| m.playing);
        if playing {
            self.phase += dt * (1.6 + 2.0 * self.level);
        }
        let want = if self.media.is_some() { 1.0 } else { 0.0 };
        let step = dt / 0.4;
        self.shown = if self.shown < want { (self.shown + step).min(want) } else { (self.shown - step).max(want) };
    }

    /// Something is moving: the waves, the progress bar or the fade.
    pub fn active(&self) -> bool {
        let fading = self.shown > 0.0 && self.shown < 1.0;
        fading || (self.shown > 0.0 && self.media.as_ref().is_some_and(|m| m.playing)) || self.level > 0.01
    }

    /// Where the song is now, moved on from the last report while playing.
    fn position_ms(&self, m: &Media) -> Option<u64> {
        let p = m.position_ms?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let p = if m.playing { p + now.saturating_sub(m.read_at_ms) } else { p };
        Some(m.length_ms.map_or(p, |len| p.min(len)))
    }

    /// How much quieter the music is in what Hikari hears, in dB.
    fn cancelled_db(&self) -> f32 {
        if self.level < 0.02 {
            return 0.0;
        }
        let floor = self.floor.unwrap_or(self.heard);
        (20.0 * (self.level / floor.max(1e-3)).log10()).clamp(0.0, 45.0)
    }
}

/// The music as a wave, from its spectrum: the bands in six groups, low to
/// high, each a sine that is faster and quicker to move than the one below.
/// `x` runs 0..1 across the scope; the result is -1..1.
fn wave(bands: &[f32; BANDS], level: f32, phase: f32, x: f32) -> f32 {
    const CYCLES: [f32; 6] = [1.5, 2.5, 3.8, 5.5, 7.5, 10.0];
    let group = BANDS / CYCLES.len();
    let mut sum = 0.0;
    let mut total = 0.0;
    for (j, cycles) in CYCLES.iter().enumerate() {
        let g = bands[j * group..(j + 1) * group].iter().sum::<f32>() / group as f32;
        if g < 0.005 {
            continue;
        }
        let j = j as f32;
        sum += g * (std::f32::consts::TAU * cycles * x - phase * (1.0 + j * 0.35) + j * 1.9).sin();
        total += g;
    }
    if total <= 0.0 {
        return 0.0;
    }
    (sum / (total * 0.6)).clamp(-1.0, 1.0) * (level * 1.5).min(1.0)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Where the panel goes and how big things are.
pub struct Place<'a> {
    pub x: f32,
    pub top: f32,
    pub width: f32,
    /// Design unit.
    pub u: f32,
    /// Text scale.
    pub ts: f32,
    pub theme: &'a hikari_core::theme::Theme,
    pub fade: f32,
    pub time: f32,
}

/// Draw the panel; nothing when no player has anything.
pub fn draw(f: &mut Frame, s: &MediaState, p: &Place<'_>) {
    let Some(m) = &s.media else { return };
    let a = p.fade * ease_out_cubic(s.shown);
    if a <= 0.01 {
        return;
    }
    let th = p.theme;
    let c = &th.colors;
    let (u, x, w) = (p.u, p.x, p.width);
    let sans = th.fonts.sans.as_str();
    let mono = th.fonts.mono.as_str();
    let micro = |size: f32, tone: Rgba, alpha: f32| Label {
        family: sans,
        weight: Weight::Medium,
        size: size * u * p.ts,
        tracking: 0.32,
        color: color(tone, alpha),
    };

    // Header, in the side panels' style.
    let y = p.top;
    let title = if m.playing { "NOW PLAYING" } else { "PAUSED" };
    micro(11.0, c.primary, a).draw(f, title, Point::new(x, y), Anchor::Left);
    micro(9.5, c.text_dim, a).draw(f, &m.player.to_uppercase(), Point::new(x + w, y), Anchor::Right);
    let rule = Path::line(Point::new(x, y + 15.0 * u), Point::new(x + w, y + 15.0 * u));
    glow_stroke(f, &rule, c.secondary, 1.0 * u, 0.4 * a, th.glow * 0.3);
    f.fill(&Path::rectangle(Point::new(x, y + 13.5 * u), Size::new(36.0 * u, 3.0 * u)), color(c.primary, a));

    // The song.
    let song =
        Label { family: sans, weight: Weight::Normal, size: 17.0 * u * p.ts, tracking: 0.0, color: color(c.text, a) };
    let name = if m.title.is_empty() { "Unknown".to_string() } else { m.title.clone() };
    song.draw(f, &fit(&song, &name, w), Point::new(x, y + 37.0 * u), Anchor::Left);
    let by = [m.artist.as_deref(), m.album.as_deref()].into_iter().flatten().filter(|t| !t.is_empty());
    let by: Vec<&str> = by.collect();
    if !by.is_empty() {
        let line = micro(9.5, c.text_dim, a);
        line.draw(f, &fit(&line, &by.join(" · ").to_uppercase(), w), Point::new(x, y + 58.0 * u), Anchor::Left);
    }

    // Progress.
    let py = y + 74.0 * u;
    let pos = s.position_ms(m);
    let times = match (pos, m.length_ms) {
        (Some(p), Some(len)) if len > 0 => format!("{} / {}", clock(p), clock(len)),
        (Some(p), _) => clock(p),
        _ => String::new(),
    };
    let tl = Label { family: mono, weight: Weight::Light, size: 10.5 * u, tracking: 0.0, color: color(c.text_dim, a) };
    let tw = if times.is_empty() { 0.0 } else { tl.draw(f, &times, Point::new(x + w, py), Anchor::Right) + 12.0 * u };
    let bar_w = w - tw;
    f.fill(&Path::rectangle(Point::new(x, py - 0.5 * u), Size::new(bar_w, 1.0 * u)), color(c.grid, a));
    if let (Some(p), Some(len)) = (pos, m.length_ms.filter(|l| *l > 0)) {
        let done = bar_w * (p as f32 / len as f32).clamp(0.0, 1.0);
        let lit = Path::line(Point::new(x, py), Point::new(x + done, py));
        glow_stroke(f, &lit, c.primary, 1.6 * u, a, th.glow * 0.6);
        f.fill(&Path::circle(Point::new(x + done, py), 2.6 * u), color(c.primary, a));
    }

    draw_scope(f, s, m, p, y + 92.0 * u, a);
}

/// Cut `text` to fit `max`, with an ellipsis.
fn fit(label: &Label<'_>, text: &str, max: f32) -> String {
    if label.width(text) <= max {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let t: String = chars.iter().collect::<String>().trim_end().to_string() + "…";
        if label.width(&t) <= max {
            return t;
        }
    }
    "…".into()
}

/// How each guard looks in the scope.
struct Look {
    /// How strongly the anti-phase copy is drawn, 0..1.
    anti: f32,
    residual_tone: Rgba,
    node: &'static str,
    chip: String,
    chip_tone: Rgba,
}

fn look(s: &MediaState, m: &Media, th: &hikari_core::theme::Theme) -> Look {
    let c = &th.colors;
    let ducked = if m.ducked { " · DUCKED" } else { "" };
    match m.guard {
        MusicGuard::EchoCancel => {
            let db = s.cancelled_db();
            let chip = if db >= 1.0 {
                format!("ECHO CANCEL · −{db:.0} DB{ducked}")
            } else {
                format!("ECHO CANCEL{ducked}")
            };
            Look { anti: 1.0, residual_tone: c.text, node: "CANCEL", chip, chip_tone: c.secondary }
        }
        MusicGuard::WakeWordOnly => Look {
            anti: 0.0,
            residual_tone: c.warning,
            node: "GATE",
            chip: format!("WAKE WORD ONLY · SAY “HIKARI”{ducked}"),
            chip_tone: c.warning,
        },
        MusicGuard::Headphones => Look {
            anti: 0.0,
            residual_tone: c.text_dim,
            node: "",
            chip: "HEADPHONES · NOT HEARD".into(),
            chip_tone: c.secondary,
        },
        MusicGuard::Off => Look {
            anti: 0.0,
            residual_tone: c.text_dim,
            node: "",
            chip: if m.playing { "QUIET".into() } else { "PAUSED".into() },
            chip_tone: c.text_dim,
        },
    }
}

/// The cancellation scope: music in, anti-phase copy, what Hikari hears out.
fn draw_scope(f: &mut Frame, s: &MediaState, m: &Media, p: &Place<'_>, top: f32, a: f32) {
    let th = p.theme;
    let c = &th.colors;
    let (u, x0, w) = (p.u, p.x, p.width);
    let sans = th.fonts.sans.as_str();
    let micro = |size: f32, tone: Rgba, alpha: f32| Label {
        family: sans,
        weight: Weight::Medium,
        size: size * u * p.ts,
        tracking: 0.32,
        color: color(tone, alpha),
    };
    let lk = look(s, m, th);

    // Lane labels.
    micro(8.5, c.text_dim, 0.85 * a).draw(f, "SPEAKERS", Point::new(x0, top), Anchor::Left);
    micro(8.5, c.text_dim, 0.85 * a).draw(f, "HIKARI HEARS", Point::new(x0 + w, top), Anchor::Right);

    let cy = top + 34.0 * u;
    let half = 22.0 * u;
    // The music fades out across the meeting zone; what's left comes out of it.
    let (z0, z1) = (0.40, 0.64);
    let zm = (z0 + z1) / 2.0;
    let node_x = x0 + w * zm;
    if !lk.node.is_empty() {
        micro(8.5, lk.chip_tone, 0.85 * a).draw(f, lk.node, Point::new(node_x, top), Anchor::Center);
    }

    // The centre line, faint.
    f.fill(&Path::rectangle(Point::new(x0, cy - 0.5 * u), Size::new(w, 1.0 * u)), color(c.grid, 0.7 * a));

    const N: usize = 120;
    let at = |i: usize| i as f32 / N as f32;
    let music = |x: f32| wave(&s.bands, s.level, s.phase, x);
    let envelope = |x: f32| 1.0 - smoothstep(z0, z1, x);

    // Music in.
    let music_path = Path::new(|b| {
        let end = (N as f32 * z1).ceil() as usize;
        for i in 0..=end {
            let x = at(i);
            let pt = Point::new(x0 + w * x, cy - half * music(x) * envelope(x));
            if i == 0 { b.move_to(pt) } else { b.line_to(pt) }
        }
    });
    glow_stroke(f, &music_path, c.primary, 1.4 * u, 0.95 * a, th.glow * 0.8);

    // Its mirror image, chasing it in from the left.
    if lk.anti > 0.0 {
        let anti = Path::new(|b| {
            let end = (N as f32 * z1).ceil() as usize;
            for i in 0..=end {
                let x = at(i);
                let k = smoothstep(0.02, 0.2, x) * envelope(x) * lk.anti;
                let pt = Point::new(x0 + w * x, cy + half * music(x) * k);
                if i == 0 { b.move_to(pt) } else { b.line_to(pt) }
            }
        });
        // The energy being taken out: the band between the two.
        let band = Path::new(|b| {
            let end = (N as f32 * z1).ceil() as usize;
            for i in 0..=end {
                let x = at(i);
                let pt = Point::new(x0 + w * x, cy - half * music(x) * envelope(x));
                if i == 0 { b.move_to(pt) } else { b.line_to(pt) }
            }
            for i in (0..=end).rev() {
                let x = at(i);
                let k = smoothstep(0.02, 0.2, x) * envelope(x) * lk.anti;
                b.line_to(Point::new(x0 + w * x, cy + half * music(x) * k));
            }
            b.close();
        });
        f.fill(&band, color(c.primary.mix(c.secondary, 0.5), 0.12 * a));
        glow_stroke(f, &anti, c.secondary, 1.2 * u, 0.75 * a, th.glow * 0.6);
        // Where they cross, the two cancel: small sparks along the centre line.
        for i in (2..(N as f32 * z0) as usize).step_by(3) {
            let (x, xn) = (at(i), at(i + 3));
            if music(x).signum() != music(xn).signum() {
                let pt = Point::new(x0 + w * (x + xn) / 2.0, cy);
                hud::radial_glow(f, pt, 5.0 * u, c.secondary, 0.35 * a * (s.level * 2.0).min(1.0));
            }
        }
    }

    // What comes out: the microphone as Hikari hears it. Music that got
    // through, and your voice, both show here.
    let residual = (s.heard * 1.8).min(1.0);
    let out = Path::new(|b| {
        let start = (N as f32 * zm) as usize;
        for i in start..=N {
            let x = at(i);
            let grow = smoothstep(zm, z1, x);
            // A different, faster wiggle: what's left isn't the song.
            let y = wave(&s.bands, 1.0, s.phase * 1.3 + 2.0, x * 1.4 + 0.31) * residual * grow;
            let pt = Point::new(x0 + w * x, cy - half * y);
            if i == start { b.move_to(pt) } else { b.line_to(pt) }
        }
    });
    // Well above what's left of the music: that's you talking.
    let voice = if s.heard > 0.06 {
        ((s.heard / s.floor.unwrap_or(s.heard).max(0.01) - 2.0) / 3.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let tone =
        if m.guard == MusicGuard::WakeWordOnly { lk.residual_tone } else { lk.residual_tone.mix(c.secondary, voice) };
    glow_stroke(f, &out, tone, 1.3 * u, 0.9 * a, th.glow * 0.5);
    if voice > 0.05 && m.guard != MusicGuard::WakeWordOnly {
        micro(8.5, c.secondary, voice * a).draw(f, "YOU", Point::new(x0 + w, cy + half + 14.0 * u), Anchor::Right);
    }

    // The canceller (or the gate), where they meet.
    if !lk.node.is_empty() {
        let pulse = 0.55 + 0.45 * (s.level * 2.0).min(1.0) * (0.6 + 0.4 * (p.time * 6.0).sin());
        hud::radial_glow(f, Point::new(node_x, cy), 16.0 * u, lk.chip_tone, 0.7 * a * pulse);
        if m.guard == MusicGuard::WakeWordOnly {
            // Two brackets: a gate.
            for dir in [-1.0f32, 1.0] {
                let gx = node_x + dir * 6.0 * u;
                let gate = Path::new(|b| {
                    b.move_to(Point::new(gx + dir * 4.0 * u, cy - half));
                    b.line_to(Point::new(gx, cy - half));
                    b.line_to(Point::new(gx, cy + half));
                    b.line_to(Point::new(gx + dir * 4.0 * u, cy + half));
                });
                glow_stroke(f, &gate, lk.chip_tone, 1.2 * u, 0.9 * a, th.glow * 0.5);
            }
        } else {
            let d = 5.0 * u;
            let diamond = Path::new(|b| {
                b.move_to(Point::new(node_x, cy - d));
                b.line_to(Point::new(node_x + d, cy));
                b.line_to(Point::new(node_x, cy + d));
                b.line_to(Point::new(node_x - d, cy));
                b.close();
            });
            f.fill(&diamond, color(lk.chip_tone, a));
        }
    }

    // The guard, as a chip under the scope.
    let chip_y = cy + half + 14.0 * u;
    let dot = Point::new(x0 + 3.0 * u, chip_y);
    hud::radial_glow(f, dot, 7.0 * u, lk.chip_tone, 0.6 * a);
    f.fill(&Path::circle(dot, 2.4 * u), color(lk.chip_tone, a));
    micro(9.5, lk.chip_tone, a).draw(f, &lk.chip, Point::new(x0 + 13.0 * u, chip_y), Anchor::Left);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_a_flat_line_and_music_is_not() {
        let quiet = [0.0; BANDS];
        assert_eq!(wave(&quiet, 0.8, 1.0, 0.3), 0.0);
        let mut bands = [0.0; BANDS];
        bands[3] = 0.9;
        bands[10] = 0.5;
        let ys: Vec<f32> = (0..50).map(|i| wave(&bands, 0.6, 0.0, i as f32 / 50.0)).collect();
        assert!(ys.iter().any(|y| y.abs() > 0.2));
        assert!(ys.iter().all(|y| y.abs() <= 1.0));
    }

    #[test]
    fn progress_moves_on_while_playing_and_stops_at_the_end() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        let mut m = Media {
            player: "Spotify".into(),
            title: "Test".into(),
            artist: None,
            album: None,
            playing: true,
            position_ms: Some(10_000),
            read_at_ms: now - 2_000,
            length_ms: Some(11_000),
            guard: MusicGuard::EchoCancel,
            ducked: false,
        };
        let s = MediaState::default();
        assert_eq!(s.position_ms(&m), Some(11_000));
        m.playing = false;
        assert_eq!(s.position_ms(&m), Some(10_000));
        assert_eq!(clock(83_000), "1:23");
        assert_eq!(clock(3_723_000), "1:02:03");
    }

    #[test]
    fn levels_fade_when_they_stop_coming() {
        let t0 = Instant::now();
        let mut s = MediaState::default();
        let levels = MediaLevels { bands: vec![1.0; BANDS], level: 0.8, heard: 0.04 };
        for i in 1..20 {
            let now = t0 + Duration::from_millis(i * 50);
            s.set_levels(&levels, now);
            s.update(0.05, now);
        }
        // Talking over it doesn't make the cancellation look worse.
        for i in 20..30 {
            let now = t0 + Duration::from_millis(i * 50);
            s.set_levels(&MediaLevels { heard: 0.5, ..levels.clone() }, now);
            s.update(0.05, now);
        }
        assert!(s.level > 0.7 && s.cancelled_db() > 20.0);
        for i in 30..90 {
            s.update(0.05, t0 + Duration::from_millis(i * 50));
        }
        assert!(s.level < 0.05);
    }
}
