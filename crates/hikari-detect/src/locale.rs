//! Language, clock format, measurement units and time zone.

use crate::host::Host;
use hikari_core::profile::{LocaleInfo, TemperatureUnit, Units};

/// Regions that use a 12-hour clock by default.
const TWELVE_HOUR: &[&str] = &["US", "CA", "AU", "NZ", "IN", "PH", "PK", "BD", "EG", "SA", "MY", "CO", "JO"];
/// Regions that use US customary units.
const IMPERIAL: &[&str] = &["US", "LR", "MM"];
/// Regions that report temperature in Fahrenheit.
const FAHRENHEIT: &[&str] = &["US", "LR", "BS", "BZ", "KY", "PW", "FM", "MH"];

/// Split a POSIX locale (`en_US.UTF-8@euro`) into language and region.
pub fn parse_posix_locale(raw: &str) -> Option<(String, String)> {
    let base = raw.split(['.', '@']).next()?.trim();
    if base.is_empty() || base == "C" || base == "POSIX" {
        return None;
    }
    let (lang, region) = base.split_once('_').unwrap_or((base, ""));
    Some((lang.to_ascii_lowercase(), region.to_ascii_uppercase()))
}

fn locale_var<'a>(host: &'a Host, category: &str) -> Option<&'a str> {
    host.env("LC_ALL").or(host.env(category)).or(host.env("LANG"))
}

pub fn detect_locale(host: &Host, desktop: Option<&str>) -> LocaleInfo {
    let (language, region) =
        locale_var(host, "LC_MESSAGES").and_then(parse_posix_locale).unwrap_or_else(|| ("en".into(), String::new()));
    let time_region =
        locale_var(host, "LC_TIME").and_then(parse_posix_locale).map(|(_, r)| r).unwrap_or(region.clone());
    let measure_region =
        locale_var(host, "LC_MEASUREMENT").and_then(parse_posix_locale).map(|(_, r)| r).unwrap_or(region.clone());

    let clock_24h = desktop_clock_24h(host, desktop)
        .or_else(|| {
            let fmt = host.run("locale", &["t_fmt"])?;
            let fmt = fmt.trim();
            (!fmt.is_empty()).then(|| !(fmt.contains("%r") || fmt.contains("%I") || fmt.contains("%l")))
        })
        .unwrap_or(!TWELVE_HOUR.contains(&time_region.as_str()));

    let units = match host.run("locale", &["measurement"]).map(|s| s.trim().to_string()).as_deref() {
        Some("2") => Units::Imperial,
        Some("1") => Units::Metric,
        _ if IMPERIAL.contains(&measure_region.as_str()) => Units::Imperial,
        _ => Units::Metric,
    };
    let temperature = if FAHRENHEIT.contains(&measure_region.as_str()) {
        TemperatureUnit::Fahrenheit
    } else {
        TemperatureUnit::Celsius
    };

    LocaleInfo {
        language: if region.is_empty() { language } else { format!("{language}-{region}") },
        region,
        timezone: detect_timezone(host),
        clock_24h,
        units,
        temperature,
    }
}

/// The desktop's own 12/24-hour setting, which wins over the locale.
fn desktop_clock_24h(host: &Host, desktop: Option<&str>) -> Option<bool> {
    let value = match desktop? {
        "cinnamon" => host.run("gsettings", &["get", "org.cinnamon.desktop.interface", "clock-use-24h"])?,
        "gnome" | "budgie" | "unity" | "pantheon" => {
            host.run("gsettings", &["get", "org.gnome.desktop.interface", "clock-format"])?
        }
        "mate" => host.run("gsettings", &["get", "org.mate.panel.applet.clock", "format"])?,
        _ => return None,
    };
    match value.trim().trim_matches('\'') {
        "true" | "24h" | "24-hour" => Some(true),
        "false" | "12h" | "12-hour" => Some(false),
        _ => None,
    }
}

/// The IANA time zone name.
pub fn detect_timezone(host: &Host) -> String {
    if let Some(tz) = host.env("TZ") {
        let tz = tz.trim_start_matches(':');
        let tz = tz.split("zoneinfo/").last().unwrap_or(tz);
        if !tz.is_empty() {
            return tz.to_string();
        }
    }
    if let Some(target) = host.link_target("/etc/localtime")
        && let Some((_, tz)) = target.to_string_lossy().split_once("zoneinfo/")
    {
        return tz.to_string();
    }
    if let Some(tz) = host.read_trim("/etc/timezone") {
        return tz;
    }
    host.run("timedatectl", &["show", "-p", "Timezone", "--value"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "UTC".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::FakeRunner;
    use crate::host::fixture::Fixture;

    #[test]
    fn posix_locales() {
        assert_eq!(parse_posix_locale("en_US.UTF-8"), Some(("en".into(), "US".into())));
        assert_eq!(parse_posix_locale("de_DE@euro"), Some(("de".into(), "DE".into())));
        assert_eq!(parse_posix_locale("C.UTF-8"), None);
    }

    #[test]
    fn us_defaults_without_desktop_settings() {
        let fx = Fixture::new().symlink("etc/localtime", "/usr/share/zoneinfo/America/Chicago");
        let l = detect_locale(&fx.host(&[("LANG", "en_US.UTF-8")]), None);
        assert_eq!(l.language, "en-US");
        assert_eq!(l.timezone, "America/Chicago");
        assert!(!l.clock_24h);
        assert_eq!((l.units, l.temperature), (Units::Imperial, TemperatureUnit::Fahrenheit));
    }

    #[test]
    fn desktop_setting_beats_locale() {
        let fx = Fixture::new().bin("gsettings").bin("locale");
        let runner = FakeRunner::default()
            .with("gsettings get org.cinnamon.desktop.interface clock-use-24h", "true\n")
            .with("locale t_fmt", "%r\n")
            .with("locale measurement", "1\n");
        let l = detect_locale(
            &fx.host_with(&[("LANG", "en_US.UTF-8"), ("TZ", ":Europe/Dublin")], runner),
            Some("cinnamon"),
        );
        assert!(l.clock_24h);
        assert_eq!(l.units, Units::Metric);
        assert_eq!(l.timezone, "Europe/Dublin");
    }

    #[test]
    fn mixed_categories() {
        let fx = Fixture::new().file("etc/timezone", "Europe/Berlin\n");
        let l = detect_locale(
            &fx.host(&[("LANG", "en_US.UTF-8"), ("LC_TIME", "en_GB.UTF-8"), ("LC_MEASUREMENT", "de_DE.UTF-8")]),
            None,
        );
        assert!(l.clock_24h);
        assert_eq!(l.units, Units::Metric);
        assert_eq!(l.timezone, "Europe/Berlin");
    }
}
