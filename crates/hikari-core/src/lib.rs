//! Shared building blocks used by every Hikari crate.
//!
//! * [`profile`]: the [`profile::SystemProfile`] produced by hardware and
//!   environment detection.
//! * [`paths`]: XDG base-directory locations.
//! * [`layered`]: merging user overrides on top of detected values.

#[macro_use]
mod string_enum;

pub mod layered;
pub mod paths;
pub mod profile;
