//! The variables conditions, scripts and `{templates}` can read.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Text(String),
}

impl Value {
    pub fn text(&self) -> String {
        match self {
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Text(t) => t.clone(),
        }
    }
}

pub struct Variable {
    pub name: &'static str,
    pub summary: &'static str,
    /// Used when checking a file, and in examples.
    pub example: Value,
}

macro_rules! var {
    ($name:literal, $example:expr, $summary:literal) => {
        Variable { name: $name, summary: $summary, example: $example }
    };
}

fn t(s: &str) -> Value {
    Value::Text(s.to_string())
}

/// Every variable. In `{templates}` a dot may stand for the underscore:
/// `{battery.percent}` is `battery_percent`.
pub static VARIABLES: std::sync::LazyLock<Vec<Variable>> = std::sync::LazyLock::new(|| {
    vec![
        var!("name", t("Sam"), "Your first name"),
        var!("greeting", t("Good morning"), "Good morning, afternoon or evening"),
        var!("time", t("8:30 AM"), "The time, in your clock style"),
        var!("date", t("Sunday 13 December"), "Today's date"),
        var!("hour", Value::Int(8), "The hour, 0 to 23"),
        var!("minute", Value::Int(30), "The minute, 0 to 59"),
        var!("time_of_day", t("morning"), "morning (5–12), afternoon (12–17), evening (17–22) or night"),
        var!("day_of_week", t("sunday"), "monday … sunday"),
        var!("weekend", Value::Bool(true), "Saturday or Sunday"),
        var!("first_boot_today", Value::Bool(true), "The first boot sequence today"),
        var!("on_battery", Value::Bool(false), "Running on battery"),
        var!("battery_percent", Value::Int(-1), "The battery's charge, or -1 without a battery"),
        var!("monitor_count", Value::Int(2), "Monitors connected"),
        var!("network_up", Value::Bool(true), "A network route out of this computer"),
        var!("hostname", t("framework"), "This computer's name"),
        var!("version", t(env!("CARGO_PKG_VERSION")), "Hikari's version"),
        var!("weather_summary", t(""), "The weather (empty until the weather widget arrives)"),
        var!("calendar_next", t(""), "Your next event (empty until the calendar arrives)"),
    ]
});

/// Values for a run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vars(pub BTreeMap<String, Value>);

impl Vars {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }
    pub fn set(&mut self, name: &str, v: Value) {
        self.0.insert(name.to_string(), v);
    }
    /// The example values, for previews and tests.
    pub fn examples() -> Self {
        Vars(VARIABLES.iter().map(|v| (v.name.to_string(), v.example.clone())).collect())
    }
}

/// "morning", "afternoon", "evening" or "night" for an hour.
pub fn time_of_day(hour: i64) -> &'static str {
    match hour {
        5..=11 => "morning",
        12..=16 => "afternoon",
        17..=21 => "evening",
        _ => "night",
    }
}

/// "Good morning" and so on.
pub fn greeting(hour: i64) -> &'static str {
    match time_of_day(hour) {
        "morning" => "Good morning",
        "afternoon" => "Good afternoon",
        "evening" => "Good evening",
        _ => "Hello",
    }
}
