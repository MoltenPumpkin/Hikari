//! `hikarid`: run Hikari's background service in the foreground.
//! Use `hikari start` to start it in the background.

use clap::Parser;
use hikari_core::paths::Paths;
use hikari_daemon::{InstanceLock, Options};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "hikarid", version, about = "Hikari's background service")]
struct Args {
    /// Do not start the UI (for headless machines and debugging).
    #[arg(long)]
    no_shell: bool,
    /// The UI program to run instead of the hikari-shell found next to hikarid.
    #[arg(long, value_name = "PATH")]
    shell: Option<PathBuf>,
    /// Show the HUD at start, whatever ui.show_on_start says.
    #[arg(long, conflicts_with = "hidden")]
    visible: bool,
    /// Keep the HUD hidden at start.
    #[arg(long)]
    hidden: bool,
    /// Do not start the speech worker (typed commands only).
    #[arg(long)]
    no_voice: bool,
    /// Never use the network during detection.
    #[arg(long)]
    offline: bool,
    /// Log detail: error, warn, info, debug or trace (or set RUST_LOG).
    #[arg(long, default_value = "info")]
    log: String,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let paths = Paths::from_process_env();
    let _log = hikari_core::logging::init("hikarid", &paths.logs(), &args.log);

    let Some(_lock) = InstanceLock::acquire(&paths)? else {
        eprintln!("hikarid is already running");
        std::process::exit(3);
    };
    let opts = Options {
        paths,
        shell: !args.no_shell,
        shell_program: args.shell,
        visible: if args.visible {
            Some(true)
        } else if args.hidden {
            Some(false)
        } else {
            None
        },
        detect: true,
        network: !args.offline,
        voice: !args.no_voice,
        voice_program: None,
        schedule: true,
    };
    tracing::info!("hikarid {} starting", env!("CARGO_PKG_VERSION"));
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    runtime.block_on(hikari_daemon::run(opts, None))
}
