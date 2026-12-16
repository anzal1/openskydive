//! The offline desktop and the scripted brain behind `--fake-host --brain fake`.
//!
//! The fake desktop is a Dock with one app in it. Opening any app brings up a window with one
//! editable text area. The scripted brain turns a plain sentence such as
//! `open notes and type hello` into the lines a real brain would write.

use osd_brain::{FakeBrain, Reply};
use osd_core::testing::FakeHost;
use osd_protocol::{Bounds, Command, Effect, Element, ElementRef, Flags, Risk, Scene};

/// The text area every fake app window has.
pub const BODY_REF: &str = "e2";

fn element(id: &str, role: &str, name: &str, app: &str, bounds: Bounds, flags: Flags) -> Element {
    Element { id: ElementRef::new(id), role: role.into(), name: name.into(), value: None, app: app.into(), bounds, flags, risk: Risk::None }
}

fn dock() -> Element {
    element("e1", "dock_item", "Notes", "Dock", Bounds { x: 620.0, y: 820.0, w: 56.0, h: 56.0 }, Flags::default())
}

fn before() -> Scene {
    Scene { revision: 1, elements: vec![dock()] }
}

fn after(app: &str) -> Scene {
    let flags = Flags { editable: true, focused: true, ..Flags::default() };
    let body = element(BODY_REF, "textarea", "Note body", app, Bounds { x: 380.0, y: 200.0, w: 680.0, h: 420.0 }, flags);
    Scene { revision: 2, elements: vec![dock(), body] }
}

/// One step of a scripted request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Open(String),
    Type(String),
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// `open notes and type hello` becomes `[Open("Notes"), Type("hello")]`. Words that fit neither
/// verb are ignored, the way the real brain would drop what it cannot do.
pub fn parse_script(script: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut rest = script.trim();
    while !rest.is_empty() {
        let lower = rest.to_lowercase();
        let (verb, len) = if lower.starts_with("open ") {
            ("open", 5)
        } else if lower.starts_with("type ") {
            ("type", 5)
        } else {
            break;
        };
        let body = &rest[len..];
        let end = body.to_lowercase().find(" and open ").or_else(|| body.to_lowercase().find(" and type ")).unwrap_or(body.len());
        let arg = body[..end].trim();
        if !arg.is_empty() {
            steps.push(if verb == "open" { Step::Open(capitalize(arg)) } else { Step::Type(arg.to_owned()) });
        }
        rest = body[end..].trim_start().strip_prefix("and ").unwrap_or("").trim_start();
    }
    steps
}

/// The brain's replies. An `open` ends a reply (the screen is new, the controller asks again).
pub fn script_brain(steps: &[Step]) -> FakeBrain {
    let mut replies = Vec::new();
    let mut cur = Reply::new();
    let mut first = true;
    let mut line = |cur: Reply, text: &str| {
        let delay = if std::mem::take(&mut first) { 60 } else { 25 };
        cur.line(delay, text)
    };
    for step in steps {
        match step {
            Step::Open(app) => {
                cur = line(cur, &format!("think {} is not open yet", app.to_lowercase()));
                cur = line(cur, &format!("open {app}"));
                cur = line(cur, "done");
                replies.push(std::mem::take(&mut cur));
            }
            Step::Type(text) => {
                let quoted = serde_json::to_string(text).expect("strings serialise");
                cur = line(cur, &format!("type #{BODY_REF} {quoted}"));
            }
        }
    }
    cur = line(cur, "done");
    replies.push(cur);
    FakeBrain::new(replies)
}

/// The fake desktop for a script: opening any app named in it swaps in a window.
pub fn script_host(steps: &[Step]) -> FakeHost {
    let mut host = FakeHost::new(before());
    for step in steps {
        if let Step::Open(app) = step {
            host = host.on_act(Command::Open { app: app.clone() }, Effect::AppOpened, Some(after(app)));
        }
    }
    host
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_and_type() {
        assert_eq!(parse_script("open notes and type hello"), vec![Step::Open("Notes".into()), Step::Type("hello".into())]);
        assert_eq!(parse_script("Type hello world"), vec![Step::Type("hello world".into())]);
        assert!(parse_script("make me a sandwich").is_empty());
    }
}
