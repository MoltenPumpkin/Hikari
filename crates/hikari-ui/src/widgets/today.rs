//! Today: the date in large, the headlines, this day in history, what people
//! are reading, and your own day with Hikari.

use super::{Cx, Widget, draw_clipped, fit, line, ring, segments};
use crate::hud::{self, Anchor, Label, color};
use hikari_core::today::DayKind;
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path};
use iced::{Point, Rectangle};

const MONTHS: [&str; 12] = [
    "JANUARY",
    "FEBRUARY",
    "MARCH",
    "APRIL",
    "MAY",
    "JUNE",
    "JULY",
    "AUGUST",
    "SEPTEMBER",
    "OCTOBER",
    "NOVEMBER",
    "DECEMBER",
];
const DAYS: [&str; 7] = ["MONDAY", "TUESDAY", "WEDNESDAY", "THURSDAY", "FRIDAY", "SATURDAY", "SUNDAY"];

pub struct TodayHeader;
impl Widget for TodayHeader {
    fn name(&self) -> &'static str {
        "today"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let (c, u) = (cx.c(), cx.u);
        let Ok(ts) = jiff::Timestamp::from_second(cx.m.unix as i64) else { return };
        let z = ts.to_zoned_datetime(cx.m.zone.clone());
        let weekday = DAYS[z.weekday().to_monday_zero_offset() as usize];
        let date = format!("{} {} {}", z.day(), MONTHS[(z.month() - 1) as usize], z.year());
        // The weekday large, the date beneath.
        let big = Label { tracking: 0.12, ..cx.sans(Weight::ExtraLight, 100.0, c.text, 1.0) };
        let size = fit(&big, weekday, r.width * 0.45, r.height * 0.5);
        let cy = r.y + r.height * 0.42;
        let ww = Label { size, ..big }.draw(f, weekday, Point::new(r.x, cy), Anchor::Left);
        let d = Label { tracking: 0.42, ..cx.micro(14.0, c.primary, 1.0) };
        d.draw(f, &date, Point::new(r.x + 4.0 * u, cy + size * 0.62), Anchor::Left);
        // Day and week of the year in the middle.
        let doy = z.day_of_year();
        let days = z.days_in_year();
        let week = z.iso_week_date().week();
        let mx = r.x + ww.max(r.width * 0.42) + 40.0 * u;
        let stat = |f: &mut Frame, x: f32, big: &str, small: &str| {
            cx.mono(Weight::Light, 34.0, c.text, 1.0).draw(f, big, Point::new(x, cy), Anchor::Left);
            cx.micro(9.0, c.text_dim, 1.0).draw(f, small, Point::new(x + 2.0 * u, cy + 28.0 * u), Anchor::Left);
        };
        stat(f, mx, &doy.to_string(), &format!("DAY OF {days}"));
        stat(f, mx + 150.0 * u, &week.to_string(), "WEEK");
        if let Some(h) = cx.m.sky.and_then(|s| s.here) {
            use hikari_widgets::astro::{DayLight, unix_time};
            if let DayLight::Normal { rise, set, .. } = h.daylight {
                stat(f, mx + 260.0 * u, &cx.time_of_day(unix_time(rise)), "SUNRISE");
                stat(f, mx + 430.0 * u, &cx.time_of_day(unix_time(set)), "SUNSET");
            }
        }
        // How far through the year: a ring, and a bar of the months.
        let frac = (f32::from(doy) - 1.0 + cx.m.clock.day_fraction) / f32::from(days);
        let rr = (r.height * 0.36).min(60.0 * u);
        let center = Point::new(r.x + r.width - rr - 6.0 * u, r.y + r.height * 0.45);
        ring(f, center, rr, frac, 3.0 * u, c.primary, cx.fade, cx.glow());
        cx.mono(Weight::Light, 18.0, c.text, 1.0).draw(f, &format!("{:.1}%", frac * 100.0), center, Anchor::Center);
        cx.micro(7.5, c.text_dim, 1.0).draw(
            f,
            "OF THE YEAR",
            Point::new(center.x, center.y + 18.0 * u),
            Anchor::Center,
        );
        let bx = mx;
        let bw = (center.x - rr - 30.0 * u - bx).max(40.0 * u);
        let by = r.y + r.height - 14.0 * u;
        segments(
            f,
            Point::new(bx, by),
            bw,
            5.0 * u,
            (f32::from(z.month()) - 1.0 + f32::from(z.day()) / 31.0) / 12.0,
            12,
            c.secondary,
            cx.fade,
        );
        line(
            f,
            Point::new(r.x, r.y + r.height),
            Point::new(r.x + r.width, r.y + r.height),
            c.secondary,
            u,
            0.25 * cx.fade,
        );
    }
}

/// The feed, or a note saying why it is missing.
fn feed<'a>(cx: &'a Cx<'_, '_>, f: &mut Frame, b: Rectangle) -> Option<&'a hikari_core::today::Feed> {
    match cx.m.today {
        Some(t) if t.feed.is_some() => t.feed.as_ref(),
        Some(t) if !t.feed_note.is_empty() => {
            cx.note(f, b, &t.feed_note.to_uppercase());
            None
        }
        _ => {
            cx.note(f, b, "FETCHING TODAY'S NEWS…");
            None
        }
    }
}

