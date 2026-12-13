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

/// The time in cities around the world, west to east, with where you are in
/// the middle: each in 24-hour and 12-hour time. Setting `cities`: IANA zone
/// names, comma-separated, e.g. `"Asia/Tokyo, Europe/Paris"`.
pub struct WorldClocks;

/// A city's name and zone.
struct City {
    name: String,
    zone: jiff::tz::TimeZone,
}

/// The cities to show, parsed once per setting (zone lookups are not free,
/// and this is drawn every frame).
fn cities(setting: Option<&str>) -> std::sync::Arc<Vec<City>> {
    use std::sync::{Arc, Mutex};
    /// The setting the list was made from, and the list.
    type Cached = Option<(Option<String>, Arc<Vec<City>>)>;
    static CACHE: Mutex<Cached> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((key, list)) = cache.as_ref()
        && key.as_deref() == setting
    {
        return list.clone();
    }
    let named: Vec<(String, String)> = match setting {
        Some(list) => list
            .split(',')
            .map(str::trim)
            .filter(|z| !z.is_empty())
            .map(|z| (z.rsplit('/').next().unwrap_or(z).replace('_', " "), z.to_string()))
            .collect(),
        None => hikari_widgets::world::CITIES.iter().map(|(n, z, _, _)| ((*n).to_string(), (*z).to_string())).collect(),
    };
    let list: Arc<Vec<City>> = Arc::new(
        named
            .into_iter()
            .filter_map(|(name, zone)| Some(City { name, zone: jiff::tz::TimeZone::get(&zone).ok()? }))
            .collect(),
    );
    *cache = Some((setting.map(str::to_string), list.clone()));
    list
}

/// "14:05" and "2:05 PM".
fn both_times(z: &jiff::ZonedDateTime) -> (String, String) {
    let h12 = match z.hour() % 12 {
        0 => 12,
        h => h,
    };
    (
        format!("{:02}:{:02}", z.hour(), z.minute()),
        format!("{h12}:{:02} {}", z.minute(), if z.hour() < 12 { "AM" } else { "PM" }),
    )
}

/// "+5H", "−3.5H" or "LOCAL" from you.
fn offset_from(diff_s: i32) -> String {
    let h = diff_s as f32 / 3600.0;
    if diff_s == 0 {
        "SAME TIME".into()
    } else if h.fract() == 0.0 {
        format!("{h:+.0}H")
    } else {
        format!("{h:+.1}H")
    }
    .replace('-', "−")
}

/// "UTC−5" or "UTC+5:30".
fn utc(offset_s: i32) -> String {
    let sign = if offset_s < 0 { '−' } else { '+' };
    let (h, m) = (offset_s.unsigned_abs() / 3600, offset_s.unsigned_abs() % 3600 / 60);
    if m == 0 { format!("UTC{sign}{h}") } else { format!("UTC{sign}{h}:{m:02}") }
}

impl Widget for WorldClocks {
    fn name(&self) -> &'static str {
        "world-clocks"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        use iced::widget::canvas::Stroke;
        let (c, u) = (cx.c(), cx.u);
        let Ok(now) = jiff::Timestamp::from_second(cx.m.unix as i64) else { return };
        let here = now.to_zoned_datetime(cx.m.zone.clone());
        let here_off = here.offset().seconds();
        let all = cities(cx.setting("cities"));
        let mut list: Vec<(&City, jiff::ZonedDateTime)> =
            all.iter().map(|city| (city, now.to_zoned_datetime(city.zone.clone()))).collect();
        list.sort_by_key(|(city, z)| (z.offset().seconds(), city.name.clone()));

