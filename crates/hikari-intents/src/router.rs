//! The router: from an utterance to one or more scored commands.
//!
//! The whole utterance is scored as one command, and also split at pauses and
//! joining words ("and", "then", "also"). The split with the best overall
//! score wins, so "set a timer for 5 minutes and turn the volume up" becomes
//! two commands while "random number between 3 and 5" stays one.

use crate::normalize::{self, tokens_with_breaks};
use crate::slots::Lexicon;
use crate::spec::{CommandSpec, SpecError};
use crate::template::{Captured, SlotCache, Template, similarity};
use std::collections::HashMap;

/// Confidence thresholds (configurable as `voice.high_confidence` and
/// `voice.medium_confidence`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    /// At or above: run straight away.
    pub high: f32,
    /// At or above (and below `high`): ask "Did you mean …?".
    pub medium: f32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self { high: 0.8, medium: 0.55 }
    }
}

/// How sure the router is about a part of an utterance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    High,
    Medium,
    Low,
}

/// One command matched against (part of) an utterance.
#[derive(Debug, Clone)]
pub struct Match {
    pub command: String,
    pub confidence: f32,
    pub slots: Vec<Captured>,
    /// The phrase read back: "set a timer for 10 minutes".
    pub phrase: String,
}

impl Match {
    pub fn slot(&self, name: &str) -> Option<&crate::slots::Value> {
        self.slots.iter().find(|s| s.name == name).map(|s| &s.value)
    }
}

/// One command's worth of an utterance, with its best matches.
#[derive(Debug, Clone)]
pub struct Part {
    /// The normalised words of this part.
    pub text: String,
    /// Best match per command, most confident first (at most 3).
    pub matches: Vec<Match>,
}

impl Part {
    pub fn best(&self) -> Option<&Match> {
        self.matches.first()
    }

    /// High only when the best match is also clearly ahead of the next command.
    pub fn level(&self, t: &Thresholds) -> Level {
        let Some(best) = self.best() else { return Level::Low };
        let runner_up = self.matches.get(1).map_or(0.0, |m| m.confidence);
        if best.confidence >= t.high && best.confidence - runner_up >= 0.04 {
            Level::High
        } else if best.confidence >= t.medium {
            Level::Medium
        } else {
            Level::Low
        }
    }
}

#[derive(Debug, Clone)]
pub struct Routing {
    pub parts: Vec<Part>,
}

struct Entry {
    spec: CommandSpec,
    templates: Vec<Template>,
}

pub struct Router {
    entries: Vec<Entry>,
    pub thresholds: Thresholds,
}

const CONNECTORS: &[&[&str]] =
    &[&["and", "then"], &["and", "also"], &["after", "that"], &["and"], &["then"], &["also"], &["plus", "then"]];

impl Router {
    /// Compile `specs`. A later command with the same id replaces an earlier
    /// one, so user files can override built-ins. Returns the router and any
    /// problems found (bad templates are skipped, not fatal).
    pub fn new(specs: Vec<CommandSpec>) -> (Self, Vec<SpecError>) {
        let mut errors = Vec::new();
        let mut entries: Vec<Entry> = Vec::new();
        for spec in specs {
            let mut templates = Vec::new();
            for p in &spec.phrases {
                match Template::parse(p) {
                    Ok(t) => templates.push(t),
                    Err(e) => {
                        errors.push(SpecError { origin: spec.id.clone(), message: format!("phrase \"{p}\": {e}") });
                    }
                }
            }
            if templates.is_empty() {
                continue;
            }
            if let Some(old) = entries.iter_mut().find(|e| e.spec.id == spec.id) {
                *old = Entry { spec, templates };
            } else {
                entries.push(Entry { spec, templates });
            }
        }
        (Self { entries, thresholds: Thresholds::default() }, errors)
    }

    pub fn commands(&self) -> impl Iterator<Item = &CommandSpec> {
        self.entries.iter().map(|e| &e.spec)
    }

    pub fn command(&self, id: &str) -> Option<&CommandSpec> {
        self.entries.iter().find(|e| e.spec.id == id).map(|e| &e.spec)
    }

