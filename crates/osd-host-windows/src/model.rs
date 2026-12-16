//! The platform-free half of the host: a raw UI Automation tree, and the passes that turn it into a
//! [`Scene`]: label inference, pruning, role naming, risk, and stable ids.
//!
//! Nothing here touches Windows, so the passes are tested on recorded fixtures (`tests/fixtures`)
//! on any OS. The vocabulary of the result (`button`, `textfield`, `window`, `app`...) is the same
//! as the macOS host's, so a brain sees one language on every desktop.

use osd_protocol::{Bounds, Element, ElementRef, Flags, Risk, Scene};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const MAX_NAME: usize = 120;
const MAX_VALUE: usize = 400;
/// A text label counts as "nearby" when it sits this close (pixels) to the left of, or above, an element.
const NEAR: f32 = 48.0;

/// One UI Automation node as read from the OS, before any judgement. All fields are plain data.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RawNode {
    /// Control type name from [`control_type_name`], such as `Button`.
    pub control_type: String,
    /// `ClassName`, such as `RichEditD2DPT`.
    pub class_name: String,
    /// `Name`: the accessible label.
    pub name: String,
    /// `HelpText`.
    pub help_text: String,
    /// Text of the element named by `LabeledBy`, resolved by the reader.
    pub labeled_by: String,
    /// The Value pattern's value, or the toggle state as `1`, `0` or `mixed`.
    pub value: String,
    /// `AutomationId`: set by developers on purpose, so it is the best id seed when present.
    pub automation_id: String,
    /// Screen pixels, top-left origin. `None` when the node has no usable rectangle.
    pub frame: Option<Bounds>,
    /// `!IsEnabled`.
    pub disabled: bool,
    /// `HasKeyboardFocus`.
    pub focused: bool,
    /// `IsOffscreen`: scrolled out of view or not shown.
    pub offscreen: bool,
    /// `IsPassword`.
    pub password: bool,
    /// The Value pattern exists and is read-only.
    pub read_only: bool,
    /// The SelectionItem pattern says it is selected.
    pub selected: bool,
    /// Patterns the element supports: `Invoke`, `Value`, `Toggle`, `ExpandCollapse`, `SelectionItem`, `Scroll`, `Text`.
    pub patterns: Vec<String>,
    pub children: Vec<RawNode>,
    /// Opaque handle the reader uses to find the live element again. Carried through to [`Kept`].
    pub handle: usize,
}

impl RawNode {
    pub fn has(&self, pattern: &str) -> bool {
        self.patterns.iter().any(|p| p == pattern)
    }
}

/// A raw tree plus where it came from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    pub app: String,
    pub window_title: String,
    pub running_apps: Vec<String>,
    /// Frame of the window, used to cull what lies outside it.
    pub window: Option<Bounds>,
    pub root: RawNode,
}

/// An element that survived pruning, with the handle needed to act on it later.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub element: Element,
    pub handle: usize,
    /// Which activation patterns the live element supports.
    pub has_invoke: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Built {
    pub kept: Vec<Kept>,
    pub window_title: String,
    pub running_apps: Vec<String>,
}

impl Built {
    pub fn scene(&self, revision: u64) -> Scene {
        Scene { revision, elements: self.kept.iter().map(|k| k.element.clone()).collect() }
    }
}

fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max { s } else { format!("{}…", s.chars().take(max - 1).collect::<String>()) }
}

