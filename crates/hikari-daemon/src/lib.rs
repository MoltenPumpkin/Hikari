//! `hikarid`: Hikari's background service.
//!
//! It owns the system profile (kept current through hotplug events), the
//! settings and themes (reloaded when their files change), and the state the
//! UI draws: whether the HUD is visible, the orb and the caption. It starts the
//! `hikari-shell` UI process and restarts it if it crashes, and answers the
//! `hikari` CLI over a Unix socket.

pub mod boot;
pub mod conversation;
pub mod demo;
pub mod layout;
pub mod music;
pub mod server;
pub mod sound_server;
pub mod state;
pub mod suggest;
pub mod supervisor;
pub mod today;
pub mod voice;

use hikari_core::paths::Paths;
use hikari_core::profile::SystemProfile;
use hikari_detect::host::Host;
use hikari_detect::hotplug::Section;
use state::Daemon;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// How the daemon was started.
#[derive(Debug, Clone)]
pub struct Options {
    pub paths: Paths,
    /// Start the UI process.
    pub shell: bool,
    /// The UI program; found automatically when `None`.
    pub shell_program: Option<PathBuf>,
    /// Show or hide the HUD at start, overriding `ui.show_on_start`.
    pub visible: Option<bool>,
    /// Detect the system (off in tests, which pass a profile instead).
    pub detect: bool,
    /// Allow network lookups: IP geolocation during detection, and the Today
    /// dashboard's daily Wikipedia feed.
    pub network: bool,
    /// Start the speech worker (when `voice.enabled`).
    pub voice: bool,
    /// The worker program; found next to hikarid when `None`.
    pub voice_program: Option<PathBuf>,
    /// Ring timers, alarms and reminders.
    pub schedule: bool,
}

/// An exclusive lock showing a daemon is running for this user.
pub struct InstanceLock(#[allow(dead_code)] File);

impl InstanceLock {
    /// `Ok(None)` when another daemon holds the lock.
    pub fn acquire(paths: &Paths) -> std::io::Result<Option<Self>> {
        std::fs::create_dir_all(&paths.runtime)?;
        let file = File::options().create(true).truncate(false).write(true).open(paths.runtime.join("hikarid.lock"))?;
        // SAFETY: flock on a file descriptor we own.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            // Record who holds it, for `hikari start` to name a stuck daemon.
            let mut file = file;
            file.set_len(0)?;
            writeln!(file, "{}", std::process::id())?;
            Ok(Some(Self(file)))
        } else {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EWOULDBLOCK) { Ok(None) } else { Err(e) }
        }
    }
}

/// Run until asked to stop. `profile` seeds the state when detection is off.
pub async fn run(opts: Options, profile: Option<SystemProfile>) -> anyhow::Result<()> {
    let host = Host::live();
    let initial = match profile {
        Some(p) => p,
        None if opts.detect => initial_profile(&host, &opts.paths).await,
        None => SystemProfile::default(),
    };
    let daemon = Arc::new(Daemon::new(opts.paths.clone(), initial, opts.visible));
    let listener = server::bind(&opts.paths.socket())?;
    tracing::info!("listening on {}", opts.paths.socket().display());
    let server = tokio::spawn(server::serve(daemon.clone(), listener));

    if opts.detect {
        tokio::spawn(full_detection(daemon.clone(), host.clone(), opts.network));
        tokio::spawn(hotplug(daemon.clone(), host.clone()));
    }
    tokio::spawn(watch_files(daemon.clone()));
    if opts.shell {
        tokio::spawn(boot::at_start(daemon.clone()));
    }
    daemon.log_day(hikari_core::today::DayKind::Started, "Hikari started");
    if opts.network {
        tokio::spawn(today::keep_feed(daemon.clone()));
    }
    if opts.voice {
        tokio::spawn(watch_music(daemon.clone()));
    }
    if opts.schedule {
        tokio::spawn(ring_due_items(daemon.clone()));
    }
    let voice = opts.voice.then(|| {
        tokio::spawn(voice::supervise(daemon.clone(), opts.voice_program.clone().unwrap_or_else(voice::find_worker)))
    });

    let supervisor = if !opts.shell {
        daemon.set_shell_status(hikari_core::ipc::ShellStatus::Off("started with --no-shell".into()));
        None
    } else if let Some(reason) = supervisor::no_display_reason(|k| std::env::var(k).ok()) {
        tracing::warn!("not starting the UI: {reason}");
        daemon.set_shell_status(hikari_core::ipc::ShellStatus::Off(reason));
        None
    } else {
        let program = supervisor::find_shell(opts.shell_program.as_deref());
        Some(tokio::spawn(supervisor::run(daemon.clone(), program)))
    };

    let mut stop = daemon.shutdown.subscribe();
    tokio::select! {
        _ = stop.changed() => tracing::info!("stopping on request"),
        () = signal(tokio::signal::unix::SignalKind::terminate()) => tracing::info!("stopping (SIGTERM)"),
        () = signal(tokio::signal::unix::SignalKind::interrupt()) => tracing::info!("stopping (SIGINT)"),
    }
    let _ = daemon.shutdown.send(true);
    if let Some(s) = supervisor {
        let _ = tokio::time::timeout(Duration::from_secs(5), s).await;
    }
    if let Some(v) = voice {
        let _ = tokio::time::timeout(Duration::from_secs(4), v).await;
    }
    // Leave the music as it was.
    let _ = tokio::time::timeout(Duration::from_secs(3), daemon.unduck_over(Duration::ZERO)).await;
    let _ = server.await;
    let _ = std::fs::remove_file(opts.paths.socket());
    Ok(())
}

