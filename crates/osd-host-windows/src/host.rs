//! [`WindowsHost`]: the [`Host`] implementation for Windows.

use crate::act;
use crate::events::{self, Shared};
use crate::model::{self, Built};
use crate::uia::Worker;
use osd_protocol::{ActionResult, Command, Effect, Event, Host, HostError, Scene};
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::mpsc;

struct Inner {
    shared: Arc<Shared>,
    worker: OnceLock<Worker>,
    start_lock: Mutex<()>,
    digest: Mutex<u64>,
    events_rx: Mutex<Option<mpsc::Receiver<Event>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

/// A host over the foreground Windows app, through UI Automation. Cloning shares state.
#[derive(Clone)]
pub struct WindowsHost {
    inner: Arc<Inner>,
}

impl Default for WindowsHost {
    fn default() -> Self {
        Self::new()
    }
}

/// Opt this process in to per-monitor DPI awareness.
///
/// Without it UI Automation reports rectangles in scaled units while `SendInput` expects real pixels,
/// and every click lands off target on a scaled display. Call it once at start-up, before any window
/// exists. A GUI toolkit that already set the awareness makes this a no-op.
pub fn make_process_dpi_aware() {
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
    // SAFETY: plain process-wide setting; failure (already set) is fine.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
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

impl WindowsHost {
    /// Creates the host. Starts nothing: the UIA thread starts on first use.
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(256);
        Self {
            inner: Arc::new(Inner {
                shared: Arc::new(Shared::new(tx)),
                worker: OnceLock::new(),
                start_lock: Mutex::new(()),
                digest: Mutex::new(0),
                events_rx: Mutex::new(Some(rx)),
            }),
        }
    }

    fn worker(&self) -> Result<&Worker, HostError> {
        if let Some(w) = self.inner.worker.get() {
            return Ok(w);
        }
        let _guard = self.inner.start_lock.lock().unwrap();
        if let Some(w) = self.inner.worker.get() {
            return Ok(w);
        }
        let w = Worker::spawn()?;
        Ok(self.inner.worker.get_or_init(|| w))
    }

    /// Scroll `target` (or the front window, when `None`) by `dy` lines down and `dx` lines right.
    pub async fn scroll(&self, target: Option<osd_protocol::ElementRef>, dx: i32, dy: i32) -> Result<ActionResult, HostError> {
        self.worker()?.run(move |u| act::scroll(u, target.as_ref(), dx, dy)).await
    }
}

impl Host for WindowsHost {
    async fn scene(&self) -> Result<Scene, HostError> {
        let me = self.clone();
        self.worker()?
            .run(move |uia| -> Result<Scene, HostError> {
                let capture = uia.read()?;
                let built = model::build(&capture);
                uia.remember(&built);
                let d = digest(&built);
                {
                    let mut last = me.inner.digest.lock().unwrap();
                    if *last != d {
                        *last = d;
                        me.inner.shared.revision.fetch_add(1, Ordering::SeqCst);
                    }
                }
                Ok(built.scene(me.inner.shared.revision.load(Ordering::SeqCst)))
            })
            .await?
    }

    async fn act(&self, command: Command) -> Result<ActionResult, HostError> {
        let me = self.clone();
        let mut result = self
            .worker()?
            .run(move |uia| match &command {
                Command::Click { target } => act::click(uia, target),
                Command::Type { target, text } => act::type_into(uia, target, text),
                Command::Key { combo } => act::key(uia, combo),
                Command::Open { app } => act::open(uia, app),
                Command::Scroll { target, dx, dy } => act::scroll(uia, target.as_ref(), *dx, *dy),
                Command::Done => ActionResult::ok(Effect::None),
            })
            .await?;
        if result.ok && result.effect != Effect::None {
            result.scene_revision = Some(me.inner.shared.revision.fetch_add(1, Ordering::SeqCst) + 1);
        } else if result.ok {
            result.scene_revision = Some(me.inner.shared.revision.load(Ordering::SeqCst));
        }
        Ok(result)
    }

    fn events(&self) -> mpsc::Receiver<Event> {
        let rx = self.inner.events_rx.lock().unwrap().take().expect("events() is called once");
        events::spawn(self.inner.shared.clone());
        rx
    }
}
