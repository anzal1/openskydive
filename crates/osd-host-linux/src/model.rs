//! The platform-free half of the Linux host: a raw AT-SPI tree, and the passes that turn it into a
//! [`Scene`]: label inference, pruning, role naming, risk and stable ids.
//!
//! Nothing here touches D-Bus, so the passes are tested on recorded fixtures on any OS. The output
//! has the same shape as the macOS host's: a `window` element first, the window's content, then
//! one `app` element per other running application.

use osd_protocol::{Bounds, Element, ElementRef, Flags, Risk, Scene};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const MAX_NAME: usize = 120;
const MAX_VALUE: usize = 400;
/// A text label counts as "nearby" when it sits this close (pixels) to the left of, or above, an element.
const NEAR: f32 = 48.0;

/// One AT-SPI object as read from the bus, before any judgement. All fields are plain data.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RawNode {
    /// AT-SPI role name, such as `push button`, `entry`, `label`, `page tab`.
    pub role: String,
    /// The accessible name.
    pub name: String,
    pub description: String,
    /// Text of the object named by the `labelled-by` relation, resolved by the reader.
    pub labelled_by: String,
    /// Text content or Value interface reading. Empty when the object has none.
    pub value: String,
    /// The `placeholder-text` attribute.
    pub placeholder: String,
    /// `AccessibleId`, set by developers on purpose, so it is the best id seed when present.
    pub identifier: String,
    /// Screen pixels, top-left origin. `None` when the object has no usable extents.
    pub frame: Option<Bounds>,
    /// Lacks the `enabled` / `sensitive` state.
    pub disabled: bool,
    pub focused: bool,
    /// Lacks the `showing` state, or is defunct.
    pub hidden: bool,
    /// Has the `editable` state.
    pub editable: bool,
    pub checked: bool,
    /// Action names from the Action interface, such as `click`.
    pub actions: Vec<String>,
    pub children: Vec<RawNode>,
    /// Opaque index the reader uses to find the live object again. Carried through to [`Kept`].
    pub handle: usize,
}

/// A raw tree plus where it came from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    pub app: String,
    pub window_title: String,
    pub running_apps: Vec<String>,
    /// Extents of the window, used to cull what lies outside it.
    pub window: Option<Bounds>,
    pub root: RawNode,
}

/// An element that survived pruning, with the handle needed to act on it later.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub element: Element,
    pub handle: usize,
    pub has_action: bool,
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

/// Short, lower-case role used in prompts and by policy. Same vocabulary as the macOS host.
pub fn role_name(n: &RawNode) -> &'static str {
    match n.role.as_str() {
        "push button" | "button" | "toggle button" | "push button menu" => "button",
        "entry" | "password text" | "terminal" | "autocomplete" => "textfield",
        "text" if n.editable => "textfield",
        "text" | "label" | "static" | "caption" | "paragraph" | "footer" | "header" => "text",
        "spin button" if n.editable => "textfield",
        "spin button" => "stepper",
        "combo box" => "popup",
        "check box" | "check menu item" => "checkbox",
        "radio button" | "radio menu item" => "radio",
        "link" => "link",
        "menu item" | "menu" | "tearoff menu item" => "menuitem",
        "slider" | "scroll bar" => "slider",
        "heading" => "heading",
        "image" | "icon" | "animation" => "image",
        "list item" | "tree item" | "table row" => "row",
        "table cell" | "table column header" | "table row header" | "column header" | "row header" => "cell",
        "page tab" => "tab",
        "page tab list" => "tabgroup",
        "tool bar" => "toolbar",
        "list" | "list box" | "table" | "tree" | "tree table" => "list",
        "scroll pane" | "viewport" => "scrollarea",
        "document web" => "webarea",
        "frame" | "window" | "dialog" | "alert" | "file chooser" | "color chooser" | "font chooser" | "input method window" => "window",
        "panel" | "filler" | "section" | "grouping" | "layered pane" | "split pane" | "form" | "tool tip" | "status bar" | "root pane"
        | "glass pane" | "option pane" => "group",
        _ => "other",
    }
}

