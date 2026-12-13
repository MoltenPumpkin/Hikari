//! What the Today dashboard shows: Wikipedia's daily feed and your own day.

use serde::{Deserialize, Serialize};

/// An event from this date in an earlier year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub year: i32,
    pub text: String,
}

/// An article many people read yesterday.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Read {
    pub title: String,
    pub description: String,
    pub views: u64,
}

/// One day's feed from Wikipedia.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// Headlines, as plain sentences.
    pub news: Vec<String>,
    /// Newest first.
    pub on_this_day: Vec<Event>,
    pub most_read: Vec<Read>,
}

/// Something that happened in your day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DayKind {
    /// Hikari started.
    Started,
    /// You asked for something.
    Asked,
    /// A song started playing.
    Played,
    /// A timer, alarm or reminder went off.
    Rang,
    /// A monitor came or went.
    Monitor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayEvent {
    /// Milliseconds since the Unix epoch.
    pub at_ms: u64,
    pub kind: DayKind,
    pub text: String,
}

/// Everything for the Today dashboard.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Today {
    pub feed: Option<Feed>,
    /// Why there is no feed: offline, switched off, still fetching.
    pub feed_note: String,
    /// Today's events, oldest first.
    pub day: Vec<DayEvent>,
}
