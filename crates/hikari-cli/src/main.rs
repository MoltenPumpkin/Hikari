//! `hikari`: the command-line entry point.

mod boot;
mod control;
mod doctor;
mod install;
mod monitors;
mod spotify;
mod style;
mod talk;

use anyhow::Result;
use clap::{Parser, Subcommand};
use hikari_core::ipc::{Request, VoicePhase};
use hikari_core::paths::Paths;
use hikari_detect::host::Host;

#[derive(Parser)]
#[command(name = "hikari", version, about = "Hikari, a personal desktop assistant")]
struct Cli {
    /// Log detail: error, warn, info, debug or trace (or set RUST_LOG).
    #[arg(long, global = true, default_value = "warn")]
    log: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Detect hardware and environment, and list missing dependencies.
    Doctor(doctor::DoctorArgs),
    /// Print the detected system profile.
    Profile {
        /// Print JSON instead of TOML.
        #[arg(long)]
        json: bool,
        /// Print the cached profile from the last run instead of detecting again.
        #[arg(long)]
        cached: bool,
        /// Skip network lookups (the IP-geolocation fallback).
        #[arg(long)]
        offline: bool,
    },
    /// Start Hikari in the background.
    Start {
        /// Show the HUD at start.
        #[arg(long, conflicts_with = "hidden")]
        visible: bool,
        /// Keep the HUD hidden at start.
        #[arg(long)]
        hidden: bool,
        /// Never use the network during detection.
        #[arg(long)]
        offline: bool,
    },
    /// Stop Hikari.
    Stop,
    /// Show whether Hikari is running and what it is doing.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Show the HUD (starting Hikari if needed).
    Show,
    /// Hide the HUD.
    Hide,
    /// Show or hide the HUD. Bind this to a key, e.g. Super+H.
    Toggle,
    /// Move the HUD to another monitor: next (the default), left, right,
    /// here (under the mouse), laptop, external, or a number counting from the left.
    Move {
        #[arg(default_value = "next")]
        to: hikari_core::ipc::MoveTarget,
    },
    /// Monitors and the dashboards on them: list, identify, assign, clear,
    /// remove, profile, save, name.
    Monitors {
        #[command(subcommand)]
        command: Option<monitors::MonitorsCommand>,
    },
    /// List the dashboards; `show NAME` puts one in the HUD's place, `back`
    /// returns to the HUD, `--widgets` lists what dashboard files can use.
    Dashboards {
        #[command(subcommand)]
        command: Option<monitors::DashboardsCommand>,
        /// List the widgets a dashboard file can use.
        #[arg(long)]
        widgets: bool,
    },
    /// The boot sequence: whether and when it plays (the default), --preview
    /// to play it now, --validate to check boot.toml, --skip, --example NAME,
    /// --variables.
    Boot(boot::BootArgs),
    /// Spotify: sign in once (login), sign out (logout), or show the account
    /// and devices (status, the default).
    Spotify {
        #[command(subcommand)]
        command: Option<spotify::SpotifyCommand>,
    },
    /// Tell Hikari something, as if said after "Hikari": `hikari say what time is it`.
    Say {
        /// The words.
        #[arg(required = true, trailing_var_arg = true)]
        words: Vec<String>,
        /// Show the answer without speaking it.
        #[arg(long, short)]
        quiet: bool,
    },
    /// Say something aloud in Hikari's voice.
    Speak {
        #[arg(required = true, trailing_var_arg = true)]
        words: Vec<String>,
    },
    /// Listen for a request now, without the wake word. Bind this to a key.
    Listen,
    /// Stop talking and silence any alarm.
    Hush,
    /// List the commands Hikari understands.
    Commands {
        /// Only commands matching this word.
        query: Option<String>,
        /// Show every example phrase.
        #[arg(long)]
        all: bool,
    },
    /// List microphones.
    Mics,
    /// Try the speech engine: `hikari voice --check`, `--mic [SECONDS]`, `--transcribe FILE.wav`, `--speak TEXT`.
    #[command(disable_help_flag = true)]
    Voice {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Set the orb's state by hand (for testing themes).
    Orb {
        /// idle, listening, thinking or speaking.
        state: VoicePhase,
        /// Show it as Claude's (violet).
        #[arg(long)]
        claude: bool,
        /// Audio level, 0 to 1.
        #[arg(long, default_value_t = 0.5)]
        level: f32,
    },
    /// Show text under the orb, or clear it.
    Caption {
        /// The text; leave out to clear.
        text: Option<String>,
        /// Show it as something you said (quoted) rather than something Hikari says.
        #[arg(long)]
        heard: bool,
        /// Show it as Claude's.
        #[arg(long)]
        claude: bool,
    },
    /// Play a 20-second demo of every orb state.
    Demo,
    /// List themes, or switch to one.
    Theme {
        /// The theme to switch to; leave out to list them.
        id: Option<String>,
        /// Only until Hikari restarts (do not save to hikari.toml).
        #[arg(long)]
        session: bool,
    },
    /// Re-read hikari.toml and the theme files now.
    Reload,
    /// Copy hikari, hikarid, hikari-shell and hikari-voice into ~/.local/bin and put them on your PATH.
    Install {
        /// Install for every user in /usr/local/bin (run with sudo).
        #[arg(long)]
        system: bool,
        /// Install into this folder instead.
        #[arg(long, value_name = "DIR")]
        prefix: Option<std::path::PathBuf>,
    },
    /// Remove the installed programs and the PATH lines (keeps settings and logs).
    Uninstall {
        /// Remove from /usr/local/bin (run with sudo).
        #[arg(long)]
        system: bool,
        /// Remove from this folder instead.
        #[arg(long, value_name = "DIR")]
        prefix: Option<std::path::PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&cli.log));
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(async {
        let host = Host::live();
        let paths = Paths::from_process_env();
        match cli.command {
            Command::Doctor(args) => {
                let code = doctor::run(&host, &paths, args).await?;
                std::process::exit(code);
            }
            Command::Start { visible, hidden, offline } => {
                let v = if visible {
                    Some(true)
                } else if hidden {
                    Some(false)
                } else {
                    None
                };
                control::start(&paths, v, offline, false).await
            }
            Command::Stop => control::stop(&paths).await,
            Command::Status { json } => control::status(&paths, json).await,
            Command::Show => control::visibility(&paths, Request::Show).await,
            Command::Hide => control::visibility(&paths, Request::Hide).await,
            Command::Toggle => control::visibility(&paths, Request::Toggle).await,
            Command::Move { to } => control::simple(&paths, Request::MoveHud(to)).await,
            Command::Monitors { command } => monitors::run(&paths, command).await,
            Command::Boot(args) => boot::run(&paths, args).await,
            Command::Spotify { command } => spotify::run(&paths, command).await,
            Command::Dashboards { command, widgets } => monitors::dashboards(&paths, command, widgets).await,
            Command::Orb { state, claude, level } => control::orb(&paths, state, claude, level).await,
            Command::Caption { text, heard, claude } => control::caption(&paths, text, heard, claude).await,
            Command::Demo => control::simple(&paths, Request::Demo).await,
            Command::Say { words, quiet } => talk::say(&paths, words, quiet).await,
            Command::Speak { words } => talk::simple(&paths, Request::Speak { text: words.join(" ") }).await,
            Command::Listen => talk::simple(&paths, Request::Listen).await,
            Command::Hush => talk::simple(&paths, Request::Hush).await,
            Command::Commands { query, all } => talk::commands(&paths, query, all).await,
            Command::Mics => talk::mics(),
            Command::Voice { args } => talk::voice(if args.is_empty() { vec!["--check".into()] } else { args }),
            Command::Theme { id, session } => control::theme(&paths, id, session).await,
            Command::Reload => control::simple(&paths, Request::Reload).await,
            Command::Install { system, prefix } => install::install(&paths, system, prefix).await,
            Command::Uninstall { system, prefix } => install::uninstall(&paths, system, prefix).await,
            Command::Profile { json, cached, offline } => {
                let profile = if cached {
                    hikari_detect::load_cache(&paths)
                        .ok_or_else(|| anyhow::anyhow!("no cached profile yet; run `hikari doctor` first"))?
                } else {
                    let opts = hikari_detect::Options { network: !offline, ..Default::default() };
                    let d = hikari_detect::detect(&host, &paths, &opts).await;
                    if let Err(e) = hikari_detect::save_cache(&paths, &d.profile) {
                        tracing::warn!("could not write the profile cache: {e}");
                    }
                    d.profile
                };
                if json {
                    println!("{}", serde_json::to_string_pretty(&profile)?);
                } else {
                    print!("{}", toml::to_string_pretty(&profile)?);
                }
                Ok(())
            }
        }
    })
}
