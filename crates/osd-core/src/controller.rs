use crate::policy::{DefaultPolicy, Mode, Policy, Request, Verdict};
use crate::prompt::{TurnInput, build_turn, system_prompt};
use osd_brain::{Brain, BrainError, Session, Turn};
use osd_protocol::grammar::{Line, LineBuffer, ParseError, parse_line};
use osd_protocol::{Command, Effect, Element, Event, Gen, Host, HostError, Notice, Reflex, Risk, Scene};
use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{Mutex, broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};

#[derive(Debug, Clone)]
pub struct Config {
    /// Speculate only after the transcript has been quiet this long.
    pub spec_debounce: Duration,
    /// ...and has at least this many words.
    pub spec_min_words: usize,
    /// Countdown for risky actions. The user can say "no" or touch the mouse until it ends.
    pub stage_countdown: Duration,
    /// Brain passes per utterance (each replan after an app opens is one more).
    pub max_passes: usize,
    /// How long a target may take to appear before the action is dropped as stale.
    pub target_wait: Duration,
    pub target_poll: Duration,
    /// How long the target outline shows before the action fires.
    pub intent_dwell: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            spec_debounce: Duration::from_millis(250),
            spec_min_words: 3,
            stage_countdown: Duration::from_millis(2000),
            max_passes: 3,
            target_wait: Duration::from_millis(300),
            target_poll: Duration::from_millis(30),
            intent_dwell: Duration::from_millis(120),
        }
    }
}

/// The clocks that matter, measured from the last word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub last_word_to_first_token: Option<Duration>,
    pub last_word_to_first_action: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReportKind {
    Planning {
        mode: Mode,
        pass: usize,
    },
    Think(String),
    Fired {
        command: Command,
        effect: Effect,
    },
    Skipped {
        command: Command,
        why: String,
    },
    Held {
        command: Command,
        reason: String,
    },
    Staged {
        summary: String,
        risk: Risk,
    },
    /// The user skipped the countdown: the staged action goes ahead now.
    Confirmed,
    Unstaged,
    /// The brain said the whole request takes `total` actions.
    Plan {
        total: u32,
    },
    /// An action was put back the way it was.
    Undone {
        command: Command,
    },
    /// Undo declined, with the reason. Nothing was changed.
    UndoRefused {
        why: String,
    },
    /// Real input arrived; the agent stopped after `elapsed`.
    Takeover {
        elapsed: Duration,
    },
    /// The user said stop, cancel or no.
    Stopped,
    Reflex {
        phrase: String,
        elapsed: Duration,
    },
    Replan,
    BadLine(String),
    BrainError(String),
    HostError(String),
    Timing(Timing),
}

/// What the controller did, for logs, overlays and tests.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub generation: Gen,
    pub kind: ReportKind,
}

/// What the journal remembers about one action that changed something: enough to put it back, and
/// to check that nothing else touched it since.
#[derive(Debug, Clone)]
struct Journal {
    command: Command,
    /// The target before the action (identity and old value), for actions on a field.
    before: Option<Element>,
    /// The field's value as read back after the action. Undo only goes ahead if it still holds.
    after_value: Option<String>,
}

const JOURNAL_MAX: usize = 64;

struct State {
    generation: Gen,
    paused: bool,
    utterance: Option<u64>,
    partial: String,
    history: Vec<Command>,
    /// The scene the brain was last shown (for diffs).
    baseline: Option<Scene>,
    /// The scene the current plan was made against (for identity checks).
    seen: Option<Scene>,
    plan: Option<JoinHandle<()>>,
    staged: bool,
    /// Wakes the countdown early. Only present while an action is staged.
    confirm: Option<oneshot::Sender<()>>,
    journal: Vec<Journal>,
    reflexed: Option<String>,
    last_word: Option<Instant>,
    reflexes: Vec<Reflex>,
}

struct Inner<H: Host, B: Brain> {
    host: H,
    session: Mutex<B::Session>,
    persistent: bool,
    policy: Box<dyn Policy>,
    cfg: Config,
    state: StdMutex<State>,
    reports: broadcast::Sender<Report>,
}

pub struct Controller<H: Host, B: Brain> {
    inner: Arc<Inner<H, B>>,
}