    /// Route an utterance (with or without the wake word).
    pub fn route(&self, text: &str, lexicon: &dyn Lexicon) -> Routing {
        let all = tokens_with_breaks(text);
        // Drop a leading wake word, even when followed by a pause.
        let plain: Vec<String> = all.iter().filter(|w| *w != "|").cloned().collect();
        let skip = plain.len() - normalize::strip_wake(&plain).len();
        let mut toks = Vec::new();
        let mut seen = 0;
        for w in all {
            if w == "|" {
                if seen > skip {
                    toks.push(w);
                }
                continue;
            }
            seen += 1;
            if seen > skip {
                toks.push(w);
            }
        }
        // Words and the cut points between them.
        let mut words: Vec<String> = Vec::new();
        let mut cuts: Vec<(usize, usize)> = Vec::new(); // (index of first removed word, how many removed)
        let mut i = 0;
        while i < toks.len() {
            if toks[i] == "|" {
                // A pause, perhaps followed by a connector.
                let at = words.len();
                let mut removed = 0;
                if let Some(c) = connector_at(&toks, i + 1) {
                    for w in &toks[i + 1..i + 1 + c] {
                        words.push(w.clone());
                    }
                    removed = c;
                    i += c;
                }
                if at > 0 {
                    cuts.push((at, removed));
                }
                i += 1;
                continue;
            }
            if let Some(c) = connector_at(&toks, i)
                && !words.is_empty()
            {
                cuts.push((words.len(), c));
                for w in &toks[i..i + c] {
                    words.push(w.clone());
                }
                i += c;
                continue;
            }
            words.push(toks[i].clone());
            i += 1;
        }
        cuts.retain(|c| c.0 > 0 && c.0 + c.1 < words.len());
        cuts.truncate(8);

        let mut cache = SlotCache::new(lexicon);
        let mut memo: HashMap<(usize, usize), Part> = HashMap::new();
        let mut part = |a: usize, b: usize, cache: &mut SlotCache<'_>| -> Part {
            memo.entry((a, b))
                .or_insert_with(|| {
                    cache.reset();
                    let w = &words[a..b];
                    Part { text: w.join(" "), matches: self.match_words(w, cache) }
                })
                .clone()
        };

        let whole = part(0, words.len(), &mut cache);
        let whole_score = whole.best().map_or(0.0, |m| m.confidence);
        let mut best_parts = vec![whole];
        let mut best_score = whole_score;
        for mask in 1u32..(1 << cuts.len()) {
            let chosen: Vec<(usize, usize)> =
                cuts.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, c)| *c).collect();
            let mut bounds = Vec::new();
            let mut start = 0;
            for (at, removed) in &chosen {
                bounds.push((start, *at));
                start = at + removed;
            }
            bounds.push((start, words.len()));
            if bounds.iter().any(|(a, b)| a >= b) {
                continue;
            }
            let parts: Vec<Part> = bounds.iter().map(|(a, b)| part(*a, *b, &mut cache)).collect();
            let confs: Vec<f32> = parts.iter().map(|p| p.best().map_or(0.0, |m| m.confidence)).collect();
            if confs.iter().any(|c| *c < self.thresholds.medium) {
                continue;
            }
            let total: usize = bounds.iter().map(|(a, b)| b - a).sum();
            let weighted: f32 =
                bounds.iter().zip(&confs).map(|((a, b), c)| c * (b - a) as f32).sum::<f32>() / total.max(1) as f32;
            let score = weighted - 0.03 * (parts.len() - 1) as f32;
            if score > best_score + 0.02 {
                best_score = score;
                best_parts = parts;
            }
        }
        Routing { parts: best_parts }
    }

    /// Score every command against already-normalised words.
    pub fn match_words(&self, words: &[String], cache: &mut SlotCache<'_>) -> Vec<Match> {
        if words.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<Match> = Vec::new();
        for e in &self.entries {
            let mut best: Option<Match> = None;
            for t in &e.templates {
                let related =
                    t.words.is_empty() || t.words.iter().any(|tw| words.iter().any(|w| similarity(tw, w) >= 0.75));
                if !related {
                    continue;
                }
                if let Some(m) = t.matches(words, cache)
                    && best.as_ref().is_none_or(|b| m.confidence > b.confidence)
                {
                    best = Some(Match {
                        command: e.spec.id.clone(),
                        confidence: m.confidence,
                        slots: m.slots,
                        phrase: m.phrase,
                    });
                }
            }
            if let Some(b) = best.filter(|b| b.confidence > 0.2) {
                out.push(b);
            }
        }
        out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        out.truncate(3);
        out
    }
}

fn connector_at(toks: &[String], i: usize) -> Option<usize> {
    CONNECTORS
        .iter()
        .find(|c| toks.get(i..i + c.len()).is_some_and(|w| w.iter().zip(c.iter()).all(|(a, b)| a == b)))
        .map(|c| c.len())
}
