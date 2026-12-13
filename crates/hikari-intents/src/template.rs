//! Phrase templates and the fuzzy matcher.
//!
//! A template is words plus a little syntax:
//!
//! - `{duration}` or `{label:text}`: a typed slot (name, then kind if different)
//! - `(turn up|raise|increase)`: one of several alternatives
//! - `[please]` or `[the|my]`: optional words
//!
//! Templates compile to a small graph. Matching finds the cheapest path through
//! it for the spoken words, allowing for misheard words (fuzzy matches),
//! left-out words and extra words, then turns the cost into a confidence.

use crate::normalize::{is_article, is_filler, is_light, tokens};
use crate::slots::{self, Lexicon, SlotKind, Value};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

#[derive(Debug, Clone, PartialEq)]
pub enum TemplateError {
    Unbalanced(String),
    UnknownSlot(String),
    Empty,
}

impl std::fmt::Display for TemplateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unbalanced(t) => write!(f, "unbalanced brackets in \"{t}\""),
            Self::UnknownSlot(s) => write!(f, "unknown slot type `{s}`"),
            Self::Empty => write!(f, "empty phrase"),
        }
    }
}

#[derive(Debug, Clone)]
enum Node {
    Word(String),
    Slot {
        name: String,
        kind: SlotKind,
    },
    /// Alternatives, each a sequence; `optional` adds an empty alternative.
    Group {
        alts: Vec<Vec<Node>>,
        optional: bool,
    },
}

#[derive(Debug, Clone)]
enum Edge {
    Eps(usize),
    Word(String, usize),
    Slot(usize, usize), // slot index, target
}

/// A compiled phrase template.
#[derive(Debug, Clone)]
pub struct Template {
    pub source: String,
    edges: Vec<Vec<Edge>>,
    slots: Vec<(String, SlotKind)>,
    start: usize,
    end: usize,
    /// Literal words, for quick filtering.
    pub words: Vec<String>,
}

/// One slot as matched.
#[derive(Debug, Clone, PartialEq)]
pub struct Captured {
    pub name: String,
    pub value: Value,
    /// The words the speaker used for it.
    pub said: String,
}

/// A successful match of one template.
#[derive(Debug, Clone)]
pub struct TemplateMatch {
    pub confidence: f32,
    pub slots: Vec<Captured>,
    /// The template read back with the speaker's slot words: "set a timer for 10 minutes".
    pub phrase: String,
}

const SLOT_WEIGHT: f32 = 1.5;
const EXTRA_WORD: f32 = 0.8;
const EXTRA_FILLER: f32 = 0.1;

fn weight(word: &str) -> f32 {
    if is_light(word) { 0.35 } else { 1.0 }
}

impl Template {
    pub fn parse(source: &str) -> Result<Self, TemplateError> {
        let lexed = lex(source);
        let mut pos = 0;
        let seq = parse_seq(&lexed, &mut pos, source)?;
        if pos != lexed.len() {
            return Err(TemplateError::Unbalanced(source.into()));
        }
        if seq.is_empty() {
            return Err(TemplateError::Empty);
        }
        let mut t = Template {
            source: source.into(),
            edges: Vec::new(),
            slots: Vec::new(),
            start: 0,
            end: 0,
            words: Vec::new(),
        };
        t.start = t.state();
        let end = t.build_seq(&seq, t.start);
        t.end = end;
        Ok(t)
    }

    fn state(&mut self) -> usize {
        self.edges.push(Vec::new());
        self.edges.len() - 1
    }

    fn build_seq(&mut self, seq: &[Node], from: usize) -> usize {
        let mut cur = from;
        for node in seq {
            cur = self.build(node, cur);
        }
        cur
    }

