//! Executing commands against the last scene: UIA patterns first, `SendInput` when a pattern is missing.

use crate::apps;
use crate::effect::{Probe, effect_of};
use crate::input;
use crate::keys;
use crate::model::APP_HANDLE;
use crate::uia::{Snapshot, Uia, current_value};
use osd_protocol::{ActionResult, Effect, Element, ElementRef};
use std::time::{Duration, Instant};
use windows::Win32::UI::Accessibility::*;

/// Moves a COM pointer to a helper thread for one call. Sound because every call here is made on an
/// element from the multithreaded apartment, whose proxies may be used from any thread of it.
struct Mover<T>(T);
// SAFETY: see above; the pointer is used by exactly one thread at a time.
unsafe impl<T> Send for Mover<T> {}

/// Run `f` on a helper thread and give up waiting after `limit`.
///
/// `Invoke` on a button that opens a modal dialog does not return until the dialog closes, which
/// would freeze the UIA thread. The action has been delivered by then, so a timeout is a success.
fn bounded(limit: Duration, f: impl FnOnce() -> windows::core::Result<()> + Send + 'static) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // SAFETY: this thread joins the multithreaded apartment for the length of the call.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let _ = tx.send(f().is_ok());
    });
    rx.recv_timeout(limit).unwrap_or(true)
}

fn live<'a>(snap: &'a Snapshot, r: &ElementRef) -> Result<(&'a IUIAutomationElement, &'a Element, usize), String> {
    let (h, e) = snap.items.get(r).ok_or_else(|| format!("{r} is not in the last scene; read the screen again"))?;
    if *h == APP_HANDLE {
        return Err("app".into());
    }
    let el = &snap.els[*h];
    // SAFETY: a live property read; it fails once the element is gone.
    if unsafe { el.CurrentProcessId() }.is_err() {
        return Err(format!("{r} \"{}\" is gone from the screen", e.name));
    }
    Ok((el, e, *h))
}

fn centre(el: &IUIAutomationElement, fallback: &Element) -> (f64, f64) {
    // SAFETY: live property read.
    let f = unsafe { el.CurrentBoundingRectangle() }
        .ok()
        .map(|r| (r.left as f64, r.top as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64))
        .filter(|(_, _, w, h)| *w > 0.0 && *h > 0.0)
        .unwrap_or((fallback.bounds.x as f64, fallback.bounds.y as f64, fallback.bounds.w as f64, fallback.bounds.h as f64));
    (f.0 + f.2 / 2.0, f.1 + f.3 / 2.0)
}

fn wait_for_change(uia: &Uia, before: &Probe, target: Option<&IUIAutomationElement>, max: Duration) -> Probe {
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(15));
        let now = uia.probe(target);
        if &now != before || start.elapsed() >= max {
            return now;
        }
    }
}

fn finish(uia: &Uia, before: &Probe, target: Option<&IUIAutomationElement>, max: Duration) -> ActionResult {
    let after = wait_for_change(uia, before, target, max);
    ActionResult::ok(effect_of(before, &after))
}

fn focus(el: &IUIAutomationElement) -> bool {
    // SAFETY: live call.
    unsafe { el.SetFocus() }.is_ok()
}

fn click_centre(el: &IUIAutomationElement, e: &Element) -> bool {
    let (x, y) = centre(el, e);
    input::click_at(x, y).is_ok()
}

/// Activate with the most meaningful pattern the element has; `false` when it has none that works.
fn activate_pattern(el: &IUIAutomationElement, snap: &Snapshot, handle: usize) -> bool {
    let has = |p: &str| snap.patterns[handle].contains(&p);
    if has("Invoke")
        && let Ok(p) = unsafe { el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
    {
        let p = Mover(p);
        return bounded(Duration::from_millis(400), move || {
            let p = p;
            // SAFETY: see `Mover`.
            unsafe { p.0.Invoke() }
        });
    }
    if has("Toggle")
        && let Ok(p) = unsafe { el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) }
    {
        return unsafe { p.Toggle() }.is_ok();
    }
    if has("SelectionItem")
        && let Ok(p) = unsafe { el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) }
    {
        return unsafe { p.Select() }.is_ok();
    }
    if has("ExpandCollapse")
        && let Ok(p) = unsafe { el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) }
    {
        let open = unsafe { p.CurrentExpandCollapseState() }.is_ok_and(|s| s == ExpandCollapseState_Expanded);
        return if open { unsafe { p.Collapse() } } else { unsafe { p.Expand() } }.is_ok();
    }
    false
}

