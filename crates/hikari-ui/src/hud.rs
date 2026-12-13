//! HUD drawing components: glowing line work, rings, arcs, corner brackets,
//! tick rulers and letter-spaced labels. Everything draws into an iced canvas
//! [`Frame`], so it works on both the GPU renderer and the software fallback.

use crate::fonts;
use hikari_core::color::Rgba;
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path, Stroke, Text, path::Arc, stroke::LineCap};
use iced::{Color, Point, Radians, Size, Vector, alignment, widget::text};
use std::f32::consts::TAU;

/// `c` as an iced colour with its alpha multiplied by `alpha`.
pub fn color(c: Rgba, alpha: f32) -> Color {
    let [r, g, b, a] = c.to_f32();
    Color { r, g, b, a: (a * alpha).clamp(0.0, 1.0) }
}

/// Fill the window with the theme's background at `alpha` (the glass).
pub fn background(frame: &mut Frame, size: Size, theme: &hikari_core::theme::Theme, alpha: f32) {
    if alpha > 0.002 {
        frame.fill_rectangle(Point::ORIGIN, size, color(theme.colors.background, alpha));
    }
}

/// Stroke `path` with a soft glow: wide faint passes under a crisp line.
/// `glow` is the theme's glow strength (0 = no glow).
pub fn glow_stroke(frame: &mut Frame, path: &Path, c: Rgba, width: f32, alpha: f32, glow: f32) {
    if alpha <= 0.002 {
        return;
    }
    if glow > 0.0 {
        for (mult, a) in [(7.0, 0.035), (3.5, 0.08), (1.9, 0.18)] {
            frame.stroke(
                path,
                Stroke::default()
                    .with_color(color(c, alpha * a * glow.min(2.0)))
                    .with_width(width * mult)
                    .with_line_cap(LineCap::Round),
            );
        }
    }
    frame.stroke(path, Stroke::default().with_color(color(c, alpha)).with_width(width).with_line_cap(LineCap::Round));
}

/// A soft radial light: stacked discs whose alpha accumulates toward the centre.
pub fn radial_glow(frame: &mut Frame, center: Point, radius: f32, c: Rgba, intensity: f32) {
    if intensity <= 0.002 || radius <= 0.5 {
        return;
    }
    // Many thin steps with a smooth falloff, so no banding shows; small glows
    // need fewer steps.
    let layers = (radius / 9.0).clamp(5.0, 26.0) as usize;
    let per = 0.075 * 26.0 / layers as f32;
    for i in 0..layers {
        let f = 1.0 - i as f32 / layers as f32; // 1 → small
        let a = intensity * per * (0.35 + 0.65 * (1.0 - f));
        frame.fill(&Path::circle(center, radius * f.powf(0.85)), color(c, a));
    }
}

/// An arc from `start` sweeping `sweep` radians (clockwise on screen).
pub fn arc(center: Point, radius: f32, start: f32, sweep: f32) -> Path {
    Path::new(|b| {
        b.arc(Arc { center, radius, start_angle: Radians(start), end_angle: Radians(start + sweep) });
    })
}

pub fn polar(center: Point, radius: f32, angle: f32) -> Point {
    Point::new(center.x + radius * angle.cos(), center.y + radius * angle.sin())
}

/// `count` radial ticks between `r0` and `r1`, as one path. `len(i)` scales each
/// tick's length (1.0 = full), so rings can react to audio.
pub fn ticks(center: Point, r0: f32, r1: f32, count: usize, rotation: f32, len: impl Fn(usize) -> f32) -> Path {
    Path::new(|b| {
        for i in 0..count {
            let a = rotation + i as f32 / count as f32 * TAU;
            let l = len(i);
            if l <= 0.0 {
                continue;
            }
            b.move_to(polar(center, r0, a));
            b.line_to(polar(center, r0 + (r1 - r0) * l, a));
        }
    })
}

