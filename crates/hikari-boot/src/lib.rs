//! Hikari's programmable boot sequence.
//!
//! A sequence lives in `~/.config/hikari/boot.toml`: steps run in order, or
//! together inside a `parallel` step, each shown on every monitor or the ones
//! it names. Conditions and `run_script` steps are Rhai, sandboxed. This crate
//! reads and checks a file (with line numbers) and works out conditions,
//! templates and scripts; the daemon runs the steps and the shell draws them.

pub mod script;
pub mod sequence;
pub mod template;
pub mod vars;

pub use sequence::{Checked, Context, Monitors, Problem, Sequence, Severity, Sound, Step, StepKind, check};
pub use vars::{Value, Vars};

/// The sequence Hikari plays when there is no boot.toml.
pub const DEFAULT: &str = include_str!("../data/default.toml");

/// Sequences to copy from (`hikari boot --example NAME`).
pub const EXAMPLES: &[(&str, &str)] = &[
    ("default", DEFAULT),
    ("minimal", include_str!("../data/examples/minimal.toml")),
    ("diagnostics", include_str!("../data/examples/diagnostics.toml")),
    ("morning", include_str!("../data/examples/morning.toml")),
];

/// A built-in sequence by name.
pub fn example(name: &str) -> Option<&'static str> {
    EXAMPLES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, t)| *t)
}

#[cfg(test)]
mod tests;
