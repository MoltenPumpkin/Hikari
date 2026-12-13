//! This computer: what it is and what it is doing. Readings come from
//! [`hikari_widgets::sys::Sampler`], which the shell runs only while one of
//! these widgets is on screen.

use super::{Cx, Widget, bar, draw_clipped, graph, line, percent, ring, row};
use crate::hud::{Anchor, Label, color, glow_stroke};
use hikari_core::color::Rgba;
use hikari_widgets::sys::{HISTORY, Sampler, Snapshot, bytes, duration, rate};
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path};
use iced::{Point, Rectangle, Size};

fn sys<'a>(cx: &'a Cx<'_, '_>, f: &mut Frame, b: Rectangle) -> Option<&'a Sampler> {
    let s = cx.m.sys;
    if s.is_none() {
        cx.note(f, b, "TAKING THE FIRST READINGS…");
    }
    s
}

/// Green, amber or red by how close `x` (0–1) is to full.
fn load_tone(cx: &Cx<'_, '_>, x: f32) -> Rgba {
    let c = cx.c();
    if x > 0.9 {
        c.critical
    } else if x > 0.75 {
        c.warning
    } else {
        c.secondary
    }
}

fn temp_tone(cx: &Cx<'_, '_>, celsius: f32, critical: Option<f32>) -> Rgba {
    let limit = critical.unwrap_or(100.0);
    load_tone(cx, celsius / limit)
}

/// The biggest value in a history, at least `floor`.
fn peak(values: impl Iterator<Item = f64>, floor: f64) -> f64 {
    values.fold(floor, f64::max)
}

pub struct MachineInfo;
impl Widget for MachineInfo {
    fn name(&self) -> &'static str {
        "machine"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let (c, u) = (cx.c(), cx.u);
        let mc = &cx.m.setup.machine;
        let snap = cx.m.sys.map(|s| &s.latest);
        let host = if mc.hostname.is_empty() { "THIS COMPUTER".to_string() } else { mc.hostname.to_uppercase() };
        let y = r.y + r.height * 0.36;
        let name = Label { tracking: 0.2, ..cx.sans(Weight::Light, 34.0, c.text, 1.0) };
        let hw = name.draw(f, &host, Point::new(r.x, y), Anchor::Left);
        let os = [mc.os.as_str(), mc.desktop.as_str()]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" · ");
        cx.micro(9.5, c.primary, 1.0).draw(
            f,
            &os.to_uppercase(),
            Point::new(r.x + 2.0 * u, y + 30.0 * u),
            Anchor::Left,
        );
        // Facts in columns across the rest.
        let threads =
            if mc.threads > 0 { format!("{} cores · {} threads", mc.cores, mc.threads) } else { String::new() };
        let facts: Vec<(&str, String)> = vec![
            ("PROCESSOR", if mc.cpu.is_empty() { "—".into() } else { mc.cpu.clone() }),
            ("CORES", threads),
            ("MEMORY", if mc.memory_bytes > 0 { bytes(mc.memory_bytes) } else { "—".into() }),
            ("GRAPHICS", mc.gpus.first().cloned().unwrap_or_else(|| "—".into())),
            ("KERNEL", mc.kernel.clone()),
            ("UP FOR", snap.map_or("—".into(), |s| duration(s.uptime_s))),
            ("LOAD", snap.map_or("—".into(), |s| format!("{:.2} {:.2} {:.2}", s.load[0], s.load[1], s.load[2]))),
        ];
        let x0 = r.x + hw.max(220.0 * u) + 40.0 * u;
        let cols = 4.0;
        let w = (r.x + r.width - x0) / cols;
        for (i, (k, v)) in facts.iter().enumerate() {
            let col = (i % 4) as f32;
            let rowi = (i / 4) as f32;
            let x = x0 + w * col;
            let yy = r.y + r.height * 0.22 + rowi * r.height * 0.46;
            cx.micro(8.5, c.text_dim, 1.0).draw(f, k, Point::new(x, yy), Anchor::Left);
            let val = cx.mono(Weight::Normal, 13.0, c.text, 1.0);
            draw_clipped(f, &val, v, Point::new(x, yy + 18.0 * u), w - 14.0 * u, Anchor::Left);
        }
        line(
            f,
            Point::new(r.x, r.y + r.height - 2.0 * u),
            Point::new(r.x + r.width, r.y + r.height - 2.0 * u),
            c.secondary,
            u,
            0.25 * cx.fade,
        );
    }
}

