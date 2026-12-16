//! Executing commands against the last scene, and reading back what changed.

use crate::apps;
use crate::ax::{self, SendEl};
use crate::input;
use crate::keys;
use crate::model::APP_HANDLE;
use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFRetained, CFString, CFType};
use osd_protocol::{ActionResult, Effect, Element};
use std::time::{Duration, Instant};

/// The handles from one scene read, kept so a later command can find the live element.
pub struct Snapshot {
    pub els: Vec<SendEl>,
    pub items: std::collections::HashMap<osd_protocol::ElementRef, (usize, Element)>,
}

/// A cheap fingerprint of what the user would see change: app, windows, focus, the target's value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Probe {
    pid: i32,
    window_title: String,
    windows: usize,
    window_children: usize,
    focus: (String, String, String),
    target_value: String,
}

fn window_count(app: &AXUIElement) -> usize {
    ax::attr(app, "AXWindows").and_then(|v| v.downcast_ref::<objc2_core_foundation::CFArray>().map(|a| a.count() as usize)).unwrap_or(0)
}

pub fn probe(target: Option<&AXUIElement>) -> Probe {
    let Some(pid) = apps::frontmost_pid() else { return Probe::default() };
    let app = ax::app_element(pid);
    ax::set_timeout(&app, 0.25);
    let win = ax::front_window(&app);
    let focus = ax::attr_element(&app, "AXFocusedUIElement")
        .map(|f| {
            (
                ax::attr_string(&f, "AXRole").unwrap_or_default(),
                ax::attr_string(&f, "AXTitle").unwrap_or_default(),
                ax::attr_string(&f, "AXValue").unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    Probe {
        pid,
        window_title: win.as_ref().and_then(|w| ax::attr_string(w, "AXTitle")).unwrap_or_default(),
        windows: window_count(&app),
        window_children: win
            .as_ref()
            .and_then(|w| ax::attr(w, "AXChildren"))
            .and_then(|v| v.downcast_ref::<objc2_core_foundation::CFArray>().map(|a| a.count() as usize))
            .unwrap_or(0),
        focus,
        target_value: target.and_then(|t| ax::attr_string(t, "AXValue")).unwrap_or_default(),
    }
}

/// What changed between two probes, in the protocol's terms.
pub fn effect_of(before: &Probe, after: &Probe) -> Effect {
    if before.pid != after.pid || after.windows > before.windows {
        Effect::AppOpened
    } else if before.window_title != after.window_title
        || before.windows != after.windows
        || before.window_children != after.window_children
    {
        Effect::ScreenChanged
    } else if before.focus != after.focus || before.target_value != after.target_value {
        Effect::Local
    } else {
        Effect::None
    }
}

fn set_bool(el: &AXUIElement, name: &str, on: bool) -> bool {
    let key = CFString::from_str(name);
    let v = objc2_core_foundation::CFBoolean::new(on);
    // SAFETY: valid attribute name and CF value.
    let err = unsafe { el.set_attribute_value(&key, v.as_ref()) };
    err == AXError::Success
}

fn set_string(el: &AXUIElement, name: &str, value: &str) -> bool {
    let key = CFString::from_str(name);
    let v = CFString::from_str(value);
    let v: &CFType = v.as_ref();
    // SAFETY: valid attribute name and CF value.
    let err = unsafe { el.set_attribute_value(&key, v) };
    err == AXError::Success
}

fn press(el: &AXUIElement) -> bool {
    let a = CFString::from_static_str("AXPress");
    // SAFETY: valid action name.
    let err = unsafe { el.perform_action(&a) };
    err == AXError::Success
}

fn centre(el: &AXUIElement, fallback: &Element) -> (f64, f64) {
    let f = ax::frame_of(el).unwrap_or(fallback.bounds);
    ((f.x + f.w / 2.0) as f64, (f.y + f.h / 2.0) as f64)
}

fn wait_for_change(before: &Probe, target: Option<&AXUIElement>, max: Duration) -> Probe {
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(12));
        let now = probe(target);
        if &now != before || start.elapsed() >= max {
            return now;
        }
    }
}

fn live<'a>(snap: &'a Snapshot, r: &osd_protocol::ElementRef) -> Result<(&'a AXUIElement, &'a Element, usize), String> {
    let (h, e) = snap.items.get(r).ok_or_else(|| format!("{r} is not in the last scene; read the screen again"))?;
    if *h == APP_HANDLE {
        return Err("app".into());
    }
    let el: &AXUIElement = &snap.els[*h].0;
    if ax::attr_string(el, "AXRole").is_none() {
        return Err(format!("{r} \"{}\" is gone from the screen", e.name));
    }
    Ok((el, e, *h))
}

