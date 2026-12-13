//! The `hikari-shell` application: one window for each dashboard on each
//! monitor, plus identify cards and toasts, all animated together.

use crate::anim::OrbMotion;
use crate::boot::BootView;
use crate::clock::{self, ClockText};
use crate::core_hud::{CoreHud, Link, Model};
use crate::dashboard::{GridModel, GridView, PipView};
use crate::link::{self, Outbox};
use crate::media::MediaState;
use crate::meter::Meter;
use crate::overlay::{self, IdentifyView, ToastView};
use crate::surface;
use hikari_core::dashboard::{Dashboard, Layout, Mode, Show};
use hikari_core::ipc::{
    BootScene, Caption, FromShell, IdentifyCard, Live, Screen, ShellSetup, Surface, ToShell, Toast, TranscriptLine,
    VoicePhase, VoiceState,
};
use hikari_core::today::Today;
use hikari_core::widgets::Data;
use hikari_display::x11::Rect;
use hikari_widgets::astro::{GeoPoint, Sky};
use hikari_widgets::sys::Sampler;
use iced::widget::canvas::{self, Cache};
use iced::window::{self, Level, Position};
use iced::{Element, Length, Point, Size, Subscription, Task, keyboard};
use jiff::tz::TimeZone;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How the shell runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// The daemon socket; `None` in preview mode.
    pub socket: Option<PathBuf>,
    pub preview: Option<Preview>,
}

/// Standalone mode for development and screenshots: a normal window, no daemon.
#[derive(Debug, Clone)]
pub struct Preview {
    /// Its first surface is shown.
    pub setup: ShellSetup,
    pub size: Size,
    /// A fixed orb state; `None` loops the demo.
    pub voice: Option<VoiceState>,
    pub caption: Option<Caption>,
    /// Save a PNG after this many seconds, then exit.
    pub screenshot: Option<(PathBuf, f32)>,
    /// A sample conversation to show.
    pub transcript: Vec<TranscriptLine>,
    pub live: Option<Live>,
    /// Show an identify card or a toast instead of the dashboard.
    pub overlay: Option<PreviewOverlay>,
    /// A sample song, with made-up levels.
    pub media: Option<hikari_core::ipc::Media>,
    /// Sample news and a sample day for the Today widgets.
    pub today: Option<Today>,
    /// Show this dashboard in the HUD's place, as "show the …" does.
    pub focus: Option<Dashboard>,
    /// Play a boot sequence (looping), drawn as the monitor with this id sees it.
    pub boot: Option<(crate::boot::Timeline, String)>,
}

#[derive(Debug, Clone)]
pub enum PreviewOverlay {
    Identify(IdentifyCard),
    Toast(Toast),
}

#[derive(Debug, Clone)]
pub enum Message {
    Link(link::Event),
    Tick(Instant),
    Opened(window::Id),
    RawId(window::Id, u64),
    Placed(window::Id, Result<(), String>),
    Closed(window::Id),
    CloseRequested(window::Id),
    Key(keyboard::Event),
    Screenshot(window::Screenshot),
}

/// What a window shows.
enum Kind {
    Surface(Box<Surface>),
    Identify(IdentifyCard),
    Toast(Toast),
    /// The boot sequence on one monitor.
    Boot(Box<Screen>),
}

struct Win {
    kind: Kind,
    /// 0 = closed, 1 = fully open.
    reveal: f32,
    /// Fading out, then closing.
    closing: bool,
    /// Closing only to open again (it moved to another monitor).
    reopen: bool,
    /// `window::close` has been sent.
    close_sent: bool,
    /// When an identify card or toast goes away.
    until: Option<Instant>,
    still: Cache,
    orb_base: Cache,
    still_key: Option<(f32, String)>,
}

impl Win {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            reveal: 0.0,
            closing: false,
            reopen: false,
            close_sent: false,
            until: None,
            still: Cache::new(),
            orb_base: Cache::new(),
            still_key: None,
        }
    }

    fn key(&self) -> Option<&str> {
        match &self.kind {
            Kind::Surface(s) => Some(&s.key),
            _ => None,
        }
    }

    fn clear(&mut self) {
        self.still.clear();
        self.orb_base.clear();
    }
}

pub struct App {
    opts: Options,
    setup: Option<ShellSetup>,
    want_visible: bool,
    windows: BTreeMap<window::Id, Win>,
    motion: OrbMotion,
    voice: VoiceState,
    /// The orb at rest, for dashboards without the voice.
    rest_motion: OrbMotion,
    idle_voice: VoiceState,
    caption: Option<Caption>,
    /// The level bars under the orb.
    meter: Meter,
    /// The recent conversation, oldest first.
    transcript: Vec<TranscriptLine>,
    /// What is being said right now, with suggestions.
    live: Option<Live>,
    /// The now-playing panel.
    media: MediaState,
    link: Link,
    outbox: Option<Outbox>,
    zone: TimeZone,
    clock: ClockText,
    started: Instant,
    last_tick: Instant,
    screenshot_taken: bool,
    /// A dashboard shown in place of what the voice's monitor normally shows.
    focus: Option<Box<Dashboard>>,
    /// The focus waiting for the current one to fade out.
    next_focus: Option<Option<Box<Dashboard>>>,
    /// How far the voice monitor's content has faded in, for swapping it.
    content: f32,
    /// Live readings of this computer, while a widget shows them.
    sampler: Option<Sampler>,
    last_sample: Option<Instant>,
    /// The Sun, Moon and planets now, while a widget shows them.
    sky: Option<Sky>,
    last_sky: Option<Instant>,
    today: Option<Today>,
    /// The boot sequence playing.
    boot: Option<BootScene>,
    /// A dashboard for widgets the boot sequence reveals to draw in.
    boot_board: Dashboard,
}