impl<H: Host, B: Brain> Clone for Controller<H, B> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone() }
    }
}

enum Skip {
    Gen,
    Stale,
    Changed,
    Focus,
    Host(String),
}

enum Fired {
    Acted(Effect),
    Skipped,
    /// Policy said no. An evaluation error stops the whole pass.
    Held {
        error: bool,
    },
    /// The host timed out: the outcome is unknown, so look at the screen before doing more.
    Unknown,
    Aborted,
}

enum Flow {
    Next,
    Done,
    Replan,
    Stop,
}

#[derive(Default)]
struct Clocks {
    first_token: Option<Instant>,
    first_action: Option<Instant>,
}

impl<H: Host, B: Brain> Controller<H, B> {
    /// Open the brain session once, warm it, and load the host's reflexes.
    pub async fn start(host: H, brain: &B, cfg: Config) -> Result<Self, BrainError> {
        Self::start_with_policy(host, brain, cfg, Box::new(DefaultPolicy)).await
    }

    pub async fn start_with_policy(host: H, brain: &B, cfg: Config, policy: Box<dyn Policy>) -> Result<Self, BrainError> {
        let mut session = brain.open(&system_prompt()).await?;
        session.warm_up().await?;
        let reflexes = host.reflexes().await;
        let (reports, _) = broadcast::channel(256);
        let state = State {
            generation: Gen(0),
            paused: false,
            utterance: None,
            partial: String::new(),
            history: Vec::new(),
            baseline: None,
            seen: None,
            plan: None,
            staged: false,
            confirm: None,
            journal: Vec::new(),
            reflexed: None,
            last_word: None,
            reflexes,
        };
        let inner = Inner {
            host,
            session: Mutex::new(session),
            persistent: brain.capabilities().persistent_session,
            policy,
            cfg,
            state: StdMutex::new(state),
            reports,
        };
        Ok(Self { inner: Arc::new(inner) })
    }

    pub fn host(&self) -> &H {
        &self.inner.host
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Report> {
        self.inner.reports.subscribe()
    }

    pub fn generation(&self) -> Gen {
        self.inner.state.lock().unwrap().generation
    }

    pub fn is_paused(&self) -> bool {
        self.inner.state.lock().unwrap().paused
    }

    /// Skip the countdown: the staged action goes ahead now, after the same last pre-fire check.
    /// Returns whether anything was staged.
    pub fn confirm(&self) -> bool {
        let tx = self.inner.state.lock().unwrap().confirm.take();
        tx.is_some_and(|tx| tx.send(()).is_ok())
    }

    /// How many actions can still be undone.
    pub fn undoable(&self) -> usize {
        self.inner.state.lock().unwrap().journal.len()
    }

    /// Put the most recent action back, only if the state it left is still exactly there. Stops
    /// whatever the agent is doing first. Reports [`ReportKind::Undone`] or
    /// [`ReportKind::UndoRefused`]; returns whether anything was restored.
    pub async fn undo(&self) -> bool {
        self.inner.undo().await
    }

    /// Process host events until the host closes its stream.
    pub async fn run(&self) {
        let mut events = self.inner.host.events();
        while let Some(ev) = events.recv().await {
            self.handle(ev).await;
        }
        self.settle().await;
    }

    /// Wait for the current plan (if any) to finish or be cancelled.
    pub async fn settle(&self) {
        loop {
            let plan = self.inner.state.lock().unwrap().plan.take();
            match plan {
                Some(h) => drop(h.await),
                None => break,
            }
        }
    }

    pub async fn handle(&self, event: Event) {
        let me = &self.inner;
        match event {
            Event::UserInput { .. } => me.takeover().await,
            Event::SpeechPartial { utterance, text } => me.on_partial(utterance, text).await,
            Event::SpeechFinal { utterance, text } => me.on_final(utterance, text).await,
            Event::SceneChanged { .. } => {}
        }
    }
}

fn normalize(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>().join(" ")
}

/// "Stop" always works. Only the whole utterance counts, so "Sam, no, Priya" is a correction.
fn is_stop(text: &str) -> bool {
    matches!(normalize(text).as_str(), "stop" | "cancel" | "no" | "wait" | "hold on")
}

impl<H: Host, B: Brain> Inner<H, B> {
    fn report(&self, generation: Gen, kind: ReportKind) {
        let _ = self.reports.send(Report { generation, kind });
    }

