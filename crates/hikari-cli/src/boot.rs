//! `hikari boot`: the boot sequence.

use crate::control::{finish, send};
use crate::style::{bad, dim, heading, label, mark_ok, ok, warn};
use anyhow::{Result, bail};
use clap::Args;
use hikari_boot::sequence::{ANIMATIONS, CHECKS, SOUNDS, STEP_TYPES, Severity, walk};
use hikari_core::ipc::{BootAction, Reply, Request};
use hikari_core::paths::Paths;
use std::path::PathBuf;

#[derive(Args)]
pub struct BootArgs {
    /// Play the boot sequence now (boot.toml, or the built-in one), without
    /// restarting Hikari. With --example, play that one instead.
    #[arg(long, conflicts_with_all = ["validate", "skip", "variables"])]
    preview: bool,
    /// Check boot.toml, or FILE, and list any problems with their line
    /// numbers. Exits with 1 when there are errors.
    #[arg(long, value_name = "FILE", num_args = 0..=1, conflicts_with_all = ["skip", "variables"])]
    validate: Option<Option<PathBuf>>,
    /// End the boot sequence playing now.
    #[arg(long, conflicts_with = "variables")]
    skip: bool,
    /// A built-in sequence: default, minimal, diagnostics or morning. Alone,
    /// prints it, to copy into ~/.config/hikari/boot.toml.
    #[arg(long, value_name = "NAME")]
    example: Option<String>,
    /// List what a sequence can use: variables, step types, animations,
    /// sounds and checks.
    #[arg(long)]
    variables: bool,
}

pub async fn run(paths: &Paths, args: BootArgs) -> Result<()> {
    if args.variables {
        print_reference();
        return Ok(());
    }
    if let Some(file) = args.validate {
        let code = validate(paths, file, args.example.as_deref())?;
        std::process::exit(code);
    }
    if args.skip {
        return finish(send(paths, Request::Boot(BootAction::Skip)).await?);
    }
    if args.preview {
        return finish(send(paths, Request::Boot(BootAction::Play { example: args.example })).await?);
    }
    if let Some(name) = args.example {
        let Some(text) = hikari_boot::example(&name) else {
            bail!("no built-in sequence called `{name}`; {}", names())
        };
        print!("{text}");
        return Ok(());
    }
    status(paths).await
}

fn names() -> String {
    let n: Vec<&str> = hikari_boot::EXAMPLES.iter().map(|(n, _)| *n).collect();
    format!("there are {}", n.join(", "))
}

async fn status(paths: &Paths) -> Result<()> {
    let r = match send(paths, Request::Boot(BootAction::Status)).await? {
        Reply::Boot(r) => r,
        other => return finish(other),
    };
    println!("{}", heading("BOOT SEQUENCE"));
    println!("  {}  {}", label("sequence"), r.source);
    println!("  {}      {} {}", label("plays"), r.when, dim("(boot.when in hikari.toml)"));
    match (&r.playing, &r.last) {
        (Some(name), _) => println!("  {}       playing \"{name}\" now", label("now")),
        (None, Some((name, at_ms, how))) => {
            let when = jiff::Timestamp::from_millisecond(*at_ms as i64)
                .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%a %-d %b %H:%M").to_string())
                .unwrap_or_default();
            println!("  {}      \"{name}\" at {when}, {how}", label("last"));
        }
        (None, None) => println!("  {}      {}", label("last"), dim("not played since Hikari started")),
    }
    if r.problems.is_empty() {
        println!("  {} no problems", mark_ok());
    } else {
        println!();
        for p in &r.problems {
            println!("  {}", paint_problem(p));
        }
    }
    println!();
    println!(
        "{}",
        dim("Play it: hikari boot --preview · check it: hikari boot --validate · reference: hikari boot --variables")
    );
    Ok(())
}

fn paint_problem(p: &str) -> String {
    if let Some((at, rest)) = p.split_once(": error: ") {
        format!("{}: {} {rest}", at, bad("error:"))
    } else if let Some((at, rest)) = p.split_once(": warning: ") {
        format!("{}: {} {rest}", at, warn("warning:"))
    } else {
        p.to_string()
    }
}

