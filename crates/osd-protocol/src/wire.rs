//! Line-delimited JSON: one message per line, UTF-8, `\n` terminated.
//!
//! The controller sends [`ToHost`] and reads [`FromHost`]. Requests carry an `id` that the reply echoes.

use crate::{ActionResult, Command, Event, Notice, Reflex, Scene};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToHost {
    Scene { id: u64 },
    Reflexes { id: u64 },
    Act { id: u64, command: Command },
    Notice { notice: Notice },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromHost {
    Scene { id: u64, scene: Scene },
    Reflexes { id: u64, reflexes: Vec<Reflex> },
    Act { id: u64, result: ActionResult },
    Error { id: u64, message: String },
    Event { event: Event },
}

#[derive(Debug, thiserror::Error)]
#[error("bad protocol line: {0}")]
pub struct WireError(#[from] serde_json::Error);

/// Serialise one message as a single line, newline included.
pub fn encode_line<T: Serialize>(msg: &T) -> String {
    let mut s = serde_json::to_string(msg).expect("protocol types always serialise");
    s.push('\n');
    s
}

pub fn decode_line<T: DeserializeOwned>(line: &str) -> Result<T, WireError> {
    Ok(serde_json::from_str(line.trim())?)
}
