//! The one-line command grammar a brain writes. One command per line, nothing else.
//!
//! ```text
//! click #e1
//! type #e3 "Sam"        (JSON string: the field's whole new value, one line)
//! key cmd+s
//! open Mail
//! scroll down 3         (also: up, left, right; optional #ref first; the count is lines, default 3)
//! plan 3                (optional: how many steps the whole request will take)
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
scroll down 3   (or up, left, right; `scroll #e4 down 3` scrolls that element; the number is lines)
plan 3   (optional, first line only: how many actions the whole request needs)
think <short reason, optional>
done
Use only refs that are on screen now. If an app you need is not open, `open` it and then STOP with `done`: you will be called again with the new screen."#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Act(Command),
    Think(String),
    /// How many actions the whole request will take, for the island's "2 of 3".
    Plan(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("not a command line")]
    NotCommand,
    #[error("`{verb}` is missing {what}")]
    Missing { verb: &'static str, what: &'static str },
    #[error("type text must be a JSON string, got {0}")]
    BadText(String),
    #[error("scroll needs a direction (up, down, left or right) and optionally a line count")]
    BadScroll,
    #[error("plan needs a whole number of steps")]
    BadPlan,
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
        "scroll" => parse_scroll(rest),
        "plan" => match rest.split_whitespace().next().and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=99).contains(n)) {
            Some(n) => Ok(Line::Plan(n)),
            None => Err(ParseError::BadPlan),
        },
        "think" => Ok(Line::Think(rest.to_owned())),
        "done" => Ok(Line::Act(Command::Done)),
        _ => Err(ParseError::NotCommand),
    }
}

/// `scroll [#ref] <up|down|left|right> [lines]`.
fn parse_scroll(rest: &str) -> Result<Line, ParseError> {
    let mut words = rest.split_whitespace().peekable();
    let target = words.next_if(|w| w.starts_with('#')).map(ElementRef::new);
    let dir = words.next().map(str::to_ascii_lowercase).ok_or(ParseError::BadScroll)?;
    let lines = match words.next() {
        Some(n) => n.parse::<i32>().ok().filter(|n| (1..=200).contains(n)).ok_or(ParseError::BadScroll)?,
        None => 3,
    };
    let (dx, dy) = match dir.as_str() {
        "down" => (0, lines),
        "up" => (0, -lines),
        "right" => (lines, 0),
        "left" => (-lines, 0),
        _ => return Err(ParseError::BadScroll),
    };
    Ok(Line::Act(Command::Scroll { target, dx, dy }))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn act(line: &str) -> Command {
        match parse_line(line) {
            Ok(Line::Act(c)) => c,
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn scroll_parses_direction_count_and_target() {
        assert_eq!(act("scroll down"), Command::Scroll { target: None, dx: 0, dy: 3 });
        assert_eq!(act("scroll up 10"), Command::Scroll { target: None, dx: 0, dy: -10 });
        assert_eq!(act("SCROLL Right 2"), Command::Scroll { target: None, dx: 2, dy: 0 });
        assert_eq!(act("scroll left 5"), Command::Scroll { target: None, dx: -5, dy: 0 });
        assert_eq!(act("scroll #e4 down 7"), Command::Scroll { target: Some(ElementRef::new("e4")), dx: 0, dy: 7 });
    }

    #[test]
    fn scroll_rejects_nonsense_and_round_trips() {
        for bad in ["scroll", "scroll sideways", "scroll down 0", "scroll down lots", "scroll #e1"] {
            assert_eq!(parse_line(bad), Err(ParseError::BadScroll), "{bad}");
        }
        for line in ["scroll down 3", "scroll up 8", "scroll #e4 left 2", "scroll right 1"] {
            assert_eq!(act(line).to_line(), line);
        }
    }

    #[test]
    fn plan_gives_a_step_total() {
        assert_eq!(parse_line("plan 3"), Ok(Line::Plan(3)));
        assert_eq!(parse_line("plan"), Err(ParseError::BadPlan));
        assert_eq!(parse_line("plan 0"), Err(ParseError::BadPlan));
    }
}
