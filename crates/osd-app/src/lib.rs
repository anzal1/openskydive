//! The openskydive app: one binary that wires config, a brain, a host, a hotkey, a typed command
//! bar and the overlay around the controller.
//!
//! - `config`: `~/.config/openskydive/config.toml`.
//! - `runtime`: `runtime::run_headless` (the acceptance path, no window) and `runtime::drive`
//!   (the live loop that the overlay and the hotkey feed).
//! - `observed`: a host wrapper so the overlay and the timeline hear every notice and action.
//! - `input`: `input::AppCommand` and the `input::VoiceInput` seam for the voice lane.
//! - `demo_brain`: a rule brain that drives a real desktop with no bridge (`--brain fake`).
//! - `voice`: starts the voice lane (microphone, VAD, speech to text) from `[voice]` in the config.
//! - `fake`: the offline desktop and scripted brain behind `--fake-host --brain fake`.

pub mod config;
pub mod demo_brain;
pub mod fake;
pub mod hotkey;
pub mod input;
pub mod observed;
pub mod remote_voice;
pub mod runtime;
pub mod timeline;
pub mod voice;

pub use config::Config;
pub use runtime::{AppError, Outcome, drive, run_headless};
