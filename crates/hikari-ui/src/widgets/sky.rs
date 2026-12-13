//! Our planet and the solar system today: the globe, the Earth's facts, the
//! Moon, an orrery and the planets. All worked out from the clock.

use super::{Cx, Widget, draw_clipped, line, row};
use crate::hud::{self, Anchor, Label, color, glow_stroke};
use hikari_core::color::Rgba;
use hikari_widgets::astro::{AU_KM, DayLight, GeoPoint, Planet, Sky, orbital_speed_km_s, season, unix_time};
use hikari_widgets::world::{coastlines, land_dots, to_xyz};
use iced::font::Weight;
use iced::widget::canvas::{Frame, Path, Stroke};
use iced::{Point, Rectangle, Size};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

fn sky<'a>(cx: &'a Cx<'_, '_>, f: &mut Frame, r: Rectangle) -> Option<&'a Sky> {
    let s = cx.m.sky;
    if s.is_none() {
        cx.note(f, r, "WORKING OUT THE SKY…");
    }
    s
}

fn here(cx: &Cx<'_, '_>) -> Option<GeoPoint> {
    cx.m.setup.place.as_ref().map(|p| GeoPoint { lat: p.lat, lon: p.lon })
}

/// An orthographic view of the sphere, centred on `lon0`, tilted by `lat0`.
struct View {
    center: Point,
    radius: f32,
    lon0: f32,
    lat0: f32,
}

