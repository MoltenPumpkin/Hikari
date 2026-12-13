//! The boot sequence: whether it plays, and playing it.
//!
//! The steps come from `~/.config/hikari/boot.toml` (or the built-in
//! sequence) through `hikari_boot`. They run here, in order, and what they
//! show is added to a [`BootScene`] that is sent to the shell each time it
//! changes. A step that fails is logged and the sequence goes on; a file
//! with errors is not played at all, and Hikari starts as usual.

use crate::conversation::Source;
use crate::state::Daemon;
use hikari_boot::sequence::{Context, Problem, Severity, Sound, Step, StepKind};
use hikari_boot::vars::{self, Value, Vars};
use hikari_boot::{Sequence, script, template};
use hikari_core::ipc::{BootItem, BootReport, BootScene, BootShow, CheckState, Screen, ShellStatus, ToShell, Toast};
use hikari_core::paths::Paths;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// What the daemon knows about the boot sequence.
#[derive(Default)]
pub struct BootState {
    /// The one on screen.
    pub scene: Option<BootScene>,
    skip: Option<watch::Sender<bool>>,
    /// The last run: name, start (ms since the Unix epoch), how it ended.
    pub last: Option<(String, u64, String)>,
    /// Problems from the file and the last run.
    pub problems: Vec<String>,
}

/// The sequence file.
pub fn file(paths: &Paths) -> PathBuf {
    paths.config.join("boot.toml")
}

/// Widget names a sequence may reveal.
pub fn widget_names() -> Vec<&'static str> {
    hikari_core::widgets::CATALOG.iter().map(|w| w.name).collect()
}

/// Read and check the sequence to play: an example by name, boot.toml, or
/// the built-in one. Also says where it came from.
pub fn load(paths: &Paths, example: Option<&str>) -> (hikari_boot::Checked, String) {
    let widgets = widget_names();
    let path = file(paths);
    let (text, source, name) = match example {
        Some(n) => match hikari_boot::example(n) {
            Some(t) => (t.to_string(), format!("the built-in \"{n}\" sequence"), format!("{n}.toml")),
            None => {
                let names: Vec<&str> = hikari_boot::EXAMPLES.iter().map(|(n, _)| *n).collect();
                let problem = Problem {
                    file: "boot".into(),
                    line: 0,
                    severity: Severity::Error,
                    message: format!("there is no built-in sequence called \"{n}\"; there are {}", names.join(", ")),
                };
                return (hikari_boot::Checked { sequence: None, problems: vec![problem] }, String::new());
            }
        },
        None => match std::fs::read_to_string(&path) {
            Ok(t) => (t, path.display().to_string(), path.display().to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (hikari_boot::DEFAULT.to_string(), "built in".into(), "default.toml".into())
            }
            Err(e) => {
                let problem = Problem {
                    file: path.display().to_string(),
                    line: 0,
                    severity: Severity::Error,
                    message: format!("cannot be read: {e}"),
                };
                return (hikari_boot::Checked { sequence: None, problems: vec![problem] }, path.display().to_string());
            }
        },
    };
    let cx = Context { file: name, dir: paths.config.clone(), widgets: &widgets };
    (hikari_boot::check(&text, &cx), source)
}

// ---------------------------------------------------------------- when

/// This boot of the computer, from the kernel.
fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id").map(|s| s.trim().to_string()).unwrap_or_default()
}

fn seen_file(paths: &Paths) -> PathBuf {
    paths.state.join("boot-seen")
}

/// (computer boot id, date) of the last sequence played.
fn last_seen(paths: &Paths) -> (String, String) {
    let text = std::fs::read_to_string(seen_file(paths)).unwrap_or_default();
    let mut lines = text.lines();
    (lines.next().unwrap_or("").to_string(), lines.next().unwrap_or("").to_string())
}

fn mark_seen(paths: &Paths, date: &str) {
    let _ = std::fs::create_dir_all(&paths.state);
    if let Err(e) = std::fs::write(seen_file(paths), format!("{}\n{date}\n", boot_id())) {
        tracing::warn!("could not remember the boot sequence played: {e}");
    }
}

/// Whether the sequence plays as Hikari starts.
pub fn plays_at_start(when: &str, paths: &Paths, today: &str) -> bool {
    let (id, date) = last_seen(paths);
    match when {
        "never" => false,
        "always" => true,
        "daily" => date != today,
        // "startup": once each time the computer starts.
        _ => id.is_empty() || id != boot_id(),
    }
}

// ---------------------------------------------------------------- variables

