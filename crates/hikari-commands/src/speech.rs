//! Turning values into short, natural sentences.

use jiff::ZonedDateTime as Zoned;

/// "1 hour and 30 minutes", "45 seconds", "2 hours".
pub fn duration(secs: u64) -> String {
    if secs == 0 {
        return "no time".into();
    }
    let (d, h, m, s) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60, secs % 60);
    let mut parts = Vec::new();
    let unit = |n: u64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    if d > 0 {
        parts.push(unit(d, "day"));
    }
    if h > 0 {
        parts.push(unit(h, "hour"));
    }
    if m > 0 {
        parts.push(unit(m, "minute"));
    }
    // Seconds only matter for short spans.
    if s > 0 && secs < 600 {
        parts.push(unit(s, "second"));
    }
    if parts.is_empty() {
        parts.push(unit(m.max(1), "minute"));
    }
    join(&parts)
}

/// "a, b and c".
pub fn join(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "3:45 PM" or "15:45".
pub fn clock(t: &Zoned, h24: bool) -> String {
    let (h, m) = (t.hour(), t.minute());
    if h24 {
        format!("{h:02}:{m:02}")
    } else {
        let ap = if h < 12 { "AM" } else { "PM" };
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        if m == 0 { format!("{h12} {ap}") } else { format!("{h12}:{m:02} {ap}") }
    }
}

const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub fn weekday(t: &Zoned) -> &'static str {
    DAYS[t.weekday().to_monday_zero_offset() as usize]
}

/// "Saturday, December 12th" (US order) or "Saturday the 12th of December".
pub fn date(t: &Zoned, month_first: bool) -> String {
    let month = MONTHS[(t.month() - 1) as usize];
    let day = ordinal(t.day() as u32);
    if month_first { format!("{}, {month} {day}", weekday(t)) } else { format!("{} the {day} of {month}", weekday(t)) }
}

pub fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, x) if x != 11 => "st",
        (2, x) if x != 12 => "nd",
        (3, x) if x != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// When `due` is relative to `now`: "at 7 AM", "tomorrow at 7 AM", "on Monday at 7 AM".
pub fn when(due: &Zoned, now: &Zoned, h24: bool) -> String {
    let days = (due.date() - now.date()).get_days();
    let at = clock(due, h24);
    match days {
        0 => format!("at {at}"),
        1 => format!("tomorrow at {at}"),
        2..=6 => format!("on {} at {at}", weekday(due)),
        _ => format!("on {} at {at}", date(due, true)),
    }
}

/// Upper-case the first letter.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration(300), "5 minutes");
        assert_eq!(duration(5400), "1 hour and 30 minutes");
        assert_eq!(duration(90), "1 minute and 30 seconds");
        assert_eq!(duration(3661), "1 hour and 1 minute");
        assert_eq!(duration(1), "1 second");
        assert_eq!(duration(90_061), "1 day, 1 hour and 1 minute");
    }

    #[test]
    fn times_and_dates() {
        let t: Zoned = "2026-12-12T15:45:00[UTC]".parse().unwrap();
        assert_eq!(clock(&t, false), "3:45 PM");
        assert_eq!(clock(&t, true), "15:45");
        assert_eq!(date(&t, true), "Saturday, December 12th");
        assert_eq!(date(&t, false), "Saturday the 12th of December");
        let later: Zoned = "2026-12-13T07:00:00[UTC]".parse().unwrap();
        assert_eq!(when(&later, &t, false), "tomorrow at 7 AM");
        assert_eq!(ordinal(22), "22nd");
        assert_eq!(ordinal(11), "11th");
    }
}