pub fn click(uia: &Uia, target: &ElementRef) -> ActionResult {
    let Some(snap) = &uia.snapshot else { return ActionResult::failed("no scene yet: read the screen before acting") };
    if let Some((h, e)) = snap.items.get(target)
        && *h == APP_HANDLE
    {
        let before = uia.probe(None);
        if !apps::activate(&e.name) {
            return ActionResult::failed(format!("could not switch to {}", e.name));
        }
        return finish(uia, &before, None, Duration::from_millis(400));
    }
    let (el, e, handle) = match live(snap, target) {
        Ok(t) => t,
        Err(m) => return ActionResult::failed(m),
    };
    let before = uia.probe(Some(el));
    let done = if e.flags.editable {
        // A text field has no press: focus it. If the app refuses, click it.
        focus(el) || click_centre(el, e)
    } else {
        activate_pattern(el, snap, handle) || click_centre(el, e)
    };
    if !done {
        return ActionResult::failed(format!("could not click {target} \"{}\"", e.name));
    }
    finish(uia, &before, Some(el), Duration::from_millis(150))
}

/// Set the whole value through the Value pattern. True only when reading it back gives `text`.
fn set_value(el: &IUIAutomationElement, text: &str) -> bool {
    // SAFETY: live COM calls.
    unsafe {
        let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) else { return false };
        if p.CurrentIsReadOnly().is_ok_and(|b| b.as_bool()) {
            return false;
        }
        let bstr = windows::core::BSTR::from(text);
        p.SetValue(&bstr).is_ok() && current_value(el).as_deref() == Some(text)
    }
}

pub fn type_into(uia: &Uia, target: &ElementRef, text: &str) -> ActionResult {
    let Some(snap) = &uia.snapshot else { return ActionResult::failed("no scene yet: read the screen before acting") };
    let (el, e, _) = match live(snap, target) {
        Ok(t) => t,
        Err(m) => return ActionResult::failed(m),
    };
    if e.flags.secure {
        return ActionResult::failed("secure field: the agent never types into it");
    }
    let before = uia.probe(Some(el));
    focus(el);
    // First choice: set the value directly (fast, exact, replaces the whole field).
    if set_value(el, text) {
        return finish(uia, &before, Some(el), Duration::from_millis(30));
    }
    // Fallback: focus, select all, type as unicode key events.
    let fallback = (|| {
        if !focus(el) {
            click_centre(el, e);
        }
        std::thread::sleep(Duration::from_millis(30));
        input::key(keys::parse_combo("ctrl+a")?)?;
        if text.is_empty() {
            return input::key(keys::parse_combo("delete")?);
        }
        input::type_text(text)
    })();
    match fallback {
        Ok(()) => finish(uia, &before, Some(el), Duration::from_millis(200)),
        Err(m) => ActionResult::failed(m),
    }
}

pub fn key(uia: &Uia, combo: &str) -> ActionResult {
    let parsed = match keys::parse_combo(combo) {
        Ok(c) => c,
        Err(m) => return ActionResult::failed(m),
    };
    let before = uia.probe(None);
    if let Err(m) = input::key(parsed) {
        return ActionResult::failed(m);
    }
    finish(uia, &before, None, Duration::from_millis(150))
}

