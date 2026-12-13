//! `hikari-shell`: Hikari's UI process. `hikarid` starts it; run it by hand
//! with `--preview` to see the HUD without the daemon.

use clap::Parser;
use hikari_core::config::Config;
use hikari_core::dashboard::Dashboards;
use hikari_core::ipc::{
    Caption, CaptionKind, ClockFacts, IdentifyCard, MusicGuard, Place, Screen, SessionFacts, ShellSetup, Speaker,
    Surface, Toast, VoicePhase, VoiceState,
};
use hikari_core::paths::Paths;
use hikari_core::profile::SystemProfile;
use hikari_core::theme::Themes;
use hikari_ui::app::{App, Options, Preview, PreviewOverlay};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "hikari-shell", version, about = "Hikari's HUD (normally started by hikarid)")]
struct Args {
    /// The daemon socket (default: the standard location).
    #[arg(long, value_name = "PATH")]
    socket: Option<PathBuf>,
    /// Show the HUD in a normal window without the daemon, looping the orb demo.
    #[arg(long)]
    preview: bool,
    /// Preview: theme id.
    #[arg(long, requires = "preview")]
    theme: Option<String>,
    /// Preview: window size, e.g. 1920x1080.
    #[arg(long, requires = "preview", default_value = "1600x900", value_parser = parse_size)]
    size: (f32, f32),
    /// Preview: hold one orb state instead of looping the demo.
    #[arg(long, requires = "preview")]
    state: Option<VoicePhase>,
    /// Preview: show the state as Claude's.
    #[arg(long, requires = "state")]
    claude: bool,
    /// Preview: a caption under the orb.
    #[arg(long, requires = "preview")]
    caption: Option<String>,
    /// Preview: fill the transcript and suggestions with a sample conversation.
    #[arg(long, requires = "preview")]
    conversation: bool,
    /// Preview: the dashboard to show (see `hikari dashboards`).
    #[arg(long, requires = "preview", default_value = "main-hud")]
    dashboard: String,
    /// Preview: show this dashboard in the HUD's place, as "show the …" does.
    #[arg(long, requires = "preview")]
    focus: Option<String>,
    /// Preview: show an identify card or a toast instead.
    #[arg(long, requires = "preview", value_parser = ["identify", "toast"])]
    overlay: Option<String>,
    /// Preview: a sample song in the now-playing panel, on the speakers
    /// (wake-word), or with Hikari listening (listening).
    #[arg(long, requires = "preview", value_parser = ["wake-word", "listening", "off"])]
    music: Option<String>,
    /// Preview: play a boot sequence, looping: a built-in one by name
    /// (default, minimal, diagnostics, morning) or a file.
    #[arg(long, requires = "preview", value_name = "NAME|FILE")]
    boot: Option<String>,
    /// Preview: show the boot sequence as a monitor without the voice sees it.
    #[arg(long, requires = "boot")]
    boot_other: bool,
    /// Preview: save a PNG of the window, then exit.
    #[arg(long, requires = "preview", value_name = "FILE")]
    screenshot: Option<PathBuf>,
    /// Preview: seconds to wait before the screenshot.
    #[arg(long, default_value_t = 2.0)]
    after: f32,
    /// Log detail: error, warn, info, debug or trace (or set RUST_LOG).
    #[arg(long, default_value = "info")]
    log: String,
}

fn parse_size(s: &str) -> Result<(f32, f32), String> {
    let (w, h) = s.split_once(['x', 'X', '×']).ok_or("use WIDTHxHEIGHT")?;
    Ok((w.trim().parse().map_err(|_| "bad width")?, h.trim().parse().map_err(|_| "bad height")?))
}

