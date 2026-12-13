//! The Core HUD: the fullscreen command centre with the clock, the orb and
//! the transcript. Laid out on a 1920×1080 design grid scaled to the window,
//! so it looks the same on a laptop panel and a 4K monitor.

use crate::anim::{OrbMotion, ease_out_cubic, stagger};
use crate::clock::ClockText;
use crate::hud::{self, Anchor, Label, color, glow_stroke};
use crate::orb;
use hikari_core::color::Rgba;
use hikari_core::ipc::{
    Caption, CaptionKind, Live, Screen, ShellSetup, Speaker, TranscriptLine, VoicePhase, VoiceState,
};
use iced::font::Weight;
use iced::widget::canvas::{self, Cache, Frame, Geometry, Path};
use iced::{Point, Rectangle, Renderer, Size, Theme, mouse};

/// The connection to the daemon, as shown in the corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connected,
    Connecting,
    /// Running standalone with `--preview`.
    Preview,
}

/// Everything one frame needs.
pub struct Model<'a> {
    pub setup: &'a ShellSetup,
    /// The dashboard's theme, or the HUD's.
    pub theme: &'a hikari_core::theme::Theme,
    /// How opaque the window's background is, 0..1.
    pub background: f32,
    /// The monitor the HUD is on.
    pub screen: Option<&'a Screen>,
    pub clock: &'a ClockText,
    pub motion: &'a OrbMotion,
    pub voice: &'a VoiceState,
    pub caption: Option<&'a Caption>,
    /// The voice level bars, 0..1 each.
    pub bars: &'a [f32],
    /// The recent conversation, oldest first.
    pub transcript: &'a [TranscriptLine],
    /// What is being said right now.
    pub live: Option<&'a Live>,
    /// Open/close progress, 0..1.
    pub reveal: f32,
    pub time: f32,
    pub link: Link,
    /// The orb is idle and settled, so its base layer can come from the cache.
    pub orb_still: bool,
    /// What the media players are playing.
    pub media: Option<&'a crate::media::MediaState>,
}

/// The canvas program: a cached layer for still line work and a fresh layer
/// for everything that moves.
pub struct CoreHud<'a> {
    pub model: Model<'a>,
    pub still: &'a Cache,
    pub orb_base: &'a Cache,
}

impl<Message> canvas::Program<Message> for CoreHud<'_> {
    type State = ();

    fn draw(&self, (): &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let layout = Layout::new(bounds.size(), self.model.setup);
        let mut back = Frame::new(renderer, bounds.size());
        crate::hud::background(&mut back, bounds.size(), self.model.theme, self.model.background);
        let still = self.still.draw(renderer, bounds.size(), |f| draw_still(f, &self.model, &layout));
        let t0 = std::time::Instant::now();
        let orb = orb_frame(&self.model, &layout);
        let mut layers = vec![back.into_geometry(), still];
        if self.model.orb_still {
            layers.push(self.orb_base.draw(renderer, bounds.size(), |f| orb::draw_base(f, &orb)));
        }
        let mut f = Frame::new(renderer, bounds.size());
        if self.model.orb_still {
            orb::draw_motion(&mut f, &orb);
        } else {
            orb::draw(&mut f, &orb);
        }
        draw_live(&mut f, &self.model, &layout);
        layers.push(f.into_geometry());
        if std::env::var_os("HIKARI_FRAME_TIMES").is_some() {
            eprintln!("draw_live {:?}", t0.elapsed());
        }
        layers
    }
}

/// Positions and sizes for the current window.
pub struct Layout {
    pub size: Size,
    /// Design unit: 1.0 on a 1920×1080 logical window.
    pub u: f32,
    /// Text-size multiplier from the desktop's accessibility setting.
    pub ts: f32,
    pub margin: f32,
    pub center: Point,
    pub orb_r: f32,
    pub clock_y: f32,
    pub ruler_y: f32,
    pub ruler_w: f32,
}

