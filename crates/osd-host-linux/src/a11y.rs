//! Reading the desktop through AT-SPI2: which window is active, and its tree as a [`Capture`].
//!
//! Every property read is one D-Bus call, so a node's reads go out together and so do its children's.
//! Hidden subtrees are never entered.

use crate::model::{Capture, RawNode};
use atspi::proxy::accessible::AccessibleProxy;
use atspi::proxy::action::ActionProxy;
use atspi::proxy::component::ComponentProxy;
use atspi::proxy::editable_text::EditableTextProxy;
use atspi::proxy::text::TextProxy;
use atspi::proxy::value::ValueProxy;
use atspi::zbus::proxy::CacheProperties;
use atspi::{CoordType, Interface, InterfaceSet, ObjectRefOwned, RelationType, Role, State};
use futures_util::future::join_all;
use osd_protocol::Bounds;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub type Conn = atspi::zbus::Connection;

const MAX_NODES: usize = 4000;
const MAX_DEPTH: usize = 50;
const MAX_TEXT: i32 = 400;

pub type Res<T> = Result<T, String>;

pub fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

macro_rules! proxy {
    ($ty:ident, $conn:expr, $r:expr) => {{
        let name = $r.name().ok_or_else(|| "object has no bus name".to_owned())?.clone();
        $ty::builder($conn)
            .destination(name)
            .map_err(err)?
            .path($r.path().clone())
            .map_err(err)?
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .map_err(err)
    }};
}

pub async fn accessible(conn: &Conn, r: &ObjectRefOwned) -> Res<AccessibleProxy<'static>> {
    proxy!(AccessibleProxy, conn, r)
}
pub async fn component(conn: &Conn, r: &ObjectRefOwned) -> Res<ComponentProxy<'static>> {
    proxy!(ComponentProxy, conn, r)
}
pub async fn action(conn: &Conn, r: &ObjectRefOwned) -> Res<ActionProxy<'static>> {
    proxy!(ActionProxy, conn, r)
}
pub async fn text(conn: &Conn, r: &ObjectRefOwned) -> Res<TextProxy<'static>> {
    proxy!(TextProxy, conn, r)
}
pub async fn value(conn: &Conn, r: &ObjectRefOwned) -> Res<ValueProxy<'static>> {
    proxy!(ValueProxy, conn, r)
}
pub async fn editable(conn: &Conn, r: &ObjectRefOwned) -> Res<EditableTextProxy<'static>> {
    proxy!(EditableTextProxy, conn, r)
}

/// One top-level window of one application.
#[derive(Debug, Clone)]
pub struct WinInfo {
    pub app: String,
    pub win: ObjectRefOwned,
    pub title: String,
    pub active: bool,
    pub showing: bool,
    pub iconified: bool,
    pub area: i64,
}

fn is_toplevel_role(r: Role) -> bool {
    matches!(r, Role::Frame | Role::Window | Role::Dialog | Role::Alert | Role::FileChooser | Role::ColorChooser | Role::FontChooser)
}

async fn windows_of_app(conn: &Conn, app: ObjectRefOwned) -> Vec<WinInfo> {
    let Ok(app_acc) = accessible(conn, &app).await else { return Vec::new() };
    let (name, children) = tokio::join!(app_acc.name(), app_acc.get_children());
    let (Ok(name), Ok(children)) = (name, children) else { return Vec::new() };
    let wins = join_all(children.into_iter().filter(|c| !c.is_null()).map(|win| {
        let app_name = name.clone();
        async move {
            let acc = accessible(conn, &win).await.ok()?;
            let (title, role, state) = tokio::join!(acc.name(), acc.get_role(), acc.get_state());
            let (title, role, state) = (title.ok()?, role.ok()?, state.ok()?);
            if !is_toplevel_role(role) {
                return None;
            }
            let area = match component(conn, &win).await {
                Ok(c) => c.get_extents(CoordType::Screen).await.map(|(_, _, w, h)| w as i64 * h as i64).unwrap_or(0),
                Err(_) => 0,
            };
            Some(WinInfo {
                app: app_name,
                win,
                title,
                active: state.contains(State::Active),
                showing: state.contains(State::Showing) && !state.contains(State::Defunct),
                iconified: state.contains(State::Iconified),
                area,
            })
        }
    }))
    .await;
    wins.into_iter().flatten().collect()
}