/// `UIA_*ControlTypeId` (50000..50040) to its name. The reader maps ids once, here, so fixtures stay readable.
pub fn control_type_name(id: i32) -> &'static str {
    match id {
        50000 => "Button",
        50001 => "Calendar",
        50002 => "CheckBox",
        50003 => "ComboBox",
        50004 => "Edit",
        50005 => "Hyperlink",
        50006 => "Image",
        50007 => "ListItem",
        50008 => "List",
        50009 => "Menu",
        50010 => "MenuBar",
        50011 => "MenuItem",
        50012 => "ProgressBar",
        50013 => "RadioButton",
        50014 => "ScrollBar",
        50015 => "Slider",
        50016 => "Spinner",
        50017 => "StatusBar",
        50018 => "Tab",
        50019 => "TabItem",
        50020 => "Text",
        50021 => "ToolBar",
        50022 => "ToolTip",
        50023 => "Tree",
        50024 => "TreeItem",
        50025 => "Custom",
        50026 => "Group",
        50027 => "Thumb",
        50028 => "DataGrid",
        50029 => "DataItem",
        50030 => "Document",
        50031 => "SplitButton",
        50032 => "Window",
        50033 => "Pane",
        50034 => "Header",
        50035 => "HeaderItem",
        50036 => "Table",
        50037 => "TitleBar",
        50038 => "Separator",
        _ => "Other",
    }
}

/// Classes of text controls that expose a Document control type but are meant to be typed into.
fn is_edit_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c == "edit" || c.starts_with("richedit") || c == "scintilla" || c == "textbox" || c.contains("textarea")
}

fn is_editable(n: &RawNode) -> bool {
    match n.control_type.as_str() {
        "Edit" => !n.read_only,
        "Document" => (n.has("Value") && !n.read_only) || is_edit_class(&n.class_name),
        "ComboBox" => n.has("Value") && !n.read_only,
        _ => false,
    }
}

fn is_secure(n: &RawNode) -> bool {
    n.password
}

/// Short, lower-case role used in prompts and by policy (`textfield`, `button`, `link`, `tab`...).
pub fn role_name(n: &RawNode) -> &'static str {
    match n.control_type.as_str() {
        "Button" | "SplitButton" => "button",
        "Edit" => "textfield",
        "Document" if is_editable(n) => "textfield",
        "Document" => "webarea",
        "ComboBox" if is_editable(n) => "textfield",
        "ComboBox" => "popup",
        "CheckBox" => "checkbox",
        "RadioButton" => "radio",
        "Hyperlink" => "link",
        "MenuItem" => "menuitem",
        "MenuBar" => "menubar",
        "Slider" => "slider",
        "Spinner" => "stepper",
        "Text" => "text",
        "Image" => "image",
        "ListItem" | "DataItem" | "TreeItem" => "row",
        "HeaderItem" => "cell",
        "TabItem" => "tab",
        "Tab" => "tabgroup",
        "List" | "Tree" | "DataGrid" | "Table" => "list",
        "Window" => "window",
        "ToolBar" => "toolbar",
        "Group" | "Pane" => "group",
        _ => "other",
    }
}

fn is_text_role(n: &RawNode) -> bool {
    n.control_type == "Text"
}

fn has_invoke(n: &RawNode) -> bool {
    ["Invoke", "Toggle", "SelectionItem", "ExpandCollapse"].iter().any(|p| n.has(p))
}

/// Roles a person can act on even if the OS lists no pattern for them.
fn is_actionable_role(n: &RawNode) -> bool {
    matches!(
        n.control_type.as_str(),
        "Button"
            | "SplitButton"
            | "Edit"
            | "CheckBox"
            | "RadioButton"
            | "Hyperlink"
            | "MenuItem"
            | "TabItem"
            | "ComboBox"
            | "Slider"
            | "Spinner"
    ) || (n.control_type == "Document" && is_editable(n))
}

/// Containers that are never worth a line of their own, even if labelled.
fn is_pure_container(n: &RawNode) -> bool {
    matches!(
        n.control_type.as_str(),
        "Group"
            | "Pane"
            | "ToolBar"
            | "ScrollBar"
            | "Thumb"
            | "Separator"
            | "TitleBar"
            | "Header"
            | "StatusBar"
            | "Menu"
            | "MenuBar"
            | "Document"
    ) && !is_editable(n)
}

