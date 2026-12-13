//! Dashboards: named layouts that can be put on any monitor.
//!
//! Built-in dashboards are compiled in; `~/.config/hikari/dashboards/*.toml`
//! adds more, and a file with a built-in's name replaces it. The file name is
//! the dashboard's id.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The built-in dashboards, `(id, TOML)`: every file in `data/dashboards`.
pub const BUILT_IN: &[(&str, &str)] = crate::built_in::BUILT_IN_DASHBOARDS;

/// Example dashboards to copy into `~/.config/hikari/dashboards/`: a strip
/// docked on a screen's edge, and a floating panel with the voice. Not
/// loaded unless copied; tests use them for the docked modes.
pub const EXAMPLES: &[(&str, &str)] = &[
    ("sidebar", include_str!("../data/examples/dashboards/sidebar.toml")),
    ("voice-panel", include_str!("../data/examples/dashboards/voice-panel.toml")),
];

/// [`EXAMPLES`] as user files, for [`Dashboards::from_sources`].
pub fn examples() -> Vec<(String, String)> {
    EXAMPLES.iter().map(|(id, text)| (id.to_string(), text.to_string())).collect()
}

/// The dashboard used when nothing else is assigned.
pub const DEFAULT: &str = "main-hud";

/// How a dashboard sits on its monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Covers the whole monitor, above other windows.
    #[default]
    Fullscreen,
    /// A strip on the left or right edge; other windows make room for it.
    Sidebar,
    /// A strip along the top or bottom edge; other windows make room for it.
    Panel,
    /// An ordinary window, centred on the monitor.
    Windowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Edge {
    Left,
    #[default]
    Right,
    Top,
    Bottom,
}

/// How the widgets are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layout {
    /// Widgets placed on the dashboard's grid.
    #[default]
    Grid,
    /// The Core HUD's own arrangement around the orb; `widgets` is ignored.
    Core,
}

/// When the dashboard is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Show {
    /// With the HUD: `hikari toggle`, the wake word, Esc.
    #[default]
    WithHud,
    /// Whenever Hikari is running.
    Always,
}

/// One widget on the grid: its top-left cell and how many cells it spans.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    /// A name from [`crate::widgets::CATALOG`].
    pub kind: String,
    pub at: [u8; 2],
    #[serde(default = "one_by_one")]
    pub size: [u8; 2],
    /// Settings for this widget alone, such as a world clock's cities.
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
}

fn one_by_one() -> [u8; 2] {
    [1, 1]
}

/// A named layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Dashboard {
    /// From the file name; set on loading.
    pub id: String,
    pub name: String,
    /// One line on what it shows, for `hikari dashboards`.
    pub description: String,
    pub mode: Mode,
    /// The edge a sidebar or panel sits on.
    pub edge: Edge,
    /// Width of a sidebar, height of a panel, or width of a window, in pixels
    /// on a 1080p monitor (scaled with the monitor).
    pub size: u32,
    /// A theme id; empty uses the theme set in hikari.toml.
    pub theme: String,
    /// It can show the voice orb and the conversation. Only one dashboard has
    /// the voice at a time.
    pub orb: bool,
    pub show: Show,
    pub layout: Layout,
    /// Columns and rows of the grid widgets are placed on.
    pub grid: [u8; 2],
    pub widgets: Vec<Widget>,
}

impl Default for Dashboard {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            mode: Mode::Fullscreen,
            edge: Edge::Right,
            size: 0,
            theme: String::new(),
            orb: false,
            show: Show::WithHud,
            layout: Layout::Grid,
            grid: [12, 8],
            widgets: Vec::new(),
        }
    }
}

impl Dashboard {
    /// Parse one dashboard file. Problems that leave it usable come back as
    /// warnings; ones that do not are errors.
    pub fn parse(id: &str, text: &str) -> Result<(Self, Vec<String>), String> {
        let mut d: Dashboard = toml::from_str(text).map_err(|e| format!("dashboard `{id}`: {}", e.message()))?;
        d.id = id.to_string();
        if d.name.trim().is_empty() {
            d.name = id.replace(['-', '_'], " ");
        }
        let mut warnings = Vec::new();
        let [cols, rows] = d.grid;
        if cols == 0 || rows == 0 {
            return Err(format!("dashboard `{id}`: grid needs at least one column and one row"));
        }
        if d.mode == Mode::Sidebar && !matches!(d.edge, Edge::Left | Edge::Right) {
            warnings.push(format!("dashboard `{id}`: a sidebar goes on the left or right edge; using right"));
            d.edge = Edge::Right;
        }
        if d.mode == Mode::Panel && !matches!(d.edge, Edge::Top | Edge::Bottom) {
            // Unset, the edge reads as `right`: a panel then goes at the bottom quietly.
            let set = text.parse::<toml::Table>().is_ok_and(|t| t.contains_key("edge"));
            if set {
                warnings.push(format!("dashboard `{id}`: a panel goes on the top or bottom edge; using bottom"));
            }
            d.edge = Edge::Bottom;
        }
        if d.size == 0 {
            d.size = match d.mode {
                Mode::Sidebar => 380,
                Mode::Panel => 240,
                Mode::Windowed => 1280,
                Mode::Fullscreen => 0,
            };
        }
        d.widgets.retain(|w| {
            if crate::widgets::find(&w.kind).is_none() {
                warnings.push(format!(
                    "dashboard `{id}`: there is no widget called `{}` (see `hikari dashboards --widgets`); left out",
                    w.kind
                ));
                return false;
            }
            let fits = w.size[0] > 0
                && w.size[1] > 0
                && u16::from(w.at[0]) + u16::from(w.size[0]) <= u16::from(cols)
                && u16::from(w.at[1]) + u16::from(w.size[1]) <= u16::from(rows);
            if !fits {
                warnings.push(format!(
                    "dashboard `{id}`: the {} widget at {:?} size {:?} does not fit its {cols}×{rows} grid; left out",
                    w.kind, w.at, w.size
                ));
            }
            fits
        });
        if d.layout == Layout::Grid && d.widgets.is_empty() {
            warnings.push(format!("dashboard `{id}` has no widgets"));
        }
        Ok((d, warnings))
    }