impl View {
    /// Screen point and depth (> 0 faces us) for a point on the unit sphere.
    fn project(&self, [x, y, z]: [f32; 3]) -> (Point, f32) {
        // Turn the globe so lon0 faces us, then tip it towards us by lat0.
        let (sl, cl) = (-self.lon0.to_radians()).sin_cos();
        let (x1, y1) = (x * cl - y * sl, x * sl + y * cl);
        let (st, ct) = self.lat0.to_radians().sin_cos();
        let depth = x1 * ct + z * st;
        let up = -x1 * st + z * ct;
        (Point::new(self.center.x + self.radius * y1, self.center.y - self.radius * up), depth)
    }
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub struct Globe;
/// The globe's centre and radius in its cell.
fn globe_disc(r: Rectangle, u: f32) -> (Point, f32) {
    let label_room = 46.0 * u;
    let radius = (r.width.min(r.height - label_room) / 2.0 * 0.82).max(10.0);
    (Point::new(r.center_x(), r.y + (r.height - label_room) / 2.0), radius)
}

impl Widget for Globe {
    fn name(&self) -> &'static str {
        "globe"
    }
    /// The atmosphere, the disc and its rim do not turn.
    fn still(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let (c, u, a) = (cx.c(), cx.u, cx.fade);
        let (center, radius) = globe_disc(r, u);
        hud::radial_glow(f, center, radius * 1.18, c.secondary, 0.35 * a * cx.glow().min(1.5));
        f.fill(&Path::circle(center, radius), color(c.background.mix(c.secondary, 0.06), 0.92 * a));
        glow_stroke(f, &Path::circle(center, radius), c.secondary, 1.2 * u, 0.6 * a, cx.glow() * 0.5);
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, r: Rectangle) {
        let Some(s) = sky(cx, f, r) else { return };
        let (c, u, a) = (cx.c(), cx.u, cx.fade);
        let (center, radius) = globe_disc(r, u);
        let home = here(cx);
        let lon0 = if cx.reduced_motion() {
            home.map_or(s.subsolar.lon, |h| h.lon) as f32
        } else {
            // A full turn every three minutes, starting over you.
            home.map_or(0.0, |h| h.lon) as f32 + cx.m.time * 2.0
        };
        let view = View { center, radius, lon0, lat0: 18.0 };
        let sun = to_xyz((s.subsolar.lon as f32, s.subsolar.lat as f32));

        // The day side, lit from the Sun's direction.
        let (sp, sd) = view.project(sun);
        if sd > -0.3 {
            let lit = Point::new(center.x + (sp.x - center.x) * 0.45, center.y + (sp.y - center.y) * 0.45);
            hud::radial_glow(f, lit, radius * 1.05, c.primary, 0.22 * a * (sd + 0.3).min(1.0));
        }

        // Graticule every 30°.
        let grid = Path::new(|b| {
            for lon in (-180..180).step_by(30) {
                let mut pen = false;
                for k in 0..=72 {
                    let lat = -90.0 + k as f32 * 2.5;
                    let (p, d) = view.project(to_xyz((lon as f32, lat)));
                    if d > 0.0 {
                        if pen {
                            b.line_to(p)
                        } else {
                            b.move_to(p)
                        }
                        pen = true;
                    } else {
                        pen = false;
                    }
                }
            }
            for lat in (-60..=60).step_by(30) {
                let mut pen = false;
                for k in 0..=144 {
                    let lon = -180.0 + k as f32 * 2.5;
                    let (p, d) = view.project(to_xyz((lon, lat as f32)));
                    if d > 0.0 {
                        if pen {
                            b.line_to(p)
                        } else {
                            b.move_to(p)
                        }
                        pen = true;
                    } else {
                        pen = false;
                    }
                }
            }
        });
        f.stroke(&grid, Stroke::default().with_color(color(c.grid, 0.14 * a)).with_width(0.8 * u));

        // Land as dots: bright by day, dim by night, with a soft twilight.
        let dot = (radius / 230.0 * 1.25).max(0.7);
        let mut bands: [Vec<Point>; 4] = Default::default();
        for &(lon, lat) in land_dots() {
            let v = to_xyz((lon, lat));
            let (p, d) = view.project(v);
            if d <= 0.05 {
                continue;
            }
            let light = dot3(v, sun);
            let band = match light {
                l if l > 0.12 => 3,
                l if l > 0.0 => 2,
                l if l > -0.12 => 1,
                _ => 0,
            };
            bands[band].push(p);
        }
        for (i, pts) in bands.iter().enumerate() {
            let (tone, alpha) = match i {
                3 => (c.primary, 0.85),
                2 => (c.primary.mix(c.secondary, 0.5), 0.6),
                1 => (c.secondary, 0.4),
                _ => (c.secondary, 0.26),
            };
            // Squares: at this size they read as dots, and cost a fraction
            // of a circle to draw.
            let side = Size::new(dot * 1.8, dot * 1.8);
            let fill = color(tone, alpha * a);
            if cx.software {
                let path = Path::new(|b| {
                    for p in pts {
                        b.rectangle(Point::new(p.x - dot * 0.9, p.y - dot * 0.9), side);
                    }
                });
                f.fill(&path, fill);
            } else {
                for p in pts {
                    f.fill_rectangle(Point::new(p.x - dot * 0.9, p.y - dot * 0.9), side, fill);
                }
            }
        }
        // Coastlines, faintly.
        let coast = Path::new(|b| {
            for l in coastlines() {
                let mut pen = false;
                for &pt in l {
                    let (p, d) = view.project(to_xyz(pt));
                    if d > 0.0 {
                        if pen {
                            b.line_to(p)
                        } else {
                            b.move_to(p)
                        }
                        pen = true;
                    } else {
                        pen = false;
                    }
                }
            }
        });
        f.stroke(&coast, Stroke::default().with_color(color(c.secondary, 0.3 * a)).with_width(0.8 * u));

        // The terminator: the great circle where the Sun is on the horizon.
        let (e1, e2) = basis(sun);
        let term = Path::new(|b| {
            let mut pen = false;
            for k in 0..=180 {
                let t = k as f32 / 180.0 * TAU;
                let v = [
                    e1[0] * t.cos() + e2[0] * t.sin(),
                    e1[1] * t.cos() + e2[1] * t.sin(),
                    e1[2] * t.cos() + e2[2] * t.sin(),
                ];
                let (p, d) = view.project(v);
                if d > 0.0 {
                    if pen {
                        b.line_to(p)
                    } else {
                        b.move_to(p)
                    }
                    pen = true;
                } else {
                    pen = false;
                }
            }
        });
        glow_stroke(f, &term, c.warning, 1.1 * u, 0.55 * a, cx.glow() * 0.6);
        // A slowly turning ring of ticks around the globe.
        let spin = if cx.reduced_motion() { 0.0 } else { -cx.m.time * 0.05 };
        let ticks =
            hud::ticks(center, radius * 1.06, radius * 1.09, 120, spin, |i| if i % 10 == 0 { 1.0 } else { 0.45 });
        f.stroke(&ticks, Stroke::default().with_color(color(c.secondary, 0.35 * a)).with_width(u));

        // The Sun and the Moon overhead, and you.
        let mark = |f: &mut Frame, ll: GeoPoint, tone: Rgba, radius: f32, label: &str| {
            let (p, d) = view.project(to_xyz((ll.lon as f32, ll.lat as f32)));
            if d > 0.0 {
                hud::radial_glow(f, p, radius * 3.0, tone, 0.6 * a);
                f.fill(&Path::circle(p, radius), color(tone, a));
                cx.micro(8.0, tone, 0.95).draw(f, label, Point::new(p.x + radius + 6.0 * u, p.y), Anchor::Left);
            }
        };
        mark(f, s.subsolar, c.warning, 4.0 * u, "SUN");
        mark(f, s.sublunar, c.text, 3.0 * u, "MOON");
        if let Some(h) = home {
            let (p, d) = view.project(to_xyz((h.lon as f32, h.lat as f32)));
            if d > 0.0 {
                let pulse = if cx.reduced_motion() { 0.5 } else { (cx.m.time * 0.8).fract() };
                f.stroke(
                    &Path::circle(p, (4.0 + 14.0 * pulse) * u),
                    Stroke::default().with_color(color(c.primary, (1.0 - pulse) * a)).with_width(1.2 * u),
                );
                f.fill(&Path::circle(p, 3.0 * u), color(c.primary, a));
                let name =
                    cx.m.setup
                        .place
                        .as_ref()
                        .map_or("YOU".to_string(), |p| p.name.split(',').next().unwrap_or("YOU").trim().to_uppercase());
                cx.micro(8.5, c.primary, 1.0).draw(f, &name, Point::new(p.x + 10.0 * u, p.y - 10.0 * u), Anchor::Left);
            }
        }

        // Beneath: where the Sun and Moon are overhead.
        let y = r.y + r.height - 46.0 * u * 0.55;
        let deg = |g: GeoPoint| {
            format!(
                "{:.1}°{} {:.1}°{}",
                g.lat.abs(),
                if g.lat >= 0.0 { "N" } else { "S" },
                g.lon.abs(),
                if g.lon >= 0.0 { "E" } else { "W" }
            )
        };
        let left = format!("SUN OVERHEAD  {}", deg(s.subsolar));
        let right = format!("MOON OVERHEAD  {}", deg(s.sublunar));
        cx.micro(9.0, c.warning, 0.9).draw(f, &left, Point::new(center.x - 14.0 * u, y), Anchor::Right);
        cx.micro(9.0, c.text, 0.8).draw(f, &right, Point::new(center.x + 14.0 * u, y), Anchor::Left);
    }
}