/// Check a file; the exit code.
fn validate(paths: &Paths, file: Option<PathBuf>, example: Option<&str>) -> Result<i32> {
    let (text, name, dir) = match (file, example) {
        (Some(f), _) => {
            let text = std::fs::read_to_string(&f).map_err(|e| anyhow::anyhow!("cannot read {}: {e}", f.display()))?;
            let dir = f.parent().map_or_else(|| PathBuf::from("."), std::path::Path::to_path_buf);
            (text, f.display().to_string(), dir)
        }
        (None, Some(n)) => {
            let Some(t) = hikari_boot::example(n) else { bail!("no built-in sequence called `{n}`; {}", names()) };
            (t.to_string(), format!("{n}.toml"), paths.config.clone())
        }
        (None, None) => {
            let f = paths.config.join("boot.toml");
            match std::fs::read_to_string(&f) {
                Ok(t) => (t, f.display().to_string(), paths.config.clone()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    println!(
                        "{}",
                        dim(&format!("There is no {}: Hikari plays the built-in sequence, checked here.", f.display()))
                    );
                    (hikari_boot::DEFAULT.to_string(), "default.toml".into(), paths.config.clone())
                }
                Err(e) => bail!("cannot read {}: {e}", f.display()),
            }
        }
    };
    let widgets: Vec<&str> = hikari_core::widgets::CATALOG.iter().map(|w| w.name).collect();
    let checked = hikari_boot::check(&text, &hikari_boot::Context { file: name.clone(), dir, widgets: &widgets });
    for p in &checked.problems {
        println!("{}", paint_problem(&p.to_string()));
    }
    let errors = checked.problems.iter().filter(|p| p.severity == Severity::Error).count();
    let warnings = checked.problems.len() - errors;
    let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    if errors > 0 {
        println!("{}", bad(&format!("{name}: {}, {}", plural(errors, "error"), plural(warnings, "warning"))));
        return Ok(1);
    }
    let seq = checked.sequence.expect("no errors means a sequence");
    let mut all = Vec::new();
    walk(&seq.steps, &mut all);
    let summary = format!("{name}: \"{}\", {} ({} in all)", seq.name, plural(seq.steps.len(), "step"), all.len());
    if warnings > 0 {
        println!("{} {summary}, {}", mark_ok(), warn(&plural(warnings, "warning")));
    } else {
        println!("{} {}", mark_ok(), ok(&summary));
    }
    Ok(0)
}

fn print_reference() {
    println!("{}", heading("VARIABLES"));
    println!("{}", dim("  In text as {name} ({battery.percent} works too); in conditions and scripts as name."));
    for v in hikari_boot::vars::VARIABLES.iter() {
        println!("  {:<18} {}  {}", label(v.name), v.summary, dim(&format!("e.g. {}", show(&v.example))));
    }
    println!();
    println!("{}", heading("STEP TYPES"));
    println!("  {}", STEP_TYPES.join(", "));
    println!();
    println!("{}", heading("ANIMATIONS"));
    for (n, what) in ANIMATIONS {
        println!("  {:<18} {what}", label(n));
    }
    println!();
    println!("{}", heading("SOUNDS"));
    println!("  {}  {}", SOUNDS.join(", "), dim("(or file = \"~/sounds/chime.wav\")"));
    println!();
    println!("{}", heading("CHECKS"));
    for (n, what) in CHECKS {
        println!("  {:<18} {what}", label(n));
    }
    println!();
    println!("{}", heading("SCRIPT FUNCTIONS"));
    for (f, what) in [
        ("speak(text)", "Say it (and show it along the bottom)"),
        ("show(text[, style])", "Show it: title, subtitle, line or caption"),
        ("typewriter(text)", "Type it out in the console"),
        ("command(words)", "Run a command, as if said to Hikari"),
        ("animation(name, seconds)", "Play an animation"),
        ("sound(name)", "Play a sound"),
        ("reveal(widget)", "Show a widget in the middle"),
        ("check(name)", "Run a check"),
        ("wait(seconds)", "Pause"),
    ] {
        println!("  {:<26} {what}", label(f));
    }
    println!();
    println!(
        "{}",
        dim("Built-in sequences to copy: hikari boot --example default (or minimal, diagnostics, morning).")
    );
}

fn show(v: &hikari_boot::Value) -> String {
    match v {
        hikari_boot::Value::Text(t) if t.is_empty() => "\"\"".into(),
        hikari_boot::Value::Text(t) => format!("\"{t}\""),
        other => other.text(),
    }
}
