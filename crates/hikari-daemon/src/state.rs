//! The daemon's shared state and everything that changes it.

use crate::conversation::{Conversation, Source};
use hikari_commands::schedule::Schedule;
use hikari_core::config::{self, Config};
use hikari_core::dashboard::Dashboards;
use hikari_core::ipc::{
    Caption, CaptionKind, ClockFacts, Live, MoveTarget, Reply, Request, SessionFacts, ShellSetup, ShellStatus, Speaker,
    Status, ThemeSummary, ToShell, TranscriptLine, VoicePhase, VoiceState,
};
use hikari_core::monitors::MonitorsConfig;
use hikari_core::paths::Paths;
use hikari_core::profile::SystemProfile;
use hikari_core::theme::{Themes, normalize_id};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use tokio::sync::{broadcast, watch};
use tokio::task::AbortHandle;

/// Mutable state, behind one lock. Never held across an `.await`.
pub struct Inner {
    pub config: Config,
    pub config_warnings: Vec<String>,
    pub themes: Themes,
    /// A theme chosen with `hikari theme <id>` for this session only.
    pub theme_override: Option<String>,
    pub profile: SystemProfile,
    pub visible: bool,
    pub voice: VoiceState,
    pub caption: Option<Caption>,
    /// The recent conversation, oldest first.
    pub transcript: Vec<TranscriptLine>,
    /// What is being said right now.
    pub live: Option<Live>,
    pub shell: ShellStatus,
    /// The last setup sent to shells.
    pub setup: ShellSetup,
    pub setup_warnings: Vec<String>,
    pub demo: Option<AbortHandle>,
    /// Built-in dashboards and those in ~/.config/hikari/dashboards.
    pub dashboards: Dashboards,
    /// ~/.config/hikari/monitors.toml.
    pub monitors: MonitorsConfig,
    pub monitors_warnings: Vec<String>,
    /// A profile chosen by name, until the monitors change.
    pub manual_profile: Option<String>,
    /// The profile the layout came from last time.
    pub layout_profile: Option<String>,
    /// For this session the dashboard with the voice was moved to this monitor.
    pub moved_to: Option<String>,
    /// The monitor the voice should be on: under the pointer when the HUD
    /// opened, or the one it was moved to.
    pub voice_screen: Option<String>,
    /// Monitors seen before (`Screen::id`), so a new one is welcomed once.
    pub seen: Vec<String>,
    /// Music on the speakers, and how it is kept out of what Hikari hears.
    pub music: crate::music::MusicState,
    /// A dashboard shown in the HUD's place ("show me the periodic table").
    pub focus: Option<Box<hikari_core::dashboard::Dashboard>>,
    /// What the Today dashboard shows.
    pub today: hikari_core::today::Today,
    /// The day `today.day` is for.
    pub day_date: Option<jiff::civil::Date>,
    /// The boot sequence.
    pub boot: crate::boot::BootState,
    /// The screen is locked: open listening stops until it is unlocked.
    pub locked: bool,
}

pub struct Daemon {
    pub paths: Paths,
    pub started: Instant,
    inner: Mutex<Inner>,
    /// Messages for every connected shell.
    pub to_shells: broadcast::Sender<ToShell>,
    pub shutdown: watch::Sender<bool>,
    /// Bumped whenever the settings are reloaded.
    pub settings: watch::Sender<u64>,
    /// Commands, questions and the speech worker.
    pub talk: Arc<Conversation>,
}

