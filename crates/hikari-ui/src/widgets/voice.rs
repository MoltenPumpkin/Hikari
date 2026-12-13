//! The voice: the orb, the transcript and the suggestions. Only the
//! dashboard with the voice shows them live.

use super::{Cx, GridModel, Widget};
use crate::anim::{OrbMotion, ease_out_cubic};
use crate::core_hud::state_label;
use crate::hud::{self, Anchor, Label, color};
use crate::orb;
use hikari_core::color::Rgba;
use hikari_core::ipc::{CaptionKind, Speaker, VoicePhase, VoiceState};
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path};
use iced::{Point, Rectangle};

pub struct Orb;
impl Widget for Orb {
    fn name(&self) -> &'static str {
        "orb"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        draw_orb(f, cx.m, r, cx.u, cx.fade);
    }
}

pub struct Transcript;
impl Widget for Transcript {
    fn name(&self) -> &'static str {
        "transcript"
    }
    fn title(&self) -> Option<&'static str> {
        Some("TRANSCRIPT")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        draw_transcript(f, cx.m, b, cx.u, cx.fade);
    }
}

pub struct Suggestions;
impl Widget for Suggestions {
    fn name(&self) -> &'static str {
        "suggestions"
    }
    fn title(&self) -> Option<&'static str> {
        Some("YOU CAN SAY")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        draw_suggestions(f, cx.m, b, cx.u, cx.fade);
    }
}

fn micro<'a>(family: &'a str, size: f32, c: Rgba, alpha: f32) -> Label<'a> {
    Label { family, weight: Weight::Medium, size, tracking: 0.32, color: color(c, alpha) }
}

/// The orb: live on the dashboard with the voice, resting elsewhere.
fn draw_orb(f: &mut Frame, m: &GridModel<'_>, r: Rectangle, u: f32, fade: f32) {
    let th = m.theme;
    let c = &th.colors;
    let sans = th.fonts.sans.as_str();
    // Room below for the state, the level bars and a caption when there is space.
    let below = if r.height > r.width * 0.9 { (r.height * 0.32).min(150.0 * u) } else { 0.0 };
    let radius = ((r.width * 0.5).min((r.height - below) * 0.5) * 0.82).max(4.0);
    let center = Point::new(r.center_x(), r.y + (r.height - below) / 2.0);
    let rest = OrbMotion::default();
    let idle = VoiceState::default();
    let (motion, voice) = if m.voiced { (m.motion, m.voice) } else { (&rest, &idle) };
    orb::draw(
        f,
        &orb::OrbFrame {
            center,
            radius,
            unit: (radius / 218.0).max(0.25),
            theme: th,
            motion,
            time: m.time,
            reveal: ease_out_cubic(m.reveal),
            reduced_motion: m.setup.ui.reduced_motion,
        },
    );
    if below <= 0.0 {
        return;
    }
    let (state, tone) = if m.voiced { state_label(voice, th) } else { ("STANDING BY".into(), c.text_dim) };
    let sy = center.y + radius + 26.0 * u;
    let sw = micro(sans, 11.0 * u, tone, fade).draw(f, &state, Point::new(center.x + 8.0 * u, sy), Anchor::Center);
    f.fill(&Path::circle(Point::new(center.x - sw / 2.0 - 5.0 * u, sy), 2.4 * u), color(tone, fade));
    if !m.voiced {
        return;
    }
    let armed = if voice.phase == VoicePhase::Listening { 1.0 } else { 0.0 };
    let bar_w = (r.width * 0.7).min(300.0 * u);
    crate::meter::draw(
        f,
        m.bars,
        Point::new(center.x, sy + 26.0 * u),
        bar_w,
        26.0 * u,
        u,
        c.secondary,
        c.primary,
        th.glow,
        armed,
        fade,
    );
    if let Some(cap) = m.caption {
        let (text, tone) = match (cap.kind, cap.speaker) {
            (CaptionKind::Heard, _) => (format!("“{}”", cap.text), c.text_dim.mix(c.text, 0.35)),
            (CaptionKind::Said, Speaker::Claude) => (cap.text.clone(), c.claude.mix(c.text, 0.35)),
            (CaptionKind::Said, Speaker::Hikari) => (cap.text.clone(), c.text),
        };
        let label =
            Label { family: sans, weight: Weight::Light, size: 16.0 * u, tracking: 0.0, color: color(tone, fade) };
        let mut lines = hud::wrap(&label, &text, r.width * 0.9);
        let room = ((r.y + r.height - (sy + 56.0 * u)) / (21.0 * u)).floor().max(0.0) as usize;
        if lines.len() > room.min(3) {
            lines.truncate(room.min(3));
            if let Some(last) = lines.last_mut() {
                last.push('…');
            }
        }
        for (i, line) in lines.iter().enumerate() {
            label.draw(f, line, Point::new(center.x, sy + 60.0 * u + i as f32 * 21.0 * u), Anchor::Center);
        }
    }
}