fn preview_setup(paths: &Paths, theme: Option<&str>, dashboard: &str, size: (f32, f32)) -> anyhow::Result<ShellSetup> {
    let config = Config::load(&paths.config_file()).config;
    let themes = Themes::load(&paths.themes());
    let profile: SystemProfile =
        std::fs::read_to_string(paths.profile_cache()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
    let theme = themes.get_or_default(theme.unwrap_or(&config.ui.theme)).clone();
    let dashboards = Dashboards::load(&paths.dashboards());
    let dashboard = dashboards.find(dashboard).cloned().ok_or_else(|| {
        let ids: Vec<&str> = dashboards.all().map(|d| d.id.as_str()).collect();
        anyhow::anyhow!("no dashboard called `{dashboard}`; there are {}", ids.join(", "))
    })?;
    // The monitor it would be on: the primary one from the last detection, at the preview's size.
    let mut screen = profile
        .monitors
        .iter()
        .filter(|m| m.enabled)
        .max_by_key(|m| m.primary)
        .map(hikari_display::screen)
        .unwrap_or_else(|| Screen {
            id: "preview".into(),
            connector: "PREVIEW".into(),
            label: "Preview".into(),
            internal: false,
            primary: true,
            x: 0,
            y: 0,
            width_px: 0,
            height_px: 0,
            scale: 1.0,
            refresh_mhz: 60_000,
        });
    (screen.width_px, screen.height_px) = (size.0 as u32, size.1 as u32);
    let surface = Surface {
        key: Surface::key_for(&screen.id, &dashboard.id),
        theme: themes.get(&dashboard.theme).cloned(),
        screen,
        dashboard,
        voice: true,
    };
    Ok(ShellSetup {
        theme,
        surfaces: vec![surface],
        screens: Vec::new(),
        session: SessionFacts {
            display_server: profile.session.display_server.to_string(),
            desktop: profile.session.desktop.clone(),
            compositing: false,
            text_scale: 1.0,
        },
        clock: ClockFacts {
            clock_24h: profile.locale.clock_24h,
            timezone: profile.locale.timezone.clone(),
            language: profile.locale.language.clone(),
        },
        user_name: profile.user.display_name.clone(),
        on_battery: false,
        machine: hikari_core::ipc::Machine::from_profile(&profile),
        place: hikari_core::ipc::Place::from_profile(&profile),
        ui: config.ui,
    })
}

fn sample_overlay(kind: &str, setup: &ShellSetup) -> PreviewOverlay {
    let screen = setup.surfaces[0].screen.clone();
    match kind {
        "identify" => PreviewOverlay::Identify(IdentifyCard {
            number: 2,
            aliases: vec!["2".into(), "right".into(), "external".into(), "primary".into()],
            dashboards: vec![setup.surfaces[0].dashboard.name.clone()],
            seconds: 6.0,
            screen,
        }),
        _ => PreviewOverlay::Toast(Toast {
            title: "New monitor: Samsung TV".into(),
            body: "This is monitor 3, the Samsung TV. Say \"put the minimal clock on monitor 3\", or \"identify monitors\".".into(),
            screen: None,
            seconds: 10.0,
            warning: false,
        }),
    }
}

/// A boot sequence laid out for a preview, and the monitor to show it as.
fn preview_boot(which: &str, setup: &ShellSetup, other: bool) -> anyhow::Result<(hikari_ui::boot::Timeline, String)> {
    let path = std::path::Path::new(which);
    let (text, file) = match hikari_boot::example(which) {
        Some(t) if !path.is_file() => (t.to_string(), format!("{which}.toml")),
        _ => (std::fs::read_to_string(path)?, path.display().to_string()),
    };
    let widgets: Vec<&str> = hikari_core::widgets::CATALOG.iter().map(|w| w.name).collect();
    let dir = path.parent().map_or_else(|| PathBuf::from("."), std::path::Path::to_path_buf);
    let checked = hikari_boot::check(&text, &hikari_boot::Context { file, dir, widgets: &widgets });
    for p in &checked.problems {
        eprintln!("{p}");
    }
    let ok = checked.ok();
    let seq = checked.sequence.filter(|_| ok).ok_or_else(|| anyhow::anyhow!("the sequence has errors"))?;
    let mut vars = hikari_boot::Vars::examples();
    let name = setup.user_name.split_whitespace().next().unwrap_or("").to_string();
    if !name.is_empty() {
        vars.set("name", hikari_boot::Value::Text(name));
    }
    let screens = vec!["voice".to_string(), "other".to_string()];
    let timeline = hikari_ui::boot::Timeline::new(&seq, &vars, screens, "voice".into());
    Ok((timeline, if other { "other" } else { "voice" }.into()))
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let paths = Paths::from_process_env();
    let _log = hikari_core::logging::init("hikari-shell", &paths.logs(), &args.log);

    let opts = if args.preview {
        let speaker = if args.claude { Speaker::Claude } else { Speaker::Hikari };
        let kind = if args.state == Some(VoicePhase::Speaking) { CaptionKind::Said } else { CaptionKind::Heard };
        let mut setup = preview_setup(&paths, args.theme.as_deref(), &args.dashboard, args.size)?;
        // A place for the sky widgets when detection found none.
        setup.place.get_or_insert_with(|| Place { lat: 51.48, lon: 0.0, name: "Greenwich".into() });
        let focus = match &args.focus {
            Some(name) => Some(
                Dashboards::load(&paths.dashboards())
                    .find(name)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("no dashboard called `{name}`"))?,
            ),
            None => None,
        };
        let boot = match &args.boot {
            Some(which) => Some(preview_boot(which, &setup, args.boot_other)?),
            None => None,
        };
        let now_ms =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        Options {
            socket: None,
            preview: Some(Preview {
                overlay: args.overlay.as_deref().map(|k| sample_overlay(k, &setup)),
                setup,
                size: iced::Size::new(args.size.0, args.size.1),
                voice: args.state.map(|phase| VoiceState { phase, speaker, level: 0.0 }),
                caption: args.caption.map(|text| Caption { text, kind, speaker }),
                screenshot: args.screenshot.map(|p| (p, args.after)),
                transcript: if args.conversation { hikari_core::demo::sample_transcript() } else { Vec::new() },
                live: args.conversation.then(hikari_core::demo::sample_live),
                media: args.music.as_deref().map(|g| {
                    let mut m = hikari_core::demo::sample_media(match g {
                        "wake-word" | "listening" => MusicGuard::WakeWordOnly,
                        _ => MusicGuard::Off,
                    });
                    m.ducked = g == "listening";
                    m
                }),
                today: Some(hikari_core::demo::sample_today(now_ms)),
                focus,
                boot,
            }),
        }
    } else {
        Options { socket: Some(args.socket.unwrap_or_else(|| paths.socket())), preview: None }
    };

    let mut daemon = iced::daemon(move || App::boot(opts.clone()), App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .style(App::style)
        .antialiasing(true);
    for (_, _, bytes) in hikari_ui::fonts::BUNDLED {
        daemon = daemon.font(*bytes);
    }
    daemon.run()?;
    Ok(())
}
