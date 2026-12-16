//! The event stream: focus, window and object changes from AT-SPI, and user takeover from
//! XInput2 raw events when the session is X11.

use crate::a11y;
use crate::session::Session;
use crate::x11;
use atspi::ObjectRefOwned;
use atspi::connection::AccessibilityConnection;
use atspi::events::{Event as AtspiEvent, FocusEvents, ObjectEvents, WindowEvents};
use futures_lite::StreamExt;
use osd_protocol::Event;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;

/// State shared between the host, the AT-SPI listener and the input thread.
pub struct Shared {
    /// Grows when the scene's content changed, as far as events show.
    pub revision: AtomicU64,
    /// Every AT-SPI event seen, for the cheap "did anything happen" probe.
    pub changes: AtomicU64,
    pub stop: Arc<AtomicBool>,
    pub tx: mpsc::Sender<Event>,
    pub started: Instant,
    /// The last window a `window:activate` event named, for sessions where no window reports `active`.
    pub active_hint: Mutex<Option<ObjectRefOwned>>,
    last_scene_event: Mutex<Instant>,
}

impl Shared {
    pub fn new(tx: mpsc::Sender<Event>) -> Self {
        Self {
            revision: AtomicU64::new(1),
            changes: AtomicU64::new(0),
            stop: Arc::new(AtomicBool::new(false)),
            tx,
            started: Instant::now(),
            active_hint: Mutex::new(None),
            last_scene_event: Mutex::new(Instant::now()),
        }
    }

    /// Note that the screen changed. Bursts closer than 25 ms collapse into one event.
    pub fn scene_changed(&self) {
        let rev = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        let mut last = self.last_scene_event.lock().unwrap();
        if last.elapsed().as_millis() >= 25 {
            *last = Instant::now();
            let _ = self.tx.try_send(Event::SceneChanged { revision: rev });
        }
    }

    pub fn hint(&self) -> Option<ObjectRefOwned> {
        self.active_hint.lock().unwrap().clone()
    }
}

/// Listen to AT-SPI on `conn` until `shared.stop` is set.
pub async fn listen(conn: AccessibilityConnection, shared: Arc<Shared>) {
    for r in [
        conn.register_event::<ObjectEvents>().await,
        conn.register_event::<WindowEvents>().await,
        conn.register_event::<FocusEvents>().await,
    ] {
        if let Err(e) = r {
            eprintln!("osd-host-linux: could not register for AT-SPI events: {e}");
        }
    }
    let stream = conn.event_stream();
    futures_lite::pin!(stream);
    while !shared.stop.load(Ordering::Relaxed) {
        let Ok(Some(next)) = tokio::time::timeout(std::time::Duration::from_millis(250), stream.next()).await else { continue };
        let Ok(ev) = next else { continue };
        shared.changes.fetch_add(1, Ordering::Relaxed);
        if let AtspiEvent::Window(WindowEvents::Activate(a)) = &ev {
            *shared.active_hint.lock().unwrap() = Some(a.item.clone());
        }
        shared.scene_changed();
    }
}

/// Start takeover detection. On X11 it watches raw input on its own thread. On Wayland there is no
/// way to see other clients' input without root, so it reports that once and does nothing.
pub fn spawn_takeover(shared: Arc<Shared>, session: Session) {
    match session {
        Session::X11 => {
            let _ = std::thread::Builder::new().name("osd-host-linux-input".into()).spawn(move || {
                if let Err(e) = x11::watch_user_input(shared.tx.clone(), shared.stop.clone(), shared.started) {
                    eprintln!("osd-host-linux: user takeover is not detected: {e}");
                }
            });
        }
        Session::Wayland => eprintln!(
            "osd-host-linux: user takeover is not detected on Wayland: a client cannot see other clients' input without root. \
             The agent still stops when the controller cancels."
        ),
        Session::Unknown => eprintln!("osd-host-linux: no display found: user takeover is not detected"),
    }
}

pub async fn connect() -> Result<AccessibilityConnection, String> {
    AccessibilityConnection::new().await.map_err(a11y::err)
}