/// What was said, newest at the bottom, with the words being said now last.
fn draw_transcript(f: &mut Frame, m: &GridModel<'_>, b: Rectangle, u: f32, fade: f32) {
    let th = m.theme;
    let c = &th.colors;
    let sans = th.fonts.sans.as_str();
    let line_h = 20.0 * u;
    let meta_h = 16.0 * u;
    let gap = 12.0 * u;
    let mut entries: Vec<(String, Rgba, String, Rgba, bool)> = Vec::new();
    if let Some(live) = m.live.filter(|l| !l.text.is_empty()) {
        entries.push(("YOU · NOW".into(), c.secondary, live.text.clone(), c.text, true));
    }
    for line in m.transcript.iter().rev() {
        let (who, tone, text_tone) = match (line.you, line.speaker) {
            (true, _) => ("YOU", c.secondary, c.text.mix(c.text_dim, 0.25)),
            (false, Speaker::Claude) => ("CLAUDE", c.claude, c.claude.mix(c.text, 0.5)),
            (false, Speaker::Hikari) => ("HIKARI", c.primary, c.text_dim),
        };
        entries.push((format!("{who} · {}", line.time), tone, line.text.clone(), text_tone, false));
    }
    if entries.is_empty() {
        let hint = if m.voiced && m.voice.phase == VoicePhase::Listening {
            "LISTENING · SPEAK FREELY"
        } else {
            "NOTHING SAID YET"
        };
        micro(sans, 9.5 * u, c.text_dim, 0.7 * fade).draw(f, hint, Point::new(b.x, b.y + 6.0 * u), Anchor::Left);
        return;
    }
    let mut y = b.y + b.height;
    for (k, (meta, meta_tone, text, text_tone, live)) in entries.into_iter().enumerate() {
        let label =
            Label { family: sans, weight: Weight::Light, size: 14.5 * u, tracking: 0.0, color: color(text_tone, 1.0) };
        let mut lines = hud::wrap(&label, &text, b.width);
        if lines.len() > 3 {
            if live {
                lines.drain(..lines.len() - 3);
                lines[0].insert(0, '…');
            } else {
                lines.truncate(3);
                lines[2].push('…');
            }
        }
        let h = meta_h + lines.len() as f32 * line_h;
        if y - h < b.y {
            break;
        }
        y -= h;
        let a = fade * (1.0 - (k as f32 * 0.14).min(0.6));
        micro(sans, 9.0 * u, meta_tone, a).draw(f, &meta, Point::new(b.x, y + 6.0 * u), Anchor::Left);
        let label = Label { color: color(text_tone, a), ..label };
        for (i, line) in lines.iter().enumerate() {
            label.draw(f, line, Point::new(b.x, y + meta_h + line_h * (i as f32 + 0.5)), Anchor::Left);
        }
        y -= gap;
    }
}

/// Commands that what is being said may be heading for.
fn draw_suggestions(f: &mut Frame, m: &GridModel<'_>, b: Rectangle, u: f32, fade: f32) {
    let th = m.theme;
    let c = &th.colors;
    let sans = th.fonts.sans.as_str();
    let Some(live) = m.live.filter(|l| !l.suggestions.is_empty() && m.voiced) else {
        micro(sans, 9.5 * u, c.text_dim, 0.7 * fade).draw(
            f,
            "IDEAS APPEAR AS YOU SPEAK",
            Point::new(b.x, b.y + 6.0 * u),
            Anchor::Left,
        );
        return;
    };
    let size = 15.0 * u;
    let step = 46.0 * u;
    let mut y = b.y + 10.0 * u;
    for (i, s) in live.suggestions.iter().enumerate() {
        if y + 20.0 * u > b.y + b.height {
            break;
        }
        let a = fade * (1.0 - i as f32 * 0.12);
        let words: Vec<&str> = s.phrase.split_whitespace().collect();
        let n = s.matched.min(words.len());
        let head = words[..n].join(" ");
        let tail = words[n..].join(" ");
        let said = Label { family: sans, weight: Weight::Normal, size, tracking: 0.0, color: color(c.primary, a) };
        let rest = Label { family: sans, weight: Weight::Light, size, tracking: 0.0, color: color(c.text, 0.85 * a) };
        let mut x = b.x;
        if !head.is_empty() {
            x += said.draw(f, &head, Point::new(x, y), Anchor::Left) + said.width(" ");
        }
        rest.draw(f, &tail, Point::new(x, y), Anchor::Left);
        micro(sans, 8.5 * u, c.text_dim, 0.85 * a).draw(
            f,
            &s.summary.to_uppercase(),
            Point::new(b.x, y + 18.0 * u),
            Anchor::Left,
        );
        y += step;
    }
}

/// A small orb in the corner of a dashboard shown in the HUD's place, so the
/// voice stays visible: it grows while Hikari listens or speaks.
pub fn pip(f: &mut Frame, m: &GridModel<'_>, size: iced::Size, u: f32, fade: f32) {
    let c = &m.theme.colors;
    let active = m.voice.phase != VoicePhase::Idle || m.caption.is_some();
    let (w, h) = if active { (320.0 * u, 400.0 * u) } else { (120.0 * u, 150.0 * u) };
    let margin = 30.0 * u;
    let r = Rectangle { x: size.width - w - margin, y: size.height - h - margin, width: w, height: h };
    f.fill_rectangle(r.position(), r.size(), color(c.background, 0.86 * fade));
    let arm = 12.0 * u;
    let brackets = hud::corner_brackets(r.position(), r.size(), arm, fade);
    hud::glow_stroke(f, &brackets, c.secondary, u, 0.5 * fade, 0.0);
    let inner =
        Rectangle { x: r.x + 10.0 * u, y: r.y + 10.0 * u, width: r.width - 20.0 * u, height: r.height - 20.0 * u };
    if active {
        draw_orb(f, m, inner, u, fade);
    } else {
        let orb = Rectangle { height: inner.width * 0.88, ..inner };
        draw_orb(f, m, orb, u, fade);
        micro(&m.theme.fonts.sans, 8.0 * u, c.text_dim, 0.8 * fade).draw(
            f,
            "SAY “GO BACK”",
            Point::new(inner.center_x(), inner.y + inner.height - 4.0 * u),
            Anchor::Center,
        );
    }
}
