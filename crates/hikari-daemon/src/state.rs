//! The daemon's shared state and everything that changes it.

use hikari_core::config::{self, Config};
use hikari_core::ipc::{
    Caption, ClockFacts, Reply, Request, SessionFacts, ShellSetup, ShellStatus, Status, ThemeSummary, ToShell,
    VoiceState,
};
use hikari_core::paths::Paths;
use hikari_core::profile::SystemProfile;
use hikari_core::theme::{Themes, normalize_id};
use std::sync::{Mutex, MutexGuard};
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
    pub shell: ShellStatus,
    /// The last setup sent to shells.
    pub setup: ShellSetup,
    pub setup_warnings: Vec<String>,
    pub demo: Option<AbortHandle>,
}

pub struct Daemon {
    pub paths: Paths,
    pub started: Instant,
    inner: Mutex<Inner>,
    /// Messages for every connected shell.
    pub to_shells: broadcast::Sender<ToShell>,
    pub shutdown: watch::Sender<bool>,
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
            shell: ShellStatus::Starting,
            setup: placeholder_setup(),
            setup_warnings: Vec::new(),
            demo: None,
        };
        let (setup, warnings) = build_setup(&inner);
        inner.setup = setup;
        inner.setup_warnings = warnings;
        for w in inner.config_warnings.iter().chain(&inner.setup_warnings) {
            tracing::warn!("{w}");
        }
        let (to_shells, _) = broadcast::channel(256);
        let (shutdown, _) = watch::channel(false);
        Self { paths, started: Instant::now(), inner: Mutex::new(inner), to_shells, shutdown }
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn broadcast(&self, msg: ToShell) {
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
            ToShell::Visible(inner.visible),
        ];
        (snapshot, rx)
    }

    /// Recompute the shell setup and send it if it changed.
    fn refresh_setup(&self, inner: &mut Inner) {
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

    pub fn set_profile(&self, profile: SystemProfile) {
        let mut inner = self.lock();
        inner.profile = profile;
        self.refresh_setup(&mut inner);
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
        self.refresh_setup(&mut inner);
        tracing::info!("reloaded settings and themes");
    }

    pub fn set_shell_status(&self, status: ShellStatus) {
        self.lock().shell = status;
    }

    pub fn set_visible(&self, visible: bool) {
        let mut inner = self.lock();
        if inner.visible != visible {
            inner.visible = visible;
            self.broadcast(ToShell::Visible(visible));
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
        warnings.extend(inner.themes.errors.iter().map(|e| e.to_string()));
        warnings.extend(inner.setup_warnings.iter().cloned());
        Status {
            version: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            uptime_secs: self.started.elapsed().as_secs(),
            hud_visible: inner.visible,
            shell: inner.shell.clone(),
            theme: inner.setup.theme.id.clone(),
            screen: inner.setup.screen.as_ref().map(|s| {
                let at = format!("{} ({}, {}×{} at {},{})", s.label, s.connector, s.width_px, s.height_px, s.x, s.y);
                if hikari_display::follows_cursor(&inner.setup.ui.monitor) {
                    format!("the one under the mouse pointer; otherwise {at}")
                } else {
                    at
                }
            }),
            voice: inner.voice,
            warnings,
        }
    }

    /// Handle one CLI request.
    pub fn handle(self: &std::sync::Arc<Self>, req: Request) -> Reply {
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
    let choice = hikari_display::choose(&inner.profile.monitors, &ui.monitor);
    warnings.extend(choice.warning);
    let p = &inner.profile;
    let user_name =
        [&p.user.display_name, &p.user.username].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_default();
    let setup = ShellSetup {
        theme,
        screen: choice.monitor.map(hikari_display::screen),
        screens: hikari_display::screens(&p.monitors),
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
        ui,
    };
    (setup, warnings)
}

fn placeholder_setup() -> ShellSetup {
    let inner_themes = Themes::built_in();
    ShellSetup {
        theme: inner_themes.get_or_default("").clone(),
        ui: Default::default(),
        screen: None,
        screens: Vec::new(),
        session: SessionFacts { display_server: String::new(), desktop: None, compositing: false, text_scale: 1.0 },
        clock: ClockFacts { clock_24h: true, timezone: "UTC".into(), language: "en".into() },
        user_name: String::new(),
        on_battery: false,
    }
}
