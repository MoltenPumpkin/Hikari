//! Runs a real daemon on a temporary socket and talks to it as the CLI and as a UI.

use hikari_core::ipc::{
    self, FromShell, Hello, PROTOCOL, Reply, Request, Role, ShellStatus, Speaker, ToShell, VoicePhase, VoiceState,
    Welcome,
};
use hikari_core::paths::Paths;
use hikari_core::profile::{Monitor, SystemProfile};
use hikari_daemon::Options;
use std::path::Path;
use std::time::Duration;
use tokio::net::UnixStream;

fn profile() -> SystemProfile {
    let mut p = SystemProfile::default();
    p.user.display_name = "Liam".into();
    p.locale.clock_24h = false;
    p.monitors = vec![
        Monitor {
            id: "BOE-1".into(),
            connector: "eDP-1".into(),
            internal: true,
            enabled: true,
            width_px: 1920,
            height_px: 1200,
            ..Default::default()
        },
        Monitor {
            id: "GBT-2".into(),
            connector: "DP-1".into(),
            make: "Gigabyte".into(),
            model: "M27UP".into(),
            enabled: true,
            primary: true,
            x: 1920,
            width_px: 3840,
            height_px: 2160,
            ..Default::default()
        },
    ];
    p
}

async fn start(dir: &Path) -> (Paths, tokio::task::JoinHandle<anyhow::Result<()>>) {
    let home = dir.display().to_string();
    let runtime = dir.join("run").display().to_string();
    let paths = Paths::from_env(|k| match k {
        "HOME" => Some(home.clone()),
        "XDG_RUNTIME_DIR" => Some(runtime.clone()),
        _ => None,
    });
    let opts = Options {
        paths: paths.clone(),
        shell: false,
        shell_program: None,
        visible: Some(true),
        detect: false,
        network: false,
    };
    let handle = tokio::spawn(hikari_daemon::run(opts, Some(profile())));
    for _ in 0..100 {
        if UnixStream::connect(paths.socket()).await.is_ok() {
            return (paths, handle);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("daemon did not start");
}

async fn ask(paths: &Paths, req: Request) -> Reply {
    ipc::request(&paths.socket(), &req).await.unwrap()
}

async fn next(stream: &mut UnixStream) -> ToShell {
    tokio::time::timeout(Duration::from_secs(2), ipc::read_frame(stream)).await.unwrap().unwrap().unwrap()
}

#[tokio::test]
async fn cli_and_shell_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let (paths, handle) = start(dir.path()).await;

    // A UI connecting gets the full state first.
    let mut shell = ipc::connect(&paths.socket(), Role::Shell).await.unwrap();
    let ToShell::Setup(setup) = next(&mut shell).await else { panic!("expected setup first") };
    assert_eq!(setup.screen.as_ref().unwrap().connector, "DP-1");
    assert_eq!(setup.user_name, "Liam");
    assert!(!setup.clock.clock_24h);
    assert_eq!(setup.theme.id, "hikari");
    assert_eq!(next(&mut shell).await, ToShell::Voice(VoiceState::default()));
    assert_eq!(next(&mut shell).await, ToShell::Caption(None));
    assert_eq!(next(&mut shell).await, ToShell::Visible(true));

    // Without --no-shell the status would report the UI process; here it is off.
    let Reply::Status(status) = ask(&paths, Request::Status).await else { panic!() };
    assert!(matches!(status.shell, ShellStatus::Off(_)));
    assert!(status.hud_visible);
    assert!(status.screen.unwrap().contains("Gigabyte M27UP"));

    // With the UI off, show/hide explain why they cannot work.
    assert!(matches!(ask(&paths, Request::Toggle).await, Reply::Failed(_)));

    let v = VoiceState { phase: VoicePhase::Speaking, speaker: Speaker::Claude, level: 7.0 };
    assert!(matches!(ask(&paths, Request::Voice(v)).await, Reply::Done(_)));
    assert_eq!(next(&mut shell).await, ToShell::Voice(VoiceState { level: 1.0, ..v }));

    // Theme changes reach the UI; unknown themes are refused with the list.
    assert!(matches!(ask(&paths, Request::SetTheme { id: "Arctic".into(), persist: false }).await, Reply::Done(_)));
    let ToShell::Setup(setup) = next(&mut shell).await else { panic!("expected a new setup") };
    assert_eq!(setup.theme.id, "arctic");
    let Reply::Failed(msg) = ask(&paths, Request::SetTheme { id: "neon".into(), persist: false }).await else {
        panic!()
    };
    assert!(msg.contains("phosphor"));

    // Persisting writes hikari.toml, and editing the file is picked up live.
    assert!(matches!(ask(&paths, Request::SetTheme { id: "phosphor".into(), persist: true }).await, Reply::Done(_)));
    let ToShell::Setup(setup) = next(&mut shell).await else { panic!() };
    assert_eq!(setup.theme.id, "phosphor");
    std::fs::write(paths.config_file(), "[ui]\ntheme = \"crimson-forge\"\nmonitor = \"internal\"\n").unwrap();
    let ToShell::Setup(setup) = next(&mut shell).await else { panic!("file change not picked up") };
    assert_eq!(setup.theme.id, "crimson-forge");
    assert_eq!(setup.screen.unwrap().connector, "eDP-1");

    // Esc in the UI hides the HUD.
    ipc::write_frame(&mut shell, &FromShell::Dismissed).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let Reply::Status(status) = ask(&paths, Request::Status).await else { panic!() };
    assert!(!status.hud_visible);

    // Shutdown tells the UI to quit and ends the daemon.
    assert!(matches!(ask(&paths, Request::Shutdown).await, Reply::Done(_)));
    tokio::time::timeout(Duration::from_secs(5), handle).await.unwrap().unwrap().unwrap();
    assert!(!paths.socket().exists());
}

#[tokio::test]
async fn mismatched_protocol_is_rejected_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (paths, handle) = start(dir.path()).await;
    let mut s = UnixStream::connect(paths.socket()).await.unwrap();
    let hello = Hello { protocol: PROTOCOL + 1, role: Role::Cli, version: "9.9.9".into() };
    ipc::write_frame(&mut s, &hello).await.unwrap();
    let Some(Welcome::Rejected { reason }) = ipc::read_frame(&mut s).await.unwrap() else { panic!() };
    assert!(reason.contains("protocol mismatch"));
    ask(&paths, Request::Shutdown).await;
    handle.await.unwrap().unwrap();
}

#[test]
fn only_one_daemon_per_user() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().display().to_string();
    let paths = Paths::from_env(|k| (k == "XDG_RUNTIME_DIR").then(|| runtime.clone()));
    let first = hikari_daemon::InstanceLock::acquire(&paths).unwrap();
    assert!(first.is_some());
    assert!(hikari_daemon::InstanceLock::acquire(&paths).unwrap().is_none());
    drop(first);
    assert!(hikari_daemon::InstanceLock::acquire(&paths).unwrap().is_some());
}