/// The values conditions, scripts and templates read.
pub fn variables(daemon: &Daemon, first_today: bool) -> Vars {
    let inner = daemon.lock();
    let setup = &inner.setup;
    let zone = jiff::tz::TimeZone::get(&setup.clock.timezone).unwrap_or_else(|_| jiff::tz::TimeZone::system());
    let now = jiff::Timestamp::now().to_zoned_datetime(zone);
    let (h, m) = (i64::from(now.hour()), i64::from(now.minute()));
    let time = if setup.clock.clock_24h {
        format!("{h:02}:{m:02}")
    } else {
        format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" })
    };
    let weekday = now.strftime("%A").to_string();
    let date = format!("{weekday} {} {}", now.day(), now.strftime("%B"));
    let first_name = setup.user_name.split_whitespace().next().unwrap_or("").to_string();
    let (on_battery, percent) = battery();
    let mut v = Vars::examples();
    let t = |s: &str| Value::Text(s.to_string());
    v.set("name", t(&first_name));
    v.set("greeting", t(vars::greeting(h)));
    v.set("time", Value::Text(time));
    v.set("date", Value::Text(date));
    v.set("hour", Value::Int(h));
    v.set("minute", Value::Int(m));
    v.set("time_of_day", t(vars::time_of_day(h)));
    v.set("day_of_week", Value::Text(weekday.to_lowercase()));
    v.set(
        "weekend",
        Value::Bool(matches!(now.weekday(), jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday)),
    );
    v.set("first_boot_today", Value::Bool(first_today));
    v.set("on_battery", Value::Bool(on_battery.unwrap_or(setup.on_battery)));
    v.set("battery_percent", Value::Int(percent.map_or(-1, i64::from)));
    v.set("monitor_count", Value::Int(setup.screens.len() as i64));
    v.set("network_up", Value::Bool(default_route().is_some()));
    v.set("hostname", Value::Text(setup.machine.hostname.clone()));
    v.set("weather_summary", t(""));
    v.set("calendar_next", t(""));
    v
}

/// (on battery, charge) read now from /sys.
fn battery() -> (Option<bool>, Option<u8>) {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else { return (None, None) };
    let mut on_ac = None;
    let mut percent = None;
    for e in entries.flatten() {
        let p = e.path();
        let read = |f: &str| std::fs::read_to_string(p.join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
        match read("type").as_str() {
            "Mains" => on_ac = Some(on_ac.unwrap_or(false) || read("online") == "1"),
            "Battery" if read("scope") != "Device" => percent = percent.or_else(|| read("capacity").parse().ok()),
            _ => {}
        }
    }
    (on_ac.map(|ac| !ac && percent.is_some()), percent)
}

/// The interface with the default route, if any.
fn default_route() -> Option<String> {
    let text = std::fs::read_to_string("/proc/net/route").ok()?;
    text.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() > 2 && f[1] == "00000000").then(|| f[0].to_string())
    })
}

// ---------------------------------------------------------------- playing

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Play a sequence: `example` names a built-in one; otherwise boot.toml.
/// Returns at once with what will play, or why nothing will.
pub fn play(daemon: &Arc<Daemon>, example: Option<&str>, why: &'static str) -> Result<String, String> {
    if daemon.lock().boot.scene.is_some() {
        return Err("a boot sequence is already playing".into());
    }
    let (checked, source) = load(&daemon.paths, example);
    let problems: Vec<String> = checked.problems.iter().map(ToString::to_string).collect();
    for p in &checked.problems {
        match p.severity {
            Severity::Error => tracing::warn!("boot sequence: {p}"),
            Severity::Warning => tracing::info!("boot sequence: {p}"),
        }
    }
    let ok = checked.ok();
    {
        let mut inner = daemon.lock();
        inner.boot.problems = problems.clone();
    }
    let seq = match checked.sequence {
        Some(s) if ok => s,
        _ => {
            let n = problems.iter().filter(|p| p.contains(": error: ")).count().max(1);
            return Err(format!(
                "the boot sequence ({source}) has {n} error{}; check it with `hikari boot --validate`",
                if n == 1 { "" } else { "s" }
            ));
        }
    };
    let name = seq.name.clone();
    let me = daemon.clone();
    tokio::spawn(async move { run(me, seq, why).await });
    Ok(name)
}

