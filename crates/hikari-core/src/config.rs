//! `~/.config/hikari/hikari.toml`: Hikari's own settings.
//!
//! Every key is optional; anything left out keeps its default. Unknown keys are
//! reported (so typos are visible in `hikari status`) and otherwise ignored.

use crate::layered;
use serde::{Deserialize, Serialize};
use std::path::Path;
use toml::Table;

/// All settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub ui: UiConfig,
    pub voice: VoiceConfig,
    pub spotify: SpotifyConfig,
    pub welcome_home: WelcomeHomeConfig,
    pub today: TodayConfig,
    pub boot: BootConfig,
}

/// The boot sequence (`~/.config/hikari/boot.toml`, or the built-in one).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BootConfig {
    /// When it plays: "startup" (the first time Hikari starts after the
    /// computer does), "daily" (the first start each day), "always" (every
    /// time Hikari starts) or "never". `hikari boot --preview` plays it any time.
    pub when: String,
    /// Play its sounds.
    pub sound: bool,
    /// Speak its words aloud (they are shown either way).
    pub speak: bool,
}

impl Default for BootConfig {
    fn default() -> Self {
        Self { when: "startup".into(), sound: true, speak: true }
    }
}

/// When the boot sequence plays.
pub const BOOT_WHEN: &[&str] = &["startup", "daily", "always", "never"];

/// The Today dashboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodayConfig {
    /// Fetch Wikipedia's daily feed (news, on this day, most read) once a
    /// day while a Today widget is on screen. Nothing personal is sent.
    pub online: bool,
    /// The Wikipedia to read, e.g. "en" or "de"; empty follows your
    /// language, falling back to English where Wikipedia has no feed.
    pub language: String,
    /// Keep a log of your day (what you asked, what played, timers and
    /// monitors) for the "your day" widget; kept on this computer for 14 days.
    pub log: bool,
}

impl Default for TodayConfig {
    fn default() -> Self {
        Self { online: true, language: String::new(), log: true }
    }
}

/// Playing music on Spotify by voice (needs Spotify Premium and a one-time
/// `hikari spotify login`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpotifyConfig {
    pub enabled: bool,
    /// The Client ID of your app at developer.spotify.com. `hikari spotify
    /// login` asks for it and remembers it, so this is optional.
    pub client_id: String,
    /// Where to play: "auto" (what is already playing, else this computer,
    /// else any device), or part of a device's name, such as "kitchen".
    pub device: String,
    /// Start the Spotify app when no device is available to play on.
    pub open_app: bool,
    /// Keep the app's window out of sight when Hikari starts it: it is
    /// minimised as soon as it appears (X11 only), and the music just starts.
    pub hide_app: bool,
}

impl Default for SpotifyConfig {
    fn default() -> Self {
        Self { enabled: true, client_id: String::new(), device: "auto".into(), open_app: true, hide_app: true }
    }
}

/// The "wake up, daddy's home" greeting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WelcomeHomeConfig {
    pub enabled: bool,
    /// What Hikari says, line by line.
    pub lines: Vec<String>,
    /// The song to play on Spotify afterwards, as you would ask for it
    /// ("Song by Artist") or a Spotify link; empty plays nothing.
    pub song: String,
}

impl Default for WelcomeHomeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            lines: [
                "Good to have you back. Bringing everything online.",
                "Displays awake. Voice link clear. Every system is green.",
                "I kept the lights warm while you were out.",
            ]
            .map(String::from)
            .to_vec(),
            song: String::new(),
        }
    }
}

