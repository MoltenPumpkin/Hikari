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
        voice: false,
        voice_program: None,
        schedule: false,
    };
    launch(opts).await
}

async fn launch(opts: Options) -> (Paths, tokio::task::JoinHandle<anyhow::Result<()>>) {
    let paths = opts.paths.clone();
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
    let voice = |setup: &ipc::ShellSetup| setup.surfaces.iter().find(|s| s.voice).unwrap().screen.connector.clone();
    assert_eq!(setup.surfaces.len(), 1);
    assert_eq!(setup.surfaces[0].dashboard.id, "main-hud");
    assert_eq!(voice(&setup), "DP-1");
    assert_eq!(setup.user_name, "Liam");
    assert!(!setup.clock.clock_24h);
    assert_eq!(setup.theme.id, "hikari");
    assert_eq!(next(&mut shell).await, ToShell::Voice(VoiceState::default()));
    assert_eq!(next(&mut shell).await, ToShell::Caption(None));
    assert_eq!(next(&mut shell).await, ToShell::Transcript(Vec::new()));
    assert_eq!(next(&mut shell).await, ToShell::Live(None));
    assert_eq!(next(&mut shell).await, ToShell::Media(None));
    assert!(matches!(next(&mut shell).await, ToShell::Today(_)));
    assert_eq!(next(&mut shell).await, ToShell::Focus(None));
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
    assert_eq!(voice(&setup), "eDP-1");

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

async fn say(paths: &Paths, text: &str) -> ipc::Answer {
    match ask(paths, Request::Say { text: text.into(), speak: false }).await {
        Reply::Answer(a) => a,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn typed_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let (paths, handle) = start(dir.path()).await;

    let a = say(&paths, "Hikari, what is 12 times 3").await;
    assert_eq!(a.say, "12 times 3 is 36.", "{a:?}");
    assert!(a.ok && !a.question);

    // Several commands in one sentence, with a timer that persists.
    let a = say(&paths, "set a timer for 5 minutes and what's 2 plus 2").await;
    assert!(a.say.contains("5 minutes") && a.say.contains('4'), "{a:?}");
    assert!(dir.path().join(".local/state/hikari/schedule.json").is_file());

    // Destructive commands ask first; "no" leaves them undone.
    let a = say(&paths, "shut down the computer").await;
    assert!(a.question, "{a:?}");
    assert_eq!(a.say, "Shut down the computer now?");
    let a = say(&paths, "no").await;
    assert_eq!(a.say, "Okay, I won't.");

    // A question in the middle of several commands holds the rest until answered.
    let a = say(&paths, "lock the screen and then what is 10 divided by 4").await;
    assert_eq!(a.say, "Lock the screen?", "{a:?}");
    let a = say(&paths, "skip").await;
    assert!(a.say.ends_with("is 2.5."), "{a:?}");

    // Cancel drops everything that was waiting.
    say(&paths, "log out and what time is it").await;
    assert_eq!(say(&paths, "cancel").await.say, "Okay, cancelled.");

    // A new request instead of an answer replaces the question.
    say(&paths, "restart the computer").await;
    assert!(say(&paths, "what is 1 plus 1").await.say.ends_with("is 2."));

    // Unknown requests, the bare wake word, and "say that again".
    let a = say(&paths, "write me a sonnet about lighthouses").await;
    assert!(a.say.starts_with("I'm not sure how to do that on my own"), "{a:?}");
    assert!(!a.say.starts_with("Claude says"));
    let a = say(&paths, "Hikari").await;
    assert_eq!(a.say, "Yes?");
    assert!(a.question);
    say(&paths, "what is 6 times 7").await;
    assert_eq!(say(&paths, "say that again").await.say, "6 times 7 is 42.");

    // The HUD can be hidden by voice.
    say(&paths, "hide the HUD").await;
    match ask(&paths, Request::Status).await {
        Reply::Status(s) => {
            assert!(!s.hud_visible);
            assert!(s.commands >= 70, "{}", s.commands);
            assert_eq!(s.voice_engine, "not started");
        }
        other => panic!("{other:?}"),
    }

    match ask(&paths, Request::Commands { query: Some("timer".into()) }).await {
        Reply::Commands(list) => {
            assert!(list.iter().any(|c| c.id == "timer.set"));
            assert!(list.iter().any(|c| c.id == "alarm.set"), "the timers category includes alarms");
            assert!(!list.iter().any(|c| c.id == "calc.eval"));
        }
        other => panic!("{other:?}"),
    }
    // Without a worker, speaking fails with a reason.
    assert!(matches!(ask(&paths, Request::Speak { text: "hi".into() }).await, Reply::Failed(_)));

    ask(&paths, Request::Shutdown).await;
    handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn user_command_files_are_loaded_and_reloaded() {
    let dir = tempfile::tempdir().unwrap();
    let cmds = dir.path().join(".config/hikari/commands");
    std::fs::create_dir_all(&cmds).unwrap();
    std::fs::write(
        cmds.join("mine.toml"),
        "[[command]]\nid = \"mine.motto\"\nsummary = \"Say the motto\"\nphrases = [\"what is (the|our) motto\"]\nexamples = [\"what is the motto\"]\nsay = \"Light the way.\"\n",
    )
    .unwrap();
    let (paths, handle) = start(dir.path()).await;
    assert_eq!(say(&paths, "what's our motto").await.say, "Light the way.");

    std::fs::write(cmds.join("broken.toml"), "[[command]]\nid = 5\n").unwrap();
    ask(&paths, Request::Reload).await;
    match ask(&paths, Request::Status).await {
        Reply::Status(s) => assert!(s.warnings.iter().any(|w| w.contains("broken.toml")), "{:?}", s.warnings),
        other => panic!("{other:?}"),
    }
    assert_eq!(say(&paths, "what is the motto").await.say, "Light the way.");
    ask(&paths, Request::Shutdown).await;
    handle.await.unwrap().unwrap();
}

/// A stand-in for hikari-voice: it overhears a remark not meant for Hikari
/// (which must get no reply), then hears "shut down the computer", reports
/// each reply as spoken, answers "no" when asked to listen, and logs requests.
const FAKE_WORKER: &str = r#"#!/bin/sh
log="$(dirname "$0")/requests.log"
echo '{"type":"ready","microphone":"fake","speaker":"fake","wake":true,"stt":"fake","tts":"fake"}'
echo '{"type":"heard","text":"could you pass me the salt","answer":false,"overheard":true}'
echo '{"type":"wake"}'
echo '{"type":"heard","text":"shut down the computer","answer":false}'
while read -r line; do
  echo "$line" >> "$log"
  case "$line" in
    *'"type":"speak"'*)
      id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
      echo "{\"type\":\"speaking\",\"id\":$id}"
      echo "{\"type\":\"spoke\",\"id\":$id,\"interrupted\":false}" ;;
    *'"type":"listen"'*) echo '{"type":"heard","text":"no","answer":true}' ;;
    *'"type":"shutdown"'*) exit 0 ;;
  esac
