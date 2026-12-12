//! `hikari install` / `hikari uninstall`: put the programs on your PATH.
//!
//! By default the three programs go to `~/.local/bin` (no root needed). If that
//! folder is not on PATH yet, a short, clearly marked block is added to your
//! shell start-up files so every new terminal finds `hikari`. `--system`
//! installs to `/usr/local/bin` instead (run it with sudo); that folder is on
//! PATH everywhere, so no start-up file changes are needed.
//!
//! Autostart at login is added in phase 9.

use crate::control;
use crate::style::{dim, ok, warn};
use anyhow::{Context, Result, bail};
use hikari_core::paths::Paths;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The programs that make up Hikari.
pub const PROGRAMS: [&str; 4] = ["hikari", "hikarid", "hikari-shell", "hikari-voice"];

const BEGIN: &str = "# >>> hikari >>>";
const END: &str = "# <<< hikari <<<";

/// Where programs go: `~/.local/bin`, or `/usr/local/bin` with `--system`.
pub fn target_dir(system: bool, prefix: Option<&Path>, home: &Path) -> PathBuf {
    match (prefix, system) {
        (Some(p), _) => p.to_path_buf(),
        (None, true) => PathBuf::from("/usr/local/bin"),
        (None, false) => home.join(".local/bin"),
    }
}

/// Whether `dir` is one of the entries in a PATH value.
pub fn on_path(path_var: &str, dir: &Path) -> bool {
    std::env::split_paths(path_var).any(|p| p == dir)
}

