//! Pruning, labels, risk and ids, on recorded accessibility trees. Runs on any OS.

use osd_host_linux::model::{Built, Capture, build};
use osd_protocol::{Element, Risk};

fn load(name: &str) -> Capture {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn find<'a>(b: &'a Built, role: &str, name: &str) -> Vec<&'a Element> {
    b.kept.iter().map(|k| &k.element).filter(|e| e.role == role && e.name == name).collect()
}

#[test]
fn window_first_then_content_then_other_apps() {
    let b = build(&load("compose"));
    let roles: Vec<&str> = b.kept.iter().map(|k| k.element.role.as_str()).collect();
    assert_eq!(roles[0], "window");
    assert_eq!(b.kept[0].element.name, "Compose");
    let apps: Vec<&str> = b.kept.iter().filter(|k| k.element.role == "app").map(|k| k.element.name.as_str()).collect();
    assert_eq!(apps, ["Files", "Terminal"], "the focused app is not listed as another app");
    assert!(roles.iter().rposition(|r| *r != "app") < roles.iter().position(|r| *r == "app"));
}

#[test]
fn unnamed_entries_take_the_label_beside_or_above_them() {
    let b = build(&load("compose"));
    assert_eq!(find(&b, "textfield", "To").len(), 1);
    assert_eq!(find(&b, "textfield", "Password").len(), 1);
    assert_eq!(find(&b, "textfield", "Message").len(), 1);
}

#[test]
fn labels_that_name_a_control_are_not_listed_twice() {
    let b = build(&load("compose"));
    assert!(find(&b, "text", "To").is_empty());
    assert!(find(&b, "text", "Message").is_empty());
    assert_eq!(find(&b, "text", "Just some text").len(), 1, "free text stays");
}

#[test]
fn password_value_is_never_read() {
    let b = build(&load("compose"));
    let p = &find(&b, "textfield", "Password")[0];
    assert!(p.flags.secure);
    assert_eq!(p.value, None);
    let to = &find(&b, "textfield", "To")[0];
    assert_eq!(to.value.as_deref(), Some("sam@example.com"));
    assert!(to.flags.editable);
}

#[test]
fn a_button_is_named_by_its_inner_label_and_not_listed_twice() {
    let b = build(&load("compose"));
    let del = find(&b, "button", "Delete draft");
    assert_eq!(del.len(), 1);
    assert_eq!(del[0].risk, Risk::Delete);
    assert!(find(&b, "text", "Delete draft").is_empty());
}

#[test]
fn risk_comes_from_the_label() {
    let b = build(&load("compose"));
    assert_eq!(find(&b, "button", "Send")[0].risk, Risk::Send);
    assert_eq!(find(&b, "button", "Save")[0].risk, Risk::None);
}

#[test]
fn hidden_offscreen_and_container_nodes_are_pruned() {
    let b = build(&load("compose"));
    let names: Vec<&str> = b.kept.iter().map(|k| k.element.name.as_str()).collect();
    assert!(!names.contains(&"Ghost"), "hidden subtree");
    assert!(!names.contains(&"Offscreen"), "outside the window");
    assert!(!b.kept.iter().any(|k| k.element.role == "group"), "a bare panel is not an element");
}

#[test]
fn checkbox_state_is_its_value_and_disabled_is_kept() {
    let b = build(&load("compose"));
    assert_eq!(find(&b, "checkbox", "Remember me")[0].value.as_deref(), Some("checked"));
    assert!(find(&b, "button", "Disabled")[0].flags.disabled);
}

#[test]
fn ids_are_stable_unique_and_tell_duplicates_apart() {
    let a = build(&load("compose"));
    let b = build(&load("compose"));
    let ids = |x: &Built| x.kept.iter().map(|k| k.element.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&a), ids(&b), "same tree, same ids");
    let mut sorted = ids(&a);
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), a.kept.len(), "no two elements share an id");
    let saves = find(&a, "button", "Save");
    assert_eq!(saves.len(), 2);
    assert_ne!(saves[0].id, saves[1].id);
}

