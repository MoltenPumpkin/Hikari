//! `hikari-shell`: Hikari's UI process. `hikarid` starts it; run it by hand
//! with `--preview` to see the HUD without the daemon.

use clap::Parser;
use hikari_core::config::Config;
use hikari_core::ipc::{Caption, CaptionKind, ClockFacts, SessionFacts, ShellSetup, Speaker, VoicePhase, VoiceState};
use hikari_core::paths::Paths;
use hikari_core::profile::SystemProfile;
use hikari_core::theme::Themes;
use hikari_ui::app::{App, Options, Preview};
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

fn preview_setup(paths: &Paths, theme: Option<&str>) -> ShellSetup {
    let config = Config::load(&paths.config_file()).config;
    let themes = Themes::load(&paths.themes());
    let profile: SystemProfile =
        std::fs::read_to_string(paths.profile_cache()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
    let theme = themes.get_or_default(theme.unwrap_or(&config.ui.theme)).clone();
    ShellSetup {
        theme,
        screen: None,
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
        ui: config.ui,
    }
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let paths = Paths::from_process_env();
    let _log = hikari_core::logging::init("hikari-shell", &paths.logs(), &args.log);

    let opts = if args.preview {
        let speaker = if args.claude { Speaker::Claude } else { Speaker::Hikari };
        let kind = if args.state == Some(VoicePhase::Speaking) { CaptionKind::Said } else { CaptionKind::Heard };
        Options {
            socket: None,
            preview: Some(Preview {
                setup: preview_setup(&paths, args.theme.as_deref()),
                size: iced::Size::new(args.size.0, args.size.1),
                voice: args.state.map(|phase| VoiceState { phase, speaker, level: 0.0 }),
                caption: args.caption.map(|text| Caption { text, kind, speaker }),
                screenshot: args.screenshot.map(|p| (p, args.after)),
                transcript: if args.conversation { hikari_core::demo::sample_transcript() } else { Vec::new() },
                live: args.conversation.then(hikari_core::demo::sample_live),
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