done
"#;

#[tokio::test]
async fn spoken_question_opens_an_answer_window() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let worker = dir.path().join("fake-voice");
    std::fs::write(&worker, FAKE_WORKER).unwrap();
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = dir.path().display().to_string();
    let runtime = dir.path().join("run").display().to_string();
    let paths = Paths::from_env(|k| match k {
        "HOME" => Some(home.clone()),
        "XDG_RUNTIME_DIR" => Some(runtime.clone()),
        _ => None,
    });
    let opts = Options {
        paths,
        shell: false,
        shell_program: None,
        visible: Some(false),
        detect: false,
        network: false,
        voice: true,
        voice_program: Some(worker),
        schedule: false,
    };
    let (paths, handle) = launch(opts).await;
    let log = dir.path().join("requests.log");
    let mut text = String::new();
    for _ in 0..200 {
        text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains("Okay, I won't.") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Listening without the wake word follows the HUD: off while hidden, on
    // once the wake word showed it.
    let attend: Vec<&str> = text.lines().filter(|l| l.contains(r#""type":"attend""#)).collect();
    assert!(attend.first().is_some_and(|l| l.contains(r#""on":false"#)), "{text}");
    assert!(attend.iter().any(|l| l.contains(r#""on":true"#)), "{text}");
    // Music settings (wake sensitivity, speaker capture) aren't part of this.
    let quiet = [r#""type":"attend""#, r#""type":"wake_sensitivity""#, r#""type":"playback""#];
    let lines: Vec<&str> = text.lines().filter(|l| !quiet.iter().any(|q| l.contains(q))).collect();
    assert!(lines.len() >= 3, "{text}");
    assert!(lines[0].contains(r#""type":"speak""#) && lines[0].contains("Shut down the computer now?"), "{text}");
    assert!(lines[1].contains(r#""type":"listen""#) && lines[1].contains("6.0"), "{text}");
    assert!(lines[2].contains("Okay, I won't."), "{text}");
    match ask(&paths, Request::Status).await {
        Reply::Status(s) => {
            assert!(s.voice_engine.starts_with("running"), "{}", s.voice_engine);
            // The wake word showed the HUD.
            assert!(s.hud_visible);
        }
        other => panic!("{other:?}"),
    }
    ask(&paths, Request::Shutdown).await;
    handle.await.unwrap().unwrap();
    assert!(std::fs::read_to_string(&log).unwrap().contains(r#""type":"shutdown""#));
}

/// A stand-in for hikari-voice that reports "stop" said over Hikari.
const STOPPING_WORKER: &str = r#"#!/bin/sh
log="$(dirname "$0")/requests.log"
echo '{"type":"ready","microphone":"fake","speaker":"fake","wake":true,"stt":"fake","tts":"fake"}'
echo '{"type":"stopped","word":"stop"}'
while read -r line; do
  echo "$line" >> "$log"
  case "$line" in
    *'"type":"shutdown"'*) exit 0 ;;
  esac
done
"#;

#[tokio::test]
async fn a_stop_word_silences_everything() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let worker = dir.path().join("fake-voice");
    std::fs::write(&worker, STOPPING_WORKER).unwrap();
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = dir.path().display().to_string();
    let runtime = dir.path().join("run").display().to_string();
    let paths = Paths::from_env(|k| match k {
        "HOME" => Some(home.clone()),
        "XDG_RUNTIME_DIR" => Some(runtime.clone()),
        _ => None,
    });
    let opts = Options {
        paths,
        shell: false,
        shell_program: None,
        visible: Some(true),
        detect: false,
        network: false,
        voice: true,
        voice_program: Some(worker),
        schedule: false,
    };
    let (paths, handle) = launch(opts).await;
    let log = dir.path().join("requests.log");
    let mut text = String::new();
    for _ in 0..200 {
        text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains(r#""type":"hush""#) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(text.contains(r#""type":"hush""#), "{text}");
    // Nothing is said in reply.
    assert!(!text.contains(r#""type":"speak""#), "{text}");
    ask(&paths, Request::Shutdown).await;
    handle.await.unwrap().unwrap();
}