fn is_password(n: &RawNode) -> bool {
    n.role == "password text"
}

fn is_text_role(n: &RawNode) -> bool {
    matches!(n.role.as_str(), "label" | "static" | "caption" | "heading" | "paragraph") || (n.role == "text" && !n.editable)
}

fn is_editable(n: &RawNode) -> bool {
    matches!(n.role.as_str(), "entry" | "password text" | "autocomplete" | "terminal")
        || (matches!(n.role.as_str(), "text" | "spin button") && n.editable)
}

/// Roles a person can act on even if the toolkit lists no action for them.
fn is_actionable_role(n: &RawNode) -> bool {
    matches!(
        n.role.as_str(),
        "push button"
            | "button"
            | "toggle button"
            | "push button menu"
            | "entry"
            | "password text"
            | "autocomplete"
            | "spin button"
            | "combo box"
            | "check box"
            | "check menu item"
            | "radio button"
            | "radio menu item"
            | "link"
            | "menu item"
            | "menu"
            | "slider"
            | "page tab"
    ) || (n.role == "text" && n.editable)
}

/// Containers that are never worth a line of their own, even if they list an action.
fn is_pure_container(n: &RawNode) -> bool {
    matches!(
        n.role.as_str(),
        "panel"
            | "filler"
            | "section"
            | "grouping"
            | "layered pane"
            | "split pane"
            | "scroll pane"
            | "viewport"
            | "root pane"
            | "glass pane"
            | "option pane"
            | "tool bar"
            | "document web"
            | "frame"
            | "window"
            | "dialog"
            | "application"
            | "separator"
            | "unknown"
            | "redundant object"
            | "menu bar"
            | "popup menu"
            | "status bar"
            | "page tab list"
            | "form"
    )
}

/// GTK 4 wraps some controls (a toggle, a menu button) in an outer button that has no action, with
/// the real, actionable one inside. The outer one is dropped so each control appears once, as the
/// one that can be activated.
fn is_inert_wrapper(n: &RawNode) -> bool {
    n.actions.is_empty()
        && is_actionable_role(n)
        && !is_editable(n)
        && n.children.iter().filter(|c| !c.hidden).count() == 1
        && n.children.iter().any(|c| !c.hidden && !c.actions.is_empty() && is_actionable_role(c))
}

fn has_action(n: &RawNode) -> bool {
    !n.actions.is_empty()
}

/// Own label from the node's attributes. Order: name, description, labelled-by, placeholder, value.
/// Value is a label only for things whose value *is* their content (text, headings, links).
fn own_label(n: &RawNode) -> String {
    let value_is_content = is_text_role(n) || n.role == "link";
    let mut candidates = vec![n.name.as_str(), n.labelled_by.as_str(), n.description.as_str(), n.placeholder.as_str()];
    if value_is_content {
        candidates.push(n.value.as_str());
    }
    candidates.into_iter().map(str::trim).find(|s| !s.is_empty()).map(|s| clip(s, MAX_NAME)).unwrap_or_default()
}

fn descendant_text(n: &RawNode, out: &mut Vec<String>, budget: &mut usize) {
    if *budget == 0 || n.hidden {
        return;
    }
    if is_text_role(n) || matches!(n.role.as_str(), "image" | "icon") {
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
        if i == skip || s.hidden || !is_text_role(s) {
            continue;
        }
        let (Some(sf), text) = (s.frame, own_label(s)) else { continue };
        if text.is_empty() {
            continue;
        }
        let same_line = (sf.y + sf.h / 2.0 - (tf.y + tf.h / 2.0)).abs() < tf.h.max(sf.h) * 0.75;
        let left_gap = tf.x - (sf.x + sf.w);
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
        if is_editable(n)
            || matches!(
                n.role.as_str(),
                "check box" | "radio button" | "combo box" | "slider" | "push button" | "button" | "toggle button" | "spin button"
            )
        {
            return nearby_text(n, siblings, idx);
        }
    }
    String::new()
}

