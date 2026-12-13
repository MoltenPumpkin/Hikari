//! XDG base-directory locations for Hikari.
//!
//! Every directory honours its `XDG_*` variable and falls back to the
//! specification's default under `$HOME`.

use std::path::{Path, PathBuf};

/// All directories Hikari reads from or writes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// `~/.config/hikari`: user configuration and overrides.
    pub config: PathBuf,
    /// `~/.cache/hikari`: re-creatable data such as the cached system profile.
    pub cache: PathBuf,
    /// `~/.local/share/hikari`: models, databases and other user data.
    pub data: PathBuf,
    /// `~/.local/state/hikari`: logs and history.
    pub state: PathBuf,
    /// `$XDG_RUNTIME_DIR/hikari`: sockets and other per-session files.
    pub runtime: PathBuf,
}

impl Paths {
    /// Resolve paths from the process environment.
    pub fn from_process_env() -> Self {
        Self::from_env(|k| std::env::var(k).ok())
    }

    /// Resolve paths using `get` to read environment variables.
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Self {
        let non_empty = |k: &str| get(k).filter(|v| !v.is_empty());
        let home = non_empty("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let xdg = |var: &str, default: &str| -> PathBuf {
            non_empty(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(default))
                .join("hikari")
        };
        let runtime = non_empty("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(|p| p.join("hikari"))
            .unwrap_or_else(|| {
                let user = non_empty("USER").unwrap_or_else(|| "user".into());
                std::env::temp_dir().join(format!("hikari-{user}"))
            });
        Self {
            config: xdg("XDG_CONFIG_HOME", ".config"),
            cache: xdg("XDG_CACHE_HOME", ".cache"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            state: xdg("XDG_STATE_HOME", ".local/state"),
            runtime,
        }
    }

    /// The file holding user overrides for detected system values.
    pub fn system_overrides(&self) -> PathBuf {
        self.config.join("system.toml")
    }

    /// The cached system profile from the last detection run.
    pub fn profile_cache(&self) -> PathBuf {
        self.cache.join("profile.toml")
    }

    /// Hikari's own settings file.
    pub fn config_file(&self) -> PathBuf {
        self.config.join("hikari.toml")
    }

    /// The directory of user dashboards.
    pub fn dashboards(&self) -> PathBuf {
        self.config.join("dashboards")
    }

    /// Monitor names and profiles.
    pub fn monitors_file(&self) -> PathBuf {
        self.config.join("monitors.toml")
    }

    /// The directory of user themes.
    pub fn themes(&self) -> PathBuf {
        self.config.join("themes")
    }

    /// The daemon's socket.
    pub fn socket(&self) -> PathBuf {
        self.runtime.join("hikari.sock")
    }

    /// Where log files go.
    pub fn logs(&self) -> PathBuf {
        self.state.clone()
    }

    /// The `*.toml` files in `dir` as `(file stem, text)`, sorted by name,
    /// and a message for each that could not be read. A missing directory
    /// gives nothing.
    pub fn toml_files(dir: &Path) -> (Vec<(String, String)>, Vec<String>) {
        let mut found = Vec::new();
        let mut errors = Vec::new();
        let Ok(entries) = std::fs::read_dir(dir) else { return (found, errors) };
        let mut files: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "toml")).collect();
        files.sort();
        for path in files {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
            match std::fs::read_to_string(&path) {
                Ok(text) => found.push((id, text)),
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
        (found, errors)
    }

    /// Create `dir` and its parents if missing.
    pub fn ensure(dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn defaults_under_home() {
        let p = Paths::from_env(env(&[("HOME", "/home/ada"), ("XDG_RUNTIME_DIR", "/run/user/1000")]));
        assert_eq!(p.config, PathBuf::from("/home/ada/.config/hikari"));
        assert_eq!(p.cache, PathBuf::from("/home/ada/.cache/hikari"));
        assert_eq!(p.data, PathBuf::from("/home/ada/.local/share/hikari"));
        assert_eq!(p.state, PathBuf::from("/home/ada/.local/state/hikari"));
        assert_eq!(p.runtime, PathBuf::from("/run/user/1000/hikari"));
    }

    #[test]
    fn xdg_variables_win_but_relative_ones_are_ignored() {
        let p = Paths::from_env(env(&[
            ("HOME", "/home/ada"),
            ("XDG_CONFIG_HOME", "/cfg"),
            ("XDG_CACHE_HOME", "relative/cache"),
        ]));
        assert_eq!(p.config, PathBuf::from("/cfg/hikari"));
        assert_eq!(p.cache, PathBuf::from("/home/ada/.cache/hikari"));
    }
}
