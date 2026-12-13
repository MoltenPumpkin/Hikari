//! Time and place: the clock, the date, the greeting, the day ruler, the
//! monitor, a header strip and world clocks.

use super::{Cx, Widget, draw_clipped, fit, line};
use crate::anim::{ease_out_cubic, stagger};
use crate::hud::{self, Anchor, Label, color, glow_stroke};
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path};
use iced::{Point, Rectangle};

pub struct Clock;
impl Widget for Clock {
    fn name(&self) -> &'static str {
        "clock"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let m = cx.m;
        let c = cx.c();
        let center = r.center();
        let big = Label {
            family: &m.theme.fonts.mono,
            weight: Weight::ExtraLight,
            size: 100.0,
            tracking: -0.02,
            color: color(c.text, cx.fade),
        };
        let side_text = if m.clock.seconds.is_empty() { m.clock.meridiem.as_str() } else { m.clock.seconds.as_str() };
        // The digits with room for seconds or AM/PM beside them, at about a third of their size.
        let probe = format!("{}{}", m.clock.main, " ".repeat(side_text.chars().count().div_ceil(2) + 1));
        let size = fit(&big, &probe, r.width * 0.86, r.height * 0.62);
        let big = Label { size, ..big };
        let side =
            Label { weight: Weight::Light, size: size * 0.3, tracking: 0.0, color: color(c.text_dim, cx.fade), ..big };
        let mer = Label {
            family: &m.theme.fonts.sans,
            weight: Weight::Medium,
            size: size * 0.15,
            tracking: 0.3,
            color: color(c.primary, cx.fade),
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
}

pub struct Date;
impl Widget for Date {
    fn name(&self) -> &'static str {
        "date"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let c = cx.c();
        let u = cx.u;
        let center = r.center();
        let label = Label { tracking: 0.42, ..cx.micro(100.0 / u, c.secondary, 1.0) };
        let size = fit(&label, &cx.m.clock.date, r.width * 0.8, (r.height * 0.42).min(30.0 * u));
        let label = Label { size, ..label };
        let w = label.draw(f, &cx.m.clock.date, center, Anchor::Center);
        let room = (r.width - w) / 2.0;
        if room > 40.0 * u {
            for dir in [-1.0, 1.0] {
                let near = center.x + dir * (w / 2.0 + 14.0 * u);
                let far = near + dir * (room - 24.0 * u).min(60.0 * u);
                line(f, Point::new(near, center.y), Point::new(far, center.y), c.secondary, u, 0.5 * cx.fade);
            }
        }
    }
}

pub struct Greeting;
impl Widget for Greeting {
    fn name(&self) -> &'static str {
        "greeting"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let name = cx.m.setup.user_name.to_uppercase();
        let g = cx.m.clock.greeting;
        let text = if name.is_empty() { g.to_string() } else { format!("{g}, {name}") };
        let label = Label { tracking: 0.36, ..cx.micro(100.0 / cx.u, cx.c().text, 0.9) };
        let size = fit(&label, &text, r.width * 0.86, (r.height * 0.4).min(26.0 * cx.u));
        Label { size, ..label }.draw(f, &text, r.center(), Anchor::Center);
    }
}

pub struct Day;
impl Widget for Day {
    fn name(&self) -> &'static str {
        "day"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let (c, u, th) = (cx.c(), cx.u, cx.m.theme);
        let center = r.center();
        let w = r.width * 0.86;
        let start = Point::new(center.x - w / 2.0, center.y + 2.0 * u);
        let ruler = hud::ruler(start, w, 96, 12, 5.0 * u, stagger(ease_out_cubic(cx.m.reveal), 0.2, 0.9));
        glow_stroke(f, &ruler, c.secondary, u, 0.45 * cx.fade, th.glow * 0.3);
        if r.height > 40.0 * u {
            let labels: [&str; 5] = if cx.m.setup.clock.clock_24h {
                ["00", "06", "12", "18", "24"]
            } else {
                ["12A", "6A", "12P", "6P", "12A"]
            };
            let small = cx.micro(9.0, c.text_dim, 0.8);
            for (i, t) in labels.iter().enumerate() {
                small.draw(f, t, Point::new(start.x + w * i as f32 / 4.0, start.y + 14.0 * u), Anchor::Center);
            }
        }
        let x = start.x + w * cx.m.clock.day_fraction;
        let marker = Path::line(Point::new(x, start.y - 18.0 * u), Point::new(x, start.y + 3.0 * u));
        glow_stroke(f, &marker, c.primary, 1.5 * u, cx.fade, th.glow);
        f.fill(&Path::circle(Point::new(x, start.y - 20.0 * u), 2.4 * u), color(c.primary, cx.fade));
    }
}