/// Own label from the node's attributes. Order: name, labelled-by, help text, value.
/// Value is a label only for things whose value *is* their content (text, links, buttons);
/// for editable fields, checkboxes and sliders the value is state, not a name.
fn own_label(n: &RawNode) -> String {
    let value_is_content =
        !is_editable(n) && !matches!(n.control_type.as_str(), "CheckBox" | "RadioButton" | "Slider" | "Spinner" | "ComboBox" | "Document");
    let mut candidates = vec![n.name.as_str(), n.labeled_by.as_str(), n.help_text.as_str()];
    if value_is_content {
        candidates.push(n.value.as_str());
    }
    candidates.into_iter().map(str::trim).find(|s| !s.is_empty()).map(|s| clip(s, MAX_NAME)).unwrap_or_default()
}

/// Text found inside a node: its own, then its descendants', in reading order, joined.
fn descendant_text(n: &RawNode, out: &mut Vec<String>, budget: &mut usize) {
    if *budget == 0 || n.offscreen {
        return;
    }
    if is_text_role(n) || n.control_type == "Image" {
        let t = own_label(n);
        if !t.is_empty() {
            out.push(t);
            *budget -= 1;
        }
        return;
    }
    for c in &n.children {
        descendant_text(c, out, budget);
    }
}

fn label_from_descendants(n: &RawNode) -> String {
    let mut parts = Vec::new();
    let mut budget = 3;
    for c in &n.children {
        descendant_text(c, &mut parts, &mut budget);
    }
    clip(&parts.join(" "), MAX_NAME)
}

/// Nearest static text that sits left of, or above, `target` among `siblings`, and is close enough.
fn nearby_text(target: &RawNode, siblings: &[RawNode], skip: usize) -> String {
    let Some(tf) = target.frame else { return String::new() };
    let mut best: Option<(f32, String)> = None;
    for (i, s) in siblings.iter().enumerate() {
        if i == skip || s.offscreen || !is_text_role(s) {
            continue;
        }
        let (Some(sf), text) = (s.frame, own_label(s)) else { continue };
        if text.is_empty() {
            continue;
        }
        // Left of the target on roughly the same line.
        let same_line = (sf.y + sf.h / 2.0 - (tf.y + tf.h / 2.0)).abs() < tf.h.max(sf.h) * 0.75;
        let left_gap = tf.x - (sf.x + sf.w);
        // Directly above, overlapping horizontally.
        let above_gap = tf.y - (sf.y + sf.h);
        let h_overlap = sf.x < tf.x + tf.w && sf.x + sf.w > tf.x;
        let dist = if same_line && (-2.0..=NEAR).contains(&left_gap) {
            left_gap.max(0.0)
        } else if h_overlap && (-2.0..=NEAR).contains(&above_gap) {
            above_gap.max(0.0) + 0.5
        } else {
            continue;
        };
        if best.as_ref().is_none_or(|(d, _)| dist < *d) {
            best = Some((dist, text));
        }
    }
    best.map(|(_, t)| t).unwrap_or_default()
}

/// Label for `n`, which is child `idx` of a parent whose children are `siblings`.
/// Own attributes first; then text inside it; then the closest text beside or above it.
pub fn infer_label(n: &RawNode, siblings: &[RawNode], idx: usize) -> String {
    let own = own_label(n);
    if !own.is_empty() {
        return own;
    }
    if !is_text_role(n) {
        let inner = label_from_descendants(n);
        if !inner.is_empty() {
            return inner;
        }
        if is_editable(n) || matches!(n.control_type.as_str(), "CheckBox" | "RadioButton" | "ComboBox" | "Slider" | "Button") {
            return nearby_text(n, siblings, idx);
        }
    }
    String::new()
}

