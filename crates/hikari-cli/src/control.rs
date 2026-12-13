//! Commands that talk to the running daemon: start, stop, status, show/hide,
//! the orb and caption test controls, the demo, themes and reload.

use crate::style::{bad, dim, heading, label, ok, warn};
use anyhow::{Context, Result, anyhow, bail};
use hikari_core::config;
use hikari_core::ipc::{
    self, Caption, CaptionKind, Hello, Reply, Request, Role, ShellStatus, Speaker, Status, VoicePhase, VoiceState,
    Welcome,
};
use hikari_core::paths::Paths;
use hikari_core::theme::Themes;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

/// What answers on the socket.
#[derive(Debug, Clone, PartialEq)]
pub enum Probe {
    /// Nothing, or a stale socket.
    Absent,
    /// A daemon that speaks this CLI's protocol.
    Current,
    /// A daemon from an older (or newer) build, still running after an
    /// update. It refuses our requests, so it is stopped by signal.
    Outdated { pid: Option<i32>, reason: String },
}

/// Ask the daemon who it is. Uses the plain handshake, which has not changed
/// since the first release, so any older daemon is recognised.
pub async fn probe(paths: &Paths) -> Probe {
    let Ok(mut stream) = tokio::net::UnixStream::connect(paths.socket()).await else { return Probe::Absent };
    // SO_PEERCRED on a listening socket names the process that created it.
    let me = unsafe { libc::geteuid() };
    let pid = stream.peer_cred().ok().filter(|c| c.uid() == me).and_then(|c| c.pid());
    let talk = async {
        ipc::write_frame(&mut stream, &Hello::new(Role::Cli)).await?;
        match ipc::read_frame::<_, Welcome>(&mut stream).await? {
            Some(Welcome::Accepted { .. }) => {
                ipc::write_frame(&mut stream, &Request::Status).await?;
                let reply: Option<Reply> = ipc::read_frame(&mut stream).await?;
                Ok::<_, std::io::Error>(if reply.is_some() { Probe::Current } else { Probe::Absent })
            }
            Some(Welcome::Rejected { reason }) => Ok(Probe::Outdated { pid, reason }),
            None => Ok(Probe::Absent),
        }
    };
    match tokio::time::timeout(Duration::from_secs(5), talk).await {
        Ok(Ok(p)) => p,
        _ => Probe::Absent,
    }
}

/// Whether a daemon this CLI can talk to answers on the socket.
pub async fn running(paths: &Paths) -> bool {
    probe(paths).await == Probe::Current
}

/// Whether any daemon, current or outdated, answers on the socket.
pub async fn present(paths: &Paths) -> bool {
    probe(paths).await != Probe::Absent
}

const OUTDATED: &str =
    "An older copy of Hikari from before the update is still running. Run `hikari start` to replace it.";

/// Stop a daemon that refuses our protocol: SIGTERM (it shuts down cleanly,
/// taking its UI with it), then SIGKILL if it is still there after 8 s.
async fn retire(pid: i32) -> Result<()> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    if comm.trim() != "hikarid" {
        bail!("the process on Hikari's socket (pid {pid}) is not hikarid; stop it yourself and try again");
    }
    let gone = || !std::path::Path::new(&format!("/proc/{pid}")).exists();
    for (signal, wait) in [(libc::SIGTERM, 8), (libc::SIGKILL, 2)] {
        // SAFETY: a plain kill(2) on a pid we checked is our own hikarid.
        if unsafe { libc::kill(pid, signal) } != 0 && gone() {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(wait);
        while Instant::now() < deadline {
            if gone() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    bail!("the older hikarid (pid {pid}) did not stop")
}

/// The pid a running daemon wrote into its lock file, if any.
fn lock_holder(paths: &Paths) -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(paths.runtime.join("hikarid.lock")).ok()?.trim().parse().ok()?;
    // Older daemons did not write it, so the number may be stale.
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    (comm.trim() == "hikarid").then_some(pid)
}

/// Send a request; a missing daemon becomes a clear error.
pub async fn send(paths: &Paths, req: Request) -> Result<Reply> {
    ipc::request(&paths.socket(), &req).await.map_err(|e| match e.kind() {
        _ if ipc::rejection(&e).is_some() => anyhow!(OUTDATED),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
            anyhow!("Hikari is not running. Start it with `hikari start`.")
        }
        _ => anyhow!("could not talk to Hikari: {e}"),
    })
}

