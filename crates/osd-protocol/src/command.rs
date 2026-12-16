use crate::ElementRef;
use serde::{Deserialize, Serialize};

/// One thing the agent can do. The brain proposes these as text lines; hosts execute them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Click, tap or activate an element.
    Click { target: ElementRef },
    /// Replace the whole value of a field.
    Type { target: ElementRef, text: String },
    /// A key combination such as `cmd+s`.
    Key { combo: String },
    /// Open an application by name.
    Open { app: String },
    /// Scroll `target` (the front window when `None`): `dy` lines down (negative is up), `dx`
    /// lines right (negative is left).
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<ElementRef>,
        #[serde(default)]
        dx: i32,
        #[serde(default)]
        dy: i32,
    },
    /// The plan is finished.
    Done,
}

impl Command {
    /// The grammar line for this command, as the brain would write it.
    pub fn to_line(&self) -> String {
        match self {
            Command::Click { target } => format!("click {target}"),
            Command::Type { target, text } => format!("type {target} {}", crate::quote(text)),
            Command::Key { combo } => format!("key {combo}"),
            Command::Open { app } => format!("open {app}"),
            Command::Scroll { target, dx, dy } => {
                let (dir, n) = match (*dx, *dy) {
                    (0, dy) if dy >= 0 => ("down", dy),
                    (0, dy) => ("up", -dy),
                    (dx, _) if dx > 0 => ("right", dx),
                    (dx, _) => ("left", -dx),
                };
                match target {
                    Some(t) => format!("scroll {t} {dir} {n}"),
                    None => format!("scroll {dir} {n}"),
                }
            }
            Command::Done => "done".to_owned(),
        }
    }

    pub fn target(&self) -> Option<&ElementRef> {
        match self {
            Command::Click { target } | Command::Type { target, .. } => Some(target),
            Command::Scroll { target, .. } => target.as_ref(),
            _ => None,
        }
    }
}

/// How much the screen moved because of an action, as far as the host can tell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    #[default]
    None,
    /// A small local change, such as a field filling in.
    Local,
    /// A new application or window appeared.
    AppOpened,
    /// Large parts of the screen were replaced.
    ScreenChanged,
}

impl Effect {
    /// Rest of a reply was planned against a screen that no longer exists.
    pub fn invalidates_plan(self) -> bool {
        matches!(self, Effect::AppOpened | Effect::ScreenChanged)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionResult {
    pub ok: bool,
    #[serde(default)]
    pub effect: Effect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Scene revision after the action, when the host knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_revision: Option<u64>,
}

impl ActionResult {
    pub fn ok(effect: Effect) -> Self {
        Self { ok: true, effect, error: None, scene_revision: None }
    }
    pub fn failed(error: impl Into<String>) -> Self {
        Self { ok: false, effect: Effect::None, error: Some(error.into()), scene_revision: None }
    }
}

/// A local shortcut: when the user says `phrase` (alone, at the start of an utterance), run
/// `command` at once. No model is involved. Risky targets are still staged by policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reflex {
    pub phrase: String,
    pub command: Command,
}
