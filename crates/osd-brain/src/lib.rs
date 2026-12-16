//! Brains propose; they never act. A brain opens a [`Session`] once (system prompt and grammar
//! go in at that moment), then the controller sends one [`Turn`] per planning pass and reads the
//! reply as a stream of text deltas, one command per line.
//!
//! Adapters: [`OpenAiCompatible`] (any chat-completions endpoint), [`ClaudeCli`] (the official
//! `claude` CLI as one warm process), [`CodexAppServer`] (`codex app-server` over stdio JSON-RPC)
//! and [`FakeBrain`] for tests. [`audio`] sketches the shape of realtime audio brains.

pub mod audio;
mod claude_cli;
mod codex;
mod fake;
mod openai;

pub use claude_cli::{ClaudeCli, ClaudeCliConfig, ClaudeCliSession, CliEvent, WARM_UP_TURN, parse_cli_line};
pub use codex::{CodexAppServer, CodexConfig, CodexSession};
pub use fake::{FakeBrain, FakeSession, Reply};
pub use openai::{Auth, BrainConfig, OpenAiCompatible, OpenAiSession, SseItem, SseParser, Usage};

use std::future::Future;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

/// What an adapter can do. The controller reads this to decide how to build turns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Takes raw audio frames (see [`audio`]).
    pub audio_in: bool,
    /// Takes screenshots.
    pub image_in: bool,
    /// The session remembers earlier turns, so the controller sends scene diffs, not full scenes.
    pub persistent_session: bool,
    /// Tokens arrive as they are produced, so commands can fire before the reply ends.
    pub streaming: bool,
}

/// One planning pass. Today it is text only; images and audio join here later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub text: String,
}

impl Turn {
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BrainError {
    #[error("brain config: {0}")]
    Config(String),
    #[error("brain HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("brain transport: {0}")]
    Transport(String),
    #[error("brain auth: {0}")]
    Auth(String),
    #[error("brain process: {0}")]
    Process(String),
    #[error("brain reported an error: {0}")]
    Backend(String),
}

/// A live reply. Dropping it cancels the turn: HTTP requests are aborted, persistent sessions are
/// told to interrupt. That is how a stale generation stops costing tokens.
pub struct DeltaStream {
    rx: mpsc::Receiver<Result<String, BrainError>>,
    abort: Option<AbortHandle>,
}

impl DeltaStream {
    /// Run `producer` in the background; whatever it sends becomes the stream. The task is
    /// aborted when the stream is dropped.
    pub fn spawn<F, Fut>(producer: F) -> Self
    where
        F: FnOnce(mpsc::Sender<Result<String, BrainError>>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (tx, rx) = mpsc::channel(64);
        let task = tokio::spawn(producer(tx));
        Self { rx, abort: Some(task.abort_handle()) }
    }

    /// A stream fed by a long-lived task that watches for the receiver closing.
    pub fn from_channel(rx: mpsc::Receiver<Result<String, BrainError>>) -> Self {
        Self { rx, abort: None }
    }

    /// Next text delta, `None` when the reply is complete.
    pub async fn next(&mut self) -> Option<Result<String, BrainError>> {
        self.rx.recv().await
    }

    /// Read the whole reply. For tests and one-shot tools.
    pub async fn collect(mut self) -> Result<String, BrainError> {
        let mut out = String::new();
        while let Some(d) = self.next().await {
            out.push_str(&d?);
        }
        Ok(out)
    }
}

impl Drop for DeltaStream {
    fn drop(&mut self) {
        if let Some(a) = &self.abort {
            a.abort();
        }
    }
}

pub trait Brain: Send + Sync + 'static {
    type Session: Session;

    fn name(&self) -> String;
    fn capabilities(&self) -> Capabilities;

    /// Open a session once, at startup. `system` is the fixed system prompt plus grammar.
    fn open(&self, system: &str) -> impl Future<Output = Result<Self::Session, BrainError>> + Send;
}

pub trait Session: Send + 'static {
    /// Send one turn. Returns as soon as the request is under way; text arrives on the stream.
    /// Sessions that cannot run two turns at once queue this one behind a cancelled turn's cleanup.
    fn send(&mut self, turn: Turn) -> impl Future<Output = Result<DeltaStream, BrainError>> + Send;

    /// Pay start-up cost now (process spawn, TLS, prompt cache) so the first real turn is warm.
    fn warm_up(&mut self) -> impl Future<Output = Result<(), BrainError>> + Send {
        async { Ok(()) }
    }
}
