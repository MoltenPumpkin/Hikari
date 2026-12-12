//! Terminal styling that switches itself off for pipes and `NO_COLOR`.

use std::io::IsTerminal;
use std::sync::OnceLock;

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var_os("NO_COLOR").is_none()
            && std::env::var("TERM").map_or(true, |t| t != "dumb")
            && std::io::stdout().is_terminal()
    })
}

fn paint(code: &str, s: &str) -> String {
    if enabled() { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
}

/// Section headings: bold white-gold, Hikari's primary colour.
pub fn heading(s: &str) -> String {
    paint("1;38;5;222", s)
}
pub fn label(s: &str) -> String {
    paint("38;5;117", s)
}
pub fn dim(s: &str) -> String {
    paint("2", s)
}
pub fn ok(s: &str) -> String {
    paint("32", s)
}
pub fn warn(s: &str) -> String {
    paint("38;5;214", s)
}
pub fn bad(s: &str) -> String {
    paint("31", s)
}
pub fn bold(s: &str) -> String {
    paint("1", s)
}

/// Whether glyphs like ✓ are safe to print.
pub fn unicode() -> bool {
    let vars = ["LC_ALL", "LC_CTYPE", "LANG"];
    vars.iter()
        .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
        .is_none_or(|v| v.to_ascii_uppercase().contains("UTF-8") || v.to_ascii_uppercase().contains("UTF8"))
}

pub fn mark_ok() -> String {
    ok(if unicode() { "✓" } else { "+" })
}
pub fn mark_missing(required: bool) -> String {
    let m = if unicode() { "✗" } else { "x" };
    if required { bad(m) } else { warn(m) }
}
pub fn mark_unknown() -> String {
    dim("?")
}

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[i]) }
}

pub fn ago(secs: u64) -> String {
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86400 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024 / 2), "1.5 GiB");
        assert_eq!(ago(7200), "2 h ago");
    }
}
