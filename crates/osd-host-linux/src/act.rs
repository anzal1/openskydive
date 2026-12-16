//! Executing commands against the last scene, and reading back what changed.
//!
//! Order of preference for every command: an AT-SPI action (exact, works on X11 and Wayland, needs
//! no input injection), then synthetic input where the session allows it.

use crate::a11y::{self, Conn, Handles, WinInfo};
use crate::desktop;
use crate::events::Shared;
use crate::keys;
use crate::model::APP_HANDLE;
use crate::session::Session;
use crate::x11::X11;
use atspi::{CoordType, Interface};
use osd_protocol::{ActionResult, Effect, Element, ElementRef};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// The live objects from one scene read, kept so a later command can find them again.
pub struct Snapshot {
    pub handles: Handles,
    pub items: HashMap<ElementRef, (usize, Element)>,
    /// Window of every other app, to switch to it.
    pub app_windows: HashMap<String, atspi::ObjectRefOwned>,
}

/// What `act` needs from the host.
pub struct Ctx<'a> {
    pub conn: &'a Conn,
    pub x11: Option<&'a Arc<X11>>,
    pub session: Session,
    pub shared: &'a Shared,
}

/// A cheap fingerprint of what the user would see change: windows, title, event count, target value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Probe {
    changes: u64,
    app: String,
    title: String,
    windows: usize,
    target_value: String,
}

async fn target_value(conn: &Conn, target: Option<&atspi::ObjectRefOwned>) -> String {
    let Some(t) = target else { return String::new() };
    let Ok(txt) = a11y::text(conn, t).await else { return String::new() };
    let n = txt.character_count().await.unwrap_or(0).clamp(0, 400);
    txt.get_text(0, n).await.unwrap_or_default()
}

pub async fn probe(cx: &Ctx<'_>, target: Option<&atspi::ObjectRefOwned>) -> Probe {
    let wins = a11y::scan_windows(cx.conn).await.unwrap_or_default();
    let hint = cx.shared.hint();
    let front: Option<&WinInfo> = a11y::pick_window(&wins, hint.as_ref());
    Probe {
        changes: cx.shared.changes.load(Ordering::Relaxed),
        app: front.map(|w| w.app.clone()).unwrap_or_default(),
        title: front.map(|w| w.title.clone()).unwrap_or_default(),
        windows: wins.iter().filter(|w| w.showing).count(),
        target_value: target_value(cx.conn, target).await,
    }
}

/// What changed between two probes, in the protocol's terms.
pub fn effect_of(before: &Probe, after: &Probe) -> Effect {
    if before.app != after.app || after.windows > before.windows {
        Effect::AppOpened
    } else if before.title != after.title || before.windows != after.windows {
        Effect::ScreenChanged
    } else if before.changes != after.changes || before.target_value != after.target_value {
        Effect::Local
    } else {
        Effect::None
    }
}

async fn finish(cx: &Ctx<'_>, before: &Probe, target: Option<&atspi::ObjectRefOwned>, max: Duration) -> ActionResult {
    let start = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(12)).await;
        let now = probe(cx, target).await;
        if &now != before || start.elapsed() >= max {
            return ActionResult::ok(effect_of(before, &now));
        }
    }
}

async fn live<'a>(
    cx: &Ctx<'_>,
    snap: &'a Snapshot,
    r: &ElementRef,
) -> Result<(&'a atspi::ObjectRefOwned, &'a atspi::InterfaceSet, &'a Element), String> {
    let (h, e) = snap.items.get(r).ok_or_else(|| format!("{r} is not in the last scene; read the screen again"))?;
    if *h == APP_HANDLE {
        return Err("app".into());
    }
    let (obj, ifaces) = &snap.handles.objects[*h];
    let acc = a11y::accessible(cx.conn, obj).await?;
    if acc.get_role().await.is_err() {
        return Err(format!("{r} \"{}\" is gone from the screen", e.name));
    }
    Ok((obj, ifaces, e))
}