pub struct Cpu;
impl Widget for Cpu {
    fn name(&self) -> &'static str {
        "cpu"
    }
    fn title(&self) -> Option<&'static str> {
        Some("PROCESSOR")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sys(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let snap = &s.latest;
        let graph_h = (b.height * 0.28).max(30.0 * u);
        let top = Rectangle { height: b.height - graph_h - 12.0 * u, ..b };
        // The whole processor as a ring.
        let rr = (top.height * 0.42).min(top.width * 0.2);
        let center = Point::new(top.x + rr + 6.0 * u, top.center_y());
        let tone = load_tone(cx, snap.cpu);
        ring(f, center, rr, snap.cpu, 5.0 * u, tone, cx.fade, cx.glow());
        cx.mono(Weight::Light, (rr * 0.42 / u).min(34.0), c.text, 1.0).draw(
            f,
            &percent(snap.cpu),
            center,
            Anchor::Center,
        );
        let mhz =
            if snap.freq_mhz.is_empty() { 0 } else { snap.freq_mhz.iter().sum::<u32>() / snap.freq_mhz.len() as u32 };
        let mut info = Vec::new();
        if mhz > 0 {
            info.push(format!("{:.2} GHZ", f64::from(mhz) / 1000.0));
        }
        if let Some(t) = snap.cpu_temperature() {
            info.push(format!("{:.0}°C", t.celsius));
        }
        cx.micro(8.5, c.text_dim, 1.0).draw(
            f,
            &info.join(" · "),
            Point::new(center.x, center.y + rr * 0.42),
            Anchor::Center,
        );
        // Each logical CPU as a bar.
        let x0 = center.x + rr + 26.0 * u;
        let n = snap.cores.len().max(1);
        let area =
            Rectangle { x: x0, y: top.y + 4.0 * u, width: top.x + top.width - x0, height: top.height - 24.0 * u };
        // Bars no wider than a finger, spread across the room.
        let w = ((area.width - 4.0 * u * (n - 1) as f32) / n as f32).clamp(2.0, 30.0 * u);
        let gap = if n > 1 { ((area.width - w * n as f32) / (n - 1) as f32).min(w * 1.4) } else { 0.0 };
        let x0 = area.x + (area.width - (w * n as f32 + gap * (n - 1) as f32)) / 2.0;
        for (i, load) in snap.cores.iter().enumerate() {
            let x = x0 + i as f32 * (w + gap);
            let h = area.height * load.clamp(0.0, 1.0);
            f.fill_rectangle(Point::new(x, area.y), Size::new(w, area.height), color(c.secondary, 0.08 * cx.fade));
            f.fill_rectangle(
                Point::new(x, area.y + area.height - h),
                Size::new(w, h),
                color(load_tone(cx, *load), 0.85 * cx.fade),
            );
            if w > 16.0 * u {
                cx.mono(Weight::Light, 9.0, c.text_dim, 1.0).draw(
                    f,
                    &i.to_string(),
                    Point::new(x + w / 2.0, area.y + area.height + 10.0 * u),
                    Anchor::Center,
                );
            }
        }
        // History.
        let g = Rectangle { x: b.x, y: b.y + b.height - graph_h, width: b.width, height: graph_h };
        graph(f, g, s.history.cpu.iter().copied(), HISTORY, 1.0, c.secondary, cx.fade, cx.glow());
        cx.micro(7.5, c.text_dim, 0.8).draw(f, "LAST 2 MINUTES", Point::new(g.x, g.y - 6.0 * u), Anchor::Left);
    }
}

