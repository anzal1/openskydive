//! macOS host for openskydive: drives any app through the Accessibility API.
//!
//! - [`model`] turns a raw accessibility tree into a pruned [`osd_protocol::Scene`] with stable ids.
//!   It is plain data and tested on recorded fixtures.
//! - [`MacHost`] (macOS only) reads the real tree, acts with `AXPress` or `CGEvent`, and streams
//!   focus, window, app and user-takeover events.

pub mod keys;
pub mod model;

#[cfg(target_os = "macos")]
mod act;
#[cfg(target_os = "macos")]
mod apps;
#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "macos")]
mod events;
#[cfg(target_os = "macos")]
mod host;
#[cfg(target_os = "macos")]
mod input;
#[cfg(target_os = "macos")]
pub mod perm;

#[cfg(target_os = "macos")]
pub use host::MacHost;
