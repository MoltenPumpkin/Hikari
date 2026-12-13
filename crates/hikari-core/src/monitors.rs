//! `~/.config/hikari/monitors.toml`: names for monitors and profiles saying
//! which dashboards go on which monitor.
//!
//! ```toml
//! [names]
//! "GBT-273E-h93c1f187" = "big"
//!
//! [[profile]]
//! name = "desk"
//! # Chosen by itself when exactly these monitors are connected.
//! monitors = ["GBT-273E-h93c1f187", "BOE-0D56-hd372e29d"]
//! [profile.dashboards]
//! big = "main-hud"
//! laptop = ["minimal-clock", "sidebar"]
//! ```
//!
//! Monitors are named by their EDID id (from `hikari monitors`), a name from
//! `[names]`, or where they are: `left`, `right`, `laptop`, `external`, `1`.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonitorsConfig {
    /// Monitor id → a name to call it by.
    pub names: BTreeMap<String, String>,
    #[serde(rename = "profile", skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Profile>,
}

/// A named set of assignments.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    /// Use this profile by itself when exactly these monitors are connected.
    /// Empty: only when asked for by name.
    pub monitors: Vec<String>,
    /// Monitor → the dashboards on it.
    #[serde(deserialize_with = "one_or_many")]
    pub dashboards: BTreeMap<String, Vec<String>>,
}

fn one_or_many<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Vec<String>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        One(String),
        Many(Vec<String>),
    }
    let raw: BTreeMap<String, Either> = BTreeMap::deserialize(d)?;
    Ok(raw
        .into_iter()
        .map(|(k, v)| {
            let list = match v {
                Either::One(s) => vec![s],
                Either::Many(v) => v,
            };
            (k, list)
        })
        .collect())
}

const HEADER: &str = "\
# Which dashboards go on which monitor. Hikari rewrites this file when you
# assign dashboards or save profiles by voice or with `hikari monitors`.
# Monitors are named by id (see `hikari monitors`), a name from [names], or
# where they are: left, right, top, bottom, laptop, external, primary, 1, 2...

";

impl MonitorsConfig {
    /// The file's contents, or defaults and a warning when it cannot be read.
    pub fn load(path: &Path) -> (Self, Vec<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text, &path.display().to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Self::default(), Vec::new()),
            Err(e) => (Self::default(), vec![format!("{}: {e}", path.display())]),
        }
    }

    pub fn parse(text: &str, origin: &str) -> (Self, Vec<String>) {
        match toml::from_str::<Self>(text) {
            Ok(mut c) => {
                let mut warnings = Vec::new();
                for (i, p) in c.profiles.iter_mut().enumerate() {
                    if p.name.trim().is_empty() {
                        p.name = format!("profile {}", i + 1);
                        warnings.push(format!("{origin}: profile {} has no name", i + 1));
                    }
                }
                (c, warnings)
            }
            Err(e) => (Self::default(), vec![format!("{origin}: {}; using no profiles", e.message())]),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let body = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("toml.new");
        std::fs::write(&tmp, format!("{HEADER}{body}"))?;
        std::fs::rename(tmp, path)
    }

    /// The profile called `name`, ignoring case.
    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(name.trim()))
    }

    pub fn profile_mut(&mut self, name: &str) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.name.eq_ignore_ascii_case(name.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[names]
"GBT-273E-1" = "big"

[[profile]]
name = "desk"
monitors = ["GBT-273E-1", "BOE-0D56-2"]
[profile.dashboards]
big = "main-hud"
laptop = ["minimal-clock", "sidebar"]

[[profile]]
name = "presenting"
[profile.dashboards]
external = "minimal-clock"
"#;

    #[test]
    fn reads_names_profiles_and_single_or_listed_dashboards() {
        let (c, w) = MonitorsConfig::parse(SAMPLE, "monitors.toml");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.names["GBT-273E-1"], "big");
        let desk = c.profile("Desk").unwrap();
        assert_eq!(desk.dashboards["big"], ["main-hud"]);
        assert_eq!(desk.dashboards["laptop"], ["minimal-clock", "sidebar"]);
        assert!(c.profile("presenting").unwrap().monitors.is_empty());
    }

    #[test]
    fn saves_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("monitors.toml");
        let (c, _) = MonitorsConfig::parse(SAMPLE, "x");
        c.save(&path).unwrap();
        let (back, w) = MonitorsConfig::load(&path);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(back, c);
        assert!(std::fs::read_to_string(&path).unwrap().starts_with("# Which dashboards"));
    }

    #[test]
    fn a_broken_file_is_reported_not_fatal() {
        let (c, w) = MonitorsConfig::parse("[[profile]]\nnmae = \"x\"\n", "monitors.toml");
        assert_eq!(c, MonitorsConfig::default());
        assert!(w[0].contains("monitors.toml"), "{w:?}");
    }
}