impl App {
    pub fn boot(opts: Options) -> (Self, Task<Message>) {
        let now = Instant::now();
        let setup = opts.preview.as_ref().map(|p| p.setup.clone());
        let zone = setup.as_ref().map(|s| clock::zone(&s.clock)).unwrap_or_else(TimeZone::system);
        let mut app = Self {
            link: if opts.preview.is_some() { Link::Preview } else { Link::Connecting },
            want_visible: opts.preview.is_some(),
            setup,
            windows: BTreeMap::new(),
            motion: OrbMotion::default(),
            voice: VoiceState::default(),
            rest_motion: OrbMotion::default(),
            idle_voice: VoiceState::default(),
            caption: None,
            meter: Meter::default(),
            transcript: opts.preview.as_ref().map(|p| p.transcript.clone()).unwrap_or_default(),
            live: opts.preview.as_ref().and_then(|p| p.live.clone()),
            media: MediaState::default(),
            outbox: None,
            clock: ClockText::default(),
            zone,
            started: now,
            last_tick: now,
            screenshot_taken: false,
            focus: opts.preview.as_ref().and_then(|p| p.focus.clone()).map(Box::new),
            next_focus: None,
            content: 1.0,
            sampler: None,
            last_sample: None,
            sky: None,
            last_sky: None,
            today: opts.preview.as_ref().and_then(|p| p.today.clone()),
            boot: None,
            boot_board: Dashboard::parse("boot", "mode = \"fullscreen\"\ngrid = [1, 1]\n")
                .map(|(d, _)| d)
                .unwrap_or_default(),
            opts,
        };
        app.refresh_clock();
        app.preview_boot();
        app.media.set_media(app.opts.preview.as_ref().and_then(|p| p.media.clone()));
        let task = match app.opts.preview.as_ref().and_then(|p| p.overlay.clone()) {
            Some(PreviewOverlay::Identify(card)) => app.open_overlay(Kind::Identify(card), None),
            Some(PreviewOverlay::Toast(t)) => app.open_overlay(Kind::Toast(t), None),
            None => app.reconcile(),
        };
        (app, task)
    }

    fn preview_frame(&mut self) {
        let Some(p) = &self.opts.preview else { return };
        let t = self.started.elapsed().as_secs_f32();
        if let Some(v) = p.voice {
            let level = match v.phase {
                VoicePhase::Listening | VoicePhase::Speaking if v.level == 0.0 => hikari_core::demo::synthetic_level(t),
                _ => v.level,
            };
            self.voice = VoiceState { level, ..v };
            self.caption = p.caption.clone();
        } else {
            let (v, c) = hikari_core::demo::state_at(t % (hikari_core::demo::duration() + 2.0));
            self.voice = v;
            self.caption = c;
        }
        if let Some(m) = &p.media {
            // Speech has gaps between words; the made-up voice does too.
            let talking = self.voice.phase == VoicePhase::Listening && (t * 2.3).sin() > -0.3;
            let heard_voice = if talking { self.voice.level } else { 0.0 };
            let mut levels = hikari_core::demo::sample_media_levels(t, m.guard, heard_voice);
            if m.ducked {
                // Turned down while Hikari listens.
                levels.level *= 0.35;
                levels.bands.iter_mut().for_each(|b| *b *= 0.5);
            }
            self.media.set_levels(&levels, Instant::now());
        }
    }

    /// In a preview, the boot sequence as it would be now (looping).
    fn preview_boot(&mut self) {
        let Some((timeline, _)) = self.opts.preview.as_ref().and_then(|p| p.boot.as_ref()) else { return };
        let started = self.started_ms();
        let elapsed = unix_ms().saturating_sub(started);
        let lap = timeline.length_ms + 300 + 900;
        let lap_start = started + elapsed / lap * lap;
        self.boot = timeline.scene_at(lap_start, elapsed % lap);
    }

    /// When the shell started, in ms since the Unix epoch.
    fn started_ms(&self) -> u64 {
        unix_ms().saturating_sub(self.started.elapsed().as_millis() as u64)
    }

    fn refresh_clock(&mut self) {
        if let Some(setup) = &self.setup {
            let now = jiff::Timestamp::now().to_zoned_datetime(self.zone.clone());
            self.clock = clock::format(&now, &setup.clock, setup.ui.clock_seconds);
        }
    }

    fn is_x11(&self) -> bool {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        match self.setup.as_ref().map(|s| s.session.display_server.as_str()) {
            Some("x11") => true,
            Some("wayland") => false,
            _ => env("WAYLAND_DISPLAY").is_none() && env("DISPLAY").is_some(),
        }
    }

    /// Logical pixels to X pixels: winit scales by the desktop's text scale on X11.
    fn scale(&self) -> f32 {
        self.setup.as_ref().map_or(1.0, |s| s.session.text_scale.max(0.5) as f32)
    }