/// Words in a label that mark what clicking it does.
pub fn infer_risk(role: &str, name: &str) -> Risk {
    if !matches!(role, "button" | "menuitem" | "link" | "popup") {
        return Risk::None;
    }
    let n = name.to_lowercase();
    let words: Vec<&str> = n.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let has = |ws: &[&str]| words.iter().any(|w| ws.contains(w));
    let starts = |ws: &[&str]| words.first().is_some_and(|w| ws.contains(w));
    if starts(&["pay", "buy", "purchase", "subscribe", "checkout", "order"]) || n.contains("place order") || n.contains("confirm purchase")
    {
        Risk::Pay
    } else if starts(&["delete", "remove", "erase", "discard", "trash", "empty"])
        || n.contains("move to trash")
        || n.contains("move to recycle")
        || n.contains("permanently")
    {
        Risk::Delete
    } else if starts(&["send", "reply", "post", "publish", "tweet", "share", "submit"]) || (has(&["send"]) && words.len() <= 3) {
        Risk::Send
    } else {
        Risk::None
    }
}

struct Ctx<'a> {
    app: &'a str,
    window: Option<Bounds>,
    // How many times each (path, role, label) seed was already used, for the occurrence index.
    seen: HashMap<u64, u32>,
    used_ids: HashSet<String>,
    out: Vec<Kept>,
}