    fn build(&mut self, node: &Node, from: usize) -> usize {
        match node {
            Node::Word(w) => {
                let to = self.state();
                self.edges[from].push(Edge::Word(w.clone(), to));
                if !self.words.contains(w) {
                    self.words.push(w.clone());
                }
                to
            }
            Node::Slot { name, kind } => {
                let to = self.state();
                self.slots.push((name.clone(), kind.clone()));
                self.edges[from].push(Edge::Slot(self.slots.len() - 1, to));
                to
            }
            Node::Group { alts, optional } => {
                let join = self.state();
                for alt in alts {
                    let start = self.state();
                    self.edges[from].push(Edge::Eps(start));
                    let end = self.build_seq(alt, start);
                    self.edges[end].push(Edge::Eps(join));
                }
                if *optional {
                    self.edges[from].push(Edge::Eps(join));
                }
                join
            }
        }
    }

    /// The slot names this template fills.
    pub fn slot_names(&self) -> impl Iterator<Item = &str> {
        self.slots.iter().map(|(n, _)| n.as_str())
    }

    /// Match normalised `input` words against this template.
    pub fn matches(&self, input: &[String], cache: &mut SlotCache<'_>) -> Option<TemplateMatch> {
        let n = input.len();
        let states = self.edges.len();
        let idx = |s: usize, i: usize| s * (n + 1) + i;
        let mut best = vec![f32::INFINITY; states * (n + 1)];
        let mut prev: Vec<Option<(usize, Step)>> = vec![None; states * (n + 1)];
        let mut heap = BinaryHeap::new();
        best[idx(self.start, 0)] = 0.0;
        heap.push(Item { cost: 0.0, state: self.start, pos: 0 });

        while let Some(Item { cost, state, pos }) = heap.pop() {
            if cost > best[idx(state, pos)] {
                continue;
            }
            if state == self.end && pos == n {
                break;
            }
            let mut relax = |to_s: usize, to_i: usize, c: f32, step: Step, heap: &mut BinaryHeap<Item>| {
                let nc = cost + c;
                let k = idx(to_s, to_i);
                if nc < best[k] {
                    best[k] = nc;
                    prev[k] = Some((idx(state, pos), step));
                    heap.push(Item { cost: nc, state: to_s, pos: to_i });
                }
            };
            // An extra spoken word the template does not have.
            if pos < n {
                let w = &input[pos];
                // "Add a periodic table", "turn on the lights": an article the
                // phrase leaves out costs about as little as "please".
                let c = if is_filler(w) || is_article(w) { EXTRA_FILLER } else { EXTRA_WORD };
                relax(state, pos + 1, c, Step::Extra, &mut heap);
            }
            for edge in &self.edges[state] {
                match edge {
                    Edge::Eps(to) => relax(*to, pos, 0.0, Step::Eps, &mut heap),
                    Edge::Word(w, to) => {
                        if pos < n {
                            let sim = similarity(w, &input[pos]);
                            if sim >= 1.0 {
                                relax(*to, pos + 1, 0.0, Step::Word(w.clone()), &mut heap);
                            } else if sim >= 0.75 {
                                let c = (1.0 - sim) * 2.0 * weight(w);
                                relax(*to, pos + 1, c, Step::Word(w.clone()), &mut heap);
                            }
                        }
                        relax(*to, pos, weight(w), Step::Word(w.clone()), &mut heap);
                    }
                    Edge::Slot(si, to) => {
                        let (_, kind) = &self.slots[*si];
                        let max = kind.max_words().min(n - pos);
                        for len in 1..=max {
                            if let Some((_, q)) = cache.get(kind, input, pos, pos + len) {
                                let c = (1.0 - q) * SLOT_WEIGHT;
                                relax(*to, pos + len, c, Step::Slot(*si, pos, pos + len), &mut heap);
                            }
                        }
                    }
                }
            }
        }

        let goal = idx(self.end, n);
        let cost = best[goal];
        if !cost.is_finite() {
            return None;
        }
        // Walk back to collect slots, the phrase and the weights seen.
        let mut steps = Vec::new();
        let mut k = goal;
        while let Some((p, step)) = &prev[k] {
            steps.push(step.clone());
            k = *p;
        }
        steps.reverse();
        let mut path_weight = 0.0;
        let mut words = Vec::new();
        let mut captured = Vec::new();
        for step in steps {
            match step {
                Step::Eps => {}
                Step::Extra => path_weight += EXTRA_WORD,
                Step::Word(w) => {
                    path_weight += weight(&w);
                    words.push(w);
                }
                Step::Slot(si, a, b) => {
                    path_weight += SLOT_WEIGHT;
                    let (name, kind) = &self.slots[si];
                    let (value, _) = cache.get(kind, input, a, b)?;
                    let said = input[a..b].join(" ");
                    words.push(said.clone());
                    captured.push(Captured { name: name.clone(), value, said });
                }
            }
        }
        // A match that skipped every literal word means nothing.
        let confidence = (1.0 - cost / path_weight.max(1.0)).clamp(0.0, 1.0);
        Some(TemplateMatch { confidence, slots: captured, phrase: words.join(" ") })
    }
}

