//! The boot sequence on screen: a fullscreen window on each monitor that
//! draws what the daemon's [`BootScene`] holds for it, timed by the clock so
//! it moves smoothly between messages.
//!
//! Animations sit in the middle (the orb and rings above, the name below
//! them), titles under them, the diagnostics console in the lower left,
//! spoken words along the bottom, and widgets where a step places them.

use crate::anim::{OrbMotion, ease_in_out, ease_out_cubic, stagger};
use crate::hud::{self, Anchor, Label, color, glow_stroke};
use crate::orb::{self, OrbFrame};
use crate::widgets::{self, Cx, GridModel, body};
use hikari_boot::sequence::{Sequence, Step, StepKind, pick_monitors};
use hikari_boot::vars::Vars;
use hikari_boot::{script, template};
use hikari_core::ipc::{BootItem, BootScene, BootShow, CheckState};
use hikari_core::theme::Theme;
use iced::font::Weight;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{Point, Rectangle, Renderer, Size, Vector, mouse};
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, TAU};

/// How long a check spins before its result shows, in a preview.
const CHECK_MS: u64 = 380;
/// The console's left edge and width, in units.
const CONSOLE_X: f32 = 72.0;
const CONSOLE_W: f32 = 500.0;

/// Whether this shows as a console row: checks and `line` text.
fn is_row(show: &BootShow) -> bool {
    match show {
        BootShow::Check { .. } => true,
        BootShow::Text { style, .. } => style == "line",
        _ => false,
    }
}

pub struct BootView<'a> {
    pub scene: &'a BootScene,
    /// The monitor this window is on.
    pub screen: &'a str,
    pub theme: &'a Theme,
    /// Now, in ms since the Unix epoch.
    pub now_ms: u64,
    /// Seconds since the shell started, for turning things.
    pub time: f32,
    pub motion: &'a OrbMotion,
    pub reduced_motion: bool,
    /// The window opening (0 → 1) or closing.
    pub reveal: f32,
    /// What widgets draw with.
    pub widgets: Option<GridModel<'a>>,
}

/// Seconds from `ms` to now (negative before it).
fn since(now: u64, ms: u64) -> f32 {
    (now as f64 - ms as f64) as f32 / 1000.0
}

impl BootView<'_> {
    fn on_here(&self, item: &BootItem) -> bool {
        item.screens.iter().any(|s| s == self.screen)
    }

    /// The whole scene's fade: in at the start, out at the end.
    fn master(&self) -> f32 {
        let s = self.scene;
        let fade_in = ease_out_cubic(since(self.now_ms, s.started_ms) / 0.35);
        let fade_out = s.ending_ms.map_or(1.0, |e| 1.0 - ease_in_out(since(self.now_ms, e) / 0.6));
        (fade_in * fade_out * self.reveal).clamp(0.0, 1.0)
    }

    fn alpha(&self, item: &BootItem) -> f32 {
        let t = since(self.now_ms, item.at_ms);
        if t < 0.0 {
            return 0.0;
        }
        let fade_in = ease_out_cubic(t / 0.25);
        let fade_out = item.until_ms.map_or(1.0, |u| 1.0 - stagger(since(self.now_ms, u), 0.0, 0.3));
        fade_in * fade_out * self.master()
    }

    fn label(
        &self,
        sans: bool,
        weight: Weight,
        size: f32,
        tracking: f32,
        c: hikari_core::color::Rgba,
        a: f32,
    ) -> Label<'_> {
        let f = &self.theme.fonts;
        Label { family: if sans { &f.sans } else { &f.mono }, weight, size, tracking, color: color(c, a) }
    }
}

