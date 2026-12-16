//! A small rule brain for the demo (`--brain fake` without `--script`).
//!
//! It reads the same turn text a real brain gets (the screen as one line per element, what is
//! already done, what the user said) and answers in the same command grammar, so the whole app
//! runs with no bridge and no key. It understands plain sentences:
//!
//! ```text
//! open gedit and type hello world
//! open calculator and type 6*7 and press return
//! click 7
//! scroll down 5
//! ```
//!
//! Verbs: `open`, `type` (into the focused text field, else the first one), `click` (a button,
//! link or menu item by its name), `press` (a key combo) and `scroll`. It is not a language
//! model: anything else gets a `think` line saying what it can do.

use osd_brain::{Brain, BrainError, Capabilities, DeltaStream, Session, Turn};

#[derive(Clone, Default)]
pub struct DemoBrain;

pub struct DemoSession;

impl Brain for DemoBrain {
    type Session = DemoSession;

    fn name(&self) -> String {
        "demo rules".into()
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { streaming: true, ..Capabilities::default() }
    }

    async fn open(&self, _system: &str) -> Result<DemoSession, BrainError> {
        Ok(DemoSession)
    }
}

impl Session for DemoSession {
    async fn send(&mut self, turn: Turn) -> Result<DeltaStream, BrainError> {
        let reply = answer(&turn.text);
        Ok(DeltaStream::spawn(|tx| async move {
            for line in reply {
                // A short pause per line so the island shows each step, like a streaming brain.
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                if tx.send(Ok(format!("{line}\n"))).await.is_err() {
                    return;
                }
            }
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Open(String),
    Type(String),
    Click(String),
    Press(String),
    Scroll(String, i32),
}

const VERBS: [&str; 6] = ["open", "type", "click", "press", "scroll", "launch"];

/// The app names people say, mapped to what the Linux host can find in the desktop files.
fn app_name(said: &str) -> String {
    match said.trim().to_lowercase().as_str() {
        "editor" | "text editor" | "notes" | "notepad" | "text" => "gedit".into(),
        "calc" | "calculator" => "calculator".into(),
        "files" | "file manager" | "folder" | "explorer" => "pcmanfm".into(),
        "browser" | "web" | "internet" => "firefox".into(),
        other => other.into(),
    }
}

fn parse_steps(said: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut rest = said.trim().trim_end_matches('.');
    while !rest.is_empty() {
        let lower = rest.to_lowercase();
        let Some(verb) = VERBS.iter().find(|v| lower.starts_with(&format!("{v} "))) else { break };
        let body = &rest[verb.len() + 1..];
        let body_lower = body.to_lowercase();
        // The next verb after " and " or " then " ends this step's argument.
        let end = VERBS
            .iter()
            .flat_map(|v| [format!(" and {v} "), format!(" then {v} ")])
            .filter_map(|sep| body_lower.find(&sep))
            .min()
            .unwrap_or(body.len());
        let arg = body[..end].trim();
        if !arg.is_empty() {
            steps.extend(match *verb {
                "open" | "launch" => Some(Step::Open(app_name(arg))),
                "type" => Some(Step::Type(arg.trim_matches('"').to_owned())),
                "click" => Some(Step::Click(arg.trim_matches('"').to_owned())),
                "press" => Some(Step::Press(arg.to_owned())),
                _ => scroll(arg),
            });
        }
        let after = body[end..].trim_start();
        rest = ["and ", "then "].iter().find_map(|w| after.strip_prefix(w)).unwrap_or("").trim_start();
    }
    steps
}

fn scroll(arg: &str) -> Option<Step> {
    let mut words = arg.split_whitespace();
    let dir = words.next()?.to_lowercase();
    if !["up", "down", "left", "right"].contains(&dir.as_str()) {
        return None;
    }
    Some(Step::Scroll(dir, words.next().and_then(|n| n.parse().ok()).unwrap_or(3)))
}

struct Line<'a> {
    id: &'a str,
    role: &'a str,
    name: String,
    focused: bool,
    disabled: bool,
}

/// `#e12 button "Save" app=Notes value="x" focused` -> its parts. The name is a JSON string.
fn parse_element(line: &str) -> Option<Line<'_>> {
    let rest = line.strip_prefix('#')?;
    let (id, rest) = rest.split_once(' ')?;
    let (role, rest) = rest.split_once(' ')?;
    let mut it = serde_json::Deserializer::from_str(rest).into_iter::<String>();
    let name = it.next()?.ok()?;
    let tail = &rest[it.byte_offset()..];
    Some(Line {
        id,
        role,
        name,
        focused: tail.split_whitespace().any(|w| w == "focused"),
        disabled: tail.split_whitespace().any(|w| w == "disabled"),
    })
}

fn find_field<'a>(els: &'a [Line<'a>]) -> Option<&'a Line<'a>> {
    els.iter().find(|e| e.role == "textfield" && e.focused).or_else(|| els.iter().find(|e| e.role == "textfield"))
}

fn find_clickable<'a>(els: &'a [Line<'a>], name: &str) -> Option<&'a Line<'a>> {
    let want = name.to_lowercase();
    let ok = |e: &&Line| !e.disabled && matches!(e.role, "button" | "link" | "menuitem" | "checkbox" | "radio" | "tab" | "row");
    els.iter()
        .filter(ok)
        .find(|e| e.name.to_lowercase() == want)
        .or_else(|| els.iter().filter(ok).find(|e| e.name.to_lowercase().contains(&want)))
}

/// What the user said, from the `User said: "..."` line (a Rust debug string).
fn said(turn: &str) -> String {
    let Some(i) = turn.rfind("User said: ") else { return String::new() };
    let raw = turn[i + "User said: ".len()..].trim();
    let inner = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(raw);
    inner.replace("\\\"", "\"").replace("\\\\", "\\")
}

fn answer(turn: &str) -> Vec<String> {
    if turn.contains("Mode: SPECULATIVE") {
        return vec!["done".into()]; // Nothing is started early here; the final transcript carries the whole sentence.
    }
    let steps = parse_steps(&said(turn));
    if steps.is_empty() {
        return vec!["think I am a rule brain: try open <app>, type <text>, click <name>, press <keys>, scroll down".into(), "done".into()];
    }
    let done_line = turn.lines().find_map(|l| l.strip_prefix("Done so far: ")).unwrap_or("nothing");
    let done_n = if done_line == "nothing" { 0 } else { done_line.split("; ").filter(|c| *c != "done").count() };
    let els: Vec<Line> = turn.lines().filter_map(parse_element).collect();

    let mut out = Vec::new();
    if done_n == 0 && steps.len() > 1 {
        out.push(format!("plan {}", steps.len()));
    }
    for step in steps.iter().skip(done_n) {
        match step {
            Step::Open(app) => {
                out.push(format!("think {app} is not open yet"));
                out.push(format!("open {app}"));
                out.push("done".into()); // the screen is new: the controller asks again
                return out;
            }
            Step::Type(text) => match find_field(&els) {
                Some(f) => out.push(format!("type #{} {}", f.id, serde_json::to_string(text).expect("strings serialise"))),
                None => {
                    out.push("think there is no text field on screen".into());
                    break;
                }
            },
            Step::Click(name) => match find_clickable(&els, name) {
                Some(b) => out.push(format!("click #{}", b.id)),
                None => {
                    out.push(format!("think I cannot find \"{name}\" on screen"));
                    break;
                }
            },
            Step::Press(combo) => out.push(format!("key {}", combo.to_lowercase().replace(' ', "+"))),
            Step::Scroll(dir, n) => out.push(format!("scroll {dir} {n}")),
        }
    }
    out.push("done".into());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(screen: &str, done: &str, said: &str) -> String {
        format!("Screen (rev 3):\n{screen}\nDone so far: {done}\nMode: FINAL\nUser said: {said:?}")
    }

    #[test]
    fn splits_a_sentence_into_steps() {
        assert_eq!(
            parse_steps("open notes and type hello world and press ctrl+s"),
            vec![Step::Open("gedit".into()), Step::Type("hello world".into()), Step::Press("ctrl+s".into())]
        );
        assert_eq!(parse_steps("scroll down 5"), vec![Step::Scroll("down".into(), 5)]);
        assert!(parse_steps("make me a sandwich").is_empty());
    }

    #[test]
    fn opens_first_then_stops_for_the_new_screen() {
        let r = answer(&turn("#e1 window \"Dock\"", "nothing", "open calculator and type 6*7"));
        assert_eq!(r, ["plan 2", "think calculator is not open yet", "open calculator", "done"]);
    }

    #[test]
    fn types_into_the_focused_field_after_the_open() {
        let screen =
            "#e1 window \"Calculator\" app=Calculator\n#e2 textfield \"Display\" app=Calculator value=\"\" focused\n#e3 button \"7\"";
        let r = answer(&turn(screen, "open calculator", "open calculator and type 6*7 and press return"));
        assert_eq!(r, ["type #e2 \"6*7\"", "key return", "done"]);
    }

    #[test]
    fn clicks_by_name_and_says_so_when_it_cannot() {
        let screen = "#e3 button \"7\"\n#e4 button \"Save\" disabled\n#e5 button \"Save as\"";
        assert_eq!(answer(&turn(screen, "nothing", "click 7")), ["click #e3", "done"]);
        assert_eq!(answer(&turn(screen, "nothing", "click save")), ["click #e5", "done"]);
        assert!(answer(&turn(screen, "nothing", "click nope"))[0].starts_with("think I cannot find"));
    }

    #[test]
    fn speculative_turns_do_nothing() {
        let t = turn("#e1 button \"x\"", "nothing", "open gedit").replace("FINAL", "SPECULATIVE");
        assert_eq!(answer(&t), ["done"]);
    }
}
