//! Typed slots: the variable parts of a phrase, such as `{duration}` in
//! "set a timer for {duration}". Each parser takes the words a slot would
//! cover and either understands all of them or rejects the span.

use crate::{calc, places, units};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The kinds of slot a template can use.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SlotKind {
    /// "5 minutes", "an hour and a half", "90 seconds".
    Duration,
    /// "7:30 pm", "half past 6", "noon".
    Time,
    /// "42", "minus 3", "2.5".
    Number,
    /// "50 percent", "half", "max".
    Percent,
    /// Any words at all.
    Text,
    /// A unit of measure: "miles", "degrees fahrenheit".
    Unit,
    /// A city, country or time zone: "Tokyo", "New York", "pacific time".
    Place,
    /// Arithmetic: "5 plus 3 times 2", "square root of 16".
    Expr,
    /// A name looked up in a list supplied at run time (installed apps, themes).
    Name(String),
}

impl SlotKind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "duration" => Self::Duration,
            "time" => Self::Time,
            "number" | "count" => Self::Number,
            "percent" | "level" => Self::Percent,
            "text" | "label" | "query" | "message" | "words" => Self::Text,
            "unit" => Self::Unit,
            "place" | "city" | "timezone" => Self::Place,
            "expr" | "expression" | "math" => Self::Expr,
            "app" | "theme" | "process" | "device" | "dashboard" | "monitor" | "profile" => {
                Self::Name(name.to_string())
            }
            _ => return None,
        })
    }

    /// The longest span, in words, worth trying for this slot.
    pub fn max_words(&self) -> usize {
        match self {
            Self::Number => 2,
            Self::Percent => 3,
            Self::Unit => 4,
            Self::Place => 4,
            Self::Name(_) => 6,
            Self::Duration | Self::Time => 8,
            Self::Text | Self::Expr => 24,
        }
    }
}

/// AM or PM, when the speaker said which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Meridiem {
    Am,
    Pm,
}

/// A time of day as spoken. `hour` is 0–23 when the speaker was unambiguous
/// (a 24-hour time, AM/PM, noon), otherwise 1–12 with `meridiem` unset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeOfDay {
    pub hour: u8,
    pub minute: u8,
    pub meridiem: Option<Meridiem>,
}

impl TimeOfDay {
    /// The hour on a 24-hour clock, if known: AM/PM given, or hour 0 or 13+.
    pub fn hour24(&self) -> Option<u8> {
        match self.meridiem {
            Some(Meridiem::Am) => Some(self.hour % 12),
            Some(Meridiem::Pm) => Some(self.hour % 12 + 12),
            None if self.hour == 0 || self.hour > 12 => Some(self.hour),
            None => None,
        }
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.meridiem {
            Some(m) => {
                let h = if self.hour.is_multiple_of(12) { 12 } else { self.hour % 12 };
                let ap = if m == Meridiem::Am { "AM" } else { "PM" };
                if self.minute == 0 { write!(f, "{h} {ap}") } else { write!(f, "{h}:{:02} {ap}", self.minute) }
            }
            None => write!(f, "{}:{:02}", self.hour, self.minute),
        }
    }
}

/// A parsed slot value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Value {
    /// Seconds.
    Duration(u64),
    Time(TimeOfDay),
    Number(f64),
    /// 0–100.
    Percent(f64),
    Text(String),
    /// A unit id from [`units`].
    Unit(String),
    /// An IANA time zone, with the name the speaker used.
    Place {
        zone: String,
        name: String,
    },
    Expr {
        text: String,
        value: f64,
    },
    /// A canonical name from the run-time list.
    Name(String),
}

impl Value {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) | Self::Name(s) | Self::Unit(s) => Some(s),
            _ => None,
        }
    }
}

/// Names known only at run time: installed apps, themes, running processes.
pub trait Lexicon {
    /// Find `words` among the names of `kind`; return the canonical name and
    /// how well it matched (0–1).
    fn find(&self, kind: &str, words: &str) -> Option<(String, f32)>;
}

/// A lexicon that knows nothing; name slots then accept any words, weakly.
pub struct NoLexicon;

impl Lexicon for NoLexicon {
    fn find(&self, _kind: &str, _words: &str) -> Option<(String, f32)> {
        None
    }
}