fn fnv(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for p in parts {
        for b in p.bytes().chain(std::iter::once(0x1f)) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// Turns a seed into a stable ref. Same seed (plus the same occurrence number) gives the same ref
/// in every scene; two different seeds that collide are told apart by probing.
fn make_id(ctx: &mut Ctx<'_>, seed: u64) -> ElementRef {
    let mut h = seed;
    loop {
        let id = format!("e{:06x}", h & 0xff_ffff);
        if ctx.used_ids.insert(id.clone()) {
            return ElementRef(id);
        }
        h = h.wrapping_mul(0x9e3779b97f4a7c15).wrapping_add(1);
    }
}

fn visible_in(f: Bounds, window: Option<Bounds>) -> bool {
    if f.w <= 0.5 || f.h <= 0.5 {
        return false;
    }
    match window {
        None => true,
        Some(w) => f.x < w.x + w.w && f.x + f.w > w.x && f.y < w.y + w.h && f.y + f.h > w.y,
    }
}

/// The value shown for an element: the field's text, the toggle state, or `selected`.
fn shown_value(node: &RawNode) -> Option<String> {
    if is_secure(node) || is_text_role(node) {
        return None;
    }
    let v = node.value.trim();
    if !v.is_empty() {
        return Some(clip(v, MAX_VALUE));
    }
    (node.selected && matches!(node.control_type.as_str(), "TabItem" | "RadioButton" | "ListItem" | "DataItem" | "TreeItem"))
        .then(|| "selected".to_owned())
}

fn walk(ctx: &mut Ctx<'_>, node: &RawNode, siblings: &[RawNode], idx: usize, path: &str, depth: usize) {
    if node.offscreen || depth > 60 {
        return;
    }
    let role = role_name(node);
    let label = infer_label(node, siblings, idx);

    // Control types along the path only (not labels), so renaming a parent does not renumber its children.
    let child_path = format!("{path}/{}", node.control_type);

    let actionable = is_actionable_role(node) || (has_invoke(node) && !is_pure_container(node));
    let text = is_text_role(node) && !label.is_empty();
    let labelled_image = node.control_type == "Image" && !label.is_empty() && has_invoke(node);
    let framed = node.frame.is_some_and(|f| visible_in(f, ctx.window));

    let keep = framed && (actionable || text || labelled_image) && (!label.is_empty() || is_editable(node) || actionable);
    if keep {
        let f = node.frame.unwrap_or_default();
        let key = format!("{}|{}|{}", role, node.automation_id, label);
        let seed_base = fnv(&[ctx.app, path, &key]);
        let n = ctx.seen.entry(seed_base).or_insert(0);
        let occurrence = *n;
        *n += 1;
        let seed = if node.automation_id.is_empty() {
            fnv(&[ctx.app, path, role, &label, &occurrence.to_string()])
        } else {
            fnv(&[ctx.app, "id", &node.automation_id, &occurrence.to_string()])
        };
        let id = make_id(ctx, seed);
        let element = Element {
            id,
            role: role.to_owned(),
            name: label.clone(),
            value: shown_value(node),
            app: ctx.app.to_owned(),
            bounds: f,
            flags: Flags {
                focused: node.focused,
                disabled: node.disabled,
                editable: is_editable(node),
                secure: is_secure(node),
                offscreen: false,
            },
            risk: infer_risk(role, &label),
        };
        ctx.out.push(Kept { element, handle: node.handle, has_invoke: has_invoke(node) });
    }

    // A control's inner text is its label already: do not list it again.
    let swallow_children = keep
        && !is_text_role(node)
        && !node.children.is_empty()
        && own_label(node).is_empty()
        && !label.is_empty()
        && matches!(
            node.control_type.as_str(),
            "Button" | "SplitButton" | "Hyperlink" | "CheckBox" | "RadioButton" | "MenuItem" | "TabItem" | "ListItem"
        );
    if swallow_children {
        return;
    }
    for (i, c) in node.children.iter().enumerate() {
        walk(ctx, c, &node.children, i, &child_path, depth + 1);
    }
}

/// `Kept::handle` of an element that stands for a running app, not a UI Automation node.
pub const APP_HANDLE: usize = usize::MAX;

fn ref_for(parts: &[&str]) -> ElementRef {
    ElementRef(format!("e{:06x}", fnv(parts) & 0xff_ffff))
}

/// Run every pass over a capture: label, prune, name, risk, id.
///
/// The result starts with one `window` element (the app and window title), then the window's
/// content, then one `app` element per other running app, so a brain can switch with `click`.
pub fn build(capture: &Capture) -> Built {
    let mut ctx = Ctx { app: &capture.app, window: capture.window, seen: HashMap::new(), used_ids: HashSet::new(), out: Vec::new() };
    let root = &capture.root;
    walk(&mut ctx, root, std::slice::from_ref(root), 0, "", 0);
    // Static text that merely labels a control next to it is dropped, so each thing appears once.
    let labels_used: HashSet<String> = ctx.out.iter().filter(|k| k.element.role != "text").map(|k| k.element.name.clone()).collect();
    let content: Vec<Kept> = ctx.out.into_iter().filter(|k| !(k.element.role == "text" && labels_used.contains(&k.element.name))).collect();
    let mut used: HashSet<String> = content.iter().map(|k| k.element.id.0.clone()).collect();

    let mut kept = Vec::with_capacity(content.len() + 1 + capture.running_apps.len());
    if !capture.app.is_empty() {
        let id = ref_for(&["window", &capture.app]);
        used.insert(id.0.clone());
        kept.push(Kept {
            element: Element {
                id,
                role: "window".to_owned(),
                name: clip(&capture.window_title, MAX_NAME),
                value: None,
                app: capture.app.clone(),
                bounds: capture.window.unwrap_or_default(),
                flags: Flags { focused: true, ..Flags::default() },
                risk: Risk::None,
            },
            handle: root.handle,
            has_invoke: false,
        });
    }
    kept.extend(content);
    for name in capture.running_apps.iter().filter(|a| **a != capture.app) {
        let id = ref_for(&["app", name]);
        if !used.insert(id.0.clone()) {
            continue;
        }
        kept.push(Kept {
            element: Element {
                id,
                role: "app".to_owned(),
                name: name.clone(),
                value: None,
                app: name.clone(),
                bounds: Bounds::default(),
                flags: Flags { offscreen: true, ..Flags::default() },
                risk: Risk::None,
            },
            handle: APP_HANDLE,
            has_invoke: false,
        });
    }
    Built { kept, window_title: capture.window_title.clone(), running_apps: capture.running_apps.clone() }
}
