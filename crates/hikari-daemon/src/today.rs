//! What the Today dashboard shows: a log of your day, kept on this computer,
//! and Wikipedia's daily feed, fetched once a day while a Today widget is on
//! screen.

use crate::state::{Daemon, Inner};
use hikari_core::today::{DayEvent, DayKind, Feed};
use hikari_core::widgets::Data;
use hikari_widgets::feed;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Day logs older than this are deleted.
const KEEP_DAYS: i64 = 14;
/// Wikipedia publishes these languages' featured feeds.
const FEED_LANGUAGES: &[&str] = &["en", "de", "fr", "sv", "pt", "ru", "es", "ar", "bs", "uk", "it", "fa", "he", "zh"];

fn now_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Today's date in the user's zone, `YYYY-MM-DD`.
fn today(inner: &Inner) -> jiff::civil::Date {
    let zone = jiff::tz::TimeZone::get(&inner.setup.clock.timezone).unwrap_or_else(|_| jiff::tz::TimeZone::system());
    jiff::Timestamp::now().to_zoned_datetime(zone).date()
}

fn log_dir(state: &Path) -> PathBuf {
    state.join("day")
}

fn log_file(state: &Path, date: jiff::civil::Date) -> PathBuf {
    log_dir(state).join(format!("{date}.jsonl"))
}

