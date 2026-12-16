//! Pruning, label inference and id stability, on recorded UI Automation trees.

use osd_host_windows::model::{Built, Capture, build, control_type_name};
use osd_protocol::{Element, Risk};

fn read(name: &str) -> Capture {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn load(name: &str) -> Built {
    build(&read(name))
}

fn find<'a>(b: &'a Built, role: &str, name: &str) -> &'a Element {
    b.kept.iter().map(|k| &k.element).find(|e| e.role == role && e.name == name).unwrap_or_else(|| {
        panic!("no {role} named {name:?} in {:#?}", b.kept.iter().map(|k| (&k.element.role, &k.element.name)).collect::<Vec<_>>())
    })
}

#[test]
fn scene_starts_with_window_and_ends_with_other_apps() {
    let b = load("compose");
    let first = &b.kept[0].element;
    assert_eq!((first.role.as_str(), first.name.as_str(), first.app.as_str()), ("window", "New Message", "Mail"));
    let apps: Vec<&str> = b.kept.iter().filter(|k| k.element.role == "app").map(|k| k.element.name.as_str()).collect();
    assert_eq!(apps, ["Explorer", "Edge", "Slack"], "other running apps, not the front one");
    assert_eq!(b.running_apps.len(), 4);
}

#[test]
fn pruning_keeps_what_matters() {
    let b = load("compose");
    let roles: Vec<&str> = b.kept.iter().map(|k| k.element.role.as_str()).collect();
    for dropped in ["group", "toolbar"] {
        assert!(!roles.contains(&dropped), "{dropped} containers are pruned");
    }
    // The unlabelled icon image and the unlabelled icon-only button carry nothing.
    assert!(b.kept.iter().all(|k| k.element.role != "image"));
    assert!(find(&b, "button", "Send").bounds.w > 0.0);
    let l = load("login");
    let names: Vec<&str> = l.kept.iter().map(|k| k.element.name.as_str()).collect();
    assert!(!names.contains(&"Scrolled away"), "offscreen");
    assert!(!names.contains(&"Zero size"), "no area");
    assert!(!names.contains(&"Hidden below"), "outside the window");
}

#[test]
fn labels_come_from_the_best_source() {
    let b = load("compose");
    // nearby static text, to the left on the same line
    let to = find(&b, "textfield", "To:");
    assert_eq!(to.value.as_deref(), Some("sam@example.com"), "value is state, not the name");
    assert!(to.flags.focused && to.flags.editable);
    assert_eq!(find(&b, "textfield", "Subject:").value.as_deref(), Some("Lunch"));
    // Name wins for an edit that has one
    assert_eq!(find(&b, "textfield", "Message body").value.as_deref(), Some("Hi Sam, are you free at noon?"));
    // a button with no Name takes the text inside it
    assert_eq!(find(&b, "button", "Sender settings").role, "button");
    // disabled flag
    assert!(find(&b, "button", "Save").flags.disabled);
}

#[test]
fn text_above_labels_a_field_and_passwords_stay_hidden() {
    let b = load("login");
    let email = b.kept.iter().map(|k| &k.element).find(|e| e.role == "textfield" && !e.flags.secure).unwrap();
    assert_eq!(email.name, "Email", "label sits directly above the field");
    let pw = b.kept.iter().map(|k| &k.element).find(|e| e.flags.secure).unwrap();
    assert_eq!(pw.name, "Password");
    assert_eq!(pw.value, None, "a secure field never carries its value");
    assert!(!b.scene(1).render().contains("hunter2"));
    assert_eq!(find(&b, "checkbox", "Remember me").value.as_deref(), Some("1"));
}

