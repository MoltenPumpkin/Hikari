//! Hikari's HUD.
//!
//! * [`hud`]: reusable drawing components (glow strokes, rings, brackets,
//!   rulers, letter-spaced labels).
//! * [`orb`]: the voice orb.
//! * [`meter`]: the voice level bars under the orb.
//! * [`media`]: the now-playing panel and its cancellation scope.
//! * [`core_hud`]: the Core HUD layout.
//! * [`dashboard`]: grid dashboards.
//! * [`widgets`]: the widgets dashboards are made of, by name.
//! * [`boot`]: the boot sequence.
//! * [`overlay`]: identify cards and toasts.
//! * [`surface`]: where each window goes.
//! * [`app`]: the `hikari-shell` process: window management, animation and
//!   the link to the daemon.

pub mod anim;
pub mod app;
pub mod boot;
pub mod clock;
pub mod core_hud;
pub mod dashboard;
pub mod fonts;
pub mod hud;
pub mod link;
pub mod media;
pub mod meter;
pub mod orb;
pub mod overlay;
pub mod screenshot;
pub mod surface;
pub mod widgets;