/// Play the sequence as Hikari starts, if `boot.when` says so.
pub async fn at_start(daemon: Arc<Daemon>) {
    let (when, today) = {
        let inner = daemon.lock();
        let zone =
            jiff::tz::TimeZone::get(&inner.setup.clock.timezone).unwrap_or_else(|_| jiff::tz::TimeZone::system());
        (inner.config.boot.when.clone(), jiff::Timestamp::now().to_zoned_datetime(zone).date().to_string())
    };
    if !plays_at_start(&when, &daemon.paths, &today) {
        tracing::info!("not playing the boot sequence (boot.when = \"{when}\")");
        return;
    }
    if let Err(e) = play(&daemon, None, "start") {
        tracing::warn!("{e}");
        // Say so where it can be seen, once the shell is up.
        if wait_for_shell(&daemon).await {
            daemon.send(ToShell::Toast(Toast {
                title: "Boot sequence skipped".into(),
                body: "boot.toml has errors: run `hikari boot --validate`".into(),
                screen: None,
                seconds: 8.0,
                warning: true,
            }));
        }
    }
}

/// Wait up to 20 s for a shell to connect and the monitors to be known.
/// A shell started by hand counts as well as one the daemon started.
async fn wait_for_shell(daemon: &Daemon) -> bool {
    for _ in 0..200 {
        let connected = daemon.to_shells.receiver_count() > 0;
        let (known, gone) = {
            let inner = daemon.lock();
            (!inner.setup.screens.is_empty(), matches!(inner.shell, ShellStatus::Off(_) | ShellStatus::Failed(_)))
        };
        if connected && known {
            // Let it open its first windows.
            tokio::time::sleep(Duration::from_millis(300)).await;
            return true;
        }
        if gone && !connected {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// What a running sequence needs.
struct Run {
    daemon: Arc<Daemon>,
    vars: Vars,
    skipped: watch::Receiver<bool>,
    screens: Vec<Screen>,
    voice: String,
    names: std::collections::BTreeMap<String, String>,
    sound: bool,
    speak: bool,
    problems: Vec<String>,
}

async fn run(daemon: Arc<Daemon>, seq: Sequence, why: &'static str) {
    let (tx, rx) = watch::channel(false);
    if !wait_for_shell(&daemon).await {
        tracing::info!("not playing the boot sequence: the HUD is not running");
        return;
    }
    let today = {
        let inner = daemon.lock();
        let zone =
            jiff::tz::TimeZone::get(&inner.setup.clock.timezone).unwrap_or_else(|_| jiff::tz::TimeZone::system());
        jiff::Timestamp::now().to_zoned_datetime(zone).date().to_string()
    };
    let first_today = last_seen(&daemon.paths).1 != today;
    if why == "start" {
        mark_seen(&daemon.paths, &today);
    }
    let vars = variables(&daemon, first_today);
    let started = now_ms();
    let (screens, voice, names, sound, speak) = {
        let mut inner = daemon.lock();
        let setup = &inner.setup;
        let screens = setup.screens.clone();
        let voice = setup
            .surfaces
            .iter()
            .find(|s| s.voice)
            .map(|s| s.screen.id.clone())
            .or_else(|| screens.iter().find(|s| s.primary).map(|s| s.id.clone()))
            .or_else(|| screens.first().map(|s| s.id.clone()))
            .unwrap_or_default();
        let scene = BootScene {
            name: seq.name.clone(),
            started_ms: started,
            screens: screens.iter().map(|s| s.id.clone()).collect(),
            voice_screen: voice.clone(),
            items: Vec::new(),
            ending_ms: None,
            skippable: seq.skippable,
        };
        let out = (screens, voice, inner.monitors.names.clone(), inner.config.boot.sound, inner.config.boot.speak);
        inner.boot.scene = Some(scene.clone());
        inner.boot.skip = seq.skippable.then_some(tx);
        daemon.send(ToShell::Boot(Some(Box::new(scene))));
        out
    };
    tracing::info!("playing the boot sequence \"{}\" ({why})", seq.name);
    daemon.sync_attention();
    let mut r =
        Run { daemon: daemon.clone(), vars, skipped: rx, screens, voice, names, sound, speak, problems: Vec::new() };
    r.steps(&seq.steps, None).await;
    let skipped = *r.skipped.borrow();
    if skipped {
        daemon.talk.voice.send(hikari_audio::Request::Hush);
    }
    // Fade out, then hand over to the HUD.
    {
        let mut inner = daemon.lock();
        if let Some(scene) = inner.boot.scene.as_mut() {
            scene.ending_ms = Some(now_ms());
            daemon.send(ToShell::Boot(Some(Box::new(scene.clone()))));
        }
    }
    tokio::time::sleep(Duration::from_millis(if skipped { 450 } else { 900 })).await;
    let ended = if skipped {
        "skipped".to_string()
    } else if r.problems.is_empty() {
        "finished".to_string()
    } else {
        format!("finished with {} problem{}", r.problems.len(), if r.problems.len() == 1 { "" } else { "s" })
    };
    tracing::info!("boot sequence {ended}");
    {
        let mut inner = daemon.lock();
        inner.boot.scene = None;
        inner.boot.skip = None;
        inner.boot.last = Some((seq.name.clone(), started, ended));
        inner.boot.problems.extend(r.problems);
        daemon.send(ToShell::Boot(None));
    }
    daemon.sync_attention();
}

/// End the sequence playing; false when none is, or it cannot be skipped.
pub fn skip(daemon: &Daemon) -> bool {
    let inner = daemon.lock();
    match &inner.boot.skip {
        Some(tx) if !*tx.borrow() => {
            tracing::info!("boot sequence skipped");
            let _ = tx.send(true);
            true
        }
        _ => false,
    }
}

/// Words that end the sequence when heard during it, without the wake word.
pub fn is_skip(heard: &str) -> bool {
    let words: String = heard
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .filter(|w| !matches!(*w, "hikari" | "please" | "the" | "this" | "it" | "now" | "ok" | "okay"))
        .collect::<Vec<_>>()
        .join(" ");
    matches!(
        words.as_str(),
        "skip"
            | "skip intro"
            | "skip boot"
            | "skip sequence"
            | "skip boot sequence"
            | "skip animation"
            | "stop"
            | "enough"
    )
}

type Boxed<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

impl Run {
    fn skipped(&self) -> bool {
        *self.skipped.borrow()
    }

    /// Sleep, ending early when skipped.
    async fn wait(&mut self, seconds: f64) {
        if seconds <= 0.0 || self.skipped() {
            return;
        }
        let mut rx = self.skipped.clone();
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs_f64(seconds)) => {}
            _ = rx.wait_for(|s| *s) => {}
        }
    }

    fn problem(&mut self, step: &Step, message: String) {
        let at = if step.line > 0 { format!("line {}: ", step.line) } else { String::new() };
        tracing::warn!("boot sequence: {at}{} step: {message}", step.kind.type_name());
        self.problems.push(format!("{at}{} step: {message}", step.kind.type_name()));
    }

    /// The monitors a step shows on.
    fn resolve(&self, step: &Step, inherited: Option<&[String]>) -> Vec<String> {
        let all: Vec<String> = self.screens.iter().map(|s| s.id.clone()).collect();
        let primary = self.screens.iter().find(|s| s.primary).map(|s| s.id.as_str());
        hikari_boot::sequence::pick_monitors(step, inherited, &all, &self.voice, primary, |n| {
            hikari_display::plan::resolve(&self.screens, &self.names, n).map(|s| s.id.clone())
        })
    }

    /// Add to the scene; returns the item's index.
    fn add(&self, item: BootItem) -> usize {
        let mut inner = self.daemon.lock();
        let Some(scene) = inner.boot.scene.as_mut() else { return 0 };
        // One title, one subtitle and one caption on each monitor at a time.
        if let BootShow::Text { style, .. } = &item.show
            && style != "line"
        {
            for old in &mut scene.items {
                if let BootShow::Text { style: s, .. } = &old.show
                    && s == style
                    && old.until_ms.is_none_or(|u| u > item.at_ms)
                    && old.screens.iter().any(|x| item.screens.contains(x))
                {
                    old.until_ms = Some(item.at_ms);
                }
            }
        }
        scene.items.push(item);
        let at = scene.items.len() - 1;
        self.daemon.send(ToShell::Boot(Some(Box::new(scene.clone()))));
        at
    }

    fn change(&self, index: usize, f: impl FnOnce(&mut BootItem)) {
        let mut inner = self.daemon.lock();
        let Some(scene) = inner.boot.scene.as_mut() else { return };
        if let Some(item) = scene.items.get_mut(index) {
            f(item);
            self.daemon.send(ToShell::Boot(Some(Box::new(scene.clone()))));
        }
    }

    fn steps<'a>(&'a mut self, steps: &'a [Step], inherited: Option<&'a [String]>) -> Boxed<'a> {
        Box::pin(async move {
            for step in steps {
                if self.skipped() {
                    return;
                }
                self.step(step, inherited).await;
            }
        })
    }

    fn step<'a>(&'a mut self, step: &'a Step, inherited: Option<&'a [String]>) -> Boxed<'a> {
        Box::pin(async move {
            let screens = self.resolve(step, inherited);
            let now = now_ms();
            match &step.kind {
                StepKind::PlayAnimation { name, seconds } => {
                    // Scans and glitches pass; the others stay until the end.
                    let passes = matches!(name.as_str(), "scan" | "glitch");
                    let until = passes.then(|| now + (seconds * 1000.0) as u64);
                    self.add(BootItem {
                        at_ms: now,
                        until_ms: until,
                        screens,
                        show: BootShow::Animation { name: name.clone(), seconds: *seconds as f32 },
                    });
                    self.wait(*seconds).await;
                }
                StepKind::PlaySound { sound } => {
                    if self.sound {
                        play_sound(&self.daemon, sound);
                    }
                }
                StepKind::Speak { text, wait } => {
                    let text = template::fill(text, &self.vars);
                    if text.trim().is_empty() {
                        return;
                    }
                    self.add(BootItem {
                        at_ms: now,
                        until_ms: None,
                        screens,
                        show: BootShow::Text { text: text.clone(), style: "caption".into(), typewriter: None },
                    });
                    let spoken = self.speak && self.daemon.talk.voice.speak(&text).is_some();
                    if *wait {
                        let rate = f64::from(self.daemon.lock().config.voice.speech_rate.max(0.5));
                        let words = text.split_whitespace().count() as f64;
                        let estimate = 0.5 + words / (2.6 * rate);
                        if spoken {
                            self.wait_for_speech(estimate).await;
                        } else {
                            self.wait(estimate.min(3.0)).await;
                        }
                    }
                }
                StepKind::ShowText { text, style, seconds, typewriter } => {
                    let text = template::fill(text, &self.vars);
                    self.add(BootItem {
                        at_ms: now,
                        until_ms: seconds.map(|s| now + (s * 1000.0) as u64),
                        screens,
                        show: BootShow::Text {
                            text: text.clone(),
                            style: style.clone(),
                            typewriter: typewriter.map(|t| t as f32),
                        },
                    });
                    // Let typing finish before the next step.
                    if let Some(cps) = typewriter {
                        self.wait(text.chars().count() as f64 / cps + 0.2).await;
                    }
                }
                StepKind::RevealWidget { widget, place, transition, seconds } => {
                    self.add(BootItem {
                        at_ms: now,
                        until_ms: seconds.map(|s| now + (s * 1000.0) as u64),
                        screens,
                        show: BootShow::Widget {
                            kind: widget.clone(),
                            place: place.clone(),
                            transition: transition.clone(),
                        },
                    });
                }
                StepKind::RunCheck { check, label } => {
                    let label = label.clone().unwrap_or_else(|| check_label(check).into());
                    let index = self.add(BootItem {
                        at_ms: now,
                        until_ms: None,
                        screens,
                        show: BootShow::Check {
                            label: label.clone(),
                            state: CheckState::Running,
                            detail: String::new(),
                        },
                    });
                    let (state, detail) =
                        tokio::join!(run_check(&self.daemon, check), tokio::time::sleep(Duration::from_millis(380)),).0;
                    self.change(index, |item| {
                        item.show = BootShow::Check { label: label.clone(), state, detail: detail.clone() };
                    });
                    if self.sound && state == CheckState::Passed {
                        play_sound(&self.daemon, &Sound::Named("blip".into()));
                    }
                    if state == CheckState::Failed {
                        tracing::info!("boot check {check}: {detail}");
                    }
                }
                StepKind::RunCommand { say, speak } => {
                    let words = template::fill(say, &self.vars);
                    let answer = self.daemon.talk.respond(&self.daemon, &words, Source::Typed { speak: *speak }).await;
                    if !answer.ok {
                        let why = if answer.say.is_empty() { "it failed".to_string() } else { answer.say.clone() };
                        self.problem(step, format!("\"{words}\": {why}"));
                    }
                    if !answer.say.is_empty() {
                        self.add(BootItem {
                            at_ms: now_ms(),
                            until_ms: None,
                            screens,
                            show: BootShow::Text {
                                text: answer.say.clone(),
                                style: "caption".into(),
                                typewriter: None,
                            },
                        });
                        if *speak && self.speak && self.daemon.talk.voice.speak(&answer.say).is_some() {
                            let words = answer.say.split_whitespace().count() as f64;
                            self.wait_for_speech(0.5 + words / 2.6).await;
                        }
                    }
                }
                StepKind::RunScript { code, origin } => {
                    let (code, vars) = (code.clone(), self.vars.clone());
                    let ran = tokio::task::spawn_blocking(move || script::run(&code, &vars)).await;
                    match ran {
                        Ok(Ok(steps)) => {
                            let at: Vec<String> = screens;
                            let steps: Vec<Step> = steps.into_iter().map(|s| Step { line: step.line, ..s }).collect();
                            self.steps(&steps, Some(&at)).await;
                        }
                        Ok(Err(e)) => self.problem(step, format!("script ({origin}): {e}")),
                        Err(e) => self.problem(step, format!("script ({origin}): {e}")),
                    }
                }
                StepKind::Wait { seconds } => self.wait(*seconds).await,
                StepKind::If { when, then, otherwise } => match script::eval_condition(when, &self.vars) {
                    Ok(yes) => {
                        let branch = if yes { then } else { otherwise };
                        let inherit = step.monitors.as_ref().map(|_| screens);
                        let inherit = inherit.as_deref().or(inherited);
                        self.steps(branch, inherit).await;
                    }
                    Err(e) => self.problem(step, format!("`when`: {e}")),
                },
                StepKind::Parallel { steps } => {
                    let inherit = step.monitors.as_ref().map(|_| screens);
                    let inherit = inherit.as_deref().or(inherited);
                    // Each branch gets its own runner; they share the scene.
                    let mut branches = Vec::new();
                    for s in steps {
                        let mut r = self.fork();
                        let inherit = inherit.map(<[String]>::to_vec);
                        let s = s.clone();
                        branches.push(async move {
                            r.step(&s, inherit.as_deref()).await;
                            r.problems
                        });
                    }
                    for problems in futures_join(branches).await {
                        self.problems.extend(problems);
                    }
                }
            }
        })
    }

    fn fork(&self) -> Run {
        Run {
            daemon: self.daemon.clone(),
            vars: self.vars.clone(),
            skipped: self.skipped.clone(),
            screens: self.screens.clone(),
            voice: self.voice.clone(),
            names: self.names.clone(),
            sound: self.sound,
            speak: self.speak,
            problems: Vec::new(),
        }
    }

    /// Wait for speech to finish: until Hikari has spoken and stopped, or
    /// a little past the estimate.
    async fn wait_for_speech(&mut self, estimate: f64) {
        use hikari_core::ipc::VoicePhase;
        let start = std::time::Instant::now();
        let limit = Duration::from_secs_f64(estimate * 1.6 + 2.0);
        let mut began = false;
        while start.elapsed() < limit && !self.skipped() {
            let speaking = self.daemon.lock().voice.phase == VoicePhase::Speaking;
            if speaking {
                began = true;
            } else if began || (start.elapsed().as_secs_f64() > estimate + 1.5) {
                break;
            }
            self.wait(0.1).await;
        }
    }
}

