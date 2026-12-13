//! The sound server, through `pactl`: which streams are playing, whether the
//! and turning streams down and back up. Works with PulseAudio and with PipeWire's PulseAudio server.
//!
//! The parsing is kept apart from running `pactl`, so it is tested with
//! captured output.

use serde_json::Value;
use tokio::process::Command;

/// The output an earlier version's echo canceller made.
const OLD_EC_SINK: &str = "hikari_ec_sink";

async fn pactl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("pactl").args(args).kill_on_drop(true).output().await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "pactl isn't installed (it comes with pulseaudio-utils)".to_string()
        } else {
            e.to_string()
        }
    })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("pactl {} failed", args.join(" ")) } else { err })
    }
}

async fn pactl_json(args: &[&str]) -> Result<Value, String> {
    let mut all = vec!["-f", "json"];
    all.extend_from_slice(args);
    let text = pactl(&all).await?;
    serde_json::from_str(&text).map_err(|e| format!("unexpected pactl output: {e}"))
}

// ---------------------------------------------------------------------------
// Streams

/// A stream playing into an output.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub index: u32,
    pub app: String,
    /// The program playing it (`application.process.binary`), if known.
    pub binary: String,
    pub corked: bool,
    /// Raw volume per channel (65536 is 100%).
    pub volume: Vec<u32>,
}

/// Streams that belong to apps, leaving out Hikari's own voice and the sound
/// server's internal ones (echo canceller, loopbacks), which have no app.
pub fn parse_streams(v: &Value) -> Vec<Stream> {
    let Some(list) = v.as_array() else { return Vec::new() };
    list.iter()
        .filter_map(|s| {
            let props = &s["properties"];
            let app = props["application.name"].as_str()?.to_string();
            if app == "Hikari" || props["application.process.binary"].as_str() == Some("hikari-voice") {
                return None;
            }
            let node = props["node.name"].as_str().unwrap_or("");
            if node.starts_with("echo-cancel") || node.starts_with("loopback") || node.contains("hikari_ec") {
                return None;
            }
            let volume: Vec<u32> = s["volume"]
                .as_object()
                .map(|o| o.values().filter_map(|c| c["value"].as_u64().map(|v| v as u32)).collect())
                .unwrap_or_default();
            let binary = props["application.process.binary"].as_str().unwrap_or("").to_string();
            Some(Stream {
                index: s["index"].as_u64()? as u32,
                app,
                binary,
                corked: s["corked"].as_bool().unwrap_or(false),
                volume,
            })
        })
        .collect()
}

impl Stream {
    /// Which app it is, the same for every stream the app opens: its program
    /// if known, else its name, ignoring case.
    pub fn key(&self) -> String {
        if self.binary.is_empty() { self.app.to_lowercase() } else { self.binary.to_lowercase() }
    }
}

pub async fn streams() -> Result<Vec<Stream>, String> {
    Ok(parse_streams(&pactl_json(&["list", "sink-inputs"]).await?))
}

pub async fn set_volume(index: u32, volume: &[u32]) -> Result<(), String> {
    let idx = index.to_string();
    let values: Vec<String> = volume.iter().map(u32::to_string).collect();
    let mut args = vec!["set-sink-input-volume", idx.as_str()];
    args.extend(values.iter().map(String::as_str));
    pactl(&args).await.map(drop)
}

// ---------------------------------------------------------------------------
// Outputs

pub async fn default_sink() -> Result<String, String> {
    Ok(pactl(&["get-default-sink"]).await?.trim().to_string())
}

pub async fn set_default_sink(name: &str) -> Result<(), String> {
    pactl(&["set-default-sink", name]).await.map(drop)
}

// ---------------------------------------------------------------------------
// Left over from earlier versions

/// An echo canceller an earlier version of Hikari loaded: its module and the
/// output it wrapped.
#[derive(Debug, Clone, PartialEq)]
pub struct OldEchoCancel {
    pub module: u32,
    pub sink_master: String,
}

/// Find it in `pactl list modules short`.
pub fn parse_old_echo_cancel(short: &str) -> Option<OldEchoCancel> {
    short.lines().find_map(|line| {
        let mut cols = line.split('\t');
        let module = cols.next()?.trim().parse().ok()?;
        if cols.next()? != "module-echo-cancel" {
            return None;
        }
        let args = cols.next().unwrap_or("");
        if !args.contains(&format!("sink_name={OLD_EC_SINK}")) {
            return None;
        }
        let sink_master = args.split_whitespace().find_map(|a| a.strip_prefix("sink_master="))?.to_string();
        Some(OldEchoCancel { module, sink_master })
    })
}

/// Take it away, putting the output it wrapped back as the default.
pub async fn remove_old_echo_cancel() {
    let Ok(Some(ec)) = pactl(&["list", "modules", "short"]).await.map(|s| parse_old_echo_cancel(&s)) else { return };
    if default_sink().await.is_ok_and(|d| d == OLD_EC_SINK) {
        let _ = set_default_sink(&ec.sink_master).await;
    }
    match pactl(&["unload-module", &ec.module.to_string()]).await {
        Ok(_) => {
            tracing::info!("removed the echo canceller an earlier version left; output back on {}", ec.sink_master);
        }
        Err(e) => tracing::warn!("couldn't remove an old echo canceller: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn streams_leave_out_hikari_and_internal_ones() {
        let v = json!([
            { "index": 7, "corked": false,
              "properties": { "application.name": "Spotify", "application.process.binary": "spotify" },
              "volume": { "front-left": { "value": 65536 }, "front-right": { "value": 52429 } } },
            { "index": 8, "corked": false, "properties": { "application.name": "Hikari" }, "volume": {} },
            { "index": 9, "corked": false, "properties": { "node.name": "echo-cancel-playback-12" }, "volume": {} },
            { "index": 10, "corked": true, "properties": { "application.name": "Firefox" },
              "volume": { "mono": { "value": 32768 } } }
        ]);
        let s = parse_streams(&v);
        assert_eq!(s.len(), 2);
        assert_eq!(
            s[0],
            Stream {
                index: 7,
                app: "Spotify".into(),
                binary: "spotify".into(),
                corked: false,
                volume: vec![65536, 52429]
            }
        );
        assert_eq!(s[0].key(), "spotify");
        assert!(s[1].corked);
        assert_eq!(s[1].key(), "firefox");
    }

    #[test]
    fn finds_an_old_echo_canceller() {
        let short = "536870913\tmodule-null-sink\tsink_name=speakers\n\
                     536870915\tmodule-echo-cancel\taec_method=webrtc aec_args='webrtc.noise_suppression=false' sink_master=alsa_output.pci source_master=alsa_input.pci sink_name=hikari_ec_sink source_name=hikari_ec_source\n";
        assert_eq!(
            parse_old_echo_cancel(short),
            Some(OldEchoCancel { module: 536870915, sink_master: "alsa_output.pci".into() })
        );
        // Someone else's is left alone.
        assert_eq!(parse_old_echo_cancel("1\tmodule-echo-cancel\tsink_name=other sink_master=x\n"), None);
    }
}