    fn live(&self, generation: Gen) -> bool {
        let s = self.state.lock().unwrap();
        s.generation == generation && !s.paused
    }

    /// Start a new generation: whatever was planned or queued under the old one is dropped.
    async fn bump(&self) -> Gen {
        let (generation, plan, staged) = {
            let mut s = self.state.lock().unwrap();
            s.generation = s.generation.next();
            s.confirm = None;
            (s.generation, s.plan.take(), std::mem::take(&mut s.staged))
        };
        if let Some(h) = plan {
            h.abort(); // drops the brain stream and any in-flight host call
        }
        if staged {
            self.host.notice(Notice::Unstaged { generation }).await;
            self.report(generation, ReportKind::Unstaged);
        }
        generation
    }

    fn new_utterance(&self, id: u64) {
        let mut s = self.state.lock().unwrap();
        s.paused = false;
        if s.utterance != Some(id) {
            s.utterance = Some(id);
            s.partial.clear();
            s.history.clear();
            s.reflexed = None;
        }
    }

    /// Real input wins, at once.
    async fn takeover(&self) {
        let t = Instant::now();
        let already = std::mem::replace(&mut self.state.lock().unwrap().paused, true);
        if already {
            return;
        }
        let generation = self.bump().await;
        self.host.notice(Notice::Paused { generation }).await;
        self.report(generation, ReportKind::Takeover { elapsed: t.elapsed() });
    }

    async fn on_partial(self: &Arc<Self>, utterance: u64, text: String) {
        self.new_utterance(utterance);
        let reflex = {
            let mut s = self.state.lock().unwrap();
            if s.partial == text {
                return;
            }
            s.partial.clone_from(&text);
            s.last_word = Some(Instant::now());
            let norm = normalize(&text);
            s.reflexes.iter().find(|r| normalize(&r.phrase) == norm).cloned().filter(|_| s.reflexed.is_none())
        };
        if is_stop(&text) {
            let generation = self.bump().await;
            self.report(generation, ReportKind::Stopped);
            return;
        }
        let generation = self.bump().await;
        if let Some(r) = reflex {
            self.state.lock().unwrap().reflexed = Some(normalize(&r.phrase));
            let me = self.clone();
            self.spawn(generation, async move { me.reflex(generation, r).await });
        } else if text.split_whitespace().count() >= self.cfg.spec_min_words {
            let me = self.clone();
            self.spawn(generation, async move {
                sleep(me.cfg.spec_debounce).await;
                me.plan(generation, text, Mode::Speculative).await;
            });
        }
    }

    async fn on_final(self: &Arc<Self>, utterance: u64, text: String) {
        self.new_utterance(utterance);
        let handled_by_reflex = {
            let mut s = self.state.lock().unwrap();
            s.partial.clone_from(&text);
            s.last_word = Some(Instant::now());
            s.reflexed.as_deref() == Some(normalize(&text).as_str())
        };
        let generation = self.bump().await;
        if is_stop(&text) {
            self.report(generation, ReportKind::Stopped);
        } else if !handled_by_reflex {
            let me = self.clone();
            self.spawn(generation, async move { me.plan(generation, text, Mode::Final).await });
        }
    }

    fn spawn(&self, generation: Gen, task: impl Future<Output = ()> + Send + 'static) {
        let handle = tokio::spawn(task);
        let mut s = self.state.lock().unwrap();
        if s.generation == generation {
            s.plan = Some(handle);
        } else {
            handle.abort();
        }
    }

    async fn reflex(&self, generation: Gen, reflex: Reflex) {
        let t = Instant::now();
        if matches!(self.fire(generation, Mode::Reflex, reflex.command.clone(), &mut Clocks::default()).await, Fired::Acted(_)) {
            self.report(generation, ReportKind::Reflex { phrase: reflex.phrase, elapsed: t.elapsed() });
        }
    }

