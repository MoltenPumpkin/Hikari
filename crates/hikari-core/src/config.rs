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

/// The result of reading the config file.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub config: Config,
    /// Unknown keys and other problems; the affected settings keep their defaults.
    pub warnings: Vec<String>,
}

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
                let mut warnings: Vec<String> =
                    l.unknown.iter().map(|k| format!("hikari.toml: unknown setting `{k}` was ignored")).collect();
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
        if let Some(o) = ui.opacity.filter(|o| !(0.0..=1.0).contains(o)) {
            warnings.push(format!("hikari.toml: ui.opacity = {o} must be between 0 and 1; using the theme's"));
            ui.opacity = None;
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