    /// Whether this dashboard shows the voice orb when it has the voice.
    pub fn can_have_voice(&self) -> bool {
        self.orb && (self.layout == Layout::Core || self.widgets.iter().any(|w| w.kind == "orb"))
    }
}

/// Every dashboard, built-in and the user's.
#[derive(Debug, Clone, Default)]
pub struct Dashboards {
    by_id: BTreeMap<String, Dashboard>,
    pub warnings: Vec<String>,
}

impl Dashboards {
    /// Built-ins, then `dir/*.toml`.
    pub fn load(dir: &Path) -> Self {
        let (user, warnings) = crate::paths::Paths::toml_files(dir);
        let mut all = Self::from_sources(&user);
        all.warnings.splice(0..0, warnings);
        all
    }

    /// Built-ins plus `user` dashboards given as `(id, TOML)`.
    pub fn from_sources(user: &[(String, String)]) -> Self {
        let mut out = Self::default();
        let built_in = BUILT_IN.iter().map(|(i, t)| (i.to_string(), t.to_string(), true));
        for (id, text, ours) in built_in.chain(user.iter().map(|(i, t)| (i.clone(), t.clone(), false))) {
            match Dashboard::parse(&id, &text) {
                Ok((d, w)) => {
                    out.warnings.extend(w);
                    out.by_id.insert(id, d);
                }
                Err(e) if ours => panic!("built-in {e}"),
                Err(e) => out.warnings.push(format!("{e}; it is left out")),
            }
        }
        out
    }

    pub fn get(&self, id: &str) -> Option<&Dashboard> {
        self.by_id.get(id)
    }

    pub fn all(&self) -> impl Iterator<Item = &Dashboard> {
        self.by_id.values()
    }

    /// The dashboard whose id or name best matches `words` ("minimal clock",
    /// "the sidebar"), ignoring case, spaces and dashes.
    pub fn find(&self, words: &str) -> Option<&Dashboard> {
        let key = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let wanted = key(words.trim().trim_start_matches("the ").trim_end_matches(" dashboard"));
        if wanted.is_empty() {
            return None;
        }
        self.all()
            .find(|d| key(&d.id) == wanted || key(&d.name) == wanted)
            .or_else(|| self.all().find(|d| key(&d.id).contains(&wanted) || key(&d.name).contains(&wanted)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_parse_cleanly() {
        let all = Dashboards::from_sources(&[]);
        assert!(all.warnings.is_empty(), "{:?}", all.warnings);
        assert!(all.get(DEFAULT).unwrap().can_have_voice());
        assert!(!all.get("minimal-clock").unwrap().can_have_voice());
        for d in all.all() {
            assert!(!d.description.is_empty(), "{} has no description", d.id);
            assert_eq!(d.mode, Mode::Fullscreen, "{} should fill its screen", d.id);
        }
    }

    #[test]
    fn user_files_add_and_replace() {
        let mine = "name = \"Big clock\"\n[[widgets]]\nkind = \"clock\"\nat = [0, 0]\nsize = [12, 8]\n";
        let all = Dashboards::from_sources(&[("minimal-clock".into(), mine.into()), ("wall".into(), mine.into())]);
        assert_eq!(all.get("minimal-clock").unwrap().name, "Big clock");
        assert_eq!(all.get("wall").unwrap().widgets.len(), 1);
        assert_eq!(all.find("the big clock").unwrap().id, "minimal-clock");
        assert_eq!(all.find("Minimal Clock").unwrap().id, "minimal-clock");
        assert_eq!(all.find("periodic table").unwrap().id, "periodic-table");
        assert!(all.find("spreadsheet").is_none());
    }

    #[test]
    fn mistakes_are_reported() {
        let off_grid = "grid = [4, 4]\n[[widgets]]\nkind = \"clock\"\nat = [3, 3]\nsize = [2, 2]\n";
        let unknown =
            "[[widgets]]\nkind = \"weather-radar\"\nat = [0, 0]\n[[widgets]]\nkind = \"clock\"\nat = [1, 0]\n";
        let typo = "mod = \"sidebar\"\n";
        let all = Dashboards::from_sources(&[
            ("a".into(), off_grid.into()),
            ("b".into(), unknown.into()),
            ("c".into(), typo.into()),
        ]);
        assert!(all.get("a").unwrap().widgets.is_empty());
        // An unknown widget is left out; the rest of the dashboard stays.
        assert_eq!(all.get("b").unwrap().widgets.len(), 1);
        assert!(all.get("c").is_none());
        let text = all.warnings.join("\n");
        assert!(text.contains("does not fit") && text.contains("weather-radar") && text.contains("`c`"), "{text}");

        // A panel goes at the bottom unless told otherwise; only a wrong edge warns.
        let quiet = Dashboards::from_sources(&[("p".into(), "mode = \"panel\"\nlayout = \"core\"\n".into())]);
        assert!(quiet.warnings.is_empty(), "{:?}", quiet.warnings);
        assert_eq!(quiet.get("p").unwrap().edge, Edge::Bottom);
        let wrong =
            Dashboards::from_sources(&[("p".into(), "mode = \"panel\"\nlayout = \"core\"\nedge = \"left\"\n".into())]);
        assert_eq!(wrong.warnings.len(), 1);
    }
}
