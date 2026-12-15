use osd_protocol::wire::{FromHost, ToHost, decode_line, encode_line};
use osd_protocol::*;

fn el(id: &str, role: &str, label: &str, value: Option<&str>) -> Element {
    Element {
        id: ElementRef::new(id),
        role: role.into(),
        name: label.into(),
        value: value.map(Into::into),
        app: "Mail".into(),
        bounds: Bounds { x: 1.0, y: 2.0, w: 3.0, h: 4.0 },
        flags: Flags::default(),
        risk: Risk::None,
    }
}

#[test]
fn diff_reports_added_removed_changed_and_apply_reproduces_the_new_scene() {
    let old = Scene {
        revision: 1,
        elements: vec![el("e1", "textfield", "To", None), el("e2", "button", "Send", None), el("e3", "button", "Close", None)],
    };
    let new = Scene {
        revision: 2,
        elements: vec![el("e1", "textfield", "To", Some("Sam")), el("e2", "button", "Send", None), el("e4", "button", "Undo", None)],
    };
    let diff = old.diff(&new);
    assert_eq!(diff.removed, vec![ElementRef::new("e3")]);
    assert_eq!(diff.added.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["e4"]);
    assert_eq!(diff.changed.len(), 1);
    assert_eq!(diff.changed[0].value.as_deref(), Some("Sam"));
    assert_eq!((diff.from_revision, diff.to_revision, diff.churn()), (1, 2, 2));
    assert!(old.diff(&old).is_empty());

    let mut rebuilt = old.clone();
    rebuilt.apply(&diff);
    let sorted = |s: &Scene| {
        let mut v = s.elements.clone();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    };
    assert_eq!(sorted(&rebuilt), sorted(&new));
    assert_eq!(rebuilt.revision, 2);
}

#[test]
fn wire_lines_round_trip_and_stay_one_line() {
    let msgs = vec![
        ToHost::Act { id: 7, command: Command::Type { target: ElementRef::new("#e3"), text: "line1\nline2".into() } },
        ToHost::Scene { id: 8 },
    ];
    for m in msgs {
        let line = encode_line(&m);
        assert_eq!(line.matches('\n').count(), 1, "exactly one newline, at the end");
        assert_eq!(decode_line::<ToHost>(&line).unwrap(), m);
    }
    let ev = FromHost::Event { event: Event::SpeechFinal { utterance: 2, text: "send it".into() } };
    assert_eq!(decode_line::<FromHost>(&encode_line(&ev)).unwrap(), ev);
    // a host in another language writes this by hand
    let raw = r#"{"type":"scene","id":1,"scene":{"revision":3,"elements":[{"ref":"e1","role":"button","label":"OK","app":"Notes"}]}}"#;
    match decode_line::<FromHost>(raw).unwrap() {
        FromHost::Scene { scene, .. } => assert_eq!(scene.elements[0].id.as_str(), "e1"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn grammar_round_trips_every_command_and_survives_split_chunks() {
    use osd_protocol::grammar::{Line, LineBuffer, ParseError, parse_line};
    let cmds = [
        Command::Click { target: ElementRef::new("e1") },
        Command::Type { target: ElementRef::new("#e3"), text: "Dear \"Sam\",\nthanks \u{e9}".into() },
        Command::Key { combo: "cmd+s".into() },
        Command::Open { app: "Mail".into() },
        Command::Done,
    ];
    for c in cmds {
        let line = c.to_line();
        assert!(!line.contains('\n'));
        assert_eq!(parse_line(&line).unwrap(), Line::Act(c));
    }
    assert_eq!(parse_line("think need the mail app").unwrap(), Line::Think("need the mail app".into()));
    assert_eq!(parse_line("```"), Err(ParseError::NotCommand));
    assert!(matches!(parse_line("type #e1 Sam"), Err(ParseError::BadText(_))));

    let mut buf = LineBuffer::default();
    let mut lines = buf.push("cli");
    lines.extend(buf.push("ck #e1\nthink x\ndo"));
    assert_eq!(lines, ["click #e1", "think x"]);
    assert_eq!(buf.finish().as_deref(), Some("do"));
}
