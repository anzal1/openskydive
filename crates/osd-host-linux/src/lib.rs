//! Linux host for openskydive: drives any desktop app through AT-SPI2.
//!
//! - [`model`] turns a raw AT-SPI tree into a pruned [`osd_protocol::Scene`] with stable ids. It is
//!   plain data and tested on recorded fixtures, on any OS.
//! - [`keys`], [`desktop`] and [`session`] are pure helpers: key combos, `.desktop` matching and
//!   display-server detection.
//! - `LinuxHost` (Linux only) reads the real tree, acts with AT-SPI actions first and XTest input
//!   second, and streams focus, window and user-takeover events.
//!
//! On other operating systems the crate holds only the pure parts.

pub mod desktop;
pub mod keys;
pub mod model;
pub mod session;

#[cfg(target_os = "linux")]
mod a11y;
#[cfg(target_os = "linux")]
mod act;
#[cfg(target_os = "linux")]
mod events;
#[cfg(target_os = "linux")]
mod host;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub use host::LinuxHost;