pub struct MemoryUse;
impl Widget for MemoryUse {
    fn name(&self) -> &'static str {
        "memory"
    }
    fn title(&self) -> Option<&'static str> {
        Some("MEMORY")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sys(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let m = &s.latest.memory;
        if m.total == 0 {
            cx.note(f, b, "NO MEMORY READINGS");
            return;
        }
        let used = m.used() as f32 / m.total as f32;
        let big = cx.mono(Weight::Light, 30.0, c.text, 1.0);
        let w = big.draw(f, &bytes(m.used()), Point::new(b.x, b.y + 16.0 * u), Anchor::Left);
        cx.micro(8.5, c.text_dim, 1.0).draw(
            f,
            &format!("OF {} · {}", bytes(m.total), percent(used)),
            Point::new(b.x + w + 8.0 * u, b.y + 20.0 * u),
            Anchor::Left,
        );
        // Used, then cache, then free, in one bar.
        let y = b.y + 44.0 * u;
        let bw = b.width;
        let cache = (m.cached as f32 / m.total as f32).min(1.0 - used);
        f.fill_rectangle(Point::new(b.x, y), Size::new(bw, 10.0 * u), color(c.secondary, 0.1 * cx.fade));
        f.fill_rectangle(
            Point::new(b.x, y),
            Size::new(bw * used, 10.0 * u),
            color(load_tone(cx, used), 0.85 * cx.fade),
        );
        f.fill_rectangle(
            Point::new(b.x + bw * used, y),
            Size::new(bw * cache.max(0.0), 10.0 * u),
            color(c.secondary, 0.35 * cx.fade),
        );
        let mut yy = y + 30.0 * u;
        row(f, cx, b.x, yy, bw, "IN USE", &bytes(m.used()), c.text);
        yy += 20.0 * u;
        row(f, cx, b.x, yy, bw, "CACHE", &bytes(m.cached), c.text);
        yy += 20.0 * u;
        row(f, cx, b.x, yy, bw, "AVAILABLE", &bytes(m.available), c.text);
        yy += 20.0 * u;
        if m.swap_total > 0 {
            row(f, cx, b.x, yy, bw, "SWAP", &format!("{} of {}", bytes(m.swap_used()), bytes(m.swap_total)), c.text);
            yy += 10.0 * u;
            bar(f, Point::new(b.x, yy), bw, 3.0 * u, m.swap_used() as f32 / m.swap_total as f32, c.secondary, cx.fade);
        }
        let g = Rectangle { x: b.x, y: yy + 14.0 * u, width: bw, height: (b.y + b.height - yy - 14.0 * u).max(4.0) };
        if g.height > 20.0 * u {
            graph(f, g, s.history.memory.iter().copied(), HISTORY, 1.0, c.primary, cx.fade, cx.glow());
        }
    }
}

pub struct Storage;
impl Widget for Storage {
    fn name(&self) -> &'static str {
        "storage"
    }
    fn title(&self) -> Option<&'static str> {
        Some("STORAGE")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sys(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let snap = &s.latest;
        let io_h = 70.0 * u;
        let mut y = b.y + 8.0 * u;
        for fs in &snap.filesystems {
            if y + 30.0 * u > b.y + b.height - io_h {
                break;
            }
            let used = fs.used_fraction();
            cx.micro(9.0, c.text, 1.0).draw(f, &fs.mount.to_uppercase(), Point::new(b.x, y), Anchor::Left);
            cx.mono(Weight::Light, 11.0, c.text_dim, 1.0).draw(
                f,
                &format!("{} free of {} · {}", bytes(fs.free), bytes(fs.total), fs.kind),
                Point::new(b.x + b.width, y),
                Anchor::Right,
            );
            super::segments(f, Point::new(b.x, y + 10.0 * u), b.width, 6.0 * u, used, 30, load_tone(cx, used), cx.fade);
            y += 36.0 * u;
        }
        // Reading and writing.
        let g = Rectangle { x: b.x, y: b.y + b.height - io_h + 22.0 * u, width: b.width, height: io_h - 24.0 * u };
        let top = peak(s.history.disk_read.iter().chain(&s.history.disk_write).copied(), 1024.0 * 1024.0) as f32;
        graph(f, g, s.history.disk_read.iter().map(|v| *v as f32), HISTORY, top, c.secondary, cx.fade, cx.glow());
        graph(f, g, s.history.disk_write.iter().map(|v| *v as f32), HISTORY, top, c.primary, 0.8 * cx.fade, cx.glow());
        let y = g.y - 10.0 * u;
        let rw = cx.micro(8.5, c.secondary, 1.0).draw(
            f,
            &format!("READ {}", rate(snap.disk_read())),
            Point::new(b.x, y),
            Anchor::Left,
        );
        cx.micro(8.5, c.primary, 1.0).draw(
            f,
            &format!("WRITE {}", rate(snap.disk_write())),
            Point::new(b.x + rw + 16.0 * u, y),
            Anchor::Left,
        );
    }
}