/// L-shaped brackets on the four corners of `rect`. `progress` (0..1) draws them in.
pub fn corner_brackets(origin: Point, size: Size, arm: f32, progress: f32) -> Path {
    let p = progress.clamp(0.0, 1.0);
    let l = arm * p;
    let (x0, y0, x1, y1) = (origin.x, origin.y, origin.x + size.width, origin.y + size.height);
    Path::new(|b| {
        for (cx, cy, dx, dy) in [(x0, y0, 1.0, 1.0), (x1, y0, -1.0, 1.0), (x0, y1, 1.0, -1.0), (x1, y1, -1.0, -1.0)] {
            b.move_to(Point::new(cx + dx * l, cy));
            b.line_to(Point::new(cx, cy));
            b.line_to(Point::new(cx, cy + dy * l));
        }
    })
}

/// A horizontal ruler: a baseline with `minor` ticks, every `major`-th one taller.
pub fn ruler(start: Point, width: f32, minor: usize, major: usize, tick: f32, progress: f32) -> Path {
    let w = width * progress.clamp(0.0, 1.0);
    Path::new(|b| {
        b.move_to(start);
        b.line_to(start + Vector::new(w, 0.0));
        for i in 0..=minor {
            let x = width * i as f32 / minor as f32;
            if x > w {
                break;
            }
            let h = if major > 0 && i % major == 0 { tick * 2.2 } else { tick };
            b.move_to(start + Vector::new(x, 0.0));
            b.line_to(start + Vector::new(x, -h));
        }
    })
}

/// Horizontal placement of a label relative to its anchor point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Left,
    Center,
    Right,
}

/// A text style: family, weight, size, tracking (em) and colour.
#[derive(Debug, Clone, Copy)]
pub struct Label<'a> {
    pub family: &'a str,
    pub weight: Weight,
    pub size: f32,
    pub tracking: f32,
    pub color: Color,
}

impl Label<'_> {
    pub fn width(&self, text: &str) -> f32 {
        fonts::width(self.family, self.weight, text, self.size, self.tracking)
    }

    /// Draw `text` with its vertical centre at `at.y`. Returns the drawn width.
    pub fn draw(&self, frame: &mut Frame, text: &str, at: Point, anchor: Anchor) -> f32 {
        let width = self.width(text);
        let mut x = match anchor {
            Anchor::Left => at.x,
            Anchor::Center => at.x - width / 2.0,
            Anchor::Right => at.x - width,
        };
        let font = fonts::font(self.family, self.weight);
        if self.tracking.abs() < 1e-3 {
            frame.fill_text(self.text(text.to_string(), Point::new(x, at.y), font));
            return width;
        }
        for ch in text.chars() {
            if ch != ' ' {
                frame.fill_text(self.text(ch.to_string(), Point::new(x, at.y), font));
            }
            x += (fonts::advance_em(self.family, self.weight, ch) + self.tracking) * self.size;
        }
        width
    }

    fn text(&self, content: String, position: Point, font: iced::Font) -> Text {
        Text {
            content,
            position,
            color: self.color,
            size: self.size.into(),
            font,
            align_x: text::Alignment::Left,
            align_y: alignment::Vertical::Center,
            ..Text::default()
        }
    }
}

/// Split `text` into lines no wider than `max` for `label`, at spaces.
pub fn wrap(label: &Label<'_>, text: &str, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if !line.is_empty() && label.width(&candidate) > max {
            lines.push(std::mem::take(&mut line));
            line = word.to_string();
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces() {
        let label =
            Label { family: "JetBrains Mono", weight: Weight::Normal, size: 10.0, tracking: 0.0, color: Color::WHITE };
        // Each mono glyph is 6 px wide at size 10.
        let lines = wrap(&label, "one two three four", 60.0);
        assert_eq!(lines, ["one two", "three four"]);
        assert_eq!(wrap(&label, "", 60.0), Vec::<String>::new());
        assert_eq!(wrap(&label, "unbreakablewordhere", 30.0), ["unbreakablewordhere"]);
    }

    #[test]
    fn color_multiplies_alpha() {
        let c = color(Rgba { r: 255, g: 0, b: 0, a: 128 }, 0.5);
        assert!((c.a - 0.251).abs() < 0.01);
    }
}