#[derive(Debug, Clone)]
enum Step {
    Eps,
    Extra,
    Word(String),
    Slot(usize, usize, usize),
}

#[derive(Debug, PartialEq)]
struct Item {
    cost: f32,
    state: usize,
    pos: usize,
}

impl Eq for Item {}

impl Ord for Item {
    fn cmp(&self, other: &Self) -> Ordering {
        other.cost.total_cmp(&self.cost).then_with(|| other.pos.cmp(&self.pos))
    }
}

impl PartialOrd for Item {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Key: slot kind, start, end, utterance id.
type SlotKey = (String, usize, usize, usize);

/// Slot parses for one utterance, shared by every template tried on it.
pub struct SlotCache<'a> {
    lexicon: &'a dyn Lexicon,
    map: HashMap<SlotKey, Option<(Value, f32)>>,
    id: usize,
}

impl<'a> SlotCache<'a> {
    pub fn new(lexicon: &'a dyn Lexicon) -> Self {
        Self { lexicon, map: HashMap::new(), id: 0 }
    }

    /// Start caching for a different word list.
    pub fn reset(&mut self) {
        self.id += 1;
    }

    fn get(&mut self, kind: &SlotKind, input: &[String], a: usize, b: usize) -> Option<(Value, f32)> {
        let key = (format!("{kind:?}"), self.id, a, b);
        if let Some(v) = self.map.get(&key) {
            return v.clone();
        }
        let v = slots::parse(kind, &input[a..b], self.lexicon);
        self.map.insert(key, v.clone());
        v
    }
}

/// How alike two words are, 0 to 1: by spelling (normalised edit distance)
/// or, failing that, by sound. Numbers must match exactly, and short words
/// must match exactly or sound the same.
pub fn similarity(a: &str, b: &str) -> f32 {
    if a == b {
        return 1.0;
    }
    let numeric = |s: &str| s.chars().any(|c| c.is_ascii_digit());
    if numeric(a) || numeric(b) {
        return 0.0;
    }
    // Speech recognition writes a word as another that sounds like it:
    // "moot" or "mood" for "mute", "mike" for "mic", "newt" for "mute".
    let alike = if a.len() >= 3 && b.len() >= 3 && sounds_same(a, b) { SOUNDS_ALIKE } else { 0.0 };
    if a.len() < 4 || b.len() < 4 {
        return alike;
    }
    spelling(a, b).max(alike)
}

/// Whether two words have the same [`sound_key`], remembering the keys: the
/// matcher compares the same few words many times over.
fn sounds_same(a: &str, b: &str) -> bool {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static KEYS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    }
    KEYS.with(|keys| {
        let mut keys = keys.borrow_mut();
        if keys.len() > 50_000 {
            keys.clear();
        }
        let mut key = |w: &str| {
            if let Some(k) = keys.get(w) {
                k.clone()
            } else {
                let k = sound_key(w);
                keys.insert(w.to_string(), k.clone());
                k
            }
        };
        key(a) == key(b)
    })
}

/// The similarity given to words that sound the same but are spelt differently.
const SOUNDS_ALIKE: f32 = 0.8;

