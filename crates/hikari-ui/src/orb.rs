//! The voice orb.
//!
//! From the outside in: a hairline boundary with cardinal notches and an
//! orbiting marker; a radar sweep while thinking; a ring of 144 ticks that
//! becomes a radial level meter while listening or speaking; three rotating
//! arc segments; an inner dashed ring; ripples while speaking; and a glowing
//! core that breathes when idle. Every state cross-fades into the next.

use crate::anim::{OrbMotion, stagger};
use crate::hud::{arc, color, glow_stroke, polar, radial_glow, ticks};
use hikari_core::color::Rgba;
use hikari_core::theme::Theme;
use iced::Point;
use iced::widget::canvas::{Frame, Path};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Inputs for one frame of the orb.
pub struct OrbFrame<'a> {
    pub center: Point,
    /// Outer radius.
    pub radius: f32,
    /// Line-width unit (1 at 1080p).
    pub unit: f32,
    pub theme: &'a Theme,
    pub motion: &'a OrbMotion,
    /// Seconds since start, for breathing.
    pub time: f32,
    /// Reveal progress 0..1 when the HUD opens.
    pub reveal: f32,
    pub reduced_motion: bool,
}

/// Colours for the current blend of states.
pub struct OrbColors {
    pub core: Rgba,
    pub ring: Rgba,
    pub accent: Rgba,
}

pub fn colors(theme: &Theme, m: &OrbMotion) -> OrbColors {
    let c = &theme.colors;
    OrbColors {
        core: c.primary.mix(c.secondary, m.listen * 0.8).mix(c.claude, m.claude),
        ring: c.secondary.mix(c.primary, m.speak * 0.4).mix(c.claude, m.claude),
        accent: c.primary.mix(c.claude, m.claude),
    }
}

/// Values shared by both layers.
struct Common {
    cx: Point,
    r: f32,
    u: f32,
    glow: f32,
    col: OrbColors,
    voiced: f32,
    reveal: f32,
    fade: f32,
}

fn common(o: &OrbFrame<'_>) -> Common {
    let m = o.motion;
    Common {
        cx: o.center,
        r: o.radius,
        u: o.unit,
        glow: o.theme.glow,
        col: colors(o.theme, m),
        voiced: (m.listen + m.speak).min(1.0),
        reveal: o.reveal,
        fade: stagger(o.reveal, 0.0, 0.5),
    }
}

/// Whether [`draw_base`] would draw the same thing again: true once the HUD is
/// open and the orb is idle and settled. Then the base layer can be cached.
pub fn base_is_still(o: &OrbFrame<'_>, settled: bool) -> bool {
    settled && o.reveal >= 1.0
}

/// Draw the whole orb.
pub fn draw(frame: &mut Frame, o: &OrbFrame<'_>) {
    draw_base(frame, o);
    draw_motion(frame, o);
}

/// The parts that only change with state: halo, boundary, notches, tick ring
/// and the segment track.
pub fn draw_base(frame: &mut Frame, o: &OrbFrame<'_>) {
    let Common { cx, r, u, glow, col, voiced, reveal: a, fade } = common(o);
    let m = o.motion;
    let dim = o.theme.colors.text_dim;
    let top = -FRAC_PI_2;

    // Ambient halo.
    radial_glow(frame, cx, r * 1.18, col.core, (0.13 + 0.18 * m.level * voiced) * fade);

    // Outer boundary, drawn in clockwise from the top as the HUD opens.
    glow_stroke(frame, &arc(cx, r, top, TAU * stagger(a, 0.0, 0.55)), dim, 1.0 * u, 0.55 * fade, glow * 0.4);
    let notches = Path::new(|b| {
        for k in 0..4 {
            let mid = top + k as f32 * FRAC_PI_2;
            b.arc(iced::widget::canvas::path::Arc {
                center: cx,
                radius: r,
                start_angle: iced::Radians(mid - 0.05),
                end_angle: iced::Radians(mid + 0.05),
            });
            b.move_to(polar(cx, r * 1.035, mid));
            b.line_to(polar(cx, r * 1.075, mid));
        }
    });
    glow_stroke(frame, &notches, col.ring, 2.0 * u, 0.85 * fade, glow);

    // The tick ring: a scale at rest, a radial level meter while voiced.
    let n = 144;
    let shown = ((n as f32) * stagger(a, 0.1, 0.65)).round() as usize;
    let (r0, r1) = (r * 0.80, r * 0.855);
    let t = o.time;
    let amp = m.level * voiced * 2.4;
    let level_ticks = ticks(cx, r0, r1, n, top, |i| {
        if i >= shown {
            return 0.0;
        }
        let base = if i % 12 == 0 { 1.0 } else { 0.42 };
        if amp < 1e-3 {
            return base;
        }
        let wave = 0.5 + 0.5 * ((i as f32 * 0.61 + t * 6.3).sin() * (i as f32 * 0.17 - t * 2.9).cos());
        base + amp * wave
    });
    glow_stroke(frame, &level_ticks, col.ring, 1.2 * u, (0.55 + 0.35 * voiced) * fade, glow * 0.6);

    // The faint track the segments run on.
    frame.stroke(
        &Path::circle(cx, r * 0.66),
        iced::widget::canvas::Stroke::default()
            .with_color(color(col.ring, 0.14 * stagger(a, 0.25, 0.85)))
            .with_width(1.0 * u),
    );
}

