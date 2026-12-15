use crate::ElementRef;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Cancellation generation. A new utterance, a revised transcript or a user takeover starts a new
/// one; anything planned or queued under an older generation is dropped before it can act.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Gen(pub u64);

impl Gen {
    pub fn next(self) -> Gen {
        Gen(self.0 + 1)
    }
}

impl fmt::Display for Gen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "g{}", self.0)
    }
}

/// Things a host (or its speech engine) tells the controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// Real, non-synthetic mouse or keyboard input. The host must filter out its own injected input.
    UserInput {
        #[serde(default)]
        t_ms: u64,
    },
    /// A revisable transcript of the utterance in progress.
    SpeechPartial {
        utterance: u64,
        text: String,
    },
    /// The user finished speaking. Utterance ids grow.
    SpeechFinal {
        utterance: u64,
        text: String,
    },
    SceneChanged {
        revision: u64,
    },
}

/// Things the controller tells the host, so it can draw feedback. Hosts may ignore all of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Notice {
    /// An action on `target` is about to happen: outline it.
    Intent {
        generation: Gen,
        target: ElementRef,
    },
    /// A risky action is waiting. Show `summary` with a countdown; the user can still cancel.
    Staged {
        generation: Gen,
        summary: String,
        countdown_ms: u64,
    },
    Unstaged {
        generation: Gen,
    },
    /// The user took over; the agent has stopped.
    Paused {
        generation: Gen,
    },
}