fn spelling(a: &str, b: &str) -> f32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut diag = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let tmp = row[j];
            row[j] = if a[i - 1] == b[j - 1] { diag } else { 1 + diag.min(row[j]).min(row[j - 1]) };
            diag = tmp;
        }
    }
    1.0 - row[b.len()] as f32 / a.len().max(b.len()) as f32
}

/// A rough key for how an English word sounds: consonants as they are
/// usually said, each run of vowels as one "a", a silent final "e" dropped,
/// and a final "d" said as "t". "m" and "n" at the start are one sound, as
/// the recognisers mix them up most: "mute", "moot", "mood" and "newt" all
/// give "mat".
pub fn sound_key(word: &str) -> String {
    let w: Vec<char> = word.chars().filter(char::is_ascii_alphabetic).map(|c| c.to_ascii_lowercase()).collect();
    let mut w: String = w.into_iter().collect();
    for (from, to) in [("kn", "n"), ("wr", "r"), ("ps", "s"), ("wh", "w")] {
        if let Some(rest) = w.strip_prefix(from) {
            w = format!("{to}{rest}");
        }
    }
    if w.len() > 3 && w.ends_with('e') && !w.ends_with("ee") {
        w.pop();
    }
    if w.len() > 3 && w.ends_with("mb") {
        w.pop();
    }
    let w = w.replace("tch", "ch").replace("sch", "sk").replace("ph", "f").replace("gh", "").replace("ck", "k");
    let c: Vec<char> = w.chars().collect();
    let mut out = String::new();
    for (i, &ch) in c.iter().enumerate() {
        let next = c.get(i + 1).copied();
        let last = i + 1 == c.len();
        let sound = match ch {
            'a' | 'e' | 'i' | 'o' | 'u' => 'a',
            'y' if i > 0 => 'a',
            // "ew", "ow", "aw": the w is part of the vowel.
            'w' if i > 0 && matches!(c[i - 1], 'a' | 'e' | 'i' | 'o' | 'u') => 'a',
            'c' if matches!(next, Some('e' | 'i' | 'y')) => 's',
            'c' | 'q' => 'k',
            'z' => 's',
            'x' => {
                out.push('k');
                's'
            }
            'd' if last => 't',
            'n' if i == 0 => 'm',
            other => other,
        };
        if out.ends_with(sound) {
            continue;
        }
        out.push(sound);
    }
    out
}

// ---- template syntax ----

#[derive(Debug, Clone, PartialEq)]
enum Lex {
    Text(String),
    Slot(String),
    Open(char),
    Close(char),
    Bar,
}

fn lex(src: &str) -> Vec<Lex> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut chars = src.chars().peekable();
    let flush = |text: &mut String, out: &mut Vec<Lex>| {
        if !text.trim().is_empty() {
            out.push(Lex::Text(std::mem::take(text)));
        }
        text.clear();
    };
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                flush(&mut text, &mut out);
                let mut name = String::new();
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                    name.push(c);
                }
                out.push(Lex::Slot(name.trim().to_string()));
            }
            '(' | '[' => {
                flush(&mut text, &mut out);
                out.push(Lex::Open(c));
            }
            ')' | ']' => {
                flush(&mut text, &mut out);
                out.push(Lex::Close(c));
            }
            '|' => {
                flush(&mut text, &mut out);
                out.push(Lex::Bar);
            }
            _ => text.push(c),
        }
    }
    flush(&mut text, &mut out);
    out
}

