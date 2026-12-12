//! Talking to Hikari from the terminal: `say`, `speak`, `listen`, `hush`,
//! `commands`, `mics` and `voice`.

use crate::control::send;
use crate::style::{bold, dim, heading, warn};
use anyhow::{Result, bail};
use hikari_core::ipc::{Reply, Request};
use hikari_core::paths::Paths;
use std::path::PathBuf;

/// Handle typed text as if spoken after "Hikari".
pub async fn say(paths: &Paths, words: Vec<String>, quiet: bool) -> Result<()> {
    let text = words.join(" ");
    if text.trim().is_empty() {
        bail!("say what? For example: hikari say set a timer for 10 minutes");
    }
    match send(paths, Request::Say { text, speak: !quiet }).await? {
        Reply::Answer(a) => {
            if !a.say.is_empty() {
                println!("{}", a.say);
            }
            for line in &a.detail {
                println!("  {line}");
            }
            if a.question {
                println!("{}", dim("Answer with: hikari say yes (or no, skip, cancel)"));
            }
            if a.ok { Ok(()) } else { std::process::exit(1) }
        }
        Reply::Failed(f) => bail!(f),
        other => bail!("unexpected reply: {other:?}"),
    }
}

pub async fn simple(paths: &Paths, req: Request) -> Result<()> {
    match send(paths, req).await? {
        Reply::Done(msg) => {
            println!("{msg}");
            Ok(())
        }
        Reply::Failed(f) => bail!(f),
        other => bail!("unexpected reply: {other:?}"),
    }
}

/// List commands, grouped by category.
pub async fn commands(paths: &Paths, query: Option<String>, all_examples: bool) -> Result<()> {
    let list = match send(paths, Request::Commands { query: query.clone() }).await? {
        Reply::Commands(l) => l,
        Reply::Failed(f) => bail!(f),
        other => bail!("unexpected reply: {other:?}"),
    };
    if list.is_empty() {
        println!("No commands match {:?}.", query.unwrap_or_default());
        return Ok(());
    }
    let mut category = String::new();
    for c in &list {
        if c.category != category {
            category = c.category.clone();
            println!("{}", heading(&category.to_uppercase()));
        }
        let confirm = if c.confirm { warn(" (asks first)") } else { String::new() };
        println!("  {:<20} {}{confirm}", bold(&c.id), c.summary);
        let shown = if all_examples { c.examples.len() } else { 2 };
        for e in c.examples.iter().take(shown) {
            println!("  {:<20} {}", "", dim(&format!("“{e}”")));
        }
    }
    println!(
        "\n{} commands. Add your own in {}",
        list.len(),
        dim(&paths.config.join("commands").display().to_string())
    );
    Ok(())
}

/// List microphones usable as `voice.microphone`.
pub fn mics() -> Result<()> {
    if let Ok(out) = std::process::Command::new("pactl").args(["list", "short", "sources"]).output()
        && out.status.success()
    {
        let default = std::process::Command::new("pactl")
            .arg("get-default-source")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        println!("{}", heading("MICROPHONES (PulseAudio/PipeWire)"));
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let name = line.split('\t').nth(1).unwrap_or("").trim();
            // Monitors record what the speakers play, not a microphone.
            if name.is_empty() || name.ends_with(".monitor") {
                continue;
            }
            let mark = if name == default { " (default)" } else { "" };
            println!("  {name}{}", dim(mark));
        }
        println!(
            "{}",
            dim("Set one with microphone = \"NAME\" under [voice] in hikari.toml; \"auto\" follows the default.")
        );
        return Ok(());
    }
    if let Ok(out) = std::process::Command::new("arecord").arg("-L").output()
        && out.status.success()
    {
        println!("{}", heading("MICROPHONES (ALSA)"));
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if !line.starts_with(' ') && !line.is_empty() && line != "null" {
                println!("  {line}");
            }
        }
        return Ok(());
    }
    bail!("could not list microphones: neither pactl nor arecord is available")
}

fn worker_program() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("hikari-voice");
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from("hikari-voice")
}

/// Run `hikari-voice` with `args` (check, transcribe, speak).
pub fn voice(args: Vec<String>) -> Result<()> {
    let program = worker_program();
    let status = std::process::Command::new(&program)
        .args(args)
        .status()
        .map_err(|e| anyhow::anyhow!("could not run {}: {e}", program.display()))?;
    std::process::exit(status.code().unwrap_or(1));
}
