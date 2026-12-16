//! [`LinuxHost`]: the [`Host`] implementation for Linux desktops.

use crate::a11y::{self, Conn, Handles, WinInfo};
use crate::act::{self, Ctx, Snapshot};
use crate::events::{self, Shared};
use crate::model::{self, Built, Capture};
use crate::session::{self, Session};
use crate::x11::X11;
use atspi::connection::AccessibilityConnection;
use osd_protocol::{ActionResult, Command, ElementRef, Event, Host, HostError, Scene};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::{OnceCell, mpsc};

struct Inner {
    shared: Arc<Shared>,
    session: Session,
    conn: OnceCell<AccessibilityConnection>,
    x11: OnceLock<Option<Arc<X11>>>,
    snapshot: Mutex<Option<Arc<Snapshot>>>,
    digest: Mutex<u64>,
    events_rx: Mutex<Option<mpsc::Receiver<Event>>>,
    listening: std::sync::atomic::AtomicBool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

/// A host over the focused window of a Linux desktop, through AT-SPI2. Cloning shares state.
#[derive(Clone)]
pub struct LinuxHost {
    inner: Arc<Inner>,
}

impl Default for LinuxHost {
    fn default() -> Self {
        Self::new()
    }
}

fn digest(built: &Built) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for k in &built.kept {
        k.element.id.hash(&mut h);
        k.element.name.hash(&mut h);
        k.element.value.hash(&mut h);
        k.element.flags.focused.hash(&mut h);
        k.element.flags.disabled.hash(&mut h);
        (k.element.bounds.x as i32, k.element.bounds.y as i32, k.element.bounds.w as i32, k.element.bounds.h as i32).hash(&mut h);
    }
    h.finish()
}

fn failed<E: std::fmt::Display>(e: E) -> HostError {
    HostError::Failed(e.to_string())
}