/// Wrapped paragraphs one after another; returns how many fitted.
fn paragraphs(f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle, items: &[(String, String)], gap: f32) -> usize {
    let (c, u) = (cx.c(), cx.u);
    let mut y = b.y + 4.0 * u;
    let indent = 54.0 * u;
    // With only a few items, larger type fills the panel. Estimated from the
    // length of the text (measuring every size each frame would cost more).
    let estimate = |k: f32| -> f32 {
        let chars_per_line = ((b.width - indent) / (14.5 * 0.47 * k * u)).max(8.0);
        items.iter().map(|(_, t)| (t.chars().count() as f32 / chars_per_line).ceil() * 19.0 * k * u + gap * u).sum()
    };
    let grow = (0..=10).map(|i| 1.5 - i as f32 * 0.05).find(|&k| estimate(k) <= b.height * 0.8).unwrap_or(1.0);
    let text = cx.sans(Weight::Light, 14.5 * grow, c.text, 0.95);
    let line_h = 19.0 * grow * u;
    for (k, (tag, body)) in items.iter().enumerate() {
        let lines = hud::wrap(&text, body, b.width - indent);
        let h = lines.len() as f32 * line_h;
        if y + h > b.y + b.height {
            return k;
        }
        cx.mono(Weight::Normal, 13.0 * grow.sqrt(), c.primary, 1.0).draw(
            f,
            tag,
            Point::new(b.x, y + line_h / 2.0),
            Anchor::Left,
        );
        for (i, l) in lines.iter().enumerate() {
            text.draw(f, l, Point::new(b.x + indent, y + line_h * (i as f32 + 0.5)), Anchor::Left);
        }
        y += h + gap * u;
        if y < b.y + b.height {
            line(
                f,
                Point::new(b.x + indent, y - gap * u / 2.0),
                Point::new(b.x + b.width, y - gap * u / 2.0),
                c.secondary,
                u,
                0.1 * cx.fade,
            );
        }
    }
    items.len()
}

/// Turn through `items` a page at a time, every `seconds`.
fn page<T: Clone>(cx: &Cx<'_, '_>, items: &[T], per_page: usize, seconds: f64) -> Vec<T> {
    if items.len() <= per_page || per_page == 0 {
        return items.to_vec();
    }
    let pages = items.len().div_ceil(per_page);
    let p = ((cx.m.unix / seconds) as usize) % pages;
    items.iter().skip(p * per_page).take(per_page).cloned().collect()
}

pub struct News;
impl Widget for News {
    fn name(&self) -> &'static str {
        "news"
    }
    fn title(&self) -> Option<&'static str> {
        Some("IN THE NEWS")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(feed) = feed(cx, f, b) else { return };
        if feed.news.is_empty() {
            cx.note(f, b, "NO HEADLINES TODAY");
            return;
        }
        let items: Vec<(String, String)> =
            feed.news.iter().enumerate().map(|(i, n)| (format!("{:02}", i + 1), n.clone())).collect();
        paragraphs(f, cx, b, &items, 14.0);
        cx.micro(7.5, cx.c().text_dim, 0.6).draw(
            f,
            "FROM WIKIPEDIA",
            Point::new(b.x + b.width, b.y + b.height + 2.0 * cx.u),
            Anchor::Right,
        );
    }
}

pub struct OnThisDay;
impl Widget for OnThisDay {
    fn name(&self) -> &'static str {
        "on-this-day"
    }
    fn title(&self) -> Option<&'static str> {
        Some("ON THIS DAY")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(feed) = feed(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let items: Vec<(String, String)> =
            feed.on_this_day.iter().map(|e| (e.year.to_string(), e.text.clone())).collect();
        // Roughly how many fit; turn the page every 20 seconds when there are more.
        let per_page = ((b.height / (62.0 * u)) as usize).max(1);
        let shown = page(cx, &items, per_page, 20.0);
        // A timeline down the left.
        line(
            f,
            Point::new(b.x + 44.0 * u, b.y),
            Point::new(b.x + 44.0 * u, b.y + b.height),
            c.secondary,
            u,
            0.2 * cx.fade,
        );
        let fitted = paragraphs(f, cx, b, &shown, 16.0);
        if items.len() > fitted {
            let pages = items.len().div_ceil(per_page);
            let p = ((cx.m.unix / 20.0) as usize) % pages;
            for i in 0..pages {
                let x = b.x + b.width - (pages - i) as f32 * 10.0 * u;
                f.fill(
                    &Path::circle(Point::new(x, b.y + b.height + 2.0 * u), 2.2 * u),
                    color(if i == p { c.primary } else { c.text_dim }, cx.fade * if i == p { 1.0 } else { 0.4 }),
                );
            }
        }
    }
}