pub struct ScreenInfo;
impl Widget for ScreenInfo {
    fn name(&self) -> &'static str {
        "screen"
    }
    fn title(&self) -> Option<&'static str> {
        Some("DISPLAY")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let s = cx.m.screen;
        let c = cx.c();
        let big = cx.sans(Weight::Light, 100.0 / cx.u, c.text, 1.0);
        let name = if s.label.is_empty() { "Display".to_string() } else { s.label.clone() };
        let size = fit(&big, &name, b.width, (b.height * 0.4).min(24.0 * cx.u));
        Label { size, ..big }.draw(f, &name, Point::new(b.x, b.y + size * 0.6), Anchor::Left);
        let hz = (s.refresh_mhz as f32 / 1000.0).round();
        let facts = if s.width_px == 0 {
            "SIZE UNKNOWN".to_string()
        } else if hz > 0.0 {
            format!("{} · {}×{} · {hz} HZ", s.connector, s.width_px, s.height_px)
        } else {
            format!("{} · {}×{}", s.connector, s.width_px, s.height_px)
        };
        cx.micro(10.0, c.text_dim, 1.0).draw(f, &facts, Point::new(b.x, b.y + size * 1.3 + 8.0 * cx.u), Anchor::Left);
    }
}

/// The dashboard's name on the left; the time and date on the right; a
/// ticked rule beneath.
pub struct Header;
impl Widget for Header {
    fn name(&self) -> &'static str {
        "header"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let (c, u) = (cx.c(), cx.u);
        let y = r.y + r.height * 0.45;
        let title = cx.m.dashboard.name.to_uppercase();
        // A small diamond before the title.
        let d = 5.0 * u;
        let at = Point::new(r.x + 8.0 * u, y);
        let diamond = Path::new(|b| {
            b.move_to(Point::new(at.x, at.y - d));
            b.line_to(Point::new(at.x + d, at.y));
            b.line_to(Point::new(at.x, at.y + d));
            b.line_to(Point::new(at.x - d, at.y));
            b.close();
        });
        glow_stroke(f, &diamond, c.primary, u, cx.fade, cx.glow());
        let tw = Label { tracking: 0.42, ..cx.micro(15.0, c.primary, 1.0) }.draw(
            f,
            &title,
            Point::new(r.x + 24.0 * u, y),
            Anchor::Left,
        );
        let clock = format!(
            "{}{}",
            cx.m.clock.main,
            if cx.m.clock.meridiem.is_empty() { String::new() } else { format!(" {}", cx.m.clock.meridiem) }
        );
        let cw = cx.mono(Weight::Light, 20.0, c.text, 1.0).draw(f, &clock, Point::new(r.x + r.width, y), Anchor::Right);
        let dw = cx.micro(10.0, c.secondary, 0.9).draw(
            f,
            &cx.m.clock.date,
            Point::new(r.x + r.width - cw - 18.0 * u, y),
            Anchor::Right,
        );
        // A ticked rule between the two, and a full rule along the bottom.
        let x0 = r.x + 24.0 * u + tw + 22.0 * u;
        let x1 = r.x + r.width - cw - dw - 40.0 * u;
        if x1 - x0 > 60.0 * u {
            let ticks = ((x1 - x0) / (12.0 * u)) as usize;
            let rule = hud::ruler(Point::new(x0, y + 3.0 * u), x1 - x0, ticks.max(1), 5, 2.5 * u, 1.0);
            glow_stroke(f, &rule, c.secondary, u * 0.8, 0.28 * cx.fade, 0.0);
        }
        let by = r.y + r.height - 2.0 * u;
        line(f, Point::new(r.x, by), Point::new(r.x + r.width, by), c.secondary, u, 0.22 * cx.fade);
        let sweep = (cx.m.time * 0.08).fract();
        let sx = r.x + r.width * if cx.reduced_motion() { 0.5 } else { sweep };
        line(f, Point::new(sx - 40.0 * u, by), Point::new(sx + 40.0 * u, by), c.secondary, 1.5 * u, 0.6 * cx.fade);
    }
}