/// Run futures together and collect their outputs in order.
async fn futures_join<F: Future<Output = T>, T>(futures: Vec<F>) -> Vec<T> {
    let mut pinned: Vec<Pin<Box<F>>> = futures.into_iter().map(Box::pin).collect();
    let mut out: Vec<Option<T>> = pinned.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (i, f) in pinned.iter_mut().enumerate() {
            if out[i].is_none() {
                match f.as_mut().poll(cx) {
                    std::task::Poll::Ready(v) => out[i] = Some(v),
                    std::task::Poll::Pending => pending = true,
                }
            }
        }
        if pending { std::task::Poll::Pending } else { std::task::Poll::Ready(()) }
    })
    .await;
    out.into_iter().flatten().collect()
}

// ---------------------------------------------------------------- sounds

/// Play a sound: built-in ones through the speech worker when it runs,
/// otherwise (and files always) with the desktop's player.
fn play_sound(daemon: &Daemon, sound: &Sound) {
    use hikari_audio::Sound as S;
    let file = match sound {
        Sound::Named(n) => {
            let s = match n.as_str() {
                "boot" => S::Boot,
                "blip" => S::Blip,
                "done" => S::Done,
                "wake" => S::Wake,
                "error" => S::Error,
                _ => S::Alarm,
            };
            if daemon.talk.voice.send(hikari_audio::Request::Chime { sound: s }) {
                return;
            }
            let path = daemon.paths.cache.join("sounds").join(format!("{n}.wav"));
            if !path.is_file() {
                let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
                if let Err(e) = hikari_audio::sound::write_wav(
                    &path,
                    &hikari_audio::sound::chime(s),
                    hikari_audio::sound::CHIME_RATE,
                ) {
                    tracing::warn!("could not write {}: {e}", path.display());
                    return;
                }
            }
            path
        }
        Sound::File(p) => p.clone(),
    };
    tokio::spawn(async move {
        for player in [&["pw-play"][..], &["paplay"], &["aplay", "-q"]] {
            let mut cmd = tokio::process::Command::new(player[0]);
            cmd.args(&player[1..]).arg(&file).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
            cmd.stderr(std::process::Stdio::null());
            match cmd.spawn() {
                Ok(mut child) => {
                    let _ = tokio::time::timeout(Duration::from_secs(30), child.wait()).await;
                    return;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    tracing::debug!("{}: {e}", player[0]);
                    return;
                }
            }
        }
        tracing::debug!("no sound player found for {}", file.display());
    });
}