/// How a start-up file should refer to `dir`: via `$HOME` when it lives there,
/// so the line stays correct if the home folder moves.
fn shell_dir(dir: &Path, home: &Path) -> String {
    match dir.strip_prefix(home) {
        Ok(rest) => format!("$HOME/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    }
}

/// The marked block for POSIX shells (sh, bash, zsh).
pub fn posix_block(dir: &str) -> String {
    format!(
        "{BEGIN}\n# Added by `hikari install`; `hikari uninstall` removes it.\ncase \":$PATH:\" in\n  *\":{dir}:\"*) ;;\n  *) export PATH=\"{dir}:$PATH\" ;;\nesac\n{END}\n"
    )
}

/// The marked block for fish.
pub fn fish_block(dir: &str) -> String {
    format!(
        "{BEGIN}\n# Added by `hikari install`; `hikari uninstall` removes it.\nif not contains \"{dir}\" $PATH\n    set -gx PATH \"{dir}\" $PATH\nend\n{END}\n"
    )
}

/// `text` with `block` appended, or `None` if a Hikari block is already there.
pub fn with_block(text: &str, block: &str) -> Option<String> {
    if text.contains(BEGIN) {
        return None;
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(block);
    Some(out)
}

/// `text` without the Hikari block, or `None` if there is none.
pub fn without_block(text: &str) -> Option<String> {
    let start = text.find(BEGIN)?;
    let end = text[start..].find(END).map(|i| start + i + END.len())?;
    let mut out = String::with_capacity(text.len());
    out.push_str(text[..start].trim_end_matches('\n'));
    let rest = text[end..].trim_start_matches('\n');
    if !out.is_empty() {
        out.push('\n');
        if !rest.is_empty() {
            out.push('\n');
        }
    }
    out.push_str(rest);
    Some(out)
}

/// The start-up files to add the PATH block to: `~/.profile` (read at login,
/// including by desktop sessions) plus the interactive files of the shells
/// you have, so new terminals work straight away.
fn startup_files(home: &Path) -> Vec<(PathBuf, bool)> {
    let mut files = vec![(home.join(".profile"), false)];
    for (name, fish) in [(".bash_profile", false), (".bashrc", false), (".zshrc", false)] {
        let p = home.join(name);
        if p.exists() {
            files.push((p, fish));
        }
    }
    let fish_dir = home.join(".config/fish");
    if fish_dir.exists() {
        files.push((fish_dir.join("conf.d/hikari.fish"), true));
    }
    files
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("hikari-tmp");
    std::fs::write(&tmp, text)?;
    if let Ok(meta) = std::fs::metadata(path) {
        std::fs::set_permissions(&tmp, meta.permissions())?;
    }
    std::fs::rename(tmp, path)
}

/// Copy a program by writing a new file and renaming it over the old one,
/// which works even while the old copy is running.
fn copy_program(from: &Path, to: &Path) -> std::io::Result<()> {
    let tmp = to.with_extension("hikari-new");
    std::fs::copy(from, &tmp)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(tmp, to)
}

pub async fn install(paths: &Paths, system: bool, prefix: Option<PathBuf>) -> Result<()> {
    let home = PathBuf::from(std::env::var("HOME").context("HOME is not set")?);
    let dest = target_dir(system, prefix.as_deref(), &home);
    let exe = std::env::current_exe().context("cannot find this program's location")?;
    let src = exe.parent().context("this program has no folder")?.to_path_buf();

    let same = src.canonicalize().ok() == dest.canonicalize().ok();
    if !same {
        let missing: Vec<&str> = PROGRAMS.iter().copied().filter(|p| !src.join(p).is_file()).collect();
        if !missing.is_empty() {
            bail!(
                "{} is missing from {}; build everything first with `cargo build --release`",
                missing.join(" and "),
                src.display()
            );
        }
        std::fs::create_dir_all(&dest)
            .with_context(|| format!("cannot create {}{}", dest.display(), if system { " (try sudo)" } else { "" }))?;
        // Whether a daemon is running, and whether its HUD is showing.
        // An older daemon (from before this update) refuses our requests; it
        // is restarted too, with the HUD as the settings say.
        let was_running = match control::probe(paths).await {
            control::Probe::Current => match control::send(paths, hikari_core::ipc::Request::Status).await {
                Ok(hikari_core::ipc::Reply::Status(s)) => Some(Some(s.hud_visible)),
                _ => None,
            },
            control::Probe::Outdated { .. } => Some(None),
            control::Probe::Absent => None,
        };
        for p in PROGRAMS {
            copy_program(&src.join(p), &dest.join(p)).with_context(|| {
                format!("cannot write {}{}", dest.join(p).display(), if system { " (try sudo)" } else { "" })
            })?;
        }
        println!("{} installed hikari, hikarid, hikari-shell and hikari-voice in {}", ok("✓"), dest.display());
        // A running daemon keeps the old copy; restart it from the new one.
        if let Some(visible) = was_running {
            control::stop(paths).await?;
            let mut start = std::process::Command::new(dest.join("hikari"));
            start.arg("start");
            match visible {
                Some(true) => start.arg("--visible"),
                Some(false) => start.arg("--hidden"),
                None => &mut start,
            };
            let status = start.status()?;
            if !status.success() {
                println!("{} could not restart Hikari; run `hikari start`", warn("!"));
            }
        }
    }

    let path_var = std::env::var("PATH").unwrap_or_default();
    if system || on_path(&path_var, &dest) {
        println!("{} {} is on your PATH: type `hikari` in any terminal", ok("✓"), dest.display());
    } else {
        let dir = shell_dir(&dest, &home);
        let mut changed = Vec::new();
        let mut already = false;
        for (file, fish) in startup_files(&home) {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            already |= text.contains(BEGIN);
            let block = if fish { fish_block(&dir) } else { posix_block(&dir) };
            if let Some(new) = with_block(&text, &block) {
                write_atomic(&file, &new).with_context(|| format!("cannot update {}", file.display()))?;
                changed.push(file.display().to_string());
            }
        }
        if !changed.is_empty() {
            println!("{} added {} to PATH in {}", ok("✓"), dest.display(), changed.join(", "));
        } else if already {
            println!("{} your shell start-up files already add {} to PATH", ok("✓"), dest.display());
        }
        println!("  New terminals will find `hikari`. In this one, run:  export PATH=\"{}:$PATH\"", dest.display());
        println!("  {}", dim("Desktop shortcuts see the new PATH after you log out and back in."));
    }
    println!(
        "  For a keyboard shortcut, use the full path, which works right away:  {} toggle",
        dest.join("hikari").display()
    );
    Ok(())
}

pub async fn uninstall(paths: &Paths, system: bool, prefix: Option<PathBuf>) -> Result<()> {
    let home = PathBuf::from(std::env::var("HOME").context("HOME is not set")?);
    let dest = target_dir(system, prefix.as_deref(), &home);
    if control::present(paths).await {
        control::stop(paths).await?;
    }
    let mut removed = 0;
    for p in PROGRAMS {
        let f = dest.join(p);
        if f.is_file() {
            std::fs::remove_file(&f)
                .with_context(|| format!("cannot remove {}{}", f.display(), if system { " (try sudo)" } else { "" }))?;
            removed += 1;
        }
    }
    println!("{} removed {removed} program(s) from {}", ok("✓"), dest.display());
    if !system {
        for (file, _) in startup_files(&home) {
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            if let Some(new) = without_block(&text) {
                // A file that held nothing but the block was created by `install`.
                if new.trim().is_empty() {
                    std::fs::remove_file(&file)?;
                } else {
                    write_atomic(&file, &new)?;
                }
                println!("{} removed the PATH line from {}", ok("✓"), file.display());
            }
        }
    }
    println!(
        "  {}",
        dim(&format!("Settings in {} and logs in {} were kept.", paths.config.display(), paths.logs().display()))
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        let home = Path::new("/home/liam");
        assert_eq!(target_dir(false, None, home), PathBuf::from("/home/liam/.local/bin"));
        assert_eq!(target_dir(true, None, home), PathBuf::from("/usr/local/bin"));
        assert_eq!(target_dir(true, Some(Path::new("/opt/bin")), home), PathBuf::from("/opt/bin"));
        assert_eq!(shell_dir(Path::new("/home/liam/.local/bin"), home), "$HOME/.local/bin");
        assert_eq!(shell_dir(Path::new("/opt/bin"), home), "/opt/bin");
    }

    #[test]
    fn path_membership() {
        assert!(on_path("/usr/bin:/home/liam/.local/bin", Path::new("/home/liam/.local/bin")));
        assert!(!on_path("/usr/bin:/home/liam/.local/binx", Path::new("/home/liam/.local/bin")));
        assert!(!on_path("", Path::new("/usr/bin")));
    }

    #[test]
    fn blocks_are_added_once_and_removed_cleanly() {
        let original = "# my bashrc\nalias ll='ls -l'\n";
        let block = posix_block("$HOME/.local/bin");
        let added = with_block(original, &block).unwrap();
        assert!(added.starts_with(original));
        assert!(added.contains("export PATH=\"$HOME/.local/bin:$PATH\""));
        assert_eq!(with_block(&added, &block), None, "must not add twice");
        assert_eq!(without_block(&added).unwrap(), original);
        assert_eq!(without_block(original), None);

        let empty = with_block("", &fish_block("/opt/bin")).unwrap();
        assert!(empty.starts_with(BEGIN));
        assert_eq!(without_block(&empty).unwrap(), "");
    }

    #[test]
    fn removal_keeps_text_after_the_block() {
        let text = format!("a\n\n{}\nb\n", posix_block("/x"));
        assert_eq!(without_block(&text).unwrap(), "a\n\nb\n");
    }

    #[test]
    fn posix_block_runs_in_sh() {
        // The block must be valid shell that adds the folder exactly once.
        let block = posix_block("/opt/hikari-test");
        let script = format!("PATH=/usr/bin:/bin\n{block}{block}echo \"$PATH\"\n");
        let out = std::process::Command::new("sh").arg("-c").arg(&script).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "/opt/hikari-test:/usr/bin:/bin");
    }
}
