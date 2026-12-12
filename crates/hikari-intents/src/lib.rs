//! Hikari's offline command router.
//!
//! Commands are data: TOML files of phrase templates with typed slots
//! ([`spec`]). The [`router::Router`] normalises what was said
//! ([`normalize`]), scores every command's templates with a fuzzy matcher
//! ([`template`]), parses slot values ([`slots`]) and splits utterances that
//! hold several commands.

pub mod calc;
pub mod normalize;
pub mod places;
pub mod router;
pub mod slots;
pub mod spec;
pub mod template;
pub mod units;

pub use router::{Level, Match, Part, Router, Routing, Thresholds};
pub use slots::{Lexicon, NoLexicon, TimeOfDay, Value};
pub use spec::CommandSpec;