pub fn click(snap: &Snapshot, target: &osd_protocol::ElementRef) -> ActionResult {
    let before_target = snap.items.get(target);
    if let Some((h, e)) = before_target
        && *h == APP_HANDLE
    {
        let before = probe(None);
        if !apps::activate(&e.name) {
            return ActionResult::failed(format!("could not switch to {}", e.name));
        }
        return finish(&before, None, Duration::from_millis(400));
    }
    let (el, e, _) = match live(snap, target) {
        Ok(t) => t,
        Err(m) => return ActionResult::failed(m),
    };
    let before = probe(Some(el));
    let done = if e.flags.editable {
        // A text field has no press: focus it. If the app refuses, click it.
        set_bool(el, "AXFocused", true) || press(el) || cg_click(el, e).is_ok()
    } else {
        press(el) || cg_click(el, e).is_ok()
    };
    if !done {
        return ActionResult::failed(format!("could not click {target} \"{}\"", e.name));
    }
    finish(&before, Some(el), Duration::from_millis(120))
}

fn cg_click(el: &AXUIElement, e: &Element) -> Result<(), String> {
    let (x, y) = centre(el, e);
    input::click_at(x, y)
}

pub fn type_into(snap: &Snapshot, target: &osd_protocol::ElementRef, text: &str) -> ActionResult {
    let (el, e, _) = match live(snap, target) {
        Ok(t) => t,
        Err(m) => return ActionResult::failed(m),
    };
    if e.flags.secure {
        return ActionResult::failed("secure field: the agent never types into it");
    }
    let before = probe(Some(el));
    set_bool(el, "AXFocused", true);
    // First choice: set the value directly (fast, exact, replaces the whole field).
    if set_string(el, "AXValue", text) && ax::attr_string(el, "AXValue").as_deref() == Some(text) {
        return finish(&before, Some(el), Duration::from_millis(30));
    }
    // Fallback: focus, select all, type as unicode key events.
    let fallback = (|| {
        if !set_bool(el, "AXFocused", true) {
            cg_click(el, e)?;
        }
        std::thread::sleep(Duration::from_millis(30));
        input::key(keys::parse_combo("cmd+a")?)?;
        if text.is_empty() {
            return input::key(keys::parse_combo("delete")?);
        }
        input::type_text(text)
    })();
    match fallback {
        Ok(()) => finish(&before, Some(el), Duration::from_millis(120)),
        Err(m) => ActionResult::failed(m),
    }
}

pub fn key(combo: &str) -> ActionResult {
    let parsed = match keys::parse_combo(combo) {
        Ok(c) => c,
        Err(m) => return ActionResult::failed(m),
    };
    let before = probe(None);
    if let Err(m) = input::key(parsed) {
        return ActionResult::failed(m);
    }
    finish(&before, None, Duration::from_millis(120))
}

pub fn open(app: &str) -> ActionResult {
    let before = probe(None);
    if !apps::activate(app)
        && let Err(m) = apps::launch(app)
    {
        return ActionResult::failed(format!("could not open {app}: {m}"));
    }
    // Opening is slow and its effect is the whole point: wait until the front app is that app.
    let want = app.trim().trim_end_matches(".app").to_lowercase();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if let Some(pid) = apps::frontmost_pid()
            && apps::app_name(pid).to_lowercase().contains(&want)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let after = probe(None);
    let effect = if before.pid != after.pid { Effect::AppOpened } else { effect_of(&before, &after) };
    ActionResult::ok(effect)
}

pub fn scroll(snap: Option<&Snapshot>, target: Option<&osd_protocol::ElementRef>, dx: i32, dy: i32) -> ActionResult {
    let point = match (snap, target) {
        (Some(s), Some(t)) => match live(s, t) {
            Ok((el, e, _)) => Some(centre(el, e)),
            Err(m) => return ActionResult::failed(m),
        },
        (Some(s), None) => s
            .items
            .values()
            .find(|(_, e)| e.role == "window")
            .map(|(_, e)| (e.bounds.x as f64 + e.bounds.w as f64 / 2.0, e.bounds.y as f64 + e.bounds.h as f64 / 2.0)),
        _ => None,
    };
    let Some((x, y)) = point else { return ActionResult::failed("nothing to scroll: read the screen first") };
    match input::scroll_at(x, y, dx, dy) {
        Ok(()) => ActionResult::ok(Effect::Local),
        Err(m) => ActionResult::failed(m),
    }
}

fn finish(before: &Probe, target: Option<&AXUIElement>, max: Duration) -> ActionResult {
    let after = wait_for_change(before, target, max);
    ActionResult::ok(effect_of(before, &after))
}

#[allow(dead_code)]
fn _assert_send(_: CFRetained<AXUIElement>) {}
