//! Commands that talk to the running daemon: start, stop, status, show/hide,
//! the orb and caption test controls, the demo, themes and reload.

use crate::style::{bad, dim, heading, label, ok, warn};
use anyhow::{Context, Result, anyhow, bail};
use hikari_core::config;
use hikari_core::ipc::{
    self, Caption, CaptionKind, Reply, Request, ShellStatus, Speaker, Status, VoicePhase, VoiceState,
};
use hikari_core::paths::Paths;
use hikari_core::theme::Themes;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

/// Whether a daemon answers on the socket.
pub async fn running(paths: &Paths) -> bool {
    ipc::request(&paths.socket(), &Request::Status).await.is_ok()
}

/// Send a request; a missing daemon becomes a clear error.
pub async fn send(paths: &Paths, req: Request) -> Result<Reply> {
    ipc::request(&paths.socket(), &req).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
            anyhow!("Hikari is not running. Start it with `hikari start`.")
        }
        _ => anyhow!("could not talk to Hikari: {e}"),
    })
}

/// Print a reply; failures become errors (non-zero exit).
fn finish(reply: Reply) -> Result<()> {
    match reply {
        Reply::Done(msg) => {
            println!("{msg}");
            Ok(())
        }
        Reply::Failed(msg) => bail!(msg),
        other => {
            println!("{other:?}");
            Ok(())
        }
    }
}

fn daemon_program() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("hikarid");
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from("hikarid")
}

