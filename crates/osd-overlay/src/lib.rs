//! The openskydive overlay, drawn natively with Rune.
//!
//! - [`model`]: what to show, derived from the controller's events, notices and reports. No drawing.
//! - [`view`]: the island (Listening, Acting, Waiting on you, Done, Paused) and the target ring.
//! - [`host`]: one transparent, click-through, always-on-top overlay per display.
//! - [`specimen`]: the same views on a flat canvas, for headless PNG renders.

pub mod host;
pub mod model;
pub mod specimen;
pub mod theme;
pub mod view;

pub use host::{OverlayHost, run};
pub use model::{ESC_WINDOW, Island, OverlayModel, Piece, Ring, RingTone, Transcript};
pub use view::{Action, OverlayState};
