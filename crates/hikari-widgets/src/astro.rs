//! The Sun, the Moon and the planets for any moment, worked out offline.
//!
//! Low-precision formulas, good to a fraction of a degree, which is plenty
//! for a dashboard: the Sun from the Astronomical Almanac's approximation,
//! the Moon from its main periodic terms, and the planets from JPL's
//! Keplerian elements for 1800–2050 (E. M. Standish).

use std::f64::consts::PI;

const DEG: f64 = PI / 180.0;
/// Julian day of 2000-01-01 12:00 UTC.
const J2000: f64 = 2_451_545.0;
/// One astronomical unit, in kilometres.
pub const AU_KM: f64 = 149_597_870.7;
/// The Moon's synodic month, in days.
pub const SYNODIC_MONTH: f64 = 29.530_589;

fn rev(x: f64) -> f64 {
    x.rem_euclid(360.0)
}

/// Degrees in -180..180.
fn wrap180(x: f64) -> f64 {
    let r = rev(x);
    if r > 180.0 { r - 360.0 } else { r }
}

/// Julian day for a Unix time in seconds.
pub fn julian_day(unix_s: f64) -> f64 {
    unix_s / 86_400.0 + 2_440_587.5
}

/// Unix time in seconds for a Julian day.
pub fn unix_time(jd: f64) -> f64 {
    (jd - 2_440_587.5) * 86_400.0
}

/// A direction on the sky.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Equatorial {
    /// Right ascension, degrees.
    pub ra: f64,
    /// Declination, degrees.
    pub dec: f64,
}

/// A point on the Earth, degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
}

fn obliquity(d: f64) -> f64 {
    23.439 - 0.000_000_36 * d
}

fn to_equatorial(lon: f64, lat: f64, d: f64) -> Equatorial {
    let e = obliquity(d) * DEG;
    let (l, b) = (lon * DEG, lat * DEG);
    let x = b.cos() * l.cos();
    let y = b.cos() * l.sin() * e.cos() - b.sin() * e.sin();
    let z = b.cos() * l.sin() * e.sin() + b.sin() * e.cos();
    Equatorial { ra: rev(y.atan2(x) / DEG), dec: z.atan2(x.hypot(y)) / DEG }
}

/// Greenwich mean sidereal time, degrees.
pub fn sidereal(jd: f64) -> f64 {
    rev(280.460_618_37 + 360.985_647_366_29 * (jd - J2000))
}

/// The point on the Earth with the body straight overhead.
pub fn overhead(eq: Equatorial, jd: f64) -> GeoPoint {
    GeoPoint { lat: eq.dec, lon: wrap180(eq.ra - sidereal(jd)) }
}

/// Height above the horizon, degrees, seen from `at`.
pub fn altitude(eq: Equatorial, jd: f64, at: GeoPoint) -> f64 {
    let h = (sidereal(jd) + at.lon - eq.ra) * DEG;
    let (phi, dec) = (at.lat * DEG, eq.dec * DEG);
    (phi.sin() * dec.sin() + phi.cos() * dec.cos() * h.cos()).asin() / DEG
}

// ------------------------------------------------------------------ Sun

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sun {
    /// Ecliptic longitude, degrees: 0 at the March equinox.
    pub longitude: f64,
    pub position: Equatorial,
    /// The Earth's distance from the Sun, AU.
    pub distance_au: f64,
    /// Apparent solar time minus mean time, minutes.
    pub equation_of_time_min: f64,
    /// The Earth's mean anomaly, degrees: 0 at perihelion.
    pub mean_anomaly: f64,
}

pub fn sun(jd: f64) -> Sun {
    let d = jd - J2000;
    let g = rev(357.529 + 0.985_600_28 * d);
    let q = rev(280.459 + 0.985_647_36 * d);
    let gr = g * DEG;
    let longitude = rev(q + 1.915 * gr.sin() + 0.020 * (2.0 * gr).sin());
    let distance_au = 1.000_14 - 0.016_71 * gr.cos() - 0.000_14 * (2.0 * gr).cos();
    let position = to_equatorial(longitude, 0.0, d);
    let equation_of_time_min = wrap180(q - position.ra) * 4.0;
    Sun { longitude, position, distance_au, equation_of_time_min, mean_anomaly: g }
}