/// Two unit vectors at right angles to `n` and each other.
fn basis(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let a = if n[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let cross =
        |p: [f32; 3], q: [f32; 3]| [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]];
    let norm = |v: [f32; 3]| {
        let l = dot3(v, v).sqrt().max(1e-6);
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let e1 = norm(cross(n, a));
    (e1, norm(cross(n, e1)))
}

fn hm(hours: f64) -> String {
    let m = (hours * 60.0).round() as i64;
    format!("{}h {:02}m", m / 60, m % 60)
}

pub struct Earth;
impl Widget for Earth {
    fn name(&self) -> &'static str {
        "earth"
    }
    fn title(&self) -> Option<&'static str> {
        Some("EARTH TODAY")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sky(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let mut y = b.y + 6.0 * u;
        // A 24-hour strip with the daylight lit and now marked.
        if let Some(h) = &s.here {
            let strip = Rectangle { x: b.x, y, width: b.width, height: 12.0 * u };
            let day0 = cx.m.unix - f64::from(cx.m.clock.day_fraction) * 86_400.0;
            let frac = |jd: f64| ((unix_time(jd) - day0) / 86_400.0).clamp(0.0, 1.0) as f32;
            f.fill_rectangle(strip.position(), strip.size(), color(c.secondary, 0.1 * cx.fade));
            let (from, to) = match h.daylight {
                DayLight::Normal { rise, set, .. } => (frac(rise), frac(set)),
                DayLight::MidnightSun { .. } => (0.0, 1.0),
                DayLight::PolarNight { .. } => (0.0, 0.0),
            };
            if to > from {
                f.fill_rectangle(
                    iced::Point::new(strip.x + strip.width * from, strip.y),
                    iced::Size::new(strip.width * (to - from), strip.height),
                    color(c.primary, 0.55 * cx.fade),
                );
            }
            let nx = strip.x + strip.width * cx.m.clock.day_fraction;
            glow_stroke(
                f,
                &Path::line(Point::new(nx, strip.y - 4.0 * u), Point::new(nx, strip.y + strip.height + 4.0 * u)),
                c.text,
                1.5 * u,
                cx.fade,
                cx.glow(),
            );
            y += strip.height + 24.0 * u;
            let len = h.daylight.length_h();
            let delta = (len - h.daylight_yesterday_h) * 60.0;
            let trend = if delta.abs() < 0.05 {
                "same as yesterday".to_string()
            } else {
                format!(
                    "{}{:.0}m {:02.0}s vs yesterday",
                    if delta > 0.0 { "+" } else { "−" },
                    delta.abs().trunc(),
                    (delta.abs().fract() * 60.0).round()
                )
            };
            let big = cx.mono(Weight::Light, 28.0, c.text, 1.0);
            let w = big.draw(f, &hm(len), Point::new(b.x, y), Anchor::Left);
            cx.micro(8.5, c.text_dim, 1.0).draw(
                f,
                "OF DAYLIGHT",
                Point::new(b.x + w + 10.0 * u, y - 6.0 * u),
                Anchor::Left,
            );
            cx.micro(8.5, if delta >= 0.0 { c.primary } else { c.secondary }, 1.0).draw(
                f,
                &trend.to_uppercase(),
                Point::new(b.x + w + 10.0 * u, y + 8.0 * u),
                Anchor::Left,
            );
            y += 30.0 * u;
            match h.daylight {
                DayLight::Normal { rise, noon, set } => {
                    let cols = [("SUNRISE", rise), ("SOLAR NOON", noon), ("SUNSET", set)];
                    let w = b.width / 3.0;
                    for (i, (k, jd)) in cols.iter().enumerate() {
                        let x = b.x + w * i as f32;
                        cx.micro(8.5, c.text_dim, 1.0).draw(f, k, Point::new(x, y), Anchor::Left);
                        cx.mono(Weight::Normal, 15.0, c.text, 1.0).draw(
                            f,
                            &cx.time_of_day(unix_time(*jd)),
                            Point::new(x, y + 18.0 * u),
                            Anchor::Left,
                        );
                    }
                }
                DayLight::MidnightSun { .. } => {
                    cx.micro(9.0, c.primary, 1.0).draw(
                        f,
                        "THE SUN DOES NOT SET TODAY",
                        Point::new(b.x, y + 8.0 * u),
                        Anchor::Left,
                    );
                }
                DayLight::PolarNight { .. } => {
                    cx.micro(9.0, c.secondary, 1.0).draw(
                        f,
                        "THE SUN DOES NOT RISE TODAY",
                        Point::new(b.x, y + 8.0 * u),
                        Anchor::Left,
                    );
                }
            }
            y += 46.0 * u;
            let alt = h.sun_altitude;
            let where_ = if alt > 0.0 { format!("{alt:.1}° up") } else { format!("{:.1}° below the horizon", -alt) };
            row(f, cx, b.x, y, b.width, "SUN NOW", &where_, if alt > 0.0 { c.warning } else { c.text_dim });
            y += 22.0 * u;
        } else {
            cx.note(
                f,
                Rectangle { y, height: 40.0 * u, ..b },
                "SET YOUR LOCATION IN SYSTEM.TOML FOR DAYLIGHT WHERE YOU ARE",
            );
            y += 44.0 * u;
        }
        let north = here(cx).is_none_or(|h| h.lat >= 0.0);
        let (name, when) = s.next_season;
        let days = (when - s.jd).max(0.0);
        let rows: Vec<(&str, String, Rgba)> = vec![
            (
                "SEASON",
                format!(
                    "{} · {name} in {}",
                    season(s.sun.longitude, north),
                    if days < 1.0 { "under a day".into() } else { format!("{days:.0} days") }
                ),
                c.text,
            ),
            (
                "DISTANCE TO THE SUN",
                format!("{:.4} AU · {:.1}M km", s.sun.distance_au, s.sun.distance_au * AU_KM / 1e6),
                c.text,
            ),
            ("SPEED AROUND THE SUN", format!("{:.2} km/s", orbital_speed_km_s(s.sun.distance_au)), c.text),
            (
                "PERIHELION",
                {
                    let since = s.since_perihelion_days;
                    let next = 365.256 - since;
                    if since < next { format!("{since:.0} days ago") } else { format!("in {next:.0} days") }
                },
                c.text,
            ),
        ];
        for (k, v, t) in rows {
            if y + 10.0 * u > b.y + b.height {
                break;
            }
            row(f, cx, b.x, y, b.width, k, &v, t);
            y += 22.0 * u;
        }
    }
}

