//! Hikari's voice: microphone and speaker access, and the `hikari-voice`
//! worker that spots the wake word, records requests, transcribes them and
//! speaks replies.
//!
//! The daemon talks to the worker through [`protocol`]; everything else runs
//! inside the worker process, so a crash in the speech runtime never takes the
//! daemon down with it.

pub mod clap;
pub mod device;
pub mod engine;
pub mod espeak;
pub mod models;
pub mod protocol;
pub mod sherpa;
pub mod sound;
pub mod speaker;
pub mod spectrum;
pub mod worker;

pub use protocol::{Event, Request, Sound};