/// Start `hikarid` in the background and wait until it answers.
pub async fn start(paths: &Paths, visible: Option<bool>, offline: bool, quiet: bool) -> Result<()> {
    if running(paths).await {
        if !quiet {
            println!("Hikari is already running.");
        }
        return Ok(());
    }
    let program = daemon_program();
    let mut cmd = std::process::Command::new(&program);
    match visible {
        Some(true) => {
            cmd.arg("--visible");
        }
        Some(false) => {
            cmd.arg("--hidden");
        }
        None => {}
    }
    if offline {
        cmd.arg("--offline");
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Detach from this terminal's session so closing it does not stop Hikari.
    use std::os::unix::process::CommandExt;
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().with_context(|| format!("could not run {}", program.display()))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if running(paths).await {
            if !quiet {
                println!("Hikari started (pid {}). Logs: {}", child.id(), paths.logs().display());
            }
            return Ok(());
        }
        // Exit code 3 means another hikarid holds the lock (perhaps one still
        // shutting down); keep waiting for whichever answers.
        if let Some(status) = child.try_wait()?
            && status.code() != Some(3)
        {
            bail!("hikarid exited at start ({status}); see the logs in {}", paths.logs().display());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    bail!("hikarid did not answer within 15 s; see the logs in {}", paths.logs().display())
}

pub async fn stop(paths: &Paths) -> Result<()> {
    let pid = match ipc::request(&paths.socket(), &Request::Status).await {
        Ok(Reply::Status(s)) => s.pid,
        _ => {
            println!("Hikari is not running.");
            return Ok(());
        }
    };
    send(paths, Request::Shutdown).await?;
    // Wait for the process itself, which outlives its socket while the UI exits.
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
            println!("Hikari stopped.");
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    bail!("Hikari did not stop within 8 s")
}

/// show / hide / toggle. Showing starts the daemon if needed.
pub async fn visibility(paths: &Paths, req: Request) -> Result<()> {
    if !running(paths).await {
        if req == Request::Hide {
            println!("Hikari is not running.");
            return Ok(());
        }
        return start(paths, Some(true), false, true).await.map(|_| println!("HUD shown"));
    }
    finish(send(paths, req).await?)
}

pub async fn status(paths: &Paths, json: bool) -> Result<()> {
    let reply = send(paths, Request::Status).await?;
    let Reply::Status(s) = reply else { bail!("unexpected reply: {reply:?}") };
    if json {
        println!("{}", serde_json::to_string_pretty(&*s)?);
        return Ok(());
    }
    print!("{}", render_status(&s, paths));
    Ok(())
}

pub fn render_status(s: &Status, paths: &Paths) -> String {
    let mut out = String::new();
    let row = |out: &mut String, k: &str, v: String| out.push_str(&format!("  {:<12}  {v}\n", label(k)));
    out.push_str(&format!("{}\n", heading(&format!("HIKARI {}", s.version))));
    row(
        &mut out,
        "Daemon",
        format!("{} {}", ok("running"), dim(&format!("pid {}, up {}", s.pid, uptime(s.uptime_secs)))),
    );
    let ui = match &s.shell {
        ShellStatus::Running { pid } => format!("{} {}", ok("running"), dim(&format!("pid {pid}"))),
        ShellStatus::Starting => warn("starting"),
        ShellStatus::Restarting { attempt } => warn(&format!("restarting after a crash (attempt {attempt})")),
        ShellStatus::Off(why) => format!("{} {}", dim("off:"), why),
        ShellStatus::Failed(why) => format!("{} {}", bad("failed:"), why),
    };
    row(&mut out, "UI", ui);
    row(&mut out, "HUD", if s.hud_visible { "visible".into() } else { "hidden".into() });
    row(&mut out, "Screen", s.screen.clone().unwrap_or_else(|| dim("chosen by the window system")));
    row(&mut out, "Theme", s.theme.clone());
    let speaker = if s.voice.speaker == Speaker::Claude { " (Claude)" } else { "" };
    row(&mut out, "Orb", format!("{}{speaker}", s.voice.phase.as_str()));
    row(&mut out, "Voice", s.voice_engine.clone());
    row(&mut out, "Commands", format!("{} loaded", s.commands));
    row(&mut out, "Settings", dim(&paths.config_file().display().to_string()));
    row(&mut out, "Logs", dim(&paths.logs().display().to_string()));
    if !s.warnings.is_empty() {
        out.push_str(&format!("{}\n", heading("WARNINGS")));
        for w in &s.warnings {
            out.push_str(&format!("  {} {w}\n", warn("!")));
        }
    }
    out
}

fn uptime(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

pub async fn orb(paths: &Paths, phase: VoicePhase, claude: bool, level: f32) -> Result<()> {
    let speaker = if claude { Speaker::Claude } else { Speaker::Hikari };
    finish(send(paths, Request::Voice(VoiceState { phase, speaker, level })).await?)
}

pub async fn caption(paths: &Paths, text: Option<String>, heard: bool, claude: bool) -> Result<()> {
    let caption = text.map(|text| Caption {
        text,
        kind: if heard { CaptionKind::Heard } else { CaptionKind::Said },
        speaker: if claude { Speaker::Claude } else { Speaker::Hikari },
    });
    finish(send(paths, Request::Caption(caption)).await?)
}

pub async fn simple(paths: &Paths, req: Request) -> Result<()> {
    finish(send(paths, req).await?)
}

/// List themes, or switch. Works without the daemon by editing hikari.toml.
pub async fn theme(paths: &Paths, id: Option<String>, session_only: bool) -> Result<()> {
    let live = running(paths).await;
    match id {
        None => {
            let (current, themes) = if live {
                match send(paths, Request::ListThemes).await? {
                    Reply::Themes { current, themes } => (current, themes),
                    other => bail!("unexpected reply: {other:?}"),
                }
            } else {
                let themes = Themes::load(&paths.themes());
                let current = config::Config::load(&paths.config_file()).config.ui.theme;
                let list = themes
                    .iter()
                    .map(|t| ipc::ThemeSummary {
                        id: t.id.clone(),
                        name: t.name.clone(),
                        description: t.description.clone(),
                    })
                    .collect();
                (current, list)
            };
            for t in themes {
                let mark = if t.id == current { ok("●") } else { " ".into() };
                println!("{mark} {:<16} {} {}", t.id, t.name, dim(&format!("· {}", t.description)));
            }
            println!("{}", dim(&format!("Add your own in {}", paths.themes().display())));
            Ok(())
        }
        Some(id) if live => finish(send(paths, Request::SetTheme { id, persist: !session_only }).await?),
        Some(id) => {
            if session_only {
                bail!("Hikari is not running, so there is no session to change; drop --session to save it");
            }
            let themes = Themes::load(&paths.themes());
            let theme = themes.get(&id).ok_or_else(|| {
                let known: Vec<String> = themes.iter().map(|t| t.id.clone()).collect();
                anyhow!("no theme called `{id}`; available: {}", known.join(", "))
            })?;
            config::set_value(&paths.config_file(), "ui.theme", theme.id.as_str())?;
            println!("theme: {} (saved to hikari.toml)", theme.name);
            Ok(())
        }
    }
}
