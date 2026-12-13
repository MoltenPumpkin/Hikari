//! The Earth's outline, from Natural Earth's 1:110m data (public domain).

use std::sync::OnceLock;

/// A longitude and latitude, degrees.
pub type LonLat = (f32, f32);

fn parse_points(line: &str) -> impl Iterator<Item = LonLat> + '_ {
    line.split_whitespace().filter_map(|p| {
        let (lon, lat) = p.split_once(',')?;
        Some((lon.parse::<f32>().ok()? / 10.0, lat.parse::<f32>().ok()? / 10.0))
    })
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty())
}

/// Every coastline, as lines of points.
pub fn coastlines() -> &'static [Vec<LonLat>] {
    static DATA: OnceLock<Vec<Vec<LonLat>>> = OnceLock::new();
    DATA.get_or_init(|| lines(include_str!("../data/coastlines.txt")).map(|l| parse_points(l).collect()).collect())
}

/// Points on land about 1.5° apart, evenly spread over the sphere.
pub fn land_dots() -> &'static [LonLat] {
    static DATA: OnceLock<Vec<LonLat>> = OnceLock::new();
    DATA.get_or_init(|| lines(include_str!("../data/land-dots.txt")).flat_map(parse_points).collect())
}

/// A point on the unit sphere: x towards 0°E on the equator, y towards 90°E,
/// z towards the North Pole.
pub fn to_xyz((lon, lat): LonLat) -> [f32; 3] {
    let (lo, la) = (lon.to_radians(), lat.to_radians());
    [la.cos() * lo.cos(), la.cos() * lo.sin(), la.sin()]
}

/// A city for the world clocks: name, IANA zone, longitude, latitude.
pub const CITIES: &[(&str, &str, f32, f32)] = &[
    ("Honolulu", "Pacific/Honolulu", -157.86, 21.31),
    ("Anchorage", "America/Anchorage", -149.90, 61.22),
    ("Los Angeles", "America/Los_Angeles", -118.24, 34.05),
    ("Vancouver", "America/Vancouver", -123.12, 49.28),
    ("Denver", "America/Denver", -104.99, 39.74),
    ("Mexico City", "America/Mexico_City", -99.13, 19.43),
    ("Chicago", "America/Chicago", -87.63, 41.88),
    ("New York", "America/New_York", -74.01, 40.71),
    ("Toronto", "America/Toronto", -79.38, 43.65),
    ("Bogotá", "America/Bogota", -74.07, 4.71),
    ("Halifax", "America/Halifax", -63.57, 44.65),
    ("São Paulo", "America/Sao_Paulo", -46.63, -23.55),
    ("Buenos Aires", "America/Argentina/Buenos_Aires", -58.38, -34.60),
    ("Reykjavík", "Atlantic/Reykjavik", -21.94, 64.15),
    ("London", "Europe/London", -0.13, 51.51),
    ("Lagos", "Africa/Lagos", 3.38, 6.52),
    ("Paris", "Europe/Paris", 2.35, 48.86),
    ("Berlin", "Europe/Berlin", 13.40, 52.52),
    ("Rome", "Europe/Rome", 12.50, 41.90),
    ("Cairo", "Africa/Cairo", 31.24, 30.04),
    ("Johannesburg", "Africa/Johannesburg", 28.05, -26.20),
    ("Athens", "Europe/Athens", 23.73, 37.98),
    ("Istanbul", "Europe/Istanbul", 28.98, 41.01),
    ("Moscow", "Europe/Moscow", 37.62, 55.76),
    ("Nairobi", "Africa/Nairobi", 36.82, -1.29),
    ("Dubai", "Asia/Dubai", 55.27, 25.20),
    ("Karachi", "Asia/Karachi", 67.01, 24.86),
    ("Mumbai", "Asia/Kolkata", 72.88, 19.08),
    ("Kathmandu", "Asia/Kathmandu", 85.32, 27.72),
    ("Dhaka", "Asia/Dhaka", 90.41, 23.81),
    ("Bangkok", "Asia/Bangkok", 100.50, 13.76),
    ("Singapore", "Asia/Singapore", 103.82, 1.35),
    ("Hong Kong", "Asia/Hong_Kong", 114.17, 22.32),
    ("Shanghai", "Asia/Shanghai", 121.47, 31.23),
    ("Seoul", "Asia/Seoul", 126.98, 37.57),
    ("Tokyo", "Asia/Tokyo", 139.69, 35.69),
    ("Sydney", "Australia/Sydney", 151.21, -33.87),
    ("Auckland", "Pacific/Auckland", 174.76, -36.85),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_loads() {
        assert!(coastlines().len() > 100);
        assert!(coastlines().iter().all(|l| l.len() >= 2));
        let dots = land_dots();
        // Land is about 29% of the surface; at 1.5° spacing that is ~5,300 dots.
        assert!((4_500..6_500).contains(&dots.len()), "{}", dots.len());
        assert!(dots.iter().all(|&(lon, lat)| (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat)));
        // Some land near London, none in the middle of the Pacific.
        let near = |lon: f32, lat: f32| dots.iter().any(|d| (d.0 - lon).abs() < 2.0 && (d.1 - lat).abs() < 2.0);
        assert!(near(-0.1, 51.5));
        assert!(!near(-150.0, 0.0));
    }

    #[test]
    fn sphere_points() {
        let [x, y, z] = to_xyz((90.0, 0.0));
        assert!(x.abs() < 1e-6 && (y - 1.0).abs() < 1e-6 && z.abs() < 1e-6);
        assert!((to_xyz((0.0, 90.0))[2] - 1.0).abs() < 1e-6);
    }
}