impl LinuxHost {
    /// Creates the host. Starts nothing; connects to the accessibility bus on first use.
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(256);
        Self {
            inner: Arc::new(Inner {
                shared: Arc::new(Shared::new(tx)),
                session: session::session(),
                conn: OnceCell::new(),
                x11: OnceLock::new(),
                snapshot: Mutex::new(None),
                digest: Mutex::new(0),
                events_rx: Mutex::new(Some(rx)),
                listening: std::sync::atomic::AtomicBool::new(false),
            }),
        }
    }

    /// Which display server this session runs, and so which synthetic input paths exist.
    pub fn session(&self) -> Session {
        self.inner.session
    }

    async fn bus(&self) -> Result<&AccessibilityConnection, HostError> {
        let conn = self.inner.conn.get_or_try_init(events::connect).await.map_err(|e| {
            HostError::Failed(format!(
                "cannot reach the accessibility bus: {e}. Is a session bus running with at-spi2-core, and accessibility enabled?"
            ))
        })?;
        // Events feed the revision counter and the effect probe, so listen from the first read.
        if !self.inner.listening.swap(true, Ordering::SeqCst) {
            tokio::spawn(events::listen(conn.clone(), self.inner.shared.clone()));
        }
        Ok(conn)
    }

    fn x11(&self) -> Option<&Arc<X11>> {
        if self.inner.session != Session::X11 {
            return None;
        }
        self.inner
            .x11
            .get_or_init(|| match X11::connect() {
                Ok(x) => Some(Arc::new(x)),
                Err(e) => {
                    eprintln!("osd-host-linux: no synthetic input: {e}");
                    None
                }
            })
            .as_ref()
    }

    fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.inner.snapshot.lock().unwrap().clone()
    }

    async fn ctx(&self) -> Result<(Conn, Option<Arc<X11>>), HostError> {
        let conn = self.bus().await?.connection().clone();
        let x = self.x11().cloned();
        Ok((conn, x))
    }

    async fn read_raw(&self) -> Result<(Capture, Handles, Vec<WinInfo>), HostError> {
        let conn = self.bus().await?.connection().clone();
        let wins = a11y::scan_windows(&conn).await.map_err(failed)?;
        let hint = self.inner.shared.hint();
        let win = a11y::pick_window(&wins, hint.as_ref())
            .ok_or_else(|| HostError::Failed("no focused window found through AT-SPI".into()))?
            .clone();
        let running = a11y::running_apps(&wins);
        let (capture, handles) = a11y::read_window(&conn, &win, running).await.map_err(failed)?;
        Ok((capture, handles, wins))
    }

    /// The raw accessibility tree of the focused window, before pruning. Useful to record fixtures.
    pub async fn capture(&self) -> Result<Capture, HostError> {
        self.read_raw().await.map(|(c, _, _)| c)
    }

    /// Turn the session's accessibility switch on (`org.a11y.Status.IsEnabled`), as Orca does. Many
    /// desktops ship with it off, and toolkits then never publish their trees.
    pub async fn enable_session_accessibility() -> Result<(), HostError> {
        atspi::connection::set_session_accessibility(true).await.map_err(failed)
    }

    /// Read the focused window into a [`Scene`] and remember the live handles for `act`.
    pub async fn read_scene(&self) -> Result<Scene, HostError> {
        let (capture, handles, wins) = self.read_raw().await?;
        let built = model::build(&capture);

        let d = digest(&built);
        {
            let mut last = self.inner.digest.lock().unwrap();
            if *last != d {
                *last = d;
                self.inner.shared.revision.fetch_add(1, Ordering::SeqCst);
            }
        }
        let revision = self.inner.shared.revision.load(Ordering::SeqCst);
        let items: HashMap<ElementRef, (usize, osd_protocol::Element)> =
            built.kept.iter().map(|k| (k.element.id.clone(), (k.handle, k.element.clone()))).collect();
        let mut app_windows = HashMap::new();
        for w in wins.iter().filter(|w| w.showing) {
            app_windows.entry(w.app.clone()).or_insert_with(|| w.win.clone());
        }
        *self.inner.snapshot.lock().unwrap() = Some(Arc::new(Snapshot { handles, items, app_windows }));
        Ok(built.scene(revision))
    }

    async fn run(&self, command: Command) -> Result<ActionResult, HostError> {
        let (conn, x11) = self.ctx().await?;
        let cx = Ctx { conn: &conn, x11: x11.as_ref(), session: self.inner.session, shared: &self.inner.shared };
        let snap = self.snapshot();
        let need = || snap.as_deref().ok_or_else(|| ActionResult::failed("no scene yet: read the screen before acting"));
        let mut result = match &command {
            Command::Click { target } => match need() {
                Ok(s) => act::click(&cx, s, target).await,
                Err(e) => e,
            },
            Command::Type { target, text } => match need() {
                Ok(s) => act::type_into(&cx, s, target, text).await,
                Err(e) => e,
            },
            Command::Key { combo } => act::key(&cx, combo).await,
            Command::Open { app } => act::open(&cx, snap.as_deref(), app).await,
            Command::Scroll { target, dx, dy } => act::scroll(&cx, snap.as_deref(), target.as_ref(), *dx, *dy).await,
            Command::Done => ActionResult::ok(osd_protocol::Effect::None),
            #[allow(unreachable_patterns)]
            _ => ActionResult::failed("this command is not supported by the Linux host yet"),
        };
        if result.ok && result.effect != osd_protocol::Effect::None {
            result.scene_revision = Some(self.inner.shared.revision.fetch_add(1, Ordering::SeqCst) + 1);
        } else if result.ok {
            result.scene_revision = Some(self.inner.shared.revision.load(Ordering::SeqCst));
        }
        Ok(result)
    }
}

impl Host for LinuxHost {
    async fn scene(&self) -> Result<Scene, HostError> {
        self.read_scene().await
    }

    async fn act(&self, command: Command) -> Result<ActionResult, HostError> {
        self.run(command).await
    }

    fn events(&self) -> mpsc::Receiver<Event> {
        let rx = self.inner.events_rx.lock().unwrap().take().expect("events() is called once");
        events::spawn_takeover(self.inner.shared.clone(), self.inner.session);
        rx
    }
}