pub struct MoonPhase;
impl Widget for MoonPhase {
    fn name(&self) -> &'static str {
        "moon"
    }
    fn title(&self) -> Option<&'static str> {
        Some("THE MOON")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sky(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let m = &s.moon;
        let rows_h = 4.0 * 21.0 * u + 30.0 * u;
        let radius = ((b.height - rows_h) / 2.0 * 0.8).min(b.width * 0.3).max(8.0);
        let center = Point::new(b.center_x(), b.y + radius * 1.15);
        // Earthshine on the dark side, then the lit part.
        hud::radial_glow(f, center, radius * 1.5, c.primary, 0.25 * cx.fade * m.illumination as f32);
        f.fill(&Path::circle(center, radius), color(c.text_dim, 0.14 * cx.fade));
        let waxing = m.waxing();
        let e = if waxing { m.elongation } else { 360.0 - m.elongation } as f32;
        let k = e.to_radians().cos();
        let side = if waxing { 1.0 } else { -1.0 };
        // In the southern hemisphere the Moon is seen the other way up.
        let side = if here(cx).is_some_and(|h| h.lat < 0.0) { -side } else { side };
        let lit = Path::new(|p| {
            let n = 48;
            for i in 0..=n {
                let t = -FRAC_PI_2 + PI * i as f32 / n as f32;
                let pt = Point::new(center.x + side * radius * t.cos(), center.y + radius * t.sin());
                if i == 0 { p.move_to(pt) } else { p.line_to(pt) }
            }
            for i in (0..=n).rev() {
                let t = -FRAC_PI_2 + PI * i as f32 / n as f32;
                p.line_to(Point::new(center.x + side * radius * k * t.cos(), center.y + radius * t.sin()));
            }
            p.close();
        });
        f.fill(&lit, color(c.primary.mix(c.text, 0.4), 0.92 * cx.fade));
        // A few maria, faintly, so it reads as the Moon.
        for (dx, dy, rr) in [(-0.25, -0.2, 0.2), (0.15, -0.3, 0.14), (0.2, 0.15, 0.22), (-0.1, 0.35, 0.12)] {
            f.fill(
                &Path::circle(Point::new(center.x + dx * radius, center.y + dy * radius), rr * radius),
                color(c.background, 0.12 * cx.fade),
            );
        }
        glow_stroke(f, &Path::circle(center, radius), c.text, 0.8 * u, 0.3 * cx.fade, 0.0);

        let mut y = center.y + radius + 22.0 * u;
        let name = Label { tracking: 0.3, ..cx.micro(12.0, c.text, 1.0) };
        name.draw(f, &m.phase_name().to_uppercase(), Point::new(b.center_x(), y), Anchor::Center);
        y += 22.0 * u;
        let rows = [
            ("LIT", format!("{:.0}% · day {:.1}", m.illumination * 100.0, m.age_days)),
            (
                "NEXT FULL",
                format!(
                    "{} {}",
                    cx.short_date(unix_time(s.next_full_moon)),
                    cx.time_of_day(unix_time(s.next_full_moon))
                ),
            ),
            (
                "NEXT NEW",
                format!("{} {}", cx.short_date(unix_time(s.next_new_moon)), cx.time_of_day(unix_time(s.next_new_moon))),
            ),
            ("DISTANCE", format!("{} km", thousands(m.distance_km.round() as u64))),
        ];
        for (k, v) in rows {
            if y > b.y + b.height {
                break;
            }
            row(f, cx, b.x, y, b.width, k, &v, c.text);
            y += 21.0 * u;
        }
    }
}

