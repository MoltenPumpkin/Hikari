//! `hikari echo-cancel`: turn the sound server's echo canceller on or off
//! for Hikari's microphone, or show what it's doing.

use crate::control::{running, send};
use crate::style::{dim, ok, warn};
use anyhow::{Result, bail};
use clap::ValueEnum;
use hikari_core::config;
use hikari_core::ipc::{Reply, Request};
use hikari_core::paths::Paths;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum EchoArg {
    On,
    Off,
    Status,
}

/// The sink name hikarid gives the echo canceller.
const EC_SINK: &str = "hikari_ec_sink";

pub async fn run(paths: &Paths, arg: EchoArg) -> Result<()> {
    let file = paths.config_file();
    let wanted = config::Config::load(&file).config.voice.echo_cancel;
    let live = running(paths).await;
    match arg {
        EchoArg::Status => {
            println!("echo cancellation: {}", if wanted { "on in hikari.toml" } else { "off in hikari.toml" });
            if live {
                println!("music: {}", music_line(paths).await.unwrap_or_else(|| dim("unknown")));
            } else {
                println!("{}", dim("Hikari isn't running; it sets this up when it starts."));
            }
            if !has_pactl() {
                println!("{} pactl was not found; echo cancellation needs PipeWire or PulseAudio.", warn("!"));
            }
            Ok(())
        }
        EchoArg::On => {
            if !has_pactl() {
                bail!("pactl was not found; echo cancellation needs PipeWire (pipewire-pulse) or PulseAudio");
            }
            if !wanted {
                config::set_value(&file, "voice.echo_cancel", true)?;
            }
            println!("{} echo cancellation on (saved to hikari.toml)", ok("●"));
            if live {
                // hikarid reloads the file, then restarts the speech worker on the cleaned microphone.
                match wait_for(paths, |m| m.contains("echo cancellation on"), Duration::from_secs(10)).await {
                    Some(m) => println!("music: {m}"),
                    None => println!(
                        "{} Hikari hasn't turned it on yet; see `hikari status` (the voice needs to be on).",
                        warn("!")
                    ),
                }
            } else {
                println!("{}", dim("It takes effect when Hikari starts."));
            }
            println!(
                "{}",
                dim("Your default output is now \"Hikari echo cancel\", which plays through your speakers unchanged.")
            );
            Ok(())
        }
        EchoArg::Off => {
            if wanted {
                config::set_value(&file, "voice.echo_cancel", false)?;
            }
            println!("echo cancellation off (saved to hikari.toml)");
            if live {
                let _ = wait_for(paths, |m| !m.contains("echo cancellation on"), Duration::from_secs(10)).await;
            } else {
                // Left over from a Hikari that didn't stop cleanly.
                unload_leftover();
            }
            Ok(())
        }
    }
}

async fn music_line(paths: &Paths) -> Option<String> {
    match send(paths, Request::Status).await {
        Ok(Reply::Status(s)) if !s.music.is_empty() => Some(s.music),
        _ => None,
    }
}

async fn wait_for(paths: &Paths, done: impl Fn(&str) -> bool, within: Duration) -> Option<String> {
    let start = Instant::now();
    while start.elapsed() < within {
        if let Some(m) = music_line(paths).await
            && done(&m)
        {
            return Some(m);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    None
}

fn has_pactl() -> bool {
    Command::new("pactl").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// Unload echo cancellers hikarid loaded, found by their sink name.
fn unload_leftover() {
    let Ok(out) = Command::new("pactl").args(["list", "modules", "short"]).output() else { return };
    for index in leftover_modules(&String::from_utf8_lossy(&out.stdout)) {
        let _ = Command::new("pactl").args(["unload-module", &index]).status();
    }
}

fn leftover_modules(list: &str) -> Vec<String> {
    list.lines()
        .filter(|l| l.contains("module-echo-cancel") && l.contains(&format!("sink_name={EC_SINK}")))
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_its_own_echo_canceller() {
        let list = "21\tmodule-echo-cancel\tsource_name=hikari_ec_source sink_name=hikari_ec_sink aec_method=webrtc\n\
                    22\tmodule-echo-cancel\tsource_name=mine sink_name=mine\n\
                    23\tmodule-loopback\t\n";
        assert_eq!(leftover_modules(list), vec!["21"]);
    }
}
