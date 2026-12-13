//! The periodic table and a featured element.

use super::{Cx, Widget, draw_clipped, fit, line};
use crate::hud::{Anchor, Label, color, glow_stroke};
use hikari_core::color::Rgba;
use hikari_widgets::elements::{Category, ELEMENTS, Element, featured};
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path, Stroke};
use iced::{Point, Rectangle, Size};
use std::f32::consts::TAU;

/// Seconds each element stays featured.
const FEATURE_S: f64 = 12.0;

fn tone(cx: &Cx<'_, '_>, cat: Category) -> Rgba {
    if cat == Category::Unknown { cx.c().text_dim } else { cx.c().series(cat.index()) }
}

/// Days since the epoch in the user's zone, so the element of the day
/// changes at local midnight.
fn local_day(cx: &Cx<'_, '_>) -> i64 {
    let offset = jiff::Timestamp::from_second(cx.m.unix as i64)
        .map(|t| t.to_zoned_datetime(cx.m.zone.clone()).offset().seconds())
        .unwrap_or(0);
    ((cx.m.unix as i64) + i64::from(offset)).div_euclid(86_400)
}

/// The element featured now, and how far into its turn we are (0–1).
fn now_featured(cx: &Cx<'_, '_>) -> (&'static Element, f32) {
    let day = local_day(cx);
    let since_midnight = cx.m.unix - day as f64 * 86_400.0;
    let step = (since_midnight / FEATURE_S).max(0.0) as u64;
    let phase = ((since_midnight / FEATURE_S).fract()) as f32;
    (featured(day, step), phase)
}

pub struct Table;
/// Where everything in the table goes, for a widget of a given size.
struct Grid {
    cell: f32,
    x0: f32,
    y0: f32,
    pad: f32,
}

const GAP_ROWS: f32 = 0.42;
const LEGEND_ROWS: f32 = 0.9;

impl Grid {
    fn new(r: Rectangle) -> Self {
        // 7 rows, a gap, the two f-block rows, then the legend.
        let cell = (r.width / 18.0).min(r.height / (9.0 + GAP_ROWS + LEGEND_ROWS));
        let x0 = r.x + (r.width - 18.0 * cell) / 2.0;
        let y0 = r.y + (r.height - (9.0 + GAP_ROWS + LEGEND_ROWS) * cell) / 2.0;
        Grid { cell, x0, y0, pad: (cell * 0.05).max(1.0) }
    }
    fn at(&self, col: u8, row: u8) -> Point {
        let extra = if row >= 7 { GAP_ROWS * self.cell } else { 0.0 };
        Point::new(self.x0 + f32::from(col) * self.cell, self.y0 + f32::from(row) * self.cell + extra)
    }
    fn tile(&self, p: Point) -> Rectangle {
        let (cell, pad) = (self.cell, self.pad);
        Rectangle { x: p.x + pad, y: p.y + pad, width: cell - 2.0 * pad, height: cell - 2.0 * pad }
    }
}

