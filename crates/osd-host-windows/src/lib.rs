//! Windows host for openskydive: drives any app through UI Automation.
//!
//! - [`model`] turns a raw UI Automation tree into a pruned [`osd_protocol::Scene`] with stable ids.
//!   It is plain data and tested on recorded fixtures on any OS.
//! - [`keys`] parses key combos into virtual-key codes, [`effect`] compares before and after probes.
//! - [`WindowsHost`] (Windows only) reads the real tree with one cached call, acts through UIA
//!   patterns or `SendInput`, and streams focus, window and user-takeover events.

pub mod effect;
pub mod keys;
pub mod model;

#[cfg(windows)]
mod act;
#[cfg(windows)]
mod apps;
#[cfg(windows)]
mod events;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod uia;

#[cfg(windows)]
pub use host::{WindowsHost, make_process_dpi_aware};