/// Parse `words` as a slot of `kind`. Returns the value and a quality from 0 to 1.
pub fn parse(kind: &SlotKind, words: &[String], lexicon: &dyn Lexicon) -> Option<(Value, f32)> {
    if words.is_empty() {
        return None;
    }
    match kind {
        SlotKind::Duration => duration(words).map(|s| (Value::Duration(s), 1.0)),
        SlotKind::Time => time(words).map(|t| (Value::Time(t), 1.0)),
        SlotKind::Number => number(words).map(|n| (Value::Number(n), 1.0)),
        SlotKind::Percent => percent(words),
        SlotKind::Text => {
            // Text should not swallow joining words at its edges.
            let edge = |w: &String| matches!(w.as_str(), "and" | "then" | "also");
            if edge(&words[0]) || edge(&words[words.len() - 1]) {
                return None;
            }
            Some((Value::Text(words.join(" ")), 0.85))
        }
        SlotKind::Unit => units::find(&words.join(" ")).map(|u| (Value::Unit(u.id.to_string()), 1.0)),
        SlotKind::Place => {
            let name = words.join(" ");
            places::find(&name).map(|zone| (Value::Place { zone, name }, 1.0))
        }
        SlotKind::Expr => {
            let (value, text) = calc::parse(words)?;
            Some((Value::Expr { text, value }, 1.0))
        }
        SlotKind::Name(k) => {
            let text = words.join(" ");
            match lexicon.find(k, &text) {
                Some((name, q)) => Some((Value::Name(name), q)),
                None => Some((Value::Text(text), 0.55)),
            }
        }
    }
}

fn num(w: &str) -> Option<f64> {
    if w.is_empty() || !w.chars().all(|c| c.is_ascii_digit() || c == '.') || w.starts_with('.') {
        return None;
    }
    w.parse().ok()
}

/// Seconds per unit word.
fn time_unit(w: &str) -> Option<f64> {
    Some(match w {
        "second" | "seconds" | "sec" | "secs" => 1.0,
        "minute" | "minutes" | "min" | "mins" => 60.0,
        "hour" | "hours" | "hr" | "hrs" => 3600.0,
        "day" | "days" => 86_400.0,
        "week" | "weeks" => 604_800.0,
        _ => return None,
    })
}

/// "5 minutes", "1 hour and 30 minutes", "an hour and a half", "half an hour",
/// "2 and a half minutes", "a quarter of an hour", "90 sec".
pub fn duration(words: &[String]) -> Option<u64> {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut i = 0;
    let mut total = 0.0;
    let mut parts = 0;
    while i < w.len() {
        if parts > 0 && w[i] == "and" && i + 1 < w.len() && !(w[i + 1] == "a" && w.get(i + 2) == Some(&"half")) {
            i += 1;
        }
        let rest = &w[i..];
        // "half an hour", "half a minute"
        if let ["half", "a" | "an", u, ..] = rest
            && let Some(s) = time_unit(u)
        {
            total += s / 2.0;
            i += 3;
        } else if let ["a" | "one", "quarter", "of", "a" | "an", u, ..] | ["quarter", "of", "a" | "an", u, ..] = rest
            && let Some(s) = time_unit(u)
        {
            total += s / 4.0;
            i += rest.iter().position(|x| x == u)? + 1;
        } else if let ["a" | "one", "quarter", "hour", ..] | ["quarter", "hour", ..] = rest {
            total += 900.0;
            i += rest.iter().position(|x| *x == "hour")? + 1;
        } else if let ["a" | "an" | "one", "couple", "of", u, ..] | ["couple", "of", u, ..] = rest
            && let Some(s) = time_unit(u)
        {
            total += 2.0 * s;
            i += rest.iter().position(|x| x == u)? + 1;
        } else if let ["a" | "an", "few", u, ..] | ["few", u, ..] = rest
            && let Some(s) = time_unit(u)
        {
            total += 3.0 * s;
            i += rest.iter().position(|x| x == u)? + 1;
        } else {
            // NUMBER [and a half] UNIT [and a half]
            let (n, used) = match rest.first() {
                Some(&"a" | &"an") => (1.0, 1),
                Some(x) => (num(x)?, 1),
                None => return None,
            };
            let mut j = used;
            let mut n = n;
            if rest.get(j..j + 3) == Some(&["and", "a", "half"]) {
                n += 0.5;
                j += 3;
            }
            let s = time_unit(rest.get(j)?)?;
            j += 1;
            if rest.get(j..j + 3) == Some(&["and", "a", "half"]) {
                n += 0.5;
                j += 3;
            }
            total += n * s;
            i += j;
        }
        parts += 1;
    }
    (parts > 0 && total >= 1.0).then(|| total.round() as u64)
}

