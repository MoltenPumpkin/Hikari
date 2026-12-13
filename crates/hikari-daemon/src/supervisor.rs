//! Starting the UI process and restarting it if it crashes.

use crate::state::Daemon;
use hikari_core::ipc::{ShellStatus, ToShell};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;

/// Crashes within [`CRASH_WINDOW`] before giving up.
pub const MAX_CRASHES: usize = 5;
pub const CRASH_WINDOW: Duration = Duration::from_secs(60);

/// Why no UI can start, if a graphical session is missing.
pub fn no_display_reason(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let set = |k: &str| env(k).is_some_and(|v| !v.is_empty());
    (!set("DISPLAY") && !set("WAYLAND_DISPLAY"))
        .then(|| "no graphical session (neither DISPLAY nor WAYLAND_DISPLAY is set)".to_string())
}

/// `hikari-shell` next to this executable, else from `PATH`.
pub fn find_shell(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("hikari-shell");
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from("hikari-shell")
}

/// Delay before restart number `attempt` (1-based): 0.5 s doubling to 8 s.
pub fn backoff(attempt: u32) -> Duration {
    Duration::from_millis(500u64.saturating_mul(1 << attempt.saturating_sub(1).min(4)))
}

pub async fn run(daemon: Arc<Daemon>, program: PathBuf) {
    let mut shutdown = daemon.shutdown.subscribe();
    let mut crashes: Vec<Instant> = Vec::new();
    let mut attempt = 0u32;
    loop {
        daemon.set_shell_status(ShellStatus::Starting);
        let mut cmd = Command::new(&program);
        cmd.arg("--socket").arg(daemon.paths.socket()).stdin(Stdio::null()).stdout(Stdio::null()).kill_on_drop(true);
        if !std::io::stderr().is_terminal() {
            cmd.stderr(Stdio::null());
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let reason = format!("could not start {}: {e}", program.display());
                tracing::error!("{reason}");
                daemon.set_shell_status(ShellStatus::Failed(reason));
                return;
            }
        };
        let pid = child.id().unwrap_or(0);
        tracing::info!("started the UI (pid {pid})");
        daemon.set_shell_status(ShellStatus::Running { pid });

        let exit = tokio::select! {
            status = child.wait() => status,
            _ = shutdown.changed() => {
                let _ = daemon.to_shells.send(ToShell::Quit);
                if tokio::time::timeout(Duration::from_secs(3), child.wait()).await.is_err() {
                    let _ = child.kill().await;
                }
                return;
            }
        };
        if *shutdown.borrow() {
            return;
        }
        let how = match exit {
            Ok(s) => s.to_string(),
            Err(e) => e.to_string(),
        };
        let now = Instant::now();
        crashes.retain(|t| now.duration_since(*t) < CRASH_WINDOW);
        crashes.push(now);
        if crashes.len() >= MAX_CRASHES {
            let reason = format!(
                "the UI stopped {MAX_CRASHES} times within a minute (last: {how}); see hikari-shell logs in {}",
                daemon.paths.logs().display()
            );
            tracing::error!("{reason}");
            daemon.set_shell_status(ShellStatus::Failed(reason));
            return;
        }
        attempt += 1;
        let delay = backoff(attempt);
        tracing::warn!("the UI stopped ({how}); restarting in {:.1} s", delay.as_secs_f32());
        daemon.set_shell_status(ShellStatus::Restarting { attempt });
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            _ = shutdown.changed() => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_and_caps() {
        let ms: Vec<u128> = (1..=7).map(|a| backoff(a).as_millis()).collect();
        assert_eq!(ms, [500, 1000, 2000, 4000, 8000, 8000, 8000]);
    }

    #[test]
    fn needs_a_display() {
        assert!(no_display_reason(|_| None).is_some());
        assert!(no_display_reason(|k| (k == "DISPLAY").then(|| ":0".into())).is_none());
        assert!(no_display_reason(|k| (k == "WAYLAND_DISPLAY").then(|| "wayland-0".into())).is_none());
        assert!(no_display_reason(|k| (k == "DISPLAY").then(String::new)).is_some());
    }
}