impl<Message> canvas::Program<Message> for BootView<'_> {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let size = bounds.size();
        let mut f = Frame::new(renderer, size);
        let software = matches!(renderer, iced_renderer::fallback::Renderer::Secondary(_));
        let (w, h) = (size.width, size.height);
        let u = (w / 1920.0).min(h / 1080.0).max(0.4);
        let master = self.master();
        // The background covers the desktop, and goes last at the end.
        let bg_out = self.scene.ending_ms.map_or(1.0, |e| 1.0 - ease_in_out(since(self.now_ms, e) / 0.7));
        let bg_in = ease_out_cubic(since(self.now_ms, self.scene.started_ms) / 0.25);
        hud::background(&mut f, size, self.theme, 0.97 * bg_in * bg_out * self.reveal);
        if master <= 0.0 {
            return vec![f.into_geometry()];
        }
        let items: Vec<&BootItem> = self.scene.items.iter().filter(|i| self.on_here(i)).collect();
        let alive = |i: &&BootItem| self.alpha(i) > 0.0;
        let anim = |name: &str| {
            items
                .iter()
                .copied()
                .filter(alive)
                .any(|i| matches!(&i.show, BootShow::Animation { name: n, .. } if n == name))
        };
        let (has_orb, has_logo) = (anim("orb") || anim("rings"), anim("logo"));
        let radius = w.min(h) * 0.19;
        let center = Point::new(w / 2.0, if has_orb { h * 0.40 } else { h * 0.45 });
        let logo_y = if has_orb { center.y + radius * 1.42 } else { center.y };
        // Where titles go: under the centrepiece.
        let title_y = match (has_orb, has_logo) {
            // Under the rule and the version line.
            (true, true) => logo_y + 118.0 * u,
            (false, true) => logo_y + 156.0 * u,
            (true, false) => center.y + radius * 1.38,
            (false, false) => h * 0.47,
        };

        // Backdrops first, then the centrepiece.
        for item in &items {
            let a = self.alpha(item);
            if a <= 0.0 {
                continue;
            }
            if let BootShow::Animation { name, seconds } = &item.show {
                let p = (since(self.now_ms, item.at_ms) / seconds.max(0.05)).clamp(0.0, 1.0);
                match name.as_str() {
                    "grid" => self.grid(&mut f, size, center, u, p, a, !(has_orb || has_logo)),
                    "scan" => self.scan(&mut f, size, u, p, a),
                    "glitch" => self.glitch(&mut f, size, u, p, a),
                    _ => {}
                }
            }
        }
        for item in &items {
            let a = self.alpha(item);
            if a <= 0.0 {
                continue;
            }
            if let BootShow::Animation { name, seconds } = &item.show {
                let p = (since(self.now_ms, item.at_ms) / seconds.max(0.05)).clamp(0.0, 1.0);
                match name.as_str() {
                    "orb" => self.orb(&mut f, center, radius, u, p, a),
                    "rings" => self.rings(&mut f, center, radius, u, p, a),
                    "logo" => self.logo(&mut f, Point::new(w / 2.0, logo_y), u, p, a, has_orb),
                    _ => {}
                }
            }
        }

        // Widgets.
        if let Some(model) = &self.widgets {
            for item in &items {
                let a = self.alpha(item);
                if let BootShow::Widget { kind, place, transition } = &item.show
                    && a > 0.0
                {
                    let t = since(self.now_ms, item.at_ms);
                    self.widget(&mut f, model, size, u, kind, place, transition, t, a, software);
                }
            }
        }

        // Titles and subtitles: the latest of each.
        let latest = |style: &str| {
            items
                .iter()
                .copied()
                .rfind(|i| alive(i) && matches!(&i.show, BootShow::Text { style: s, .. } if s == style))
        };
        let c = &self.theme.colors;
        if let Some(item) = latest("title") {
            let a = self.alpha(item);
            let label = self.label(true, Weight::Light, 46.0 * u, 0.04, c.text, a);
            let text = self.typed(item);
            label.draw(&mut f, &text, Point::new(w / 2.0, title_y), Anchor::Center);
        }
        if let Some(item) = latest("subtitle") {
            let a = self.alpha(item);
            let label = self.label(true, Weight::Medium, 13.0 * u, 0.34, c.primary, 0.85 * a);
            let text = self.typed(item).to_uppercase();
            label.draw(&mut f, &text, Point::new(w / 2.0, title_y + 50.0 * u), Anchor::Center);
        }
        if let Some(item) = latest("caption") {
            let a = self.alpha(item);
            let label = self.label(true, Weight::Normal, 21.0 * u, 0.0, c.text, 0.92 * a);
            // Clear of the console on the left (and the same on the right).
            let console = items.iter().any(|i| self.alpha(i) > 0.0 && is_row(&i.show));
            let max = if console { (w - 2.0 * (CONSOLE_X + CONSOLE_W + 48.0) * u).max(w * 0.3) } else { w * 0.58 };
            let lines = hud::wrap(&label, &self.typed(item), max);
            let mut y = h - 96.0 * u - (lines.len().saturating_sub(1)) as f32 * 30.0 * u;
            for l in &lines {
                label.draw(&mut f, l, Point::new(w / 2.0, y), Anchor::Center);
                y += 30.0 * u;
            }
        }
        self.console(&mut f, &items, size, u);
        vec![f.into_geometry()]
    }
}

