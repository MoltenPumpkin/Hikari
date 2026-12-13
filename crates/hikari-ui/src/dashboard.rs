//! Grid dashboards: widgets placed on a grid, filling a fullscreen window, a
//! sidebar, a panel or an ordinary window. Each widget scales to its cell.

use crate::anim::{OrbMotion, ease_out_cubic, stagger};
use crate::clock::ClockText;
use crate::core_hud::{Link, state_label};
use crate::hud::{self, Anchor, Label, color, glow_stroke};
use crate::orb;
use hikari_core::color::Rgba;
use hikari_core::dashboard::{Dashboard, Mode, WidgetKind};
use hikari_core::ipc::{
    Caption, CaptionKind, Live, Screen, ShellSetup, Speaker, TranscriptLine, VoicePhase, VoiceState,
};
use hikari_core::theme::Theme;
use iced::font::Weight;
use iced::widget::canvas::{self, Cache, Frame, Geometry, Path};
use iced::{Point, Rectangle, Renderer, Size, mouse};

/// Everything one frame of a dashboard needs.
pub struct GridModel<'a> {
    pub setup: &'a ShellSetup,
    pub theme: &'a Theme,
    pub dashboard: &'a Dashboard,
    pub screen: &'a Screen,
    pub clock: &'a ClockText,
    pub motion: &'a OrbMotion,
    pub voice: &'a VoiceState,
    /// This dashboard has the voice: its orb is live and shows what is said.
    pub voiced: bool,
    pub caption: Option<&'a Caption>,
    pub bars: &'a [f32],
    pub transcript: &'a [TranscriptLine],
    pub live: Option<&'a Live>,
    pub reveal: f32,
    pub time: f32,
    pub link: Link,
    pub background: f32,
}

pub struct GridView<'a> {
    pub model: GridModel<'a>,
    pub still: &'a Cache,
}

/// Each widget's rectangle in a window of `size`, leaving `margin` around
/// the edge and `gap` between cells.
pub fn cells(d: &Dashboard, size: Size, margin: f32, gap: f32) -> Vec<(WidgetKind, Rectangle)> {
    let [cols, rows] = d.grid;
    let (cols, rows) = (f32::from(cols.max(1)), f32::from(rows.max(1)));
    let inner = Size::new((size.width - 2.0 * margin).max(1.0), (size.height - 2.0 * margin).max(1.0));
    let (cw, ch) = (inner.width / cols, inner.height / rows);
    d.widgets
        .iter()
        .map(|w| {
            let x = margin + f32::from(w.at[0]) * cw + gap / 2.0;
            let y = margin + f32::from(w.at[1]) * ch + gap / 2.0;
            let width = (f32::from(w.size[0]) * cw - gap).max(1.0);
            let height = (f32::from(w.size[1]) * ch - gap).max(1.0);
            (w.kind, Rectangle { x, y, width, height })
        })
        .collect()
}

/// Sizes: one unit is a logical pixel in docked windows, and scales with
/// the window when the dashboard fills a monitor.
fn unit(d: &Dashboard, size: Size) -> f32 {
    match d.mode {
        Mode::Fullscreen => (size.width / 1920.0).min(size.height / 1080.0).max(0.4),
        _ => 1.0,
    }
}

impl<Message> canvas::Program<Message> for GridView<'_> {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let m = &self.model;
        let size = bounds.size();
        let u = unit(m.dashboard, size);
        let margin = if m.dashboard.mode == Mode::Fullscreen { 40.0 * u } else { 12.0 * u };
        let gap = 14.0 * u;
        let cells = cells(m.dashboard, size, margin, gap);
        let mut back = Frame::new(renderer, size);
        hud::background(&mut back, size, m.theme, m.background);
        let still = self.still.draw(renderer, size, |f| {
            for (kind, r) in &cells {
                draw_frame(f, m, *kind, *r, u);
            }
        });
        let mut f = Frame::new(renderer, size);
        for (kind, r) in &cells {
            draw_widget(&mut f, m, *kind, *r, u);
        }
        vec![back.into_geometry(), still, f.into_geometry()]
    }
}

fn fade(m: &GridModel<'_>) -> f32 {
    stagger(ease_out_cubic(m.reveal), 0.2, 1.0)
}

fn micro<'a>(family: &'a str, size: f32, c: Rgba, alpha: f32) -> Label<'a> {
    Label { family, weight: Weight::Medium, size, tracking: 0.32, color: color(c, alpha) }
}

/// The largest size, up to `max`, at which `text` fits in `width`.
fn fit(label: &Label<'_>, text: &str, width: f32, max: f32) -> f32 {
    let at = Label { size: 100.0, ..*label };
    let w = at.width(text).max(1.0);
    (width / w * 100.0).min(max).max(1.0)
}

