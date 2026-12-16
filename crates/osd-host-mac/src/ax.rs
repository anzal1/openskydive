//! Reading the Accessibility tree of one app into a [`Capture`] (macOS only).
//!
//! One IPC call per node (`AXUIElementCopyMultipleAttributeValues`) keeps the whole read inside the
//! time budget. Every node read is kept alive in `Reader::els` so the handle in [`RawNode`] can
//! be turned back into a live element when a command arrives.

use crate::model::{Capture, RawNode};
use objc2_application_services::{AXCopyMultipleAttributeOptions, AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFNumber, CFRetained, CFString, CFType, CGPoint, CGSize};
use osd_protocol::Bounds;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

/// A live accessibility element that may be moved across threads.
///
/// `AXUIElement` is an immutable, reference-counted CF value and the AX API is documented as
/// callable from any thread, so sending it is sound.
pub struct SendEl(pub CFRetained<AXUIElement>);
// SAFETY: see the type docs.
unsafe impl Send for SendEl {}
// SAFETY: see the type docs.
unsafe impl Sync for SendEl {}

const ATTRS: [&str; 14] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXPlaceholderValue",
    "AXHelp",
    "AXIdentifier",
    "AXPosition",
    "AXSize",
    "AXEnabled",
    "AXFocused",
    "AXChildren",
    "AXTitleUIElement",
];

/// Roles that may carry `AXPress` without being a standard control (web content, custom views).
const MAYBE_PRESS: [&str; 5] = ["AXGroup", "AXImage", "AXCell", "AXRow", "AXUnknown"];

pub struct Limits {
    pub max_nodes: usize,
    pub max_depth: usize,
    pub max_children: usize,
    pub budget: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_nodes: 1800, max_depth: 40, max_children: 250, budget: Duration::from_millis(40) }
    }
}

pub struct Reader {
    attrs: CFRetained<CFArray<CFString>>,
    pub els: Vec<SendEl>,
    limits: Limits,
    started: Instant,
    window: Option<Bounds>,
    press_lookups: usize,
}

fn cfs(s: &'static str) -> CFRetained<CFString> {
    CFString::from_static_str(s)
}

fn string_of(v: &CFType) -> Option<String> {
    if let Some(s) = v.downcast_ref::<CFString>() {
        return Some(s.to_string());
    }
    if let Some(n) = v.downcast_ref::<CFNumber>() {
        return n.as_i64().map(|i| i.to_string()).or_else(|| n.as_f64().map(|f| format!("{f}")));
    }
    None
}

fn bool_of(v: &CFType) -> Option<bool> {
    v.downcast_ref::<CFBoolean>().map(CFBoolean::as_bool)
}

fn point_of(v: &CFType) -> Option<CGPoint> {
    let ax = v.downcast_ref::<AXValue>()?;
    let mut p = CGPoint { x: 0.0, y: 0.0 };
    // SAFETY: `p` is a CGPoint, matching the requested value type.
    unsafe { ax.value(AXValueType::CGPoint, NonNull::from(&mut p).cast::<c_void>()) }.then_some(p)
}

fn size_of(v: &CFType) -> Option<CGSize> {
    let ax = v.downcast_ref::<AXValue>()?;
    let mut s = CGSize { width: 0.0, height: 0.0 };
    // SAFETY: `s` is a CGSize, matching the requested value type.
    unsafe { ax.value(AXValueType::CGSize, NonNull::from(&mut s).cast::<c_void>()) }.then_some(s)
}

/// One attribute of one element, or `None` if missing or unreadable.
pub fn attr(el: &AXUIElement, name: &'static str) -> Option<CFRetained<CFType>> {
    let key = cfs(name);
    let mut out: *const CFType = std::ptr::null();
    // SAFETY: `out` is a valid out-pointer; on success it holds a +1 retained CFType.
    let err = unsafe { el.copy_attribute_value(&key, NonNull::from(&mut out)) };
    if err != AXError::Success {
        return None;
    }
    // SAFETY: success means `out` is a non-null owned reference.
    NonNull::new(out.cast_mut()).map(|p| unsafe { CFRetained::from_raw(p) })
}