/// Every top-level window of every application on the bus.
pub async fn scan_windows(conn: &Conn) -> Res<Vec<WinInfo>> {
    let registry = AccessibleProxy::builder(conn)
        .destination("org.a11y.atspi.Registry")
        .map_err(err)?
        .path("/org/a11y/atspi/accessible/root")
        .map_err(err)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(err)?;
    let apps = registry.get_children().await.map_err(err)?;
    let per_app = join_all(apps.into_iter().filter(|a| !a.is_null()).map(|a| windows_of_app(conn, a))).await;
    Ok(per_app.into_iter().flatten().collect())
}

/// The window the user is working in. Order: the one the toolkit marks active; then `hint` (the
/// last window a `window:activate` event named); then the largest showing window.
pub fn pick_window<'a>(wins: &'a [WinInfo], hint: Option<&ObjectRefOwned>) -> Option<&'a WinInfo> {
    let live = || wins.iter().filter(|w| w.showing && !w.iconified);
    live()
        .find(|w| w.active)
        .or_else(|| hint.and_then(|h| live().find(|w| w.win.path_as_str() == h.path_as_str() && w.win.name_as_str() == h.name_as_str())))
        .or_else(|| live().max_by_key(|w| w.area))
}

/// Names of applications with at least one showing window, in bus order, without repeats.
pub fn running_apps(wins: &[WinInfo]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in wins.iter().filter(|w| w.showing) {
        if !w.app.is_empty() && !out.contains(&w.app) {
            out.push(w.app.clone());
        }
    }
    out
}

/// Live objects of one scene read, indexed by `RawNode::handle`.
#[derive(Default)]
pub struct Handles {
    pub objects: Vec<(ObjectRefOwned, InterfaceSet)>,
}

struct Reader<'a> {
    conn: &'a Conn,
    objects: Mutex<Vec<(ObjectRefOwned, InterfaceSet)>>,
    count: AtomicUsize,
}

fn bounds_of((x, y, w, h): (i32, i32, i32, i32)) -> Option<Bounds> {
    (w > 0 && h > 0).then_some(Bounds { x: x as f32, y: y as f32, w: w as f32, h: h as f32 })
}

fn needs_text(role: Role) -> bool {
    matches!(
        role,
        Role::Entry
            | Role::PasswordText
            | Role::Text
            | Role::Label
            | Role::Static
            | Role::Heading
            | Role::Caption
            | Role::Paragraph
            | Role::SpinButton
            | Role::Terminal
            | Role::Autocomplete
            | Role::Link
    )
}

fn needs_label_relation(role: Role) -> bool {
    matches!(
        role,
        Role::Entry
            | Role::PasswordText
            | Role::Text
            | Role::SpinButton
            | Role::CheckBox
            | Role::RadioButton
            | Role::ComboBox
            | Role::Slider
            | Role::Autocomplete
    )
}

