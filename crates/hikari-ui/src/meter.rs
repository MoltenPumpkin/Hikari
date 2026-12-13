//! The voice level bars under the orb: a row of thin glowing bars, mirrored
//! about the centre. The newest level rises in the middle and spreads
//! outward, so speech reads as a wave leaving the centre.

use crate::anim::approach;
use crate::hud::glow_stroke;
use hikari_core::color::Rgba;
use iced::Point;
use iced::widget::canvas::{Frame, Path};
use std::collections::VecDeque;

/// Bars each side of the centre bar.
const HALF: usize = 24;
/// How often a level is taken, in seconds.
const STEP: f32 = 0.045;

/// Recent levels and the bars drawn from them.
#[derive(Debug, Clone)]
pub struct Meter {
    /// Newest first, `HALF + 1` long.
    history: VecDeque<f32>,
    /// Displayed bar heights, 0..1, `2 * HALF + 1` long.
    bars: Vec<f32>,
    since: f32,
    /// Seconds of speech seen, which drives the bars' flicker.
    clock: f32,
}

impl Default for Meter {
    fn default() -> Self {
        Self { history: VecDeque::from(vec![0.0; HALF + 1]), bars: vec![0.0; 2 * HALF + 1], since: 0.0, clock: 0.0 }
    }
}

impl Meter {
    /// Advance by `dt` seconds with the current microphone `level` (0..1; 0
    /// when not listening).
    pub fn update(&mut self, level: f32, dt: f32) {
        // Room noise sits below 0.28 (about -46 dBFS); only speech should move
        // the bars, and ordinary speech should fill most of their height.
        let level = ((level - 0.28) / 0.5).clamp(0.0, 1.0).powf(0.8);
        let dt = dt.clamp(0.0, 0.25);
        self.since += dt;
        self.clock += dt;
        while self.since >= STEP {
            self.since -= STEP;
            self.history.pop_back();
            self.history.push_front(level);
        }
        for (i, bar) in self.bars.iter_mut().enumerate() {
            let d = i.abs_diff(HALF);
            let edge = d as f32 / HALF as f32;
            // Taller in the middle, each bar flickering at its own rate so the
            // row reads as a voice rather than a plain pyramid.
            let flicker = (self.clock * (7.0 + (i as f32 * 1.7).sin() * 3.0) + i as f32 * 2.399).sin().abs();
            let shape = (1.0 - 0.85 * edge.powf(1.4)) * (0.6 + 0.4 * flicker);
            // Mostly the voice now, with a trace of the last second rippling outward.
            let target = (0.65 * self.history[0] + 0.35 * self.history[d]) * shape;
            let rate = if target > *bar { 28.0 } else { 9.0 };
            *bar = approach(*bar, target, dt, rate);
        }
    }

    /// Whether any bar is still moving or raised.
    pub fn active(&self) -> bool {
        self.bars.iter().any(|b| *b > 0.004) || self.history.iter().any(|l| *l > 0.0)
    }

    pub fn bars(&self) -> &[f32] {
        &self.bars
    }
}

/// Draw `bars` centred on `center`, `width` wide and up to `height` tall.
/// `armed` (0..1) brightens the resting bars while listening.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    frame: &mut Frame,
    bars: &[f32],
    center: Point,
    width: f32,
    height: f32,
    unit: f32,
    tint: Rgba,
    hot: Rgba,
    glow: f32,
    armed: f32,
    alpha: f32,
) {
    if alpha <= 0.0 || bars.is_empty() {
        return;
    }
    let n = bars.len();
    let gap = width / (n - 1).max(1) as f32;
    let x0 = center.x - width / 2.0;
    let rest = 1.2 * unit;
    let loudest = bars.iter().copied().fold(0.0, f32::max);
    let path = Path::new(|b| {
        for (i, v) in bars.iter().enumerate() {
            let h = rest + (height / 2.0 - rest) * v;
            let x = x0 + i as f32 * gap;
            b.move_to(Point::new(x, center.y - h));
            b.line_to(Point::new(x, center.y + h));
        }
    });
    let base = 0.35 + 0.35 * armed;
    glow_stroke(frame, &path, tint.mix(hot, loudest * 0.5), 2.0 * unit, (base + 0.3 * loudest) * alpha, glow * 0.35);
    // End caps: short brackets that frame the bars.
    let cap = height * 0.55;
    let ends = Path::new(|b| {
        for dir in [-1.0f32, 1.0] {
            let x = center.x + dir * (width / 2.0 + 14.0 * unit);
            b.move_to(Point::new(x - dir * 5.0 * unit, center.y - cap));
            b.line_to(Point::new(x, center.y - cap));
            b.line_to(Point::new(x, center.y + cap));
            b.line_to(Point::new(x - dir * 5.0 * unit, center.y + cap));
        }
    });
    glow_stroke(frame, &ends, tint, 1.0 * unit, 0.45 * alpha, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_raises_the_middle_most_then_settles() {
        let mut m = Meter::default();
        assert!(!m.active());
        m.update(0.9, 0.05);
        for _ in 0..3 {
            m.update(0.9, 1.0 / 60.0);
        }
        let b = m.bars();
        let edges = b[0].max(b[2 * HALF]);
        assert!(b[HALF] > 0.1 && edges < b[HALF] * 0.5, "{} {edges}", b[HALF]);
        // Noise alone does not move it.
        let mut quiet = Meter::default();
        for _ in 0..60 {
            quiet.update(0.25, 1.0 / 60.0);
        }
        assert!(!quiet.active());
        // After speech stops, it falls back to rest.
        for _ in 0..240 {
            m.update(0.0, 1.0 / 60.0);
        }
        assert!(!m.active());
    }
}
