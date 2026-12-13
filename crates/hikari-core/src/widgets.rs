//! Every widget a dashboard can use. A dashboard file names widgets by
//! `kind`; the shell has one drawing for each name here (a test there checks
//! that the two lists agree).
//!
//! To add a widget: add a line here, and a file in
//! `crates/hikari-ui/src/widgets/` registered in its `REGISTRY`.

/// What a widget needs from outside itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Data {
    /// Nothing but the clock and the theme.
    None,
    /// The conversation: only shown on the dashboard with the voice.
    Voice,
    /// Live readings of this computer, taken while it is on screen.
    System,
    /// The Sun, the Moon and the planets, worked out from the time.
    Sky,
    /// Today's news and history from Wikipedia, and your own day.
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetInfo {
    pub name: &'static str,
    pub summary: &'static str,
    pub data: Data,
}

const fn w(name: &'static str, data: Data, summary: &'static str) -> WidgetInfo {
    WidgetInfo { name, summary, data }
}

pub const CATALOG: &[WidgetInfo] = &[
    // Time and voice.
    w("clock", Data::None, "The time, scaled to fill its cell, with seconds or AM/PM beside it"),
    w("date", Data::None, "The date"),
    w("greeting", Data::None, "\"Good evening\" and your name"),
    w("day", Data::None, "A ruler of the day with a marker at now"),
    w("orb", Data::Voice, "The voice orb; with room below it, the state, the level bars and the caption"),
    w("transcript", Data::Voice, "What was said, newest at the bottom"),
    w("suggestions", Data::Voice, "Commands that match what you are saying"),
    w("screen", Data::None, "The monitor's name, connector and resolution"),
    w("header", Data::None, "The dashboard's name with the time and date, across the top"),
    w(
        "world-clocks",
        Data::None,
        "The time around the world, west to east with you in the middle, in 24- and 12-hour time (setting `cities`: IANA zones)",
    ),
    // The elements.
    w("periodic-table", Data::None, "All 118 elements by family, with a featured element in the gap"),
    w("element", Data::None, "One element in detail: the element of the day, then the rest in turn"),
    // The planet and the sky.
    w("globe", Data::Sky, "The Earth turning, with day and night, the Sun and Moon overhead, and you"),
    w("earth", Data::Sky, "The Earth today: daylight where you are, the season, the distance to the Sun"),
    w("moon", Data::Sky, "The Moon's phase, how much is lit, and the next full and new moons"),
    w("solar-system", Data::Sky, "The planets around the Sun where they are today"),
    w("planets", Data::Sky, "Each planet's distance from Earth and where to look for it tonight"),
    // Today.
    w("today", Data::None, "The date in large, the day and week of the year, how far through the year"),
    w("news", Data::Today, "Today's headlines from Wikipedia's In the news"),
    w("on-this-day", Data::Today, "Events from this date in history"),
    w("most-read", Data::Today, "What people read most on Wikipedia yesterday"),
    w("your-day", Data::Today, "Your day so far: what you asked, what played, timers and reminders"),
    // This computer.
    w(
        "machine",
        Data::System,
        "This computer: its name, system, kernel, processor and memory, and how long it has been up",
    ),
    w("cpu", Data::System, "Processor load overall and per core, clock speed, temperature and history"),
    w("memory", Data::System, "Memory and swap in use, and history"),
    w("storage", Data::System, "Each filesystem's space and the disks' read and write rates"),
    w("network", Data::System, "Download and upload rates with history, and each connection"),
    w("sensors", Data::System, "Every temperature sensor and fan"),
    w("power", Data::System, "The battery's charge, power draw, time left and health"),
    w("graphics", Data::System, "Each graphics card's clock, load and memory where the driver reports them"),
    w("processes", Data::System, "The busiest programs right now"),
];

pub fn find(name: &str) -> Option<&'static WidgetInfo> {
    CATALOG.iter().find(|w| w.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_simple() {
        for (i, a) in CATALOG.iter().enumerate() {
            assert!(a.name.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{}", a.name);
            assert!(CATALOG[i + 1..].iter().all(|b| b.name != a.name), "{} twice", a.name);
        }
    }
}
