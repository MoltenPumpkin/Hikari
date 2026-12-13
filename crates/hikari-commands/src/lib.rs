//! Hikari's built-in commands: the command files ([`builtin`]), their
//! handlers, and the timers, alarms and reminders they create ([`schedule`]).
//!
//! The daemon routes an utterance with [`hikari_intents::Router`], asks for
//! confirmation where needed ([`Commands::confirm_prompt`]), then calls
//! [`Commands::run`], which returns what to say plus any effects on Hikari
//! itself (show the HUD, switch theme, stop talking).

pub mod apps;
pub mod audio;
pub mod builtin;
pub mod bus;
pub mod login;
pub mod media;
pub mod schedule;
pub mod speech;
pub mod spotify;
pub mod system;
pub mod util;

use hikari_core::profile::{SystemProfile, TemperatureUnit};
use hikari_intents::slots::Value;
use hikari_intents::{CommandSpec, Lexicon, Match, Router, TimeOfDay, calc, units};
use jiff::ZonedDateTime as Zoned;
use jiff::tz::TimeZone;
use schedule::{Item, Kind, Schedule, Stopwatch, now_ms};
use speech::{duration as say_duration, join, sentence};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// Changes to Hikari itself that a command asks for; the daemon applies them.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    ShowHud,
    HideHud,
    /// Show the HUD on another monitor.
    MoveHud(hikari_core::ipc::MoveTarget),
    /// Change or describe the monitor layout; the daemon says how it went.
    Monitors(hikari_core::ipc::MonitorAction),
    SetTheme(String),
    /// Stop speaking, silence ringing, drop a pending question.
    Stop,
    /// Say the last answer again.
    Repeat,
    /// Once the reply has been spoken, play this on Spotify ("Song by Artist").
    PlayAfterSpeaking(String),
}

/// The result of a command.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    /// Spoken and shown. Empty means "nothing to say".
    pub say: String,
    /// Extra lines for the HUD and the terminal (lists, details).
    pub detail: Vec<String>,
    pub effects: Vec<Effect>,
    pub ok: bool,
}

impl Response {
    pub fn say(text: impl Into<String>) -> Self {
        Self { say: text.into(), ok: true, ..Default::default() }
    }

    pub fn fail(text: impl Into<String>) -> Self {
        Self { say: text.into(), ok: false, ..Default::default() }
    }

    pub fn quiet() -> Self {
        Self { ok: true, ..Default::default() }
    }

    pub fn detail(mut self, lines: impl IntoIterator<Item = String>) -> Self {
        self.detail.extend(lines);
        self
    }

    pub fn effect(mut self, e: Effect) -> Self {
        self.effects.push(e);
        self
    }
}

/// What the commands need to know about Hikari and the system.
#[derive(Clone)]
pub struct Context {
    pub profile: Arc<SystemProfile>,
    /// (id, display name) of each theme.
    pub themes: Vec<(String, String)>,
    /// (id, display name) of each dashboard.
    pub dashboards: Vec<(String, String)>,
    /// The monitors connected now, and the names given them in monitors.toml.
    pub screens: Vec<hikari_core::ipc::Screen>,
    pub monitor_names: std::collections::BTreeMap<String, String>,
    /// Names of the saved monitor profiles.
    pub profiles: Vec<String>,
    pub spotify: hikari_core::config::SpotifyConfig,
    pub welcome_home: hikari_core::config::WelcomeHomeConfig,
}

impl Context {
    /// A context with this machine's facts and nothing else.
    pub fn new(profile: Arc<SystemProfile>) -> Self {
        Self {
            profile,
            themes: Vec::new(),
            dashboards: Vec::new(),
            screens: Vec::new(),
            monitor_names: Default::default(),
            profiles: Vec::new(),
            spotify: Default::default(),
            welcome_home: Default::default(),
        }
    }
}

pub struct Commands {
    pub schedule: Arc<Schedule>,
    buses: bus::Buses,
    sys: system::Sys,
    apps: RwLock<Arc<apps::Index>>,
    ctx: RwLock<Context>,
    rng: Mutex<(util::Rng, usize)>,
    pub spotify: spotify::Spotify,
}

/// Names for slots that depend on this machine: installed apps and themes.
pub struct Names {
    apps: Arc<apps::Index>,
    ctx: Context,
}

