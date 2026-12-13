//! Data for Hikari's dashboards, kept apart from drawing so it can be tested
//! on its own and used by the daemon as well as the shell.
//!
//! - [`elements`]: the periodic table.
//! - [`astro`]: the Sun, the Moon and the planets for any moment, worked out
//!   offline from orbital elements.
//! - [`world`]: coastlines and land for drawing the Earth.
//! - [`sys`]: this computer's live readings from `/proc` and `/sys`.
//! - [`feed`]: reading Wikipedia's daily feed (news, on this day).

pub mod astro;
pub mod elements;
pub mod feed;
pub mod sys;
pub mod world;