/// Brackets on each widget's corners, and a title on the panels that list things.
fn draw_frame(f: &mut Frame, m: &GridModel<'_>, kind: WidgetKind, r: Rectangle, u: f32) {
    let th = m.theme;
    let c = &th.colors;
    let a = ease_out_cubic(m.reveal);
    let arm = (14.0 * u).min(r.width / 4.0).min(r.height / 4.0);
    let brackets = hud::corner_brackets(r.position(), r.size(), arm, stagger(a, 0.0, 0.6));
    glow_stroke(f, &brackets, c.secondary, 1.0 * u, 0.45, th.glow * 0.3);
    let title = match kind {
        WidgetKind::Transcript => "TRANSCRIPT",
        WidgetKind::Suggestions => "YOU CAN SAY",
        WidgetKind::Screen => "DISPLAY",
        _ => return,
    };
    let fade = stagger(a, 0.3, 1.0);
    let x = r.x + 14.0 * u;
    let y = r.y + 18.0 * u;
    micro(&th.fonts.sans, 10.5 * u, c.primary, fade).draw(f, title, Point::new(x, y), Anchor::Left);
    let rule = Path::line(Point::new(x, y + 12.0 * u), Point::new(r.x + r.width - 14.0 * u, y + 12.0 * u));
    glow_stroke(f, &rule, c.secondary, 1.0 * u, 0.3 * fade, 0.0);
}

/// The space under a panel title.
fn body(r: Rectangle, u: f32) -> Rectangle {
    let top = 40.0 * u;
    Rectangle {
        x: r.x + 14.0 * u,
        y: r.y + top,
        width: (r.width - 28.0 * u).max(1.0),
        height: (r.height - top - 10.0 * u).max(1.0),
    }
}