/// The time in cities around the world. Setting `cities`: IANA zone names,
/// comma-separated, e.g. `"Asia/Tokyo, Europe/Paris"`.
pub struct WorldClocks;
impl Widget for WorldClocks {
    fn name(&self) -> &'static str {
        "world-clocks"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let (c, u) = (cx.c(), cx.u);
        let cities: Vec<(String, String)> = match cx.setting("cities") {
            Some(list) => list
                .split(',')
                .map(str::trim)
                .filter(|z| !z.is_empty())
                .map(|z| (z.rsplit('/').next().unwrap_or(z).replace('_', " "), z.to_string()))
                .collect(),
            None => {
                hikari_widgets::world::CITIES.iter().map(|(n, z, _, _)| ((*n).to_string(), (*z).to_string())).collect()
            }
        };
        let fits = ((r.width / (150.0 * u)) as usize).clamp(1, 8);
        let shown: Vec<_> = if cities.len() > fits {
            // Spread the choice across the list so the world is covered.
            (0..fits).map(|i| &cities[i * cities.len() / fits]).collect()
        } else {
            cities.iter().collect()
        };
        let n = shown.len().max(1) as f32;
        let w = r.width / n;
        let Ok(now) = jiff::Timestamp::from_second(cx.m.unix as i64) else { return };
        let here = now.to_zoned_datetime(cx.m.zone.clone()).offset().seconds();
        for (i, (name, zone)) in shown.iter().enumerate() {
            let x = r.x + w * i as f32 + w / 2.0;
            let Ok(tz) = jiff::tz::TimeZone::get(zone) else { continue };
            let z = now.to_zoned_datetime(tz);
            let night = !(6..18).contains(&z.hour());
            let time = if cx.m.setup.clock.clock_24h {
                format!("{:02}:{:02}", z.hour(), z.minute())
            } else {
                let h = match z.hour() % 12 {
                    0 => 12,
                    h => h,
                };
                format!("{h}:{:02}{}", z.minute(), if z.hour() < 12 { "a" } else { "p" })
            };
            let diff = (z.offset().seconds() - here) as f32 / 3600.0;
            let diff = if diff == 0.0 {
                "LOCAL".to_string()
            } else if diff.fract() == 0.0 {
                format!("{diff:+.0}H")
            } else {
                format!("{diff:+.1}H")
            };
            let cy = r.y + r.height * 0.5;
            let mono = cx.mono(Weight::Light, (r.height * 0.32 / u).min(26.0), c.text, if night { 0.7 } else { 1.0 });
            mono.draw(f, &time, Point::new(x, cy), Anchor::Center);
            let label = cx.micro(8.5, c.secondary, 0.9);
            draw_clipped(
                f,
                &label,
                &name.to_uppercase(),
                Point::new(x, cy - r.height * 0.3),
                w - 10.0 * u,
                Anchor::Center,
            );
            let tone = if night { c.text_dim } else { c.primary };
            cx.micro(8.0, tone, 0.8).draw(
                f,
                &format!("{} · {diff}", if night { "NIGHT" } else { "DAY" }),
                Point::new(x, cy + r.height * 0.3),
                Anchor::Center,
            );
            if i > 0 {
                let lx = r.x + w * i as f32;
                line(
                    f,
                    Point::new(lx, r.y + r.height * 0.2),
                    Point::new(lx, r.y + r.height * 0.8),
                    c.secondary,
                    u,
                    0.2 * cx.fade,
                );
            }
        }
    }
}
