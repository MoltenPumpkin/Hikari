//! Timers, alarms, reminders and the stopwatch.
//!
//! Kept in `~/.local/share/hikari/schedule.json` so they survive restarts.
//! [`Schedule::run`] sleeps until the next one is due and sends it out.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokio::sync::{Notify, mpsc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Timer,
    Alarm,
    Reminder,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u32,
    pub kind: Kind,
    /// "pasta", "call mum"; may be empty.
    pub label: String,
    /// Unix milliseconds.
    pub due_ms: i64,
    /// A timer's length in seconds (for "your 5 minute timer").
    #[serde(default)]
    pub total_s: u64,
    /// Set while a timer is paused: milliseconds that were left.
    #[serde(default)]
    pub paused_left_ms: Option<i64>,
}

impl Item {
    pub fn is_paused(&self) -> bool {
        self.paused_left_ms.is_some()
    }

    /// Milliseconds left at `now`.
    pub fn left_ms(&self, now_ms: i64) -> i64 {
        self.paused_left_ms.unwrap_or(self.due_ms - now_ms).max(0)
    }

    /// Whether `words` names this item ("pasta" matches "pasta", "the pasta").
    pub fn matches_label(&self, words: &str) -> bool {
        let w = words.trim().trim_start_matches("the ").trim_start_matches("my ").to_lowercase();
        let l = self.label.to_lowercase();
        !w.is_empty() && !l.is_empty() && (l == w || l.trim_start_matches("the ") == w || l.contains(&w))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Stopwatch {
    /// Unix ms when it was last started; `None` while stopped.
    pub running_since_ms: Option<i64>,
    /// Time counted before the last start.
    pub banked_ms: i64,
}

impl Stopwatch {
    pub fn elapsed_ms(&self, now_ms: i64) -> i64 {
        self.banked_ms + self.running_since_ms.map_or(0, |s| (now_ms - s).max(0))
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    next_id: u32,
    items: Vec<Item>,
    #[serde(default)]
    stopwatch: Stopwatch,
}

pub struct Schedule {
    path: Option<PathBuf>,
    state: Mutex<State>,
    changed: Notify,
}

pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

impl Schedule {
    /// Load from `path` (missing or unreadable starts empty). `None` keeps it in memory only.
    pub fn load(path: Option<&Path>) -> Self {
        let state = path
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self { path: path.map(Path::to_path_buf), state: Mutex::new(state), changed: Notify::new() }
    }

    fn save(&self, state: &State) {
        let Some(path) = &self.path else { return };
        let Ok(text) = serde_json::to_string_pretty(state) else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)).is_err() {
            tracing::warn!("could not save {}", path.display());
        }
    }

    fn edit<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let r = f(&mut state);
        self.save(&state);
        drop(state);
        self.changed.notify_one();
        r
    }