    fn compositing(&self) -> bool {
        self.setup.as_ref().is_some_and(|s| s.session.compositing) && self.opts.preview.is_none()
    }

    /// The surfaces that should be on screen now.
    fn wanted(&self) -> Vec<Surface> {
        let Some(setup) = &self.setup else { return Vec::new() };
        // The boot sequence covers every monitor; dashboards open after it.
        if self.boot.is_some() {
            return Vec::new();
        }
        let mut v: Vec<Surface> =
            setup.surfaces.iter().filter(|s| s.dashboard.show == Show::Always || self.want_visible).cloned().collect();
        if self.opts.preview.is_some() {
            v.truncate(1);
        }
        // While the HUD is open over a monitor, what is docked there steps aside.
        let covered: Vec<String> = v
            .iter()
            .filter(|s| s.dashboard.mode == Mode::Fullscreen && s.dashboard.show == Show::WithHud)
            .map(|s| s.screen.id.clone())
            .collect();
        v.retain(|s| !matches!(s.dashboard.mode, Mode::Sidebar | Mode::Panel) || !covered.contains(&s.screen.id));
        v
    }

    /// Open, update and close windows to match the wanted surfaces.
    fn reconcile(&mut self) -> Task<Message> {
        if self.setup.is_none() {
            return Task::none();
        }
        let wanted = self.wanted();
        let mut tasks = Vec::new();
        for (id, w) in &mut self.windows {
            let Kind::Surface(s) = &mut w.kind else { continue };
            match wanted.iter().find(|d| d.key == s.key) {
                Some(d) => {
                    let moved = !surface::same_place(&d.screen, &s.screen)
                        || (d.dashboard.mode, d.dashboard.edge, d.dashboard.size)
                            != (s.dashboard.mode, s.dashboard.edge, s.dashboard.size);
                    if *d != **s {
                        **s = d.clone();
                        w.still.clear();
                        w.orb_base.clear();
                    }
                    if moved && !w.reopen {
                        // Window managers ignore moves of fullscreen windows:
                        // close it and open it again in the new place.
                        w.closing = true;
                        w.reopen = true;
                        if !w.close_sent {
                            w.close_sent = true;
                            tasks.push(window::close(*id));
                        }
                    } else if !w.close_sent {
                        w.closing = false;
                    }
                }
                None => w.closing = true,
            }
        }
        for d in wanted {
            if !self.windows.values().any(|w| w.key() == Some(d.key.as_str())) {
                tasks.push(self.open_surface(d));
            }
        }
        tasks.push(self.reconcile_boot());
        Task::batch(tasks)
    }

    /// The monitors the boot sequence plays on.
    fn boot_screens(&self) -> Vec<Screen> {
        let (Some(setup), Some(scene)) = (&self.setup, &self.boot) else { return Vec::new() };
        if let Some((_, id)) = self.opts.preview.as_ref().and_then(|p| p.boot.as_ref()) {
            let mut s = setup.surfaces.first().map(|s| s.screen.clone()).into_iter().collect::<Vec<_>>();
            s.iter_mut().for_each(|s| s.id.clone_from(id));
            return s;
        }
        setup.screens.iter().filter(|s| scene.screens.contains(&s.id)).cloned().collect()
    }

    /// Open and close the boot sequence's windows.
    fn reconcile_boot(&mut self) -> Task<Message> {
        let screens = self.boot_screens();
        for w in self.windows.values_mut() {
            if let Kind::Boot(s) = &w.kind {
                if screens.iter().any(|x| x.id == s.id) {
                    if !w.close_sent {
                        w.closing = false;
                    }
                } else {
                    w.closing = true;
                }
            }
        }
        let mut tasks = Vec::new();
        for s in screens {
            let open = self.windows.values().any(|w| matches!(&w.kind, Kind::Boot(b) if b.id == s.id) && !w.close_sent);
            if !open {
                tasks.push(self.open_boot(s));
            }
        }
        Task::batch(tasks)
    }

    fn open_boot(&mut self, s: Screen) -> Task<Message> {
        let mut settings = self.base_settings();
        let known = s.width_px > 0;
        if let Some(p) = &self.opts.preview {
            settings.decorations = true;
            settings.level = Level::Normal;
            settings.size = p.size;
        } else if known && self.is_x11() {
            let (at, size) = self.logical(Rect { x: s.x, y: s.y, width: s.width_px, height: s.height_px });
            settings.position = Position::Specific(at);
            settings.size = size;
        } else {
            settings.fullscreen = true;
        }
        tracing::info!("opening the boot sequence on {}", if known { &s.connector } else { "the display" });
        let (id, open) = window::open(settings);
        self.windows.insert(id, Win::new(Kind::Boot(Box::new(s))));
        open.map(Message::Opened)
    }

    fn base_settings(&self) -> window::Settings {
        window::Settings {
            decorations: false,
            transparent: self.compositing(),
            level: Level::AlwaysOnTop,
            exit_on_close_request: false,
            platform_specific: window::settings::PlatformSpecific {
                application_id: "hikari".into(),
                ..Default::default()
            },
            ..window::Settings::default()
        }
    }

    fn logical(&self, r: Rect) -> (Point, Size) {
        let ts = self.scale();
        (Point::new(r.x as f32 / ts, r.y as f32 / ts), Size::new(r.width as f32 / ts, r.height as f32 / ts))
    }