async fn centre(cx: &Ctx<'_>, obj: &atspi::ObjectRefOwned, fallback: &Element) -> (i32, i32) {
    let live = async {
        let c = a11y::component(cx.conn, obj).await.ok()?;
        c.get_extents(CoordType::Screen).await.ok()
    }
    .await;
    match live {
        Some((x, y, w, h)) if w > 0 && h > 0 => (x + w / 2, y + h / 2),
        _ => ((fallback.bounds.x + fallback.bounds.w / 2.0) as i32, (fallback.bounds.y + fallback.bounds.h / 2.0) as i32),
    }
}

const WANTED: [&str; 8] = ["click", "press", "activate", "toggle", "check", "select", "open", "jump"];

/// The index of the action to run for a click: a known name first, else the first one.
pub fn pick_action(names: &[String]) -> Option<usize> {
    if names.is_empty() {
        return None;
    }
    WANTED.iter().find_map(|w| names.iter().position(|n| n.eq_ignore_ascii_case(w))).or(Some(0))
}

async fn grab_focus(cx: &Ctx<'_>, obj: &atspi::ObjectRefOwned) -> bool {
    match a11y::component(cx.conn, obj).await {
        Ok(c) => c.grab_focus().await.unwrap_or(false),
        Err(_) => false,
    }
}

/// Run a blocking X11 call on a worker thread.
async fn on_x11<T: Send + 'static>(cx: &Ctx<'_>, f: impl FnOnce(&X11) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let Some(x) = cx.x11.cloned() else { return Err(no_input(cx.session)) };
    tokio::task::spawn_blocking(move || f(&x)).await.map_err(|e| e.to_string())?
}

pub fn no_input(session: Session) -> String {
    match session {
        Session::Wayland => {
            "this action needs synthetic input, which a Wayland session only allows through the RemoteDesktop portal (not built in yet); \
             the app did not accept the accessibility action"
                .to_owned()
        }
        _ => "no X11 display to send input to".to_owned(),
    }
}

pub async fn click(cx: &Ctx<'_>, snap: &Snapshot, target: &ElementRef) -> ActionResult {
    if let Some((h, e)) = snap.items.get(target)
        && *h == APP_HANDLE
    {
        return switch_app(cx, snap, &e.name).await;
    }
    let (obj, ifaces, e) = match live(cx, snap, target).await {
        Ok(t) => t,
        Err(m) => return ActionResult::failed(m),
    };
    let before = probe(cx, Some(obj)).await;
    let mut done = false;
    if e.flags.editable {
        done = grab_focus(cx, obj).await;
    } else if ifaces.contains(Interface::Action)
        && let Ok(a) = a11y::action(cx.conn, obj).await
    {
        let names: Vec<String> = a.get_actions().await.map(|v| v.into_iter().map(|x| x.name).collect()).unwrap_or_default();
        if let Some(i) = pick_action(&names) {
            done = a.do_action(i as i32).await.unwrap_or(false);
        }
    }
    if !done && !e.flags.editable && ifaces.contains(Interface::Component) {
        done = grab_focus(cx, obj).await && !matches!(e.role.as_str(), "button" | "link" | "menuitem" | "tab" | "checkbox" | "radio");
    }
    if !done && cx.x11.is_some() {
        let (x, y) = centre(cx, obj, e).await;
        done = on_x11(cx, move |x11| x11.click_at(x, y)).await.is_ok();
    }
    if !done {
        let why = if cx.x11.is_none() { format!(": {}", no_input(cx.session)) } else { String::new() };
        return ActionResult::failed(format!("could not click {target} \"{}\"{why}", e.name));
    }
    finish(cx, &before, Some(obj), Duration::from_millis(200)).await
}