/// The Earth's speed along its orbit, km/s.
pub fn orbital_speed_km_s(distance_au: f64) -> f64 {
    const GM_SUN: f64 = 1.327_124_400_18e11; // km³/s²
    let a = 1.000_001_018 * AU_KM;
    (GM_SUN * (2.0 / (distance_au * AU_KM) - 1.0 / a)).sqrt()
}

/// Sunrise, solar noon and sunset for the day containing `jd_noon` (a Julian
/// day near local noon), as Julian days.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DayLight {
    Normal {
        rise: f64,
        noon: f64,
        set: f64,
    },
    /// The Sun stays up all day.
    MidnightSun {
        noon: f64,
    },
    /// The Sun stays down all day.
    PolarNight {
        noon: f64,
    },
}

impl DayLight {
    /// Hours of daylight.
    pub fn length_h(&self) -> f64 {
        match self {
            DayLight::Normal { rise, set, .. } => (set - rise) * 24.0,
            DayLight::MidnightSun { .. } => 24.0,
            DayLight::PolarNight { .. } => 0.0,
        }
    }
}

/// Daylight at `at` on the UTC date of `jd`, shifted to the local day by
/// longitude. Two passes: the second uses the Sun at the first estimate.
pub fn daylight(jd: f64, at: GeoPoint) -> DayLight {
    let midnight = (jd - 0.5).floor() + 0.5;
    let mut noon = midnight + 0.5 - at.lon / 360.0;
    let mut cos_h = 0.0;
    for _ in 0..2 {
        let s = sun(noon);
        noon = midnight + 0.5 - at.lon / 360.0 - s.equation_of_time_min / 1440.0;
        let (phi, dec) = (at.lat * DEG, s.position.dec * DEG);
        cos_h = ((-0.833 * DEG).sin() - phi.sin() * dec.sin()) / (phi.cos() * dec.cos());
    }
    if cos_h < -1.0 {
        return DayLight::MidnightSun { noon };
    }
    if cos_h > 1.0 {
        return DayLight::PolarNight { noon };
    }
    let half = cos_h.acos() / DEG / 360.0;
    DayLight::Normal { rise: noon - half, noon, set: noon + half }
}

/// When the Sun next reaches ecliptic longitude `target` (degrees) after `jd`.
pub fn next_solar_longitude(jd: f64, target: f64) -> f64 {
    let ahead = rev(target - sun(jd).longitude);
    let mut t = jd + ahead / 0.985_6;
    for _ in 0..6 {
        t += wrap180(target - sun(t).longitude) / 0.985_6;
    }
    t
}

/// The next equinox or solstice after `jd`: its name for the northern
/// hemisphere, the southern one, and when.
pub fn next_season(jd: f64) -> (&'static str, &'static str, f64) {
    let names = [
        (0.0, "March equinox", "March equinox"),
        (90.0, "June solstice", "June solstice"),
        (180.0, "September equinox", "September equinox"),
        (270.0, "December solstice", "December solstice"),
    ];
    names
        .iter()
        .map(|&(l, n, s)| (n, s, next_solar_longitude(jd, l)))
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .expect("four seasons")
}

/// The season now, by hemisphere.
pub fn season(sun_longitude: f64, northern: bool) -> &'static str {
    let k = (rev(sun_longitude) / 90.0) as usize % 4;
    let north = ["Spring", "Summer", "Autumn", "Winter"][k];
    if northern { north } else { ["Autumn", "Winter", "Spring", "Summer"][k] }
}

// ------------------------------------------------------------------ Moon

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moon {
    pub longitude: f64,
    pub latitude: f64,
    pub position: Equatorial,
    pub distance_km: f64,
    /// Degrees east of the Sun: 0 new, 180 full.
    pub elongation: f64,
    /// Lit fraction of the disc, 0–1.
    pub illumination: f64,
    /// Days since new moon.
    pub age_days: f64,
}

impl Moon {
    pub fn waxing(&self) -> bool {
        self.elongation < 180.0
    }