impl Reader<'_> {
    async fn text_value(&self, r: &ObjectRefOwned, role: Role) -> String {
        if role == Role::PasswordText {
            return String::new();
        }
        let Ok(t) = text(self.conn, r).await else { return String::new() };
        let n = t.character_count().await.unwrap_or(0).min(MAX_TEXT);
        if n <= 0 { String::new() } else { t.get_text(0, n).await.unwrap_or_default() }
    }

    async fn label_target(&self, acc: &AccessibleProxy<'static>) -> String {
        let Ok(rels) = acc.get_relation_set().await else { return String::new() };
        let Some((_, targets)) = rels.into_iter().find(|(k, _)| *k == RelationType::LabelledBy) else { return String::new() };
        for t in targets.into_iter().take(2) {
            let Ok(a) = accessible(self.conn, &t).await else { continue };
            let n = a.name().await.unwrap_or_default();
            if !n.trim().is_empty() {
                return n;
            }
            let v = self.text_value(&t, Role::Label).await;
            if !v.trim().is_empty() {
                return v;
            }
        }
        String::new()
    }

    fn read<'s>(
        &'s self,
        r: ObjectRefOwned,
        depth: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<RawNode>> + Send + 's>> {
        Box::pin(async move {
            if depth > MAX_DEPTH || self.count.fetch_add(1, Ordering::Relaxed) >= MAX_NODES {
                return None;
            }
            let acc = accessible(self.conn, &r).await.ok()?;
            let (name, role, state, ifaces, desc, ident) =
                tokio::join!(acc.name(), acc.get_role(), acc.get_state(), acc.get_interfaces(), acc.description(), acc.accessible_id());
            let (role, state, ifaces) = (role.ok()?, state.ok()?, ifaces.ok()?);
            let handle = {
                let mut o = self.objects.lock().unwrap();
                o.push((r.clone(), ifaces));
                o.len() - 1
            };
            let mut node = RawNode {
                role: role.name().to_owned(),
                name: name.unwrap_or_default(),
                description: desc.unwrap_or_default(),
                identifier: ident.unwrap_or_default(),
                disabled: !(state.contains(State::Enabled) || state.contains(State::Sensitive)),
                focused: state.contains(State::Focused),
                hidden: !state.contains(State::Showing) || state.contains(State::Defunct),
                editable: state.contains(State::Editable),
                checked: state.contains(State::Checked),
                handle,
                ..RawNode::default()
            };
            if node.hidden {
                return Some(node);
            }
            let want_text = needs_text(role) && ifaces.contains(Interface::Text);
            let want_value =
                matches!(role, Role::Slider | Role::SpinButton | Role::ScrollBar | Role::ProgressBar) && ifaces.contains(Interface::Value);
            let want_label = node.name.trim().is_empty() && needs_label_relation(role);
            let want_attrs = matches!(role, Role::Entry | Role::PasswordText | Role::Text | Role::Autocomplete);
            let (frame, actions, txt, val, labelled, attrs, children) = tokio::join!(
                async {
                    if !ifaces.contains(Interface::Component) {
                        return None;
                    }
                    component(self.conn, &r).await.ok()?.get_extents(CoordType::Screen).await.ok().and_then(bounds_of)
                },
                async {
                    if !ifaces.contains(Interface::Action) {
                        return Vec::new();
                    }
                    match action(self.conn, &r).await {
                        Ok(a) => a.get_actions().await.map(|v| v.into_iter().map(|x| x.name).collect()).unwrap_or_default(),
                        Err(_) => Vec::new(),
                    }
                },
                async { if want_text { self.text_value(&r, role).await } else { String::new() } },
                async {
                    if !want_value {
                        return None;
                    }
                    value(self.conn, &r).await.ok()?.current_value().await.ok()
                },
                async { if want_label { self.label_target(&acc).await } else { String::new() } },
                async { if want_attrs { acc.get_attributes().await.unwrap_or_default() } else { Default::default() } },
                async { acc.get_children().await.unwrap_or_default() },
            );
            node.frame = frame;
            node.actions = actions;
            node.value = match val {
                Some(v) if txt.is_empty() => format!("{v}"),
                _ => txt,
            };
            node.labelled_by = labelled;
            node.placeholder = attrs.get("placeholder-text").cloned().unwrap_or_default();
            // A named button's inner label only repeats its name: do not read it.
            let leaf = matches!(role, Role::Button | Role::ToggleButton | Role::CheckBox | Role::RadioButton)
                && !node.name.trim().is_empty()
                && !node.actions.is_empty();
            let children = if leaf { Vec::new() } else { children };
            let kids = join_all(children.into_iter().filter(|c| !c.is_null()).map(|c| self.read(c, depth + 1))).await;
            node.children = kids.into_iter().flatten().collect();
            Some(node)
        })
    }
}

/// Read one window into a [`Capture`] and the live objects its handles point at.
pub async fn read_window(conn: &Conn, win: &WinInfo, running_apps: Vec<String>) -> Res<(Capture, Handles)> {
    let reader = Reader { conn, objects: Mutex::new(Vec::new()), count: AtomicUsize::new(0) };
    let root = reader.read(win.win.clone(), 0).await.ok_or_else(|| format!("could not read window \"{}\"", win.title))?;
    let capture = Capture { app: win.app.clone(), window_title: win.title.clone(), running_apps, window: root.frame, root };
    Ok((capture, Handles { objects: reader.objects.into_inner().unwrap() }))
}