pub struct MostRead;
impl Widget for MostRead {
    fn name(&self) -> &'static str {
        "most-read"
    }
    fn title(&self) -> Option<&'static str> {
        Some("MOST READ")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(feed) = feed(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let top = feed.most_read.iter().map(|r| r.views).max().unwrap_or(1).max(1);
        let step = 40.0 * u;
        let n = ((b.height / step) as usize).max(1);
        for (i, r) in feed.most_read.iter().take(n).enumerate() {
            let y = b.y + step * i as f32 + 8.0 * u;
            cx.mono(Weight::Normal, 13.0, c.primary, 1.0).draw(
                f,
                &format!("{}", i + 1),
                Point::new(b.x, y),
                Anchor::Left,
            );
            let views = if r.views >= 1_000_000 {
                format!("{:.1}M", r.views as f64 / 1e6)
            } else {
                format!("{:.0}K", r.views as f64 / 1e3)
            };
            let vw = cx.mono(Weight::Light, 11.0, c.text_dim, 1.0).draw(
                f,
                &views,
                Point::new(b.x + b.width, y),
                Anchor::Right,
            );
            let t = cx.sans(Weight::Normal, 14.0, c.text, 1.0);
            draw_clipped(
                f,
                &t,
                &r.title,
                Point::new(b.x + 24.0 * u, y),
                b.width - 24.0 * u - vw - 10.0 * u,
                Anchor::Left,
            );
            let frac = r.views as f32 / top as f32;
            super::bar(
                f,
                Point::new(b.x + 24.0 * u, y + 11.0 * u),
                (b.width - 24.0 * u) * 0.999,
                2.0 * u,
                frac,
                c.secondary,
                0.8 * cx.fade,
            );
            if !r.description.is_empty() {
                let d = cx.sans(Weight::Light, 11.0, c.text_dim, 1.0);
                draw_clipped(
                    f,
                    &d,
                    &r.description,
                    Point::new(b.x + 24.0 * u, y + 22.0 * u),
                    b.width - 24.0 * u,
                    Anchor::Left,
                );
            }
        }
    }
}

pub struct YourDay;
impl Widget for YourDay {
    fn name(&self) -> &'static str {
        "your-day"
    }
    fn title(&self) -> Option<&'static str> {
        Some("YOUR DAY")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let (c, u) = (cx.c(), cx.u);
        let day: &[hikari_core::today::DayEvent] = cx.m.today.map_or(&[], |t| &t.day);
        let count = |k: DayKind| day.iter().filter(|e| e.kind == k).count();
        let stats =
            [("ASKED", count(DayKind::Asked)), ("PLAYED", count(DayKind::Played)), ("RANG", count(DayKind::Rang))];
        let w = b.width / 3.0;
        for (i, (k, n)) in stats.iter().enumerate() {
            let x = b.x + w * i as f32;
            cx.mono(Weight::Light, 30.0, if *n > 0 { c.text } else { c.text_dim }, 1.0).draw(
                f,
                &n.to_string(),
                Point::new(x, b.y + 16.0 * u),
                Anchor::Left,
            );
            cx.micro(8.5, c.text_dim, 1.0).draw(f, k, Point::new(x, b.y + 40.0 * u), Anchor::Left);
        }
        let list = Rectangle { y: b.y + 62.0 * u, height: b.height - 62.0 * u, ..b };
        line(
            f,
            Point::new(list.x, list.y - 6.0 * u),
            Point::new(list.x + list.width, list.y - 6.0 * u),
            c.secondary,
            u,
            0.2 * cx.fade,
        );
        if day.is_empty() {
            cx.note(f, list, "NOTHING YET TODAY. SAY \"HIKARI\" AND ASK FOR SOMETHING.");
            return;
        }
        // Newest first, as many as fit.
        let step = 22.0 * u;
        let n = ((list.height / step) as usize).max(1);
        for (i, e) in day.iter().rev().take(n).enumerate() {
            let y = list.y + step * (i as f32 + 0.5);
            let (tag, tone) = match e.kind {
                DayKind::Started => ("ON", c.secondary),
                DayKind::Asked => ("ASK", c.primary),
                DayKind::Played => ("PLAY", c.secondary.mix(c.primary, 0.5)),
                DayKind::Rang => ("RANG", c.warning),
                DayKind::Monitor => ("SCREEN", c.text_dim),
            };
            let time = cx.time_of_day(e.at_ms as f64 / 1000.0);
            let tw = cx.mono(Weight::Normal, 12.0, c.text_dim, 1.0).draw(f, &time, Point::new(list.x, y), Anchor::Left);
            let tx = list.x + tw.max(60.0 * u) + 10.0 * u;
            cx.micro(8.0, tone, 1.0).draw(f, tag, Point::new(tx, y), Anchor::Left);
            let t = cx.sans(Weight::Light, 13.5, c.text, 0.95 - i as f32 * 0.03);
            draw_clipped(
                f,
                &t,
                &e.text,
                Point::new(tx + 48.0 * u, y),
                list.x + list.width - tx - 48.0 * u,
                Anchor::Left,
            );
        }
    }
}