pub struct Network;
impl Widget for Network {
    fn name(&self) -> &'static str {
        "network"
    }
    fn title(&self) -> Option<&'static str> {
        Some("NETWORK")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sys(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let snap = &s.latest;
        let half = b.width / 2.0;
        for (i, (k, v, tone)) in
            [("DOWN", snap.net_rx(), c.secondary), ("UP", snap.net_tx(), c.primary)].into_iter().enumerate()
        {
            let x = b.x + half * i as f32;
            cx.micro(8.5, tone, 1.0).draw(f, k, Point::new(x, b.y + 6.0 * u), Anchor::Left);
            cx.mono(Weight::Light, 22.0, c.text, 1.0).draw(f, &rate(v), Point::new(x, b.y + 28.0 * u), Anchor::Left);
        }
        let g = Rectangle { x: b.x, y: b.y + 50.0 * u, width: b.width, height: (b.height * 0.42).max(30.0 * u) };
        let top = peak(s.history.net_rx.iter().chain(&s.history.net_tx).copied(), 64.0 * 1024.0) as f32;
        graph(f, g, s.history.net_rx.iter().map(|v| *v as f32), HISTORY, top, c.secondary, cx.fade, cx.glow());
        graph(f, g, s.history.net_tx.iter().map(|v| *v as f32), HISTORY, top, c.primary, 0.8 * cx.fade, cx.glow());
        cx.mono(Weight::Light, 9.0, c.text_dim, 0.8).draw(
            f,
            &rate(f64::from(top)),
            Point::new(g.x + g.width, g.y + 6.0 * u),
            Anchor::Right,
        );
        let mut y = g.y + g.height + 20.0 * u;
        for i in &snap.interfaces {
            if y > b.y + b.height {
                break;
            }
            let dot = if i.up { c.primary } else { c.text_dim };
            f.fill(&Path::circle(Point::new(b.x + 3.0 * u, y), 3.0 * u), color(dot, cx.fade));
            let kind = if i.wireless { "WI-FI" } else { "WIRED" };
            cx.micro(8.5, c.text, 1.0).draw(
                f,
                &format!("{} · {kind}", i.name.to_uppercase()),
                Point::new(b.x + 12.0 * u, y),
                Anchor::Left,
            );
            cx.mono(Weight::Light, 11.0, c.text_dim, 1.0).draw(
                f,
                &format!("↓{} ↑{}", bytes(i.rx_total), bytes(i.tx_total)),
                Point::new(b.x + b.width, y),
                Anchor::Right,
            );
            y += 20.0 * u;
        }
    }
}

pub struct Sensors;
impl Widget for Sensors {
    fn name(&self) -> &'static str {
        "sensors"
    }
    fn title(&self) -> Option<&'static str> {
        Some("TEMPERATURES AND FANS")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sys(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let snap = &s.latest;
        if snap.temperatures.is_empty() && snap.fans.is_empty() {
            cx.note(f, b, "THIS COMPUTER REPORTS NO SENSORS");
            return;
        }
        let mut y = b.y + 8.0 * u;
        let step = 30.0 * u;
        for t in &snap.temperatures {
            if y + 14.0 * u > b.y + b.height {
                break;
            }
            let label = if t.label == t.chip {
                t.chip.to_uppercase()
            } else {
                format!("{} · {}", t.chip.to_uppercase(), t.label.to_uppercase())
            };
            let tone = temp_tone(cx, t.celsius, t.critical);
            draw_clipped(f, &cx.micro(8.0, c.text_dim, 1.0), &label, Point::new(b.x, y), b.width * 0.7, Anchor::Left);
            cx.mono(Weight::Normal, 12.0, tone, 1.0).draw(
                f,
                &format!("{:.0}°C", t.celsius),
                Point::new(b.x + b.width, y),
                Anchor::Right,
            );
            bar(
                f,
                Point::new(b.x, y + 9.0 * u),
                b.width,
                3.0 * u,
                t.celsius / t.critical.unwrap_or(100.0),
                tone,
                cx.fade,
            );
            y += step;
        }
        for fan in &snap.fans {
            if y + 14.0 * u > b.y + b.height {
                break;
            }
            cx.micro(8.0, c.text_dim, 1.0).draw(f, &fan.label.to_uppercase(), Point::new(b.x, y), Anchor::Left);
            cx.mono(Weight::Normal, 12.0, c.text, 1.0).draw(
                f,
                &format!("{} RPM", fan.rpm),
                Point::new(b.x + b.width, y),
                Anchor::Right,
            );
            y += 22.0 * u;
        }
        // The processor's temperature over time, in what room is left.
        if let Some(t) = snap.cpu_temperature()
            && y + 40.0 * u < b.y + b.height
        {
            let g = Rectangle { x: b.x, y: y + 6.0 * u, width: b.width, height: b.y + b.height - y - 6.0 * u };
            let max = t.critical.unwrap_or(100.0);
            graph(
                f,
                g,
                s.history.cpu_temp.iter().copied(),
                HISTORY,
                max,
                temp_tone(cx, t.celsius, t.critical),
                cx.fade,
                cx.glow(),
            );
        }
    }
}

