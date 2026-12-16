//! Permission checks. None of these shows a system prompt.

use objc2_application_services::AXIsProcessTrusted;
use objc2_core_graphics::{CGPreflightListenEventAccess, CGPreflightScreenCaptureAccess};

/// What the process is allowed to do right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    /// Needed to read other apps' accessibility trees and press their controls.
    pub accessibility: bool,
    /// Needed for screenshots (not used by `scene()`).
    pub screen_recording: bool,
    /// Needed for the listen-only event tap that detects the user taking over.
    pub input_monitoring: bool,
}

/// `AXIsProcessTrusted`, without prompting.
pub fn accessibility_trusted() -> bool {
    // SAFETY: plain query with no arguments.
    unsafe { AXIsProcessTrusted() }
}

/// `CGPreflightScreenCaptureAccess`, without prompting.
pub fn screen_recording_granted() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// `CGPreflightListenEventAccess`, without prompting.
pub fn input_monitoring_granted() -> bool {
    CGPreflightListenEventAccess()
}

pub fn check() -> Permissions {
    Permissions {
        accessibility: accessibility_trusted(),
        screen_recording: screen_recording_granted(),
        input_monitoring: input_monitoring_granted(),
    }
}