impl Layout {
    pub fn new(size: Size, setup: &ShellSetup) -> Self {
        let u = (size.width / 1920.0).min(size.height / 1080.0).max(0.2);
        let ts = (setup.session.text_scale as f32).clamp(0.75, 2.0);
        let margin = 40.0 * u;
        let center = Point::new(size.width / 2.0, size.height / 2.0 + 16.0 * u);
        let orb_r = 218.0 * u;
        Self {
            size,
            u,
            ts,
            margin,
            center,
            orb_r,
            clock_y: center.y - orb_r - 175.0 * u,
            ruler_y: size.height - margin - 62.0 * u,
            ruler_w: 720.0 * u,
        }
    }

    fn micro<'a>(&self, family: &'a str, size: f32, c: Rgba, alpha: f32) -> Label<'a> {
        Label { family, weight: Weight::Medium, size: size * self.u * self.ts, tracking: 0.32, color: color(c, alpha) }
    }
}

fn orb_frame<'a>(m: &'a Model<'_>, l: &Layout) -> orb::OrbFrame<'a> {
    orb::OrbFrame {
        center: l.center,
        radius: l.orb_r,
        unit: l.u,
        theme: m.theme,
        motion: m.motion,
        time: m.time,
        reveal: ease_out_cubic(m.reveal),
        reduced_motion: m.setup.ui.reduced_motion,
    }
}

fn draw_still(f: &mut Frame, m: &Model<'_>, l: &Layout) {
    let th = &m.theme;
    let c = &th.colors;
    let u = l.u;
    let a = ease_out_cubic(m.reveal);
    let sans = th.fonts.sans.as_str();

    // Corner brackets frame the screen; they draw in as the HUD opens.
    let inset = Point::new(l.margin, l.margin);
    let frame_size = Size::new(l.size.width - 2.0 * l.margin, l.size.height - 2.0 * l.margin);
    let brackets = hud::corner_brackets(inset, frame_size, 46.0 * u, stagger(a, 0.0, 0.6));
    glow_stroke(f, &brackets, c.secondary, 1.5 * u, 0.75, th.glow * 0.5);

    let fade = stagger(a, 0.3, 1.0);
    if fade <= 0.0 {
        return;
    }
    // Top left: name and which screen this is.
    let left = l.margin + 22.0 * u;
    let top = l.margin + 28.0 * u;
    Label {
        family: sans,
        weight: Weight::Medium,
        size: 18.0 * u * l.ts,
        tracking: 0.55,
        color: color(c.primary, fade),
    }
    .draw(f, "HIKARI", Point::new(left, top), Anchor::Left);
    let rule = Path::line(
        Point::new(left, top + 18.0 * u),
        Point::new(left + 190.0 * u * stagger(a, 0.3, 0.9), top + 18.0 * u),
    );
    glow_stroke(f, &rule, c.secondary, 1.0 * u, 0.5 * fade, th.glow * 0.4);
    let screen = m.screen.map(|s| s.label.to_uppercase()).unwrap_or_else(|| "DISPLAY".into());
    l.micro(sans, 11.0, c.text_dim, fade).draw(
        f,
        &format!("CORE HUD · {screen}"),
        Point::new(left, top + 36.0 * u),
        Anchor::Left,
    );

    // Bottom right: version and display facts.
    let right = l.size.width - l.margin - 22.0 * u;
    let bottom = l.size.height - l.margin - 26.0 * u;
    let micro = l.micro(sans, 10.5, c.text_dim, fade * 0.9);
    micro.draw(
        f,
        &format!("HIKARI {} · {}", env!("CARGO_PKG_VERSION"), th.name.to_uppercase()),
        Point::new(right, bottom),
        Anchor::Right,
    );
    if let Some(s) = m.screen {
        let hz = (s.refresh_mhz as f32 / 1000.0).round();
        micro.draw(
            f,
            &format!("{}×{} · {hz} HZ", s.width_px, s.height_px),
            Point::new(right, bottom - 20.0 * u),
            Anchor::Right,
        );
    }

    // The day ruler: 24 hours in quarter-hour ticks.
    let start = Point::new(l.center.x - l.ruler_w / 2.0, l.ruler_y);
    let ruler = hud::ruler(start, l.ruler_w, 96, 12, 6.0 * u, stagger(a, 0.2, 0.9));
    glow_stroke(f, &ruler, c.secondary, 1.0 * u, 0.45 * fade, th.glow * 0.3);
    let labels: [&str; 5] = if m.setup.clock.clock_24h {
        ["00", "06", "12", "18", "24"]
    } else {
        ["12 AM", "6 AM", "12 PM", "6 PM", "12 AM"]
    };
    let small = l.micro(sans, 9.5, c.text_dim, fade * 0.8);
    for (i, text) in labels.iter().enumerate() {
        small.draw(f, text, Point::new(start.x + l.ruler_w * i as f32 / 4.0, l.ruler_y + 16.0 * u), Anchor::Center);
    }
    small.draw(f, "DAY", Point::new(start.x - 22.0 * u, l.ruler_y - 4.0 * u), Anchor::Right);
}