/// The events in one day's log; lines that do not parse are skipped.
pub fn read_log(path: &Path) -> Vec<DayEvent> {
    std::fs::read_to_string(path)
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// Delete day logs older than [`KEEP_DAYS`].
fn prune(state: &Path, date: jiff::civil::Date) {
    let Ok(entries) = std::fs::read_dir(log_dir(state)) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(day) = name.strip_suffix(".jsonl").and_then(|d| d.parse::<jiff::civil::Date>().ok()) else {
            continue;
        };
        if date.since(day).is_ok_and(|span| span.get_days() > KEEP_DAYS as i32) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Whether a dashboard on screen (or shown in the HUD's place) needs `data`.
fn on_screen(inner: &Inner, data: Data) -> bool {
    let shown = inner.setup.surfaces.iter().map(|s| &s.dashboard).chain(inner.focus.as_deref());
    shown.flat_map(|d| &d.widgets).any(|w| hikari_core::widgets::find(&w.kind).is_some_and(|i| i.data == data))
}

/// The Wikipedia language to read.
fn language(inner: &Inner) -> String {
    let set = inner.config.today.language.trim().to_lowercase();
    let wanted = if set.is_empty() {
        inner.setup.clock.language.split(['_', '-', '.']).next().unwrap_or("").to_lowercase()
    } else {
        set
    };
    if FEED_LANGUAGES.contains(&wanted.as_str()) { wanted } else { "en".into() }
}

impl Daemon {
    /// Note something in today's log, and show it on the Today dashboard.
    pub fn log_day(&self, kind: DayKind, text: &str) {
        let mut inner = self.lock();
        self.log_into(&mut inner, kind, text);
    }

    /// The same, with the state already locked.
    pub(crate) fn log_into(&self, inner: &mut Inner, kind: DayKind, text: &str) {
        if !inner.config.today.log {
            return;
        }
        let date = today(inner);
        let state = self.paths.state.clone();
        if inner.day_date != Some(date) {
            // A new day (or the first entry since starting): start from its file.
            inner.day_date = Some(date);
            inner.today.day = read_log(&log_file(&state, date));
            prune(&state, date);
        }
        let event = DayEvent { at_ms: now_ms(), kind, text: text.chars().take(200).collect() };
        let path = log_file(&state, date);
        let written = std::fs::create_dir_all(log_dir(&state)).and_then(|()| {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
            writeln!(f, "{}", serde_json::to_string(&event).unwrap_or_default())
        });
        if let Err(e) = written {
            tracing::debug!("could not write {}: {e}", path.display());
        }
        inner.today.day.push(event);
        let excess = inner.today.day.len().saturating_sub(500);
        inner.today.day.drain(..excess);
        self.broadcast(hikari_core::ipc::ToShell::Today(Box::new(inner.today.clone())));
    }

    fn set_feed(&self, feed: Option<Feed>, note: &str) {
        let mut inner = self.lock();
        if feed.is_some() {
            inner.today.feed = feed;
        }
        inner.today.feed_note = note.to_string();
        self.broadcast(hikari_core::ipc::ToShell::Today(Box::new(inner.today.clone())));
    }
}

/// Keep Wikipedia's feed for today, fetching it at most once a day and only
/// while a Today widget is on screen.
pub async fn keep_feed(daemon: Arc<Daemon>) {
    let client = match hikari_detect::http::client(Duration::from_secs(15)) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("no HTTP client for the Today feed: {e}");
            return;
        }
    };
    let mut failed_at: Option<std::time::Instant> = None;
    loop {
        let wanted = {
            let inner = daemon.lock();
            let date = today(&inner);
            let have = inner.today.feed.as_ref().is_some_and(|f| f.date == date.to_string());
            let enabled = inner.config.today.online;
            if !enabled && inner.today.feed_note.is_empty() {
                drop(inner);
                daemon.set_feed(None, "WIKIPEDIA'S FEED IS SWITCHED OFF (today.online)");
                None
            } else if enabled && !have && on_screen(&inner, Data::Today) {
                Some((date, language(&inner)))
            } else {
                None
            }
        };
        let retry = failed_at.is_none_or(|t| t.elapsed() > Duration::from_secs(30 * 60));
        if let Some((date, lang)) = wanted
            && retry
        {
            match load(&daemon.paths.cache, &client, &lang, date).await {
                Ok(feed) => {
                    failed_at = None;
                    daemon.set_feed(Some(feed), "");
                }
                Err(e) => {
                    tracing::info!("Today feed: {e}");
                    failed_at = Some(std::time::Instant::now());
                    daemon.set_feed(None, "COULDN'T REACH WIKIPEDIA · TRYING AGAIN LATER");
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// Today's feed from the cache, or from Wikipedia (then cached).
async fn load(cache: &Path, client: &reqwest::Client, lang: &str, date: jiff::civil::Date) -> Result<Feed, String> {
    let dir = cache.join("today");
    let file = dir.join(format!("{lang}-{date}.json"));
    let day = date.to_string();
    if let Ok(text) = std::fs::read_to_string(&file)
        && let Ok(feed) = feed::parse(&text, &day)
    {
        return Ok(feed);
    }
    let mut last = String::from("no address");
    for url in feed::urls(lang, i32::from(date.year()), date.month() as u32, date.day() as u32) {
        let text = match client.get(&url).send().await.and_then(reqwest::Response::error_for_status) {
            Ok(r) => r.text().await.map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match text.and_then(|t| feed::parse(&t, &day).map(|f| (t, f))) {
            Ok((text, feed)) => {
                let _ = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, text));
                // Yesterday's and older files are no use.
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    for e in entries.flatten().filter(|e| e.path() != file) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
                return Ok(feed);
            }
            Err(e) => last = format!("{url}: {e}"),
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_logs_are_pruned_and_bad_lines_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        std::fs::create_dir_all(log_dir(state)).unwrap();
        let today: jiff::civil::Date = "2026-12-13".parse().unwrap();
        for d in ["2026-12-13", "2026-12-01", "2026-11-20"] {
            std::fs::write(log_dir(state).join(format!("{d}.jsonl")), "").unwrap();
        }
        prune(state, today);
        assert!(log_file(state, today).exists());
        assert!(log_file(state, "2026-12-01".parse().unwrap()).exists());
        assert!(!log_file(state, "2026-11-20".parse().unwrap()).exists());

        let ev = DayEvent { at_ms: 5, kind: DayKind::Asked, text: "what time is it".into() };
        let text = format!("{}\nnot json\n", serde_json::to_string(&ev).unwrap());
        std::fs::write(log_file(state, today), text).unwrap();
        assert_eq!(read_log(&log_file(state, today)), vec![ev]);
    }
}
