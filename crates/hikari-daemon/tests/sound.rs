//! Music handling against a real sound server (PipeWire or PulseAudio).
//!
//! Not run by default: it changes the default output while it runs. Run it
//! on a test sound server with
//! `cargo test -p hikari-daemon --test sound -- --ignored`.

use hikari_core::ipc::{Reply, Request};
use hikari_core::paths::Paths;
use hikari_daemon::Options;
use serde_json::Value;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Plays the speakers' level for the whole run, says "Hikari" after 3 s and
/// asks the time; logs requests and the microphone it was given.
const FAKE_WORKER: &str = r#"#!/bin/sh
log="$(dirname "$0")/requests.log"
echo '{"type":"ready","microphone":"fake","speaker":"fake","wake":true,"stt":"fake","tts":"fake"}'
(
  i=0
  while [ $i -lt 120 ]; do
    echo '{"type":"playback","level":0.6,"heard":0.04}'
    if [ $i -eq 11 ]; then echo '{"type":"heard","text":"pause the music","answer":false,"overheard":true}'; fi
    if [ $i -eq 15 ]; then echo '{"type":"wake"}'; fi
    if [ $i -eq 22 ]; then echo '{"type":"heard","text":"what time is it","answer":false}'; fi
    i=$((i + 1))
    sleep 0.2
  done
) &
trap 'kill $! 2>/dev/null' EXIT
while read -r line; do
  echo "$line" >> "$log"
  case "$line" in
    *'"type":"speak"'*)
      id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
      echo "{\"type\":\"speaking\",\"id\":$id}"
      sleep 0.5
      echo "{\"type\":\"spoke\",\"id\":$id,\"interrupted\":false}" ;;
    *'"type":"shutdown"'*) exit 0 ;;
  esac
done
"#;