    pub fn phase_name(&self) -> &'static str {
        let e = self.elongation;
        match e {
            e if !(6.0..354.0).contains(&e) => "New moon",
            e if e < 84.0 => "Waxing crescent",
            e if e < 96.0 => "First quarter",
            e if e < 174.0 => "Waxing gibbous",
            e if e < 186.0 => "Full moon",
            e if e < 264.0 => "Waning gibbous",
            e if e < 276.0 => "Last quarter",
            _ => "Waning crescent",
        }
    }
}

pub fn moon(jd: f64) -> Moon {
    let d = jd - J2000;
    let l = rev(218.316 + 13.176_396 * d);
    let mm = rev(134.963 + 13.064_993 * d) * DEG;
    let f = rev(93.272 + 13.229_350 * d) * DEG;
    let dd = rev(297.850 + 12.190_749 * d) * DEG;
    let ms = rev(357.529 + 0.985_600_28 * d) * DEG;
    let longitude = rev(l + 6.289 * mm.sin() - 1.274 * (mm - 2.0 * dd).sin() + 0.658 * (2.0 * dd).sin()
        - 0.186 * ms.sin()
        - 0.059 * (2.0 * mm - 2.0 * dd).sin()
        - 0.057 * (mm - 2.0 * dd + ms).sin()
        + 0.053 * (mm + 2.0 * dd).sin()
        + 0.046 * (2.0 * dd - ms).sin()
        + 0.041 * (mm - ms).sin()
        - 0.035 * dd.sin()
        - 0.031 * (mm + ms).sin()
        - 0.015 * (2.0 * f - 2.0 * dd).sin()
        + 0.011 * (mm - 4.0 * dd).sin());
    let latitude = 5.128 * f.sin()
        - 0.173 * (f - 2.0 * dd).sin()
        - 0.055 * (mm - f - 2.0 * dd).sin()
        - 0.046 * (mm + f - 2.0 * dd).sin()
        + 0.033 * (f + 2.0 * dd).sin()
        + 0.017 * (2.0 * mm + f).sin();
    let distance_km = 385_001.0 - 20_905.0 * mm.cos() - 3_699.0 * (2.0 * dd - mm).cos() - 2_956.0 * (2.0 * dd).cos();
    let elongation = rev(longitude - sun(jd).longitude);
    let illumination = (1.0 - (elongation * DEG).cos()) / 2.0;
    Moon {
        longitude,
        latitude,
        position: to_equatorial(longitude, latitude, d),
        distance_km,
        elongation,
        illumination,
        age_days: elongation / 360.0 * SYNODIC_MONTH,
    }
}

/// When the Moon is next `target` degrees east of the Sun (0 new, 180 full).
pub fn next_moon_phase(jd: f64, target: f64) -> f64 {
    let ahead = rev(target - moon(jd).elongation);
    let mut t = jd + ahead / 360.0 * SYNODIC_MONTH;
    for _ in 0..8 {
        t += wrap180(target - moon(t).elongation) / 360.0 * SYNODIC_MONTH;
    }
    t
}

// ------------------------------------------------------------------ Planets

#[derive(Debug, Clone, Copy, PartialEq)]
struct Elements {
    a: [f64; 2],
    e: [f64; 2],
    i: [f64; 2],
    l: [f64; 2],
    peri: [f64; 2],
    node: [f64; 2],
}