/// The parts that move every frame: the orbiting marker, the thinking sweep,
/// rotating segments and dashes, speaking ripples and the breathing core.
pub fn draw_motion(frame: &mut Frame, o: &OrbFrame<'_>) {
    let Common { cx, r, u, glow, col, voiced, reveal: a, fade } = common(o);
    let m = o.motion;
    let top = -FRAC_PI_2;
    let breathe = if o.reduced_motion { 0.5 } else { 0.5 + 0.5 * (o.time * TAU / 5.5).sin() };

    // An orbiting marker on the boundary.
    let sat = polar(cx, r, top + m.spin_inner * 0.35);
    radial_glow(frame, sat, 9.0 * u, col.accent, 0.9 * fade);
    frame.fill(&Path::circle(sat, 2.2 * u), color(col.accent, fade));

    // Thinking: a radar sweep fading behind its leading edge.
    if m.think > 0.01 {
        let head = m.spin_sweep;
        const PIECES: usize = 10;
        for i in 0..PIECES {
            let f = i as f32 / PIECES as f32;
            let start = head - 1.4 * (1.0 - f);
            let piece = arc(cx, r * 0.94, start, 1.4 / PIECES as f32 + 0.01);
            glow_stroke(frame, &piece, col.ring, 2.4 * u, m.think * f * f * fade, glow);
        }
    }

    // Three rotating arc segments.
    let seg = stagger(a, 0.25, 0.85);
    let segments = Path::new(|b| {
        for k in 0..3 {
            let start = m.spin_segments + k as f32 * TAU / 3.0;
            let len = (TAU / 3.0 - 0.55) * seg;
            b.arc(iced::widget::canvas::path::Arc {
                center: cx,
                radius: r * 0.66,
                start_angle: iced::Radians(start),
                end_angle: iced::Radians(start + len),
            });
        }
    });
    glow_stroke(frame, &segments, col.ring, (2.2 + 1.2 * m.think) * u, 0.9 * seg, glow);

    // Inner dashed ring.
    let inner = stagger(a, 0.35, 0.9);
    let dashes = Path::new(|b| {
        for k in 0..12 {
            let s = m.spin_inner + k as f32 * TAU / 12.0;
            b.arc(iced::widget::canvas::path::Arc {
                center: cx,
                radius: r * 0.5,
                start_angle: iced::Radians(s),
                end_angle: iced::Radians(s + 0.16),
            });
        }
    });
    glow_stroke(frame, &dashes, col.accent, 1.4 * u, 0.7 * inner, glow * 0.7);

    // Speaking: ripples leaving the core.
    if m.speak > 0.01 {
        for i in 0..3 {
            let k = (m.ripple + i as f32 / 3.0).fract();
            let rr = r * (0.34 + 0.5 * k);
            let alpha = (1.0 - k).powi(2) * m.speak * (0.35 + 0.65 * m.level);
            glow_stroke(frame, &Path::circle(cx, rr), col.core, 1.4 * u, alpha * fade, glow);
        }
    }

    // The core.
    let core_in = stagger(a, 0.3, 1.0);
    let core_r = r * (0.25 + 0.012 * breathe + 0.075 * m.level * voiced + 0.02 * m.think);
    radial_glow(frame, cx, core_r * 2.2, col.core, (0.55 + 0.2 * breathe + 0.4 * m.level * voiced) * core_in);
    glow_stroke(frame, &Path::circle(cx, core_r), col.core, 1.6 * u, 0.9 * core_in, glow);
    let hot = col.core.mix(Rgba::rgb(255, 255, 255), 0.55);
    radial_glow(frame, cx, core_r * 0.55, hot, (0.8 + 0.4 * m.level * voiced) * core_in);
}