pub struct SolarSystem;
impl Widget for SolarSystem {
    fn name(&self) -> &'static str {
        "solar-system"
    }
    fn title(&self) -> Option<&'static str> {
        Some("THE SOLAR SYSTEM TODAY")
    }
    /// The Sun, the orbits and the equinox line stay put.
    fn still(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let (c, u) = (cx.c(), cx.u);
        let (center, outer, inner) = orrery(b, u);
        hud::radial_glow(f, center, inner * 1.6, c.warning, 0.8 * cx.fade);
        f.fill(&Path::circle(center, inner * 0.38), color(c.warning, cx.fade));
        // The direction of the March equinox, the zero of the longitudes.
        line(f, center, Point::new(center.x + outer + 12.0 * u, center.y), c.secondary, 0.8 * u, 0.25 * cx.fade);
        cx.micro(7.5, c.text_dim, 0.8).draw(f, "0°", Point::new(center.x + outer + 14.0 * u, center.y), Anchor::Left);
        for (i, planet) in Planet::ALL.iter().enumerate() {
            let rr = inner + (outer - inner) * (i as f32 + 1.0) / 8.0;
            let is_earth = *planet == Planet::Earth;
            f.stroke(
                &Path::circle(center, rr),
                Stroke::default()
                    .with_color(color(
                        if is_earth { c.primary } else { c.secondary },
                        if is_earth { 0.4 } else { 0.18 } * cx.fade,
                    ))
                    .with_width(u),
            );
        }
        cx.micro(7.5, c.text_dim, 0.7).draw(
            f,
            "ORBITS NOT TO SCALE · 0° IS THE MARCH EQUINOX",
            Point::new(b.x, b.y + b.height - 4.0 * u),
            Anchor::Left,
        );
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sky(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let (center, outer, inner) = orrery(b, u);
        let spin = if cx.reduced_motion() { 0.0 } else { cx.m.time * 0.02 };
        let ring =
            hud::ticks(center, outer + 6.0 * u, outer + 10.0 * u, 72, spin, |i| if i % 6 == 0 { 1.0 } else { 0.4 });
        f.stroke(&ring, Stroke::default().with_color(color(c.secondary, 0.3 * cx.fade)).with_width(u));
        for (i, p) in s.planets.iter().enumerate() {
            let rr = inner + (outer - inner) * (i as f32 + 1.0) / 8.0;
            let is_earth = p.planet == Planet::Earth;
            // Counter-clockwise from the right, as seen from the north.
            let ang = -(p.longitude as f32).to_radians();
            let pt = hud::polar(center, rr, ang);
            let tone = if is_earth { c.primary } else { c.series(i) };
            let size = (2.4 + (p.planet.radius_km() as f32 / 69_911.0).sqrt() * 4.5) * u;
            hud::radial_glow(f, pt, size * 3.0, tone, 0.5 * cx.fade);
            f.fill(&Path::circle(pt, size), color(tone, cx.fade));
            let label = cx.micro(8.0, tone, if is_earth { 1.0 } else { 0.85 });
            let name = p.planet.name().to_uppercase();
            // Outward, unless that runs off the panel.
            let wide = label.width(&name) + size + 5.0 * u;
            let right = (ang.cos() >= 0.0 && pt.x + wide < b.x + b.width) || pt.x - wide < b.x;
            let off = if right { size + 5.0 * u } else { -(size + 5.0 * u) };
            label.draw(f, &name, Point::new(pt.x + off, pt.y), if right { Anchor::Left } else { Anchor::Right });
        }
    }
}