fn draw_widget(f: &mut Frame, m: &GridModel<'_>, kind: WidgetKind, r: Rectangle, u: f32) {
    let th = m.theme;
    let c = &th.colors;
    let fade = fade(m);
    if fade <= 0.0 {
        return;
    }
    let sans = th.fonts.sans.as_str();
    let mono = th.fonts.mono.as_str();
    let center = r.center();
    let pad = 0.86;
    match kind {
        WidgetKind::Clock => {
            let big = Label {
                family: mono,
                weight: Weight::ExtraLight,
                size: 100.0,
                tracking: -0.02,
                color: color(c.text, fade),
            };
            let side_text =
                if m.clock.seconds.is_empty() { m.clock.meridiem.as_str() } else { m.clock.seconds.as_str() };
            // The digits with room for seconds or AM/PM beside them, at about a third of their size.
            let probe = format!("{}{}", m.clock.main, " ".repeat(side_text.chars().count().div_ceil(2) + 1));
            let size = fit(&big, &probe, r.width * pad, r.height * 0.62);
            let big = Label { size, ..big };
            let side = Label {
                family: mono,
                weight: Weight::Light,
                size: size * 0.3,
                tracking: 0.0,
                color: color(c.text_dim, fade),
            };
            let mer = Label {
                family: sans,
                weight: Weight::Medium,
                size: size * 0.15,
                tracking: 0.3,
                color: color(c.primary, fade),
            };
            let main_w = big.width(&m.clock.main);
            let side_w = side.width(&m.clock.seconds).max(mer.width(&m.clock.meridiem));
            let gap = if side_w > 0.0 { size * 0.14 } else { 0.0 };
            let x0 = center.x - (main_w + gap + side_w) / 2.0;
            big.draw(f, &m.clock.main, Point::new(x0, center.y), Anchor::Left);
            let sx = x0 + main_w + gap;
            if !m.clock.seconds.is_empty() {
                side.draw(f, &m.clock.seconds, Point::new(sx, center.y - size * 0.15), Anchor::Left);
            }
            if !m.clock.meridiem.is_empty() {
                let y = if m.clock.seconds.is_empty() { center.y + size * 0.16 } else { center.y + size * 0.22 };
                mer.draw(f, &m.clock.meridiem, Point::new(sx + size * 0.03, y), Anchor::Left);
            }
        }
        WidgetKind::Date => {
            let label = Label {
                family: sans,
                weight: Weight::Medium,
                size: 100.0,
                tracking: 0.42,
                color: color(c.secondary, fade),
            };
            let size = fit(&label, &m.clock.date, r.width * 0.8, (r.height * 0.42).min(30.0 * u));
            let label = Label { size, ..label };
            let w = label.draw(f, &m.clock.date, center, Anchor::Center);
            let room = (r.width - w) / 2.0;
            if room > 40.0 * u {
                for dir in [-1.0, 1.0] {
                    let near = center.x + dir * (w / 2.0 + 14.0 * u);
                    let far = near + dir * (room - 24.0 * u).min(60.0 * u);
                    glow_stroke(
                        f,
                        &Path::line(Point::new(near, center.y), Point::new(far, center.y)),
                        c.secondary,
                        1.0 * u,
                        0.5 * fade,
                        0.0,
                    );
                }
            }
        }
        WidgetKind::Greeting => {
            let name = m.setup.user_name.to_uppercase();
            let text =
                if name.is_empty() { m.clock.greeting.to_string() } else { format!("{}, {name}", m.clock.greeting) };
            let label = Label {
                family: sans,
                weight: Weight::Medium,
                size: 100.0,
                tracking: 0.36,
                color: color(c.text, 0.9 * fade),
            };
            let size = fit(&label, &text, r.width * pad, (r.height * 0.4).min(26.0 * u));
            Label { size, ..label }.draw(f, &text, center, Anchor::Center);
        }
        WidgetKind::Day => {
            let w = r.width * 0.86;
            let start = Point::new(center.x - w / 2.0, center.y + 2.0 * u);
            let ruler = hud::ruler(start, w, 96, 12, 5.0 * u, stagger(ease_out_cubic(m.reveal), 0.2, 0.9));
            glow_stroke(f, &ruler, c.secondary, 1.0 * u, 0.45 * fade, th.glow * 0.3);
            if r.height > 40.0 * u {
                let labels: [&str; 5] = if m.setup.clock.clock_24h {
                    ["00", "06", "12", "18", "24"]
                } else {
                    ["12A", "6A", "12P", "6P", "12A"]
                };
                let small = micro(sans, 9.0 * u, c.text_dim, fade * 0.8);
                for (i, t) in labels.iter().enumerate() {
                    small.draw(f, t, Point::new(start.x + w * i as f32 / 4.0, start.y + 14.0 * u), Anchor::Center);
                }
            }
            let x = start.x + w * m.clock.day_fraction;
            let marker = Path::line(Point::new(x, start.y - 18.0 * u), Point::new(x, start.y + 3.0 * u));
            glow_stroke(f, &marker, c.primary, 1.5 * u, fade, th.glow);
            f.fill(&Path::circle(Point::new(x, start.y - 20.0 * u), 2.4 * u), color(c.primary, fade));
        }
        WidgetKind::Orb => draw_orb(f, m, r, u, fade),
        WidgetKind::Transcript => draw_transcript(f, m, body(r, u), u, fade),
        WidgetKind::Suggestions => draw_suggestions(f, m, body(r, u), u, fade),
        WidgetKind::Screen => {
            let b = body(r, u);
            let s = m.screen;
            let big =
                Label { family: sans, weight: Weight::Light, size: 100.0, tracking: 0.0, color: color(c.text, fade) };
            let name = if s.label.is_empty() { "Display".to_string() } else { s.label.clone() };
            let size = fit(&big, &name, b.width, (b.height * 0.4).min(24.0 * u));
            Label { size, ..big }.draw(f, &name, Point::new(b.x, b.y + size * 0.6), Anchor::Left);
            let hz = (s.refresh_mhz as f32 / 1000.0).round();
            let facts = if s.width_px == 0 {
                "SIZE UNKNOWN".to_string()
            } else if hz > 0.0 {
                format!("{} · {}×{} · {hz} HZ", s.connector, s.width_px, s.height_px)
            } else {
                format!("{} · {}×{}", s.connector, s.width_px, s.height_px)
            };
            micro(sans, 10.0 * u, c.text_dim, fade).draw(
                f,
                &facts,
                Point::new(b.x, b.y + size * 1.3 + 8.0 * u),
                Anchor::Left,
            );
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_core::dashboard::Dashboards;

    #[test]
    fn widgets_fill_their_cells() {
        let all = Dashboards::from_sources(&[]);
        let d = all.get("sidebar").unwrap();
        // One column, twelve rows, in a 380×1210 sidebar with a 5 px margin and no gaps.
        let c = cells(d, Size::new(380.0, 1210.0), 5.0, 0.0);
        assert_eq!(c[0].0, WidgetKind::Clock);
        assert_eq!(c[0].1, Rectangle { x: 5.0, y: 5.0, width: 370.0, height: 200.0 });
        let transcript = c.iter().find(|(k, _)| *k == WidgetKind::Transcript).unwrap().1;
        assert_eq!(transcript.y + transcript.height, 1205.0);
    }
}
