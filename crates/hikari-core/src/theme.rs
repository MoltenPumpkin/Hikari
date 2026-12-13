//! Theme tokens: the palette, fonts and effect strengths every surface draws with.
//!
//! Four themes are built in. Users add their own as
//! `~/.config/hikari/themes/<id>.toml`; a file may start from another theme with
//! `extends = "<id>"` and change only some tokens. A user file with a built-in
//! theme's id replaces that theme.

use crate::color::Rgba;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use toml::Table;

/// The built-in themes, the default first: every file in `data/themes`.
pub const BUILT_IN: &[(&str, &str)] = crate::built_in::BUILT_IN_THEMES;

/// The theme used when the configured one cannot be found.
pub const DEFAULT_THEME: &str = "hikari";

/// A fully resolved theme.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// File stem, e.g. `crimson-forge`. Filled in by the loader.
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Opacity of the glass background when the compositor supports translucency.
    pub glass_opacity: f32,
    /// Glow strength; 0 turns glow off, 1 is the designed look.
    pub glow: f32,
    pub colors: Palette,
    pub fonts: Fonts,
}

/// Colour tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    /// Near-black glass behind everything.
    pub background: Rgba,
    /// Main glow: the orb at rest, key figures.
    pub primary: Rgba,
    /// Detail and activity: rings, rulers, listening.
    pub secondary: Rgba,
    pub text: Rgba,
    pub text_dim: Rgba,
    /// Hex grids and faint guide lines (drawn at low opacity).
    pub grid: Rgba,
    pub warning: Rgba,
    pub critical: Rgba,
    /// Anything Claude is doing or saying.
    pub claude: Rgba,
    /// Colours for telling categories apart, like the families of the
    /// periodic table. Optional: themes without them get colours mixed from
    /// the ones above.
    #[serde(default)]
    pub series: Vec<Rgba>,
}

impl Palette {
    /// The `i`th category colour.
    pub fn series(&self, i: usize) -> Rgba {
        if !self.series.is_empty() {
            return self.series[i % self.series.len()];
        }
        let mixed = [
            self.secondary,
            self.primary,
            self.warning,
            self.claude,
            self.critical,
            self.secondary.mix(self.primary, 0.5),
            self.text,
            self.primary.mix(self.warning, 0.5),
            self.secondary.mix(self.claude, 0.5),
            self.critical.mix(self.warning, 0.5),
        ];
        mixed[i % mixed.len()]
    }
}

/// Font family names. The bundled families are `Jost*` and `JetBrains Mono`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fonts {
    /// Geometric sans for labels and captions.
    pub sans: String,
    /// Monospace with tabular figures for numbers and data.
    pub mono: String,
}

/// A problem loading a theme.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ThemeError {
    #[error("theme `{id}`: {message}")]
    Invalid { id: String, message: String },
    #[error("theme `{id}` extends `{parent}`, which does not exist")]
    MissingParent { id: String, parent: String },
    #[error("theme `{id}` extends itself through {chain}")]
    Cycle { id: String, chain: String },
}

/// Every theme available: built-ins plus user files.
#[derive(Debug, Clone)]
pub struct Themes {
    themes: BTreeMap<String, Theme>,
    order: Vec<String>,
    /// Problems with user theme files; those themes are skipped.
    pub errors: Vec<ThemeError>,
}

impl Themes {
    /// Only the built-in themes.
    pub fn built_in() -> Self {
        Self::from_sources(&[])
    }

    /// Built-ins plus every `*.toml` in `dir` (missing directory is fine).
    pub fn load(dir: &Path) -> Self {
        let (user, unread) = crate::paths::Paths::toml_files(dir);
        let mut themes = Self::from_sources(&user);
        let unread = unread.into_iter().map(|message| ThemeError::Invalid { id: dir.display().to_string(), message });
        themes.errors.splice(0..0, unread);
        themes
    }

    /// Built-ins plus `user` themes given as `(id, TOML)`.
    pub fn from_sources(user: &[(String, String)]) -> Self {
        let mut raw: BTreeMap<String, Result<Table, String>> = BTreeMap::new();
        let mut order: Vec<String> = Vec::new();
        for (id, text) in BUILT_IN.iter().map(|(i, t)| (i.to_string(), t.to_string())).chain(user.iter().cloned()) {
            if !order.contains(&id) {
                order.push(id.clone());
            }
            raw.insert(id, toml::from_str::<Table>(&text).map_err(|e| e.message().to_string()));
        }

        let mut themes = BTreeMap::new();
        let mut errors = Vec::new();
        for id in &order {
            match resolve(id, &raw, &mut Vec::new()).and_then(|table| finish(id, table)) {
                Ok(theme) => {
                    themes.insert(id.clone(), theme);
                }
                Err(e) => errors.push(e),
            }
        }
        order.retain(|id| themes.contains_key(id));
        Self { themes, order, errors }
    }

    /// The theme with this id, if it loaded.
    pub fn get(&self, id: &str) -> Option<&Theme> {
        self.themes.get(&normalize_id(id))
    }

    /// The theme with this id, or the default theme.
    pub fn get_or_default(&self, id: &str) -> &Theme {
        self.get(id).or_else(|| self.get(DEFAULT_THEME)).expect("the default theme is built in")
    }

