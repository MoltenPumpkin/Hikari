//! The `hikari-shell` application: owns the HUD window and animates it.

use crate::anim::OrbMotion;
use crate::clock::{self, ClockText};
use crate::core_hud::{CoreHud, Link, Model};
use crate::link::{self, Outbox};
use crate::meter::Meter;
use hikari_core::ipc::{Caption, FromShell, Live, Screen, ShellSetup, ToShell, TranscriptLine, VoicePhase, VoiceState};
use iced::widget::canvas::{self, Cache};
use iced::window::{self, Level, Position};
use iced::{Element, Length, Point, Size, Subscription, Task, keyboard};
use jiff::tz::TimeZone;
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
}

#[derive(Debug, Clone)]
pub enum Message {
    Link(link::Event),
    Tick(Instant),
    Opened(window::Id),
    RawId(u64),
    Placed(Result<(), String>),
    Closed(window::Id),
    CloseRequested(window::Id),
    Key(keyboard::Event),
    Screenshot(window::Screenshot),
}

pub struct App {
    opts: Options,
    setup: Option<ShellSetup>,
    want_visible: bool,
    window: Option<window::Id>,
    /// 0 = closed, 1 = fully open; animates toward `want_visible`.
    reveal: f32,
    motion: OrbMotion,
    voice: VoiceState,
    caption: Option<Caption>,
    /// The level bars under the orb.
    meter: Meter,
    /// The recent conversation, oldest first.
    transcript: Vec<TranscriptLine>,
    /// What is being said right now, with suggestions.
    live: Option<Live>,
    link: Link,
    outbox: Option<Outbox>,
    zone: TimeZone,
    clock: ClockText,
    started: Instant,
    last_tick: Instant,
    still: Cache,
    orb_base: Cache,
    still_key: Option<(f32, String)>,
    placed_on: Option<Screen>,
    /// The monitor the window is on (or opening on) this time it is shown.
    current: Option<Screen>,
    /// The window is closing only to reopen on another monitor.
    reopening: bool,
    /// A monitor asked for by name ("switch monitors"), used until the HUD is
    /// next hidden.
    chosen: Option<Screen>,
    screenshot_taken: bool,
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
            window: None,
            reveal: 0.0,
            motion: OrbMotion::default(),
            voice: VoiceState::default(),
            caption: None,
            meter: Meter::default(),
            transcript: opts.preview.as_ref().map(|p| p.transcript.clone()).unwrap_or_default(),
            live: opts.preview.as_ref().and_then(|p| p.live.clone()),
            outbox: None,
            clock: ClockText::default(),
            zone,
            started: now,
            last_tick: now,
            still: Cache::new(),
            orb_base: Cache::new(),
            still_key: None,
            placed_on: None,
            current: None,
            reopening: false,
            chosen: None,
            screenshot_taken: false,
            opts,
        };
        app.refresh_clock();
        let task = app.sync_window();
        (app, task)
    }

    fn preview_frame(&mut self) {
        let Some(p) = &self.opts.preview else { return };
        let t = self.started.elapsed().as_secs_f32();
        match p.voice {
            Some(v) => {
                let level = match v.phase {
                    VoicePhase::Listening | VoicePhase::Speaking if v.level == 0.0 => {
                        hikari_core::demo::synthetic_level(t)
                    }
                    _ => v.level,
                };
                self.voice = VoiceState { level, ..v };
                self.caption = p.caption.clone();
            }
            None => {
                let (v, c) = hikari_core::demo::state_at(t % (hikari_core::demo::duration() + 2.0));
                self.voice = v;
                self.caption = c;
            }
        }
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

    fn follows_cursor(&self) -> bool {
        self.setup.as_ref().is_some_and(|s| hikari_display::follows_cursor(&s.ui.monitor))
    }

    /// The monitor to open on: the one under the mouse pointer when following
    /// it (X11 only; on Wayland the compositor picks, usually the focused
    /// output), else the configured one.
    fn target_screen(&self) -> Option<Screen> {
        let setup = self.setup.as_ref()?;
        if let Some(s) = &self.chosen {
            return Some(s.clone());
        }
        if self.opts.preview.is_none() && self.follows_cursor() && self.is_x11() {
            match hikari_display::x11::screen_under_pointer(&setup.screens) {
                Ok(Some(s)) => return Some(s),
                Ok(None) => {}
                Err(e) => tracing::warn!("{e}"),
            }
        }
        setup.screen.clone()
    }

    /// Open or start closing the window to match `want_visible`.
    fn sync_window(&mut self) -> Task<Message> {
        if self.setup.is_none() || !self.want_visible || self.window.is_some() {
            return Task::none();
        }
        self.current = self.target_screen();
        let Some(setup) = &self.setup else { return Task::none() };
        let transparent = setup.session.compositing && self.opts.preview.is_none();
        let mut settings = window::Settings {
            decorations: false,
            transparent,
            level: Level::AlwaysOnTop,
            exit_on_close_request: false,
            platform_specific: window::settings::PlatformSpecific {
                application_id: "hikari".into(),
                ..Default::default()
            },
            ..window::Settings::default()
        };
        if let Some(p) = &self.opts.preview {
            settings.decorations = true;
            settings.level = Level::Normal;
            settings.size = p.size;
        } else if let Some(s) = self.current.as_ref().filter(|_| self.is_x11()) {
            // Placed exactly with X11 calls once open; this is only a first guess.
            let ts = setup.session.text_scale.max(0.5) as f32;
            settings.position = Position::Specific(Point::new(s.x as f32 / ts, s.y as f32 / ts));
            settings.size = Size::new(s.width_px as f32 / ts, s.height_px as f32 / ts);
        } else {
            settings.fullscreen = true;
        }
        let (id, open) = window::open(settings);
        self.window = Some(id);
        self.reveal = 0.0;
        self.still.clear();
        open.map(Message::Opened)
    }

    fn tell(&self, msg: FromShell) {
        if let Some(o) = &self.outbox {
            o.send(msg);
        }
    }

    fn hide(&mut self, tell_daemon: bool) {
        self.want_visible = false;
        if tell_daemon && let Some(o) = &self.outbox {
            o.send(FromShell::Dismissed);
        }
    }

    fn place(&self, id: window::Id) -> Task<Message> {
        if self.opts.preview.is_some() {
            return window::gain_focus(id);
        }
        match &self.current {
            Some(_) if self.is_x11() => {
                Task::batch([window::raw_id::<Message>(id).map(Message::RawId), window::gain_focus(id)])
            }
            None if self.is_x11() => {
                Task::batch([window::set_mode(id, window::Mode::Fullscreen), window::gain_focus(id)])
            }
            // Wayland: the compositor chooses the output (per-output surfaces come in phase 4).
            _ => Task::batch([window::set_mode(id, window::Mode::Fullscreen), window::gain_focus(id)]),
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
            Message::Opened(id) => {
                tracing::info!("HUD window open");
                self.place(id)
            }
            Message::RawId(raw) => {
                let Some(screen) = self.current.clone() else { return Task::none() };
                self.placed_on = Some(screen.clone());
                self.tell(FromShell::OnScreen(Some(screen.id.clone())));
                // Placement waits on the window manager, so keep it off the async threads.
                let place = move || hikari_display::x11::place_fullscreen(raw, &screen);
                Task::perform(
                    async move { tokio::task::spawn_blocking(place).await.unwrap_or_else(|e| Err(e.to_string())) },
                    Message::Placed,
                )
            }
            Message::Placed(Err(e)) => {
                tracing::warn!("{e}");
                if let Some(o) = &self.outbox {
                    o.send(FromShell::Problem(e));
                }
                match self.window {
                    Some(id) => window::set_mode(id, window::Mode::Fullscreen),
                    None => Task::none(),
                }
            }
            Message::Placed(Ok(())) => Task::none(),
            Message::CloseRequested(_) => {
                self.hide(true);
                Task::none()
            }
            Message::Closed(id) => {
                if self.window == Some(id) {
                    self.window = None;
                    self.placed_on = None;
                    if std::mem::take(&mut self.reopening) {
                        return self.sync_window();
                    }
                    // Hidden: next time, open where the settings say.
                    self.chosen = None;
                    self.tell(FromShell::OnScreen(None));
                    if self.opts.preview.is_some() {
                        return iced::exit();
                    }
                    if self.want_visible {
                        // Closed by the window manager rather than by us.
                        self.hide(true);
                    }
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
                self.hide(true);
                Task::none()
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
                // When following the pointer, stay put unless our monitor went away.
                let moved = if hikari_display::follows_cursor(&setup.ui.monitor) {
                    self.placed_on.as_ref().is_some_and(|p| {
                        !setup
                            .screens
                            .iter()
                            .any(|s| (s.x, s.y, s.width_px, s.height_px) == (p.x, p.y, p.width_px, p.height_px))
                    })
                } else {
                    self.placed_on.as_ref() != self.chosen.as_ref().or(setup.screen.as_ref())
                };
                self.zone = clock::zone(&setup.clock);
                self.setup = Some(*setup);
                self.still.clear();
                self.orb_base.clear();
                self.refresh_clock();
                // Window managers ignore moves of fullscreen windows, so a
                // monitor change closes the window and opens it on the new one.
                if let Some(id) = self.window
                    && moved
                    && self.placed_on.is_some()
                {
                    self.reopening = true;
                    return window::close(id);
                }
                self.sync_window()
            }
            ToShell::Visible(v) => {
                self.want_visible = v;
                self.sync_window()
            }
            ToShell::Voice(v) => {
                self.voice = v;
                Task::none()
            }
            ToShell::Caption(c) => {
                self.caption = c;
                Task::none()
            }
            ToShell::MoveTo(screen) => {
                let here = self.placed_on.as_ref().is_some_and(|p| p.id == screen.id);
                self.chosen = Some(screen);
                match self.window {
                    // Window managers ignore moves of fullscreen windows: reopen there.
                    Some(id) if !here && self.placed_on.is_some() => {
                        self.reopening = true;
                        window::close(id)
                    }
                    Some(_) => {
                        // Still opening: place it on the chosen monitor instead.
                        if self.placed_on.is_none() {
                            self.current = self.chosen.clone();
                        }
                        Task::none()
                    }
                    None => self.sync_window(),
                }
            }
            ToShell::Transcript(lines) => {
                self.transcript = lines;
                Task::none()
            }
            ToShell::Live(live) => {
                self.live = live;
                Task::none()
            }
            ToShell::Quit => iced::exit(),
        }
    }

    fn tick(&mut self, dt: f32) -> Task<Message> {
        self.preview_frame();
        self.refresh_clock();
        let reduced = self.setup.as_ref().is_some_and(|s| s.ui.reduced_motion);
        self.motion.update(&self.voice, dt, reduced);
        // The bars show the microphone only: while Hikari speaks they rest.
        let heard = if self.voice.phase == VoicePhase::Listening { self.voice.level } else { 0.0 };
        self.meter.update(heard, dt);

        let target = if self.want_visible { 1.0 } else { 0.0 };
        let speed = match (reduced, self.want_visible) {
            (true, _) => 1.0 / 0.15,
            (false, true) => 1.0 / 1.1,
            (false, false) => 1.0 / 0.28,
        };
        self.reveal = if self.reveal < target {
            (self.reveal + dt * speed).min(target)
        } else {
            (self.reveal - dt * speed).max(target)
        };
        // The still layer only changes while the HUD opens or closes.
        let key = (self.reveal, self.setup.as_ref().map(|s| s.theme.id.clone()).unwrap_or_default());
        if self.still_key.as_ref() != Some(&key) {
            self.still.clear();
            self.orb_base.clear();
            self.still_key = Some(key);
        }
        if !self.orb_still() {
            self.orb_base.clear();
        }

        if let (Some(id), Some(p)) = (self.window, &self.opts.preview)
            && let Some((_, at)) = &p.screenshot
            && !self.screenshot_taken
            && self.started.elapsed().as_secs_f32() >= *at
        {
            self.screenshot_taken = true;
            return window::screenshot(id).map(Message::Screenshot);
        }

        if !self.want_visible
            && self.reveal <= 0.0
            && let Some(id) = self.window
        {
            return window::close(id);
        }
        Task::none()
    }

    /// The orb's base layer only changes while it is active or animating in.
    fn orb_still(&self) -> bool {
        self.reveal >= 1.0 && self.motion.settled(&self.voice)
    }

    /// Frames per second right now: fast while anything is moving, slow when only
    /// the idle micro-motion runs, slower still on battery or with reduced motion.
    fn frame_interval(&self) -> Option<Duration> {
        let setup = self.setup.as_ref()?;
        self.window?;
        let ui = &setup.ui;
        let transitioning = (self.reveal - if self.want_visible { 1.0 } else { 0.0 }).abs() > 1e-3;
        let demo_loop = self.opts.preview.as_ref().is_some_and(|p| p.voice.is_none());
        let busy = transitioning
            || !self.motion.settled(&self.voice)
            || self.meter.active()
            || self.live.is_some()
            || demo_loop;
        let fps = if busy {
            ui.active_fps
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

    pub fn view(&self, _id: window::Id) -> Element<'_, Message> {
        let Some(setup) = &self.setup else { return iced::widget::Space::new().into() };
        let model = Model {
            setup,
            screen: self.current.as_ref().or(setup.screen.as_ref()),
            clock: &self.clock,
            motion: &self.motion,
            voice: &self.voice,
            caption: self.caption.as_ref(),
            bars: self.meter.bars(),
            transcript: &self.transcript,
            live: self.live.as_ref(),
            reveal: self.reveal,
            time: self.started.elapsed().as_secs_f32(),
            link: self.link,
            orb_still: self.orb_still(),
        };
        canvas(CoreHud { model, still: &self.still, orb_base: &self.orb_base })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    pub fn style(&self, _theme: &iced::Theme) -> iced::theme::Style {
        let Some(setup) = &self.setup else {
            return iced::theme::Style { background_color: iced::Color::TRANSPARENT, text_color: iced::Color::WHITE };
        };
        let th = &setup.theme;
        let glass = setup.ui.opacity.unwrap_or(th.glass_opacity);
        let translucent = setup.session.compositing && self.opts.preview.is_none();
        let alpha = if translucent { glass * crate::anim::ease_out_cubic(self.reveal * 1.6) } else { 1.0 };
        iced::theme::Style {
            background_color: crate::hud::color(th.colors.background, alpha),
            text_color: crate::hud::color(th.colors.text, 1.0),
        }
    }

    pub fn title(&self, _id: window::Id) -> String {
        "Hikari".into()
    }
}

fn canvas<'a>(program: CoreHud<'a>) -> iced::widget::Canvas<CoreHud<'a>, Message> {
    canvas::Canvas::new(program)
}