fn pactl(args: &[&str]) -> String {
    let out = Command::new("pactl").args(args).output().expect("pactl");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A plain 16-bit mono WAV of a quiet tone.
fn tone(path: &Path, secs: u32) {
    let rate = 48_000u32;
    let n = rate * secs;
    let mut b = Vec::with_capacity(44 + n as usize * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + n * 2).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(n * 2).to_le_bytes());
    for i in 0..n {
        let v = (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 8000.0;
        b.extend_from_slice(&(v as i16).to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// The test tone's volume, as a share of full.
fn tone_volume() -> Option<f32> {
    let v: Value = serde_json::from_str(&pactl(&["-f", "json", "list", "sink-inputs"])).ok()?;
    let s = v.as_array()?.iter().find(|s| s["properties"]["application.name"] == "paplay")?;
    let ch = s["volume"].as_object()?.values().next()?;
    Some(ch["value"].as_f64()? as f32 / 65536.0)
}

#[tokio::test]
#[ignore = "changes the default output; run on a test sound server with --ignored"]
async fn music_on_a_real_sound_server() {
    use std::os::unix::fs::PermissionsExt;
    let before = pactl(&["get-default-sink"]);
    assert!(!before.is_empty(), "no sound server");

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
    std::fs::create_dir_all(paths.config_file().parent().unwrap()).unwrap();
    // Settings from the version with echo cancellation still load.
    std::fs::write(paths.config_file(), "[voice]\nenabled = true\necho_cancel = true\n").unwrap();

    // An echo canceller that version left behind, as the default output.
    let source = format!("{before}.monitor");
    pactl(&[
        "load-module",
        "module-echo-cancel",
        "aec_method=webrtc",
        &format!("sink_master={before}"),
        &format!("source_master={source}"),
        "sink_name=hikari_ec_sink",
        "source_name=hikari_ec_source",
    ]);
    pactl(&["set-default-sink", "hikari_ec_sink"]);
    assert_eq!(pactl(&["get-default-sink"]), "hikari_ec_sink");
    let opts = Options {
        paths: paths.clone(),
        shell: false,
        shell_program: None,
        visible: Some(true),
        detect: false,
        network: false,
        voice: true,
        voice_program: Some(worker),
        schedule: false,
    };
    let handle = tokio::spawn(hikari_daemon::run(opts, None));
    let log = dir.path().join("requests.log");
    let read_log = || std::fs::read_to_string(&log).unwrap_or_default();

    // The old echo canceller goes, and the output it wrapped is the default again.
    let mut ok = false;
    for _ in 0..100 {
        if pactl(&["get-default-sink"]) == before && !pactl(&["list", "modules", "short"]).contains("hikari_ec_sink") {
            ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(ok, "default sink {}", pactl(&["get-default-sink"]));

    // Some music, then "Hikari": it goes down while Hikari listens and answers, then back up.
    let wav = dir.path().join("tone.wav");
    tone(&wav, 30);
    let mut player = Command::new("paplay").arg(&wav).spawn().expect("paplay");
    // The sound server may remember a volume for it from an earlier run.
    for _ in 0..50 {
        if tone_volume().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let v: Value = serde_json::from_str(&pactl(&["-f", "json", "list", "sink-inputs"])).unwrap();
    let index =
        v.as_array().unwrap().iter().find(|s| s["properties"]["application.name"] == "paplay").unwrap()["index"]
            .to_string();
    pactl(&["set-sink-input-volume", &index, "100%"]);
    let mut lowest = 1.0f32;
    let mut last: Option<f32> = None;
    let mut answered = false;
    // Every change fades: no two readings close together far apart.
    let mut biggest_jump = 0.0f32;
    let mut seen = Vec::new();
    for _ in 0..750 {
        if let Some(v) = tone_volume() {
            lowest = lowest.min(v);
            if let Some(l) = last {
                biggest_jump = biggest_jump.max((v - l).abs());
            }
            if seen.last() != Some(&v) {
                seen.push(v);
            }
            last = Some(v);
        }
        if read_log().contains(r#""type":"speak""#) {
            answered = true;
        }
        if answered && lowest < 0.45 && last.is_some_and(|v| v > 0.95) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(answered, "{}", read_log());
    assert!(lowest < 0.45 && lowest > 0.3, "turned down to {lowest}, not 0.4");
    assert!(last.is_some_and(|v| v > 0.95), "never turned back up ({last:?}); log:\n{}", read_log());
    assert!(biggest_jump < 0.3, "jumped by {biggest_jump}: {seen:?}");
    assert!(seen.len() > 10, "too few steps to be a fade: {seen:?}");
    eprintln!("volumes seen: {seen:?}");

    // With the music on, listening without the wake word stopped.
    let attend: Vec<String> =
        read_log().lines().filter(|l| l.contains(r#""type":"attend""#)).map(String::from).collect();
    assert!(attend.last().is_some_and(|l| l.contains(r#""on":false"#)), "{attend:?}");

    // Only the request that started with "Hikari" was answered: "pause the
    // music", heard without it, was taken for the music.
    let speaks: Vec<String> =
        read_log().lines().filter(|l| l.contains(r#""type":"speak""#)).map(String::from).collect();
    assert_eq!(speaks.len(), 1, "{speaks:?}");
    assert!(speaks[0].contains("It's"), "{speaks:?}");

    let Ok(Reply::Status(s)) = hikari_core::ipc::request(&paths.socket(), &Request::Status).await else { panic!() };
    assert!(s.music.contains("say \"Hikari\" first"), "{}", s.music);
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);

    let _ = hikari_core::ipc::request(&paths.socket(), &Request::Shutdown).await;
    tokio::time::timeout(Duration::from_secs(10), handle).await.unwrap().unwrap().unwrap();
    let _ = player.kill();
    let _ = player.wait();
    assert_eq!(pactl(&["get-default-sink"]), before);
}

/// Says "Hikari" and asks the time twice, about 7 s apart, with the speakers
/// heard playing all along.
const TWICE_WORKER: &str = r#"#!/bin/sh
log="$(dirname "$0")/requests.log"
echo '{"type":"ready","microphone":"fake","speaker":"fake","wake":true,"stt":"fake","tts":"fake"}'
(
  i=0
  while [ $i -lt 200 ]; do
    echo '{"type":"playback","level":0.6,"heard":0.04}'
    if [ $i -eq 15 ] || [ $i -eq 55 ]; then echo '{"type":"wake"}'; fi
    if [ $i -eq 25 ] || [ $i -eq 65 ]; then echo '{"type":"heard","text":"what time is it","answer":false}'; fi
    i=$((i + 1))
    sleep 0.2
  done
) &
trap 'kill $! 2>/dev/null' EXIT
while read -r line; do
  echo "$line" >> "$log"
  case "$line" in
    *'"type":"speak"'*)
      id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
      echo "{\"type\":\"speaking\",\"id\":$id}"
      sleep 0.5
      echo "{\"type\":\"spoke\",\"id\":$id,\"interrupted\":false}" ;;
    *'"type":"shutdown"'*) exit 0 ;;
  esac
done
"#;

/// Wait until `ok` holds for the tone's volume, up to `secs`.
async fn tone_until(secs: f32, ok: impl Fn(f32) -> bool) -> Option<f32> {
    let mut last = None;
    for _ in 0..(secs * 50.0) as u32 {
        last = tone_volume();
        if last.is_some_and(&ok) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    last
}

fn play(wav: &Path) -> std::process::Child {
    Command::new("paplay").arg(wav).spawn().expect("paplay")
}

#[tokio::test]
#[ignore = "plays into the default output; run on a test sound server with --ignored"]
async fn a_player_that_replaces_its_stream_is_not_left_turned_down() {
    use std::os::unix::fs::PermissionsExt;
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("hikari_daemon=debug"))
        .with_test_writer()
        .try_init();
    assert!(!pactl(&["get-default-sink"]).is_empty(), "no sound server");
    let dir = tempfile::tempdir().unwrap();
    let worker = dir.path().join("fake-voice");
    std::fs::write(&worker, TWICE_WORKER).unwrap();
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = dir.path().display().to_string();
    let runtime = dir.path().join("run").display().to_string();
    let paths = Paths::from_env(|k| match k {
        "HOME" => Some(home.clone()),
        "XDG_RUNTIME_DIR" => Some(runtime.clone()),
        _ => None,
    });
    std::fs::create_dir_all(paths.config_file().parent().unwrap()).unwrap();
    std::fs::write(paths.config_file(), "[voice]\nenabled = true\n").unwrap();
    let wav = dir.path().join("tone.wav");
    tone(&wav, 40);
    let mut player = play(&wav);
    assert!(tone_until(2.0, |_| true).await.is_some());
    let v: Value = serde_json::from_str(&pactl(&["-f", "json", "list", "sink-inputs"])).unwrap();
    let index =
        v.as_array().unwrap().iter().find(|s| s["properties"]["application.name"] == "paplay").unwrap()["index"]
            .to_string();
    pactl(&["set-sink-input-volume", &index, "100%"]);

    let opts = Options {
        paths: paths.clone(),
        shell: false,
        shell_program: None,
        visible: Some(true),
        detect: false,
        network: false,
        voice: true,
        voice_program: Some(worker),
        schedule: false,
    };
    let handle = tokio::spawn(hikari_daemon::run(opts, None));

    // "Hikari": turned down. The player then swaps its stream for a new one,
    // as Spotify does at each song; the sound server starts it low.
    let low = tone_until(6.0, |v| v < 0.45).await;
    assert!(low.is_some_and(|v| v < 0.45), "not turned down: {low:?}");
    let _ = player.kill();
    let _ = player.wait();
    let mut player = play(&wav);
    let started = tone_until(2.0, |_| true).await;
    assert!(started.is_some_and(|v| v < 0.95), "the new stream didn't start low: {started:?}");
    // When Hikari has answered, the new stream comes back up.
    let up = tone_until(6.0, |v| v > 0.97).await;
    assert!(up.is_some_and(|v| v > 0.97), "left turned down: {up:?}");

    // The player then puts back the volume it remembers, the one Hikari had
    // it at (Spotify can, at its next song): Hikari puts it right again.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let v: Value = serde_json::from_str(&pactl(&["-f", "json", "list", "sink-inputs"])).unwrap();
    let index =
        v.as_array().unwrap().iter().find(|s| s["properties"]["application.name"] == "paplay").unwrap()["index"]
            .to_string();
    pactl(&["set-sink-input-volume", &index, "40%"]);
    assert!(tone_until(0.5, |v| v < 0.45).await.is_some_and(|v| v < 0.45));
    let up = tone_until(3.0, |v| v > 0.97).await;
    assert!(up.is_some_and(|v| v > 0.97), "left where the player put it: {up:?}");

    // "Hikari" again, and the player stops while it is down: nothing to put
    // back then, but its next stream, starting low, is put right.
    let low = tone_until(8.0, |v| v < 0.45).await;
    assert!(low.is_some_and(|v| v < 0.45), "not turned down the second time: {low:?}");
    let _ = player.kill();
    let _ = player.wait();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let mut player = play(&wav);
    let up = tone_until(4.0, |v| v > 0.97).await;
    assert!(up.is_some_and(|v| v > 0.97), "the next stream was left turned down: {up:?}");

    let _ = hikari_core::ipc::request(&paths.socket(), &Request::Shutdown).await;
    tokio::time::timeout(Duration::from_secs(10), handle).await.unwrap().unwrap().unwrap();
    let _ = player.kill();
    let _ = player.wait();
}
