//! `boot.toml`: reading a boot sequence, and checking it with line numbers.
//!
//! ```toml
//! name = "My boot"
//!
//! [[step]]
//! type = "play_animation"
//! name = "rings"
//! duration = 2.0
//! monitors = "all"
//!
//! [[step]]
//! type = "speak"
//! text = "{greeting}, {name}."
//! ```

use crate::script;
use serde::Deserialize;
use std::fmt;
use std::path::{Path, PathBuf};
use toml::Spanned;

/// Named animations the shell can play.
pub const ANIMATIONS: &[(&str, &str)] = &[
    ("orb", "The orb assembling from its rings"),
    ("rings", "Rings drawing themselves around the centre, with turning ticks"),
    ("scan", "A scan line sweeping down over a grid"),
    ("grid", "A grid drawing outward from the centre"),
    ("glitch", "A burst of flicker and offset bars"),
    ("logo", "HIKARI, letter by letter, with a rule drawing under it"),
];
/// Sounds made in code; a step may also name a WAV file.
pub const SOUNDS: &[&str] = &["boot", "blip", "done", "wake", "error", "alert"];
/// What `run_check` can test.
pub const CHECKS: &[(&str, &str)] = &[
    ("network", "A network route out of this computer"),
    ("internet", "Reaching the internet (a quick DNS lookup)"),
    ("audio", "A sound server to play through"),
    ("microphone", "A microphone to listen with"),
    ("voice", "The speech engine"),
    ("display", "The monitors"),
    ("disk", "Free space on the home drive"),
    ("memory", "Free memory"),
    ("battery", "The battery's charge (passes on mains power)"),
    ("temperature", "The processor's temperature"),
];
pub const TEXT_STYLES: &[&str] = &["title", "subtitle", "line", "caption"];
pub const PLACES: &[&str] = &["center", "left", "right", "top", "bottom", "full"];
pub const TRANSITIONS: &[&str] = &["fade", "slide", "flicker", "expand"];

/// Which monitors a step is shown on: `all`, `voice` (the one with the
/// voice), `primary`, or anything that names a monitor (`left`, `2`,
/// `laptop`, a name you gave it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Monitors {
    All,
    Some(Vec<String>),
}

impl Monitors {
    pub fn names(&self) -> &[String] {
        match self {
            Monitors::All => &[],
            Monitors::Some(v) => v,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Where it starts in boot.toml, from 1; 0 when made by a script.
    pub line: usize,
    pub monitors: Option<Monitors>,
    pub kind: StepKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StepKind {
    PlayAnimation { name: String, seconds: f64 },
    PlaySound { sound: Sound },
    Speak { text: String, wait: bool },
    ShowText { text: String, style: String, seconds: Option<f64>, typewriter: Option<f64> },
    RevealWidget { widget: String, place: String, transition: String, seconds: Option<f64> },
    RunCheck { check: String, label: Option<String> },
    RunCommand { say: String, speak: bool },
    RunScript { code: String, origin: String },
    Wait { seconds: f64 },
    If { when: String, then: Vec<Step>, otherwise: Vec<Step> },
    Parallel { steps: Vec<Step> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Sound {
    Named(String),
    File(PathBuf),
}

impl StepKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            StepKind::PlayAnimation { .. } => "play_animation",
            StepKind::PlaySound { .. } => "play_sound",
            StepKind::Speak { .. } => "speak",
            StepKind::ShowText { typewriter: Some(_), .. } => "typewriter",
            StepKind::ShowText { .. } => "show_text",
            StepKind::RevealWidget { .. } => "reveal_widget",
            StepKind::RunCheck { .. } => "run_check",
            StepKind::RunCommand { .. } => "run_command",
            StepKind::RunScript { .. } => "run_script",
            StepKind::Wait { .. } => "wait",
            StepKind::If { .. } => "if",
            StepKind::Parallel { .. } => "parallel",
        }
    }
}

/// A whole sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    pub name: String,
    pub description: String,
    /// Esc, "skip" or `hikari boot --skip` end it early.
    pub skippable: bool,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Warning,
    Error,
}

/// Something wrong with a sequence, at a line of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub file: String,
    /// From 1; 0 when the whole file is meant.
    pub line: usize,
    pub severity: Severity,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        if self.line > 0 {
            write!(f, "{}:{}: {what}: {}", self.file, self.line, self.message)
        } else {
            write!(f, "{}: {what}: {}", self.file, self.message)
        }
    }
}