// ---------------------------------------------------------------- checks

fn check_label(check: &str) -> &'static str {
    match check {
        "network" => "NETWORK",
        "internet" => "INTERNET",
        "audio" => "AUDIO",
        "microphone" => "MICROPHONE",
        "voice" => "VOICE ENGINE",
        "display" => "DISPLAYS",
        "disk" => "STORAGE",
        "memory" => "MEMORY",
        "battery" => "POWER",
        "temperature" => "THERMALS",
        _ => "CHECK",
    }
}

fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g >= 100.0 { format!("{g:.0} GB") } else { format!("{g:.1} GB") }
}

/// Run one check: how it went, and a few words on what was found.
async fn run_check(daemon: &Arc<Daemon>, check: &str) -> (CheckState, String) {
    use CheckState::{Failed, Passed, Warning};
    match check {
        "network" => match default_route() {
            Some(dev) => (Passed, format!("ONLINE VIA {}", dev.to_uppercase())),
            None => (Warning, "NO NETWORK ROUTE".into()),
        },
        "internet" => {
            let lookup = tokio::net::lookup_host("wikipedia.org:443");
            match tokio::time::timeout(Duration::from_secs(3), lookup).await {
                Ok(Ok(mut a)) => match a.next() {
                    Some(_) => (Passed, "REACHABLE".into()),
                    None => (Warning, "NAMES DO NOT RESOLVE".into()),
                },
                Ok(Err(_)) => (Warning, "NAMES DO NOT RESOLVE".into()),
                Err(_) => (Warning, "NO ANSWER IN 3 S".into()),
            }
        }
        "audio" => {
            let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
            let has = |p: &str| runtime.as_ref().is_some_and(|r| r.join(p).exists());
            if has("pipewire-0") {
                (Passed, "PIPEWIRE".into())
            } else if has("pulse/native") {
                (Passed, "PULSEAUDIO".into())
            } else {
                let server = daemon.lock().profile.audio.server.to_string();
                if server == "none" { (Warning, "NO SOUND SERVER".into()) } else { (Passed, server.to_uppercase()) }
            }
        }
        "microphone" => {
            let n: u32 = daemon.lock().profile.audio.cards.iter().map(|c| c.capture_devices).sum();
            if n > 0 {
                (Passed, format!("{n} INPUT{}", if n == 1 { "" } else { "S" }))
            } else {
                (Warning, "NONE FOUND".into())
            }
        }
        "voice" => {
            let enabled = daemon.lock().config.voice.enabled;
            if !enabled {
                (Warning, "SWITCHED OFF".into())
            } else if daemon.talk.voice.is_running() {
                (Passed, "READY".into())
            } else {
                let status = daemon.talk.voice.status();
                (Warning, status.to_uppercase().chars().take(40).collect())
            }
        }
        "display" => {
            let inner = daemon.lock();
            let s = &inner.setup.screens;
            let sizes: Vec<String> = s.iter().map(|m| format!("{}×{}", m.width_px, m.height_px)).collect();
            let what = format!("{} MONITOR{} · {}", s.len(), if s.len() == 1 { "" } else { "S" }, sizes.join(" + "));
            if s.is_empty() { (Failed, "NONE FOUND".into()) } else { (Passed, what) }
        }
        "disk" => {
            let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
            match free_space(&home) {
                Some((free, total)) if total > 0 => {
                    let share = free as f64 / total as f64;
                    let text = format!("{} FREE OF {}", gb(free), gb(total));
                    let state = if share < 0.02 {
                        Failed
                    } else if share < 0.10 {
                        Warning
                    } else {
                        Passed
                    };
                    (state, text)
                }
                _ => (Warning, "UNKNOWN".into()),
            }
        }
        "memory" => {
            let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
            let field = |name: &str| -> Option<u64> {
                text.lines()
                    .find(|l| l.starts_with(name))?
                    .split_whitespace()
                    .nth(1)?
                    .parse::<u64>()
                    .ok()
                    .map(|k| k * 1024)
            };
            match (field("MemAvailable:"), field("MemTotal:")) {
                (Some(free), Some(total)) if total > 0 => {
                    let state = if (free as f64) < total as f64 * 0.05 { Warning } else { Passed };
                    (state, format!("{} FREE OF {}", gb(free), gb(total)))
                }
                _ => (Warning, "UNKNOWN".into()),
            }
        }
        "battery" => match battery() {
            (_, None) => (Passed, "MAINS POWER".into()),
            (Some(false) | None, Some(p)) => (Passed, format!("CHARGING · {p}%")),
            (Some(true), Some(p)) if p < 10 => (Failed, format!("ON BATTERY · {p}%")),
            (Some(true), Some(p)) if p < 25 => (Warning, format!("ON BATTERY · {p}%")),
            (Some(true), Some(p)) => (Passed, format!("ON BATTERY · {p}%")),
        },
        "temperature" => match hottest() {
            Some(c) if c >= 90.0 => (Failed, format!("{c:.0} °C")),
            Some(c) if c >= 80.0 => (Warning, format!("{c:.0} °C")),
            Some(c) => (Passed, format!("{c:.0} °C")),
            None => (Passed, "NO SENSORS".into()),
        },
        other => (Failed, format!("UNKNOWN CHECK {other}")),
    }
}

