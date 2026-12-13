//! The sound server, through `pactl`: which streams are playing, whether the
//! output is headphones, turning streams down and back up, and the echo
//! canceller. Works with PulseAudio and with PipeWire's PulseAudio server.
//!
//! The parsing is kept apart from running `pactl`, so it is tested with
//! captured output.

use serde_json::Value;
use tokio::process::Command;

/// The echo canceller's devices.
pub const EC_SINK: &str = "hikari_ec_sink";
pub const EC_SOURCE: &str = "hikari_ec_source";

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
            Some(Stream {
                index: s["index"].as_u64()? as u32,
                app,
                corked: s["corked"].as_bool().unwrap_or(false),
                volume,
            })
        })
        .collect()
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

#[derive(Debug, Clone, PartialEq)]
pub struct Sink {
    pub name: String,
    pub description: String,
    pub headphones: bool,
}

/// Whether a sink plays into headphones: its active port is a headphone
/// port, or it is a Bluetooth headset or headphones.
fn is_headphones(s: &Value) -> bool {
    let props = &s["properties"];
    let form = props["device.form_factor"].as_str().unwrap_or("");
    if matches!(form, "headphone" | "headset" | "hands-free") {
        return true;
    }
    let active = s["active_port"].as_str().unwrap_or("");
    let port_says = s["ports"].as_array().is_some_and(|ports| {
        ports.iter().any(|p| {
            p["name"].as_str() == Some(active)
                && (p["type"]
                    .as_str()
                    .is_some_and(|t| t.eq_ignore_ascii_case("headphones") || t.eq_ignore_ascii_case("headset"))
                    || p["name"].as_str().is_some_and(|n| n.contains("headphone")))
        })
    });
    port_says || active.contains("headphone")
}