/// Lower case letters and digits only: "Minimal Clock" and "minimal-clock" agree.
fn squash(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// An exact (id or name) match, or else one containing `words` when they are
/// long enough not to match by accident.
fn find_named(list: &[(String, String)], words: &str) -> Option<(String, f32)> {
    let w = squash(words);
    if w.is_empty() {
        return None;
    }
    if let Some((id, _)) = list.iter().find(|(id, name)| squash(id) == w || squash(name) == w) {
        return Some((id.clone(), 1.0));
    }
    if w.len() < 4 {
        return None;
    }
    list.iter().find(|(id, name)| squash(id).contains(&w) || squash(name).contains(&w)).map(|(id, _)| (id.clone(), 0.8))
}

impl Lexicon for Names {
    fn find(&self, kind: &str, words: &str) -> Option<(String, f32)> {
        match kind {
            "app" => self.apps.find(words).map(|(a, q)| (a.name.clone(), q)),
            "theme" => {
                let w = hikari_core::theme::normalize_id(words);
                self.ctx
                    .themes
                    .iter()
                    .find(|(id, name)| *id == w || hikari_core::theme::normalize_id(name) == w)
                    .map(|(id, _)| (id.clone(), 1.0))
            }
            "dashboard" => find_named(&self.ctx.dashboards, words),
            "profile" => {
                let list: Vec<(String, String)> = self.ctx.profiles.iter().map(|p| (p.clone(), p.clone())).collect();
                find_named(&list, words)
            }
            "monitor" => hikari_display::plan::resolve(&self.ctx.screens, &self.ctx.monitor_names, words)
                .map(|s| (s.id.clone(), 1.0)),
            _ => None,
        }
    }
}

impl Commands {
    pub fn new(schedule: Arc<Schedule>, ctx: Context) -> Self {
        let token_file = hikari_core::paths::Paths::from_process_env().state.join("spotify.json");
        Self::with_spotify(schedule, ctx.clone(), spotify::Spotify::new(token_file, ctx.spotify))
    }

    /// With a Spotify client of your own (for tests).
    pub fn with_spotify(schedule: Arc<Schedule>, ctx: Context, spotify: spotify::Spotify) -> Self {
        Self {
            schedule,
            buses: bus::Buses::default(),
            sys: system::Sys::default(),
            apps: RwLock::new(Arc::new(apps::Index::load(&apps::dirs()))),
            ctx: RwLock::new(ctx),
            rng: Mutex::new((util::Rng::new(), usize::MAX)),
            spotify,
        }
    }

    pub fn set_context(&self, ctx: Context) {
        if ctx.spotify != self.spotify.config() {
            self.spotify.set_config(ctx.spotify.clone());
        }
        *self.ctx.write().unwrap_or_else(std::sync::PoisonError::into_inner) = ctx;
    }

    fn ctx(&self) -> Context {
        self.ctx.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Show a desktop notification; `urgent` keeps it on screen until dismissed.
    pub async fn notify(&self, summary: &str, body: &str, urgent: bool) -> Result<(), String> {
        let conn = self.buses.session().await?;
        let mut hints = std::collections::HashMap::new();
        hints.insert("urgency", zbus::Variant::U8(if urgent { 2 } else { 1 }));
        let actions: Vec<&str> = Vec::new();
        let body = ("Hikari", 0u32, "alarm-symbolic", summary, body, actions, hints, -1i32);
        bus::call(
            conn,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "Notify",
            &body,
        )
        .await
        .map(|_| ())
    }

    /// The player to show (playing first, else paused) and what it has
    /// loaded; `None` when no player is open.
    pub async fn media_snapshot(&self) -> Option<(media::Player, media::Details)> {
        let player = media::current(&self.buses).await.ok()?;
        let conn = self.buses.session().await.ok()?;
        let details = media::details(conn, &player).await;
        Some((player, details))
    }

    /// Whether any media player is playing.
    pub async fn any_playing(&self) -> bool {
        !media::playing(&self.buses).await.is_empty()
    }

    /// Whether the screen is locked; `None` when nothing could say.
    pub async fn screen_locked(&self) -> Option<bool> {
        login::locked(&self.buses).await
    }

    /// Pause every playing player; returns their bus names, to resume later.
    pub async fn pause_players(&self) -> Vec<String> {
        let mut paused = Vec::new();
        for p in media::playing(&self.buses).await {
            if media::action(&self.buses, &p, "Pause").await.is_ok() {
                paused.push(p.bus_name);
            }
        }
        paused
    }

    /// Resume players paused by [`Self::pause_players`].
    pub async fn resume_players(&self, names: &[String]) {
        for name in names {
            let p = media::Player { bus_name: name.clone(), identity: String::new(), status: String::new() };
            let _ = media::action(&self.buses, &p, "Play").await;
        }
    }

    fn spotify_on(&self, ctx: &Context) -> Result<(), String> {
        if ctx.spotify.enabled { Ok(()) } else { Err("Spotify is turned off in hikari.toml".into()) }
    }

    /// Find and play something on Spotify; returns what to say.
    pub async fn play_song(&self, said: &str, want: spotify::Want) -> Result<String, String> {
        self.spotify_on(&self.ctx())?;
        let item = self.spotify.find(said, want).await.map_err(|e| e.to_string())?;
        self.spotify.play(&item).await.map_err(|e| e.to_string())
    }

    /// Re-read the installed apps (after installing or removing one).
    pub fn reload_apps(&self) {
        *self.apps.write().unwrap_or_else(std::sync::PoisonError::into_inner) =
            Arc::new(apps::Index::load(&apps::dirs()));
    }

    pub fn lexicon(&self) -> Names {
        Names { apps: self.apps.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone(), ctx: self.ctx() }
    }

    fn zone(&self) -> TimeZone {
        let tz = &self.ctx().profile.locale.timezone;
        TimeZone::get(tz).unwrap_or_else(|_| TimeZone::system())
    }

    fn now(&self) -> Zoned {
        jiff::Timestamp::now().to_zoned_datetime(self.zone())
    }

    fn h24(&self) -> bool {
        self.ctx().profile.locale.clock_24h
    }

    fn at(&self, ms: i64) -> Zoned {
        jiff::Timestamp::from_millisecond(ms).unwrap_or_else(|_| jiff::Timestamp::now()).to_zoned_datetime(self.zone())
    }

    /// The question to ask before running a command that needs confirmation.
    pub fn confirm_prompt(&self, spec: &CommandSpec, m: &Match) -> String {
        match spec.handler() {
            "power.lock" => "Lock the screen?".into(),
            "power.sleep" => "Put the computer to sleep?".into(),
            "power.logout" => "Log out now? Apps that are open will close.".into(),
            "power.reboot" => "Restart the computer now?".into(),
            "power.shutdown" => "Shut down the computer now?".into(),
            _ => format!("Do you want me to {}?", m.phrase),
        }
    }

    /// What Hikari says when a timer, alarm or reminder falls due.
    pub fn fired_message(&self, item: &Item) -> String {
        let label = tidy_label(&item.label);
        match item.kind {
            Kind::Timer if !label.is_empty() => format!("Your {label} timer is done."),
            Kind::Timer => {
                // "a 5 minute timer", "a 1 hour 30 minute timer".
                let d = say_duration(item.total_s).replace(" and ", " ");
                let d = d.replace("hours", "hour").replace("minutes", "minute").replace("seconds", "second");
                format!("Your {d} timer is done.")
            }
            Kind::Alarm => {
                let t = speech::clock(&self.now(), self.h24());
                if label.is_empty() {
                    format!("It's {t}. This is your alarm.")
                } else {
                    format!("It's {t}. Alarm: {label}.")
                }
            }
            Kind::Reminder if !label.is_empty() => format!("Reminder: {}.", second_person(&label)),
            Kind::Reminder => "This is your reminder.".into(),
        }
    }

    /// Run a matched command.
    pub async fn run(&self, router: &Router, spec: &CommandSpec, m: &Match) -> Response {
        if spec.run.is_some() || spec.say.is_some() {
            return self.user_command(spec, m);
        }
        let r = self.builtin(router, spec.handler(), m).await;
        match r {
            Ok(r) => r,
            Err(e) => Response::fail(failure(&e)),
        }
    }

    fn user_command(&self, spec: &CommandSpec, m: &Match) -> Response {
        let fill = |s: &str| {
            let mut out = s.to_string();
            for c in &m.slots {
                out = out.replace(&format!("{{{}}}", c.name), &c.said);
            }
            out
        };
        if let Some(argv) = &spec.run {
            let argv: Vec<String> = argv.iter().map(|a| fill(a)).collect();
            if let Some((prog, args)) = argv.split_first()
                && let Err(e) = util::spawn_detached(prog, args, None)
            {
                return Response::fail(format!("I couldn't run {prog}: {e}"));
            }
        }
        match &spec.say {
            Some(s) => Response::say(fill(s)),
            None => Response::say("Done."),
        }
    }

    async fn builtin(&self, router: &Router, handler: &str, m: &Match) -> Result<Response, String> {
        let text = |name: &str| m.slot(name).and_then(Value::as_text).map(str::to_string);
        let percent = |name: &str| match m.slot(name) {
            Some(Value::Percent(p)) => Some(*p),
            Some(Value::Number(n)) => Some(*n),
            _ => None,
        };
        let number = |name: &str| match m.slot(name) {
            Some(Value::Number(n)) => Some(*n),
            _ => None,
        };
        let all = m.phrase.split_whitespace().any(|w| w == "all");
        let ctx = self.ctx();
        let h24 = ctx.profile.locale.clock_24h;
        Ok(match handler {
            // ---- time ----
            "time.now" => Response::say(format!("It's {}.", speech::clock(&self.now(), h24))),
            "time.date" => Response::say(format!("Today is {}.", speech::date(&self.now(), month_first(&ctx)))),
            "time.day" => Response::say(format!("It's {}.", speech::weekday(&self.now()))),
            "time.in" => {
                let Some(Value::Place { zone, name }) = m.slot("place") else { return Err("which place?".into()) };
                let tz = TimeZone::get(zone).map_err(|_| format!("I don't know the time zone for {name}"))?;
                let there = jiff::Timestamp::now().to_zoned_datetime(tz);
                let here = self.now();
                let day = if there.date() != here.date() {
                    format!(" on {}", speech::weekday(&there))
                } else {
                    String::new()
                };
                Response::say(format!("It's {}{day} in {}.", speech::clock(&there, h24), title_case(name)))
            }

            // ---- timers ----
            "timer.set" => {
                let Some(Value::Duration(secs)) = m.slot("duration") else { return Err("for how long?".into()) };
                if *secs > 7 * 86_400 {
                    return Err("timers can run for up to a week".into());
                }
                let label = text("label").map(|l| tidy_label(&l)).unwrap_or_default();
                self.schedule.add(Kind::Timer, &label, now_ms() + *secs as i64 * 1000, *secs);
                let what = if label.is_empty() { "Timer".to_string() } else { sentence(&format!("{label} timer")) };
                Response::say(format!("{what} set for {}.", say_duration(*secs)))
            }
            "timer.cancel" => self.cancel(Kind::Timer, "timer", text("label"), all),
            "timer.status" => {
                let label = text("label");
                let timers: Vec<Item> = self
                    .schedule
                    .list(Kind::Timer)
                    .into_iter()
                    .filter(|t| label.as_deref().is_none_or(|l| t.matches_label(l)))
                    .collect();
                let now = now_ms();
                let describe = |t: &Item| {
                    let left = say_duration((t.left_ms(now) as u64).div_ceil(1000));
                    let paused = if t.is_paused() { ", paused" } else { "" };
                    let name = tidy_label(&t.label);
                    if name.is_empty() {
                        format!("{left} left{paused}")
                    } else {
                        format!("{left} left on {name}{paused}")
                    }
                };
                match timers.as_slice() {
                    [] => Response::say("You don't have any timers running."),
                    [t] => Response::say(format!("{}.", sentence(&describe(t)))),
                    many => Response::say(format!(
                        "You have {} timers: {}.",
                        many.len(),
                        join(&many.iter().map(describe).collect::<Vec<_>>())
                    )),
                }
            }
            "timer.pause" | "timer.resume" => {
                let pause = handler == "timer.pause";
                let label = text("label");
                let changed = self.schedule.set_paused(pause, |t| label.as_deref().is_none_or(|l| t.matches_label(l)));
                let verb = if pause { "Paused" } else { "Resumed" };
                match changed.len() {
                    0 if pause => Response::say("There's no running timer to pause."),
                    0 => Response::say("There's no paused timer."),
                    1 => Response::say(format!("{verb}.")),
                    n => Response::say(format!("{verb} {n} timers.")),
                }
            }

            // ---- alarms ----
            "alarm.set" => {
                let Some(Value::Time(t)) = m.slot("time") else { return Err("for what time?".into()) };
                let tomorrow = m.phrase.contains("tomorrow");
                let due = next_at(&self.now(), *t, tomorrow);
                let label = text("label").map(|l| tidy_label(&l)).unwrap_or_default();
                self.schedule.add(Kind::Alarm, &label, due.timestamp().as_millisecond(), 0);
                let mut r = Response::say(format!(
                    "Alarm set for {}.",
                    speech::when(&due, &self.now(), h24).trim_start_matches("at ")
                ));
                if t.hour24().is_none() && t.hour <= 12 {
                    r.detail.push(format!("Say \"{t} AM\" or \"{t} PM\" to be exact."));
                }
                r
            }
            "alarm.cancel" => {
                if let Some(Value::Time(t)) = m.slot("time") {
                    let gone = self.schedule.remove(Kind::Alarm, |a| {
                        let z = self.at(a.due_ms);
                        z.minute() as u8 == t.minute
                            && t.hour24().map_or(z.hour() as u8 % 12 == t.hour % 12, |h| z.hour() as u8 == h)
                    });
                    match gone.len() {
                        0 => Response::say(format!("You don't have an alarm at {t}.")),
                        1 => Response::say("Alarm cancelled."),
                        n => Response::say(format!("Cancelled {n} alarms.")),
                    }
                } else {
                    self.cancel(Kind::Alarm, "alarm", text("label"), all)
                }
            }
            "alarm.list" => {
                let alarms = self.schedule.list(Kind::Alarm);
                let now = self.now();
                let list: Vec<String> = alarms.iter().map(|a| speech::when(&self.at(a.due_ms), &now, h24)).collect();
                match list.as_slice() {
                    [] => Response::say("You don't have any alarms set."),
                    [one] => Response::say(format!("You have an alarm {one}.")),
                    many => Response::say(format!("You have {} alarms: {}.", many.len(), join(many))),
                }
            }

            // ---- reminders ----
            "reminder.in" | "reminder.at" => {
                let label = text("text").map(|t| t.trim_start_matches("to ").to_string()).unwrap_or_default();
                let (due, when) = if handler == "reminder.in" {
                    let Some(Value::Duration(s)) = m.slot("duration") else {
                        return Err("when should I remind you?".into());
                    };
                    (now_ms() + *s as i64 * 1000, format!("in {}", say_duration(*s)))
                } else {
                    let Some(Value::Time(t)) = m.slot("time") else { return Err("when should I remind you?".into()) };
                    let due = next_at(&self.now(), *t, m.phrase.contains("tomorrow"));
                    (due.timestamp().as_millisecond(), speech::when(&due, &self.now(), h24))
                };
                self.schedule.add(Kind::Reminder, &label, due, 0);
                if label.is_empty() {
                    Response::say(format!("OK, I'll remind you {when}."))
                } else {
                    Response::say(format!("OK, I'll remind you to {} {when}.", second_person(&label)))
                }
            }
            "reminder.list" => {
                let now = self.now();
                let list: Vec<String> = self
                    .schedule
                    .list(Kind::Reminder)
                    .iter()
                    .map(|r| {
                        let when = speech::when(&self.at(r.due_ms), &now, h24);
                        if r.label.is_empty() { when } else { format!("{} {when}", second_person(&r.label)) }
                    })
                    .collect();
                match list.as_slice() {
                    [] => Response::say("You don't have any reminders."),
                    [one] => Response::say(format!("You have one reminder: {one}.")),
                    many => Response::say(format!("You have {} reminders.", many.len())).detail(many.iter().cloned()),
                }
            }
            "reminder.cancel" => {
                let label = text("text");
                let n = self.schedule.list(Kind::Reminder).len();
                if label.is_none() && (all || n <= 1 || m.phrase.contains("reminders")) {
                    let gone = self.schedule.remove(Kind::Reminder, |_| true);
                    match gone.len() {
                        0 => Response::say("You don't have any reminders."),
                        1 => Response::say("Reminder cancelled."),
                        k => Response::say(format!("Cancelled {k} reminders.")),
                    }
                } else {
                    self.cancel(Kind::Reminder, "reminder", label, all)
                }
            }

            // ---- stopwatch ----
            "stopwatch.start" => {
                let sw = self.schedule.stopwatch();
                if sw.running_since_ms.is_some() {
                    Response::say(format!(
                        "The stopwatch is already running: {}.",
                        say_duration((sw.elapsed_ms(now_ms()) / 1000) as u64)
                    ))
                } else {
                    self.schedule
                        .set_stopwatch(Stopwatch { running_since_ms: Some(now_ms()), banked_ms: sw.banked_ms });
                    Response::say(if sw.banked_ms > 0 { "Stopwatch resumed." } else { "Stopwatch started." })
                }
            }
            "stopwatch.stop" => {
                let sw = self.schedule.stopwatch();
                let elapsed = sw.elapsed_ms(now_ms());
                if sw.running_since_ms.is_none() && elapsed == 0 {
                    Response::say("The stopwatch isn't running.")
                } else {
                    self.schedule.set_stopwatch(Stopwatch { running_since_ms: None, banked_ms: elapsed });
                    Response::say(format!("Stopped at {}.", stopwatch_text(elapsed)))
                }
            }
            "stopwatch.status" => {
                let sw = self.schedule.stopwatch();
                let e = sw.elapsed_ms(now_ms());
                match (sw.running_since_ms, e) {
                    (None, 0) => Response::say("The stopwatch isn't running."),
                    (None, _) => Response::say(format!("The stopwatch is stopped at {}.", stopwatch_text(e))),
                    _ => Response::say(format!("{}.", sentence(&stopwatch_text(e)))),
                }
            }
            "stopwatch.reset" => {
                let restart = m.phrase.contains("restart");
                self.schedule.set_stopwatch(Stopwatch { running_since_ms: restart.then(now_ms), banked_ms: 0 });
                Response::say(if restart { "Stopwatch restarted." } else { "Stopwatch reset." })
            }

            // ---- calculator ----
            "calc.eval" => {
                let Some(Value::Expr { text, value }) = m.slot("expr") else {
                    return Err("what should I work out?".into());
                };
                let said = m.slots.iter().find(|s| s.name == "expr").map(|s| s.said.clone()).unwrap_or_default();
                Response::say(format!("{} is {}.", sentence(&said), calc::format(*value)))
                    .detail([format!("{text} = {}", calc::format(*value))])
            }
            "calc.convert" => {
                let value = number("value").unwrap_or(1.0);
                let (Some(from), Some(to)) = (text("from"), text("to")) else {
                    return Err("convert what to what?".into());
                };
                let (Some(f), Some(t)) = (units::find(&from), units::find(&to)) else {
                    return Err("I don't know one of those units".into());
                };
                match units::convert(value, f, t) {
                    Some(v) => Response::say(format!("{} is {}.", units::describe(value, f), units::describe(v, t))),
                    None => Response::fail(format!("I can't convert {} to {}.", f.many, t.many)),
                }
            }

            // ---- fun ----
            "fun.coin" => Response::say(if self.random(0, 1) == 0 { "Heads." } else { "Tails." }),
            "fun.dice" => {
                let count = number("count").unwrap_or(1.0).clamp(1.0, 20.0) as i64;
                let sides = number("sides").unwrap_or(6.0).clamp(2.0, 1000.0) as i64;
                let rolls: Vec<i64> = (0..count).map(|_| self.random(1, sides)).collect();
                if count == 1 {
                    Response::say(format!("You rolled {} {}.", article(rolls[0]), rolls[0]))
                } else {
                    let list: Vec<String> = rolls.iter().map(i64::to_string).collect();
                    Response::say(format!("You rolled {}. That's {} in total.", join(&list), rolls.iter().sum::<i64>()))
                }
            }
            "fun.random" => {
                let low = number("low").unwrap_or(1.0).round() as i64;
                let high = number("high")
                    .unwrap_or(if number("low").is_some() { low as f64 + 100.0 } else { 100.0 })
                    .round() as i64;
                Response::say(format!("{}.", self.random(low, high)))
            }
            "fun.joke" => Response::say(self.pick(include_str!("../data/jokes.txt"))),
            "fun.fact" => Response::say(self.pick(include_str!("../data/facts.txt"))),

            // ---- volume and microphone ----
            "volume.up" | "volume.down" => {
                let step = percent("amount").unwrap_or(10.0);
                let v = audio::change_volume(if handler == "volume.up" { step } else { -step }).await?;
                Response::say(format!("Volume {}%.", v.round()))
            }
            "volume.set" => {
                let v = percent("level").ok_or("to what level?")?;
                audio::set_volume(v).await?;
                Response::say(format!("Volume set to {}%.", v.round()))
            }
            "volume.get" => {
                let (v, muted) = audio::volume().await?;
                if muted {
                    Response::say(format!("The sound is muted. The volume is at {}%.", v.round()))
                } else {
                    Response::say(format!("The volume is at {}%.", v.round()))
                }
            }
            "volume.mute" => {
                audio::set_mute(true).await?;
                Response::say("Muted.")
            }
            "volume.unmute" => {
                audio::set_mute(false).await?;
                Response::say("Sound on.")
            }
            "mic.mute" => {
                audio::set_mic_mute(true).await?;
                Response::say("Microphone muted.").detail([
                    "I can't hear you while it's muted. Unmute it with: hikari say \"unmute the mic\"".to_string(),
                ])
            }
            "mic.unmute" => {
                audio::set_mic_mute(false).await?;
                Response::say("Microphone on.")
            }

            // ---- media ----
            "media.play" | "media.pause" | "media.next" | "media.previous" => {
                let p = media::current(&self.buses).await?;
                let (method, done) = match handler {
                    "media.play" => ("Play", "Playing"),
                    "media.pause" => ("Pause", "Paused"),
                    "media.next" => ("Next", "Next track"),
                    _ => ("Previous", "Previous track"),
                };
                media::action(&self.buses, &p, method)
                    .await
                    .map_err(|e| format!("{} didn't respond: {e}", p.identity))?;
                Response::say(format!("{done}."))
            }
            "media.now" => {
                let p = media::current(&self.buses).await?;
                let conn = self.buses.session().await?;
                match media::now_playing(conn, &p).await {
                    Some((title, Some(artist))) if p.status == "Playing" => {
                        Response::say(format!("This is {title}, by {artist}."))
                    }
                    Some((title, None)) if p.status == "Playing" => Response::say(format!("This is {title}.")),
                    Some((title, _)) => {
                        Response::say(format!("Nothing is playing. {} is paused on {title}.", p.identity))
                    }
                    None => Response::say(format!("{} is open, but I can't see what's loaded.", p.identity)),
                }
            }

            // ---- spotify ----
            "spotify.play" => {
                let said = text("query").ok_or("what should I play?")?;
                Response::say(self.play_song(&said, spotify::want_from(&m.phrase, &said)).await?)
            }
            "spotify.queue" => {
                self.spotify_on(&ctx)?;
                let said = text("query").ok_or("what should I add?")?;
                let item = self.spotify.find(&said, spotify::Want::Track).await.map_err(|e| e.to_string())?;
                Response::say(self.spotify.queue(&item).await.map_err(|e| e.to_string())?)
            }
            "spotify.liked" => {
                self.spotify_on(&ctx)?;
                Response::say(self.spotify.play_liked().await.map_err(|e| e.to_string())?)
            }
            "spotify.like" => {
                self.spotify_on(&ctx)?;
                Response::say(self.spotify.like_current().await.map_err(|e| e.to_string())?)
            }
            "spotify.shuffle_on" | "spotify.shuffle_off" => {
                self.spotify_on(&ctx)?;
                let on = handler == "spotify.shuffle_on";
                Response::say(self.spotify.shuffle(on).await.map_err(|e| e.to_string())?)
            }
            "fun.welcome_home" => {
                let w = &ctx.welcome_home;
                if !w.enabled {
                    return Err("that greeting is turned off".into());
                }
                let lines: Vec<&str> = w.lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
                let mut r = Response::say(lines.join(" ")).effect(Effect::ShowHud);
                if !w.song.trim().is_empty() && ctx.spotify.enabled {
                    r = r.effect(Effect::PlayAfterSpeaking(w.song.trim().to_string()));
                }
                r
            }

            // ---- brightness ----
            "brightness.up" | "brightness.down" | "brightness.set" => {
                let (dev, cur, max) = self.sys.backlight().ok_or(
                    "I can't find a screen I can dim. Brightness works on laptop panels; external monitors aren't supported yet",
                )?;
                let now = f64::from(cur) / f64::from(max) * 100.0;
                let target = match handler {
                    "brightness.set" => percent("level").ok_or("to what level?")?,
                    "brightness.up" => now + percent("amount").unwrap_or(10.0),
                    _ => now - percent("amount").unwrap_or(10.0),
                }
                .clamp(1.0, 100.0);
                let raw = ((target / 100.0) * f64::from(max)).round().max(1.0) as u32;
                login::set_brightness(&self.buses, &dev, raw).await.or_else(|e| {
                    std::fs::write(format!("/sys/class/backlight/{dev}/brightness"), raw.to_string()).map_err(|_| e)
                })?;
                Response::say(format!("Brightness {}%.", target.round()))
            }

            // ---- system ----
            "system.battery" => match self.sys.battery() {
                None => Response::say("This computer doesn't have a battery."),
                Some(b) => {
                    let pct = b.percent.round();
                    let state = match b.status.as_str() {
                        "Charging" => ", charging".to_string(),
                        "Full" => ", fully charged".to_string(),
                        "Not charging" => ", plugged in and not charging".to_string(),
                        _ => String::new(),
                    };
                    let time = match (b.status.as_str(), b.time_s) {
                        ("Discharging", Some(s)) if s > 60 => {
                            format!(", about {} left", say_duration(round_minutes(s)))
                        }
                        ("Charging", Some(s)) if s > 60 => {
                            format!(", full in about {}", say_duration(round_minutes(s)))
                        }
                        _ => String::new(),
                    };
                    Response::say(format!("The battery is at {pct}%{state}{time}."))
                }
            },
            "system.cpu" => {
                let pct =
                    self.sys.cpu_percent(Duration::from_millis(400)).await.ok_or("I can't read the processor load")?;
                let cores = ctx.profile.cpu.logical_cpus.max(1);
                let load = self
                    .sys
                    .load()
                    .map(|l| format!(" The load average is {l:.1} across {cores} threads."))
                    .unwrap_or_default();
                Response::say(format!("The processor is at {}%.", pct.round())).detail([load.trim().to_string()])
            }
            "system.memory" => {
                let (used, total) = self.sys.memory().ok_or("I can't read the memory use")?;
                let pct = used as f64 / total as f64 * 100.0;
                Response::say(format!(
                    "You're using {} of {} of memory, {}%.",
                    system::bytes(used),
                    system::bytes(total),
                    pct.round()
                ))
            }
            "system.disk" => {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
                let (free, total) = system::disk_space(std::path::Path::new(&home)).ok_or("I can't read the disk")?;
                let pct_used = 100.0 - free as f64 / total as f64 * 100.0;
                let mut r = Response::say(format!(
                    "You have {} free out of {}. The drive is {}% full.",
                    system::bytes(free),
                    system::bytes(total),
                    pct_used.round()
                ));
                if let Some((rf, rt)) = system::disk_space(std::path::Path::new("/"))
                    && rt != total
                {
                    r.detail.push(format!("System drive: {} free of {}", system::bytes(rf), system::bytes(rt)));
                }
                r
            }
            "system.temperature" => {
                let c = self.sys.cpu_temperature().ok_or("I can't find a temperature sensor")?;
                let shown = match ctx.profile.locale.temperature {
                    TemperatureUnit::Fahrenheit => format!("{} degrees Fahrenheit", (c * 9.0 / 5.0 + 32.0).round()),
                    _ => format!("{} degrees Celsius", c.round()),
                };
                let verdict = if c >= 90.0 {
                    " That's very hot."
                } else if c >= 80.0 {
                    " That's warm, but within limits."
                } else {
                    ""
                };
                Response::say(format!("The processor is at {shown}.{verdict}"))
            }
            "system.uptime" => {
                let s = self.sys.uptime_s().ok_or("I can't read the uptime")?;
                Response::say(format!("This computer has been on for {}.", say_duration(round_minutes(s))))
            }
            "system.top" => {
                let top = self.sys.top(Duration::from_millis(600), 5).await;
                let Some((name, cpu, _)) = top.first() else { return Err("I can't read the process list".into()) };
                let lines = top
                    .iter()
                    .map(|(n, c, r)| format!("{n:<20} {:>5.1}% CPU  {:>8}", c, system::bytes(*r)))
                    .collect::<Vec<_>>();
                Response::say(format!("{} is using the most, at {}% of a core.", name, cpu.round())).detail(lines)
            }
            "system.info" => {
                let p = &ctx.profile;
                let os = self.sys.os_name().unwrap_or_else(|| p.os.pretty_name.clone());
                let mem = system::bytes(p.memory.total_bytes);
                Response::say(format!("This is {os}, on {}, with {mem} of memory.", tidy_cpu(&p.cpu.model)))
                    .detail([format!("Kernel {}", self.sys.kernel().unwrap_or_default())])
            }

            // ---- power ----
            "power.lock" => {
                login::lock(&self.buses, ctx.profile.session.desktop.as_deref()).await?;
                Response::quiet()
            }
            "power.sleep" => {
                login::suspend(&self.buses).await?;
                Response::quiet()
            }
            "power.logout" => {
                login::log_out(&self.buses, ctx.profile.session.desktop.as_deref()).await?;
                Response::quiet()
            }
            "power.reboot" => {
                login::reboot(&self.buses).await?;
                Response::say("Restarting.")
            }
            "power.shutdown" => {
                login::power_off(&self.buses).await?;
                Response::say("Shutting down. Goodbye.")
            }

            // ---- apps ----
            "app.open" | "app.close" | "app.focus" => {
                let wanted = text("app").ok_or("which app?")?;
                let index = self.apps.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                let Some((app, _)) = index.find(&wanted) else {
                    return Err(format!("I couldn't find an app called {wanted}"));
                };
                match handler {
                    "app.open" => {
                        apps::launch(app)?;
                        Response::say(format!("Opening {}.", app.name))
                    }
                    "app.close" => match apps::windows::close(app)? {
                        0 => Response::say(format!("{} isn't open.", app.name)),
                        _ => Response::say(format!("Closing {}.", app.name)),
                    },
                    _ => {
                        if apps::windows::focus(app)? {
                            Response::quiet()
                        } else {
                            Response::say(format!("{} isn't open.", app.name))
                        }
                    }
                }
            }
            "app.running" => {
                let wins = apps::windows::list()?;
                let index = self.apps.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                let mut names: Vec<String> = Vec::new();
                for w in &wins {
                    let name = index
                        .apps
                        .iter()
                        .find(|a| apps::windows::belongs(w, a))
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| w.class.clone());
                    if !name.is_empty() && !names.contains(&name) && !name.eq_ignore_ascii_case("hikari") {
                        names.push(name);
                    }
                }
                match names.as_slice() {
                    [] => Response::say("No apps are open."),
                    [one] => Response::say(format!("Just {one}.")),
                    many => Response::say(format!("{} apps: {}.", many.len(), join(many))),
                }
            }

            // ---- network ----
            "network.status" => self.network_status().await,
            "network.ip" => {
                let route = self.sys.default_route();
                let addrs: Vec<(String, String)> = local_addresses();
                let main = route.as_ref().and_then(|r| addrs.iter().find(|(i, _)| i == r)).or(addrs.first());
                match main {
                    Some((iface, ip)) => Response::say(format!("Your local IP address is {ip}."))
                        .detail(addrs.iter().filter(|(i, _)| i != iface).map(|(i, a)| format!("{i}: {a}"))),
                    None => Response::say("You don't have a network address. You're offline."),
                }
            }

            // ---- Hikari ----
            "hud.show" => Response::quiet().effect(Effect::ShowHud),
            "hud.hide" => Response::quiet().effect(Effect::HideHud),
            "hud.move" | "hud.move_left" | "hud.move_right" | "hud.move_here" | "hud.move_laptop"
            | "hud.move_external" | "hud.move_to" => {
                use hikari_core::ipc::MoveTarget;
                let target = match handler {
                    "hud.move_left" => MoveTarget::Left,
                    "hud.move_right" => MoveTarget::Right,
                    "hud.move_here" => MoveTarget::Here,
                    "hud.move_laptop" => MoveTarget::Internal,
                    "hud.move_external" => MoveTarget::External,
                    "hud.move_to" => match number("number") {
                        Some(n) if n >= 1.0 && n.fract() == 0.0 => MoveTarget::Number(n as u32),
                        _ => return Err("Which monitor? Say a number like monitor 2.".into()),
                    },
                    _ => MoveTarget::Next,
                };
                Response::quiet().effect(Effect::MoveHud(target))
            }
            "monitors.identify" | "monitors.list" | "dashboard.assign" | "dashboard.remove" | "dashboard.clear"
            | "profile.use" | "profile.auto" | "profile.save" | "monitors.name" | "dashboard.show"
            | "dashboard.back" => {
                use hikari_core::ipc::MonitorAction;
                let name = |slot: &str| match m.slot(slot) {
                    Some(Value::Name(v) | Value::Text(v)) => Some(v.clone()),
                    _ => None,
                };
                let monitor =
                    || name("monitor").ok_or_else(|| "Which monitor? Say left, right, or a number.".to_string());
                let dashboard = || {
                    name("dashboard").ok_or_else(|| {
                        let names: Vec<String> = ctx.dashboards.iter().map(|(_, n)| n.clone()).collect();
                        format!("I don't have that dashboard. Try {}", join(&names).replace(" and ", " or "))
                    })
                };
                let action = match handler {
                    "monitors.identify" => MonitorAction::Identify,
                    "monitors.list" => MonitorAction::List,
                    "dashboard.assign" => MonitorAction::Assign { dashboard: dashboard()?, monitor: monitor()? },
                    "dashboard.show" => MonitorAction::Focus { dashboard: Some(dashboard()?) },
                    "dashboard.back" => MonitorAction::Focus { dashboard: None },
                    "dashboard.remove" => MonitorAction::Clear {
                        monitor: name("monitor").unwrap_or_default(),
                        dashboard: Some(dashboard()?),
                    },
                    "dashboard.clear" => MonitorAction::Clear { monitor: monitor()?, dashboard: None },
                    "profile.use" => match name("profile") {
                        Some(p) => MonitorAction::UseProfile { name: p },
                        None if ctx.profiles.is_empty() => {
                            return Err("You haven't saved any profiles. Say save this layout as, and a name.".into());
                        }
                        None => {
                            return Err(format!(
                                "I don't have that profile. Try {}",
                                join(&ctx.profiles).replace(" and ", " or ")
                            ));
                        }
                    },
                    "profile.auto" => MonitorAction::UseProfile { name: "auto".into() },
                    "profile.save" => {
                        MonitorAction::SaveProfile { name: name("name").ok_or("What should I call it?")? }
                    }
                    _ => {
                        MonitorAction::Name { monitor: monitor()?, name: name("name").ok_or("What should I call it?")? }
                    }
                };
                Response::quiet().effect(Effect::Monitors(action))
            }
            "dashboard.list" => {
                let names: Vec<String> = ctx.dashboards.iter().map(|(_, n)| n.clone()).collect();
                Response::say(format!("I have {} dashboards: {}.", names.len(), join(&names)))
            }
            "theme.set" => {
                let Some(Value::Name(id)) = m.slot("theme") else {
                    let names: Vec<String> = ctx.themes.iter().map(|(_, n)| n.clone()).collect();
                    return Err(format!("I don't have that theme. Try {}", join(&names).replace(" and ", " or ")));
                };
                let name = ctx.themes.iter().find(|(i, _)| i == id).map_or(id.clone(), |(_, n)| n.clone());
                Response::say(format!("Switched to {name}.")).effect(Effect::SetTheme(id.clone()))
            }
            "theme.list" => {
                let names: Vec<String> = ctx.themes.iter().map(|(_, n)| n.clone()).collect();
                Response::say(format!("I have {} themes: {}.", names.len(), join(&names)))
            }
            "hikari.help" => help(router, text("topic").as_deref()),
            "hikari.stop" => Response::quiet().effect(Effect::Stop),
            "hikari.repeat" => Response::quiet().effect(Effect::Repeat),
            "hikari.greet" => {
                let name = &ctx.profile.user.display_name;
                let name = if name.is_empty() { String::new() } else { format!(", {name}") };
                if m.phrase.starts_with("how") || m.phrase.contains("up") {
                    Response::say("All systems are running smoothly. How can I help?")
                } else {
                    let h = self.now().hour();
                    let g = match h {
                        5..=11 => "Good morning",
                        12..=17 => "Good afternoon",
                        _ => "Good evening",
                    };
                    Response::say(format!("{g}{name}. How can I help?"))
                }
            }
            "hikari.thanks" => Response::say(
                ["You're welcome.", "Any time.", "Happy to help.", "My pleasure."][self.random(0, 3) as usize],
            ),
            "hikari.identity" => Response::say(
                "I'm Hikari, your desktop assistant. I run entirely on this computer, so I work offline and your voice never leaves it.",
            ),
            other => return Err(format!("the command {other} isn't available in this version")),
        })
    }

    fn cancel(&self, kind: Kind, noun: &str, label: Option<String>, all: bool) -> Response {
        let items = self.schedule.list(kind);
        if items.is_empty() {
            return Response::say(format!("You don't have any {noun}s."));
        }
        if let Some(l) = label.filter(|l| !l.trim().is_empty()) {
            let gone = self.schedule.remove(kind, |i| i.matches_label(&l));
            return match gone.len() {
                0 => Response::say(format!("You don't have a {} {noun}.", tidy_label(&l))),
                1 => Response::say(format!("{} {noun} cancelled.", sentence(&tidy_label(&l)))),
                n => Response::say(format!("Cancelled {n} {noun}s.")),
            };
        }
        if all || items.len() == 1 {
            let gone = self.schedule.remove(kind, |_| true);
            return if gone.len() == 1 {
                Response::say(format!("{} cancelled.", sentence(noun)))
            } else {
                Response::say(format!("Cancelled {} {noun}s.", gone.len()))
            };
        }
        let names: Vec<String> = items
            .iter()
            .map(|i| if i.label.is_empty() { format!("a {}", say_duration(i.total_s)) } else { tidy_label(&i.label) })
            .collect();
        Response::say(format!(
            "You have {} {noun}s: {}. Say which one, or \"cancel all {noun}s\".",
            items.len(),
            join(&names)
        ))
    }

    async fn network_status(&self) -> Response {
        // NetworkManager knows about captive portals and real internet access.
        if let Ok(conn) = self.buses.system().await {
            let nm = "org.freedesktop.NetworkManager";
            let path = "/org/freedesktop/NetworkManager";
            let state = bus::property(conn, nm, path, nm, "Connectivity", bus::as_u32).await;
            let primary = bus::property(conn, nm, path, nm, "PrimaryConnection", bus::as_string).await;
            let name = match primary.filter(|p| p != "/") {
                Some(p) => {
                    bus::property(
                        conn,
                        nm,
                        &p,
                        "org.freedesktop.NetworkManager.Connection.Active",
                        "Id",
                        bus::as_string,
                    )
                    .await
                }
                None => None,
            };
            let on = name.map(|n| format!(", on {n}")).unwrap_or_default();
            match state {
                Some(4) => return Response::say(format!("You're online{on}.")),
                Some(3) => return Response::say(format!("You're connected{on}, but the internet isn't reachable.")),
                Some(2) => {
                    return Response::say(format!("You're connected{on}, but the network wants you to sign in first."));
                }
                Some(1) => return Response::say("You're offline."),
                _ => {}
            }
        }
        match self.sys.default_route() {
            Some(iface) => Response::say(format!("You're connected through {iface}.")),
            None => Response::say("You're offline."),
        }
    }

    fn random(&self, low: i64, high: i64) -> i64 {
        self.rng.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0.range(low, high)
    }

    /// A random line from `text`, never the same as last time.
    fn pick(&self, text: &str) -> String {
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut g = self.rng.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut i = g.0.range(0, lines.len() as i64 - 1) as usize;
        if i == g.1 && lines.len() > 1 {
            i = (i + 1) % lines.len();
        }
        g.1 = i;
        lines[i].to_string()
    }
}

fn help(router: &Router, topic: Option<&str>) -> Response {
    let mut cats: Vec<(String, Vec<&CommandSpec>)> = Vec::new();
    for c in router.commands() {
        match cats.iter_mut().find(|(n, _)| *n == c.category) {
            Some((_, v)) => v.push(c),
            None => cats.push((c.category.clone(), vec![c])),
        }
    }
    let label = |cat: &str| match cat {
        "time" => "the time and world clocks",
        "timers" => "timers, alarms and reminders",
        "calc" => "maths and unit conversions",
        "fun" => "jokes, facts, dice and coins",
        "audio" => "volume and the microphone",
        "media" => "music and video",
        "display" => "screen brightness",
        "system" => "battery, CPU, memory and disk",
        "power" => "locking, sleep and shutdown",
        "apps" => "opening and closing apps",
        "network" => "your connection",
        "hikari" => "me",
        _ => "",
    };
    if let Some(t) = topic {
        let t = t.to_lowercase();
        let hit = cats.iter().find(|(c, cmds)| {
            t.contains(c.as_str())
                || label(c).split([' ', ',']).any(|w| w.len() > 3 && t.contains(w.trim_end_matches('s')))
                || cmds.iter().any(|s| s.id.split('.').next().is_some_and(|p| t.contains(p)))
        });
        if let Some((c, cmds)) = hit {
            let lines: Vec<String> = cmds
                .iter()
                .map(|s| format!("\"{}\" — {}", s.examples.first().unwrap_or(&s.phrases[0]), s.summary))
                .collect();
            return Response::say(format!("Here's what I can do with {}.", label(c))).detail(lines);
        }
    }
    let topics: Vec<String> =
        cats.iter().map(|(c, _)| label(c).to_string()).filter(|l| !l.is_empty() && *l != "me").collect();
    Response::say(format!("I can help with {}. Say \"help with\" and a topic for examples.", join(&topics))).detail(
        cats.iter().map(|(c, cmds)| {
            format!(
                "{:<8} {}",
                c,
                cmds.iter()
                    .filter_map(|s| s.examples.first())
                    .take(3)
                    .map(|e| format!("\"{e}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }),
    )
}

/// The next time `t` comes round after `now` (or from tomorrow on, if asked).
/// An hour without AM/PM picks whichever of the two comes first.
pub fn next_at(now: &Zoned, t: TimeOfDay, tomorrow: bool) -> Zoned {
    let hours: Vec<u8> = match t.hour24() {
        Some(h) => vec![h],
        None => vec![t.hour % 12, t.hour % 12 + 12],
    };
    let start = if tomorrow {
        now.tomorrow().ok().and_then(|d| d.start_of_day().ok()).unwrap_or_else(|| now.clone())
    } else {
        now.clone()
    };
    let mut best: Option<Zoned> = None;
    for h in hours {
        let Ok(mut cand) = start.with().hour(h as i8).minute(t.minute as i8).second(0).subsec_nanosecond(0).build()
        else {
            continue;
        };
        if cand <= *now || cand < start {
            cand = cand.tomorrow().unwrap_or(cand);
        }
        if best.as_ref().is_none_or(|b| cand < *b) {
            best = Some(cand);
        }
    }
    best.unwrap_or_else(|| now.clone())
}

fn month_first(ctx: &Context) -> bool {
    matches!(ctx.profile.locale.region.as_str(), "US" | "PH" | "FM" | "MH" | "PW" | "CA")
}

/// "the pasta" → "pasta".
fn tidy_label(l: &str) -> String {
    let l = l.trim();
    l.strip_prefix("the ").or_else(|| l.strip_prefix("my ")).unwrap_or(l).to_string()
}

/// A handler's error as something to say: its own words when it speaks as
/// Hikari ("I couldn't find…"), else wrapped. Always one full sentence.
pub fn failure(e: &str) -> String {
    let e = e.trim().trim_end_matches('.');
    let text = if e.starts_with("I ") || e.starts_with("I'") || e.starts_with("There ") {
        sentence(e)
    } else {
        let mut c = e.chars();
        let lower: String = match c.next() {
            // Keep acronyms ("ALSA …") as they are.
            Some(f) if !c.clone().next().is_some_and(char::is_uppercase) => f.to_lowercase().chain(c).collect(),
            Some(f) => std::iter::once(f).chain(c).collect(),
            None => "something went wrong".into(),
        };
        format!("Sorry, that didn't work: {lower}")
    };
    if text.ends_with(['.', '!', '?']) { text } else { format!("{text}.") }
}

/// "call my mum" → "call your mum": reminders are read back to you.
pub fn second_person(text: &str) -> String {
    text.split_whitespace()
        .map(|w| match w {
            "my" => "your",
            "me" => "you",
            "i" => "you",
            "am" => "are",
            "mine" => "yours",
            "myself" => "yourself",
            "i'm" => "you're",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            if w.len() <= 3 && w.chars().all(|c| c.is_ascii_alphabetic()) && w == "uk" {
                w.to_uppercase()
            } else {
                sentence(w)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn article(n: i64) -> &'static str {
    // "an 8", "an 11", "an 18"
    if n.to_string().starts_with('8') || n == 11 || n == 18 { "an" } else { "a" }
}

fn round_minutes(s: u64) -> u64 {
    if s >= 3600 { s / 300 * 300 } else { s / 60 * 60 }
}

fn stopwatch_text(ms: i64) -> String {
    let s = (ms / 1000) as u64;
    let tenths = (ms % 1000) / 100;
    if s < 60 { format!("{s}.{tenths} seconds") } else { say_duration(s) }
}

fn tidy_cpu(model: &str) -> String {
    let m = model.replace("(R)", "").replace("(TM)", "").replace("13th Gen ", "").replace(" CPU", "");
    let m = m.split(" @ ").next().unwrap_or(&m).to_string();
    let m = m.split_whitespace().collect::<Vec<_>>().join(" ");
    if m.is_empty() { "an unknown processor".into() } else { format!("an {m}") }
}

/// (interface, IPv4 address) pairs, skipping loopback.
fn local_addresses() -> Vec<(String, String)> {
    let mut out = Vec::new();
    // SAFETY: getifaddrs fills a linked list we free with freeifaddrs.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut cur = list;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                let name = std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                if !ip.is_loopback() {
                    out.push((name, ip.to_string()));
                }
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zoned(s: &str) -> Zoned {
        s.parse().unwrap()
    }

    #[test]
    fn alarm_times() {
        let now = zoned("2026-12-12T15:45:00[UTC]");
        let t = |h, m, mer| TimeOfDay { hour: h, minute: m, meridiem: mer };
        use hikari_intents::slots::Meridiem::*;
        assert_eq!(next_at(&now, t(7, 0, Some(Am)), false).to_string(), "2026-12-13T07:00:00+00:00[UTC]");
        assert_eq!(next_at(&now, t(7, 0, Some(Pm)), false).to_string(), "2026-12-12T19:00:00+00:00[UTC]");
        // No AM/PM: 7 comes round next at 7 PM today.
        assert_eq!(next_at(&now, t(7, 0, None), false).to_string(), "2026-12-12T19:00:00+00:00[UTC]");
        // 3:30 without AM/PM: 3:30 PM has passed, so 3:30 AM tomorrow.
        assert_eq!(next_at(&now, t(3, 30, None), false).to_string(), "2026-12-13T03:30:00+00:00[UTC]");
        // "tomorrow at 7 pm" skips today's.
        assert_eq!(next_at(&now, t(7, 0, Some(Pm)), true).to_string(), "2026-12-13T19:00:00+00:00[UTC]");
        assert_eq!(next_at(&now, t(19, 0, None), false).to_string(), "2026-12-12T19:00:00+00:00[UTC]");
    }

    #[test]
    fn wording() {
        assert_eq!(second_person("call my mum"), "call your mum");
        assert_eq!(tidy_label("the pasta"), "pasta");
        assert_eq!(article(8), "an");
        assert_eq!(article(11), "an");
        assert_eq!(article(4), "a");
        assert_eq!(tidy_cpu("13th Gen Intel(R) Core(TM) i5-1334U"), "an Intel Core i5-1334U");
        assert_eq!(stopwatch_text(12_340), "12.3 seconds");
    }
}

#[cfg(test)]
mod failure_tests {
    use super::failure;

    #[test]
    fn failures_are_sentences() {
        assert_eq!(
            failure("the system bus is not reachable"),
            "Sorry, that didn't work: the system bus is not reachable."
        );
        assert_eq!(
            failure("The system bus is not reachable"),
            "Sorry, that didn't work: the system bus is not reachable."
        );
        assert_eq!(failure("ALSA: no card"), "Sorry, that didn't work: ALSA: no card.");
        assert_eq!(failure("I couldn't find an app called zork"), "I couldn't find an app called zork.");
        assert_eq!(failure("which app?"), "Sorry, that didn't work: which app?");
    }
}