async fn signal(kind: tokio::signal::unix::SignalKind) {
    match tokio::signal::unix::signal(kind) {
        Ok(mut s) => {
            s.recv().await;
        }
        Err(_) => std::future::pending().await,
    }
}

/// The cached profile if there is one (instant), else a quick detection
/// without location lookups. A full detection follows in the background.
async fn initial_profile(host: &Host, paths: &Paths) -> SystemProfile {
    if let Some(cached) = hikari_detect::load_cache(paths) {
        return cached;
    }
    let quick = hikari_detect::Options { network: false, geoclue_wait: Duration::ZERO, ..Default::default() };
    hikari_detect::detect(host, paths, &quick).await.profile
}

async fn full_detection(daemon: Arc<Daemon>, host: Host, network: bool) {
    let opts = hikari_detect::Options { network, ..Default::default() };
    let detection = hikari_detect::detect(&host, &daemon.paths, &opts).await;
    if let Err(e) = hikari_detect::save_cache(&daemon.paths, &detection.profile) {
        tracing::warn!("could not write the profile cache: {e}");
    }
    tracing::info!("system detection finished");
    daemon.set_profile(detection.profile);
}

/// Re-detect what a device event touched; events arriving together are handled once.
async fn hotplug(daemon: Arc<Daemon>, host: Host) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    if let Err(e) = hikari_detect::hotplug::spawn_watcher(tx) {
        tracing::warn!("hotplug events unavailable ({e}); devices are detected at start only");
        return;
    }
    while let Some(first) = rx.recv().await {
        let mut sections: Vec<Section> = vec![first];
        let settle = tokio::time::sleep(Duration::from_millis(400));
        tokio::pin!(settle);
        loop {
            tokio::select! {
                Some(s) = rx.recv() => if !sections.contains(&s) { sections.push(s) },
                () = &mut settle => break,
            }
        }
        tracing::info!("devices changed: {}", sections.iter().map(|s| s.name()).collect::<Vec<_>>().join(", "));
        let mut profile = daemon.profile();
        hikari_detect::refresh(&host, &daemon.paths, &mut profile, &sections).await;
        daemon.set_profile(profile);
    }
}

/// Timers, alarms and reminders: wait for each to fall due, then ring it.
async fn ring_due_items(daemon: Arc<Daemon>) {
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let schedule = daemon.talk.commands.schedule.clone();
    tokio::spawn(async move { schedule.run(tx).await });
    while let Some(item) = rx.recv().await {
        daemon.talk.fire(&daemon, item).await;
    }
}

/// A cheap fingerprint of the settings files: (path, modified, length).
fn fingerprint(paths: &Paths) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    let mut files = vec![paths.config_file(), paths.monitors_file(), boot::file(paths)];
    for dir in [paths.themes(), paths.config.join("commands"), paths.dashboards(), paths.config.join("scripts")] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            files.extend(entries.flatten().map(|e| e.path()));
        }
    }
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let meta = std::fs::metadata(&p).ok();
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            let len = meta.map(|m| m.len()).unwrap_or(0);
            (p, modified, len)
        })
        .collect()
}

/// Check the media players once a second.
async fn watch_music(daemon: Arc<Daemon>) {
    let mut stop = daemon.shutdown.subscribe();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // An echo canceller an earlier version set up and didn't take away.
    sound_server::remove_old_echo_cancel().await;
    let mut ticks = 0u64;
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = stop.changed() => return,
        }
        daemon.music_tick().await;
        // Every other second: whether the screen is locked.
        ticks += 1;
        if ticks.is_multiple_of(2)
            && let Some(locked) = daemon.talk.commands.screen_locked().await
        {
            daemon.set_locked(locked);
        }
    }
}

/// Reload when hikari.toml, monitors.toml, boot.toml, a theme, a dashboard, a
/// script or a command file changes. Polling a few small directories every second costs nothing
/// measurable and needs no inotify.
async fn watch_files(daemon: Arc<Daemon>) {
    let mut last = fingerprint(&daemon.paths);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let now = fingerprint(&daemon.paths);
        if now != last {
            last = now;
            daemon.reload();
        }
    }
}