/// One element's tile: a tinted square with its number, symbol, name and mass.
fn draw_tile(f: &mut Frame, cx: &Cx<'_, '_>, g: &Grid, e: &Element, featured: bool) {
    let (c, u, cell, pad) = (cx.c(), cx.u, g.cell, g.pad);
    let (col, row) = e.cell();
    let p = g.at(col, row);
    let t = tone(cx, e.category);
    let rect = g.tile(p);
    if featured {
        // Cover the resting tile below.
        f.fill_rectangle(rect.position(), rect.size(), color(c.background, cx.fade));
    }
    f.fill_rectangle(rect.position(), rect.size(), color(t, cx.fade * if featured { 0.29 } else { 0.07 }));
    let border = Path::rectangle(rect.position(), rect.size());
    if featured {
        glow_stroke(f, &border, c.primary, 1.6 * u, cx.fade, cx.glow());
    } else {
        f.stroke(&border, Stroke::default().with_color(color(t, cx.fade * 0.42)).with_width(u));
    }
    let sym = Label {
        family: &cx.m.theme.fonts.sans,
        weight: Weight::Medium,
        size: cell * 0.34,
        tracking: 0.0,
        color: color(if featured { c.text } else { t.mix(c.text, 0.35) }, cx.fade),
    };
    sym.draw(f, e.symbol, Point::new(p.x + cell / 2.0, p.y + cell * 0.47), Anchor::Center);
    if cell > 26.0 * u {
        let small = cell * 0.13;
        let num = cx.mono(Weight::Normal, small / u, c.text_dim, 0.95);
        num.draw(f, &e.number.to_string(), Point::new(p.x + pad * 2.5, p.y + pad * 2.0 + small * 0.6), Anchor::Left);
    }
    if cell > 44.0 * u {
        let name = cx.sans(Weight::Normal, cell * 0.105 / u, c.text_dim, 0.9);
        draw_clipped(
            f,
            &name,
            e.name,
            Point::new(p.x + cell / 2.0, p.y + cell * 0.76),
            cell - 4.0 * pad,
            Anchor::Center,
        );
        let mass = cx.mono(Weight::Light, cell * 0.095 / u, c.text_dim, 0.75);
        mass.draw(f, e.mass, Point::new(p.x + cell / 2.0, p.y + cell * 0.89), Anchor::Center);
    }
}

impl Widget for Table {
    fn name(&self) -> &'static str {
        "periodic-table"
    }
    /// The resting tiles and the f-block markers, drawn once.
    fn still(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let g = Grid::new(r);
        for e in &ELEMENTS {
            draw_tile(f, cx, &g, e, false);
        }
        // Where the f-block comes from.
        let cell = g.cell;
        for (row, label, cat) in [(5u8, "57–71", Category::Lanthanide), (6, "89–103", Category::Actinide)] {
            let p = g.at(2, row);
            let t = tone(cx, cat);
            let rect = g.tile(p);
            f.stroke(
                &Path::rectangle(rect.position(), rect.size()),
                Stroke::default().with_color(color(t, 0.35 * cx.fade)).with_width(cx.u),
            );
            cx.mono(Weight::Normal, cell * 0.14 / cx.u, t, 0.9).draw(
                f,
                label,
                Point::new(p.x + cell / 2.0, p.y + cell / 2.0),
                Anchor::Center,
            );
        }
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let (c, u) = (cx.c(), cx.u);
        let g = Grid::new(r);
        let cell = g.cell;
        let (feat, phase) = now_featured(cx);
        // A scan line sweeps across every nine seconds, lighting the tiles it passes.
        if !cx.reduced_motion() {
            let s = g.x0 + 18.0 * cell * ((cx.m.time / 9.0).fract());
            for e in &ELEMENTS {
                let (col, row) = e.cell();
                let p = g.at(col, row);
                let lift = (1.0 - ((p.x + cell / 2.0 - s).abs() / (1.6 * cell))).max(0.0);
                if lift <= 0.0 || e.number == feat.number {
                    continue;
                }
                let t = tone(cx, e.category);
                let rect = g.tile(p);
                f.fill_rectangle(rect.position(), rect.size(), color(t, cx.fade * 0.10 * lift));
                f.stroke(
                    &Path::rectangle(rect.position(), rect.size()),
                    Stroke::default().with_color(color(t, cx.fade * 0.4 * lift)).with_width(u),
                );
            }
        }
        draw_tile(f, cx, &g, feat, true);

        // The featured element in the gap above the transition metals.
        let card = Rectangle { x: g.at(2, 0).x + cell * 0.25, y: g.y0 + g.pad, width: cell * 9.6, height: cell * 2.75 };
        let appear = (phase * FEATURE_S as f32 / 0.7).min(1.0);
        let leave = ((1.0 - phase) * FEATURE_S as f32 / 0.4).min(1.0);
        let alpha = appear.min(leave);
        draw_card(f, cx, card, feat, alpha, "FEATURED ELEMENT");
        // A faint line from the featured tile up to the card.
        let (col, row) = feat.cell();
        let p = g.at(col, row);
        let from = Point::new(p.x + cell / 2.0, p.y + g.pad);
        let to_y = card.y + card.height + cell * 0.08;
        if from.y > to_y {
            let path = Path::new(|b| {
                b.move_to(from);
                b.line_to(Point::new(from.x, to_y));
                b.line_to(Point::new(card.x + cell * 1.3, to_y));
            });
            glow_stroke(f, &path, c.primary, u, 0.25 * alpha * cx.fade, 0.0);
        }

        // The legend, with the featured element's family lit.
        let ly = g.at(0, 8).y + cell * 1.0 + LEGEND_ROWS * cell * 0.45;
        let label = cx.micro((cell * 0.11 / u).clamp(7.5, 10.0), c.text_dim, 1.0);
        let chip = cell * 0.16;
        let widths: Vec<f32> =
            Category::ALL.iter().map(|k| chip + 8.0 * u + label.width(&k.name().to_uppercase()) + 22.0 * u).collect();
        let total: f32 = widths.iter().sum();
        let mut x = g.x0 + (18.0 * cell - total).max(0.0) / 2.0;
        for (k, w) in Category::ALL.iter().zip(widths) {
            let t = tone(cx, *k);
            let on = *k == feat.category;
            f.fill_rectangle(
                Point::new(x, ly - chip / 2.0),
                Size::new(chip, chip),
                color(t, cx.fade * if on { 1.0 } else { 0.7 }),
            );
            let l = Label { color: color(if on { c.text } else { c.text_dim }, cx.fade), ..label };
            l.draw(f, &k.name().to_uppercase(), Point::new(x + chip + 8.0 * u, ly), Anchor::Left);
            x += w;
        }
    }
}