/// Standish's elements and their rates per century, valid 1800–2050.
const EARTH: Elements = Elements {
    a: [1.000_002_61, 0.000_005_62],
    e: [0.016_711_23, -0.000_043_92],
    i: [-0.000_015_31, -0.012_946_68],
    l: [100.464_571_66, 35_999.372_449_81],
    peri: [102.937_681_93, 0.323_273_64],
    node: [0.0, 0.0],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Planet {
    Mercury,
    Venus,
    Earth,
    Mars,
    Jupiter,
    Saturn,
    Uranus,
    Neptune,
}

impl Planet {
    pub const ALL: [Planet; 8] = [
        Planet::Mercury,
        Planet::Venus,
        Planet::Earth,
        Planet::Mars,
        Planet::Jupiter,
        Planet::Saturn,
        Planet::Uranus,
        Planet::Neptune,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Planet::Mercury => "Mercury",
            Planet::Venus => "Venus",
            Planet::Earth => "Earth",
            Planet::Mars => "Mars",
            Planet::Jupiter => "Jupiter",
            Planet::Saturn => "Saturn",
            Planet::Uranus => "Uranus",
            Planet::Neptune => "Neptune",
        }
    }

    /// Mean radius, km.
    pub fn radius_km(self) -> f64 {
        match self {
            Planet::Mercury => 2_439.7,
            Planet::Venus => 6_051.8,
            Planet::Earth => 6_371.0,
            Planet::Mars => 3_389.5,
            Planet::Jupiter => 69_911.0,
            Planet::Saturn => 58_232.0,
            Planet::Uranus => 25_362.0,
            Planet::Neptune => 24_622.0,
        }
    }

    fn elements(self) -> Elements {
        match self {
            Planet::Mercury => Elements {
                a: [0.387_099_27, 0.000_000_37],
                e: [0.205_635_93, 0.000_019_06],
                i: [7.004_979_02, -0.005_947_49],
                l: [252.250_323_50, 149_472.674_111_75],
                peri: [77.457_796_28, 0.160_476_89],
                node: [48.330_765_93, -0.125_340_81],
            },
            Planet::Venus => Elements {
                a: [0.723_335_66, 0.000_003_90],
                e: [0.006_776_72, -0.000_041_07],
                i: [3.394_676_05, -0.000_788_90],
                l: [181.979_099_50, 58_517.815_387_29],
                peri: [131.602_467_18, 0.002_683_29],
                node: [76.679_842_55, -0.277_694_18],
            },
            Planet::Earth => EARTH,
            Planet::Mars => Elements {
                a: [1.523_710_34, 0.000_018_47],
                e: [0.093_394_10, 0.000_078_82],
                i: [1.849_691_42, -0.008_131_31],
                l: [-4.553_432_05, 19_140.302_684_99],
                peri: [-23.943_629_59, 0.444_410_88],
                node: [49.559_538_91, -0.292_573_43],
            },
            Planet::Jupiter => Elements {
                a: [5.202_887_00, -0.000_116_07],
                e: [0.048_386_24, -0.000_132_53],
                i: [1.304_396_95, -0.001_837_14],
                l: [34.396_440_51, 3_034.746_127_75],
                peri: [14.728_479_83, 0.212_526_68],
                node: [100.473_909_09, 0.204_691_06],
            },
            Planet::Saturn => Elements {
                a: [9.536_675_94, -0.001_250_60],
                e: [0.053_861_79, -0.000_509_91],
                i: [2.485_991_87, 0.001_936_09],
                l: [49.954_244_23, 1_222.493_622_01],
                peri: [92.598_878_31, -0.418_972_16],
                node: [113.662_424_48, -0.288_677_94],
            },
            Planet::Uranus => Elements {
                a: [19.189_164_64, -0.001_961_76],
                e: [0.047_257_44, -0.000_043_97],
                i: [0.772_637_83, -0.002_429_39],
                l: [313.238_104_51, 428.482_027_85],
                peri: [170.954_276_30, 0.408_052_81],
                node: [74.016_925_03, 0.042_405_89],
            },
            Planet::Neptune => Elements {
                a: [30.069_922_76, 0.000_262_91],
                e: [0.008_590_48, 0.000_051_05],
                i: [1.770_043_47, 0.000_353_72],
                l: [-55.120_029_69, 218.459_453_25],
                peri: [44.964_762_27, -0.322_414_64],
                node: [131.784_225_74, -0.005_086_64],
            },
        }
    }

    /// Position around the Sun in the ecliptic frame, AU.
    pub fn heliocentric(self, jd: f64) -> [f64; 3] {
        let t = (jd - J2000) / 36_525.0;
        let el = self.elements();
        let at = |p: [f64; 2]| p[0] + p[1] * t;
        let (a, e, i, l, peri, node) = (at(el.a), at(el.e), at(el.i), at(el.l), at(el.peri), at(el.node));
        let w = (peri - node) * DEG;
        let m = wrap180(l - peri) * DEG;
        let mut ea = m + e * m.sin();
        for _ in 0..8 {
            ea -= (ea - e * ea.sin() - m) / (1.0 - e * ea.cos());
        }
        let xp = a * (ea.cos() - e);
        let yp = a * (1.0 - e * e).sqrt() * ea.sin();
        let (o, i) = (node * DEG, i * DEG);
        let x = (w.cos() * o.cos() - w.sin() * o.sin() * i.cos()) * xp
            + (-w.sin() * o.cos() - w.cos() * o.sin() * i.cos()) * yp;
        let y = (w.cos() * o.sin() + w.sin() * o.cos() * i.cos()) * xp
            + (-w.sin() * o.sin() + w.cos() * o.cos() * i.cos()) * yp;
        let z = w.sin() * i.sin() * xp + w.cos() * i.sin() * yp;
        [x, y, z]
    }
}