pub fn open(uia: &Uia, app: &str) -> ActionResult {
    let before = uia.probe(None);
    if !apps::activate(app) {
        let started = apps::launch(app);
        // Not a path or a shell verb: ask the Start menu, which knows Store apps by display name.
        if started.is_err()
            && let Err(m) = apps::launch_via_start(app)
        {
            return ActionResult::failed(format!("could not open {app}: {m}"));
        }
    }
    // Opening is slow and its effect is the whole point: wait until the front window is that app.
    let want = app.trim().trim_end_matches(".exe").to_lowercase();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        if let Some(h) = apps::foreground() {
            let name = apps::app_name(h).to_lowercase();
            if name.contains(&want) || apps::window_title(h).to_lowercase().contains(&want) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let after = uia.probe(None);
    let effect = if before.pid != after.pid { Effect::AppOpened } else { effect_of(&before, &after) };
    ActionResult::ok(effect)
}

/// A scroll axis amount: `n` small steps in one direction through the Scroll pattern.
fn pattern_scroll(p: &IUIAutomationScrollPattern, dx: i32, dy: i32) -> bool {
    let axis = |n: i32| -> ScrollAmount {
        if n > 0 {
            ScrollAmount_SmallIncrement
        } else if n < 0 {
            ScrollAmount_SmallDecrement
        } else {
            ScrollAmount_NoAmount
        }
    };
    // SAFETY: live pattern calls; an axis that cannot scroll makes the call fail, which sends us to the wheel.
    unsafe {
        let ok_v = dy == 0 || p.CurrentVerticallyScrollable().is_ok_and(|b| b.as_bool());
        let ok_h = dx == 0 || p.CurrentHorizontallyScrollable().is_ok_and(|b| b.as_bool());
        if !ok_v || !ok_h {
            return false;
        }
        for _ in 0..dx.abs().max(dy.abs()).min(60) {
            if p.Scroll(
                if dx.abs() > 0 { axis(dx) } else { ScrollAmount_NoAmount },
                if dy.abs() > 0 { axis(dy) } else { ScrollAmount_NoAmount },
            )
            .is_err()
            {
                return false;
            }
        }
    }
    true
}

/// The first element at or above `handle` that scrolls.
fn scroller(snap: &Snapshot, mut handle: usize) -> Option<IUIAutomationElement> {
    loop {
        if snap.patterns[handle].contains(&"Scroll") {
            return Some(snap.els[handle].clone());
        }
        handle = snap.parents[handle]?;
    }
}

pub fn scroll(uia: &Uia, target: Option<&ElementRef>, dx: i32, dy: i32) -> ActionResult {
    let Some(snap) = &uia.snapshot else { return ActionResult::failed("nothing to scroll: read the screen first") };
    let (handle, point) = match target {
        Some(t) => match live(snap, t) {
            Ok((el, e, h)) => (Some(h), centre(el, e)),
            Err(m) => return ActionResult::failed(m),
        },
        None => match snap.items.values().find(|(_, e)| e.role == "window") {
            Some((h, e)) => {
                // With no target, prefer the largest element that scrolls; else wheel over the window.
                let biggest = snap
                    .items
                    .values()
                    .filter(|(h, _)| *h != APP_HANDLE && snap.patterns[*h].contains(&"Scroll"))
                    .max_by(|a, b| (a.1.bounds.w * a.1.bounds.h).total_cmp(&(b.1.bounds.w * b.1.bounds.h)))
                    .map(|(h, _)| *h);
                let centre = (e.bounds.x as f64 + e.bounds.w as f64 / 2.0, e.bounds.y as f64 + e.bounds.h as f64 / 2.0);
                (biggest.or(Some(*h)), centre)
            }
            None => return ActionResult::failed("nothing to scroll: read the screen first"),
        },
    };
    if let Some(h) = handle
        && let Some(el) = scroller(snap, h)
        && let Ok(p) = unsafe { el.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId) }
        && pattern_scroll(&p, dx, dy)
    {
        return ActionResult::ok(Effect::Local);
    }
    match input::scroll_at(point.0, point.1, dx, dy) {
        Ok(()) => ActionResult::ok(Effect::Local),
        Err(m) => ActionResult::failed(m),
    }
}
