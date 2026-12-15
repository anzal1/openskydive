use crate::{ActionResult, Command, Event, Notice, Reflex, Scene};
use std::future::Future;
use tokio::sync::mpsc;

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("host timed out")]
    Timeout,
    #[error("host connection closed")]
    Closed,
    #[error("host error: {0}")]
    Failed(String),
}

/// A desktop the controller can see and act on.
///
/// Implement with plain `async fn`s. Hosts in other languages speak the same thing over the
/// line-delimited JSON in [`crate::wire`].
pub trait Host: Send + Sync + 'static {
    /// The current screen. Should be cheap (tens of milliseconds).
    fn scene(&self) -> impl Future<Output = Result<Scene, HostError>> + Send;

    /// Perform one command and report what happened.
    fn act(&self, command: Command) -> impl Future<Output = Result<ActionResult, HostError>> + Send;

    /// The event stream. Called once by whoever runs the controller.
    fn events(&self) -> mpsc::Receiver<Event>;

    /// Phrases the host wants handled locally with no model, such as "send it" on a draft.
    fn reflexes(&self) -> impl Future<Output = Vec<Reflex>> + Send {
        async { Vec::new() }
    }

    /// Feedback hooks (outline, countdown). Default: ignore.
    fn notice(&self, _notice: Notice) -> impl Future<Output = ()> + Send {
        async {}
    }
}