/// "7", "7:30", "7 30 pm", "noon", "half past 6", "quarter to 8", "19:00",
/// "7 in the evening", "7 oclock", "6 tonight".
pub fn time(words: &[String]) -> Option<TimeOfDay> {
    let mut w: Vec<&str> = words.iter().map(String::as_str).collect();
    if w.first() == Some(&"at") {
        w.remove(0);
    }
    // Trailing qualifiers.
    let mut meridiem = None;
    let tails: &[(&[&str], Meridiem)] = &[
        (&["in", "the", "morning"], Meridiem::Am),
        (&["this", "morning"], Meridiem::Am),
        (&["tomorrow", "morning"], Meridiem::Am),
        (&["in", "the", "afternoon"], Meridiem::Pm),
        (&["this", "afternoon"], Meridiem::Pm),
        (&["in", "the", "evening"], Meridiem::Pm),
        (&["this", "evening"], Meridiem::Pm),
        (&["at", "night"], Meridiem::Pm),
        (&["tonight"], Meridiem::Pm),
        (&["am"], Meridiem::Am),
        (&["pm"], Meridiem::Pm),
        (&["a", "m"], Meridiem::Am),
        (&["p", "m"], Meridiem::Pm),
    ];
    for (tail, m) in tails {
        if w.ends_with(tail) {
            w.truncate(w.len() - tail.len());
            meridiem = Some(*m);
            break;
        }
    }
    if w.last() == Some(&"oclock") {
        w.pop();
    }
    let hour = |s: &str| num(s).filter(|h| h.fract() == 0.0 && *h <= 24.0).map(|h| h as u8);
    let minute = |s: &str| num(s).filter(|m| m.fract() == 0.0 && *m < 60.0).map(|m| m as u8);
    let make = |h: u8, m: u8, mer: Option<Meridiem>| -> Option<TimeOfDay> {
        if h > 23 || (mer.is_some() && (h == 0 || h > 12)) {
            return None;
        }
        Some(TimeOfDay { hour: h, minute: m, meridiem: mer })
    };
    match w.as_slice() {
        ["noon" | "midday"] => Some(TimeOfDay { hour: 12, minute: 0, meridiem: Some(Meridiem::Pm) }),
        ["midnight"] => Some(TimeOfDay { hour: 0, minute: 0, meridiem: Some(Meridiem::Am) }),
        [h] if h.contains(':') => {
            let (a, b) = h.split_once(':')?;
            make(hour(a)?, minute(b)?, meridiem)
        }
        // "1900", "0730" (24-hour, as digits)
        [h] if h.len() == 4 && meridiem.is_none() => {
            let n: u32 = h.parse().ok()?;
            make((n / 100) as u8, minute(&(n % 100).to_string())?, None)
        }
        [h] => make(hour(h)?, 0, meridiem),
        // "7 30", "7 05"
        [h, m] => make(hour(h)?, minute(m)?, meridiem),
        ["half", "past", h] => make(hour(h)?, 30, meridiem),
        ["quarter", "past", h] | ["a", "quarter", "past", h] => make(hour(h)?, 15, meridiem),
        ["quarter", "to", h] | ["a", "quarter", "to", h] => {
            let h = hour(h)?;
            make(if h == 0 { 23 } else { h - 1 }, 45, meridiem)
        }
        [m, "past", h] | [m, "minutes", "past", h] => make(hour(h)?, minute(m)?, meridiem),
        [m, "to", h] | [m, "minutes", "to", h] => {
            let (h, m) = (hour(h)?, minute(m)?);
            if m == 0 {
                return None;
            }
            make(if h == 0 { 23 } else { h - 1 }, 60 - m, meridiem)
        }
        _ => None,
    }
}

/// "42", "2.5", "minus 3", "negative 7".
pub fn number(words: &[String]) -> Option<f64> {
    match words {
        [n] => num(n),
        [sign, n] if sign == "minus" || sign == "negative" => num(n).map(|v| -v),
        _ => None,
    }
}