fn draw_live(f: &mut Frame, m: &Model<'_>, l: &Layout) {
    let th = &m.theme;
    let c = &th.colors;
    let u = l.u;
    let a = ease_out_cubic(m.reveal);
    let fade = stagger(a, 0.35, 1.0);
    let sans = th.fonts.sans.as_str();
    let mono = th.fonts.mono.as_str();

    if fade <= 0.0 {
        return;
    }

    // Clock: big tabular digits, with seconds and AM/PM stacked beside them.
    let big = Label {
        family: mono,
        weight: Weight::ExtraLight,
        size: 112.0 * u,
        tracking: -0.02,
        color: color(c.text, fade),
    };
    let side =
        Label { family: mono, weight: Weight::Light, size: 34.0 * u, tracking: 0.0, color: color(c.text_dim, fade) };
    let mer =
        Label { family: sans, weight: Weight::Medium, size: 17.0 * u, tracking: 0.3, color: color(c.primary, fade) };
    let main_w = big.width(&m.clock.main);
    let side_w = side.width(&m.clock.seconds).max(mer.width(&m.clock.meridiem));
    let gap = if side_w > 0.0 { 16.0 * u } else { 0.0 };
    let x0 = l.center.x - (main_w + gap + side_w) / 2.0;
    big.draw(f, &m.clock.main, Point::new(x0, l.clock_y), Anchor::Left);
    let sx = x0 + main_w + gap;
    match (m.clock.seconds.is_empty(), m.clock.meridiem.is_empty()) {
        (false, false) => {
            side.draw(f, &m.clock.seconds, Point::new(sx, l.clock_y - 17.0 * u), Anchor::Left);
            mer.draw(f, &m.clock.meridiem, Point::new(sx + 3.0 * u, l.clock_y + 24.0 * u), Anchor::Left);
        }
        (false, true) => {
            side.draw(f, &m.clock.seconds, Point::new(sx, l.clock_y + 10.0 * u), Anchor::Left);
        }
        (true, false) => {
            mer.draw(f, &m.clock.meridiem, Point::new(sx, l.clock_y + 18.0 * u), Anchor::Left);
        }
        (true, true) => {}
    }

    // Date, between two short rules.
    let date_y = l.clock_y + 84.0 * u;
    let date = Label {
        family: sans,
        weight: Weight::Medium,
        size: 15.0 * u * l.ts,
        tracking: 0.42,
        color: color(c.secondary, fade),
    };
    let dw = date.draw(f, &m.clock.date, Point::new(l.center.x, date_y), Anchor::Center);
    for dir in [-1.0, 1.0] {
        let near = l.center.x + dir * (dw / 2.0 + 18.0 * u);
        let far = near + dir * 60.0 * u;
        glow_stroke(
            f,
            &Path::line(Point::new(near, date_y), Point::new(far, date_y)),
            c.secondary,
            1.0 * u,
            0.5 * fade,
            0.0,
        );
    }

    // Top right: greeting and the daemon link.
    let right = l.size.width - l.margin - 22.0 * u;
    let top = l.margin + 28.0 * u;
    let name = m.setup.user_name.to_uppercase();
    let greeting = if name.is_empty() { m.clock.greeting.to_string() } else { format!("{}, {name}", m.clock.greeting) };
    Label {
        family: sans,
        weight: Weight::Medium,
        size: 13.0 * u * l.ts,
        tracking: 0.36,
        color: color(c.text, 0.9 * fade),
    }
    .draw(f, &greeting, Point::new(right, top), Anchor::Right);
    let (link_text, link_color) = match m.link {
        Link::Connected => ("LINK ESTABLISHED", c.secondary),
        Link::Connecting => ("DAEMON OFFLINE · RECONNECTING", c.warning),
        Link::Preview => ("PREVIEW · NOT CONNECTED", c.text_dim),
    };
    let lw = l.micro(sans, 10.5, link_color, fade).draw(f, link_text, Point::new(right, top + 26.0 * u), Anchor::Right);
    let pulse = if m.link == Link::Connecting { 0.5 + 0.5 * (m.time * 4.0).sin() } else { 1.0 };
    f.fill(&Path::circle(Point::new(right - lw - 12.0 * u, top + 26.0 * u), 3.0 * u), color(link_color, fade * pulse));

    // State under the orb.
    let (state, state_color) = state_label(m.voice, th);
    let sy = l.center.y + l.orb_r + 40.0 * u;
    let sl = l.micro(sans, 12.5, state_color, fade);
    let sw = sl.draw(f, &state, Point::new(l.center.x + 9.0 * u, sy), Anchor::Center);
    let dot = Point::new(l.center.x - sw / 2.0 - 6.0 * u, sy);
    hud::radial_glow(f, dot, 8.0 * u, state_color, 0.6 * fade);
    f.fill(&Path::circle(dot, 2.6 * u), color(state_color, fade));

    // The voice level bars.
    let armed = if m.voice.phase == VoicePhase::Listening { 1.0 } else { 0.0 };
    crate::meter::draw(
        f,
        m.bars,
        Point::new(l.center.x, sy + 30.0 * u),
        300.0 * u,
        34.0 * u,
        u,
        c.secondary,
        c.primary,
        th.glow,
        armed,
        fade,
    );

    draw_transcript(f, m, l, fade);
    draw_suggestions(f, m, l, fade);
    if let Some(media) = m.media {
        // Bottom left, under the transcript.
        let place = crate::media::Place {
            x: l.margin + 22.0 * u,
            top: l.center.y + 292.0 * u,
            width: PANEL_W * u,
            u,
            ts: l.ts,
            theme: th,
            fade,
            time: m.time,
        };
        crate::media::draw(f, media, &place);
    }

    // Caption: what was heard (quoted, dim) or what is being said.
    if let Some(cap) = m.caption {
        let (text, tone) = match (cap.kind, cap.speaker) {
            (CaptionKind::Heard, _) => (format!("“{}”", cap.text), color(c.text_dim.mix(c.text, 0.35), fade)),
            (CaptionKind::Said, Speaker::Claude) => (cap.text.clone(), color(c.claude.mix(c.text, 0.35), fade)),
            (CaptionKind::Said, Speaker::Hikari) => (cap.text.clone(), color(c.text, fade)),
        };
        let label = Label { family: sans, weight: Weight::Light, size: 22.0 * u * l.ts, tracking: 0.0, color: tone };
        let mut lines = hud::wrap(&label, &text, 820.0 * u);
        if lines.len() > 2 {
            lines.truncate(2);
            lines[1].push('…');
        }
        let line_h = 27.0 * u * l.ts;
        for (i, line) in lines.iter().enumerate() {
            label.draw(f, line, Point::new(l.center.x, sy + 70.0 * u + i as f32 * line_h), Anchor::Center);
        }
    } else if m.voice.phase == VoicePhase::Idle {
        l.micro(sans, 10.0, c.text_dim, 0.7 * fade).draw(
            f,
            "ESC TO HIDE",
            Point::new(l.center.x, sy + 70.0 * u),
            Anchor::Center,
        );
    }

    // Now-marker on the day ruler.
    let x = l.center.x - l.ruler_w / 2.0 + l.ruler_w * m.clock.day_fraction;
    let marker = Path::line(Point::new(x, l.ruler_y - 22.0 * u), Point::new(x, l.ruler_y + 4.0 * u));
    glow_stroke(f, &marker, c.primary, 1.6 * u, fade, th.glow);
    f.fill(&Path::circle(Point::new(x, l.ruler_y - 24.0 * u), 2.6 * u), color(c.primary, fade));
}