pub struct Power;
impl Widget for Power {
    fn name(&self) -> &'static str {
        "power"
    }
    fn title(&self) -> Option<&'static str> {
        Some("POWER")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sys(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let Some(bat) = s.latest.batteries.first() else {
            cx.note(f, b, "ON MAINS POWER · NO BATTERY");
            return;
        };
        let pct = bat.percent.unwrap_or(0.0) / 100.0;
        let tone = if pct < 0.1 {
            c.critical
        } else if pct < 0.2 {
            c.warning
        } else {
            c.primary
        };
        // A battery outline filled to the charge.
        let bw = b.width.min(160.0 * u);
        let bh = 46.0 * u;
        let at = Point::new(b.x, b.y + 8.0 * u);
        glow_stroke(f, &Path::rectangle(at, Size::new(bw, bh)), c.secondary, 1.2 * u, 0.7 * cx.fade, 0.0);
        f.fill_rectangle(
            Point::new(at.x + bw, at.y + bh * 0.3),
            Size::new(5.0 * u, bh * 0.4),
            color(c.secondary, 0.7 * cx.fade),
        );
        f.fill_rectangle(
            Point::new(at.x + 3.0 * u, at.y + 3.0 * u),
            Size::new((bw - 6.0 * u) * pct, bh - 6.0 * u),
            color(tone, 0.5 * cx.fade),
        );
        cx.mono(Weight::Light, 24.0, c.text, 1.0).draw(
            f,
            &format!("{:.0}%", pct * 100.0),
            Point::new(at.x + bw / 2.0, at.y + bh / 2.0),
            Anchor::Center,
        );
        let mut y = at.y + bh + 24.0 * u;
        let charging = bat.status == "Charging";
        row(f, cx, b.x, y, b.width, "STATUS", &bat.status, if charging { c.primary } else { c.text });
        y += 20.0 * u;
        if let Some(w) = bat.watts {
            row(f, cx, b.x, y, b.width, if charging { "CHARGING AT" } else { "DRAWING" }, &format!("{w:.1} W"), c.text);
            y += 20.0 * u;
        }
        if let Some(t) = bat.time_left_s {
            row(f, cx, b.x, y, b.width, if charging { "FULL IN" } else { "LASTS" }, &duration(t), c.text);
            y += 20.0 * u;
        }
        if let Some(h) = bat.health {
            row(f, cx, b.x, y, b.width, "HEALTH", &percent(h), if h < 0.7 { c.warning } else { c.text });
            y += 20.0 * u;
        }
        if let Some(n) = bat.cycles {
            row(f, cx, b.x, y, b.width, "CYCLES", &n.to_string(), c.text);
        }
    }
}