/// What reading a file gave: the sequence (unless it is unusable) and every
/// problem found.
#[derive(Debug, Clone, Default)]
pub struct Checked {
    pub sequence: Option<Sequence>,
    pub problems: Vec<Problem>,
}

impl Checked {
    pub fn errors(&self) -> impl Iterator<Item = &Problem> {
        self.problems.iter().filter(|p| p.severity == Severity::Error)
    }
    pub fn ok(&self) -> bool {
        self.sequence.is_some() && self.errors().next().is_none()
    }
}

// ---- The file as written ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "yes")]
    skippable: bool,
    #[serde(default)]
    step: Vec<Spanned<RawStep>>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
    Number(i64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    #[serde(rename = "type")]
    kind: Option<Spanned<String>>,
    monitors: Option<OneOrMany>,
    name: Option<String>,
    duration: Option<f64>,
    sound: Option<String>,
    file: Option<String>,
    text: Option<String>,
    style: Option<String>,
    speed: Option<f64>,
    wait: Option<bool>,
    widget: Option<String>,
    place: Option<String>,
    transition: Option<String>,
    check: Option<String>,
    label: Option<String>,
    say: Option<String>,
    speak: Option<bool>,
    code: Option<Spanned<String>>,
    seconds: Option<f64>,
    when: Option<String>,
    then: Option<Vec<Spanned<RawStep>>>,
    #[serde(rename = "else")]
    otherwise: Option<Vec<Spanned<RawStep>>>,
    steps: Option<Vec<Spanned<RawStep>>>,
}

pub const STEP_TYPES: &[&str] = &[
    "play_animation",
    "play_sound",
    "speak",
    "show_text",
    "typewriter",
    "reveal_widget",
    "run_check",
    "run_command",
    "run_script",
    "wait",
    "if",
    "parallel",
];

/// The line (from 1) of byte `at` in `text`.
pub fn line_of(text: &str, at: usize) -> usize {
    text.get(..at.min(text.len())).map_or(1, |t| t.matches('\n').count() + 1)
}

/// The closest of `options` to `word`, if close enough to be a typo.
pub fn did_you_mean<'a>(word: &str, options: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    options.into_iter().map(|o| (distance(word, o), o)).filter(|(d, _)| *d <= 2).min_by_key(|(d, _)| *d).map(|(_, o)| o)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(row[j + 1] + 1);
            prev = here;
        }
    }
    row[b.len()]
}

/// What a check of a file knows about the world outside it.
pub struct Context<'a> {
    /// The file's name, for messages.
    pub file: String,
    /// Where `file = "…"` paths are relative to.
    pub dir: PathBuf,
    /// Widget names a step may reveal.
    pub widgets: &'a [&'a str],
}

struct Reader<'a, 'c> {
    text: &'a str,
    cx: &'a Context<'c>,
    problems: Vec<Problem>,
}

impl Reader<'_, '_> {
    fn problem(&mut self, line: usize, severity: Severity, message: impl Into<String>) {
        self.problems.push(Problem { file: self.cx.file.clone(), line, severity, message: message.into() });
    }
    fn error(&mut self, line: usize, message: impl Into<String>) {
        self.problem(line, Severity::Error, message);
    }
    fn warn(&mut self, line: usize, message: impl Into<String>) {
        self.problem(line, Severity::Warning, message);
    }

    fn one_of(&mut self, line: usize, what: &str, value: &str, options: &[&str]) -> bool {
        if options.contains(&value) {
            return true;
        }
        let hint = did_you_mean(value, options.iter().copied())
            .map(|o| format!(" (did you mean \"{o}\"?)"))
            .unwrap_or_default();
        self.error(line, format!("unknown {what} \"{value}\"{hint}; use one of {}", options.join(", ")));
        false
    }

    fn steps(&mut self, raw: Vec<Spanned<RawStep>>) -> Vec<Step> {
        raw.into_iter().filter_map(|s| self.step(s)).collect()
    }

