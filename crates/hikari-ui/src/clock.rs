//! Clock and date text for the HUD.

use hikari_core::ipc::ClockFacts;
use jiff::ZonedDateTime as Zoned;
use jiff::tz::TimeZone;

/// The parts of the clock, drawn at different sizes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClockText {
    /// "9:41" or "21:41".
    pub main: String,
    /// ":07", or empty when seconds are off.
    pub seconds: String,
    /// "PM", or empty on a 24-hour clock.
    pub meridiem: String,
    /// "SATURDAY, DECEMBER 12" (US order) or "SATURDAY 12 DECEMBER".
    pub date: String,
    /// "GOOD EVENING".
    pub greeting: &'static str,
    /// Fraction of the day gone, 0 to 1, for the day ruler.
    pub day_fraction: f32,
}

const DAYS: [&str; 7] = ["MONDAY", "TUESDAY", "WEDNESDAY", "THURSDAY", "FRIDAY", "SATURDAY", "SUNDAY"];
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

/// The zone named in the profile, else the system's.
pub fn zone(facts: &ClockFacts) -> TimeZone {
    TimeZone::get(&facts.timezone).unwrap_or_else(|_| TimeZone::system())
}

/// Month-first dates for regions that write them that way.
fn month_first(language: &str) -> bool {
    let region = language.split(['-', '_']).nth(1).unwrap_or("").to_ascii_uppercase();
    matches!(region.as_str(), "US" | "PH" | "FM" | "MH" | "PW" | "AS" | "GU" | "MP" | "PR" | "UM" | "VI")
        || language.eq_ignore_ascii_case("en") && region.is_empty()
}

pub fn format(now: &Zoned, facts: &ClockFacts, seconds: bool) -> ClockText {
    let (h, m, s) = (now.hour(), now.minute(), now.second());
    let (main, meridiem) = if facts.clock_24h {
        (format!("{h:02}:{m:02}"), String::new())
    } else {
        let h12 = match h % 12 {
            0 => 12,
            x => x,
        };
        (format!("{h12}:{m:02}"), if h < 12 { "AM" } else { "PM" }.to_string())
    };
    let day = DAYS[now.weekday().to_monday_zero_offset() as usize];
    let month = MONTHS[(now.month() - 1) as usize];
    let date = if month_first(&facts.language) {
        format!("{day}, {month} {}", now.day())
    } else {
        format!("{day} {} {month}", now.day())
    };
    let greeting = match h {
        5..=11 => "GOOD MORNING",
        12..=16 => "GOOD AFTERNOON",
        _ => "GOOD EVENING",
    };
    let secs_of_day = h as f32 * 3600.0 + m as f32 * 60.0 + s as f32;
    ClockText {
        main,
        seconds: if seconds { format!(":{s:02}") } else { String::new() },
        meridiem,
        date,
        greeting,
        day_fraction: secs_of_day / 86_400.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Zoned {
        s.parse().unwrap()
    }

    fn facts(h24: bool, lang: &str) -> ClockFacts {
        ClockFacts { clock_24h: h24, timezone: "America/Denver".into(), language: lang.into() }
    }

    #[test]
    fn twelve_hour_us() {
        let c = format(&at("2026-12-12T21:41:07-07:00[America/Denver]"), &facts(false, "en-US"), true);
        assert_eq!((c.main.as_str(), c.seconds.as_str(), c.meridiem.as_str()), ("9:41", ":07", "PM"));
        assert_eq!(c.date, "SATURDAY, DECEMBER 12");
        assert_eq!(c.greeting, "GOOD EVENING");
        assert!((c.day_fraction - 0.9036).abs() < 0.001);
    }

    #[test]
    fn midnight_and_noon() {
        let f = facts(false, "en-US");
        assert_eq!(format(&at("2026-12-12T00:05:00-07:00[America/Denver]"), &f, false).main, "12:05");
        let noon = format(&at("2026-12-12T12:00:00-07:00[America/Denver]"), &f, false);
        assert_eq!((noon.main.as_str(), noon.meridiem.as_str(), noon.seconds.as_str()), ("12:00", "PM", ""));
    }

    #[test]
    fn twenty_four_hour_day_first() {
        let c = format(&at("2026-03-02T07:03:00+00:00[Europe/London]"), &facts(true, "en-GB"), false);
        assert_eq!((c.main.as_str(), c.meridiem.as_str()), ("07:03", ""));
        assert_eq!(c.date, "MONDAY 2 MARCH");
        assert_eq!(c.greeting, "GOOD MORNING");
    }

    #[test]
    fn bad_zone_falls_back() {
        let f = ClockFacts { timezone: "Mars/Olympus".into(), ..facts(true, "en") };
        let _ = zone(&f);
    }
}