pub async fn type_into(cx: &Ctx<'_>, snap: &Snapshot, target: &ElementRef, text: &str) -> ActionResult {
    let (obj, ifaces, e) = match live(cx, snap, target).await {
        Ok(t) => t,
        Err(m) => return ActionResult::failed(m),
    };
    if e.flags.secure {
        return ActionResult::failed("secure field: the agent never types into it");
    }
    let before = probe(cx, Some(obj)).await;
    grab_focus(cx, obj).await;
    // First choice: set the whole value through EditableText (exact, replaces the field).
    if ifaces.contains(Interface::EditableText)
        && let Ok(ed) = a11y::editable(cx.conn, obj).await
        && ed.set_text_contents(text).await.unwrap_or(false)
        && target_value(cx.conn, Some(obj)).await == text
    {
        return finish(cx, &before, Some(obj), Duration::from_millis(30)).await;
    }
    // Fallback: focus, select all, type as key events.
    let text = text.to_owned();
    let focused = grab_focus(cx, obj).await;
    let (x, y) = centre(cx, obj, e).await;
    let res = on_x11(cx, move |x11| {
        if !focused {
            x11.click_at(x, y)?;
        }
        std::thread::sleep(Duration::from_millis(30));
        x11.key(&keys::parse_combo("ctrl+a")?)?;
        if text.is_empty() { x11.key(&keys::parse_combo("backspace")?) } else { x11.type_text(&text) }
    })
    .await;
    match res {
        Ok(()) => finish(cx, &before, Some(obj), Duration::from_millis(120)).await,
        Err(m) => ActionResult::failed(format!("could not type into {target}: {m}")),
    }
}

pub async fn key(cx: &Ctx<'_>, combo: &str) -> ActionResult {
    let parsed = match keys::parse_combo(combo) {
        Ok(c) => c,
        Err(m) => return ActionResult::failed(m),
    };
    let before = probe(cx, None).await;
    match on_x11(cx, move |x11| x11.key(&parsed)).await {
        Ok(()) => finish(cx, &before, None, Duration::from_millis(120)).await,
        Err(m) => ActionResult::failed(m),
    }
}

/// Switch to a running app by focusing its window. Window managers decide whether that raises it.
async fn switch_app(cx: &Ctx<'_>, snap: &Snapshot, app: &str) -> ActionResult {
    let Some(win) = snap.app_windows.get(app) else { return ActionResult::failed(format!("{app} has no window to switch to")) };
    let before = probe(cx, None).await;
    if !grab_focus(cx, win).await {
        return ActionResult::failed(format!("could not switch to {app}: the window refused focus"));
    }
    finish(cx, &before, None, Duration::from_millis(400)).await
}

fn app_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    match std::env::var_os("XDG_DATA_HOME") {
        Some(h) if !h.is_empty() => dirs.push(std::path::PathBuf::from(h).join("applications")),
        _ => {
            if let Some(h) = std::env::var_os("HOME") {
                dirs.push(std::path::PathBuf::from(h).join(".local/share/applications"));
            }
        }
    }
    let data = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(data.split(':').filter(|s| !s.is_empty()).map(|d| std::path::PathBuf::from(d).join("applications")));
    dirs
}

pub fn installed_apps() -> Vec<desktop::Entry> {
    let mut out = Vec::new();
    for dir in app_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for f in rd.flatten() {
            let path = f.path();
            if path.extension().is_none_or(|x| x != "desktop") {
                continue;
            }
            let (Some(id), Ok(text)) = (path.file_name().and_then(|n| n.to_str()).map(str::to_owned), std::fs::read_to_string(&path))
            else {
                continue;
            };
            if let Some(entry) = desktop::parse(&id, path.clone(), &text) {
                out.push(entry);
            }
        }
    }
    out
}

fn launch(entry: &desktop::Entry) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let quiet = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let child = match quiet(Command::new("gio").arg("launch").arg(&entry.path)) {
        Ok(c) => Ok(c),
        Err(_) => {
            let words = desktop::exec_words(&entry.exec);
            let (prog, args) = words.split_first().ok_or("empty Exec line")?;
            quiet(Command::new(prog).args(args)).map_err(|e| format!("could not start {prog}: {e}"))
        }
    }?;
    // Reap the child so a short-lived launcher does not linger as a zombie.
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    Ok(())
}

