//! UI Automation: one cached call reads the front window's whole tree into a [`Capture`], and the
//! live elements are kept so a later command can act on them.
//!
//! COM objects live on one worker thread (multithreaded apartment). Everything that touches them runs
//! there as a job, so no COM pointer ever crosses a thread.

use crate::apps;
use crate::effect::Probe;
use crate::model::{self, Capture, RawNode, control_type_name};
use osd_protocol::{Bounds, Element, ElementRef, HostError};
use std::collections::HashMap;
use std::sync::mpsc;
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::*;
use windows::core::Interface;

const MAX_NODES: usize = 3000;
/// Longest text read out of a text pattern for the scene.
const MAX_TEXT: i32 = 400;

/// The UIA pattern ids this host cares about, with the names the model uses.
const PATTERNS: [(UIA_PATTERN_ID, &str); 7] = [
    (UIA_InvokePatternId, "Invoke"),
    (UIA_ValuePatternId, "Value"),
    (UIA_TogglePatternId, "Toggle"),
    (UIA_ExpandCollapsePatternId, "ExpandCollapse"),
    (UIA_SelectionItemPatternId, "SelectionItem"),
    (UIA_ScrollPatternId, "Scroll"),
    (UIA_TextPatternId, "Text"),
];

/// Live elements from one scene read, and how they relate, kept for the next command.
pub struct Snapshot {
    pub els: Vec<IUIAutomationElement>,
    pub parents: Vec<Option<usize>>,
    /// Pattern names per handle, as read.
    pub patterns: Vec<Vec<&'static str>>,
    pub items: HashMap<ElementRef, (usize, Element)>,
}

/// Everything the worker thread owns.
pub struct Uia {
    pub auto: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    pub snapshot: Option<Snapshot>,
}

/// A BSTR as a Rust string.
pub fn bstr(b: &windows::core::BSTR) -> String {
    String::from_utf16_lossy(b)
}

fn fail(what: &str, e: windows::core::Error) -> HostError {
    HostError::Failed(format!("{what}: {e}"))
}

impl Uia {
    pub fn new() -> Result<Self, HostError> {
        // SAFETY: standard COM start-up on this thread; S_FALSE (already initialised) is fine.
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() {
                return Err(HostError::Failed(format!("CoInitializeEx failed: {hr:?}")));
            }
            let auto: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(|e| fail("create IUIAutomation", e))?;
            let cache = auto.CreateCacheRequest().map_err(|e| fail("create cache request", e))?;
            for id in [
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_AutomationIdPropertyId,
                UIA_ClassNamePropertyId,
                UIA_HelpTextPropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
            ] {
                cache.AddProperty(id).map_err(|e| fail("cache property", e))?;
            }
            for (id, _) in PATTERNS {
                cache.AddPattern(id).map_err(|e| fail("cache pattern", e))?;
            }
            // The whole subtree of the control view comes back in one call; elements stay live for acting.
            cache.SetTreeScope(TreeScope_Subtree).map_err(|e| fail("cache scope", e))?;
            cache.SetAutomationElementMode(AutomationElementMode_Full).map_err(|e| fail("cache mode", e))?;
            let control_view = auto.ControlViewCondition().map_err(|e| fail("control view", e))?;
            cache.SetTreeFilter(&control_view).map_err(|e| fail("cache filter", e))?;
            Ok(Self { auto, cache, snapshot: None })
        }
    }

    /// Read the foreground window. Returns the capture and stores the live elements.
    pub fn read(&mut self) -> Result<Capture, HostError> {
        let hwnd = apps::foreground().ok_or_else(|| HostError::Failed("no foreground window".into()))?;
        // SAFETY: COM calls on the apartment this thread initialised.
        let root = unsafe { self.auto.ElementFromHandleBuildCache(hwnd, &self.cache) }.map_err(|e| fail("read the window", e))?;
        let mut reader = Reader { els: Vec::new(), parents: Vec::new(), patterns: Vec::new() };
        let node = reader.node(&root, None, 0);
        let app = apps::app_name(hwnd);
        let window_title = apps::window_title(hwnd);
        let frame = node.frame;
        let capture = Capture { app, window_title, running_apps: apps::running_apps(), window: frame, root: node };
        self.snapshot = Some(Snapshot { els: reader.els, parents: reader.parents, patterns: reader.patterns, items: HashMap::new() });
        Ok(capture)
    }

    /// Remember which element each ref points at.
    pub fn remember(&mut self, built: &model::Built) {
        if let Some(s) = &mut self.snapshot {
            s.items = built.kept.iter().map(|k| (k.element.id.clone(), (k.handle, k.element.clone()))).collect();
        }
    }

    /// A cheap fingerprint of the front window and focus, to tell what an action changed.
    pub fn probe(&self, target: Option<&IUIAutomationElement>) -> Probe {
        let Some(hwnd) = apps::foreground() else { return Probe::default() };
        let focus = unsafe { self.auto.GetFocusedElement() }
            .map(|f| {
                // SAFETY: live calls on a live element; failures read as empty.
                unsafe {
                    (
                        control_type_name(f.CurrentControlType().map(|c| c.0).unwrap_or(0)).to_owned(),
                        f.CurrentName().map(|b| bstr(&b)).unwrap_or_default(),
                        current_value(&f).unwrap_or_default(),
                    )
                }
            })
            .unwrap_or_default();
        Probe {
            pid: apps::pid_of(hwnd),
            hwnd: hwnd.0 as isize,
            window_title: apps::window_title(hwnd),
            windows: apps::app_windows().len(),
            focus,
            target_value: target.and_then(current_value).unwrap_or_default(),
        }
    }
}