impl Daemon {
    pub fn new(paths: Paths, profile: SystemProfile, visible: Option<bool>) -> Self {
        let loaded = Config::load(&paths.config_file());
        let themes = Themes::load(&paths.themes());
        let visible = visible.unwrap_or(loaded.config.ui.show_on_start);
        let mut inner = Inner {
            config: loaded.config,
            config_warnings: loaded.warnings,
            themes,
            theme_override: None,
            profile,
            visible,
            voice: VoiceState::default(),
            caption: None,
            transcript: Vec::new(),
            live: None,
            shell: ShellStatus::Starting,
            setup: placeholder_setup(),
            setup_warnings: Vec::new(),
            demo: None,
            dashboards: Dashboards::load(&paths.dashboards()),
            monitors: MonitorsConfig::default(),
            monitors_warnings: Vec::new(),
            manual_profile: None,
            layout_profile: None,
            moved_to: None,
            voice_screen: None,
            seen: crate::layout::load_seen(&paths),
            music: Default::default(),
            focus: None,
            today: Default::default(),
            day_date: None,
            boot: Default::default(),
            locked: false,
        };
        (inner.monitors, inner.monitors_warnings) = MonitorsConfig::load(&paths.monitors_file());
        crate::layout::remember_screens(&paths, &mut inner, true);
        let (setup, warnings) = build_setup(&inner);
        inner.setup = setup;
        inner.setup_warnings = warnings;
        inner.layout_profile = crate::layout::active_profile(&inner).0.map(|p| p.name.clone());
        for w in inner.config_warnings.iter().chain(&inner.setup_warnings).chain(&inner.monitors_warnings) {
            tracing::warn!("{w}");
        }
        for w in &inner.dashboards.warnings {
            tracing::warn!("{w}");
        }
        let ctx = crate::layout::context(&inner);
        let schedule = Arc::new(Schedule::load(Some(&paths.state.join("schedule.json"))));
        let talk = Arc::new(Conversation::new(&paths.config.join("commands"), schedule, ctx));
        for w in talk.warnings() {
            tracing::warn!("{w}");
        }
        let (to_shells, _) = broadcast::channel(256);
        let (shutdown, _) = watch::channel(false);
        let (settings, _) = watch::channel(0);
        Self { paths, started: Instant::now(), inner: Mutex::new(inner), to_shells, shutdown, settings, talk }
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn broadcast(&self, msg: ToShell) {
        // No receivers just means no shell is connected yet.
        let _ = self.to_shells.send(msg);
    }

    /// The messages that bring a newly connected shell up to date, and a
    /// receiver for everything after them. Taken under one lock so nothing is lost.
    pub fn subscribe(&self) -> (Vec<ToShell>, broadcast::Receiver<ToShell>) {
        let inner = self.lock();
        let rx = self.to_shells.subscribe();
        let snapshot = vec![
            ToShell::Setup(Box::new(inner.setup.clone())),
            ToShell::Voice(inner.voice),
            ToShell::Caption(inner.caption.clone()),
            ToShell::Transcript(inner.transcript.clone()),
            ToShell::Live(inner.live.clone()),
            ToShell::Media(inner.music.media.clone()),
            ToShell::Today(Box::new(inner.today.clone())),
            ToShell::Focus(inner.focus.clone()),
            ToShell::Visible(inner.visible),
            ToShell::Boot(inner.boot.scene.clone().map(Box::new)),
        ];
        (snapshot, rx)
    }

    /// Recompute the shell setup and send it if it changed.
    pub(crate) fn refresh_setup(&self, inner: &mut Inner) {
        let (setup, warnings) = build_setup(inner);
        for w in warnings.iter().filter(|w| !inner.setup_warnings.contains(w)) {
            tracing::warn!("{w}");
        }
        inner.setup_warnings = warnings;
        if setup != inner.setup {
            inner.setup = setup.clone();
            self.broadcast(ToShell::Setup(Box::new(setup)));
        }
    }

    /// New facts about the machine; when the monitors changed, lay the
    /// dashboards out again and say what happened.
    pub fn set_profile(&self, profile: SystemProfile) {
        let mut inner = self.lock();
        let before = inner.setup.clone();
        inner.profile = profile;
        let toasts = crate::layout::monitors_changed(&self.paths, &mut inner, &before);
        self.refresh_setup(&mut inner);
        inner.layout_profile = crate::layout::active_profile(&inner).0.map(|p| p.name.clone());
        for toast in toasts.finish(&before, &inner) {
            self.log_into(&mut inner, hikari_core::today::DayKind::Monitor, &toast.title);
            self.broadcast(ToShell::Toast(toast));
        }
        drop(inner);
        self.talk.refresh_context(self);
    }

    pub(crate) fn send(&self, msg: ToShell) {
        self.broadcast(msg);
    }

    pub fn profile(&self) -> SystemProfile {
        self.lock().profile.clone()
    }

    /// Re-read hikari.toml and the theme files.
    pub fn reload(&self) {
        let loaded = Config::load(&self.paths.config_file());
        let themes = Themes::load(&self.paths.themes());
        let mut inner = self.lock();
        for w in loaded.warnings.iter().filter(|w| !inner.config_warnings.contains(w)) {
            tracing::warn!("{w}");
        }
        for e in &themes.errors {
            tracing::warn!("{e}");
        }
        inner.config = loaded.config;
        inner.config_warnings = loaded.warnings;
        inner.themes = themes;
        let dashboards = Dashboards::load(&self.paths.dashboards());
        for w in dashboards.warnings.iter().filter(|w| !inner.dashboards.warnings.contains(w)) {
            tracing::warn!("{w}");
        }
        inner.dashboards = dashboards;
        let (monitors, warnings) = MonitorsConfig::load(&self.paths.monitors_file());
        for w in warnings.iter().filter(|w| !inner.monitors_warnings.contains(w)) {
            tracing::warn!("{w}");
        }
        (inner.monitors, inner.monitors_warnings) = (monitors, warnings);
        self.refresh_setup(&mut inner);
        inner.layout_profile = crate::layout::active_profile(&inner).0.map(|p| p.name.clone());
        drop(inner);
        self.check_boot_file();
        self.talk.refresh_context(self);
        self.talk.reload_commands(&self.paths.config.join("commands"));
        self.settings.send_modify(|n| *n += 1);
        tracing::info!("reloaded settings, themes and commands");
    }

    /// Check boot.toml after it changed; say so when it has new errors.
    fn check_boot_file(&self) {
        if !crate::boot::file(&self.paths).exists() {
            self.lock().boot.problems.clear();
            return;
        }
        let (checked, _) = crate::boot::load(&self.paths, None);
        let problems: Vec<String> = checked.problems.iter().map(ToString::to_string).collect();
        let mut inner = self.lock();
        if problems == inner.boot.problems {
            return;
        }
        for p in problems.iter().filter(|p| !inner.boot.problems.contains(p)) {
            tracing::warn!("boot sequence: {p}");
        }
        let errors = checked.errors().count();
        inner.boot.problems = problems;
        drop(inner);
        if errors > 0 {
            self.broadcast(ToShell::Toast(hikari_core::ipc::Toast {
                title: "boot.toml has errors".into(),
                body: format!("{errors} to fix: run `hikari boot --validate`"),
                screen: None,
                seconds: 6.0,
                warning: true,
            }));
        }
    }

    pub fn set_shell_status(&self, status: ShellStatus) {
        self.lock().shell = status;
    }

    pub fn set_visible(&self, visible: bool) {
        self.show(visible, true);
    }

    /// Show or hide the HUD. Shown, it opens where the pointer is (when
    /// `ui.monitor` follows the cursor) unless `place` is false.
    fn show(&self, visible: bool, place: bool) {
        let pointer = {
            let inner = self.lock();
            let wanted = visible && place && !inner.visible;
            if wanted && hikari_display::follows_cursor(&inner.config.ui.monitor) && is_x11(&inner.setup) {
                Some(inner.setup.screens.clone())
            } else {
                None
            }
        };
        // Ask the X server outside the lock.
        let under = pointer.and_then(|screens| match hikari_display::x11::screen_under_pointer(&screens) {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!("{e}");
                None
            }
        });
        let changed = {
            let mut inner = self.lock();
            let changed = inner.visible != visible;
            if changed {
                inner.visible = visible;
                if let Some(s) = under {
                    inner.voice_screen = Some(s.id);
                    inner.moved_to = None;
                }
                // Shown: the windows must be in place before they appear.
                if visible {
                    self.refresh_setup(&mut inner);
                } else if inner.focus.take().is_some() {
                    // Next time the HUD opens, it is the HUD.
                    self.broadcast(ToShell::Focus(None));
                }
                self.broadcast(ToShell::Visible(visible));
                if !visible {
                    self.refresh_setup(&mut inner);
                }
            }
            changed
        };
        if changed {
            self.sync_attention();
        }
    }