    /// One utterance's brain passes. Actions fire as each reply line closes.
    async fn plan(&self, generation: Gen, utterance: String, mode: Mode) {
        let mut clocks = Clocks::default();
        for pass in 0..self.cfg.max_passes {
            if !self.live(generation) {
                return;
            }
            let scene = match self.host.scene().await {
                Ok(s) => s,
                Err(e) => return self.report(generation, ReportKind::HostError(e.to_string())),
            };
            let text = {
                let mut s = self.state.lock().unwrap();
                let baseline = if self.persistent { s.baseline.clone() } else { None };
                let text =
                    build_turn(&TurnInput { scene: &scene, baseline: baseline.as_ref(), mode, utterance: &utterance, history: &s.history });
                s.baseline = Some(scene.clone());
                s.seen = Some(scene);
                text
            };
            self.report(generation, ReportKind::Planning { mode, pass });
            let sent = self.session.lock().await.send(Turn::text(text)).await;
            let mut stream = match sent {
                Ok(s) => s,
                Err(e) => return self.brain_failed(generation, &e),
            };
            let mut lines = LineBuffer::default();
            let mut replan = false;
            'reply: loop {
                let chunk = match stream.next().await {
                    Some(Ok(c)) => c,
                    Some(Err(e)) => return self.brain_failed(generation, &e),
                    None => break,
                };
                clocks.first_token.get_or_insert_with(Instant::now);
                for line in lines.push(&chunk) {
                    match self.line(generation, mode, &line, &mut clocks).await {
                        Flow::Next => {}
                        Flow::Done => break 'reply,
                        Flow::Replan => {
                            replan = true;
                            break 'reply;
                        }
                        Flow::Stop => return,
                    }
                }
            }
            if !replan && let Some(rest) = lines.finish() {
                match self.line(generation, mode, &rest, &mut clocks).await {
                    Flow::Replan => replan = true,
                    Flow::Stop => return,
                    _ => {}
                }
            }
            drop(stream); // cancels whatever the brain was still writing
            if !replan {
                break;
            }
            self.report(generation, ReportKind::Replan);
        }
        if mode == Mode::Final {
            let since = |t: Option<Instant>| Some(t?.duration_since(self.state.lock().unwrap().last_word?));
            self.report(
                generation,
                ReportKind::Timing(Timing {
                    last_word_to_first_token: since(clocks.first_token),
                    last_word_to_first_action: since(clocks.first_action),
                }),
            );
        }
    }

    fn brain_failed(&self, generation: Gen, e: &BrainError) {
        // the session may have restarted: the next turn must carry the whole scene again
        self.state.lock().unwrap().baseline = None;
        self.report(generation, ReportKind::BrainError(e.to_string()));
    }

    async fn line(&self, generation: Gen, mode: Mode, line: &str, clocks: &mut Clocks) -> Flow {
        match parse_line(line) {
            Ok(Line::Think(t)) => {
                self.report(generation, ReportKind::Think(t));
                Flow::Next
            }
            Ok(Line::Plan(total)) => {
                self.host.notice(Notice::Plan { generation, total }).await;
                self.report(generation, ReportKind::Plan { total });
                Flow::Next
            }
            Ok(Line::Act(Command::Done)) => Flow::Done,
            Ok(Line::Act(cmd)) => match self.fire(generation, mode, cmd, clocks).await {
                Fired::Acted(effect) if effect.invalidates_plan() => Flow::Replan,
                Fired::Acted(_) | Fired::Skipped | Fired::Held { error: false } => Flow::Next,
                Fired::Unknown => Flow::Replan,
                Fired::Held { error: true } | Fired::Aborted => Flow::Stop,
            },
            Err(ParseError::NotCommand) => Flow::Next, // prose, fences, blank lines
            Err(e) => {
                self.report(generation, ReportKind::BadLine(format!("{line}: {e}")));
                Flow::Next
            }
        }
    }