/// Width of the side panels.
const PANEL_W: f32 = 400.0;

/// The panels' header: a spaced label over a rule, with an optional note on the right.
fn panel_header(f: &mut Frame, m: &Model<'_>, l: &Layout, x: f32, title: &str, note: &str, alpha: f32) -> f32 {
    let th = &m.theme;
    let c = &th.colors;
    let u = l.u;
    let y = l.center.y - 250.0 * u;
    l.micro(&th.fonts.sans, 11.0, c.primary, alpha).draw(f, title, Point::new(x, y), Anchor::Left);
    if !note.is_empty() {
        l.micro(&th.fonts.sans, 9.5, c.text_dim, alpha).draw(f, note, Point::new(x + PANEL_W * u, y), Anchor::Right);
    }
    let rule = Path::line(Point::new(x, y + 15.0 * u), Point::new(x + PANEL_W * u, y + 15.0 * u));
    glow_stroke(f, &rule, c.secondary, 1.0 * u, 0.4 * alpha, th.glow * 0.3);
    f.fill(&Path::rectangle(Point::new(x, y + 13.5 * u), Size::new(36.0 * u, 3.0 * u)), color(c.primary, alpha));
    y + 15.0 * u
}

/// Left: what was said, newest at the bottom, with the words being spoken now
/// below it.
fn draw_transcript(f: &mut Frame, m: &Model<'_>, l: &Layout, fade: f32) {
    let th = &m.theme;
    let c = &th.colors;
    let u = l.u;
    let sans = th.fonts.sans.as_str();
    let x = l.margin + 22.0 * u;
    let top = panel_header(f, m, l, x, "TRANSCRIPT", "", fade) + 22.0 * u;
    let bottom = l.center.y + 250.0 * u;
    let text_label = |tone: Rgba, alpha: f32| Label {
        family: sans,
        weight: Weight::Light,
        size: 16.0 * u * l.ts,
        tracking: 0.0,
        color: color(tone, alpha),
    };
    let line_h = 22.0 * u * l.ts;
    let meta_h = 18.0 * u;
    let gap = 16.0 * u;

    // Lay out from the bottom up: the live line, then the newest lines.
    let mut y = bottom;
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
        let hint =
            if m.voice.phase == VoicePhase::Listening { "LISTENING · SPEAK FREELY" } else { "NOTHING SAID YET" };
        l.micro(sans, 10.0, c.text_dim, 0.7 * fade).draw(f, hint, Point::new(x, top + 6.0 * u), Anchor::Left);
        return;
    }
    for (k, (meta, meta_tone, text, text_tone, live)) in entries.into_iter().enumerate() {
        let label = text_label(text_tone, 1.0);
        let mut lines = hud::wrap(&label, &text, PANEL_W * u);
        if lines.len() > 3 {
            // Keep the end of what is being said, the start of what was said.
            if live {
                lines.drain(..lines.len() - 3);
                lines[0].insert(0, '…');
            } else {
                lines.truncate(3);
                lines[2].push('…');
            }
        }
        let h = meta_h + lines.len() as f32 * line_h;
        if y - h < top {
            break;
        }
        y -= h;
        // Older lines fade toward the top.
        let age = (k as f32 * 0.14).min(0.6);
        let a = fade * (1.0 - age);
        let meta_label = l.micro(sans, 9.5, meta_tone, a);
        let mw = meta_label.draw(f, &meta, Point::new(x, y + 6.0 * u), Anchor::Left);
        if live {
            let pulse = 0.5 + 0.5 * (m.time * 5.0).sin();
            f.fill(&Path::circle(Point::new(x + mw + 9.0 * u, y + 6.0 * u), 2.6 * u), color(c.secondary, a * pulse));
        }
        let label = text_label(text_tone, a);
        for (i, line) in lines.iter().enumerate() {
            let ly = y + meta_h + line_h * (i as f32 + 0.5);
            let w = label.draw(f, line, Point::new(x, ly), Anchor::Left);
            if live && i + 1 == lines.len() && (m.time * 2.0).fract() < 0.6 {
                let caret = Path::rectangle(Point::new(x + w + 4.0 * u, ly - 8.0 * u), Size::new(2.0 * u, 16.0 * u));
                f.fill(&caret, color(c.secondary, a));
            }
        }
        y -= gap;
    }
}