/// "50 percent", "50", "half", "max", "a quarter".
fn percent(words: &[String]) -> Option<(Value, f32)> {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let v = match w.as_slice() {
        [n, "percent"] | [n, "per", "cent"] => num(n)?,
        [n] if num(n).is_some() => return Some((Value::Percent(num(n)?.min(100.0)), 0.95)),
        ["half"] | ["halfway"] => 50.0,
        ["a", "quarter"] | ["quarter"] => 25.0,
        ["three", "quarters"] => 75.0,
        ["max"] | ["maximum"] | ["full"] | ["100"] => 100.0,
        ["min"] | ["minimum"] | ["zero"] => 0.0,
        _ => return None,
    };
    Some((Value::Percent(v.min(100.0)), 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize::tokens;

    fn d(s: &str) -> Option<u64> {
        duration(&tokens(s))
    }
    fn t(s: &str) -> Option<String> {
        time(&tokens(s)).map(|t| t.to_string())
    }

    #[test]
    fn durations() {
        assert_eq!(d("5 minutes"), Some(300));
        assert_eq!(d("five minutes"), Some(300));
        assert_eq!(d("a minute"), Some(60));
        assert_eq!(d("an hour"), Some(3600));
        assert_eq!(d("1 hour and 30 minutes"), Some(5400));
        assert_eq!(d("1 hour 30 minutes"), Some(5400));
        assert_eq!(d("an hour and a half"), Some(5400));
        assert_eq!(d("half an hour"), Some(1800));
        assert_eq!(d("two and a half minutes"), Some(150));
        assert_eq!(d("1.5 hours"), Some(5400));
        assert_eq!(d("90 seconds"), Some(90));
        assert_eq!(d("10 min"), Some(600));
        assert_eq!(d("a quarter of an hour"), Some(900));
        assert_eq!(d("a couple of minutes"), Some(120));
        assert_eq!(d("2 hours 15 minutes and 10 seconds"), Some(8110));
        assert_eq!(d("5"), None);
        assert_eq!(d("minutes"), None);
        assert_eq!(d("5 minutes for pasta"), None);
        assert_eq!(d("a timer"), None);
    }

    #[test]
    fn times() {
        assert_eq!(t("7:30 am"), Some("7:30 AM".into()));
        assert_eq!(t("7 30 pm"), Some("7:30 PM".into()));
        assert_eq!(t("seven thirty in the evening"), Some("7:30 PM".into()));
        assert_eq!(t("7"), Some("7:00".into()));
        assert_eq!(t("7 oclock"), Some("7:00".into()));
        assert_eq!(t("noon"), Some("12 PM".into()));
        assert_eq!(t("midnight"), Some("12 AM".into()));
        assert_eq!(t("half past 6"), Some("6:30".into()));
        assert_eq!(t("quarter to 8 pm"), Some("7:45 PM".into()));
        assert_eq!(t("10 past 9"), Some("9:10".into()));
        assert_eq!(t("19:00"), Some("19:00".into()));
        assert_eq!(t("6 tonight"), Some("6 PM".into()));
        assert_eq!(t("seven oh five am"), Some("7:05 AM".into()));
        assert_eq!(t("25:00"), None);
        assert_eq!(t("13 pm"), None);
        assert_eq!(t("tomorrow"), None);
        let tod = time(&tokens("7 pm")).unwrap();
        assert_eq!(tod.hour24(), Some(19));
        assert_eq!(time(&tokens("7")).unwrap().hour24(), None);
        assert_eq!(time(&tokens("12 am")).unwrap().hour24(), Some(0));
    }

    #[test]
    fn numbers_and_percent() {
        assert_eq!(number(&tokens("minus 3")), Some(-3.0));
        assert_eq!(number(&tokens("2.5")), Some(2.5));
        assert_eq!(number(&tokens("five apples")), None);
        let p = |s: &str| percent(&tokens(s)).map(|(v, _)| v);
        assert_eq!(p("50%"), Some(Value::Percent(50.0)));
        assert_eq!(p("half"), Some(Value::Percent(50.0)));
        assert_eq!(p("max"), Some(Value::Percent(100.0)));
        assert_eq!(p("70"), Some(Value::Percent(70.0)));
        assert_eq!(p("loud"), None);
    }
}