/// How the HUD looks and behaves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// Theme id: `hikari`, `crimson-forge`, `arctic`, `phosphor` or a file in `themes/`.
    pub theme: String,
    /// Which monitor shows the HUD: `cursor` (the one the mouse pointer is on when
    /// it opens), `primary`, `internal`, `external`, a monitor id from
    /// `hikari doctor`, or a connector name such as `DP-1`.
    pub monitor: String,
    /// Show the HUD when Hikari starts.
    pub show_on_start: bool,
    /// Turn off rotation, breathing and transitions.
    pub reduced_motion: bool,
    /// Frame rate for idle micro-motion (rings turning, glow breathing).
    pub idle_fps: u32,
    /// Idle frame rate on battery power.
    pub battery_fps: u32,
    /// Frame rate while something is changing (listening, transitions).
    pub active_fps: u32,
    /// Glass opacity, overriding the theme's (0 to 1).
    pub opacity: Option<f32>,
    /// Show seconds on the clock.
    pub clock_seconds: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: crate::theme::DEFAULT_THEME.into(),
            monitor: "cursor".into(),
            show_on_start: true,
            reduced_motion: false,
            idle_fps: 20,
            battery_fps: 10,
            active_fps: 60,
            opacity: None,
            clock_seconds: true,
        }
    }
}

/// Listening and speaking.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    /// Listen for the wake word and speak replies. Off: typed commands only.
    pub enabled: bool,
    /// Microphone: `auto` (the system default input) or a PulseAudio/PipeWire
    /// source name from `hikari mics`, or an ALSA device such as `hw:1,0`.
    pub microphone: String,
    /// Speaker: `auto` (the system default output) or a sink or ALSA device name.
    pub speaker: String,
    /// How readily the wake word fires, from 0 (strict) to 1 (eager).
    pub wake_sensitivity: f32,
    /// While the HUD is showing, treat everything said as a request, with no
    /// need for the wake word.
    pub listen_while_visible: bool,
    /// Speech recognition model: `auto` or a folder name under
    /// `~/.local/share/hikari/voice/stt`, such as `moonshine-base-en`.
    pub stt_model: String,
    /// Voice for replies: `auto` (the British male voice when installed), a
    /// folder name under `~/.local/share/hikari/voice/tts`, or part of one
    /// (`alan`, `ryan`, `alba`).
    pub tts_voice: String,
    /// Speaking speed; 1 is the voice's own pace, 1.2 is a fifth faster.
    pub speech_rate: f32,
    /// The pause between sentences, in milliseconds.
    pub sentence_pause_ms: u32,
    /// Speak replies aloud (captions are always shown).
    pub speak_replies: bool,
    /// Pause, in milliseconds, that ends a request.
    pub end_silence_ms: u32,
    /// Longest request, in seconds.
    pub max_request_s: f32,
    /// How long to wait for an answer to a yes/no question, in seconds.
    pub answer_window_s: f32,
    /// Unload the speech models after this many idle seconds (0 keeps them loaded).
    pub unload_after_s: u32,
    /// Threads for the speech models (0 picks for this CPU).
    pub threads: u32,
    /// While Hikari listens, music on the speakers is turned down to this
    /// share of its volume. The mixer's scale is steep: 0.5 is about 18 dB
    /// down, 0.4 about 24 dB, 0.2 about 42 dB and 0.1 about 60 dB
    /// (inaudible). 1 leaves it alone, 0 pauses it.
    pub duck_music: f32,
    /// The music's share of its volume while Hikari speaks: a little louder
    /// than while it listens. It goes back up as soon as Hikari finishes.
    pub duck_music_speaking: f32,
    /// How long each change of the music's volume takes, in milliseconds:
    /// it fades rather than jumps. 0 changes it at once.
    pub duck_fade_ms: u32,
    /// The wake word's sensitivity while music plays on the speakers, lower
    /// than usual so a lyric is less likely to wake Hikari.
    pub music_wake_sensitivity: f32,
    /// Two claps wake Hikari, like saying its name (while the HUD is hidden).
    pub double_clap: bool,
    /// How readily two claps are heard, 0 to 1: higher hears softer claps
    /// and claps over more noise, but may take a sharp knock for one.
    pub clap_sensitivity: f32,
    /// What two claps do while the HUD is showing: a request, as you would
    /// say it. Empty: nothing.
    pub double_clap_visible: String,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            microphone: "auto".into(),
            speaker: "auto".into(),
            wake_sensitivity: 0.65,
            listen_while_visible: true,
            stt_model: "auto".into(),
            tts_voice: "auto".into(),
            speech_rate: 1.3,
            sentence_pause_ms: 220,
            speak_replies: true,
            end_silence_ms: 800,
            max_request_s: 12.0,
            answer_window_s: 6.0,
            unload_after_s: 300,
            threads: 0,
            duck_music: 0.4,
            duck_music_speaking: 0.6,
            duck_fade_ms: 400,
            music_wake_sensitivity: 0.45,
            double_clap: true,
            clap_sensitivity: 0.6,
            double_clap_visible: "play Should I Stay or Should I Go - Remastered by The Clash".into(),
        }
    }
}

