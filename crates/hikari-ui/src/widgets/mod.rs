//! Dashboard widgets. Each widget is a type implementing [`Widget`], listed
//! in [`REGISTRY`] under the name dashboard files use for it. The names match
//! [`hikari_core::widgets::CATALOG`], which a test checks.
//!
//! To add a widget: write it in one of these files (or a new one), add it to
//! `REGISTRY`, and add a line to the catalog in `hikari-core`.

pub mod basic;
pub mod elements;
pub mod sky;
pub mod system;
pub mod today;
pub mod voice;

use crate::anim::OrbMotion;
use crate::clock::ClockText;
use crate::core_hud::Link;
use crate::hud::{self, Anchor, Label, color, glow_stroke};
use hikari_core::color::Rgba;
use hikari_core::dashboard::Dashboard;
use hikari_core::ipc::{Caption, Live, Screen, ShellSetup, TranscriptLine, VoiceState};
use hikari_core::theme::{Palette, Theme};
use hikari_core::today::Today;
use hikari_widgets::astro::Sky;
use hikari_widgets::sys::Sampler;
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path, Stroke};
use iced::{Point, Rectangle, Size};
use jiff::tz::TimeZone;
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, TAU};

/// Everything one frame of a dashboard needs.
#[derive(Clone, Copy)]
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
    /// Seconds since the shell started, for animation.
    pub time: f32,
    pub link: Link,
    pub background: f32,
    /// Seconds since the Unix epoch, now.
    pub unix: f64,
    pub zone: &'a TimeZone,
    /// Live readings, while a system widget is on screen.
    pub sys: Option<&'a Sampler>,
    pub sky: Option<&'a Sky>,
    pub today: Option<&'a Today>,
    /// Shown in the HUD's place: keep a small orb in the corner.
    pub pip: bool,
}

/// What a widget draws with.
pub struct Cx<'m, 'a> {
    pub m: &'m GridModel<'a>,
    /// One unit is a logical pixel on a 1080p screen.
    pub u: f32,
    /// How far the dashboard has faded in, 0–1.
    pub fade: f32,
    pub settings: &'m BTreeMap<String, String>,
    /// Drawn by the software renderer: it repaints every shape drawn afresh
    /// each frame, so many small shapes are best merged into one path. The
    /// GPU renderer is the other way round: separate rectangles are cheap.
    pub software: bool,
}

impl Cx<'_, '_> {
    pub fn c(&self) -> &Palette {
        &self.m.theme.colors
    }
    pub fn glow(&self) -> f32 {
        self.m.theme.glow
    }
    pub fn reduced_motion(&self) -> bool {
        self.m.setup.ui.reduced_motion
    }
    /// Letter-spaced small capitals, the HUD's labels.
    pub fn micro(&self, size: f32, c: Rgba, alpha: f32) -> Label<'_> {
        Label {
            family: &self.m.theme.fonts.sans,
            weight: Weight::Medium,
            size: size * self.u,
            tracking: 0.28,
            color: color(c, alpha * self.fade),
        }
    }
    /// Running text in the sans.
    pub fn sans(&self, weight: Weight, size: f32, c: Rgba, alpha: f32) -> Label<'_> {
        Label {
            family: &self.m.theme.fonts.sans,
            weight,
            size: size * self.u,
            tracking: 0.0,
            color: color(c, alpha * self.fade),
        }
    }
    /// Figures in the monospace.
    pub fn mono(&self, weight: Weight, size: f32, c: Rgba, alpha: f32) -> Label<'_> {
        Label {
            family: &self.m.theme.fonts.mono,
            weight,
            size: size * self.u,
            tracking: 0.0,
            color: color(c, alpha * self.fade),
        }
    }
    /// A time of day in the user's zone and clock style, e.g. "16:02" or "4:02 PM".
    pub fn time_of_day(&self, unix_s: f64) -> String {
        let Ok(ts) = jiff::Timestamp::from_second(unix_s as i64) else { return "--".into() };
        let z = ts.to_zoned_datetime(self.m.zone.clone());
        if self.m.setup.clock.clock_24h {
            format!("{:02}:{:02}", z.hour(), z.minute())
        } else {
            let h = match z.hour() % 12 {
                0 => 12,
                h => h,
            };
            format!("{h}:{:02} {}", z.minute(), if z.hour() < 12 { "AM" } else { "PM" })
        }
    }
    /// "SAT 20 DEC" for a moment in the user's zone.
    pub fn short_date(&self, unix_s: f64) -> String {
        let Ok(ts) = jiff::Timestamp::from_second(unix_s as i64) else { return "--".into() };
        let z = ts.to_zoned_datetime(self.m.zone.clone());
        const D: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
        const M: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
        format!("{} {} {}", D[z.weekday().to_monday_zero_offset() as usize], z.day(), M[(z.month() - 1) as usize])
    }
    /// A setting from the dashboard file.
    pub fn setting(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
    }
    /// A note shown where data is missing.
    pub fn note(&self, f: &mut Frame, r: Rectangle, text: &str) {
        let label = self.micro(9.5, self.c().text_dim, 0.75);
        let mut y = r.y + 10.0 * self.u;
        for line in hud::wrap(&label, text, r.width) {
            label.draw(f, &line, Point::new(r.x, y), Anchor::Left);
            y += 16.0 * self.u;
        }
    }
}