pub async fn open(cx: &Ctx<'_>, snap: Option<&Snapshot>, app: &str) -> ActionResult {
    let before = probe(cx, None).await;
    let want = app.trim().trim_end_matches(".desktop").to_lowercase();
    // Already running: switch to it.
    let wins = a11y::scan_windows(cx.conn).await.unwrap_or_default();
    let running = wins.iter().find(|w| w.showing && w.app.to_lowercase().contains(&want));
    let activated = match (running, snap) {
        (Some(w), _) => grab_focus(cx, &w.win).await,
        _ => false,
    };
    if !activated {
        let entries = installed_apps();
        let Some(entry) = desktop::best_match(&entries, app) else {
            return ActionResult::failed(format!("could not open {app}: no installed app by that name"));
        };
        if let Err(m) = launch(entry) {
            return ActionResult::failed(format!("could not open {app}: {m}"));
        }
    }
    // Opening is slow and its effect is the whole point: wait until the front app is that app.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(60)).await;
        let now = a11y::scan_windows(cx.conn).await.unwrap_or_default();
        if let Some(front) = a11y::pick_window(&now, cx.shared.hint().as_ref())
            && front.app.to_lowercase().contains(&want)
        {
            break;
        }
    }
    let after = probe(cx, None).await;
    let effect = if before.app != after.app { Effect::AppOpened } else { effect_of(&before, &after) };
    ActionResult::ok(effect)
}

/// Scroll `target` (or the window, when `None`) by `dy` lines down and `dx` lines right, with the wheel.
pub async fn scroll(cx: &Ctx<'_>, snap: Option<&Snapshot>, target: Option<&ElementRef>, dx: i32, dy: i32) -> ActionResult {
    let point = match (snap, target) {
        (Some(s), Some(t)) => match live(cx, s, t).await {
            Ok((obj, _, e)) => Some(centre(cx, obj, e).await),
            Err(m) => return ActionResult::failed(m),
        },
        (Some(s), None) => s
            .items
            .values()
            .find(|(_, e)| e.role == "window")
            .map(|(_, e)| ((e.bounds.x + e.bounds.w / 2.0) as i32, (e.bounds.y + e.bounds.h / 2.0) as i32)),
        _ => None,
    };
    let Some((x, y)) = point else { return ActionResult::failed("nothing to scroll: read the screen first") };
    match on_x11(cx, move |x11| x11.scroll_at(x, y, dx, dy)).await {
        Ok(()) => ActionResult::ok(Effect::Local),
        Err(m) => ActionResult::failed(m),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn action_choice() {
        assert_eq!(pick_action(&names(&["expand or contract", "click"])), Some(1));
        assert_eq!(pick_action(&names(&["Press"])), Some(0));
        assert_eq!(pick_action(&names(&["foo", "bar"])), Some(0));
        assert_eq!(pick_action(&[]), None);
    }

    #[test]
    fn effects() {
        let base = Probe { app: "a".into(), title: "t".into(), windows: 1, ..Probe::default() };
        assert_eq!(effect_of(&base, &base), Effect::None);
        assert_eq!(effect_of(&base, &Probe { changes: 3, ..base.clone() }), Effect::Local);
        assert_eq!(effect_of(&base, &Probe { target_value: "x".into(), ..base.clone() }), Effect::Local);
        assert_eq!(effect_of(&base, &Probe { title: "u".into(), ..base.clone() }), Effect::ScreenChanged);
        assert_eq!(effect_of(&base, &Probe { windows: 2, ..base.clone() }), Effect::AppOpened);
        assert_eq!(effect_of(&base, &Probe { app: "b".into(), ..base.clone() }), Effect::AppOpened);
    }
}