/// The result of reading the config file.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub config: Config,
    /// Unknown keys and other problems; the affected settings keep their defaults.
    pub warnings: Vec<String>,
}

/// Settings earlier versions had, ignored without a warning.
const RETIRED: &[&str] = &["voice.echo_cancel"];

impl Config {
    /// Parse config text. Never fails: problems become warnings.
    pub fn parse(text: &str) -> Loaded {
        let table: Table = match toml::from_str(text) {
            Ok(t) => t,
            Err(e) => return Loaded { config: Config::default(), warnings: vec![format!("hikari.toml: {e}")] },
        };
        match layered::apply(&Config::default(), &table) {
            Ok(l) => {
                let mut config = l.value;
                let mut warnings: Vec<String> = l
                    .unknown
                    .iter()
                    .filter(|k| !RETIRED.contains(&k.as_str()))
                    .map(|k| format!("hikari.toml: unknown setting `{k}` was ignored"))
                    .collect();
                warnings.extend(config.sanitize());
                Loaded { config, warnings }
            }
            Err(e) => Loaded { config: Config::default(), warnings: vec![format!("hikari.toml: {e}")] },
        }
    }

    /// Read `path`; a missing file gives the defaults with no warnings.
    pub fn load(path: &Path) -> Loaded {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Loaded::default(),
            Err(e) => Loaded { config: Config::default(), warnings: vec![format!("{}: {e}", path.display())] },
        }
    }

    /// Clamp out-of-range values, returning a warning for each.
    fn sanitize(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        let ui = &mut self.ui;
        for (name, value, lo, hi) in [
            ("idle_fps", &mut ui.idle_fps, 1, 240),
            ("battery_fps", &mut ui.battery_fps, 1, 240),
            ("active_fps", &mut ui.active_fps, 1, 240),
        ] {
            if !(lo..=hi).contains(value) {
                let clamped = (*value).clamp(lo, hi);
                warnings.push(format!("hikari.toml: ui.{name} = {value} is out of range; using {clamped}"));
                *value = clamped;
            }
        }
        if !BOOT_WHEN.contains(&self.boot.when.as_str()) {
            warnings.push(format!(
                "hikari.toml: boot.when = \"{}\" should be one of {}; using \"startup\"",
                self.boot.when,
                BOOT_WHEN.join(", ")
            ));
            self.boot.when = "startup".into();
        }
        if let Some(o) = ui.opacity.filter(|o| !(0.0..=1.0).contains(o)) {
            warnings.push(format!("hikari.toml: ui.opacity = {o} must be between 0 and 1; using the theme's"));
            ui.opacity = None;
        }
        let v = &mut self.voice;
        for (name, value, lo, hi) in [
            ("wake_sensitivity", &mut v.wake_sensitivity, 0.0, 1.0),
            ("speech_rate", &mut v.speech_rate, 0.5, 2.0),
            ("max_request_s", &mut v.max_request_s, 3.0, 60.0),
            ("answer_window_s", &mut v.answer_window_s, 2.0, 30.0),
            ("duck_music", &mut v.duck_music, 0.0, 1.0),
            ("duck_music_speaking", &mut v.duck_music_speaking, 0.0, 1.0),
            ("music_wake_sensitivity", &mut v.music_wake_sensitivity, 0.0, 1.0),
            ("clap_sensitivity", &mut v.clap_sensitivity, 0.0, 1.0),
        ] {
            if !(lo..=hi).contains(value) {
                let clamped = value.clamp(lo, hi);
                warnings.push(format!("hikari.toml: voice.{name} = {value} is out of range; using {clamped}"));
                *value = clamped;
            }
        }
        if v.duck_fade_ms > 3000 {
            warnings.push(format!("hikari.toml: voice.duck_fade_ms = {} is out of range; using 3000", v.duck_fade_ms));
            v.duck_fade_ms = 3000;
        }
        if v.sentence_pause_ms > 2000 {
            warnings.push(format!(
                "hikari.toml: voice.sentence_pause_ms = {} is out of range; using 2000",
                v.sentence_pause_ms
            ));
            v.sentence_pause_ms = 2000;
        }
        if !(200..=3000).contains(&v.end_silence_ms) {
            let clamped = v.end_silence_ms.clamp(200, 3000);
            warnings.push(format!(
                "hikari.toml: voice.end_silence_ms = {} is out of range; using {clamped}",
                v.end_silence_ms
            ));
            v.end_silence_ms = clamped;
        }
        warnings
    }
}