pub trait Widget: Sync {
    /// The name dashboard files use.
    fn name(&self) -> &'static str;
    /// A title for the panel frame drawn around the widget; with none, the
    /// widget gets the whole cell and only corner brackets.
    fn title(&self) -> Option<&'static str> {
        None
    }
    /// What does not move, drawn once into a cached layer (redrawn only when
    /// the window opens, closes, resizes or changes theme). Optional. Both
    /// this and [`Widget::draw`] draw into `r`: the panel body under the
    /// title, or the whole cell.
    fn still(&self, _f: &mut Frame, _cx: &Cx<'_, '_>, _r: Rectangle) {}
    /// What moves, drawn every frame over the still layer.
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle);
}

/// Every widget, by name.
pub static REGISTRY: &[&dyn Widget] = &[
    &basic::Clock,
    &basic::Date,
    &basic::Greeting,
    &basic::Day,
    &basic::ScreenInfo,
    &basic::Header,
    &basic::WorldClocks,
    &voice::Orb,
    &voice::Transcript,
    &voice::Suggestions,
    &elements::Table,
    &elements::ElementCard,
    &sky::Globe,
    &sky::Earth,
    &sky::MoonPhase,
    &sky::SolarSystem,
    &sky::Planets,
    &today::TodayHeader,
    &today::News,
    &today::OnThisDay,
    &today::MostRead,
    &today::YourDay,
    &system::MachineInfo,
    &system::Cpu,
    &system::MemoryUse,
    &system::Storage,
    &system::Network,
    &system::Sensors,
    &system::Power,
    &system::GraphicsCards,
    &system::Processes,
];

pub fn find(name: &str) -> Option<&'static dyn Widget> {
    REGISTRY.iter().copied().find(|w| w.name() == name)
}

// ------------------------------------------------------------------ helpers

/// The space under a panel title.
pub fn body(r: Rectangle, u: f32) -> Rectangle {
    let top = 40.0 * u;
    Rectangle {
        x: r.x + 14.0 * u,
        y: r.y + top,
        width: (r.width - 28.0 * u).max(1.0),
        height: (r.height - top - 12.0 * u).max(1.0),
    }
}

/// The largest size, up to `max`, at which `text` fits in `width`.
pub fn fit(label: &Label<'_>, text: &str, width: f32, max: f32) -> f32 {
    let at = Label { size: 100.0, ..*label };
    let w = at.width(text).max(1.0);
    (width / w * 100.0).min(max).max(1.0)
}

/// Draw `text` shortened with an ellipsis to fit `width`.
pub fn draw_clipped(f: &mut Frame, label: &Label<'_>, text: &str, at: Point, width: f32, anchor: Anchor) -> f32 {
    if label.width(text) <= width {
        return label.draw(f, text, at, anchor);
    }
    let mut s: String = text.to_string();
    while !s.is_empty() && label.width(&format!("{s}…")) > width {
        s.pop();
    }
    label.draw(f, &format!("{}…", s.trim_end()), at, anchor)
}

/// A thin line.
pub fn line(f: &mut Frame, a: Point, b: Point, c: Rgba, width: f32, alpha: f32) {
    if alpha > 0.002 {
        f.stroke(&Path::line(a, b), Stroke::default().with_color(color(c, alpha)).with_width(width));
    }
}

/// A horizontal bar of `segments` cells, the first `fraction` of them lit.
#[allow(clippy::too_many_arguments)]
pub fn segments(
    f: &mut Frame,
    at: Point,
    width: f32,
    height: f32,
    fraction: f32,
    segments: usize,
    c: Rgba,
    alpha: f32,
) {
    let n = segments.max(1);
    let gap = (width / n as f32 * 0.22).min(3.0);
    let w = (width - gap * (n - 1) as f32) / n as f32;
    let lit = fraction.clamp(0.0, 1.0) * n as f32;
    for i in 0..n {
        let x = at.x + i as f32 * (w + gap);
        let on = (lit - i as f32).clamp(0.0, 1.0);
        f.fill_rectangle(Point::new(x, at.y), Size::new(w, height), color(c, alpha * (0.12 + 0.88 * on)));
    }
}

