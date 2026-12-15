//! The one-line command grammar a brain writes. One command per line, nothing else.
//!
//! ```text
//! click #e1
//! type #e3 "Sam"        (JSON string: the field's whole new value, one line)
//! key cmd+s
//! open Mail
//! think the mail app is not open yet
//! done
//! ```
//!
//! `think` lines are for the log and the overlay; they never act. Lines that match no verb
//! (prose, code fences, blank lines) are ignored by [`parse_line`] callers.

use crate::{Command, ElementRef};

/// Fixed part of every system prompt. Stable across turns so provider prompt caches hit.
pub const GRAMMAR_PROMPT: &str = r#"Reply ONLY with command lines, one per line, no prose, no code fences:
click #e1
type #e3 "text"   (replaces the field's whole value; the text is a JSON string on one line)
key cmd+s
open Mail
think <short reason, optional>
done
Use only refs that are on screen now. If an app you need is not open, `open` it and then STOP with `done`: you will be called again with the new screen."#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Act(Command),
    Think(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("not a command line")]
    NotCommand,
    #[error("`{verb}` is missing {what}")]
    Missing { verb: &'static str, what: &'static str },
    #[error("type text must be a JSON string, got {0}")]
    BadText(String),
}

/// Parse one complete line.
pub fn parse_line(line: &str) -> Result<Line, ParseError> {
    let line = line.trim();
    let (verb, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(v, r)| (v, r.trim()));
    match verb.to_ascii_lowercase().as_str() {
        "click" => match rest.split_whitespace().next() {
            Some(r) => Ok(Line::Act(Command::Click { target: ElementRef::new(r) })),
            None => Err(ParseError::Missing { verb: "click", what: "a #ref" }),
        },
        "type" => {
            let (r, text) =
                rest.split_once(char::is_whitespace).ok_or(ParseError::Missing { verb: "type", what: "a #ref and a quoted text" })?;
            let text: String =
                serde_json::from_str(text.trim()).map_err(|_| ParseError::BadText(text.trim().chars().take(40).collect()))?;
            Ok(Line::Act(Command::Type { target: ElementRef::new(r), text }))
        }
        "key" if !rest.is_empty() => Ok(Line::Act(Command::Key { combo: rest.to_owned() })),
        "key" => Err(ParseError::Missing { verb: "key", what: "a key combo" }),
        "open" if !rest.is_empty() => Ok(Line::Act(Command::Open { app: rest.to_owned() })),
        "open" => Err(ParseError::Missing { verb: "open", what: "an app name" }),
        "think" => Ok(Line::Think(rest.to_owned())),
        "done" => Ok(Line::Act(Command::Done)),
        _ => Err(ParseError::NotCommand),
    }
}

/// Turns arbitrary stream chunks into whole lines, so a command is parsed (and can fire) the
/// moment its line closes, not when the reply ends.
#[derive(Debug, Default)]
pub struct LineBuffer {
    buf: String,
}

impl LineBuffer {
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        self.buf.push_str(chunk);
        let mut out = Vec::new();
        while let Some(i) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=i).collect();
            out.push(line.trim_end().to_owned());
        }
        out
    }

    /// The unterminated last line, if the stream ended without a newline.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.buf);
        (!rest.trim().is_empty()).then(|| rest.trim().to_owned())
    }
}