    fn open_surface(&mut self, d: Surface) -> Task<Message> {
        let mut settings = self.base_settings();
        let known = d.screen.width_px > 0;
        if let Some(p) = &self.opts.preview {
            settings.decorations = true;
            settings.level = Level::Normal;
            settings.size = p.size;
        } else {
            let rect = surface::rect(&d.dashboard, &d.screen, self.scale());
            let (at, size) = self.logical(rect);
            match d.dashboard.mode {
                Mode::Fullscreen if !(known && self.is_x11()) => settings.fullscreen = true,
                Mode::Windowed => {
                    settings.decorations = true;
                    settings.level = Level::Normal;
                    settings.size = size;
                    settings.position = if known { Position::Specific(at) } else { Position::Centered };
                }
                _ => {
                    settings.size = size;
                    if known {
                        settings.position = Position::Specific(at);
                    }
                }
            }
        }
        tracing::info!(
            "opening \"{}\" on {}",
            d.dashboard.name,
            if known { &d.screen.connector } else { "the display" }
        );
        let (id, open) = window::open(settings);
        self.windows.insert(id, Win::new(Kind::Surface(Box::new(d))));
        open.map(Message::Opened)
    }

    /// An identify card or a toast: override-redirect, so it shows at once
    /// where it is put. `screen` is where; `None` for the voice's monitor.
    fn open_overlay(&mut self, kind: Kind, screen: Option<Screen>) -> Task<Message> {
        let mut settings = self.base_settings();
        let ts = self.scale();
        let until = match &kind {
            Kind::Identify(c) => Instant::now() + Duration::from_secs_f32(c.seconds.max(1.0)),
            Kind::Toast(t) => Instant::now() + Duration::from_secs_f32(t.seconds.max(1.0)),
            Kind::Surface(_) | Kind::Boot(_) => unreachable!("not an overlay"),
        };
        if let Some(p) = &self.opts.preview {
            settings.decorations = true;
            settings.level = Level::Normal;
            settings.size = match &kind {
                Kind::Toast(_) => Size::new(440.0, 118.0),
                _ => overlay::CARD,
            };
            let _ = p;
        } else {
            let screen = screen.filter(|s| s.width_px > 0);
            let rect = screen.as_ref().map(|s| match &kind {
                Kind::Toast(_) => {
                    let slot = self
                        .windows
                        .values()
                        .filter(|w| {
                            matches!(&w.kind, Kind::Toast(t) if t.screen.as_ref().is_none_or(|x| x.id == s.id))
                                && !w.closing
                        })
                        .count();
                    surface::toast(s, slot, ts)
                }
                _ => surface::centered(s, (overlay::CARD.width * ts) as u32, (overlay::CARD.height * ts) as u32),
            });
            settings.platform_specific.override_redirect = self.is_x11() && rect.is_some();
            if let Some(r) = rect {
                let (at, size) = self.logical(r);
                settings.position = Position::Specific(at);
                settings.size = size;
            } else {
                settings.size = match &kind {
                    Kind::Toast(_) => Size::new(440.0, 118.0),
                    _ => overlay::CARD,
                };
                settings.position = Position::Centered;
            }
        }
        let (id, open) = window::open(settings);
        let mut w = Win::new(kind);
        w.until = Some(until);
        self.windows.insert(id, w);
        open.discard()
    }

    /// The monitor the voice is on, for toasts that name none.
    fn voice_screen(&self) -> Option<Screen> {
        let setup = self.setup.as_ref()?;
        setup
            .surfaces
            .iter()
            .find(|s| s.voice)
            .map(|s| s.screen.clone())
            .or_else(|| setup.screens.iter().find(|s| s.primary).cloned())
            .or_else(|| setup.screens.first().cloned())
    }

    fn tell(&self, msg: FromShell) {
        if let Some(o) = &self.outbox {
            o.send(msg);
        }
    }

    fn hide(&mut self, tell_daemon: bool) -> Task<Message> {
        self.want_visible = false;
        self.focus = None;
        self.next_focus = None;
        self.content = 1.0;
        if tell_daemon {
            self.tell(FromShell::Dismissed);
        }
        self.reconcile()
    }

