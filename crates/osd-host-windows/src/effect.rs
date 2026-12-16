//! Telling what an action changed, from two cheap snapshots of the front window.
//! Plain data, so it is tested on any OS.

use osd_protocol::Effect;

/// A fingerprint of what the user would see change: the front window, its title, how many
/// top-level windows are open, the focused element and the target's value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Probe {
    pub pid: u32,
    /// The front window's handle.
    pub hwnd: isize,
    pub window_title: String,
    pub windows: usize,
    /// Control type, name and value of the focused element.
    pub focus: (String, String, String),
    pub target_value: String,
}

/// What changed between two probes, in the protocol's terms.
pub fn effect_of(before: &Probe, after: &Probe) -> Effect {
    if before.pid != after.pid || after.windows > before.windows {
        Effect::AppOpened
    } else if before.hwnd != after.hwnd || before.window_title != after.window_title || before.windows != after.windows {
        Effect::ScreenChanged
    } else if before.focus != after.focus || before.target_value != after.target_value {
        Effect::Local
    } else {
        Effect::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> Probe {
        Probe {
            pid: 10,
            hwnd: 100,
            window_title: "Untitled".into(),
            windows: 3,
            focus: ("Edit".into(), "Text".into(), String::new()),
            target_value: String::new(),
        }
    }

    #[test]
    fn nothing_changed() {
        assert_eq!(effect_of(&p(), &p()), Effect::None);
    }

    #[test]
    fn typing_is_local() {
        let mut after = p();
        after.target_value = "hello".into();
        assert_eq!(effect_of(&p(), &after), Effect::Local);
        let mut moved = p();
        moved.focus.1 = "Subject".into();
        assert_eq!(effect_of(&p(), &moved), Effect::Local);
    }

    #[test]
    fn new_app_or_dialog_opens() {
        let mut other = p();
        other.pid = 11;
        assert_eq!(effect_of(&p(), &other), Effect::AppOpened);
        let mut dialog = p();
        dialog.windows = 4;
        assert_eq!(effect_of(&p(), &dialog), Effect::AppOpened);
    }

    #[test]
    fn title_or_window_change_is_a_new_screen() {
        let mut saved = p();
        saved.window_title = "notes.txt".into();
        assert_eq!(effect_of(&p(), &saved), Effect::ScreenChanged);
        let mut closed = p();
        closed.windows = 2;
        assert_eq!(effect_of(&p(), &closed), Effect::ScreenChanged);
    }
}
