//! Output volume and microphone mute, through whichever tool this system has:
//! `wpctl` (PipeWire), `pactl` (PulseAudio or pipewire-pulse) or `amixer` (ALSA).

use crate::util::{run, which};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Wpctl,
    Pactl,
    Amixer,
}

fn tool() -> Option<Tool> {
    if which("wpctl").is_some()
        && std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("pipewire-0").exists())
    {
        Some(Tool::Wpctl)
    } else if which("pactl").is_some() {
        Some(Tool::Pactl)
    } else if which("amixer").is_some() {
        Some(Tool::Amixer)
    } else {
        None
    }
}

const NO_TOOL: &str = "I can't change the volume: none of wpctl, pactl or amixer is installed";

/// Volume as a percentage, and whether it is muted.
pub async fn volume() -> Result<(f64, bool), String> {
    match tool().ok_or(NO_TOOL)? {
        Tool::Wpctl => parse_wpctl(&run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]).await?),
        Tool::Pactl => {
            let v = run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]).await?;
            let m = run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).await?;
            Ok((parse_percent(&v).ok_or("could not read the volume")?, m.contains("yes")))
        }
        Tool::Amixer => {
            let out = run("amixer", &["-M", "get", "Master"]).await?;
            Ok((parse_percent(&out).ok_or("could not read the volume")?, out.contains("[off]")))
        }
    }
}

/// Set the volume to `percent` (0–100) and unmute.
pub async fn set_volume(percent: f64) -> Result<(), String> {
    let p = percent.clamp(0.0, 100.0).round();
    match tool().ok_or(NO_TOOL)? {
        Tool::Wpctl => {
            run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", p / 100.0)]).await?;
            run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]).await?;
        }
        Tool::Pactl => {
            run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{p}%")]).await?;
            run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"]).await?;
        }
        Tool::Amixer => {
            run("amixer", &["-q", "-M", "set", "Master", &format!("{p}%"), "unmute"]).await?;
        }
    }
    Ok(())
}

/// Change the volume by `delta` percentage points; returns the new level.
pub async fn change_volume(delta: f64) -> Result<f64, String> {
    let (now, _) = volume().await?;
    let target = (now + delta).clamp(0.0, 100.0);
    set_volume(target).await?;
    Ok(target)
}

pub async fn set_mute(muted: bool) -> Result<(), String> {
    let flag = if muted { "1" } else { "0" };
    match tool().ok_or(NO_TOOL)? {
        Tool::Wpctl => run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", flag]).await.map(drop),
        Tool::Pactl => run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", flag]).await.map(drop),
        Tool::Amixer => run("amixer", &["-q", "set", "Master", if muted { "mute" } else { "unmute" }]).await.map(drop),
    }
}

pub async fn set_mic_mute(muted: bool) -> Result<(), String> {
    let flag = if muted { "1" } else { "0" };
    match tool().ok_or(NO_TOOL)? {
        Tool::Wpctl => run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", flag]).await.map(drop),
        Tool::Pactl => run("pactl", &["set-source-mute", "@DEFAULT_SOURCE@", flag]).await.map(drop),
        Tool::Amixer => run("amixer", &["-q", "set", "Capture", if muted { "nocap" } else { "cap" }]).await.map(drop),
    }
}

/// "Volume: 0.40 [MUTED]"
fn parse_wpctl(out: &str) -> Result<(f64, bool), String> {
    let v: f64 = out
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("could not read the volume from \"{}\"", out.trim()))?;
    Ok(((v * 100.0).round(), out.contains("MUTED")))
}

/// The first "NN%" in a line of output.
fn parse_percent(out: &str) -> Option<f64> {
    out.split(|c: char| c.is_whitespace() || c == '[' || c == ']' || c == '/')
        .find_map(|w| w.strip_suffix('%').and_then(|n| n.parse::<f64>().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing() {
        assert_eq!(parse_wpctl("Volume: 0.40\n").unwrap(), (40.0, false));
        assert_eq!(parse_wpctl("Volume: 0.25 [MUTED]\n").unwrap(), (25.0, true));
        let pactl = "Volume: front-left: 26214 /  40% / -23.88 dB,   front-right: 26214 /  40% / -23.88 dB\n";
        assert_eq!(parse_percent(pactl), Some(40.0));
        let amixer = "  Front Left: Playback 26 [41%] [-30.00dB] [on]\n";
        assert_eq!(parse_percent(amixer), Some(41.0));
    }
}
