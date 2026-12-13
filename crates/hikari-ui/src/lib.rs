//! Hikari's HUD.
//!
//! * [`hud`]: reusable drawing components (glow strokes, rings, brackets,
//!   rulers, letter-spaced labels).
//! * [`orb`]: the voice orb.
//! * [`meter`]: the voice level bars under the orb.
//! * [`core_hud`]: the Core HUD layout.
//! * [`app`]: the `hikari-shell` process: window management, animation and
//!   the link to the daemon.

pub mod anim;
pub mod app;
pub mod clock;
pub mod core_hud;
pub mod fonts;
pub mod hud;
pub mod link;
pub mod meter;
pub mod orb;
pub mod screenshot;
