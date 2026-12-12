//! Command files: `commands/<category>.toml` and `~/.config/hikari/commands/*.toml`.
//!
//! ```toml
//! [[command]]
//! id = "timer.set"
//! summary = "Start a countdown timer"
//! phrases = [
//!   "set a timer for {duration}",
//!   "(start|set) a {duration} timer",
//! ]
//! examples = ["set a timer for ten minutes", "five minute timer"]
//! ```
//!
//! A user command can run a program or just reply:
//!
//! ```toml
//! [[command]]
//! id = "my.backup"
//! phrases = ["back up my (files|documents)", "start the backup"]
//! run = ["rsync", "-a", "/home/me/Documents", "/mnt/backup"]
//! say = "Backup started."
//! confirm = true
//! ```

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    /// Unique id, `category.name`.
    pub id: String,
    /// Grouping for "what can you do" and help; defaults to the file name.
    #[serde(default)]
    pub category: String,
    /// One line for help and the command console.
    #[serde(default)]
    pub summary: String,
    pub phrases: Vec<String>,
    /// Utterances that must route to this command (checked by the tests).
    #[serde(default)]
    pub examples: Vec<String>,
    /// Ask before running, whoever asked for it. Power actions, deleting,
    /// killing processes.
    #[serde(default)]
    pub confirm: bool,
    /// For user commands: a program and its arguments; `{slot}` is replaced.
    #[serde(default)]
    pub run: Option<Vec<String>>,
    /// For user commands: what Hikari says; `{slot}` is replaced.
    #[serde(default)]
    pub say: Option<String>,
    /// The built-in handler, if not the same as `id`.
    #[serde(default)]
    pub handler: Option<String>,
}

impl CommandSpec {
    pub fn handler(&self) -> &str {
        self.handler.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default, rename = "command")]
    commands: Vec<CommandSpec>,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{origin}: {message}")]
pub struct SpecError {
    pub origin: String,
    pub message: String,
}

/// Parse one command file. `category` fills in commands that name none.
pub fn parse(text: &str, source: &str, category: &str) -> Result<Vec<CommandSpec>, SpecError> {
    let file: File = toml::from_str(text).map_err(|e| SpecError { origin: source.into(), message: e.to_string() })?;
    let mut out = file.commands;
    for c in &mut out {
        if c.category.is_empty() {
            c.category = category.into();
        }
        if c.phrases.is_empty() {
            return Err(SpecError { origin: source.into(), message: format!("`{}` has no phrases", c.id) });
        }
    }
    Ok(out)
}