    fn step(&mut self, spanned: Spanned<RawStep>) -> Option<Step> {
        let line = line_of(self.text, spanned.span().start);
        let r = spanned.into_inner();
        let Some(kind) = r.kind.as_ref() else {
            self.error(line, format!("a step needs a type: one of {}", STEP_TYPES.join(", ")));
            return None;
        };
        let type_line = line_of(self.text, kind.span().start);
        let kind = kind.get_ref().clone();
        if !self.one_of(type_line, "step type", &kind, STEP_TYPES) {
            return None;
        }
        let monitors = r.monitors.as_ref().map(|m| match m {
            OneOrMany::One(s) if s.trim().eq_ignore_ascii_case("all") => Monitors::All,
            OneOrMany::One(s) => Monitors::Some(vec![s.trim().to_string()]),
            OneOrMany::Number(n) => Monitors::Some(vec![n.to_string()]),
            OneOrMany::Many(v) if v.iter().any(|s| s.trim().eq_ignore_ascii_case("all")) => Monitors::All,
            OneOrMany::Many(v) => Monitors::Some(v.iter().map(|s| s.trim().to_string()).collect()),
        });
        // Fields that mean nothing for this type are probably a mistake.
        let used: &[&str] = match kind.as_str() {
            "play_animation" => &["name", "duration"],
            "play_sound" => &["sound", "file"],
            "speak" => &["text", "wait"],
            "show_text" => &["text", "style", "duration"],
            "typewriter" => &["text", "style", "duration", "speed"],
            "reveal_widget" => &["widget", "place", "transition", "duration"],
            "run_check" => &["check", "label"],
            "run_command" => &["say", "speak"],
            "run_script" => &["file", "code"],
            "wait" => &["seconds"],
            "if" => &["when", "then", "else"],
            _ => &["steps"],
        };
        let given = [
            ("name", r.name.is_some()),
            ("duration", r.duration.is_some()),
            ("sound", r.sound.is_some()),
            ("file", r.file.is_some()),
            ("text", r.text.is_some()),
            ("style", r.style.is_some()),
            ("speed", r.speed.is_some()),
            ("wait", r.wait.is_some()),
            ("widget", r.widget.is_some()),
            ("place", r.place.is_some()),
            ("transition", r.transition.is_some()),
            ("check", r.check.is_some()),
            ("label", r.label.is_some()),
            ("say", r.say.is_some()),
            ("speak", r.speak.is_some()),
            ("code", r.code.is_some()),
            ("seconds", r.seconds.is_some()),
            ("when", r.when.is_some()),
            ("then", r.then.is_some()),
            ("else", r.otherwise.is_some()),
            ("steps", r.steps.is_some()),
        ];
        for (field, set) in given {
            if set && !used.contains(&field) {
                self.warn(line, format!("`{field}` does nothing in a {kind} step; it is ignored"));
            }
        }
        // Err when given but out of range (the step is then dropped).
        let seconds = |reader: &mut Self, field: &str, v: Option<f64>| -> Result<Option<f64>, ()> {
            match v {
                Some(x) if !(0.0..=600.0).contains(&x) || x.is_nan() => {
                    reader.error(line, format!("`{field}` must be between 0 and 600 seconds"));
                    Err(())
                }
                other => Ok(other),
            }
        };
        let text = |reader: &mut Self, v: Option<String>| -> Option<String> {
            match v {
                Some(t) if !t.trim().is_empty() => {
                    for name in crate::template::unknown(&t) {
                        reader.warn(
                            line,
                            format!("{{{name}}} is not a variable I know; it will be left as it is (see `hikari boot --variables`)"),
                        );
                    }
                    Some(t)
                }
                _ => {
                    reader.error(line, format!("a {kind} step needs `text`"));
                    None
                }
            }
        };
        let step_kind = match kind.as_str() {
            "play_animation" => {
                let name = r.name.clone().unwrap_or_else(|| "orb".into());
                let names: Vec<&str> = ANIMATIONS.iter().map(|(n, _)| *n).collect();
                if !self.one_of(line, "animation", &name, &names) {
                    return None;
                }
                let secs = seconds(self, "duration", r.duration).ok()?;
                StepKind::PlayAnimation { name, seconds: secs.unwrap_or(2.0) }
            }
            "play_sound" => match (r.sound, r.file) {
                (Some(s), None) => {
                    if !self.one_of(line, "sound", &s, SOUNDS) {
                        return None;
                    }
                    StepKind::PlaySound { sound: Sound::Named(s) }
                }
                (None, Some(f)) => {
                    let path = self.cx.dir.join(expand_home(&f));
                    if !path.is_file() {
                        self.warn(line, format!("there is no sound file at {}", path.display()));
                    }
                    StepKind::PlaySound { sound: Sound::File(path) }
                }
                _ => {
                    self.error(
                        line,
                        format!("a play_sound step needs `sound` (one of {}) or `file`", SOUNDS.join(", ")),
                    );
                    return None;
                }
            },
            "speak" => StepKind::Speak { text: text(self, r.text)?, wait: r.wait.unwrap_or(true) },
            "show_text" | "typewriter" => {
                let t = text(self, r.text)?;
                let style = r.style.unwrap_or_else(|| if kind == "typewriter" { "line" } else { "title" }.into());
                if !self.one_of(line, "text style", &style, TEXT_STYLES) {
                    return None;
                }
                let secs = seconds(self, "duration", r.duration).ok()?;
                let typewriter = if kind == "typewriter" {
                    match r.speed {
                        Some(s) if s <= 0.0 || s > 1000.0 => {
                            self.error(line, "`speed` is letters a second, between 1 and 1000");
                            return None;
                        }
                        Some(s) => Some(s),
                        None => Some(40.0),
                    }
                } else {
                    None
                };
                StepKind::ShowText { text: t, style, seconds: secs, typewriter }
            }
            "reveal_widget" => {
                let Some(widget) = r.widget else {
                    self.error(line, "a reveal_widget step needs `widget` (see `hikari dashboards --widgets`)");
                    return None;
                };
                if !self.one_of(line, "widget", &widget, self.cx.widgets) {
                    return None;
                }
                let place = r.place.unwrap_or_else(|| "center".into());
                let transition = r.transition.unwrap_or_else(|| "fade".into());
                if !self.one_of(line, "place", &place, PLACES)
                    || !self.one_of(line, "transition", &transition, TRANSITIONS)
                {
                    return None;
                }
                let secs = seconds(self, "duration", r.duration).ok()?;
                StepKind::RevealWidget { widget, place, transition, seconds: secs }
            }
            "run_check" => {
                let Some(check) = r.check else {
                    self.error(line, "a run_check step needs `check`");
                    return None;
                };
                let names: Vec<&str> = CHECKS.iter().map(|(n, _)| *n).collect();
                if !self.one_of(line, "check", &check, &names) {
                    return None;
                }
                StepKind::RunCheck { check, label: r.label }
            }
            "run_command" => match r.say {
                Some(s) if !s.trim().is_empty() => StepKind::RunCommand { say: s, speak: r.speak.unwrap_or(false) },
                _ => {
                    self.error(line, "a run_command step needs `say`: the words, as you would say them to Hikari");
                    return None;
                }
            },
            "run_script" => {
                let (code, origin, base_line) = match (r.code, r.file) {
                    (Some(c), None) => {
                        // A multi-line string drops the newline after its
                        // opening quotes, so its first line is the next one.
                        let at = c.span().start;
                        let opens_block = ["'''\n", "\"\"\"\n", "'''\r\n", "\"\"\"\r\n"]
                            .iter()
                            .any(|q| self.text.get(at..).is_some_and(|t| t.starts_with(q)));
                        let first = line_of(self.text, at) + usize::from(opens_block);
                        (c.into_inner(), self.cx.file.clone(), first)
                    }
                    (None, Some(f)) => {
                        let path = self.cx.dir.join(expand_home(&f));
                        match std::fs::read_to_string(&path) {
                            Ok(c) => (c, path.display().to_string(), 0),
                            Err(e) => {
                                self.error(line, format!("cannot read the script {}: {e}", path.display()));
                                return None;
                            }
                        }
                    }
                    _ => {
                        self.error(line, "a run_script step needs `code` or `file`, not both");
                        return None;
                    }
                };
                if let Err((at, message)) = script::compile(&code) {
                    // Inline code counts from its first line in boot.toml.
                    let at_line = if base_line > 0 { base_line + at.saturating_sub(1) } else { at };
                    let file = if base_line > 0 { self.cx.file.clone() } else { origin.clone() };
                    self.problems.push(Problem {
                        file,
                        line: at_line,
                        severity: Severity::Error,
                        message: format!("script: {message}"),
                    });
                    return None;
                }
                StepKind::RunScript { code, origin }
            }
            "wait" => match seconds(self, "seconds", r.seconds).ok()? {
                Some(s) => StepKind::Wait { seconds: s },
                None => {
                    self.error(line, "a wait step needs `seconds`");
                    return None;
                }
            },
            "if" => {
                let Some(when) = r.when else {
                    self.error(line, "an if step needs `when`, e.g. when = \"time_of_day == \\\"morning\\\"\"");
                    return None;
                };
                if let Err(e) = script::check_condition(&when) {
                    self.error(line, format!("`when`: {e}"));
                    return None;
                }
                let then = self.steps(r.then.unwrap_or_default());
                let otherwise = self.steps(r.otherwise.unwrap_or_default());
                if then.is_empty() && otherwise.is_empty() {
                    self.warn(line, "this if step has nothing in `then` or `else`");
                }
                StepKind::If { when, then, otherwise }
            }
            _ => {
                let steps = self.steps(r.steps.unwrap_or_default());
                if steps.is_empty() {
                    self.warn(line, "this parallel step has no `steps`");
                }
                StepKind::Parallel { steps }
            }
        };
        Some(Step { line, monitors, kind: step_kind })
    }
}

fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(p),
    }
}

/// Read and check a sequence.
pub fn check(text: &str, cx: &Context<'_>) -> Checked {
    let raw: RawFile = match toml::from_str(text) {
        Ok(r) => r,
        Err(e) => {
            let line = e.span().map_or(0, |s| line_of(text, s.start));
            let message = e.message().trim().to_string();
            return Checked {
                sequence: None,
                problems: vec![Problem { file: cx.file.clone(), line, severity: Severity::Error, message }],
            };
        }
    };
    let mut reader = Reader { text, cx, problems: Vec::new() };
    let steps = reader.steps(raw.step);
    if steps.is_empty() && reader.problems.is_empty() {
        reader.warn(0, "there are no steps; add some with [[step]]");
    }
    let sequence = Sequence {
        name: if raw.name.trim().is_empty() { "Boot".into() } else { raw.name },
        description: raw.description,
        skippable: raw.skippable,
        steps,
    };
    Checked { sequence: Some(sequence), problems: reader.problems }
}

/// Every step in a sequence, branches and parallel steps included.
pub fn walk<'a>(steps: &'a [Step], out: &mut Vec<&'a Step>) {
    for s in steps {
        out.push(s);
        match &s.kind {
            StepKind::If { then, otherwise, .. } => {
                walk(then, out);
                walk(otherwise, out);
            }
            StepKind::Parallel { steps } => walk(steps, out),
            _ => {}
        }
    }
}

/// The monitors a step shows on, as ids. Without `monitors` a step shows
/// where its `parallel`, `if` or script step does, else on every monitor
/// (animations) or the voice's monitor (everything else). `all` is every
/// monitor; `voice`, `others` and `primary` are what they say; any other
/// name goes to `find`.
pub fn pick_monitors(
    step: &Step,
    inherited: Option<&[String]>,
    all: &[String],
    voice: &str,
    primary: Option<&str>,
    find: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let Some(m) = &step.monitors else {
        return match inherited {
            Some(i) => i.to_vec(),
            None if matches!(step.kind, StepKind::PlayAnimation { .. }) => all.to_vec(),
            None => vec![voice.to_string()],
        };
    };
    let Monitors::Some(names) = m else { return all.to_vec() };
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let found: Vec<String> = match n.to_lowercase().as_str() {
            "voice" | "main" => vec![voice.to_string()],
            "others" | "other" | "rest" => all.iter().filter(|s| *s != voice).cloned().collect(),
            "primary" => primary.map(str::to_string).into_iter().collect(),
            _ => find(n).into_iter().collect(),
        };
        for f in found {
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out
}