/// The current text or value of an element: Value pattern first, then the Text pattern's document.
pub fn current_value(el: &IUIAutomationElement) -> Option<String> {
    // SAFETY: live COM calls; an absent pattern is an error, not a crash.
    unsafe {
        if let Ok(v) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            && let Ok(s) = v.CurrentValue()
        {
            return Some(bstr(&s));
        }
        let t = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()?;
        let text = t.DocumentRange().ok()?.GetText(-1).ok()?;
        Some(bstr(&text))
    }
}

struct Reader {
    els: Vec<IUIAutomationElement>,
    parents: Vec<Option<usize>>,
    patterns: Vec<Vec<&'static str>>,
}

fn rect_to_bounds(r: RECT) -> Option<Bounds> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    // Elements with no rectangle report an empty one, and some report absurd ones.
    (w > 0 && h > 0 && w < 100_000 && h < 100_000).then_some(Bounds { x: r.left as f32, y: r.top as f32, w: w as f32, h: h as f32 })
}

impl Reader {
    fn node(&mut self, el: &IUIAutomationElement, parent: Option<usize>, depth: usize) -> RawNode {
        let handle = self.els.len();
        self.els.push(el.clone());
        self.parents.push(parent);
        self.patterns.push(Vec::new());
        // SAFETY: every call below reads cached data of an element built with our cache request.
        let mut n = unsafe {
            RawNode {
                control_type: control_type_name(el.CachedControlType().map(|c| c.0).unwrap_or(0)).to_owned(),
                class_name: el.CachedClassName().map(|s| bstr(&s)).unwrap_or_default(),
                name: el.CachedName().map(|s| bstr(&s)).unwrap_or_default(),
                help_text: el.CachedHelpText().map(|s| bstr(&s)).unwrap_or_default(),
                automation_id: el.CachedAutomationId().map(|s| bstr(&s)).unwrap_or_default(),
                frame: el.CachedBoundingRectangle().ok().and_then(rect_to_bounds),
                disabled: !el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
                focused: el.CachedHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false),
                offscreen: el.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false),
                password: el.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(false),
                handle,
                ..RawNode::default()
            }
        };
        self.read_patterns(el, &mut n);
        if depth < 60
            && self.els.len() < MAX_NODES
            && let Some(kids) = unsafe { el.GetCachedChildren() }.ok()
        {
            let count = unsafe { kids.Length() }.unwrap_or(0);
            for i in 0..count {
                if self.els.len() >= MAX_NODES {
                    break;
                }
                if let Ok(child) = unsafe { kids.GetElement(i) } {
                    let c = self.node(&child, Some(handle), depth + 1);
                    n.children.push(c);
                }
            }
        }
        n
    }

    fn read_patterns(&mut self, el: &IUIAutomationElement, n: &mut RawNode) {
        let handle = n.handle;
        // SAFETY: cached pattern reads; an unsupported pattern comes back as an error.
        unsafe {
            for (id, name) in PATTERNS {
                if el.GetCachedPattern(id).is_ok_and(|p| !p.as_raw().is_null()) {
                    n.patterns.push(name.to_owned());
                    self.patterns[handle].push(name);
                }
            }
            if n.has("Value")
                && let Ok(v) = el.GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            {
                n.value = v.CachedValue().map(|s| bstr(&s)).unwrap_or_default();
                n.read_only = v.CachedIsReadOnly().map(|b| b.as_bool()).unwrap_or(false);
            }
            if n.has("Toggle")
                && let Ok(t) = el.GetCachedPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                && let Ok(state) = t.CachedToggleState()
            {
                n.value = if state == ToggleState_On {
                    "1"
                } else if state == ToggleState_Off {
                    "0"
                } else {
                    "mixed"
                }
                .to_owned();
            }
            if n.has("SelectionItem")
                && let Ok(s) = el.GetCachedPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            {
                n.selected = s.CachedIsSelected().map(|b| b.as_bool()).unwrap_or(false);
            }
            // A focused document that only has a Text pattern (new Notepad, Word) still shows what it holds.
            if n.focused
                && n.value.is_empty()
                && !n.password
                && n.has("Text")
                && let Ok(t) = el.GetCachedPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                && let Ok(range) = t.DocumentRange()
                && let Ok(text) = range.GetText(MAX_TEXT)
            {
                n.value = bstr(&text);
            }
        }
    }
}

type Job = Box<dyn FnOnce(&mut Uia) + Send>;

/// A thread that owns the COM objects and runs jobs one at a time.
pub struct Worker {
    tx: mpsc::Sender<Job>,
}

impl Worker {
    pub fn spawn() -> Result<Self, HostError> {
        let (tx, rx) = mpsc::channel::<Job>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), HostError>>();
        std::thread::Builder::new()
            .name("osd-host-windows-uia".into())
            .spawn(move || {
                let mut uia = match Uia::new() {
                    Ok(u) => {
                        let _ = ready_tx.send(Ok(()));
                        u
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                while let Ok(job) = rx.recv() {
                    job(&mut uia);
                }
            })
            .map_err(|e| HostError::Failed(format!("could not start the UIA thread: {e}")))?;
        ready_rx.recv().map_err(|_| HostError::Closed)??;
        Ok(Self { tx })
    }

    /// Run `f` on the worker thread and wait for its answer without blocking the async runtime.
    pub async fn run<R: Send + 'static>(&self, f: impl FnOnce(&mut Uia) -> R + Send + 'static) -> Result<R, HostError> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.tx.send(Box::new(move |u| drop(tx.send(f(u))))).map_err(|_| HostError::Closed)?;
        rx.await.map_err(|_| HostError::Closed)
    }
}