/// Where a planet is today, seen from the Sun and from the Earth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanetNow {
    pub planet: Planet,
    /// Heliocentric ecliptic longitude, degrees.
    pub longitude: f64,
    /// Distance from the Sun, AU.
    pub sun_au: f64,
    /// Distance from the Earth, AU (0 for the Earth).
    pub earth_au: f64,
    /// Angle from the Sun as seen from the Earth, degrees.
    pub elongation: f64,
    /// East of the Sun, so in the evening sky; west, in the morning sky.
    pub evening: bool,
    pub position: Equatorial,
}

impl PlanetNow {
    /// Where to look for it, or why not.
    pub fn visibility(&self) -> &'static str {
        let min = if self.planet == Planet::Mercury { 18.0 } else { 15.0 };
        match self.planet {
            Planet::Earth => "You are here",
            Planet::Uranus | Planet::Neptune if self.elongation >= min => "Telescope only",
            _ if self.elongation < min => "Lost in the Sun's glare",
            _ if self.elongation > 150.0 => "Up all night",
            _ if self.evening => "Evening sky",
            _ => "Morning sky",
        }
    }
}

pub fn planets(jd: f64) -> Vec<PlanetNow> {
    let earth = Planet::Earth.heliocentric(jd);
    let d = jd - J2000;
    let sun_lon = (-earth[1]).atan2(-earth[0]) / DEG;
    Planet::ALL
        .iter()
        .map(|&p| {
            let h = p.heliocentric(jd);
            let g = [h[0] - earth[0], h[1] - earth[1], h[2] - earth[2]];
            let earth_au = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
            let geo_lon = g[1].atan2(g[0]) / DEG;
            let geo_lat = g[2].atan2(g[0].hypot(g[1])) / DEG;
            let east = wrap180(geo_lon - sun_lon);
            let to_sun = [-earth[0], -earth[1], -earth[2]];
            let dot = g[0] * to_sun[0] + g[1] * to_sun[1] + g[2] * to_sun[2];
            let sun_dist = (to_sun[0].powi(2) + to_sun[1].powi(2) + to_sun[2].powi(2)).sqrt();
            let elongation =
                if p == Planet::Earth { 0.0 } else { (dot / (earth_au * sun_dist)).clamp(-1.0, 1.0).acos() / DEG };
            PlanetNow {
                planet: p,
                longitude: rev(h[1].atan2(h[0]) / DEG),
                sun_au: (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt(),
                earth_au: if p == Planet::Earth { 0.0 } else { earth_au },
                elongation,
                evening: east > 0.0,
                position: to_equatorial(geo_lon, geo_lat, d),
            }
        })
        .collect()
}

// ------------------------------------------------------------------ All at once

/// Daylight and heights where you are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Here {
    pub at: GeoPoint,
    pub daylight: DayLight,
    /// Hours of daylight yesterday, to say whether days are getting longer.
    pub daylight_yesterday_h: f64,
    /// Degrees above the horizon now.
    pub sun_altitude: f64,
    pub moon_altitude: f64,
}