    /// Everything that has to be true right before an injection: generation, target exists and
    /// is still the same thing, focus is where the keyboard will go.
    async fn precheck(&self, generation: Gen, cmd: &Command, wait: bool) -> Result<(Scene, Option<Element>), Skip> {
        let deadline = Instant::now() + if wait { self.cfg.target_wait } else { Duration::ZERO };
        loop {
            if !self.live(generation) {
                return Err(Skip::Gen);
            }
            let scene = self.host.scene().await.map_err(|e| Skip::Host(e.to_string()))?;
            let Some(target) = cmd.target() else { return Ok((scene, None)) };
            if let Some(el) = scene.get(target) {
                let changed =
                    self.state.lock().unwrap().seen.as_ref().and_then(|s| s.get(target)).is_some_and(|seen| !seen.same_target(el));
                if changed {
                    return Err(Skip::Changed);
                }
                if matches!(cmd, Command::Type { .. }) && scene.focused().is_some_and(|f| f.app != el.app) {
                    return Err(Skip::Focus);
                }
                let el = el.clone();
                return Ok((scene, Some(el)));
            }
            if Instant::now() >= deadline {
                return Err(Skip::Stale);
            }
            sleep(self.cfg.target_poll).await;
        }
    }

    fn skipped(&self, generation: Gen, command: &Command, skip: Skip) -> Fired {
        let why = match skip {
            Skip::Gen => return Fired::Aborted,
            Skip::Stale => "target is not on screen (stale)".to_owned(),
            Skip::Changed => "target is no longer the element the plan was made for".to_owned(),
            Skip::Focus => "focus moved to another app".to_owned(),
            Skip::Host(e) => format!("host: {e}"),
        };
        self.report(generation, ReportKind::Skipped { command: command.clone(), why });
        Fired::Skipped
    }

    /// Pre-fire check, policy, intent outline, optional staging, then act.
    async fn fire(&self, generation: Gen, mode: Mode, cmd: Command, clocks: &mut Clocks) -> Fired {
        let (scene, target) = match self.precheck(generation, &cmd, true).await {
            Ok(x) => x,
            Err(skip) => return self.skipped(generation, &cmd, skip),
        };
        let verdict = self.policy.check(&Request { command: &cmd, target: target.as_ref(), mode, scene: &scene });
        let staged_summary = match verdict {
            Ok(Verdict::Allow) => None,
            Ok(Verdict::Stage { summary }) => Some(summary),
            Ok(Verdict::Hold { reason }) => {
                self.report(generation, ReportKind::Held { command: cmd, reason });
                return Fired::Held { error: false };
            }
            // a broken rule never falls through to allow
            Err(e) => {
                self.report(generation, ReportKind::Held { command: cmd, reason: e.to_string() });
                return Fired::Held { error: true };
            }
        };
        if let Some(t) = &target {
            self.host.notice(Notice::Intent { generation, target: t.id.clone() }).await;
            sleep(self.cfg.intent_dwell).await;
        }
        if let Some(summary) = staged_summary {
            let countdown = self.cfg.stage_countdown;
            let risk = target.as_ref().map_or(Risk::None, |t| t.risk);
            let (confirm_tx, confirm_rx) = oneshot::channel();
            {
                let mut s = self.state.lock().unwrap();
                s.staged = true;
                s.confirm = Some(confirm_tx);
            }
            self.host
                .notice(Notice::Staged { generation, summary: summary.clone(), countdown_ms: countdown.as_millis() as u64, risk })
                .await;
            self.report(generation, ReportKind::Staged { summary, risk });
            // A new generation or a takeover aborts this task; Confirm ends the wait early.
            tokio::select! {
                () = sleep(countdown) => {}
                Ok(()) = confirm_rx => self.report(generation, ReportKind::Confirmed),
            }
            if !std::mem::take(&mut self.state.lock().unwrap().staged) {
                return Fired::Aborted;
            }
            self.state.lock().unwrap().confirm = None;
            self.host.notice(Notice::Unstaged { generation }).await;
        }
        // the screen may have moved during the outline or the countdown: look once more
        if let Err(skip) = self.precheck(generation, &cmd, false).await {
            return self.skipped(generation, &cmd, skip);
        }
        clocks.first_action.get_or_insert_with(Instant::now);
        match self.host.act(cmd.clone()).await {
            Ok(res) if res.ok => {
                let entry = self.journal_entry(&cmd, target).await;
                let mut s = self.state.lock().unwrap();
                if let Some(entry) = entry {
                    s.journal.push(entry);
                    if s.journal.len() > JOURNAL_MAX {
                        s.journal.remove(0);
                    }
                }
                if let Command::Type { target, .. } = &cmd {
                    s.history.retain(|h| !matches!(h, Command::Type { target: t, .. } if t == target));
                }
                s.history.push(cmd.clone());
                drop(s);
                self.report(generation, ReportKind::Fired { command: cmd, effect: res.effect });
                Fired::Acted(res.effect)
            }
            Ok(res) => {
                let why = res.error.unwrap_or_else(|| "host refused".into());
                self.report(generation, ReportKind::Skipped { command: cmd, why });
                Fired::Skipped
            }
            Err(HostError::Timeout) => {
                self.report(
                    generation,
                    ReportKind::HostError(format!("{}: outcome unknown, inspecting the screen before any retry", cmd.to_line())),
                );
                Fired::Unknown
            }
            Err(e) => {
                self.report(generation, ReportKind::HostError(e.to_string()));
                Fired::Skipped
            }
        }
    }
}

