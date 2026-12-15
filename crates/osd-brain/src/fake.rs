use crate::{Brain, BrainError, Capabilities, DeltaStream, Session, Turn};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A scripted reply: lines, each preceded by a delay. Deltas split mid-line on purpose, so the
/// controller's line parser is exercised the way a real stream would.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    steps: Vec<(Duration, String)>,
}

impl Reply {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn line(mut self, delay_ms: u64, text: &str) -> Self {
        self.steps.push((Duration::from_millis(delay_ms), text.to_owned()));
        self
    }
}

#[derive(Default)]
struct Shared {
    replies: Vec<Reply>,
    turns: Mutex<Vec<String>>,
    next: AtomicUsize,
    persistent: bool,
}

/// Replays scripted replies (the nth turn gets the nth reply, then `done`) and records every turn.
#[derive(Clone, Default)]
pub struct FakeBrain {
    shared: Arc<Shared>,
}

impl FakeBrain {
    pub fn new(replies: Vec<Reply>) -> Self {
        Self { shared: Arc::new(Shared { replies, ..Shared::default() }) }
    }

    /// Pretend to keep history, so the controller sends scene diffs.
    pub fn persistent(replies: Vec<Reply>) -> Self {
        Self { shared: Arc::new(Shared { replies, persistent: true, ..Shared::default() }) }
    }

    /// Text of every turn received so far, in order.
    pub fn turns(&self) -> Vec<String> {
        self.shared.turns.lock().unwrap().clone()
    }
}

pub struct FakeSession {
    shared: Arc<Shared>,
}

impl Brain for FakeBrain {
    type Session = FakeSession;

    fn name(&self) -> String {
        "fake".into()
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { persistent_session: self.shared.persistent, streaming: true, ..Capabilities::default() }
    }

    async fn open(&self, _system: &str) -> Result<FakeSession, BrainError> {
        Ok(FakeSession { shared: self.shared.clone() })
    }
}

impl Session for FakeSession {
    async fn send(&mut self, turn: Turn) -> Result<DeltaStream, BrainError> {
        self.shared.turns.lock().unwrap().push(turn.text);
        let i = self.shared.next.fetch_add(1, Ordering::SeqCst);
        let reply = self.shared.replies.get(i).cloned().unwrap_or_else(|| Reply::new().line(0, "done"));
        Ok(DeltaStream::spawn(|tx| async move {
            for (delay, text) in reply.steps {
                tokio::time::sleep(delay).await;
                let mid = text.char_indices().nth(text.chars().count() / 2).map_or(0, |(i, _)| i);
                for piece in [&text[..mid], &text[mid..], "\n"] {
                    if tx.send(Ok(piece.to_owned())).await.is_err() {
                        return;
                    }
                }
            }
        }))
    }
}
