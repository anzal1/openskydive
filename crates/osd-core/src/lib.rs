//! The openskydive controller. It owns time, perception, permissions and the hands; brains only
//! propose. See `docs/architecture.md`.
//!
//! Flow: host events come in ([`Controller::handle`] or [`Controller::run`]); a new utterance, a
//! revised transcript or a user takeover bumps the generation and drops whatever was planned
//! before. A planning pass sends the brain a cache-friendly turn (fixed system prompt, then the
//! scene, then the diff and the utterance), parses the reply one line at a time and fires each
//! command through a pre-fire recheck and the [`Policy`]. Risky commands are staged with a
//! countdown; policy errors hold.

mod controller;
mod policy;
pub mod prompt;
pub mod testing;

pub use controller::{Config, Controller, Report, ReportKind, Timing};
pub use policy::{DefaultPolicy, Mode, Policy, PolicyError, Request, Verdict};