/// How to put an action back, decided once the action has run.
enum Inverse {
    /// Retype the field's old value.
    Retype { target: osd_protocol::ElementRef, old: String },
    /// Scroll the other way. Scroll position cannot be read back, so nothing is verified: it is a
    /// view change that loses no data.
    Unscroll(Command),
}

impl<H: Host, B: Brain> Inner<H, B> {
    /// Record what `cmd` changed. Only actions that can be put back get an entry: typing into a
    /// field (the old value is kept) and scrolling. Clicks, keys and `open` have effects the
    /// controller cannot see, so they are never offered for undo.
    async fn journal_entry(&self, cmd: &Command, target: Option<Element>) -> Option<Journal> {
        match cmd {
            Command::Type { target: t, .. } => {
                let before = target?;
                // Read the field back: this is the state undo will check it is still in.
                let after_value = self.host.scene().await.ok().and_then(|sc| sc.get(t).and_then(|e| e.value.clone()));
                Some(Journal { command: cmd.clone(), before: Some(before), after_value: Some(after_value.unwrap_or_default()) })
            }
            Command::Scroll { .. } => Some(Journal { command: cmd.clone(), before: None, after_value: None }),
            _ => None,
        }
    }

    fn inverse(entry: &Journal) -> Option<Inverse> {
        match &entry.command {
            Command::Type { target, .. } => {
                let old = entry.before.as_ref()?.value.clone().unwrap_or_default();
                Some(Inverse::Retype { target: target.clone(), old })
            }
            Command::Scroll { target, dx, dy } => Some(Inverse::Unscroll(Command::Scroll { target: target.clone(), dx: -dx, dy: -dy })),
            _ => None,
        }
    }

    async fn undo(&self) -> bool {
        // Undo means stop first: a plan still running would write over what is being restored.
        let generation = self.bump().await;
        let entry = self.state.lock().unwrap().journal.pop();
        let refuse = |why: String| {
            self.report(generation, ReportKind::UndoRefused { why });
            false
        };
        let Some(entry) = entry else { return refuse("nothing to undo".into()) };
        let Some(inverse) = Self::inverse(&entry) else { return refuse(format!("{} cannot be undone", entry.command.to_line())) };
        if let Inverse::Retype { target, .. } = &inverse {
            let scene = match self.host.scene().await {
                Ok(s) => s,
                Err(e) => return refuse(format!("cannot read the screen: {e}")),
            };
            let (Some(now), Some(before)) = (scene.get(target), entry.before.as_ref()) else {
                return refuse(format!("{target} is no longer on screen; left as it is"));
            };
            if !now.same_target(before) {
                return refuse(format!("{target} is a different element now; left as it is"));
            }
            if now.value.clone().unwrap_or_default() != entry.after_value.clone().unwrap_or_default() {
                return refuse(format!("{} changed since the agent typed it; left as it is", now.name));
            }
            if now.flags.secure || now.flags.disabled {
                return refuse(format!("{} cannot be written to now; left as it is", now.name));
            }
        }
        let command = match inverse {
            Inverse::Retype { target, old } => Command::Type { target, text: old },
            Inverse::Unscroll(c) => c,
        };
        match self.host.act(command).await {
            Ok(res) if res.ok => {
                self.state.lock().unwrap().history.retain(|h| h != &entry.command);
                self.report(generation, ReportKind::Undone { command: entry.command });
                true
            }
            Ok(res) => refuse(res.error.unwrap_or_else(|| "host refused".into())),
            Err(e) => refuse(e.to_string()),
        }
    }
}