        // Where you are, in the middle; cities on either side.
        let gap = 10.0 * u;
        let hero_w = (r.width * 0.22).clamp(220.0 * u, 380.0 * u).min(r.width);
        let hero = Rectangle { x: r.center_x() - hero_w / 2.0, y: r.y, width: hero_w, height: r.height };
        let side_w = ((r.width - hero_w) / 2.0 - gap).max(0.0);
        let rows = ((r.height + gap) / (66.0 * u + gap)).floor().max(1.0) as usize;
        let cols = ((side_w + gap) / (150.0 * u + gap)).floor() as usize;
        let room = cols * rows;
        // Too many to show: spread the choice so the world stays covered.
        let shown: Vec<&(&City, jiff::ZonedDateTime)> = if list.len() > 2 * room {
            (0..2 * room).map(|i| &list[i * list.len() / (2 * room)]).collect()
        } else {
            list.iter().collect()
        };
        let (west, east) = shown.split_at(shown.len() / 2);
        let card_w = if cols > 0 { (side_w + gap) / cols as f32 - gap } else { 0.0 };
        let card_h = (r.height + gap) / rows as f32 - gap;
        // West fills column by column towards you, east away from you, so the
        // row of columns reads west to east.
        let place = |side: usize, i: usize| -> Rectangle {
            let (col, row) = (i / rows, i % rows);
            let x = if side == 0 {
                // The last column sits next to you.
                let used = west.len().div_ceil(rows);
                let col = cols.saturating_sub(used) + col;
                r.x + col as f32 * (card_w + gap)
            } else {
                hero.x + hero.width + gap + col as f32 * (card_w + gap)
            };
            Rectangle { x, y: r.y + row as f32 * (card_h + gap), width: card_w, height: card_h }
        };

        // The frames, as one path each.
        let frames = Path::new(|b| {
            for (side, group) in [west, east].iter().enumerate() {
                for i in 0..group.len() {
                    let p = place(side, i);
                    b.rectangle(p.position(), p.size());
                }
            }
        });
        f.stroke(&frames, Stroke::default().with_color(color(c.secondary, 0.16 * cx.fade)).with_width(u));
        let bracket = hud::corner_brackets(hero.position(), hero.size(), 14.0 * u, 1.0);
        f.stroke(&bracket, Stroke::default().with_color(color(c.primary, 0.55 * cx.fade)).with_width(1.5 * u));
        f.fill(&Path::rectangle(hero.position(), hero.size()), color(c.primary, 0.04 * cx.fade));

        for (side, group) in [west, east].iter().enumerate() {
            for (i, (city, z)) in group.iter().enumerate() {
                let p = place(side, i);
                let night = !(6..18).contains(&z.hour());
                let (h24, h12) = both_times(z);
                let pad = 9.0 * u;
                // A bar down the left: lit by day, dim at night.
                let tone = if night { c.text_dim } else { c.primary };
                line(
                    f,
                    Point::new(p.x + 1.5 * u, p.y + 4.0 * u),
                    Point::new(p.x + 1.5 * u, p.y + p.height - 4.0 * u),
                    tone,
                    2.0 * u,
                    if night { 0.35 } else { 0.8 } * cx.fade,
                );
                let diff = offset_from(z.offset().seconds() - here_off);
                let diff_label = cx.micro(7.5, tone, 0.85);
                let diff_w = diff_label.width(&diff);
                draw_clipped(
                    f,
                    &cx.micro(8.0, c.secondary, 0.95),
                    &city.name.to_uppercase(),
                    Point::new(p.x + pad, p.y + 12.0 * u),
                    p.width - 2.0 * pad - diff_w - 6.0 * u,
                    Anchor::Left,
                );
                diff_label.draw(f, &diff, Point::new(p.x + p.width - pad, p.y + 12.0 * u), Anchor::Right);
                let big = (p.height * 0.34 / u).clamp(12.0, 26.0);
                cx.mono(Weight::Light, big, c.text, if night { 0.75 } else { 1.0 }).draw(
                    f,
                    &h24,
                    Point::new(p.x + pad, p.y + p.height * 0.52),
                    Anchor::Left,
                );
                let small = cx.mono(Weight::Normal, (big * 0.46).max(9.0), c.text_dim, 0.9);
                small.draw(f, &h12, Point::new(p.x + pad, p.y + p.height - 11.0 * u), Anchor::Left);
                // The day, when it is not yours.
                let day = match z.date().cmp(&here.date()) {
                    std::cmp::Ordering::Greater => "TOMORROW",
                    std::cmp::Ordering::Less => "YESTERDAY",
                    std::cmp::Ordering::Equal if night => "NIGHT",
                    std::cmp::Ordering::Equal => "DAY",
                };
                cx.micro(7.0, tone, 0.7).draw(
                    f,
                    day,
                    Point::new(p.x + p.width - pad, p.y + p.height - 11.0 * u),
                    Anchor::Right,
                );
            }
        }

