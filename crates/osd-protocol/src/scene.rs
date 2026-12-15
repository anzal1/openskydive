use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

/// Stable handle for one on-screen element. Rendered as `#e12` in prompts, `"e12"` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ElementRef(pub String);

impl ElementRef {
    /// Accepts both `e12` and `#e12`.
    pub fn new(s: impl AsRef<str>) -> Self {
        Self(s.as_ref().trim_start_matches('#').to_owned())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ElementRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flags {
    #[serde(default, skip_serializing_if = "is_false")]
    pub focused: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub editable: bool,
    /// Password-like field. Its value is never sent to a brain and never typed into.
    #[serde(default, skip_serializing_if = "is_false")]
    pub secure: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub offscreen: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Element {
    #[serde(rename = "ref")]
    pub id: ElementRef,
    pub role: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub bounds: Bounds,
    #[serde(default)]
    pub flags: Flags,
    /// What this element does when activated. Set by the host, enforced by the controller.
    #[serde(default, skip_serializing_if = "Risk::is_none")]
    pub risk: Risk,
}

/// Consequence class of activating an element. Anything but `None` is staged, never fired blind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    #[default]
    None,
    /// Sends something to another person.
    Send,
    /// Deletes something that may not come back.
    Delete,
    /// Spends money.
    Pay,
}

impl Risk {
    pub fn is_none(&self) -> bool {
        *self == Risk::None
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Risk::None => "none",
            Risk::Send => "send",
            Risk::Delete => "delete",
            Risk::Pay => "pay",
        }
    }
}

impl Element {
    /// One prompt line: `#e3 textfield "To" app=Mail value="Sam" focused risk=send`.
    /// Secure fields never show their value.
    pub fn render(&self) -> String {
        let mut s = format!("{} {} {}", self.id, self.role, crate::quote(&self.name));
        if !self.app.is_empty() {
            s.push_str(&format!(" app={}", self.app));
        }
        match (&self.value, self.flags.secure) {
            (_, true) => s.push_str(" value=<hidden>"),
            (Some(v), _) if !v.is_empty() => s.push_str(&format!(" value={}", crate::quote(v))),
            _ => {}
        }
        for (on, word) in [(self.flags.focused, "focused"), (self.flags.disabled, "disabled")] {
            if on {
                s.push(' ');
                s.push_str(word);
            }
        }
        if !self.risk.is_none() {
            s.push_str(&format!(" risk={}", self.risk.as_str()));
        }
        s
    }
}

impl Element {
    /// Identity check used before every action: the same ref must still mean the same thing.
    pub fn same_target(&self, other: &Element) -> bool {
        self.id == other.id && self.role == other.role && self.name == other.name
    }
}

/// Everything visible right now. `revision` grows with every change the host observes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub revision: u64,
    pub elements: Vec<Element>,
}

pub type ElementChange = Element;

/// What changed between two scenes. `changed` carries the new version of each element.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneDiff {
    pub from_revision: u64,
    pub to_revision: u64,
    pub added: Vec<Element>,
    pub removed: Vec<ElementRef>,
    pub changed: Vec<ElementChange>,
}

impl SceneDiff {
    /// Prompt text: `+` appeared, `-` vanished, `~` changed.
    pub fn render(&self) -> String {
        if self.is_empty() {
            return "(screen unchanged)".to_owned();
        }
        let mut lines = Vec::new();
        lines.extend(self.added.iter().map(|e| format!("+ {}", e.render())));
        lines.extend(self.removed.iter().map(|r| format!("- {r}")));
        lines.extend(self.changed.iter().map(|e| format!("~ {}", e.render())));
        lines.join("\n")
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
    /// Elements that appeared or vanished. Value edits do not count: they are not a new screen.
    pub fn churn(&self) -> usize {
        self.added.len() + self.removed.len()
    }
}

impl Scene {
    /// Prompt text: one line per element.
    pub fn render(&self) -> String {
        self.elements.iter().map(Element::render).collect::<Vec<_>>().join("\n")
    }

    pub fn focused(&self) -> Option<&Element> {
        self.elements.iter().find(|e| e.flags.focused)
    }

    pub fn get(&self, id: &ElementRef) -> Option<&Element> {
        self.elements.iter().find(|e| &e.id == id)
    }

    pub fn len(&self) -> usize {
        self.elements.len()
    }

    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    /// Diff from `self` (older) to `newer`.
    pub fn diff(&self, newer: &Scene) -> SceneDiff {
        let old: HashMap<&ElementRef, &Element> = self.elements.iter().map(|e| (&e.id, e)).collect();
        let new: HashMap<&ElementRef, &Element> = newer.elements.iter().map(|e| (&e.id, e)).collect();
        let mut diff = SceneDiff { from_revision: self.revision, to_revision: newer.revision, ..SceneDiff::default() };
        for e in &self.elements {
            if !new.contains_key(&e.id) {
                diff.removed.push(e.id.clone());
            }
        }
        for e in &newer.elements {
            match old.get(&e.id) {
                None => diff.added.push(e.clone()),
                Some(prev) if *prev != e => diff.changed.push(e.clone()),
                Some(_) => {}
            }
        }
        diff
    }

    /// Apply a diff produced by [`Scene::diff`]. Element order of the result may differ from the
    /// scene the diff was made against; the set of elements is identical.
    pub fn apply(&mut self, diff: &SceneDiff) {
        self.elements.retain(|e| !diff.removed.contains(&e.id));
        for c in &diff.changed {
            if let Some(slot) = self.elements.iter_mut().find(|e| e.id == c.id) {
                *slot = c.clone();
            }
        }
        self.elements.extend(diff.added.iter().cloned());
        self.revision = diff.to_revision;
    }
}
