//! `hikari`: the command-line entry point.

mod doctor;
mod style;

use anyhow::Result;
use clap::{Parser, Subcommand};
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