        // You.
        let name =
            cx.m.setup
                .place
                .as_ref()
                .and_then(|p| p.name.split(',').next())
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    let z = cx.m.setup.clock.timezone.as_str();
                    z.rsplit('/').next().unwrap_or(z).replace('_', " ")
                });
        let (h24, h12) = both_times(&here);
        let cxp = hero.center_x();
        let top = hero.y + 16.0 * u;
        cx.micro(8.0, c.primary, 0.95).draw(f, "YOU ARE HERE", Point::new(cxp, top), Anchor::Center);
        let title = cx.sans(Weight::Light, 20.0, c.text, 1.0);
        draw_clipped(f, &title, &name, Point::new(cxp, top + 22.0 * u), hero.width - 24.0 * u, Anchor::Center);
        let secs = format!(":{:02}", here.second());
        let big = cx.mono(Weight::ExtraLight, 60.0, c.text, 1.0);
        let size = fit(&big, &format!("{h24}{secs}"), hero.width * 0.82, (hero.height * 0.3).max(10.0));
        let big = hud::Label { size, ..big };
        let side = hud::Label { size: size * 0.4, weight: Weight::Light, color: color(c.text_dim, cx.fade), ..big };
        let total = big.width(&h24) + side.width(&secs);
        let y = hero.y + hero.height * 0.52;
        let x0 = cxp - total / 2.0;
        let w = big.draw(f, &h24, Point::new(x0, y), Anchor::Left);
        side.draw(f, &secs, Point::new(x0 + w, y - size * 0.18), Anchor::Left);
        cx.mono(Weight::Normal, (size / u * 0.3).clamp(11.0, 20.0), c.primary, 0.95).draw(
            f,
            &h12,
            Point::new(cxp, y + size * 0.62),
            Anchor::Center,
        );
        let zone = cx.m.setup.clock.timezone.replace('_', " ").to_uppercase();
        cx.micro(7.5, c.text_dim, 0.85).draw(
            f,
            &format!("{} · {}", cx.short_date(cx.m.unix), utc(here_off)),
            Point::new(cxp, hero.y + hero.height - 30.0 * u),
            Anchor::Center,
        );
        draw_clipped(
            f,
            &cx.micro(7.0, c.text_dim, 0.6),
            &zone,
            Point::new(cxp, hero.y + hero.height - 15.0 * u),
            hero.width - 20.0 * u,
            Anchor::Center,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_text() {
        assert_eq!(offset_from(5 * 3600), "+5H");
        assert_eq!(offset_from(-3 * 3600 - 1800), "−3.5H");
        assert_eq!(offset_from(0), "SAME TIME");
        assert_eq!(utc(-5 * 3600), "UTC−5");
        assert_eq!(utc(5 * 3600 + 1800), "UTC+5:30");
        let z: jiff::ZonedDateTime = "2026-12-13T00:07:00+00:00[UTC]".parse().unwrap();
        assert_eq!(both_times(&z), ("00:07".into(), "12:07 AM".into()));
        let z: jiff::ZonedDateTime = "2026-12-13T14:05:00+00:00[UTC]".parse().unwrap();
        assert_eq!(both_times(&z), ("14:05".into(), "2:05 PM".into()));
    }
}
