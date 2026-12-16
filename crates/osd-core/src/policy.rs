use osd_protocol::{Command, Element, Risk, Scene};

/// How sure the controller is about what the user wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The user is still talking. Only safe, reversible steps.
    Speculative,
    /// The utterance is final.
    Final,
    /// A local shortcut, no model involved.
    Reflex,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Speculative => "SPECULATIVE",
            Mode::Final => "FINAL",
            Mode::Reflex => "REFLEX",
        }
    }
}

pub struct Request<'a> {
    pub command: &'a Command,
    /// The target as it is on screen right now.
    pub target: Option<&'a Element>,
    pub mode: Mode,
    pub scene: &'a Scene,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Show `summary` with a countdown, then fire unless the user cancels.
    Stage {
        summary: String,
    },
    Hold {
        reason: String,
    },
}

#[derive(Debug, thiserror::Error)]
#[error("policy error: {0}")]
pub struct PolicyError(pub String);

/// Decides allow, hold or stage in microseconds. An `Err` is treated as a hold, never as allow.
pub trait Policy: Send + Sync + 'static {
    fn check(&self, req: &Request<'_>) -> Result<Verdict, PolicyError>;
}

/// Roles whose activation is reversible navigation, so it may run on partial speech.
const SAFE_CLICK_ROLES: [&str; 4] = ["dock_item", "tab", "app", "link"];

/// The built-in rules:
/// - secure and disabled targets are held;
/// - speculation allows only `open`, scrolling, typing into an editable field, and clicking navigation roles;
/// - anything with a `send`, `delete` or `pay` risk is staged (and never speculated).
pub struct DefaultPolicy;

impl Policy for DefaultPolicy {
    fn check(&self, req: &Request<'_>) -> Result<Verdict, PolicyError> {
        let hold = |reason: &str| Ok(Verdict::Hold { reason: reason.to_owned() });
        if let Some(t) = req.target {
            if t.flags.secure {
                return hold("secure field: the agent never types into or presses secrets");
            }
            if t.flags.disabled {
                return hold("target is disabled");
            }
        }
        if req.mode == Mode::Speculative {
            let safe = match (req.command, req.target) {
                (Command::Open { .. } | Command::Done | Command::Scroll { .. }, _) => true,
                (Command::Type { .. }, Some(t)) => t.flags.editable,
                (Command::Click { .. }, Some(t)) => t.risk == Risk::None && SAFE_CLICK_ROLES.contains(&t.role.as_str()),
                _ => false,
            };
            if !safe {
                return hold("not safe to do before the utterance is final");
            }
        }
        match req.target {
            Some(t) if t.risk != Risk::None => Ok(Verdict::Stage { summary: summarize(t, req.scene) }),
            _ => Ok(Verdict::Allow),
        }
    }
}

/// What the user is about to commit to: the button plus the filled-in fields next to it.
fn summarize(target: &Element, scene: &Scene) -> String {
    let fields: Vec<String> = scene
        .elements
        .iter()
        .filter(|e| e.app == target.app && e.flags.editable && !e.flags.secure)
        .filter_map(|e| {
            e.value.as_deref().filter(|v| !v.is_empty()).map(|v| format!("{}: {}", e.name, v.chars().take(40).collect::<String>()))
        })
        .collect();
    let what = format!("{} \"{}\" ({})", target.risk.as_str(), target.name, target.app);
    if fields.is_empty() { what } else { format!("{what} with {}", fields.join("; ")) }
}