/// The whole sky at one moment, for the dashboards.
#[derive(Debug, Clone, PartialEq)]
pub struct Sky {
    pub jd: f64,
    pub sun: Sun,
    pub moon: Moon,
    pub planets: Vec<PlanetNow>,
    /// Where the Sun and Moon are straight overhead.
    pub subsolar: GeoPoint,
    pub sublunar: GeoPoint,
    pub here: Option<Here>,
    /// The next equinox or solstice and when.
    pub next_season: (&'static str, f64),
    pub next_full_moon: f64,
    pub next_new_moon: f64,
    /// Days since the last perihelion.
    pub since_perihelion_days: f64,
}

impl Sky {
    pub fn at(unix_s: f64, here: Option<GeoPoint>) -> Self {
        let jd = julian_day(unix_s);
        let sun = sun(jd);
        let moon = moon(jd);
        let (name, _, when) = next_season(jd);
        let here = here.map(|at| {
            // The local day: shift by longitude so "today" is the place's own.
            let local = jd + at.lon / 360.0;
            Here {
                at,
                daylight: daylight(local, at),
                daylight_yesterday_h: daylight(local - 1.0, at).length_h(),
                sun_altitude: altitude(sun.position, jd, at),
                moon_altitude: altitude(moon.position, jd, at),
            }
        });
        Sky {
            jd,
            subsolar: overhead(sun.position, jd),
            sublunar: overhead(moon.position, jd),
            planets: planets(jd),
            here,
            next_season: (name, when),
            next_full_moon: next_moon_phase(jd, 180.0),
            next_new_moon: next_moon_phase(jd, 0.0),
            since_perihelion_days: sun.mean_anomaly / 0.985_600_28,
            sun,
            moon,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jd(y: i32, m: u32, d: u32, h: f64) -> f64 {
        // Fliegel–Van Flandern, for dates after 1900.
        let (y, m) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
        let a = y / 100;
        let b = 2 - a + a / 4;
        (365.25 * f64::from(y + 4716)).floor() + (30.6001 * f64::from(m + 1)).floor() + f64::from(d) + f64::from(b)
            - 1524.5
            + h / 24.0
    }

    #[test]
    fn the_whole_sky() {
        let unix = unix_time(jd(2026, 12, 13, 9.0));
        let sky = Sky::at(unix, Some(GeoPoint { lat: 51.45, lon: -2.59 }));
        let here = sky.here.unwrap();
        // Mid-December in Bristol: under eight hours of daylight, still shrinking.
        let len = here.daylight.length_h();
        assert!((7.5..8.0).contains(&len), "{len}");
        assert!(len < here.daylight_yesterday_h);
        assert_eq!(sky.next_season.0, "December solstice");
        assert!(sky.subsolar.lat < -23.0);
        assert!((330.0..350.0).contains(&sky.since_perihelion_days), "{}", sky.since_perihelion_days);
        assert_eq!(sky.planets.len(), 8);
    }

    #[test]
    fn julian_days() {
        assert!((jd(2000, 1, 1, 12.0) - J2000).abs() < 1e-9);
        assert!((julian_day(946_728_000.0) - J2000).abs() < 1e-9);
        assert!((unix_time(J2000) - 946_728_000.0).abs() < 1e-3);
    }

    #[test]
    fn the_sun() {
        // The June solstice of 2024 was 20 June 20:51 UTC.
        let s = sun(jd(2024, 6, 20, 20.85));
        assert!((s.longitude - 90.0).abs() < 0.05, "{}", s.longitude);
        assert!((s.position.dec - 23.44).abs() < 0.05);
        // Perihelion is early January: the Earth is closest then.
        assert!(sun(jd(2025, 1, 4, 0.0)).distance_au < 0.984);
        assert!(sun(jd(2025, 7, 4, 0.0)).distance_au > 1.016);
        // The equation of time peaks at about +16.4 minutes in early November.
        let eot = sun(jd(2025, 11, 3, 12.0)).equation_of_time_min;
        assert!((eot - 16.4).abs() < 0.5, "{eot}");
        let v = orbital_speed_km_s(1.0);
        assert!((v - 29.78).abs() < 0.05, "{v}");
    }

    #[test]
    fn seasons() {
        let (name, _, when) = next_season(jd(2024, 3, 1, 0.0));
        assert_eq!(name, "March equinox");
        // 20 March 2024 03:06 UTC.
        assert!((when - jd(2024, 3, 20, 3.1)).abs() < 0.05, "{}", when - jd(2024, 3, 20, 3.1));
        let (name, _, when) = next_season(jd(2026, 12, 13, 0.0));
        assert_eq!(name, "December solstice");
        // 21 December 2026 20:50 UTC.
        assert!((when - jd(2026, 12, 21, 20.83)).abs() < 0.05);
        assert_eq!(season(260.0, true), "Autumn");
        assert_eq!(season(260.0, false), "Spring");
    }

    #[test]
    fn sunrise_and_sunset() {
        // London on 21 June 2024: sunrise 04:43, sunset 21:21 BST (03:43, 20:21 UTC).
        let london = GeoPoint { lat: 51.5074, lon: -0.1278 };
        let DayLight::Normal { rise, set, .. } = daylight(jd(2024, 6, 21, 12.0), london) else { panic!() };
        let h = |t: f64| (t - jd(2024, 6, 21, 0.0)) * 24.0;
        assert!((h(rise) - (3.0 + 43.0 / 60.0)).abs() < 0.05, "{}", h(rise));
        assert!((h(set) - (20.0 + 21.0 / 60.0)).abs() < 0.05, "{}", h(set));
        let tromso = GeoPoint { lat: 69.65, lon: 18.96 };
        assert!(matches!(daylight(jd(2024, 6, 21, 12.0), tromso), DayLight::MidnightSun { .. }));
        assert!(matches!(daylight(jd(2024, 12, 21, 12.0), tromso), DayLight::PolarNight { .. }));
    }

    #[test]
    fn subsolar_point() {
        // Near noon UTC on an equinox, the Sun is overhead near 0°, 0°.
        let p = overhead(sun(jd(2024, 3, 20, 12.0)).position, jd(2024, 3, 20, 12.0));
        assert!(p.lat.abs() < 0.5 && p.lon.abs() < 3.0, "{p:?}");
    }

    #[test]
    fn the_moon() {
        // Full moon 15 November 2024 21:28 UTC; new moon 1 December 2024 06:21 UTC.
        let full = next_moon_phase(jd(2024, 11, 10, 0.0), 180.0);
        assert!((full - jd(2024, 11, 15, 21.47)).abs() < 0.1, "{}", (full - jd(2024, 11, 15, 21.47)) * 24.0);
        let new = next_moon_phase(jd(2024, 11, 20, 0.0), 0.0);
        assert!((new - jd(2024, 12, 1, 6.35)).abs() < 0.1, "{}", (new - jd(2024, 12, 1, 6.35)) * 24.0);
        let m = moon(full);
        assert!(m.illumination > 0.99 && m.phase_name() == "Full moon");
        assert_eq!(moon(jd(2024, 11, 9, 5.0)).phase_name(), "First quarter");
        assert!((356_000.0..407_000.0).contains(&m.distance_km));
    }

    #[test]
    fn the_planets() {
        let all = planets(jd(2024, 1, 1, 0.0));
        let earth = all.iter().find(|p| p.planet == Planet::Earth).unwrap();
        assert!((earth.sun_au - 0.983).abs() < 0.003);
        // Jupiter was at opposition on 7 December 2024: opposite the Sun.
        let jup = planets(jd(2024, 12, 7, 0.0)).into_iter().find(|p| p.planet == Planet::Jupiter).unwrap();
        assert!(jup.elongation > 175.0, "{}", jup.elongation);
        assert_eq!(jup.visibility(), "Up all night");
        // Venus reached greatest eastern elongation, 47.2°, on 10 January 2025.
        let venus = planets(jd(2025, 1, 10, 0.0)).into_iter().find(|p| p.planet == Planet::Venus).unwrap();
        assert!((venus.elongation - 47.2).abs() < 1.0 && venus.evening, "{}", venus.elongation);
        // Mars was closest on 12 January 2025, at 0.642 AU.
        let mars = planets(jd(2025, 1, 12, 0.0)).into_iter().find(|p| p.planet == Planet::Mars).unwrap();
        assert!((mars.earth_au - 0.642).abs() < 0.01, "{}", mars.earth_au);
    }
}
