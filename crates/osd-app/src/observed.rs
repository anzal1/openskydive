//! A host wrapper that tells an observer what the controller asked of it (notices, actions) and
//! passes everything else through. The overlay and the timeline both listen here, so no host
//! needs to know either exists.

use osd_protocol::{ActionResult, Command, Event, Host, HostError, Notice, Reflex, Scene};
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub enum Observed {
    /// The screen as it was when an outline was asked for, so a ring can be placed from it.
    Scene(Scene),
    Notice(Notice),
    ActStarted(Command),
    ActDone {
        command: Command,
        result: Result<ActionResult, String>,
    },
}

pub type Observer = Arc<dyn Fn(Observed) + Send + Sync>;

pub struct ObservedHost<H> {
    inner: H,
    observer: Observer,
}

impl<H> ObservedHost<H> {
    pub fn new(inner: H, observer: Observer) -> Self {
        Self { inner, observer }
    }
}

impl<H: Host> Host for ObservedHost<H> {
    async fn scene(&self) -> Result<Scene, HostError> {
        self.inner.scene().await
    }

    async fn act(&self, command: Command) -> Result<ActionResult, HostError> {
        (self.observer)(Observed::ActStarted(command.clone()));
        let result = self.inner.act(command.clone()).await;
        (self.observer)(Observed::ActDone { command, result: result.as_ref().map(Clone::clone).map_err(ToString::to_string) });
        result
    }

    fn events(&self) -> mpsc::Receiver<Event> {
        self.inner.events()
    }

    async fn reflexes(&self) -> Vec<Reflex> {
        self.inner.reflexes().await
    }

    async fn notice(&self, notice: Notice) {
        if matches!(notice, Notice::Intent { .. })
            && let Ok(scene) = self.inner.scene().await
        {
            (self.observer)(Observed::Scene(scene));
        }
        (self.observer)(Observed::Notice(notice.clone()));
        self.inner.notice(notice).await;
    }
}
