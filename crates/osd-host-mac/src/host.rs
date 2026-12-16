//! [`MacHost`]: the [`Host`] implementation for macOS.

use crate::act::{self, Snapshot};
use crate::ax::{self, Limits};
use crate::events::{self, Shared};
use crate::model::{self, Built};
use crate::{apps, perm};
use osd_protocol::{ActionResult, Command, ElementRef, Event, Host, HostError, Scene};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

struct Inner {
    shared: Arc<Shared>,
    snapshot: Mutex<Option<Arc<Snapshot>>>,
    digest: Mutex<u64>,
    events_rx: Mutex<Option<mpsc::Receiver<Event>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

/// A host over the frontmost macOS app, through Accessibility. Cloning shares state.
#[derive(Clone)]
pub struct MacHost {
    inner: Arc<Inner>,
}

impl Default for MacHost {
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

impl MacHost {
    /// Creates the host. Starts nothing and never shows a permission prompt.
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(256);
        Self {
            inner: Arc::new(Inner {
                shared: Arc::new(Shared::new(tx)),
                snapshot: Mutex::new(None),
                digest: Mutex::new(0),
                events_rx: Mutex::new(Some(rx)),
            }),
        }
    }

    /// What the process may do right now. Never prompts.
    pub fn permissions(&self) -> perm::Permissions {
        perm::check()
    }

    /// Read the frontmost app into a [`Scene`] and remember the live handles for `act`.
    pub fn read_scene_blocking(&self) -> Result<Scene, HostError> {
        if !perm::accessibility_trusted() {
            return Err(HostError::Failed("Accessibility permission is not granted to this process".into()));
        }
        let pid = apps::frontmost_pid().ok_or_else(|| HostError::Failed("no frontmost app".into()))?;
        let name = apps::app_name(pid);
        let (capture, els) = ax::capture_app(pid, &name, apps::running_apps(), Limits::default());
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
        *self.inner.snapshot.lock().unwrap() = Some(Arc::new(Snapshot { els, items }));
        Ok(built.scene(revision))
    }

    fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.inner.snapshot.lock().unwrap().clone()
    }

    /// Run one command to the end (blocking). `act` runs this on a worker thread.
    pub fn act_blocking(&self, command: Command) -> ActionResult {
        if !perm::accessibility_trusted() {
            return ActionResult::failed("Accessibility permission is not granted to this process");
        }
        let snap = self.snapshot();
        let need = || snap.as_deref().ok_or_else(|| ActionResult::failed("no scene yet: read the screen before acting"));
        let mut result = match &command {
            Command::Click { target } => match need() {
                Ok(s) => act::click(s, target),
                Err(e) => e,
            },
            Command::Type { target, text } => match need() {
                Ok(s) => act::type_into(s, target, text),
                Err(e) => e,
            },
            Command::Key { combo } => act::key(combo),
            Command::Open { app } => act::open(app),
            Command::Scroll { target, dx, dy } => act::scroll(snap.as_deref(), target.as_ref(), *dx, *dy),
            Command::Done => ActionResult::ok(osd_protocol::Effect::None),
        };
        if result.ok && result.effect != osd_protocol::Effect::None {
            result.scene_revision = Some(self.inner.shared.revision.fetch_add(1, Ordering::SeqCst) + 1);
        } else if result.ok {
            result.scene_revision = Some(self.inner.shared.revision.load(Ordering::SeqCst));
        }
        result
    }

    /// Scroll `target` (or the window, when `None`) by `dy` lines down and `dx` lines right.
    /// `Host::act` does the same for `Command::Scroll`; this is the direct async form.
    pub async fn scroll(&self, target: Option<ElementRef>, dx: i32, dy: i32) -> Result<ActionResult, HostError> {
        let me = self.clone();
        tokio::task::spawn_blocking(move || act::scroll(me.snapshot().as_deref(), target.as_ref(), dx, dy))
            .await
            .map_err(|e| HostError::Failed(e.to_string()))
    }
}

impl Host for MacHost {
    async fn scene(&self) -> Result<Scene, HostError> {
        let me = self.clone();
        tokio::task::spawn_blocking(move || me.read_scene_blocking()).await.map_err(|e| HostError::Failed(e.to_string()))?
    }

    async fn act(&self, command: Command) -> Result<ActionResult, HostError> {
        let me = self.clone();
        tokio::task::spawn_blocking(move || me.act_blocking(command)).await.map_err(|e| HostError::Failed(e.to_string()))
    }

    fn events(&self) -> mpsc::Receiver<Event> {
        let rx = self.inner.events_rx.lock().unwrap().take().expect("events() is called once");
        events::spawn(self.inner.shared.clone());
        rx
    }
}