    /// Every loaded theme in display order.
    pub fn iter(&self) -> impl Iterator<Item = &Theme> {
        self.order.iter().filter_map(|id| self.themes.get(id))
    }
}

/// Accept "Crimson Forge", "crimson_forge" and "crimson-forge" alike.
pub fn normalize_id(id: &str) -> String {
    id.trim().to_ascii_lowercase().replace([' ', '_'], "-")
}

fn resolve(
    id: &str,
    raw: &BTreeMap<String, Result<Table, String>>,
    chain: &mut Vec<String>,
) -> Result<Table, ThemeError> {
    if chain.iter().any(|c| c == id) {
        chain.push(id.to_string());
        return Err(ThemeError::Cycle { id: chain[0].clone(), chain: chain.join(" → ") });
    }
    chain.push(id.to_string());
    let table = match raw.get(id) {
        Some(Ok(t)) => t.clone(),
        Some(Err(message)) => return Err(ThemeError::Invalid { id: id.into(), message: message.clone() }),
        None => {
            let child = chain.get(chain.len().wrapping_sub(2)).cloned().unwrap_or_default();
            return Err(ThemeError::MissingParent { id: child, parent: id.into() });
        }
    };
    let mut table = table;
    match table.remove("extends") {
        None => Ok(table),
        Some(toml::Value::String(parent)) => {
            let mut base = resolve(&normalize_id(&parent), raw, chain)?;
            crate::layered::merge(&mut base, &table);
            Ok(base)
        }
        Some(_) => Err(ThemeError::Invalid { id: id.into(), message: "`extends` must be a theme id".into() }),
    }
}

fn finish(id: &str, table: Table) -> Result<Theme, ThemeError> {
    let invalid = |message: String| ThemeError::Invalid { id: id.into(), message };
    let mut theme: Theme = toml::Value::Table(table).try_into().map_err(|e: toml::de::Error| invalid(e.to_string()))?;
    theme.id = id.to_string();
    if !(0.0..=1.0).contains(&theme.glass_opacity) {
        return Err(invalid("glass_opacity must be between 0 and 1".into()));
    }
    if !(0.0..=3.0).contains(&theme.glow) {
        return Err(invalid("glow must be between 0 and 3".into()));
    }
    Ok(theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_all_load() {
        let themes = Themes::built_in();
        assert!(themes.errors.is_empty(), "{:?}", themes.errors);
        let ids: Vec<_> = themes.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids[0], "hikari");
        assert!(ids.len() >= 9 && ids.contains(&"phosphor") && ids.contains(&"sakura"), "{ids:?}");
        for t in themes.iter() {
            assert!(t.colors.series.len() >= 10, "{} needs ten series colours", t.id);
            assert!(!t.description.is_empty(), "{}", t.id);
        }
        assert_eq!(themes.get("Crimson Forge").unwrap().name, "Crimson Forge");
    }

    #[test]
    fn user_theme_extends_a_built_in() {
        let user = vec![(
            "dusk".to_string(),
            "extends = \"arctic\"\nname = \"Dusk\"\n[colors]\nprimary = \"#ffaa00\"\n".to_string(),
        )];
        let themes = Themes::from_sources(&user);
        let dusk = themes.get("dusk").unwrap();
        assert_eq!(dusk.name, "Dusk");
        assert_eq!(dusk.colors.primary, "#ffaa00".parse().unwrap());
        assert_eq!(dusk.colors.secondary, themes.get("arctic").unwrap().colors.secondary);
        assert_eq!(themes.iter().last().unwrap().id, "dusk");
    }

    #[test]
    fn bad_user_themes_are_reported_not_fatal() {
        let user = vec![
            ("bad-color".to_string(), "extends = \"hikari\"\n[colors]\nprimary = \"gold\"\n".to_string()),
            ("orphan".to_string(), "extends = \"nope\"\n".to_string()),
            ("loop-a".to_string(), "extends = \"loop-b\"\n".to_string()),
            ("loop-b".to_string(), "extends = \"loop-a\"\n".to_string()),
            ("typo".to_string(), "extends = \"hikari\"\n[colors]\nprimry = \"#fff\"\n".to_string()),
        ];
        let themes = Themes::from_sources(&user);
        assert_eq!(themes.iter().count(), Themes::built_in().iter().count());
        assert_eq!(themes.errors.len(), 5, "{:?}", themes.errors);
        assert!(
            themes.errors.iter().any(|e| matches!(e, ThemeError::MissingParent { parent, .. } if parent == "nope"))
        );
        assert!(themes.errors.iter().any(|e| matches!(e, ThemeError::Cycle { .. })));
        assert_eq!(themes.get_or_default("orphan").id, "hikari");
    }

    #[test]
    fn user_file_can_replace_a_built_in() {
        let user = vec![("hikari".to_string(), "extends = \"phosphor\"\nname = \"Mine\"\n".to_string())];
        // A file extending the id it replaces would loop; it must extend something else.
        let themes = Themes::from_sources(&user);
        assert_eq!(themes.get("hikari").unwrap().name, "Mine");
    }
}