pub fn parse_sinks(v: &Value) -> Vec<Sink> {
    v.as_array()
        .map(|list| {
            list.iter()
                .filter_map(|s| {
                    Some(Sink {
                        name: s["name"].as_str()?.to_string(),
                        description: s["description"].as_str().unwrap_or("").to_string(),
                        headphones: is_headphones(s),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub async fn sinks() -> Result<Vec<Sink>, String> {
    Ok(parse_sinks(&pactl_json(&["list", "sinks"]).await?))
}

pub async fn default_sink() -> Result<String, String> {
    Ok(pactl(&["get-default-sink"]).await?.trim().to_string())
}

pub async fn default_source() -> Result<String, String> {
    Ok(pactl(&["get-default-source"]).await?.trim().to_string())
}

pub async fn set_default_sink(name: &str) -> Result<(), String> {
    pactl(&["set-default-sink", name]).await.map(drop)
}

// ---------------------------------------------------------------------------
// The echo canceller

/// Hikari's echo canceller, if loaded: its module index and the output and
/// microphone it wraps.
#[derive(Debug, Clone, PartialEq)]
pub struct EchoCancel {
    pub module: u32,
    pub sink_master: String,
    pub source_master: String,
}

/// Find Hikari's echo canceller in `pactl list modules short`.
pub fn parse_echo_cancel(short: &str) -> Option<EchoCancel> {
    short.lines().find_map(|line| {
        let mut cols = line.split('\t');
        let module = cols.next()?.trim().parse().ok()?;
        if cols.next()? != "module-echo-cancel" {
            return None;
        }
        let args = cols.next().unwrap_or("");
        if !args.contains(&format!("sink_name={EC_SINK}")) {
            return None;
        }
        let arg =
            |key: &str| args.split_whitespace().find_map(|a| a.strip_prefix(&format!("{key}="))).map(str::to_string);
        Some(EchoCancel {
            module,
            sink_master: arg("sink_master")?,
            source_master: arg("source_master").unwrap_or_default(),
        })
    })
}

pub async fn echo_cancel() -> Result<Option<EchoCancel>, String> {
    Ok(parse_echo_cancel(&pactl(&["list", "modules", "short"]).await?))
}

/// The arguments for loading the echo canceller around these devices.
///
/// Noise suppression is turned off: tested on PipeWire 1.0, it took the
/// speaker's voice down a further 10 dB whenever music played as well, and
/// Hikari levels its own recordings anyway. The music itself is removed
/// either way.
pub fn echo_cancel_args(sink_master: &str, source_master: &str, sink_label: &str) -> Vec<String> {
    let quote = |s: &str| s.replace(['"', '\''], "");
    vec![
        "module-echo-cancel".into(),
        "aec_method=webrtc".into(),
        "aec_args='webrtc.noise_suppression=false'".into(),
        format!("sink_master={sink_master}"),
        format!("source_master={source_master}"),
        format!("sink_name={EC_SINK}"),
        format!("source_name={EC_SOURCE}"),
        format!("sink_properties='device.description=\"{} (Hikari echo cancel)\"'", quote(sink_label)),
        "source_properties='device.description=\"Microphone for Hikari (echo cancelled)\"'".into(),
    ]
}

pub async fn load_echo_cancel(sink_master: &str, source_master: &str, sink_label: &str) -> Result<u32, String> {
    let args = echo_cancel_args(sink_master, source_master, sink_label);
    let mut all = vec!["load-module"];
    all.extend(args.iter().map(String::as_str));
    pactl(&all).await?.trim().parse().map_err(|_| "the echo canceller didn't load".to_string())
}

pub async fn unload_module(index: u32) -> Result<(), String> {
    pactl(&["unload-module", &index.to_string()]).await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn streams_leave_out_hikari_and_internal_ones() {
        let v = json!([
            { "index": 7, "corked": false, "properties": { "application.name": "Spotify" },
              "volume": { "front-left": { "value": 65536 }, "front-right": { "value": 52429 } } },
            { "index": 8, "corked": false, "properties": { "application.name": "Hikari" }, "volume": {} },
            { "index": 9, "corked": false, "properties": { "node.name": "echo-cancel-playback-12" }, "volume": {} },
            { "index": 10, "corked": true, "properties": { "application.name": "Firefox" },
              "volume": { "mono": { "value": 32768 } } }
        ]);
        let s = parse_streams(&v);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0], Stream { index: 7, app: "Spotify".into(), corked: false, volume: vec![65536, 52429] });
        assert!(s[1].corked);
    }

    #[test]
    fn headphones_are_recognised() {
        let v = json!([
            { "name": "alsa_output.pci.analog-stereo", "description": "Speakers", "active_port": "analog-output-speaker",
              "ports": [ { "name": "analog-output-speaker", "type": "Speaker" }, { "name": "analog-output-headphones", "type": "Headphones" } ],
              "properties": {} },
            { "name": "alsa_output.usb", "description": "USB", "active_port": "analog-output-headphones",
              "ports": [ { "name": "analog-output-headphones", "type": "Headphones" } ], "properties": {} },
            { "name": "bluez_output.AA", "description": "Buds", "active_port": null, "ports": [],
              "properties": { "device.form_factor": "headphone" } }
        ]);
        let s = parse_sinks(&v);
        assert_eq!(s.iter().map(|s| s.headphones).collect::<Vec<_>>(), [false, true, true]);
    }

    #[test]
    fn finds_the_echo_canceller() {
        let short = "536870913\tmodule-null-sink\tsink_name=speakers\n\
                     536870915\tmodule-echo-cancel\taec_method=webrtc aec_args='webrtc.noise_suppression=false' sink_master=alsa_output.pci source_master=alsa_input.pci sink_name=hikari_ec_sink source_name=hikari_ec_source\n";
        assert_eq!(
            parse_echo_cancel(short),
            Some(EchoCancel {
                module: 536870915,
                sink_master: "alsa_output.pci".into(),
                source_master: "alsa_input.pci".into()
            })
        );
        assert_eq!(parse_echo_cancel("1\tmodule-echo-cancel\tsink_name=other sink_master=x\n"), None);
        let args = echo_cancel_args("out", "in", "Speakers \"A\"");
        assert!(
            args.contains(&"sink_properties='device.description=\"Speakers A (Hikari echo cancel)\"'".to_string()),
            "{args:?}"
        );
    }
}