#[test]
fn ids_survive_a_value_change_and_a_new_neighbour() {
    let base = build(&load("compose"));
    let mut cap = load("compose");
    // The user typed in the message field, and an unrelated button appeared at the end.
    cap.root.children[0].children[5].value = "Hello Sam, see you at 5".into();
    cap.root.children[0].children.push(
        serde_json::from_str(r#"{"role":"push button","name":"New","frame":{"x":500,"y":400,"w":60,"h":30},"actions":["click"]}"#).unwrap(),
    );
    let after = build(&cap);
    for name in ["To", "Password", "Message"] {
        assert_eq!(find(&base, "textfield", name)[0].id, find(&after, "textfield", name)[0].id, "{name} kept its id");
    }
    assert_eq!(find(&base, "button", "Send")[0].id, find(&after, "button", "Send")[0].id);
    let saves_before: Vec<_> = find(&base, "button", "Save").iter().map(|e| e.id.clone()).collect();
    let saves_after: Vec<_> = find(&after, "button", "Save").iter().map(|e| e.id.clone()).collect();
    assert_eq!(saves_before, saves_after);
}

#[test]
fn renaming_a_label_changes_only_that_elements_id() {
    let base = build(&load("compose"));
    let mut cap = load("compose");
    cap.root.children[0].children[10].name = "Stay signed in".into();
    let after = build(&cap);
    assert_eq!(find(&base, "button", "Send")[0].id, find(&after, "button", "Send")[0].id);
    assert!(find(&after, "checkbox", "Remember me").is_empty());
    assert_eq!(find(&after, "checkbox", "Stay signed in").len(), 1);
}

#[test]
fn accessible_id_wins_as_the_id_seed() {
    let mut cap = load("compose");
    cap.root.children[0].children[6].identifier = "send-btn".into();
    let a = build(&cap);
    cap.root.children[0].children[6].name = "Send now".into();
    let b = build(&cap);
    assert_eq!(find(&a, "button", "Send")[0].id, find(&b, "button", "Send now")[0].id);
}

#[test]
fn scene_renders_a_prompt_line_per_element() {
    let b = build(&load("compose"));
    let text = b.scene(7).render();
    assert!(text.contains(r#"textfield "Password" app=Mail value=<hidden>"#), "{text}");
    assert!(text.contains(r#"button "Send" app=Mail risk=send"#));
    assert!(!text.contains("hunter2"));
}

// A tree recorded from GNOME Calculator (GTK 4) in the live test.

#[test]
fn recorded_gtk4_calculator_has_every_key_once_as_a_button() {
    let b = build(&load("gtk4-calculator"));
    for key in ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "+", "−", "×", "÷", "=", "C", "(", ")", "%", "π", "√"] {
        assert_eq!(find(&b, "button", key).len(), 1, "key {key}");
        assert!(find(&b, "text", key).is_empty(), "the label inside key {key} is not a second element");
    }
    assert!(b.kept.len() < 40, "pruned from hundreds of nodes to {}", b.kept.len());
}

#[test]
fn recorded_gtk4_wrapper_buttons_appear_once_and_can_be_clicked() {
    let b = build(&load("gtk4-calculator"));
    for name in ["Basic", "Main Menu"] {
        let hits = find(&b, "button", name);
        assert_eq!(hits.len(), 1, "{name}");
        let kept = b.kept.iter().find(|k| k.element.id == hits[0].id).unwrap();
        assert!(kept.has_action, "{name} is the inner button that has the Click action");
    }
}

#[test]
fn recorded_gtk4_window_chrome_and_disabled_state() {
    let b = build(&load("gtk4-calculator"));
    assert!(find(&b, "button", "Undo")[0].flags.disabled);
    assert_eq!(find(&b, "button", "Close").len(), 1);
    assert_eq!(b.kept[0].element.role, "window");
    assert_eq!(b.kept[0].element.name, "Calculator");
    assert!(b.kept.iter().any(|k| k.element.flags.editable && k.element.role == "textfield"), "the expression field");
}

#[test]
fn recorded_ids_do_not_change_between_two_reads() {
    let a = build(&load("gtk4-calculator"));
    let b = build(&load("gtk4-calculator"));
    assert_eq!(a.kept.iter().map(|k| &k.element.id).collect::<Vec<_>>(), b.kept.iter().map(|k| &k.element.id).collect::<Vec<_>>());
}