pub fn attr_string(el: &AXUIElement, name: &'static str) -> Option<String> {
    attr(el, name).and_then(|v| string_of(&v))
}

pub fn attr_element(el: &AXUIElement, name: &'static str) -> Option<CFRetained<AXUIElement>> {
    let v = attr(el, name)?;
    let r = v.downcast_ref::<AXUIElement>()?;
    // SAFETY: `r` is a valid reference; retain gives us our own +1.
    Some(unsafe { CFRetained::retain(NonNull::from(r)) })
}

pub fn frame_of(el: &AXUIElement) -> Option<Bounds> {
    let p = point_of(&*attr(el, "AXPosition")?)?;
    let s = size_of(&*attr(el, "AXSize")?)?;
    Some(Bounds { x: p.x as f32, y: p.y as f32, w: s.width as f32, h: s.height as f32 })
}

pub fn action_names(el: &AXUIElement) -> Vec<String> {
    let mut out: *const CFArray = std::ptr::null();
    // SAFETY: valid out-pointer; success gives an owned CFArray of CFString.
    let err = unsafe { el.copy_action_names(NonNull::from(&mut out)) };
    if err != AXError::Success {
        return Vec::new();
    }
    let Some(p) = NonNull::new(out.cast_mut()) else { return Vec::new() };
    // SAFETY: owned reference, array of CFString per the API contract.
    let arr: CFRetained<CFArray<CFString>> = unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(p)) };
    arr.to_vec().iter().map(|s| s.to_string()).collect()
}

pub fn app_element(pid: i32) -> CFRetained<AXUIElement> {
    // SAFETY: plain constructor; `pid` is any process id.
    unsafe { AXUIElement::new_application(pid) }
}

/// Bound how long any one AX call may block on an app that has stopped responding.
pub fn set_timeout(el: &AXUIElement, secs: f32) {
    // SAFETY: plain call on a valid element.
    unsafe { el.set_messaging_timeout(secs) };
}

impl Reader {
    pub fn new(limits: Limits) -> Self {
        let names: Vec<CFRetained<CFString>> = ATTRS.iter().map(|n| CFString::from_static_str(n)).collect();
        Self {
            attrs: CFArray::from_retained_objects(&names),
            els: Vec::new(),
            limits,
            started: Instant::now(),
            window: None,
            press_lookups: 0,
        }
    }

    /// Read `window` (an `AXWindow`) into a tree.
    pub fn read_window(&mut self, window: &CFRetained<AXUIElement>) -> RawNode {
        self.started = Instant::now();
        self.window = frame_of(window);
        self.read(window, 0).unwrap_or_default()
    }