pub struct GraphicsCards;
impl Widget for GraphicsCards {
    fn name(&self) -> &'static str {
        "graphics"
    }
    fn title(&self) -> Option<&'static str> {
        Some("GRAPHICS")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sys(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let names = &cx.m.setup.machine.gpus;
        if s.latest.graphics.is_empty() {
            let text = names.first().map_or("NO GRAPHICS CARD FOUND".to_string(), |n| {
                format!("{} · THE DRIVER REPORTS NO LIVE DATA", n.to_uppercase())
            });
            cx.note(f, b, &text);
            return;
        }
        let mut y = b.y + 6.0 * u;
        for (i, g) in s.latest.graphics.iter().enumerate() {
            let name = names.get(i).cloned().unwrap_or_else(|| g.card.clone());
            draw_clipped(
                f,
                &cx.sans(Weight::Normal, 14.0, c.text, 1.0),
                &name,
                Point::new(b.x, y + 4.0 * u),
                b.width,
                Anchor::Left,
            );
            cx.micro(8.0, c.text_dim, 1.0).draw(
                f,
                &format!("{} · {}", g.card.to_uppercase(), g.driver.to_uppercase()),
                Point::new(b.x, y + 22.0 * u),
                Anchor::Left,
            );
            y += 40.0 * u;
            if let Some(busy) = g.busy {
                row(f, cx, b.x, y, b.width, "BUSY", &percent(busy), c.text);
                bar(f, Point::new(b.x, y + 9.0 * u), b.width, 3.0 * u, busy, load_tone(cx, busy), cx.fade);
                y += 26.0 * u;
            }
            if let Some(mhz) = g.freq_mhz {
                let of = g.max_mhz.map(|m| format!(" of {m}")).unwrap_or_default();
                row(f, cx, b.x, y, b.width, "CLOCK", &format!("{mhz}{of} MHz"), c.text);
                if let Some(max) = g.max_mhz.filter(|m| *m > 0) {
                    bar(
                        f,
                        Point::new(b.x, y + 9.0 * u),
                        b.width,
                        3.0 * u,
                        mhz as f32 / max as f32,
                        c.secondary,
                        cx.fade,
                    );
                }
                y += 26.0 * u;
            }
            if let (Some(used), Some(total)) = (g.vram_used, g.vram_total.filter(|t| *t > 0)) {
                row(f, cx, b.x, y, b.width, "VIDEO MEMORY", &format!("{} of {}", bytes(used), bytes(total)), c.text);
                bar(
                    f,
                    Point::new(b.x, y + 9.0 * u),
                    b.width,
                    3.0 * u,
                    used as f32 / total as f32,
                    c.secondary,
                    cx.fade,
                );
                y += 26.0 * u;
            }
            y += 10.0 * u;
            if y > b.y + b.height {
                break;
            }
        }
    }
}

pub struct Processes;
impl Widget for Processes {
    fn name(&self) -> &'static str {
        "processes"
    }
    fn title(&self) -> Option<&'static str> {
        Some("BUSIEST PROGRAMS")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sys(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let snap: &Snapshot = &s.latest;
        let head = cx.micro(7.5, c.text_dim, 0.8);
        head.draw(f, "PROGRAM", Point::new(b.x, b.y + 4.0 * u), Anchor::Left);
        head.draw(f, "CPU", Point::new(b.x + b.width * 0.72, b.y + 4.0 * u), Anchor::Right);
        head.draw(f, "MEMORY", Point::new(b.x + b.width, b.y + 4.0 * u), Anchor::Right);
        let step = 26.0 * u;
        let n = (((b.height - 20.0 * u) / step) as usize).max(1);
        for (i, p) in snap.top.iter().take(n).enumerate() {
            let y = b.y + 24.0 * u + step * i as f32;
            draw_clipped(
                f,
                &cx.sans(Weight::Normal, 13.0, c.text, 1.0),
                &p.name,
                Point::new(b.x, y),
                b.width * 0.5,
                Anchor::Left,
            );
            cx.mono(Weight::Normal, 12.0, load_tone(cx, p.cpu), 1.0).draw(
                f,
                &format!("{:.1}%", p.cpu * 100.0),
                Point::new(b.x + b.width * 0.72, y),
                Anchor::Right,
            );
            cx.mono(Weight::Light, 12.0, c.text_dim, 1.0).draw(
                f,
                &bytes(p.memory),
                Point::new(b.x + b.width, y),
                Anchor::Right,
            );
            bar(f, Point::new(b.x, y + 9.0 * u), b.width * 0.72, 2.0 * u, p.cpu * 4.0, c.secondary, 0.6 * cx.fade);
        }
    }
}