/// Set one dotted key (e.g. `ui.theme`) in a config file, keeping its comments
/// and layout. Creates the file if needed.
pub fn set_value(path: &Path, key: &str, value: impl Into<toml_edit::Value>) -> std::io::Result<()> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut doc: toml_edit::DocumentMut =
        text.parse().map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut parts: Vec<&str> = key.split('.').collect();
    let last = parts.pop().unwrap_or(key);
    let mut table = doc.as_table_mut();
    for part in parts {
        let item = table.entry(part).or_insert_with(toml_edit::table);
        table = item
            .as_table_mut()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("`{part}` is not a table")))?;
    }
    table[last] = toml_edit::value(value);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, doc.to_string())?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        let l = Config::parse("");
        assert_eq!(l.config, Config::default());
        assert!(l.warnings.is_empty());
    }

    #[test]
    fn partial_settings_layer_on_defaults() {
        let l = Config::parse("[ui]\ntheme = \"arctic\"\nidle_fps = 20\n");
        assert_eq!(l.config.ui.theme, "arctic");
        assert_eq!(l.config.ui.idle_fps, 20);
        assert_eq!(l.config.ui.battery_fps, 10);
        assert!(l.warnings.is_empty());
    }

    #[test]
    fn typos_and_bad_values_warn() {
        let l = Config::parse("[ui]\nthem = \"arctic\"\nidle_fps = 0\nopacity = 4.0\n");
        assert_eq!(l.config.ui.theme, "hikari");
        assert_eq!(l.config.ui.idle_fps, 1);
        assert_eq!(l.config.ui.opacity, None);
        assert_eq!(l.warnings.len(), 3, "{:?}", l.warnings);
        assert!(l.warnings[0].contains("ui.them"));
    }

    #[test]
    fn retired_settings_are_ignored_quietly() {
        let l = Config::parse("[voice]\necho_cancel = true\n");
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    }

    #[test]
    fn voice_settings_parse_and_clamp() {
        let l = Config::parse("[voice]\nmicrophone = \"hw:1,0\"\nspeech_rate = 9.0\n");
        assert_eq!(l.config.voice.microphone, "hw:1,0");
        assert_eq!(l.config.voice.speech_rate, 2.0);
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
        assert_eq!(l.config.voice.answer_window_s, 6.0);
    }

    #[test]
    fn wrong_types_and_syntax_fall_back() {
        assert_eq!(Config::parse("[ui]\nidle_fps = \"fast\"\n").warnings.len(), 1);
        assert_eq!(Config::parse("[ui\n").warnings.len(), 1);
    }

    #[test]
    fn set_value_keeps_comments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hikari.toml");
        std::fs::write(&path, "# my settings\n[ui]\n# calm please\nreduced_motion = true\n").unwrap();
        set_value(&path, "ui.theme", "phosphor").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# calm please"));
        let l = Config::parse(&text);
        assert_eq!(l.config.ui.theme, "phosphor");
        assert!(l.config.ui.reduced_motion);

        let fresh = dir.path().join("new/hikari.toml");
        set_value(&fresh, "ui.theme", "arctic").unwrap();
        assert_eq!(Config::load(&fresh).config.ui.theme, "arctic");
    }
}