/// The orrery's centre, outermost orbit and the Sun's room.
fn orrery(b: Rectangle, u: f32) -> (Point, f32, f32) {
    let outer = (b.width.min(b.height) / 2.0 - 16.0 * u).max(20.0);
    (b.center(), outer, outer * 0.16)
}

pub struct Planets;
impl Widget for Planets {
    fn name(&self) -> &'static str {
        "planets"
    }
    fn title(&self) -> Option<&'static str> {
        Some("THE PLANETS FROM EARTH")
    }
    fn draw(&self, f: &mut Frame, cx: &Cx<'_, '_>, b: Rectangle) {
        let Some(s) = sky(cx, f, b) else { return };
        let (c, u) = (cx.c(), cx.u);
        let others: Vec<_> = s.planets.iter().enumerate().filter(|(_, p)| p.planet != Planet::Earth).collect();
        let step = (b.height / others.len() as f32).min(60.0 * u);
        for (k, (i, p)) in others.iter().enumerate() {
            let y = b.y + step * (k as f32 + 0.5);
            let tone = c.series(*i);
            f.fill(&Path::circle(Point::new(b.x + 5.0 * u, y - 7.0 * u), 3.5 * u), color(tone, cx.fade));
            cx.micro(10.0, c.text, 1.0).draw(
                f,
                &p.planet.name().to_uppercase(),
                Point::new(b.x + 16.0 * u, y - 7.0 * u),
                Anchor::Left,
            );
            let vis = p.visibility();
            let good = matches!(vis, "Evening sky" | "Morning sky" | "Up all night");
            let vis_label = cx.micro(8.5, if good { c.primary } else { c.text_dim }, 1.0);
            draw_clipped(
                f,
                &vis_label,
                &vis.to_uppercase(),
                Point::new(b.x + b.width, y - 7.0 * u),
                b.width * 0.5,
                Anchor::Right,
            );
            let light_min = p.earth_au * AU_KM / 299_792.458 / 60.0;
            let detail = format!(
                "{:.2} AU · {:.0}M km · light {} · {:.0}° from the Sun",
                p.earth_au,
                p.earth_au * AU_KM / 1e6,
                if light_min < 60.0 { format!("{light_min:.1} min") } else { format!("{:.1} h", light_min / 60.0) },
                p.elongation
            );
            let d = cx.mono(Weight::Light, 11.0, c.text_dim, 1.0);
            draw_clipped(f, &d, &detail, Point::new(b.x + 16.0 * u, y + 9.0 * u), b.width - 16.0 * u, Anchor::Left);
        }
    }
}

/// 404612 → "404,612".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn thousands() {
        assert_eq!(super::thousands(404_612), "404,612");
        assert_eq!(super::thousands(999), "999");
        assert_eq!(super::thousands(1_000), "1,000");
    }
}