fn parse_seq(lexed: &[Lex], pos: &mut usize, src: &str) -> Result<Vec<Node>, TemplateError> {
    let mut seq = Vec::new();
    while let Some(tok) = lexed.get(*pos) {
        match tok {
            Lex::Text(t) => {
                seq.extend(tokens(t).into_iter().map(Node::Word));
                *pos += 1;
            }
            Lex::Slot(s) => {
                let (name, kind) = match s.split_once(':') {
                    Some((n, k)) => (n.trim(), k.trim()),
                    None => (s.as_str(), s.as_str()),
                };
                let kind = SlotKind::parse(kind).ok_or_else(|| TemplateError::UnknownSlot(kind.into()))?;
                seq.push(Node::Slot { name: name.into(), kind });
                *pos += 1;
            }
            Lex::Open(c) => {
                *pos += 1;
                let mut alts = vec![parse_seq(lexed, pos, src)?];
                while lexed.get(*pos) == Some(&Lex::Bar) {
                    *pos += 1;
                    alts.push(parse_seq(lexed, pos, src)?);
                }
                let close = if *c == '(' { ')' } else { ']' };
                if lexed.get(*pos) != Some(&Lex::Close(close)) {
                    return Err(TemplateError::Unbalanced(src.into()));
                }
                *pos += 1;
                seq.push(Node::Group { alts, optional: *c == '[' });
            }
            Lex::Close(_) | Lex::Bar => break,
        }
    }
    Ok(seq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slots::NoLexicon;

    fn m(t: &str, input: &str) -> Option<TemplateMatch> {
        let t = Template::parse(t).unwrap();
        let mut cache = SlotCache::new(&NoLexicon);
        t.matches(&tokens(input), &mut cache)
    }

    #[test]
    fn exact_and_slots() {
        let r = m("set a timer for {duration}", "set a timer for 10 minutes").unwrap();
        assert!(r.confidence > 0.99, "{}", r.confidence);
        assert_eq!(r.slots[0].value, Value::Duration(600));
        assert_eq!(r.phrase, "set a timer for 10 minutes");
    }

    #[test]
    fn groups_and_options() {
        let t = "(turn|crank) [the] volume up [a bit]";
        assert!(m(t, "turn the volume up").unwrap().confidence > 0.99);
        assert!(m(t, "crank volume up a bit").unwrap().confidence > 0.99);
        assert!(m(t, "turn volume up").unwrap().confidence > 0.99);
    }

    #[test]
    fn tolerance() {
        // Left-out light word.
        let r = m("set a timer for {duration}", "set timer 10 minutes").unwrap();
        assert!(r.confidence > 0.75, "{}", r.confidence);
        // Misheard word.
        let r = m("set a timer for {duration}", "set a timmer for 10 minutes").unwrap();
        assert!(r.confidence > 0.8, "{}", r.confidence);
        // Filler.
        let r = m("what time is it", "um what time is it please").unwrap();
        assert!(r.confidence > 0.9, "{}", r.confidence);
        // Unrelated.
        let r = m("what time is it", "play some music");
        assert!(r.is_none_or(|r| r.confidence < 0.3));
        // Slot must parse.
        assert!(m("set a timer for {duration}", "set a timer for pasta").is_none_or(|r| r.confidence < 0.6));
    }

    #[test]
    fn errors() {
        assert!(matches!(Template::parse("set (a timer"), Err(TemplateError::Unbalanced(_))));
        assert!(matches!(Template::parse("{nope}"), Err(TemplateError::UnknownSlot(_))));
        assert!(matches!(Template::parse("  "), Err(TemplateError::Empty)));
    }

    #[test]
    fn similarity_rules() {
        assert_eq!(similarity("timer", "timer"), 1.0);
        assert!(similarity("timer", "timmer") > 0.8);
        assert_eq!(similarity("up", "us"), 0.0);
        assert_eq!(similarity("10", "11"), 0.0);
        // Sound-alikes, short words included.
        assert!(similarity("mute", "moot") >= 0.8);
        assert!(similarity("mute", "mood") >= 0.8);
        assert!(similarity("mute", "newt") >= 0.8);
        assert!(similarity("mic", "mike") >= 0.8);
        assert!(similarity("max", "macs") >= 0.8);
        assert!(similarity("minimize", "minimise") >= 0.8);
        assert_eq!(similarity("on", "in"), 0.0);
        // Below the matcher's cut-off of 0.75.
        assert!(similarity("mute", "music") < 0.75);
        assert!(similarity("mute", "might") <= 0.8);
        assert_eq!(sound_key("phone"), "fan");
        assert_eq!(sound_key("knight"), "mat");
    }
}