/// (free, total) bytes on the filesystem holding `path`.
fn free_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string and a statvfs we own.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frag = st.f_frsize as u64;
    Some((st.f_bavail as u64 * frag, st.f_blocks as u64 * frag))
}

/// The hottest thermal zone, in °C.
fn hottest() -> Option<f64> {
    let entries = std::fs::read_dir("/sys/class/thermal").ok()?;
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("thermal_zone"))
        .filter_map(|e| std::fs::read_to_string(e.path().join("temp")).ok()?.trim().parse::<f64>().ok())
        .map(|m| m / 1000.0)
        .filter(|c| (1.0..150.0).contains(c))
        .reduce(f64::max)
}

/// What `hikari boot` shows.
pub fn report(daemon: &Daemon) -> BootReport {
    let (checked, source) = load(&daemon.paths, None);
    let inner = daemon.lock();
    let mut problems: Vec<String> = checked.problems.iter().map(ToString::to_string).collect();
    for p in &inner.boot.problems {
        if !problems.contains(p) {
            problems.push(p.clone());
        }
    }
    BootReport {
        playing: inner.boot.scene.as_ref().map(|s| s.name.clone()),
        source,
        when: inner.config.boot.when.clone(),
        last: inner.boot.last.clone(),
        problems,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_words() {
        for s in ["skip", "Skip!", "skip it", "Hikari, skip the intro", "okay stop", "skip this please"] {
            assert!(is_skip(s), "{s}");
        }
        for s in ["skip to the next song", "stop the music", "what time is it", ""] {
            assert!(!is_skip(s), "{s}");
        }
    }

    #[test]
    fn plays_once_per_computer_start_or_day() {
        let dir = std::env::temp_dir().join(format!("hikari-boot-test-{}", std::process::id()));
        let paths = Paths { state: dir.clone(), ..Paths::from_env(|_| None) };
        let _ = std::fs::remove_file(seen_file(&paths));
        assert!(plays_at_start("startup", &paths, "2026-12-13"));
        assert!(plays_at_start("daily", &paths, "2026-12-13"));
        mark_seen(&paths, "2026-12-13");
        assert_eq!(plays_at_start("startup", &paths, "2026-12-13"), boot_id().is_empty());
        assert!(!plays_at_start("daily", &paths, "2026-12-13"));
        assert!(plays_at_start("daily", &paths, "2026-12-14"));
        assert!(plays_at_start("always", &paths, "2026-12-13"));
        assert!(!plays_at_start("never", &paths, "2026-12-14"));
        let _ = std::fs::remove_file(seen_file(&paths));
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn every_widget_a_sequence_may_reveal_exists() {
        let names = widget_names();
        for (n, text) in hikari_boot::EXAMPLES {
            let cx = Context { file: format!("{n}.toml"), dir: PathBuf::from("/"), widgets: &names };
            let c = hikari_boot::check(text, &cx);
            assert!(c.problems.is_empty(), "{n}: {:?}", c.problems);
        }
    }
}