    fn fetch(&self, el: &AXUIElement) -> Option<CFRetained<CFArray<CFType>>> {
        let mut out: *const CFArray = std::ptr::null();
        // SAFETY: attrs is a CFArray of CFString; `out` is a valid out-pointer.
        let err = unsafe {
            el.copy_multiple_attribute_values(self.attrs.as_opaque(), AXCopyMultipleAttributeOptions::empty(), NonNull::from(&mut out))
        };
        if err != AXError::Success {
            return None;
        }
        let p = NonNull::new(out.cast_mut())?;
        // SAFETY: owned CFArray whose items are CFType.
        Some(unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(p)) })
    }

    fn read(&mut self, el: &CFRetained<AXUIElement>, depth: usize) -> Option<RawNode> {
        let vals = self.fetch(el)?;
        let get = |i: usize| vals.get(i);
        let text = |i: usize| get(i).and_then(|v| string_of(&v)).unwrap_or_default();

        let mut n = RawNode {
            role: text(0),
            subrole: text(1),
            title: text(2),
            description: text(3),
            value: text(4),
            placeholder: text(5),
            help: text(6),
            identifier: text(7),
            disabled: !get(10).and_then(|v| bool_of(&v)).unwrap_or(true),
            focused: get(11).and_then(|v| bool_of(&v)).unwrap_or(false),
            ..RawNode::default()
        };
        if let (Some(p), Some(s)) = (get(8).and_then(|v| point_of(&v)), get(9).and_then(|v| size_of(&v))) {
            n.frame = Some(Bounds { x: p.x as f32, y: p.y as f32, w: s.width as f32, h: s.height as f32 });
        }
        if n.subrole == "AXSecureTextField" {
            n.value.clear();
        }
        if matches!(n.role.as_str(), "AXCheckBox" | "AXRadioButton") || n.subrole == "AXSwitch" {
            n.value = match n.value.as_str() {
                "1" => "checked",
                "2" => "mixed",
                _ => "unchecked",
            }
            .to_owned();
        }

        // Label from a linked label element, only when nothing on the node names it.
        if n.title.is_empty()
            && n.description.is_empty()
            && n.placeholder.is_empty()
            && let Some(v) = get(13)
            && let Some(t) = v.downcast_ref::<AXUIElement>()
        {
            // SAFETY: valid reference, retained for our use.
            let t = unsafe { CFRetained::retain(NonNull::from(t)) };
            n.title_ui_text =
                attr_string(&t, "AXTitle").filter(|s| !s.is_empty()).or_else(|| attr_string(&t, "AXValue")).unwrap_or_default();
        }

        if MAYBE_PRESS.contains(&n.role.as_str()) && n.frame.is_some() && self.press_lookups < 150 {
            self.press_lookups += 1;
            n.actions = action_names(el);
        }

        n.handle = self.els.len();
        self.els.push(SendEl(el.clone()));

        // Skip subtrees that are wholly outside the window, and respect the budgets.
        let inside = match (n.frame, self.window) {
            (Some(f), Some(w)) => f.x < w.x + w.w && f.x + f.w > w.x && f.y < w.y + w.h && f.y + f.h > w.y,
            _ => true,
        };
        let over = self.els.len() >= self.limits.max_nodes || depth >= self.limits.max_depth || self.started.elapsed() > self.limits.budget;
        if inside
            && !over
            && n.role != "AXScrollBar"
            && n.role != "AXMenuBar"
            && let Some(kids) = get(12)
            && let Some(arr) = kids.downcast_ref::<CFArray>()
        {
            // SAFETY: AXChildren is an array of AXUIElement.
            let arr: &CFArray<CFType> = unsafe { &*(arr as *const CFArray).cast() };
            for i in 0..arr.len().min(self.limits.max_children) {
                let Some(kid) = arr.get(i) else { continue };
                let Some(k) = kid.downcast_ref::<AXUIElement>() else { continue };
                // SAFETY: valid reference, retained for our use.
                let k = unsafe { CFRetained::retain(NonNull::from(k)) };
                if let Some(child) = self.read(&k, depth + 1) {
                    n.children.push(child);
                }
                if self.els.len() >= self.limits.max_nodes {
                    break;
                }
            }
        }
        Some(n)
    }
}

/// The window of `pid` the user is working in: focused, else main, else the first one.
pub fn front_window(app: &AXUIElement) -> Option<CFRetained<AXUIElement>> {
    attr_element(app, "AXFocusedWindow").or_else(|| attr_element(app, "AXMainWindow")).or_else(|| {
        let v = attr(app, "AXWindows")?;
        let arr = v.downcast_ref::<CFArray>()?;
        // SAFETY: AXWindows is an array of AXUIElement.
        let arr: &CFArray<CFType> = unsafe { &*(arr as *const CFArray).cast() };
        let first = arr.get(0)?;
        let w = first.downcast_ref::<AXUIElement>()?;
        // SAFETY: valid reference, retained for our use.
        Some(unsafe { CFRetained::retain(NonNull::from(w)) })
    })
}

/// Everything `scene()` needs from one frontmost app.
pub fn capture_app(pid: i32, app_name: &str, running: Vec<String>, limits: Limits) -> (Capture, Vec<SendEl>) {
    let app = app_element(pid);
    set_timeout(&app, 0.4);
    let mut reader = Reader::new(limits);
    let mut cap = Capture { app: app_name.to_owned(), running_apps: running, ..Capture::default() };
    if let Some(win) = front_window(&app) {
        cap.window_title = attr_string(&win, "AXTitle").unwrap_or_default();
        cap.root = reader.read_window(&win);
        cap.window = cap.root.frame;
    }
    (cap, reader.els)
}
