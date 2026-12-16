//! A scriptable host and helpers for tests and offline demos.

use osd_protocol::{ActionResult, Command, Effect, Event, Host, HostError, Notice, Reflex, Scene};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

struct Rule {
    when: Command,
    effect: Effect,
    next_scene: Option<Scene>,
}

struct Inner {
    scene: Mutex<Scene>,
    rules: Mutex<Vec<Rule>>,
    started: Mutex<Vec<Command>>,
    completed: Mutex<Vec<Command>>,
    notices: Mutex<Vec<Notice>>,
    reflexes: Mutex<Vec<Reflex>>,
    act_delay: Mutex<Duration>,
    events_rx: Mutex<Option<mpsc::Receiver<Event>>>,
    events_tx: mpsc::Sender<Event>,
}

/// A host over a scene held in memory. Cloning shares the same state, so a test keeps one handle
/// while the controller owns another.
#[derive(Clone)]
pub struct FakeHost {
    inner: Arc<Inner>,
}

impl FakeHost {
    pub fn new(scene: Scene) -> Self {
        let (events_tx, rx) = mpsc::channel(64);
        Self {
            inner: Arc::new(Inner {
                scene: Mutex::new(scene),
                rules: Mutex::default(),
                started: Mutex::default(),
                completed: Mutex::default(),
                notices: Mutex::default(),
                reflexes: Mutex::default(),
                act_delay: Mutex::new(Duration::ZERO),
                events_rx: Mutex::new(Some(rx)),
                events_tx,
            }),
        }
    }

    /// Time every action takes, like typing a long text.
    pub fn act_delay(self, d: Duration) -> Self {
        *self.inner.act_delay.lock().unwrap() = d;
        self
    }

    pub fn with_reflex(self, phrase: &str, command: Command) -> Self {
        self.inner.reflexes.lock().unwrap().push(Reflex { phrase: phrase.into(), command });
        self
    }

    /// When `when` completes, report `effect` and swap in `next_scene`.
    pub fn on_act(self, when: Command, effect: Effect, next_scene: Option<Scene>) -> Self {
        self.inner.rules.lock().unwrap().push(Rule { when, effect, next_scene });
        self
    }

    pub fn set_scene(&self, scene: Scene) {
        *self.inner.scene.lock().unwrap() = scene;
    }

    pub fn events_sender(&self) -> mpsc::Sender<Event> {
        self.inner.events_tx.clone()
    }

    /// Commands that began executing.
    pub fn started(&self) -> Vec<Command> {
        self.inner.started.lock().unwrap().clone()
    }

    /// Commands that ran to the end.
    pub fn completed(&self) -> Vec<Command> {
        self.inner.completed.lock().unwrap().clone()
    }

    pub fn notices(&self) -> Vec<Notice> {
        self.inner.notices.lock().unwrap().clone()
    }
}

impl Host for FakeHost {
    async fn scene(&self) -> Result<Scene, HostError> {
        Ok(self.inner.scene.lock().unwrap().clone())
    }

    async fn act(&self, command: Command) -> Result<ActionResult, HostError> {
        self.inner.started.lock().unwrap().push(command.clone());
        let delay = *self.inner.act_delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        self.inner.completed.lock().unwrap().push(command.clone());
        let rule = self.inner.rules.lock().unwrap().iter().find(|r| r.when == command).map(|r| (r.effect, r.next_scene.clone()));
        let effect = match rule {
            Some((effect, next)) => {
                if let Some(next) = next {
                    *self.inner.scene.lock().unwrap() = next;
                }
                effect
            }
            None => Effect::Local,
        };
        // A typed value lands in the field, so a later read sees it (and undo can check it).
        if let Command::Type { target, text } = &command
            && let Some(el) = self.inner.scene.lock().unwrap().elements.iter_mut().find(|e| &e.id == target)
        {
            el.value = Some(text.clone());
        }
        Ok(ActionResult::ok(effect))
    }

    fn events(&self) -> mpsc::Receiver<Event> {
        self.inner.events_rx.lock().unwrap().take().expect("events() is called once")
    }

    async fn reflexes(&self) -> Vec<Reflex> {
        self.inner.reflexes.lock().unwrap().clone()
    }

    async fn notice(&self, notice: Notice) {
        self.inner.notices.lock().unwrap().push(notice);
    }
}