/// Words in a label that mark what clicking it does. Same rules as the macOS host.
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

fn walk(ctx: &mut Ctx<'_>, node: &RawNode, siblings: &[RawNode], idx: usize, path: &str, depth: usize) {
    if node.hidden || depth > 60 {
        return;
    }
    let role = role_name(node);
    let label = infer_label(node, siblings, idx);

    // Roles along the path only (not labels), so renaming a parent does not renumber its children.
    let child_path = format!("{path}/{}", node.role);

    let actionable = is_actionable_role(node) || (has_action(node) && !is_pure_container(node));
    let text = is_text_role(node) && !label.is_empty();
    let labelled_image = matches!(node.role.as_str(), "image" | "icon") && !label.is_empty() && has_action(node);
    let framed = node.frame.is_some_and(|f| visible_in(f, ctx.window));

    let keep = framed
        && !is_inert_wrapper(node)
        && (actionable || text || labelled_image)
        && (!label.is_empty() || is_editable(node) || actionable);
    if keep {
        let f = node.frame.unwrap_or_default();
        let key = format!("{}|{}|{}", role, node.identifier, label);
        let seed_base = fnv(&[ctx.app, path, &key]);
        let n = ctx.seen.entry(seed_base).or_insert(0);
        let occurrence = *n;
        *n += 1;
        let seed = if node.identifier.is_empty() {
            fnv(&[ctx.app, path, role, &label, &occurrence.to_string()])
        } else {
            fnv(&[ctx.app, "id", &node.identifier, &occurrence.to_string()])
        };
        let id = make_id(ctx, seed);
        // A password field's value is never read; a text node's value is already its name.
        let value = if is_password(node) || is_text_role(node) {
            None
        } else if matches!(node.role.as_str(), "check box" | "check menu item" | "radio button" | "radio menu item" | "toggle button") {
            Some(if node.checked { "checked".to_owned() } else { "unchecked".to_owned() })
        } else {
            let v = node.value.trim();
            (!v.is_empty()).then(|| clip(v, MAX_VALUE))
        };
        let element = Element {
            id,
            role: role.to_owned(),
            name: label.clone(),
            value,
            app: ctx.app.to_owned(),
            bounds: f,
            flags: Flags {
                focused: node.focused,
                disabled: node.disabled,
                editable: is_editable(node),
                secure: is_password(node),
                offscreen: false,
            },
            risk: infer_risk(role, &label),
        };
        ctx.out.push(Kept { element, handle: node.handle, has_action: has_action(node) });
    }

    // A control's inner text is its label already: do not list it again.
    let swallow_children = keep
        && !is_text_role(node)
        && !node.children.is_empty()
        && own_label(node).is_empty()
        && !label.is_empty()
        && matches!(
            node.role.as_str(),
            "push button"
                | "button"
                | "toggle button"
                | "link"
                | "check box"
                | "radio button"
                | "menu item"
                | "check menu item"
                | "page tab"
                | "combo box"
        );
    if swallow_children {
        return;
    }
    for (i, c) in node.children.iter().enumerate() {
        walk(ctx, c, &node.children, i, &child_path, depth + 1);
    }
}

/// `Kept::handle` of an element that stands for a running app, not an AT-SPI object.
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
    let labels_used: HashSet<String> =
        ctx.out.iter().filter(|k| k.element.role != "text" && k.element.role != "heading").map(|k| k.element.name.clone()).collect();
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
            has_action: false,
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
            has_action: false,
        });
    }
    Built { kept, window_title: capture.window_title.clone(), running_apps: capture.running_apps.clone() }
}
