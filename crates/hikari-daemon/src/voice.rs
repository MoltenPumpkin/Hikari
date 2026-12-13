//! Running the `hikari-voice` worker and talking to it.
//!
//! The worker is a separate process, so a fault in the speech runtime cannot
//! take the daemon down. It is restarted if it stops, and when the `[voice]`
//! settings change.

use crate::state::Daemon;
use hikari_audio::{Event, Request};
use hikari_core::config::VoiceConfig;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// The daemon's handle on the worker.
#[derive(Default)]
pub struct VoiceLink {
    tx: Mutex<Option<UnboundedSender<Request>>>,
    status: Mutex<String>,
    warnings: Mutex<Vec<String>>,
    next_id: AtomicU64,
}

impl VoiceLink {
    /// Send a request; false when the worker is not running.
    pub fn send(&self, r: Request) -> bool {
        self.tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|tx| tx.send(r).is_ok())
    }

    /// Say `text`; returns its id, or `None` when there is no worker.
    pub fn speak(&self, text: &str) -> Option<u64> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        self.send(Request::Speak { id, text: text.to_string() }).then_some(id)
    }

    pub fn is_running(&self) -> bool {
        self.tx.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    fn connect(&self, tx: Option<UnboundedSender<Request>>) {
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = tx;
    }

    pub fn set_status(&self, s: impl Into<String>) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = s.into();
    }

    pub fn status(&self) -> String {
        let s = self.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if s.is_empty() { "not started".into() } else { s }
    }

    /// Remember a worker warning for `hikari status` (latest ten, no repeats).
    pub fn warn(&self, message: String) {
        let mut w = self.warnings.lock().unwrap_or_else(|e| e.into_inner());
        if !w.contains(&message) {
            w.push(message);
            if w.len() > 10 {
                w.remove(0);
            }
        }
    }

    pub fn warnings(&self) -> Vec<String> {
        self.warnings.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn clear_warnings(&self) {
        self.warnings.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// `hikari-voice` next to this executable, else from `PATH`.
pub fn find_worker() -> PathBuf {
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

/// Keep the worker running while `[voice] enabled` is on.
pub async fn supervise(daemon: Arc<Daemon>, program: PathBuf) {
    let mut shutdown = daemon.shutdown.subscribe();
    let mut settings = daemon.settings.subscribe();
    let mut crashes: Vec<Instant> = Vec::new();
    loop {
        let cfg = daemon.lock().config.voice.clone();
        if !cfg.enabled {
            daemon.talk.voice.set_status("off (voice.enabled = false in hikari.toml)");
            tokio::select! {
                _ = settings.changed() => continue,
                _ = shutdown.changed() => return,
            }
        }
        daemon.talk.voice.clear_warnings();
        daemon.talk.voice.set_status("starting");
        match run_once(&daemon, &program, &cfg, &mut settings, &mut shutdown).await {
            Ended::Shutdown => return,
            Ended::Restart => continue,
            Ended::Crashed(how) => {
                let now = Instant::now();
                crashes.retain(|t| now.duration_since(*t) < Duration::from_secs(120));
                crashes.push(now);
                if crashes.len() >= 5 {
                    let reason = format!(
                        "stopped: the speech worker failed 5 times in two minutes (last: {how}); see {}",
                        daemon.paths.logs().join("hikarid.log").display()
                    );
                    tracing::error!("{reason}");
                    daemon.talk.voice.set_status(reason);
                    // Try again only when the settings change.
                    tokio::select! {
                        _ = settings.changed() => { crashes.clear(); continue }
                        _ = shutdown.changed() => return,
                    }
                }
                let delay = crate::supervisor::backoff(crashes.len() as u32);
                tracing::warn!("the speech worker stopped ({how}); restarting in {:.1} s", delay.as_secs_f32());
                daemon.talk.voice.set_status(format!("restarting after: {how}"));
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = shutdown.changed() => return,
                }
            }
        }
    }
}

enum Ended {
    Shutdown,
    Restart,
    Crashed(String),
}

async fn run_once(
    daemon: &Arc<Daemon>,
    program: &Path,
    cfg: &VoiceConfig,
    settings: &mut tokio::sync::watch::Receiver<u64>,
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
) -> Ended {
    // With echo cancellation on, the worker listens to the cleaned microphone.
    let mic = crate::echo::apply(daemon, cfg.echo_cancel).await;
    let mut command = Command::new(program);
    if let Some(mic) = &mic {
        command.env("HIKARI_MICROPHONE", mic);
    }
    let mut child =
        match command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn() {
            Ok(c) => c,
            Err(e) => return Ended::Crashed(format!("could not start {}: {e}", program.display())),
        };
    tracing::info!("started the speech worker (pid {})", child.id().unwrap_or(0));
    let (Some(mut stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Ended::Crashed("no pipes to the worker".into());
    };

    let (tx, mut rx) = unbounded_channel::<Request>();
    let writer = tokio::spawn(async move {
        while let Some(r) = rx.recv().await {
            let mut line = match serde_json::to_vec(&r) {
                Ok(l) => l,
                Err(_) => continue,
            };
            line.push(b'\n');
            if stdin.write_all(&line).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
            if r == Request::Shutdown {
                break;
            }
        }
    });
    let log = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            tracing::info!("{}", l.strip_prefix("hikari-voice: ").map_or(l.as_str(), |s| s).trim());
        }
    });
    {
        // A new worker: it needs the music settings again.
        let mut inner = daemon.lock();
        inner.music.wake_sent = None;
        inner.music.playback_sent = None;
    }
    daemon.talk.voice.connect(Some(tx.clone()));

    let mut events = BufReader::new(stdout).lines();
    let ended = loop {
        tokio::select! {
            line = events.next_line() => match line {
                Ok(Some(l)) => match serde_json::from_str::<Event>(&l) {
                    Ok(e) => {
                        let (d, talk) = (daemon.clone(), daemon.talk.clone());
                        // Events that run commands must not hold up the levels.
                        if matches!(e, Event::Heard { .. }) {
                            tokio::spawn(async move { talk.on_voice_event(&d, e).await });
                        } else {
                            talk.on_voice_event(&d, e).await;
                        }
                    }
                    Err(e) => tracing::debug!("unreadable worker event ({e}): {l}"),
                },
                _ => {
                    let status = child.wait().await.map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
                    break Ended::Crashed(status);
                }
            },
            _ = settings.changed() => {
                let mic_moved = daemon.lock().music.ec_mic != mic;
                if daemon.lock().config.voice != *cfg || mic_moved {
                    tracing::info!("voice settings changed; restarting the speech worker");
                    let _ = tx.send(Request::Shutdown);
                    let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
                    break Ended::Restart;
                }
            }
            _ = shutdown.changed() => {
                let _ = tx.send(Request::Shutdown);
                if tokio::time::timeout(Duration::from_secs(3), child.wait()).await.is_err() {
                    let _ = child.kill().await;
                }
                break Ended::Shutdown;
            }
        }
    };
    daemon.talk.voice.connect(None);
    daemon.set_voice(Default::default());
    writer.abort();
    log.abort();
    ended
}