/// One element in detail. The element of the day; with the setting
/// `cycle = "true"`, the rest of the table follows in turn.
pub struct ElementCard;
impl Widget for ElementCard {
    fn name(&self) -> &'static str {
        "element"
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        if cx.setting("cycle") == Some("true") {
            let (e, phase) = now_featured(cx);
            let alpha =
                (phase * FEATURE_S as f32 / 0.7).min(1.0).min(((1.0 - phase) * FEATURE_S as f32 / 0.4).min(1.0));
            draw_card(f, cx, r, e, alpha, "FEATURED ELEMENT");
        } else {
            draw_card(f, cx, r, featured(local_day(cx), 0), 1.0, "ELEMENT OF THE DAY");
        }
    }
}

/// A large tile, the facts beside it, and the atom's shells.
fn draw_card(f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle, e: &Element, alpha: f32, caption: &str) {
    let (c, u) = (cx.c(), cx.u);
    let a = alpha * cx.fade;
    if a <= 0.01 {
        return;
    }
    let t = tone(cx, e.category);
    // The tile.
    let side = r.height.min(r.width * 0.3);
    let tile = Rectangle { x: r.x, y: r.y + (r.height - side) / 2.0, width: side, height: side };
    f.fill_rectangle(tile.position(), tile.size(), color(t, 0.14 * a));
    glow_stroke(f, &Path::rectangle(tile.position(), tile.size()), t, 1.4 * u, a, cx.glow());
    let lab = |family: &str, w: Weight, size: f32, col: Rgba| Label {
        family: if family == "mono" { &cx.m.theme.fonts.mono } else { &cx.m.theme.fonts.sans },
        weight: w,
        size,
        tracking: 0.0,
        color: color(col, a),
    };
    lab("mono", Weight::Normal, side * 0.12, c.text).draw(
        f,
        &e.number.to_string(),
        Point::new(tile.x + side * 0.08, tile.y + side * 0.12),
        Anchor::Left,
    );
    lab("sans", Weight::Light, side * 0.42, c.text).draw(
        f,
        e.symbol,
        Point::new(tile.center_x(), tile.y + side * 0.48),
        Anchor::Center,
    );
    let name = lab("sans", Weight::Normal, side * 0.1, t.mix(c.text, 0.4));
    draw_clipped(f, &name, e.name, Point::new(tile.center_x(), tile.y + side * 0.76), side * 0.9, Anchor::Center);
    lab("mono", Weight::Light, side * 0.085, c.text_dim).draw(
        f,
        e.mass,
        Point::new(tile.center_x(), tile.y + side * 0.88),
        Anchor::Center,
    );

    // The atom, on the right.
    let shells = e.shells();
    let atom_r = (r.height * 0.48).min(r.width * 0.16);
    let atom = Point::new(r.x + r.width - atom_r - 4.0 * u, r.center_y());
    f.fill(&Path::circle(atom, atom_r * 0.09), color(t, a));
    crate::hud::radial_glow(f, atom, atom_r * 0.3, t, 0.5 * a);
    for (i, &n) in shells.iter().enumerate() {
        let rr = atom_r * (0.2 + 0.8 * (i as f32 + 1.0) / shells.len() as f32);
        f.stroke(&Path::circle(atom, rr), Stroke::default().with_color(color(c.secondary, 0.25 * a)).with_width(u));
        let speed = if cx.reduced_motion() { 0.0 } else { 0.5 / (i as f32 + 1.0) };
        let spin = cx.m.time * speed * if i % 2 == 0 { 1.0 } else { -1.0 };
        let dots = Path::new(|b| {
            for k in 0..n {
                let ang = spin + k as f32 / f32::from(n) * TAU;
                b.circle(Point::new(atom.x + rr * ang.cos(), atom.y + rr * ang.sin()), 1.8 * u);
            }
        });
        f.fill(&dots, color(c.primary, 0.9 * a));
    }

    // The facts between.
    let x = tile.x + side + 22.0 * u;
    let w = (atom.x - atom_r - 18.0 * u - x).max(40.0 * u);
    let mut y = r.y + r.height * 0.1;
    let small = |size: f32, col: Rgba| Label {
        family: &cx.m.theme.fonts.sans,
        weight: Weight::Medium,
        size: size * u,
        tracking: 0.28,
        color: color(col, a),
    };
    small(9.0, c.text_dim).draw(f, caption, Point::new(x, y), Anchor::Left);
    y += r.height * 0.16;
    let big = lab("sans", Weight::Light, 100.0, c.text);
    let size = fit(&big, e.name, w, r.height * 0.2);
    Label { size, ..big }.draw(f, e.name, Point::new(x, y), Anchor::Left);
    y += size * 0.75 + 4.0 * u;
    small(9.5, t).draw(
        f,
        &format!("{} · {}", e.number, e.category.name().to_uppercase()),
        Point::new(x, y),
        Anchor::Left,
    );
    let rows: [(&str, String); 5] = [
        ("ATOMIC MASS", e.mass.to_string()),
        ("AT 20 °C", e.state.name().to_string()),
        (
            "PERIOD · GROUP · BLOCK",
            format!("{} · {} · {}", e.period(), e.group().map_or("—".into(), |g| g.to_string()), e.block()),
        ),
        ("ELECTRONS", e.configuration()),
        ("SHELLS", shells.iter().map(u8::to_string).collect::<Vec<_>>().join(" · ")),
    ];
    let step = ((r.y + r.height - y) / (rows.len() as f32 + 0.3)).min(22.0 * u);
    for (k, v) in rows {
        y += step;
        if y > r.y + r.height {
            break;
        }
        small(8.5, c.text_dim).draw(f, k, Point::new(x, y), Anchor::Left);
        let val = lab("mono", Weight::Normal, (step * 0.62).min(13.0 * u), c.text);
        draw_clipped(f, &val, &v, Point::new(x + w, y), w * 0.6, Anchor::Right);
    }
    line(f, Point::new(x, r.y + r.height), Point::new(x + w, r.y + r.height), c.secondary, u, 0.0);
}
