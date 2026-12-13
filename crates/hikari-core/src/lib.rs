//! Shared building blocks used by every Hikari crate.
//!
//! * [`profile`]: the [`profile::SystemProfile`] produced by hardware and
//!   environment detection.
//! * [`paths`]: XDG base-directory locations.
//! * [`layered`]: merging user overrides on top of detected values.
//! * [`config`]: Hikari's own settings file.
//! * [`dashboard`]: named layouts for monitors.
//! * [`monitors`]: monitor names and profiles (`monitors.toml`).
//! * [`theme`] and [`color`]: theme tokens.
//! * [`ipc`]: the protocol between the daemon, the UI and the CLI.
//! * [`logging`]: rotating log files.

#[macro_use]
mod string_enum;

pub mod color;
pub mod config;
pub mod dashboard;
pub mod demo;
pub mod ipc;
pub mod layered;
pub mod logging;
pub mod monitors;
pub mod paths;
pub mod profile;
pub mod theme;