/// Right: commands that what is being said may be heading for, while speaking.
fn draw_suggestions(f: &mut Frame, m: &Model<'_>, l: &Layout, fade: f32) {
    let Some(live) = m.live.filter(|l| !l.suggestions.is_empty()) else { return };
    let th = &m.theme;
    let c = &th.colors;
    let u = l.u;
    let sans = th.fonts.sans.as_str();
    let x = l.size.width - l.margin - 22.0 * u - PANEL_W * u;
    let mut y = panel_header(f, m, l, x, "SUGGESTIONS", "YOU CAN SAY", fade) + 30.0 * u;
    let size = 17.0 * u * l.ts;
    let said = Label { family: sans, weight: Weight::Normal, size, tracking: 0.0, color: color(c.primary, fade) };
    let rest = Label { family: sans, weight: Weight::Light, size, tracking: 0.0, color: color(c.text, 0.85 * fade) };
    for (i, s) in live.suggestions.iter().enumerate() {
        let a = fade * (1.0 - i as f32 * 0.12);
        // Bracket mark, then the phrase with the words already said lit.
        let mark = Path::new(|b| {
            b.move_to(Point::new(x + 6.0 * u, y - 9.0 * u));
            b.line_to(Point::new(x, y - 9.0 * u));
            b.line_to(Point::new(x, y + 9.0 * u));
            b.line_to(Point::new(x + 6.0 * u, y + 9.0 * u));
        });
        glow_stroke(f, &mark, if i == 0 { c.primary } else { c.secondary }, 1.2 * u, 0.8 * a, th.glow * 0.4);
        let words: Vec<&str> = s.phrase.split_whitespace().collect();
        let n = s.matched.min(words.len());
        let head = words[..n].join(" ");
        let tail = words[n..].join(" ");
        let mut px = x + 16.0 * u;
        if !head.is_empty() {
            px += Label { color: color(c.primary, a), ..said }.draw(f, &head, Point::new(px, y), Anchor::Left);
            px += said.width(" ");
        }
        Label { color: color(c.text, 0.85 * a), ..rest }.draw(f, &tail, Point::new(px, y), Anchor::Left);
        l.micro(sans, 9.0, c.text_dim, 0.85 * a).draw(
            f,
            &s.summary.to_uppercase(),
            Point::new(x + 16.0 * u, y + 20.0 * u),
            Anchor::Left,
        );
        y += 58.0 * u;
    }
}

/// The words and colour under the orb.
pub fn state_label(v: &VoiceState, th: &hikari_core::theme::Theme) -> (String, Rgba) {
    let c = &th.colors;
    let (word, tone) = match v.phase {
        VoicePhase::Idle => ("STANDING BY", c.text_dim),
        VoicePhase::Listening => ("LISTENING", c.secondary),
        VoicePhase::Thinking => ("PROCESSING", c.primary),
        VoicePhase::Speaking => ("SPEAKING", c.primary),
    };
    if v.speaker == Speaker::Claude && v.phase != VoicePhase::Idle {
        (format!("CLAUDE · {word}"), c.claude)
    } else {
        (word.to_string(), tone)
    }
}