/// Print a reply; failures become errors (non-zero exit).
pub fn finish(reply: Reply) -> Result<()> {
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
    match probe(paths).await {
        Probe::Current => {
            if !quiet {
                println!("Hikari is already running.");
            }
            return Ok(());
        }
        Probe::Outdated { pid: Some(pid), .. } => {
            if !quiet {
                println!("Replacing an older copy of Hikari that was still running (pid {pid}).");
            }
            retire(pid).await?;
        }
        Probe::Outdated { pid: None, reason } => {
            bail!(
                "an older hikarid is still running and could not be identified ({reason}); stop it with `pkill -x hikarid`, then run `hikari start`"
            )
        }
        Probe::Absent => {}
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
    let mut locked_out = false;
    while Instant::now() < deadline {
        match probe(paths).await {
            Probe::Current => {
                if !quiet {
                    if locked_out {
                        println!("Hikari is already running.");
                    } else {
                        println!("Hikari started (pid {}). Logs: {}", child.id(), paths.logs().display());
                    }
                }
                return Ok(());
            }
            Probe::Outdated { .. } => bail!(OUTDATED),
            Probe::Absent => {}
        }
        // Exit code 3 means another hikarid holds the lock (perhaps one still
        // shutting down); keep waiting for whichever answers.
        if !locked_out && let Some(status) = child.try_wait()? {
            if status.code() != Some(3) {
                bail!("hikarid exited at start ({status}); see the logs in {}", paths.logs().display());
            }
            locked_out = true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if locked_out {
        let who = lock_holder(paths).map(|p| format!(" (pid {p})")).unwrap_or_default();
        bail!(
            "another hikarid{who} holds the lock but does not answer on {}; stop it with `pkill -x hikarid`, then run `hikari start`",
            paths.socket().display()
        )
    }
    bail!("hikarid did not answer within 15 s; see the logs in {}", paths.logs().display())
}

pub async fn stop(paths: &Paths) -> Result<()> {
    let pid = match ipc::request(&paths.socket(), &Request::Status).await {
        Ok(Reply::Status(s)) => s.pid,
        _ => match probe(paths).await {
            Probe::Outdated { pid: Some(pid), .. } => {
                retire(pid).await?;
                println!("Hikari stopped (it was an older copy from before the update).");
                return Ok(());
            }
            Probe::Outdated { pid: None, .. } => bail!("an older hikarid is running; stop it with `pkill -x hikarid`"),
            _ => {
                println!("Hikari is not running.");
                return Ok(());
            }
        },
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
        return start(paths, Some(true), false, true).await.map(|()| println!("HUD shown"));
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
    row(&mut out, "Screen", s.screen.clone().unwrap_or_else(|| dim("decided when the HUD opens")));
    if let Some(p) = &s.monitor_profile {
        row(&mut out, "Profile", p.clone());
    }
    for (i, l) in s.layout.iter().enumerate() {
        row(&mut out, if i == 0 { "Dashboards" } else { "" }, l.clone());
    }
    row(&mut out, "Theme", s.theme.clone());
    let speaker = if s.voice.speaker == Speaker::Claude { " (Claude)" } else { "" };
    row(&mut out, "Orb", format!("{}{speaker}", s.voice.phase.as_str()));
    row(&mut out, "Voice", s.voice_engine.clone());
    if !s.music.is_empty() {
        row(&mut out, "Music", s.music.clone());
    }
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

#[cfg(test)]
mod probe_tests {
    use super::*;
    use tokio::net::UnixListener;

    fn paths(dir: &std::path::Path) -> Paths {
        let runtime = dir.to_string_lossy().into_owned();
        Paths::from_env(move |k| (k == "XDG_RUNTIME_DIR").then(|| runtime.clone()))
    }

    /// A one-connection daemon that answers the handshake with `welcome`.
    async fn fake_daemon(paths: &Paths, welcome: Welcome) -> tokio::task::JoinHandle<()> {
        std::fs::create_dir_all(&paths.runtime).unwrap();
        let listener = UnixListener::bind(paths.socket()).unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let _: Option<Hello> = ipc::read_frame(&mut s).await.unwrap();
            let accepted = matches!(welcome, Welcome::Accepted { .. });
            ipc::write_frame(&mut s, &welcome).await.unwrap();
            if accepted {
                let _: Option<Request> = ipc::read_frame(&mut s).await.unwrap();
                ipc::write_frame(&mut s, &Reply::Done("ok".into())).await.unwrap();
            }
        })
    }

    #[tokio::test]
    async fn no_socket_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(probe(&paths(dir.path())).await, Probe::Absent);
    }

    #[tokio::test]
    async fn a_daemon_that_accepts_is_current() {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(dir.path());
        let server = fake_daemon(&p, Welcome::Accepted { version: "0.1.0".into() }).await;
        assert_eq!(probe(&p).await, Probe::Current);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_daemon_from_another_build_is_outdated_and_named() {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(dir.path());
        let server = fake_daemon(&p, Welcome::Rejected { reason: "protocol mismatch".into() }).await;
        let pid = std::process::id() as i32;
        assert_eq!(probe(&p).await, Probe::Outdated { pid: Some(pid), reason: "protocol mismatch".into() });
        server.await.unwrap();
        // Its refusal reads as "update pending", not "not running".
        std::fs::remove_file(p.socket()).unwrap();
        let server = fake_daemon(&p, Welcome::Rejected { reason: "protocol mismatch".into() }).await;
        let err = send(&p, Request::Status).await.unwrap_err().to_string();
        assert!(err.contains("older copy of Hikari"), "{err}");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn retire_refuses_a_process_that_is_not_hikarid() {
        let err = retire(std::process::id() as i32).await.unwrap_err().to_string();
        assert!(err.contains("is not hikarid"), "{err}");
    }
}