#[test]
fn risk_follows_what_the_button_does() {
    let m = load("compose");
    assert_eq!(find(&m, "button", "Send").risk, Risk::Send);
    assert_eq!(find(&m, "button", "Delete draft").risk, Risk::Delete);
    assert_eq!(find(&m, "button", "Attach").risk, Risk::None);
    assert_eq!(find(&m, "button", "Sender settings").risk, Risk::None, "mentions send but does not send");
    let l = load("login");
    assert_eq!(find(&l, "button", "Buy premium").risk, Risk::Pay);
    assert_eq!(find(&l, "button", "Remove account").risk, Risk::Delete);
    assert_eq!(find(&l, "button", "Sign in").risk, Risk::None);
}

#[test]
fn ids_are_unique_and_stable_across_captures() {
    let a = load("compose");
    let b = load("compose_later");
    let mut seen = std::collections::HashSet::new();
    for k in &a.kept {
        assert!(seen.insert(k.element.id.clone()), "duplicate id {}", k.element.id);
    }
    // The second capture has a changed field value and a new banner group before the toolbar.
    for (role, name) in [
        ("button", "Send"),
        ("button", "Attach"),
        ("textfield", "To:"),
        ("textfield", "Subject:"),
        ("textfield", "Message body"),
        ("window", "New Message"),
    ] {
        assert_eq!(find(&a, role, name).id, find(&b, role, name).id, "{role} {name:?} keeps its id");
    }
    assert_eq!(find(&b, "textfield", "To:").value.as_deref(), Some("sam@example.com, priya@example.com"));
}

#[test]
fn identical_labels_get_distinct_but_repeatable_ids() {
    let a = load("login");
    let b = load("login");
    let cancels: Vec<_> = a.kept.iter().filter(|k| k.element.name == "Cancel").map(|k| k.element.id.clone()).collect();
    assert_eq!(cancels.len(), 2);
    assert_ne!(cancels[0], cancels[1]);
    let again: Vec<_> = b.kept.iter().filter(|k| k.element.name == "Cancel").map(|k| k.element.id.clone()).collect();
    assert_eq!(cancels, again);
}

#[test]
fn automation_id_keeps_id_when_the_label_changes() {
    let mut cap = read("login");
    let before = find(&build(&cap), "button", "Sign in").id.clone();
    let btn = cap.root.children.iter_mut().find(|c| c.automation_id == "primary-action").unwrap();
    btn.name = "Continue".into();
    let after = find(&build(&cap), "button", "Continue").id.clone();
    assert_eq!(before, after);
}

#[test]
fn a_text_only_document_is_the_editable_field() {
    // New Notepad exposes a Document with the Text pattern and no Value pattern.
    let b = load("notepad");
    let doc = find(&b, "textfield", "Text editor");
    assert!(doc.flags.editable && doc.flags.focused);
    assert_eq!(doc.value.as_deref(), Some("hello"));
    assert_eq!(find(&b, "tab", "Untitled").value.as_deref(), Some("selected"));
    assert_eq!(find(&b, "menuitem", "File").role, "menuitem");
    assert!(b.kept.iter().all(|k| k.element.name != "Application" && k.element.role != "toolbar"), "menu bar container is pruned");
}

#[test]
fn a_read_only_web_document_is_not_a_text_field() {
    let mut cap = read("notepad");
    let doc = cap.root.children.iter_mut().find(|c| c.control_type == "Document").unwrap();
    doc.class_name = "Chrome_RenderWidgetHostHWND".into();
    doc.patterns = vec!["Text".into()];
    let b = build(&cap);
    assert!(b.kept.iter().all(|k| k.element.role != "textfield"));
}

#[test]
fn control_type_ids_name_the_common_types() {
    assert_eq!(control_type_name(50000), "Button");
    assert_eq!(control_type_name(50004), "Edit");
    assert_eq!(control_type_name(50030), "Document");
    assert_eq!(control_type_name(50032), "Window");
    assert_eq!(control_type_name(1), "Other");
}

#[test]
fn scene_renders_for_a_prompt() {
    let s = load("compose").scene(7);
    assert_eq!(s.revision, 7);
    let text = s.render();
    assert!(text.contains("button \"Send\" app=Mail risk=send"), "{text}");
}
