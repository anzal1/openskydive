//! The openskydive host protocol.
//!
//! A host is anything that can show the controller a screen and perform actions on it: a macOS
//! accessibility bridge, a Linux AT-SPI bridge, a browser sandbox. This crate holds the types
//! they exchange, a line-delimited JSON wire format so a host can be written in any language,
//! and the async [`Host`] trait for hosts written in Rust.

mod command;
mod event;
pub mod grammar;
mod host;
mod scene;
pub mod wire;

pub use command::{ActionResult, Command, Effect, Reflex};
pub use event::{Event, Gen, Notice};
pub use host::{Host, HostError};
pub use scene::{Bounds, Element, ElementChange, ElementRef, Flags, Risk, Scene, SceneDiff};

/// JSON string literal, so every prompt and grammar line stays on one line.
pub(crate) fn quote(s: &str) -> String {
    serde_json::to_string(s).expect("strings always serialise")
}
