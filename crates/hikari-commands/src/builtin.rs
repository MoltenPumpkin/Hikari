//! The built-in command files, compiled in. Edit `commands/*.toml` at the top
//! of the repository; your own commands go in `~/.config/hikari/commands/`.

use hikari_intents::spec::{self, CommandSpec, SpecError};
use std::path::Path;

pub const FILES: &[(&str, &str)] = &[
    ("time", include_str!("../../../commands/time.toml")),
    ("timers", include_str!("../../../commands/timers.toml")),
    ("calc", include_str!("../../../commands/calc.toml")),
    ("fun", include_str!("../../../commands/fun.toml")),
    ("audio", include_str!("../../../commands/audio.toml")),
    ("media", include_str!("../../../commands/media.toml")),
    ("display", include_str!("../../../commands/display.toml")),
    ("system", include_str!("../../../commands/system.toml")),
    ("power", include_str!("../../../commands/power.toml")),
    ("apps", include_str!("../../../commands/apps.toml")),
    ("network", include_str!("../../../commands/network.toml")),
    ("hikari", include_str!("../../../commands/hikari.toml")),
];

/// Every built-in command.
pub fn specs() -> Vec<CommandSpec> {
    FILES
        .iter()
        .flat_map(|(cat, text)| {
            spec::parse(text, &format!("commands/{cat}.toml"), cat).expect("built-in commands parse")
        })
        .collect()
}

/// Built-ins followed by the user's own `*.toml` files in `dir` (which can
/// replace a built-in by reusing its id). Broken files are reported, not fatal.
pub fn load(dir: &Path) -> (Vec<CommandSpec>, Vec<SpecError>) {
    let mut out = specs();
    let mut errors = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else { return (out, errors) };
    let mut files: Vec<_> =
        read.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "toml")).collect();
    files.sort();
    for path in files {
        let category = path.file_stem().and_then(|s| s.to_str()).unwrap_or("custom").to_string();
        match std::fs::read_to_string(&path) {
            Ok(text) => match spec::parse(&text, &path.display().to_string(), &category) {
                Ok(specs) => out.extend(specs),
                Err(e) => errors.push(e),
            },
            Err(e) => errors.push(SpecError { origin: path.display().to_string(), message: e.to_string() }),
        }
    }
    (out, errors)
}