    fn read<R>(&self, f: impl FnOnce(&State) -> R) -> R {
        f(&self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    pub fn add(&self, kind: Kind, label: &str, due_ms: i64, total_s: u64) -> Item {
        self.edit(|s| {
            s.next_id = s.next_id.wrapping_add(1).max(1);
            let item =
                Item { id: s.next_id, kind, label: label.trim().to_string(), due_ms, total_s, paused_left_ms: None };
            s.items.push(item.clone());
            item
        })
    }

    /// Items of `kind`, soonest first.
    pub fn list(&self, kind: Kind) -> Vec<Item> {
        let now = now_ms();
        let mut v: Vec<Item> = self.read(|s| s.items.iter().filter(|i| i.kind == kind).cloned().collect());
        v.sort_by_key(|i| i.left_ms(now));
        v
    }

    /// Remove the items of `kind` that `keep` rejects; returns them.
    pub fn remove(&self, kind: Kind, mut pick: impl FnMut(&Item) -> bool) -> Vec<Item> {
        self.edit(|s| {
            let (gone, kept): (Vec<Item>, Vec<Item>) = s.items.drain(..).partition(|i| i.kind == kind && pick(i));
            s.items = kept;
            gone
        })
    }

    /// Pause (or resume) the timers `pick` selects; returns them.
    pub fn set_paused(&self, paused: bool, mut pick: impl FnMut(&Item) -> bool) -> Vec<Item> {
        let now = now_ms();
        self.edit(|s| {
            let mut out = Vec::new();
            for i in s.items.iter_mut().filter(|i| i.kind == Kind::Timer && pick(i)) {
                match (paused, i.paused_left_ms) {
                    (true, None) => i.paused_left_ms = Some((i.due_ms - now).max(0)),
                    (false, Some(left)) => {
                        i.due_ms = now + left;
                        i.paused_left_ms = None;
                    }
                    _ => continue,
                }
                out.push(i.clone());
            }
            out
        })
    }

    pub fn stopwatch(&self) -> Stopwatch {
        self.read(|s| s.stopwatch)
    }

    pub fn set_stopwatch(&self, sw: Stopwatch) {
        self.edit(|s| s.stopwatch = sw);
    }

    /// Remove and return everything due at `now`.
    pub fn take_due(&self, now: i64) -> Vec<Item> {
        let due = self.read(|s| s.items.iter().any(|i| !i.is_paused() && i.due_ms <= now));
        if !due {
            return Vec::new();
        }
        self.edit(|s| {
            let (due, kept): (Vec<Item>, Vec<Item>) =
                s.items.drain(..).partition(|i| !i.is_paused() && i.due_ms <= now);
            s.items = kept;
            due
        })
    }

    fn next_due(&self) -> Option<i64> {
        self.read(|s| s.items.iter().filter(|i| !i.is_paused()).map(|i| i.due_ms).min())
    }

    /// Send each item when it falls due, until the receiver goes away.
    pub async fn run(&self, tx: mpsc::Sender<Item>) {
        loop {
            for item in self.take_due(now_ms()) {
                if tx.send(item).await.is_err() {
                    return;
                }
            }
            // Wake for the next item, a change, or once a minute (clock jumps, suspend).
            let wait = self.next_due().map_or(60_000, |d| (d - now_ms()).clamp(0, 60_000));
            tokio::select! {
                () = tokio::time::sleep(std::time::Duration::from_millis(wait as u64)) => {}
                () = self.changed.notified() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_list_remove_persist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("schedule.json");
        let s = Schedule::load(Some(&path));
        let now = now_ms();
        s.add(Kind::Timer, "pasta", now + 600_000, 600);
        s.add(Kind::Timer, "", now + 60_000, 60);
        s.add(Kind::Alarm, "", now + 3_600_000, 0);
        assert_eq!(s.list(Kind::Timer).len(), 2);
        assert_eq!(s.list(Kind::Timer)[0].total_s, 60, "soonest first");
        // Survives a restart.
        let s2 = Schedule::load(Some(&path));
        assert_eq!(s2.list(Kind::Timer).len(), 2);
        let gone = s2.remove(Kind::Timer, |i| i.matches_label("the pasta"));
        assert_eq!(gone.len(), 1);
        assert_eq!(s2.list(Kind::Timer).len(), 1);
        assert_eq!(s2.list(Kind::Alarm).len(), 1);
    }

    #[test]
    fn pause_and_due() {
        let s = Schedule::load(None);
        let now = now_ms();
        s.add(Kind::Timer, "", now - 1, 1);
        s.add(Kind::Timer, "slow", now + 10_000, 10);
        let paused = s.set_paused(true, |i| i.label == "slow");
        assert_eq!(paused.len(), 1);
        let due = s.take_due(now + 20_000);
        assert_eq!(due.len(), 1, "a paused timer never falls due");
        let resumed = s.set_paused(false, |_| true);
        assert!(resumed[0].due_ms >= now + 9_000);
    }

    #[test]
    fn stopwatch_counts() {
        let sw = Stopwatch { running_since_ms: Some(1_000), banked_ms: 500 };
        assert_eq!(sw.elapsed_ms(3_000), 2_500);
        assert_eq!(Stopwatch { running_since_ms: None, banked_ms: 500 }.elapsed_ms(9_999), 500);
    }

    #[tokio::test]
    async fn fires_when_due() {
        let s = std::sync::Arc::new(Schedule::load(None));
        let (tx, mut rx) = mpsc::channel(4);
        let runner = s.clone();
        tokio::spawn(async move { runner.run(tx).await });
        s.add(Kind::Reminder, "stretch", now_ms() + 150, 0);
        let item = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv()).await.unwrap().unwrap();
        assert_eq!(item.label, "stretch");
    }
}