impl BootView<'_> {
    /// The text shown so far: all of it, or as much as has been typed.
    fn typed(&self, item: &BootItem) -> String {
        let BootShow::Text { text, typewriter, .. } = &item.show else { return String::new() };
        match typewriter {
            Some(cps) if *cps > 0.0 => {
                let n = (since(self.now_ms, item.at_ms).max(0.0) * cps) as usize;
                let shown: String = text.chars().take(n).collect();
                if n < text.chars().count() || (self.time * 2.0) as i64 % 2 == 0 && n < text.chars().count() + 12 {
                    format!("{shown}_")
                } else {
                    shown
                }
            }
            _ => text.clone(),
        }
    }

    /// Lines and checks, oldest at the top, in the lower left.
    fn console(&self, f: &mut Frame, items: &[&BootItem], size: Size, u: f32) {
        let c = &self.theme.colors;
        let rows: Vec<&BootItem> = items.iter().copied().filter(|i| is_row(&i.show) && self.alpha(i) > 0.0).collect();
        if rows.is_empty() {
            return;
        }
        let keep = 12;
        let rows = &rows[rows.len().saturating_sub(keep)..];
        let x0 = CONSOLE_X * u;
        let width = CONSOLE_W * u;
        let row_h = 28.0 * u;
        let mut y = size.height - 72.0 * u - (rows.len() - 1) as f32 * row_h;
        // A heading and a rule over the console.
        let first = rows[0];
        let head_a = self.alpha(first);
        self.label(true, Weight::Medium, 10.0 * u, 0.36, c.secondary, 0.7 * head_a).draw(
            f,
            "SYSTEM CHECK",
            Point::new(x0, y - 34.0 * u),
            Anchor::Left,
        );
        let rule =
            Path::line(Point::new(x0, y - 22.0 * u), Point::new(x0 + width * ease_out_cubic(head_a), y - 22.0 * u));
        f.stroke(&rule, Stroke::default().with_color(color(c.secondary, 0.35 * head_a)).with_width(u));
        for item in rows {
            let a = self.alpha(item);
            let t = since(self.now_ms, item.at_ms);
            // Each row slides in from the left a little.
            let dx = (1.0 - ease_out_cubic(t / 0.3)) * -18.0 * u;
            match &item.show {
                BootShow::Text { .. } => {
                    let label = self.label(false, Weight::Light, 13.5 * u, 0.0, c.text, 0.85 * a);
                    self.label(false, Weight::Normal, 13.5 * u, 0.0, c.primary, a).draw(
                        f,
                        ">",
                        Point::new(x0 + dx, y),
                        Anchor::Left,
                    );
                    label.draw(f, &self.typed(item), Point::new(x0 + 20.0 * u + dx, y), Anchor::Left);
                }
                BootShow::Check { label: name, state, detail } => {
                    let (tag, tone) = match state {
                        CheckState::Running => ("", c.secondary),
                        CheckState::Passed => ("OK", c.primary),
                        CheckState::Warning => ("WARN", c.warning),
                        CheckState::Failed => ("FAIL", c.critical),
                    };
                    let name_label = self.label(true, Weight::Medium, 11.5 * u, 0.26, c.text, 0.9 * a);
                    let name_w = name_label.draw(f, &name.to_uppercase(), Point::new(x0 + dx, y), Anchor::Left);
                    // The tag on the right: a spinner while it runs.
                    let right = x0 + width + dx;
                    let tag_w = 64.0 * u;
                    if *state == CheckState::Running {
                        let spin = if self.reduced_motion { 0.0 } else { self.time * 6.0 };
                        let at = Point::new(right - tag_w / 2.0, y);
                        glow_stroke(
                            f,
                            &hud::arc(at, 6.0 * u, spin, TAU * 0.7),
                            tone,
                            1.4 * u,
                            a,
                            self.theme.glow * 0.4,
                        );
                    } else {
                        let box_at = Point::new(right - tag_w, y - 10.0 * u);
                        f.fill_rectangle(box_at, Size::new(tag_w, 20.0 * u), color(tone, 0.14 * a));
                        f.stroke(
                            &Path::rectangle(box_at, Size::new(tag_w, 20.0 * u)),
                            Stroke::default().with_color(color(tone, 0.6 * a)).with_width(u),
                        );
                        self.label(true, Weight::Medium, 10.5 * u, 0.3, tone, a).draw(
                            f,
                            tag,
                            Point::new(right - tag_w / 2.0, y),
                            Anchor::Center,
                        );
                    }
                    // The detail, right-aligned before the tag, with a dotted leader.
                    let detail_label = self.label(false, Weight::Light, 12.0 * u, 0.0, c.text_dim, a);
                    let dx_end = right - tag_w - 14.0 * u;
                    let dw = if detail.is_empty() {
                        0.0
                    } else {
                        detail_label.draw(f, detail, Point::new(dx_end, y), Anchor::Right)
                    };
                    let lead0 = x0 + dx + name_w + 12.0 * u;
                    let lead1 = dx_end - dw - 12.0 * u;
                    if lead1 > lead0 {
                        let dots = Path::new(|b| {
                            let step = 7.0 * u;
                            let mut x = lead0;
                            while x < lead1 {
                                b.rectangle(Point::new(x, y), Size::new(1.4 * u, 1.4 * u));
                                x += step;
                            }
                        });
                        f.fill(&dots, color(c.text_dim, 0.4 * a));
                    }
                }
                _ => {}
            }
            y += row_h;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn grid(&self, f: &mut Frame, size: Size, center: Point, u: f32, p: f32, a: f32, cross: bool) {
        let c = &self.theme.colors;
        let spacing = 64.0 * u;
        let nx = (size.width / 2.0 / spacing).ceil() as i32;
        let ny = (size.height / 2.0 / spacing).ceil() as i32;
        let held = 0.5 + 0.5 * (1.0 - p);
        let lines = Path::new(|b| {
            for k in -nx..=nx {
                let d = k.unsigned_abs() as f32 / nx.max(1) as f32;
                let grow = ease_out_cubic(stagger(p, d * 0.45, d * 0.45 + 0.5));
                if grow <= 0.0 {
                    continue;
                }
                // On pixel centres, so both renderers draw a crisp line.
                let x = (center.x + k as f32 * spacing).round() + 0.5;
                let half = size.height * 0.5 * grow;
                b.move_to(Point::new(x, size.height / 2.0 - half));
                b.line_to(Point::new(x, size.height / 2.0 + half));
            }
            for k in -ny..=ny {
                let d = k.unsigned_abs() as f32 / ny.max(1) as f32;
                let grow = ease_out_cubic(stagger(p, d * 0.45, d * 0.45 + 0.5));
                if grow <= 0.0 {
                    continue;
                }
                let y = (size.height / 2.0 + k as f32 * spacing).round() + 0.5;
                let half = size.width * 0.5 * grow;
                b.move_to(Point::new(size.width / 2.0 - half, y));
                b.line_to(Point::new(size.width / 2.0 + half, y));
            }
        });
        f.stroke(&lines, Stroke::default().with_color(color(c.grid, 0.16 * a * held)).with_width(1.0));
        if !cross {
            return;
        }
        // A crosshair through the centre, when nothing else is there.
        let arm = 26.0 * u * ease_out_cubic(p * 2.0);
        let cross = Path::new(|b| {
            b.move_to(center - Vector::new(arm, 0.0));
            b.line_to(center + Vector::new(arm, 0.0));
            b.move_to(center - Vector::new(0.0, arm));
            b.line_to(center + Vector::new(0.0, arm));
        });
        glow_stroke(f, &cross, c.primary, 1.2 * u, 0.7 * a, self.theme.glow * 0.5);
    }

    fn scan(&self, f: &mut Frame, size: Size, u: f32, p: f32, a: f32) {
        let c = &self.theme.colors;
        let y = size.height * ease_in_out(p);
        // Dots left behind the line, fading upward.
        let spacing = 48.0 * u;
        let rows = (y / spacing) as i32;
        let dots = Path::new(|b| {
            for r in 0..=rows {
                let yy = r as f32 * spacing + spacing / 2.0;
                if yy > y {
                    break;
                }
                let mut x = spacing / 2.0;
                while x < size.width {
                    b.rectangle(Point::new(x - u, yy - u), Size::new(2.0 * u, 2.0 * u));
                    x += spacing;
                }
            }
        });
        f.fill(&dots, color(c.secondary, 0.22 * a));
        // A soft wake above the line: thin layers that add up toward it.
        for k in 1..=10 {
            let hh = 12.0 * k as f32 * u;
            f.fill_rectangle(Point::new(0.0, y - hh), Size::new(size.width, hh), color(c.secondary, 0.009 * a));
        }
        let line = Path::line(Point::new(0.0, y), Point::new(size.width, y));
        glow_stroke(f, &line, c.primary, 1.5 * u, 0.9 * a, self.theme.glow);
    }

    fn glitch(&self, f: &mut Frame, size: Size, u: f32, p: f32, a: f32) {
        let c = &self.theme.colors;
        let bucket = self.now_ms / 55;
        let strength = a * (1.0 - 0.6 * p);
        // A flash, now and then.
        if hash(bucket, 99).is_multiple_of(4) {
            f.fill_rectangle(Point::ORIGIN, size, color(c.primary, 0.05 * strength));
        }
        for k in 0..12 {
            let r = hash(bucket, k);
            let y = (r % 10_000) as f32 / 10_000.0 * size.height;
            let bar_h = (2 + (r >> 14) % 16) as f32 * u;
            let x = ((r >> 20) % 1000) as f32 / 1000.0 * size.width * 0.7;
            let bar_w = size.width * (0.08 + ((r >> 30) % 100) as f32 / 260.0);
            let tone = if k % 3 == 0 { c.secondary } else { c.primary };
            f.fill_rectangle(Point::new(x, y), Size::new(bar_w, bar_h), color(tone, 0.28 * strength));
        }
    }

    fn orb(&self, f: &mut Frame, center: Point, radius: f32, u: f32, p: f32, a: f32) {
        let c = &self.theme.colors;
        let reveal = ease_out_cubic(p).min(self.master());
        orb::draw(
            f,
            &OrbFrame {
                center,
                radius,
                unit: u,
                theme: self.theme,
                motion: self.motion,
                time: self.time,
                reveal,
                reduced_motion: self.reduced_motion,
            },
        );
        if p < 1.0 {
            // Motes drawn in to the orb, and a ring going out as it forms.
            let k = ease_out_cubic(p);
            let motes = Path::new(|b| {
                for i in 0..36 {
                    let ang = i as f32 / 36.0 * TAU + self.time * 0.4 + (i % 3) as f32;
                    let rr = radius * (2.4 - 1.4 * k) * (0.9 + 0.08 * (i % 5) as f32);
                    let at = hud::polar(center, rr, ang);
                    b.rectangle(Point::new(at.x - 1.5 * u, at.y - 1.5 * u), Size::new(3.0 * u, 3.0 * u));
                }
            });
            f.fill(&motes, color(c.primary, 0.7 * a * (1.0 - p)));
            let ring = stagger(p, 0.35, 1.0);
            if ring > 0.0 {
                let r = radius * (1.0 + 0.9 * ease_out_cubic(ring));
                glow_stroke(f, &Path::circle(center, r), c.secondary, 1.2 * u, 0.5 * a * (1.0 - ring), self.theme.glow);
            }
        }
    }

    fn rings(&self, f: &mut Frame, center: Point, radius: f32, u: f32, p: f32, a: f32) {
        let c = &self.theme.colors;
        let glow = self.theme.glow;
        let turn = if self.reduced_motion { 0.0 } else { self.time };
        for i in 0..4 {
            let fi = i as f32;
            let r = radius * (0.42 + 0.26 * fi);
            let sweep = TAU * ease_out_cubic(stagger(p, fi * 0.1, 0.55 + fi * 0.1));
            if sweep <= 0.0 {
                continue;
            }
            let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
            let start = -FRAC_PI_2 + dir * turn * (0.3 - 0.06 * fi);
            let tone = if i % 2 == 0 { c.primary } else { c.secondary };
            if i == 2 {
                // A turning scale.
                let n = 96;
                let shown = (n as f32 * sweep / TAU) as usize;
                let scale = hud::ticks(center, r * 0.97, r * 1.03, n, start, |k| {
                    if k >= shown {
                        0.0
                    } else if k % 8 == 0 {
                        1.6
                    } else {
                        0.8
                    }
                });
                glow_stroke(f, &scale, tone, 1.1 * u, 0.7 * a, glow * 0.5);
            } else {
                // Rings with gaps, like segments.
                let pieces = 3 + i;
                for k in 0..pieces {
                    let s0 = start + k as f32 / pieces as f32 * sweep;
                    let len = sweep / pieces as f32 * 0.8;
                    glow_stroke(f, &hud::arc(center, r, s0, len), tone, (1.8 - 0.3 * fi) * u, 0.8 * a, glow * 0.7);
                }
            }
        }
        // The core lights last.
        let core = stagger(p, 0.6, 1.0);
        if core > 0.0 {
            hud::radial_glow(f, center, radius * 0.3, c.primary, 0.9 * core * a);
            glow_stroke(f, &Path::circle(center, radius * 0.12 * ease_out_cubic(core)), c.primary, 2.0 * u, a, glow);
        }
    }

    fn logo(&self, f: &mut Frame, at: Point, u: f32, p: f32, a: f32, small: bool) {
        let c = &self.theme.colors;
        let size = if small { 54.0 } else { 104.0 } * u;
        let tracking = 0.42;
        let label = self.label(true, Weight::Light, size, 0.0, c.text, a);
        let word = "HIKARI";
        let advance = |ch: char| label.width(&ch.to_string()) + tracking * size;
        let total: f32 = word.chars().map(advance).sum::<f32>() - tracking * size;
        let mut x = at.x - total / 2.0;
        for (i, ch) in word.chars().enumerate() {
            let li = ease_out_cubic(stagger(p, i as f32 * 0.07, i as f32 * 0.07 + 0.35));
            if li > 0.0 {
                let l = Label { color: color(c.text, a * li), ..label };
                l.draw(f, &ch.to_string(), Point::new(x, at.y - (1.0 - li) * 14.0 * u), Anchor::Left);
            }
            x += advance(ch);
        }
        // A rule drawing out from the middle, with ticks.
        let rule = ease_out_cubic(stagger(p, 0.45, 0.9));
        if rule > 0.0 {
            let half = total * 0.62 * rule;
            let y = at.y + size * 0.62;
            let line = Path::line(Point::new(at.x - half, y), Point::new(at.x + half, y));
            glow_stroke(f, &line, c.primary, 1.2 * u, 0.85 * a, self.theme.glow * 0.6);
            let ticks = Path::new(|b| {
                for k in 0..=12 {
                    let x = at.x - half + 2.0 * half * k as f32 / 12.0;
                    let t = if k % 6 == 0 { 9.0 } else { 4.0 } * u;
                    b.move_to(Point::new(x, y));
                    b.line_to(Point::new(x, y + t));
                }
            });
            f.stroke(&ticks, Stroke::default().with_color(color(c.secondary, 0.6 * a)).with_width(u));
            let ver = stagger(p, 0.75, 1.0);
            self.label(true, Weight::Medium, 10.5 * u, 0.4, c.text_dim, a * ver).draw(
                f,
                &format!("VERSION {}", env!("CARGO_PKG_VERSION")),
                Point::new(at.x, y + 26.0 * u),
                Anchor::Center,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn widget(
        &self,
        f: &mut Frame,
        model: &GridModel<'_>,
        size: Size,
        u: f32,
        kind: &str,
        place: &str,
        transition: &str,
        t: f32,
        a: f32,
        software: bool,
    ) {
        let Some(widget) = widgets::find(kind) else { return };
        let (w, h) = (size.width, size.height);
        let mut r = match place {
            "left" => Rectangle { x: w * 0.04, y: h * 0.18, width: w * 0.24, height: h * 0.4 },
            "right" => Rectangle { x: w * 0.72, y: h * 0.18, width: w * 0.24, height: h * 0.4 },
            "top" => Rectangle { x: w * 0.22, y: h * 0.04, width: w * 0.56, height: h * 0.2 },
            "bottom" => Rectangle { x: w * 0.22, y: h * 0.72, width: w * 0.56, height: h * 0.18 },
            "full" => Rectangle { x: w * 0.03, y: h * 0.04, width: w * 0.94, height: h * 0.92 },
            _ => Rectangle { x: w * 0.29, y: h * 0.2, width: w * 0.42, height: h * 0.5 },
        };
        let e = ease_out_cubic(t / 0.6);
        let mut fade = a;
        match transition {
            "slide" => {
                let from = if r.x + r.width / 2.0 < w / 2.0 { -1.0 } else { 1.0 };
                r.x += from * (1.0 - e) * 90.0 * u;
                fade *= e;
            }
            "expand" => {
                let full = r.height;
                r.height = (full * e).max(1.0);
                r.y += (full - r.height) / 2.0;
                fade *= stagger(e, 0.3, 1.0);
            }
            "flicker" if t < 0.5 => {
                let on = !hash(self.now_ms / 45, 7).is_multiple_of(3);
                fade *= if on { 0.4 + t } else { 0.0 };
            }
            _ => fade *= e,
        }
        if fade <= 0.0 {
            return;
        }
        // The panel: brackets, a faint fill and the title, as on dashboards.
        let c = &self.theme.colors;
        let arm = (14.0 * u).min(r.width / 4.0).min(r.height / 4.0);
        glow_stroke(
            f,
            &hud::corner_brackets(r.position(), r.size(), arm, e),
            c.secondary,
            u,
            0.5 * fade,
            self.theme.glow * 0.3,
        );
        f.fill_rectangle(r.position(), r.size(), color(c.background, 0.55 * fade));
        f.fill_rectangle(r.position(), r.size(), color(c.secondary, 0.03 * fade));
        let area = match widget.title() {
            Some(title) => {
                let x = r.x + 14.0 * u;
                let y = r.y + 18.0 * u;
                self.label(true, Weight::Medium, 10.5 * u, 0.32, c.primary, fade).draw(
                    f,
                    title,
                    Point::new(x, y),
                    Anchor::Left,
                );
                body(r, u)
            }
            None => r,
        };
        let settings = BTreeMap::new();
        let cx = Cx { m: model, u, fade, settings: &settings, software };
        widget.still(f, &cx, area);
        widget.draw(f, &cx, area);
    }
}

/// A cheap, steady scramble of two numbers.
fn hash(a: u64, b: u64) -> u64 {
    let mut x = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    x ^= x >> 31;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 29)
}

// ---------------------------------------------------------------- previews

/// A sequence laid out in time without a daemon, for `--boot` previews:
/// checks pass with made-up readings, commands are only shown, and the
/// scene at any moment can be read off it.
/// When a check finishes in a preview: at (ms), how, and what it found.
type Finish = (u64, CheckState, String);

#[derive(Debug, Clone)]
pub struct Timeline {
    pub name: String,
    /// Each item, and for a check when and how it finishes.
    pub items: Vec<(BootItem, Option<Finish>)>,
    pub length_ms: u64,
    pub screens: Vec<String>,
    pub voice: String,
}

impl Timeline {
    pub fn new(seq: &Sequence, vars: &Vars, screens: Vec<String>, voice: String) -> Self {
        let mut t = Timeline { name: seq.name.clone(), items: Vec::new(), length_ms: 0, screens, voice };
        let end = t.lay(&seq.steps, 0, None, vars);
        t.length_ms = end;
        t
    }

    fn lay(&mut self, steps: &[Step], mut at: u64, inherited: Option<&[String]>, vars: &Vars) -> u64 {
        for s in steps {
            at = self.lay_one(s, at, inherited, vars);
        }
        at
    }

    fn add(&mut self, at: u64, until: Option<u64>, screens: Vec<String>, show: BootShow) {
        if let BootShow::Text { style, .. } = &show
            && style != "line"
        {
            for (old, _) in &mut self.items {
                if matches!(&old.show, BootShow::Text { style: s, .. } if s == style)
                    && old.until_ms.is_none_or(|u| u > at)
                    && old.screens.iter().any(|x| screens.contains(x))
                {
                    old.until_ms = Some(at);
                }
            }
        }
        self.items.push((BootItem { at_ms: at, until_ms: until, screens, show }, None));
    }

    fn lay_one(&mut self, step: &Step, at: u64, inherited: Option<&[String]>, vars: &Vars) -> u64 {
        let ms = |s: f64| (s * 1000.0) as u64;
        let screens = pick_monitors(step, inherited, &self.screens, &self.voice, Some(&self.voice), |n| {
            self.screens.iter().find(|s| s.eq_ignore_ascii_case(n)).cloned()
        });
        match &step.kind {
            StepKind::PlayAnimation { name, seconds } => {
                let until = matches!(name.as_str(), "scan" | "glitch").then(|| at + ms(*seconds));
                self.add(at, until, screens, BootShow::Animation { name: name.clone(), seconds: *seconds as f32 });
                at + ms(*seconds)
            }
            StepKind::PlaySound { .. } => at,
            StepKind::Speak { text, wait } => {
                let text = template::fill(text, vars);
                let words = text.split_whitespace().count() as f64;
                self.add(at, None, screens, BootShow::Text { text, style: "caption".into(), typewriter: None });
                if *wait { at + ms(0.5 + words / 2.6) } else { at }
            }
            StepKind::ShowText { text, style, seconds, typewriter } => {
                let text = template::fill(text, vars);
                let typing = typewriter.map_or(0, |cps| ms(text.chars().count() as f64 / cps + 0.2));
                self.add(
                    at,
                    seconds.map(|s| at + ms(s)),
                    screens,
                    BootShow::Text { text, style: style.clone(), typewriter: typewriter.map(|t| t as f32) },
                );
                at + typing
            }
            StepKind::RevealWidget { widget, place, transition, seconds } => {
                self.add(
                    at,
                    seconds.map(|s| at + ms(s)),
                    screens,
                    BootShow::Widget { kind: widget.clone(), place: place.clone(), transition: transition.clone() },
                );
                at
            }
            StepKind::RunCheck { check, label } => {
                let label = label.clone().unwrap_or_else(|| check.to_uppercase());
                let spin = CHECK_MS + 90 * (self.items.len() as u64 % 3);
                self.add(
                    at,
                    None,
                    screens,
                    BootShow::Check { label, state: CheckState::Running, detail: String::new() },
                );
                if let Some(last) = self.items.last_mut() {
                    last.1 = Some((at + spin, CheckState::Passed, sample_detail(check).into()));
                }
                at + spin
            }
            StepKind::RunCommand { say, .. } => {
                let text = format!("(runs \"{}\")", template::fill(say, vars));
                self.add(at, None, screens, BootShow::Text { text, style: "caption".into(), typewriter: None });
                at + 1200
            }
            StepKind::RunScript { code, .. } => match script::run(code, vars) {
                Ok(steps) => self.lay(&steps, at, Some(&screens), vars),
                Err(e) => {
                    tracing::warn!("boot preview: script: {e}");
                    at
                }
            },
            StepKind::Wait { seconds } => at + ms(*seconds),
            StepKind::If { when, then, otherwise } => {
                let inherit = step.monitors.as_ref().map(|_| screens);
                let inherit = inherit.as_deref().or(inherited).map(<[String]>::to_vec);
                match script::eval_condition(when, vars) {
                    Ok(true) => self.lay(then, at, inherit.as_deref(), vars),
                    Ok(false) => self.lay(otherwise, at, inherit.as_deref(), vars),
                    Err(_) => at,
                }
            }
            StepKind::Parallel { steps } => {
                let inherit = step.monitors.as_ref().map(|_| screens);
                let inherit = inherit.as_deref().or(inherited).map(<[String]>::to_vec);
                steps.iter().map(|s| self.lay_one(s, at, inherit.as_deref(), vars)).max().unwrap_or(at)
            }
        }
    }

    /// The scene `elapsed_ms` into a run that started at `started_ms`; `None`
    /// once it is over.
    pub fn scene_at(&self, started_ms: u64, elapsed_ms: u64) -> Option<BootScene> {
        let end = self.length_ms + 300;
        if elapsed_ms > end + 900 {
            return None;
        }
        let items = self
            .items
            .iter()
            .filter(|(i, _)| i.at_ms <= elapsed_ms)
            .map(|(i, done)| {
                let mut item =
                    BootItem { at_ms: started_ms + i.at_ms, until_ms: i.until_ms.map(|u| started_ms + u), ..i.clone() };
                if let (Some((at, state, detail)), BootShow::Check { label, .. }) = (done, &i.show)
                    && elapsed_ms >= *at
                {
                    item.show = BootShow::Check { label: label.clone(), state: *state, detail: detail.clone() };
                }
                item
            })
            .collect();
        Some(BootScene {
            name: self.name.clone(),
            started_ms,
            screens: self.screens.clone(),
            voice_screen: self.voice.clone(),
            items,
            ending_ms: (elapsed_ms >= end).then_some(started_ms + end),
            skippable: true,
        })
    }
}

/// Made-up check readings for previews.
fn sample_detail(check: &str) -> &'static str {
    match check {
        "network" => "ONLINE VIA WLP1S0",
        "internet" => "REACHABLE",
        "audio" => "PIPEWIRE",
        "microphone" => "2 INPUTS",
        "voice" => "READY",
        "display" => "2 MONITORS · 3840×2160 + 2256×1504",
        "disk" => "312 GB FREE OF 1 TB",
        "memory" => "9.8 GB FREE OF 16.5 GB",
        "battery" => "CHARGING · 84%",
        "temperature" => "46 °C",
        _ => "OK",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeline(name: &str) -> Timeline {
        let text = hikari_boot::example(name).unwrap();
        let names: Vec<&str> = hikari_core::widgets::CATALOG.iter().map(|w| w.name).collect();
        let cx = hikari_boot::Context { file: "t".into(), dir: "/".into(), widgets: &names };
        let seq = hikari_boot::check(text, &cx).sequence.unwrap();
        Timeline::new(&seq, &Vars::examples(), vec!["a".into(), "b".into()], "a".into())
    }

    #[test]
    fn previews_lay_every_built_in_sequence_out() {
        for (name, _) in hikari_boot::EXAMPLES {
            let t = timeline(name);
            assert!(t.length_ms > 1500 && t.length_ms < 30_000, "{name}: {} ms", t.length_ms);
            let mid = t.scene_at(1_000, t.length_ms / 2).unwrap();
            assert!(!mid.items.is_empty() && mid.ending_ms.is_none(), "{name}");
            assert!(t.scene_at(1_000, t.length_ms + 400).unwrap().ending_ms.is_some());
            assert!(t.scene_at(1_000, t.length_ms + 5_000).is_none());
        }
    }

    #[test]
    fn the_default_puts_the_orb_with_the_voice_and_the_name_elsewhere() {
        let t = timeline("default");
        let anim =
            |n: &str| t.items.iter().find(|(i, _)| matches!(&i.show, BootShow::Animation { name, .. } if name == n));
        assert_eq!(anim("orb").unwrap().0.screens, ["a"]);
        assert_eq!(anim("logo").unwrap().0.screens, ["b"]);
        assert_eq!(anim("grid").unwrap().0.screens, ["a", "b"]);
        let checks = t.items.iter().filter(|(i, _)| matches!(i.show, BootShow::Check { .. })).count();
        assert_eq!(checks, 4);
        let s = t.scene_at(0, t.length_ms).unwrap();
        let done =
            s.items.iter().filter(|i| matches!(i.show, BootShow::Check { state: CheckState::Passed, .. })).count();
        assert_eq!(done, 4);
    }
}