    /// Put a freshly opened window in its place.
    fn place(&self, id: window::Id) -> Task<Message> {
        let Some(w) = self.windows.get(&id) else { return Task::none() };
        if let Kind::Boot(s) = &w.kind {
            if self.opts.preview.is_some() {
                return window::gain_focus(id);
            }
            // Focus where the voice is, so Esc reaches it.
            let voice = self.boot.as_ref().is_some_and(|b| b.voice_screen == s.id);
            let focus = if voice { window::gain_focus(id) } else { Task::none() };
            if s.width_px > 0 && self.is_x11() {
                return Task::batch([window::raw_id::<Message>(id).map(move |raw| Message::RawId(id, raw)), focus]);
            }
            return Task::batch([window::set_mode(id, window::Mode::Fullscreen), focus]);
        }
        let Kind::Surface(s) = &w.kind else { return Task::none() };
        if self.opts.preview.is_some() {
            return window::gain_focus(id);
        }
        let focus = if s.voice && s.dashboard.mode == Mode::Fullscreen { window::gain_focus(id) } else { Task::none() };
        if s.screen.width_px > 0 && self.is_x11() {
            return Task::batch([window::raw_id::<Message>(id).map(move |raw| Message::RawId(id, raw)), focus]);
        }
        match s.dashboard.mode {
            Mode::Fullscreen => Task::batch([window::set_mode(id, window::Mode::Fullscreen), focus]),
            _ => Task::none(),
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Link(link::Event::Connected(outbox)) => {
                tracing::info!("connected to the daemon");
                self.outbox = Some(outbox);
                self.link = Link::Connected;
                Task::none()
            }
            Message::Link(link::Event::Lost(_)) => {
                self.outbox = None;
                self.link = Link::Connecting;
                Task::none()
            }
            Message::Link(link::Event::Message(msg)) => self.on_daemon(msg),
            Message::Tick(now) => {
                let dt = now.saturating_duration_since(self.last_tick).as_secs_f32();
                self.last_tick = now;
                self.tick(dt)
            }
            Message::Opened(id) => self.place(id),
            Message::RawId(id, raw) => {
                if let Some(Kind::Boot(s)) = self.windows.get(&id).map(|w| &w.kind) {
                    let screen = (**s).clone();
                    let place = move || hikari_display::x11::place_fullscreen(raw, &screen);
                    return Task::perform(
                        async move { tokio::task::spawn_blocking(place).await.unwrap_or_else(|e| Err(e.to_string())) },
                        move |r| Message::Placed(id, r),
                    );
                }
                let Some(Kind::Surface(s)) = self.windows.get(&id).map(|w| &w.kind) else { return Task::none() };
                let d = &s.dashboard;
                let rect = surface::rect(d, &s.screen, self.scale());
                let screen = s.screen.clone();
                let side = surface::side(d.edge);
                let screens = self.setup.as_ref().map(|s| s.screens.clone()).unwrap_or_default();
                let reserve = d.show == Show::Always && surface::outer_edge(rect, side, &screens);
                let mode = d.mode;
                // Placement waits on the window manager, so keep it off the async threads.
                let place = move || match mode {
                    Mode::Fullscreen => hikari_display::x11::place_fullscreen(raw, &screen),
                    Mode::Sidebar | Mode::Panel => hikari_display::x11::place_docked(raw, rect, side, reserve),
                    Mode::Windowed => hikari_display::x11::place_window(raw, rect),
                };
                Task::perform(
                    async move { tokio::task::spawn_blocking(place).await.unwrap_or_else(|e| Err(e.to_string())) },
                    move |r| Message::Placed(id, r),
                )
            }
            Message::Placed(id, Err(e)) => {
                tracing::warn!("{e}");
                self.tell(FromShell::Problem(e));
                match self.windows.get(&id).map(|w| &w.kind) {
                    Some(Kind::Surface(s)) if s.dashboard.mode == Mode::Fullscreen => {
                        window::set_mode(id, window::Mode::Fullscreen)
                    }
                    Some(Kind::Boot(_)) => window::set_mode(id, window::Mode::Fullscreen),
                    _ => Task::none(),
                }
            }
            Message::Placed(_, Ok(())) => Task::none(),
            Message::CloseRequested(id) => match self.windows.get_mut(&id) {
                Some(w) if matches!(&w.kind, Kind::Boot(_)) => {
                    self.tell(FromShell::SkipBoot);
                    Task::none()
                }
                Some(w) if !matches!(&w.kind, Kind::Surface(_)) => {
                    w.closing = true;
                    Task::none()
                }
                Some(_) => self.hide(true),
                None => Task::none(),
            },
            Message::Closed(id) => {
                let Some(w) = self.windows.remove(&id) else { return Task::none() };
                if self.opts.preview.is_some() && self.windows.is_empty() {
                    return iced::exit();
                }
                let with_hud = matches!(&w.kind, Kind::Surface(s) if s.dashboard.show == Show::WithHud);
                if w.reopen {
                    return self.reconcile();
                }
                if with_hud && !w.close_sent && self.want_visible {
                    // Closed by the window manager rather than by us.
                    return self.hide(true);
                }
                Task::none()
            }
            Message::Key(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => {
                if self.opts.preview.is_some() {
                    return iced::exit();
                }
                if self.boot.as_ref().is_some_and(|b| b.ending_ms.is_none()) {
                    // Esc skips the boot sequence.
                    self.tell(FromShell::SkipBoot);
                    return Task::none();
                }
                self.hide(true)
            }
            Message::Key(_) => Task::none(),
            Message::Screenshot(shot) => {
                if let Some((path, _)) = self.opts.preview.as_ref().and_then(|p| p.screenshot.clone()) {
                    match crate::screenshot::save(&shot, &path) {
                        Ok(()) => println!("saved {}", path.display()),
                        Err(e) => eprintln!("could not save {}: {e}", path.display()),
                    }
                }
                iced::exit()
            }
        }
    }

    fn on_daemon(&mut self, msg: ToShell) -> Task<Message> {
        match msg {
            ToShell::Setup(setup) => {
                self.zone = clock::zone(&setup.clock);
                self.setup = Some(*setup);
                for w in self.windows.values_mut() {
                    w.clear();
                }
                self.refresh_clock();
                self.reconcile()
            }
            ToShell::Visible(v) => {
                self.want_visible = v;
                self.reconcile()
            }
            ToShell::Voice(v) => {
                self.voice = v;
                Task::none()
            }
            ToShell::Caption(c) => {
                self.caption = c;
                Task::none()
            }
            ToShell::Transcript(lines) => {
                self.transcript = lines;
                Task::none()
            }
            ToShell::Live(live) => {
                self.live = live;
                Task::none()
            }
            ToShell::Identify(cards) => {
                for w in self.windows.values_mut() {
                    if matches!(w.kind, Kind::Identify(_)) {
                        w.closing = true;
                    }
                }
                let tasks: Vec<_> = cards
                    .into_iter()
                    .map(|c| {
                        let screen = c.screen.clone();
                        self.open_overlay(Kind::Identify(c), Some(screen))
                    })
                    .collect();
                Task::batch(tasks)
            }
            ToShell::Toast(t) => {
                tracing::info!("toast: {}: {}", t.title, t.body);
                let screen = t.screen.clone().or_else(|| self.voice_screen());
                self.open_overlay(Kind::Toast(t), screen)
            }
            ToShell::Media(m) => {
                self.media.set_media(m);
                Task::none()
            }
            ToShell::MediaLevels(l) => {
                self.media.set_levels(&l, Instant::now());
                Task::none()
            }
            ToShell::Focus(d) => {
                if d != self.focus {
                    self.next_focus = Some(d);
                }
                Task::none()
            }
            ToShell::Today(t) => {
                self.today = Some(*t);
                Task::none()
            }
            ToShell::Boot(scene) => {
                let was = self.boot.is_some();
                self.boot = scene.map(|s| *s);
                if was != self.boot.is_some() { self.reconcile() } else { Task::none() }
            }
            ToShell::Quit => iced::exit(),
        }
    }

    /// The dashboards on screen now, the focus included.
    fn shown(&self) -> impl Iterator<Item = &Dashboard> {
        let surfaces = self.windows.values().filter_map(|w| match &w.kind {
            Kind::Surface(s) if !w.closing => Some(&s.dashboard),
            _ => None,
        });
        surfaces.chain(self.focus.as_deref())
    }

    /// Whether a dashboard on screen has a widget that needs `data`.
    fn shows(&self, data: Data) -> bool {
        let needs = |kind: &str| hikari_core::widgets::find(kind).is_some_and(|i| i.data == data);
        let boot = self.boot.as_ref().is_some_and(|b| {
            b.items.iter().any(|i| matches!(&i.show, hikari_core::ipc::BootShow::Widget { kind, .. } if needs(kind)))
        });
        boot || self.shown().any(|d| d.widgets.iter().any(|w| needs(&w.kind)))
    }

    /// Dashboards with moving widgets (a turning globe, a scanning table).
    fn animated(&self) -> bool {
        self.shows(Data::System)
            || self.shows(Data::Sky)
            || self.shows(Data::Today)
            || self.shown().any(|d| d.widgets.iter().any(|w| matches!(w.kind.as_str(), "periodic-table" | "element")))
    }

    /// Take readings and work out the sky, once a second, only while shown.
    fn refresh_data(&mut self, now: Instant) {
        let due = |last: Option<Instant>| last.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1));
        if self.shows(Data::System) {
            if due(self.last_sample) {
                self.sampler.get_or_insert_with(Sampler::default).sample_at(now);
                self.last_sample = Some(now);
            }
        } else if self.sampler.is_some() {
            self.sampler = None;
            self.last_sample = None;
        }
        if self.shows(Data::Sky) || self.shows(Data::Today) {
            if due(self.last_sky) {
                let here =
                    self.setup.as_ref().and_then(|s| s.place.as_ref()).map(|p| GeoPoint { lat: p.lat, lon: p.lon });
                self.sky = Some(Sky::at(unix_now(), here));
                self.last_sky = Some(now);
            }
        } else {
            self.sky = None;
            self.last_sky = None;
        }
    }

    fn tick(&mut self, dt: f32) -> Task<Message> {
        self.preview_frame();
        let mut tasks = Vec::new();
        if self.opts.preview.as_ref().is_some_and(|p| p.boot.is_some()) {
            let was = self.boot.is_some();
            self.preview_boot();
            if was != self.boot.is_some() {
                tasks.push(self.reconcile());
            }
        }
        self.refresh_clock();
        let reduced = self.setup.as_ref().is_some_and(|s| s.ui.reduced_motion);
        self.motion.update(&self.voice, dt, reduced);
        // The bars show the microphone only: while Hikari speaks they rest.
        let heard = if self.voice.phase == VoicePhase::Listening { self.voice.level } else { 0.0 };
        self.meter.update(heard, dt);
        self.media.update(dt, Instant::now());
        let settled = self.motion.settled(&self.voice);
        let now = Instant::now();
        // Swapping what the voice's monitor shows: fade out, swap, fade in.
        let swap_speed = if reduced { 1.0 / 0.12 } else { 1.0 / 0.35 };
        if self.next_focus.is_some() {
            self.content = (self.content - dt * swap_speed).max(0.0);
            if self.content <= 0.0 {
                self.focus = self.next_focus.take().flatten();
                for w in self.windows.values_mut() {
                    w.clear();
                    w.still_key = None;
                }
            }
        } else {
            self.content = (self.content + dt * swap_speed).min(1.0);
        }
        self.refresh_data(now);
        let theme_id = self.setup.as_ref().map(|s| s.theme.id.clone()).unwrap_or_default();

        for (id, w) in &mut self.windows {
            if w.until.is_some_and(|t| now >= t) && self.opts.preview.is_none() {
                w.closing = true;
            }
            let target = if w.closing { 0.0 } else { 1.0 };
            let open_time = match &w.kind {
                Kind::Surface(s) if s.dashboard.mode == Mode::Fullscreen => 1.1,
                Kind::Surface(_) => 0.5,
                // The scene fades itself in and out.
                Kind::Boot(_) => 0.05,
                _ => 0.25,
            };
            let speed = match (reduced, w.closing) {
                (true, _) => 1.0 / 0.15,
                (false, false) => 1.0 / open_time,
                (false, true) => 1.0 / 0.28,
            };
            w.reveal = if w.reveal < target {
                (w.reveal + dt * speed).min(target)
            } else {
                (w.reveal - dt * speed).max(target)
            };
            // The still layers only change while a window opens or closes.
            let theme = match &w.kind {
                Kind::Surface(s) => s.theme.as_ref().map_or(theme_id.clone(), |t| t.id.clone()),
                _ => theme_id.clone(),
            };
            let voice_window = matches!(&w.kind, Kind::Surface(s) if s.voice);
            let shown = if voice_window { w.reveal.min(self.content) } else { w.reveal };
            let key = (shown, theme);
            if w.still_key.as_ref() != Some(&key) {
                w.clear();
                w.still_key = Some(key);
            }
            if !(w.reveal >= 1.0 && settled) {
                w.orb_base.clear();
            }
            if w.closing && w.reveal <= 0.0 && !w.close_sent {
                w.close_sent = true;
                tasks.push(window::close(*id));
            }
        }

        if let Some(p) = &self.opts.preview
            && let Some((_, at)) = &p.screenshot
            && !self.screenshot_taken
            && self.started.elapsed().as_secs_f32() >= *at
            && let Some(id) = self.windows.keys().next().copied()
        {
            self.screenshot_taken = true;
            tasks.push(window::screenshot(id).map(Message::Screenshot));
        }
        Task::batch(tasks)
    }

    /// Frames per second right now: fast while anything is moving, slow when only
    /// the idle micro-motion runs, slower still on battery or with reduced motion.
    fn frame_interval(&self) -> Option<Duration> {
        let setup = self.setup.as_ref()?;
        if self.windows.is_empty() {
            return None;
        }
        let ui = &setup.ui;
        let transitioning = self.windows.values().any(|w| (w.reveal - if w.closing { 0.0 } else { 1.0 }).abs() > 1e-3);
        let overlays = self.windows.values().any(|w| w.until.is_some());
        let demo_loop = self.opts.preview.as_ref().is_some_and(|p| p.voice.is_none());
        let busy = transitioning
            || self.boot.is_some()
            || self.next_focus.is_some()
            || self.content < 1.0
            || !self.motion.settled(&self.voice)
            || self.meter.active()
            || self.live.is_some()
            || demo_loop;
        let fps = if busy {
            ui.active_fps
        } else if self.media.active() && self.want_visible {
            // Only the music scope moves: it reads fine at 30.
            ui.active_fps.min(30)
        } else if self.animated() && !ui.reduced_motion {
            // A turning globe or a scanning table: smooth, but not flat out,
            // and gentler still without a GPU.
            if crate::dashboard::SOFTWARE.load(std::sync::atomic::Ordering::Relaxed) {
                10
            } else if setup.on_battery {
                ui.battery_fps.max(15)
            } else {
                ui.active_fps.min(30)
            }
        } else if overlays {
            // Only waiting for a card or toast to expire.
            4
        } else if ui.reduced_motion {
            if ui.clock_seconds { 4 } else { 1 }
        } else if setup.on_battery {
            ui.battery_fps
        } else {
            ui.idle_fps
        };
        Some(Duration::from_secs_f64(1.0 / f64::from(fps.max(1))))
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            window::close_events().map(Message::Closed),
            window::close_requests().map(Message::CloseRequested),
            keyboard::listen().map(Message::Key),
        ];
        if let Some(socket) = &self.opts.socket {
            subs.push(link::subscription(socket.clone()).map(Message::Link));
        }
        if let Some(interval) = self.frame_interval() {
            subs.push(iced::time::every(interval).map(Message::Tick));
        }
        Subscription::batch(subs)
    }

    /// How opaque a window's background is.
    fn glass(&self, theme: &hikari_core::theme::Theme, reveal: f32) -> f32 {
        let Some(setup) = &self.setup else { return 1.0 };
        if !self.compositing() {
            return 1.0;
        }
        setup.ui.opacity.unwrap_or(theme.glass_opacity) * crate::anim::ease_out_cubic(reveal * 1.6)
    }

    pub fn view(&self, id: window::Id) -> Element<'_, Message> {
        let (Some(setup), Some(w)) = (&self.setup, self.windows.get(&id)) else {
            return iced::widget::Space::new().into();
        };
        match &w.kind {
            Kind::Surface(s) => {
                let theme = s.theme.as_ref().unwrap_or(&setup.theme);
                let background = self.glass(theme, w.reveal);
                // Elsewhere than the voice, the orb rests and the words stay away.
                let voiced = s.voice || self.opts.preview.is_some();
                let (motion, voice, caption, bars, live, media) = if voiced {
                    (
                        &self.motion,
                        &self.voice,
                        self.caption.as_ref(),
                        self.meter.bars(),
                        self.live.as_ref(),
                        Some(&self.media),
                    )
                } else {
                    (&self.rest_motion, &self.idle_voice, None, &[][..], None, None)
                };
                let focus = self.focus.as_deref().filter(|_| s.voice);
                let reveal = if s.voice { w.reveal.min(self.content) } else { w.reveal };
                if s.dashboard.layout == Layout::Core && focus.is_none() {
                    let model = Model {
                        setup,
                        theme,
                        background,
                        screen: (s.screen.width_px > 0).then_some(&s.screen),
                        clock: &self.clock,
                        motion,
                        voice,
                        caption,
                        bars,
                        transcript: &self.transcript,
                        live,
                        reveal,
                        time: self.started.elapsed().as_secs_f32(),
                        link: self.link,
                        orb_still: reveal >= 1.0 && motion.settled(voice),
                        media,
                    };
                    fill(CoreHud { model, still: &w.still, orb_base: &w.orb_base })
                } else {
                    let dashboard = focus.unwrap_or(&s.dashboard);
                    let model = GridModel {
                        setup,
                        theme,
                        dashboard,
                        screen: &s.screen,
                        clock: &self.clock,
                        motion: &self.motion,
                        voice: &self.voice,
                        voiced,
                        caption: if voiced { self.caption.as_ref() } else { None },
                        bars: self.meter.bars(),
                        transcript: &self.transcript,
                        live: self.live.as_ref(),
                        reveal,
                        time: self.started.elapsed().as_secs_f32(),
                        link: self.link,
                        background,
                        unix: unix_now(),
                        zone: &self.zone,
                        sys: self.sampler.as_ref().filter(|s| s.has_readings()),
                        sky: self.sky.as_ref(),
                        today: self.today.as_ref(),
                        pip: focus.is_some() && voiced && !dashboard.can_have_voice(),
                    };
                    if model.pip {
                        iced::widget::stack![fill(GridView { model, still: &w.still }), fill(PipView { model })].into()
                    } else {
                        fill(GridView { model, still: &w.still })
                    }
                }
            }
            Kind::Identify(card) => fill(IdentifyView {
                card,
                theme: &setup.theme,
                reveal: w.reveal,
                background: self.glass(&setup.theme, 1.0),
            }),
            Kind::Boot(screen) => {
                let Some(scene) = &self.boot else { return iced::widget::Space::new().into() };
                let theme = &setup.theme;
                let widgets = GridModel {
                    setup,
                    theme,
                    dashboard: &self.boot_board,
                    screen,
                    clock: &self.clock,
                    motion: &self.rest_motion,
                    voice: &self.idle_voice,
                    voiced: false,
                    caption: None,
                    bars: &[],
                    transcript: &[],
                    live: None,
                    reveal: 1.0,
                    time: self.started.elapsed().as_secs_f32(),
                    link: self.link,
                    background: 0.0,
                    unix: unix_now(),
                    zone: &self.zone,
                    sys: self.sampler.as_ref().filter(|s| s.has_readings()),
                    sky: self.sky.as_ref(),
                    today: self.today.as_ref(),
                    pip: false,
                };
                fill(BootView {
                    scene,
                    screen: &screen.id,
                    theme,
                    now_ms: unix_ms(),
                    time: self.started.elapsed().as_secs_f32(),
                    motion: &self.motion,
                    reduced_motion: setup.ui.reduced_motion,
                    reveal: w.reveal,
                    widgets: Some(widgets),
                })
            }
            Kind::Toast(toast) => fill(ToastView {
                toast,
                theme: &setup.theme,
                reveal: w.reveal,
                background: self.glass(&setup.theme, 1.0),
            }),
        }
    }

    pub fn style(&self, _theme: &iced::Theme) -> iced::theme::Style {
        let Some(setup) = &self.setup else {
            return iced::theme::Style { background_color: iced::Color::TRANSPARENT, text_color: iced::Color::WHITE };
        };
        let th = &setup.theme;
        // Each window paints its own glass; without a compositor the window is opaque.
        let background =
            if self.compositing() { iced::Color::TRANSPARENT } else { crate::hud::color(th.colors.background, 1.0) };
        iced::theme::Style { background_color: background, text_color: crate::hud::color(th.colors.text, 1.0) }
    }

    pub fn title(&self, id: window::Id) -> String {
        match self.windows.get(&id).map(|w| &w.kind) {
            Some(Kind::Surface(s)) if s.voice && self.focus.is_some() => {
                format!("Hikari · {}", self.focus.as_ref().map_or("", |d| d.name.as_str()))
            }
            Some(Kind::Surface(s)) if s.dashboard.layout != Layout::Core => format!("Hikari · {}", s.dashboard.name),
            Some(Kind::Identify(c)) => format!("Hikari · monitor {}", c.number),
            Some(Kind::Toast(_)) => "Hikari · notice".into(),
            Some(Kind::Boot(_)) => "Hikari · starting".into(),
            _ => "Hikari".into(),
        }
    }
}

/// A canvas filling its window.
fn fill<'a, P: canvas::Program<Message> + 'a>(program: P) -> Element<'a, Message> {
    canvas::Canvas::new(program).width(Length::Fill).height(Length::Fill).into()
}

/// Milliseconds since the Unix epoch.
fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Seconds since the Unix epoch.
fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}