/// A solid bar with a faint track.
pub fn bar(f: &mut Frame, at: Point, width: f32, height: f32, fraction: f32, c: Rgba, alpha: f32) {
    f.fill_rectangle(at, Size::new(width, height), color(c, alpha * 0.14));
    let w = width * fraction.clamp(0.0, 1.0);
    if w > 0.5 {
        f.fill_rectangle(at, Size::new(w, height), color(c, alpha * 0.85));
    }
}

/// A ring gauge: a faint track and an arc from the top, clockwise.
#[allow(clippy::too_many_arguments)]
pub fn ring(f: &mut Frame, center: Point, radius: f32, fraction: f32, width: f32, c: Rgba, alpha: f32, glow: f32) {
    f.stroke(&Path::circle(center, radius), Stroke::default().with_color(color(c, alpha * 0.12)).with_width(width));
    let sweep = fraction.clamp(0.0, 1.0) * TAU;
    if sweep > 0.01 {
        glow_stroke(f, &hud::arc(center, radius, -FRAC_PI_2, sweep), c, width, alpha, glow * 0.6);
    }
}

/// An area graph of `values` (oldest first) scaled to `max`, filling `r`.
/// `capacity` is how many values a full graph holds, so a short history
/// grows in from the right.
#[allow(clippy::too_many_arguments)]
pub fn graph(
    f: &mut Frame,
    r: Rectangle,
    values: impl ExactSizeIterator<Item = f32>,
    capacity: usize,
    max: f32,
    c: Rgba,
    alpha: f32,
    glow: f32,
) {
    let n = values.len();
    if n < 2 || max <= 0.0 {
        line(f, Point::new(r.x, r.y + r.height), Point::new(r.x + r.width, r.y + r.height), c, 1.0, alpha * 0.3);
        return;
    }
    let step = r.width / (capacity.max(2) - 1) as f32;
    let x0 = r.x + r.width - step * (n - 1) as f32;
    let pts: Vec<Point> = values
        .enumerate()
        .map(|(i, v)| Point::new(x0 + i as f32 * step, r.y + r.height * (1.0 - (v / max).clamp(0.0, 1.0))))
        .collect();
    let area = Path::new(|b| {
        b.move_to(Point::new(pts[0].x, r.y + r.height));
        for p in &pts {
            b.line_to(*p);
        }
        b.line_to(Point::new(pts[pts.len() - 1].x, r.y + r.height));
        b.close();
    });
    f.fill(&area, color(c, alpha * 0.12));
    let top = Path::new(|b| {
        b.move_to(pts[0]);
        for p in &pts[1..] {
            b.line_to(*p);
        }
    });
    glow_stroke(f, &top, c, 1.2, alpha, glow * 0.5);
    line(f, Point::new(r.x, r.y + r.height), Point::new(r.x + r.width, r.y + r.height), c, 1.0, alpha * 0.25);
}

/// A label on the left and a value on the right of one row.
#[allow(clippy::too_many_arguments)]
pub fn row(f: &mut Frame, cx: &Cx<'_, '_>, x: f32, y: f32, width: f32, key: &str, value: &str, tone: Rgba) {
    let k = cx.micro(9.0, cx.c().text_dim, 0.9);
    let kw = k.draw(f, key, Point::new(x, y), Anchor::Left);
    let v = cx.mono(Weight::Normal, 13.0, tone, 1.0);
    draw_clipped(f, &v, value, Point::new(x + width, y), (width - kw - 12.0 * cx.u).max(10.0), Anchor::Right);
}

/// How big a share is, in words: "12%".
pub fn percent(x: f32) -> String {
    format!("{:.0}%", (x * 100.0).clamp(0.0, 999.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_widget_is_drawn_and_nothing_else() {
        for w in hikari_core::widgets::CATALOG {
            assert!(find(w.name).is_some(), "no drawing for `{}`", w.name);
        }
        for w in REGISTRY {
            assert!(hikari_core::widgets::find(w.name()).is_some(), "`{}` is not in the catalog", w.name());
        }
        assert_eq!(REGISTRY.len(), hikari_core::widgets::CATALOG.len());
    }
}