    /// Show the HUD on the monitor `target` names. Returns the monitor's name,
    /// or why it cannot move.
    pub fn move_hud(&self, target: MoveTarget) -> Result<String, String> {
        let (setup, shell) = {
            let inner = self.lock();
            (inner.setup.clone(), inner.shell.clone())
        };
        if let ShellStatus::Off(reason) | ShellStatus::Failed(reason) = shell {
            return Err(format!("The HUD cannot be shown: {reason}"));
        }
        if !is_x11(&setup) {
            return Err("I can only move the HUD between monitors on X11 for now.".into());
        }
        let screens = &setup.screens;
        let pointer = || match hikari_display::x11::screen_under_pointer(screens) {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!("{e}");
                None
            }
        };
        // Where the voice is, or would be.
        let current = setup.surfaces.iter().find(|s| s.voice).map(|s| s.screen.clone()).or_else(pointer);
        let screen = match target {
            MoveTarget::Here => pointer().ok_or("I can't tell where the mouse pointer is.")?,
            _ => hikari_display::plan::pick(screens, current.as_ref(), target)?,
        };
        tracing::info!("moving the HUD to {} ({})", screen.label, screen.connector);
        {
            let mut inner = self.lock();
            inner.moved_to = Some(screen.id.clone());
            inner.voice_screen = Some(screen.id.clone());
            self.refresh_setup(&mut inner);
        }
        self.show(true, false);
        Ok(screen.label)
    }

    /// Whether Hikari treats everything said as a request: the HUD is showing,
    /// `voice.listen_while_visible` is on and the speech worker is running.
    pub fn attending(&self) -> bool {
        let on = {
            let inner = self.lock();
            // During the boot sequence "skip" is heard without the wake word.
            let booting = inner.boot.scene.as_ref().is_some_and(|s| s.skippable && s.ending_ms.is_none());
            (inner.visible || booting)
                && inner.config.voice.enabled
                && inner.config.voice.listen_while_visible
                // Music on the speakers would be heard as requests.
                && inner.music.guard != hikari_core::ipc::MusicGuard::WakeWordOnly
                // Nobody is there to talk to it.
                && !inner.locked
        };
        on && self.talk.voice.is_running()
    }

    /// The orb's state when nothing is happening: listening while attending.
    pub fn rest_voice(&self) -> VoiceState {
        let phase = if self.attending() { VoicePhase::Listening } else { VoicePhase::Idle };
        VoiceState { phase, ..VoiceState::default() }
    }

    /// The screen was locked or unlocked: listening openly stops while it is
    /// locked (the wake word still works).
    pub fn set_locked(&self, locked: bool) {
        {
            let mut inner = self.lock();
            if inner.locked == locked {
                return;
            }
            inner.locked = locked;
        }
        tracing::info!("screen {}", if locked { "locked: listening openly stops" } else { "unlocked" });
        self.sync_attention();
    }

    /// Tell the speech worker whether to listen openly, and show it.
    pub fn sync_attention(&self) {
        let on = self.attending();
        self.talk.voice.send(hikari_audio::Request::Attend { on });
        let phase = self.lock().voice.phase;
        match (on, phase) {
            (true, VoicePhase::Idle) | (false, VoicePhase::Listening) => self.set_voice(self.rest_voice()),
            _ => {}
        }
        if !on {
            self.set_live(None);
        }
    }

    /// Add a line to the transcript, keeping the most recent 40.
    pub fn push_transcript(&self, you: bool, speaker: Speaker, text: &str) {
        let mut inner = self.lock();
        let zone =
            jiff::tz::TimeZone::get(&inner.setup.clock.timezone).unwrap_or_else(|_| jiff::tz::TimeZone::system());
        let now = jiff::Timestamp::now().to_zoned_datetime(zone);
        let (h, m) = (now.hour(), now.minute());
        let time = if inner.setup.clock.clock_24h {
            format!("{h:02}:{m:02}")
        } else {
            format!("{}:{m:02}", if h % 12 == 0 { 12 } else { h % 12 })
        };
        inner.transcript.push(TranscriptLine { you, speaker, text: text.to_string(), time });
        let excess = inner.transcript.len().saturating_sub(40);
        inner.transcript.drain(..excess);
        self.broadcast(ToShell::Transcript(inner.transcript.clone()));
        drop(inner);
        if you {
            self.log_day(hikari_core::today::DayKind::Asked, text);
        }
    }

    pub fn set_live(&self, live: Option<Live>) {
        let mut inner = self.lock();
        if inner.live != live {
            inner.live = live.clone();
            self.broadcast(ToShell::Live(live));
        }
    }

    pub fn set_voice(&self, voice: VoiceState) {
        let mut inner = self.lock();
        inner.voice = voice;
        self.broadcast(ToShell::Voice(voice));
    }

    pub fn set_caption(&self, caption: Option<Caption>) {
        let mut inner = self.lock();
        inner.caption = caption.clone();
        self.broadcast(ToShell::Caption(caption));
    }

    fn stop_demo(&self) {
        if let Some(handle) = self.lock().demo.take() {
            handle.abort();
        }
    }

    pub fn status(&self) -> Status {
        let inner = self.lock();
        let mut warnings = inner.config_warnings.clone();
        warnings.extend(inner.themes.errors.iter().map(std::string::ToString::to_string));
        warnings.extend(inner.setup_warnings.iter().cloned());
        warnings.extend(self.talk.warnings());
        warnings.extend(self.talk.voice.warnings().into_iter().map(|w| format!("voice: {w}")));
        Status {
            version: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            uptime_secs: self.started.elapsed().as_secs(),
            hud_visible: inner.visible,
            shell: inner.shell.clone(),
            theme: inner.setup.theme.id.clone(),
            screen: inner.setup.surfaces.iter().find(|s| s.voice).map(|v| {
                let s = &v.screen;
                let at = format!("{} ({}, {}×{} at {},{})", s.label, s.connector, s.width_px, s.height_px, s.x, s.y);
                if hikari_display::follows_cursor(&inner.setup.ui.monitor) && inner.layout_profile.is_none() {
                    format!("{at}; it opens under the mouse pointer")
                } else {
                    at
                }
            }),
            layout: inner
                .setup
                .surfaces
                .iter()
                .map(|s| {
                    format!(
                        "{} on {} ({}){}",
                        s.dashboard.name,
                        s.screen.label,
                        s.screen.connector,
                        if s.voice { ", with the voice" } else { "" }
                    )
                })
                .collect(),
            monitor_profile: inner
                .layout_profile
                .clone()
                .map(|p| if inner.manual_profile.is_some() { format!("{p} (chosen by hand)") } else { p }),
            voice: inner.voice,
            voice_engine: self.talk.voice.status(),
            music: crate::music::status(&inner.music),
            commands: self.talk.command_count(),
            warnings,
        }
    }

    /// Handle one CLI request, including those that run commands.
    pub async fn handle(self: &Arc<Self>, req: Request) -> Reply {
        match req {
            Request::Say { text, speak } => {
                let source = Source::Typed { speak };
                self.set_caption(Some(Caption {
                    text: text.clone(),
                    kind: CaptionKind::Heard,
                    speaker: Speaker::Hikari,
                }));
                let answer = self.talk.respond(self, &text, source).await;
                self.talk.deliver(self, &answer, source);
                Reply::Answer(answer)
            }
            Request::Speak { text } => {
                if self.talk.voice.speak(&text).is_some() {
                    self.set_caption(Some(Caption { text, kind: CaptionKind::Said, speaker: Speaker::Hikari }));
                    Reply::Done("speaking".into())
                } else {
                    Reply::Failed(format!("Hikari cannot speak: the speech worker is {}", self.talk.voice.status()))
                }
            }
            Request::Listen => {
                let seconds = self.lock().config.voice.max_request_s.min(8.0);
                if self.talk.voice.send(hikari_audio::Request::Listen { seconds }) {
                    self.set_visible(true);
                    Reply::Done("listening".into())
                } else {
                    Reply::Failed(format!("Hikari cannot listen: the speech worker is {}", self.talk.voice.status()))
                }
            }
            Request::Hush => {
                self.talk.stop_everything();
                Reply::Done("quiet".into())
            }
            Request::Commands { query } => Reply::Commands(self.talk.list(query.as_deref())),
            other => self.handle_now(other),
        }
    }

    /// Handle a request that needs no waiting.
    pub fn handle_now(self: &Arc<Self>, req: Request) -> Reply {
        match req {
            Request::Status => Reply::Status(Box::new(self.status())),
            Request::Show | Request::Hide | Request::Toggle => {
                if let ShellStatus::Off(reason) | ShellStatus::Failed(reason) = self.lock().shell.clone() {
                    return Reply::Failed(format!("The HUD cannot be shown: {reason}"));
                }
                let now = self.lock().visible;
                let visible = match req {
                    Request::Show => true,
                    Request::Hide => false,
                    _ => !now,
                };
                self.set_visible(visible);
                Reply::Done(if visible { "HUD shown" } else { "HUD hidden" }.into())
            }
            Request::Voice(v) => {
                self.stop_demo();
                self.set_voice(VoiceState { level: v.level.clamp(0.0, 1.0), ..v });
                Reply::Done(format!("orb: {}", v.phase.as_str()))
            }
            Request::Caption(c) => {
                self.set_caption(c);
                Reply::Done("caption set".into())
            }
            Request::Demo => {
                self.stop_demo();
                self.set_visible(true);
                let me = self.clone();
                let task = tokio::spawn(async move { crate::demo::run(&me).await });
                self.lock().demo = Some(task.abort_handle());
                Reply::Done("playing the orb demo (about 20 seconds)".into())
            }
            Request::ListThemes => {
                let inner = self.lock();
                Reply::Themes {
                    current: inner.setup.theme.id.clone(),
                    themes: inner
                        .themes
                        .iter()
                        .map(|t| ThemeSummary {
                            id: t.id.clone(),
                            name: t.name.clone(),
                            description: t.description.clone(),
                        })
                        .collect(),
                }
            }
            Request::SetTheme { id, persist } => {
                let mut inner = self.lock();
                let Some(theme) = inner.themes.get(&id).cloned() else {
                    let known: Vec<String> = inner.themes.iter().map(|t| t.id.clone()).collect();
                    return Reply::Failed(format!("no theme called `{id}`; available: {}", known.join(", ")));
                };
                if persist {
                    if let Err(e) = config::set_value(&self.paths.config_file(), "ui.theme", theme.id.as_str()) {
                        return Reply::Failed(format!("could not save the theme to hikari.toml: {e}"));
                    }
                    inner.config.ui.theme = theme.id.clone();
                    inner.theme_override = None;
                } else {
                    inner.theme_override = Some(theme.id.clone());
                }
                self.refresh_setup(&mut inner);
                let how = if persist { "saved to hikari.toml" } else { "until Hikari restarts" };
                Reply::Done(format!("theme: {} ({how})", theme.name))
            }
            Request::Reload => {
                self.reload();
                Reply::Done("settings and themes reloaded".into())
            }
            Request::Shutdown => {
                let _ = self.shutdown.send(true);
                Reply::Done("Hikari is stopping".into())
            }
            Request::Monitors(action) => match self.monitors(action) {
                Ok(crate::layout::Done::Said(text)) => Reply::Done(text),
                Ok(crate::layout::Done::Report(report)) => Reply::Monitors(report),
                Err(e) => Reply::Failed(e),
            },
            Request::Boot(action) => match action {
                hikari_core::ipc::BootAction::Status => Reply::Boot(Box::new(crate::boot::report(self))),
                hikari_core::ipc::BootAction::Play { example } => {
                    let connected = self.to_shells.receiver_count() > 0;
                    if let ShellStatus::Off(reason) | ShellStatus::Failed(reason) = self.lock().shell.clone()
                        && !connected
                    {
                        return Reply::Failed(format!("The boot sequence cannot play: {reason}"));
                    }
                    match crate::boot::play(self, example.as_deref(), "preview") {
                        Ok(name) => Reply::Done(format!("playing \"{name}\"")),
                        Err(e) => Reply::Failed(e),
                    }
                }
                hikari_core::ipc::BootAction::Skip => {
                    if crate::boot::skip(self) {
                        Reply::Done("boot sequence skipped".into())
                    } else {
                        Reply::Failed("no boot sequence is playing".into())
                    }
                }
            },
            Request::MoveHud(target) => match self.move_hud(target) {
                Ok(name) => Reply::Done(format!("HUD moved to {name}")),
                Err(e) => Reply::Failed(e),
            },
            Request::Say { .. }
            | Request::Speak { .. }
            | Request::Listen
            | Request::Hush
            | Request::Commands { .. } => Reply::Failed("this request needs the full handler".into()),
        }
    }
}

