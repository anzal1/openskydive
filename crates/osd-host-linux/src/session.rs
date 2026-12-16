//! Which display server the session runs, from the environment. Pure, so it is tested everywhere.

/// Where the session draws, from the environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    /// A native Wayland session: XTEST and XInput2 only see XWayland clients, so they are not used.
    Wayland,
    X11,
    Unknown,
}

pub fn session_from(xdg_session_type: Option<&str>, wayland_display: bool, display: bool) -> Session {
    match xdg_session_type.map(str::to_lowercase).as_deref() {
        Some("wayland") => Session::Wayland,
        Some("x11") if display => Session::X11,
        _ if wayland_display => Session::Wayland,
        _ if display => Session::X11,
        _ => Session::Unknown,
    }
}

pub fn session() -> Session {
    session_from(
        std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()),
        std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_detection() {
        assert_eq!(session_from(Some("wayland"), true, true), Session::Wayland);
        assert_eq!(session_from(Some("x11"), false, true), Session::X11);
        assert_eq!(session_from(None, true, true), Session::Wayland);
        assert_eq!(session_from(None, false, true), Session::X11);
        assert_eq!(session_from(None, false, false), Session::Unknown);
        assert_eq!(session_from(Some("tty"), false, true), Session::X11);
    }
}