/// Work out what the shell should draw with, and any warnings about it.
pub fn build_setup(inner: &Inner) -> (ShellSetup, Vec<String>) {
    let mut warnings = Vec::new();
    let ui = inner.config.ui.clone();
    let wanted = inner.theme_override.clone().unwrap_or_else(|| ui.theme.clone());
    if inner.themes.get(&wanted).is_none() {
        warnings.push(format!("theme `{wanted}` was not found; using the default theme"));
    }
    let theme = inner.themes.get_or_default(&normalize_id(&wanted)).clone();
    let p = &inner.profile;
    let screens = hikari_display::screens(&p.monitors);
    let (surfaces, more) = crate::layout::surfaces(inner, &screens);
    warnings.extend(more);
    let user_name =
        [&p.user.display_name, &p.user.username].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_default();
    let setup = ShellSetup {
        theme,
        surfaces,
        screens,
        session: SessionFacts {
            display_server: p.session.display_server.to_string(),
            desktop: p.session.desktop.clone(),
            compositing: p.session.compositing || p.session.display_server.as_str() == "wayland",
            text_scale: if p.session.text_scale > 0.0 { p.session.text_scale } else { 1.0 },
        },
        clock: ClockFacts {
            clock_24h: p.locale.clock_24h,
            timezone: p.locale.timezone.clone(),
            language: p.locale.language.clone(),
        },
        user_name,
        on_battery: p.power.on_ac == Some(false),
        machine: hikari_core::ipc::Machine::from_profile(p),
        place: hikari_core::ipc::Place::from_profile(p),
        ui,
    };
    (setup, warnings)
}

pub(crate) fn is_x11(setup: &ShellSetup) -> bool {
    setup.session.display_server == "x11"
}

fn placeholder_setup() -> ShellSetup {
    let inner_themes = Themes::built_in();
    ShellSetup {
        theme: inner_themes.get_or_default("").clone(),
        ui: Default::default(),
        surfaces: Vec::new(),
        screens: Vec::new(),
        session: SessionFacts { display_server: String::new(), desktop: None, compositing: false, text_scale: 1.0 },
        clock: ClockFacts { clock_24h: true, timezone: "UTC".into(), language: "en".into() },
        user_name: String::new(),
        on_battery: false,
        machine: Default::default(),
        place: None,
    }
}
