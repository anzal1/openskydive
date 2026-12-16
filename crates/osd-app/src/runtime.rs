//! Wires a host, a brain, the controller, the overlay and the timeline together.

use crate::input::{AppCommand, Speech};
use crate::observed::{Observed, ObservedHost, Observer};
use crate::timeline::{Entry, Timeline};
use osd_brain::{Brain, BrainError};
use osd_core::{Controller, Report, ReportKind};
use osd_overlay::OverlayHost;
use osd_protocol::{Command, Event, Host, Notice};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Config(#[from] crate::config::ConfigError),
    #[error("brain: {0}")]
    Brain(#[from] BrainError),
    #[error("{0}")]
    Other(String),
}

fn secs(d: Duration) -> String {
    format!("{:.0} ms", d.as_secs_f64() * 1000.0)
}

fn describe_report(kind: &ReportKind) -> (&'static str, String) {
    match kind {
        ReportKind::Planning { mode, pass } => ("plan", format!("pass {pass} ({})", mode.as_str())),
        ReportKind::Think(t) => ("think", t.clone()),
        ReportKind::Fired { command, effect } => ("fired", format!("{} -> {effect:?}", command.to_line())),
        ReportKind::Skipped { command, why } => ("skipped", format!("{}: {why}", command.to_line())),
        ReportKind::Held { command, reason } => ("held", format!("{}: {reason}", command.to_line())),
        ReportKind::Staged { summary, risk } => ("staged", format!("{} [{}]", summary.replace('\n', " | "), risk.as_str())),
        ReportKind::Confirmed => ("confirm", "countdown skipped, going ahead now".into()),
        ReportKind::Unstaged => ("unstaged", String::new()),
        ReportKind::Plan { total } => ("plan", format!("{total} steps")),
        ReportKind::Undone { command } => ("undo", format!("put back {}", command.to_line())),
        ReportKind::UndoRefused { why } => ("undo", format!("refused: {why}")),
        ReportKind::Takeover { elapsed } => ("takeover", format!("agent stopped in {}", secs(*elapsed))),
        ReportKind::Stopped => ("stopped", "user said stop".into()),
        ReportKind::Reflex { phrase, elapsed } => ("reflex", format!("\"{phrase}\" in {}", secs(*elapsed))),
        ReportKind::Replan => ("replan", "the screen changed, asking the brain again".into()),
        ReportKind::BadLine(l) => ("badline", l.clone()),
        ReportKind::BrainError(e) => ("error", format!("brain: {e}")),
        ReportKind::HostError(e) => ("error", format!("host: {e}")),
        ReportKind::Timing(t) => (
            "timing",
            format!(
                "last word to first token {}, to first action {}",
                t.last_word_to_first_token.map_or("n/a".into(), secs),
                t.last_word_to_first_action.map_or("n/a".into(), secs)
            ),
        ),
    }
}

fn describe_notice(n: &Notice) -> String {
    match n {
        Notice::Intent { target, .. } => format!("intent: outline {target}"),
        Notice::Staged { summary, countdown_ms, risk, .. } => {
            format!("staged: {} [{}] ({countdown_ms} ms)", summary.replace('\n', " | "), risk.as_str())
        }
        Notice::Plan { total, .. } => format!("plan: {total} steps"),
        Notice::Unstaged { .. } => "unstaged".into(),
        Notice::Paused { .. } => "paused: user took over".into(),
    }
}

/// What a headless run saw.
#[derive(Debug)]
pub struct Outcome {
    /// Time to open the brain session and warm it, before the command was sent.
    pub warm: Duration,
    pub entries: Vec<Entry>,
    /// Commands the host completed successfully, in order.
    pub actions: Vec<Command>,
}

/// Run one command to the end with no window. The acceptance path.
pub async fn run_headless<H: Host, B: Brain>(host: H, brain: &B, cfg: osd_core::Config, text: &str) -> Result<Outcome, AppError> {
    let timeline = Timeline::new();
    let actions: Arc<Mutex<Vec<Command>>> = Arc::default();
    let observer: Observer = {
        let (tl, actions) = (timeline.clone(), actions.clone());
        Arc::new(move |o| match o {
            Observed::Scene(_) => {}
            Observed::Notice(n) => tl.push("notice", describe_notice(&n)),
            Observed::ActStarted(c) => tl.push("host", format!("act {}", c.to_line())),
            Observed::ActDone { command, result } => match result {
                Ok(r) if r.ok => {
                    tl.push("host", format!("done {} ({:?})", command.to_line(), r.effect));
                    actions.lock().unwrap().push(command);
                }
                Ok(r) => tl.push("host", format!("refused {}: {}", command.to_line(), r.error.unwrap_or_default())),
                Err(e) => tl.push("host", format!("failed {}: {e}", command.to_line())),
            },
        })
    };
    let warm_start = Instant::now();
    let controller = Controller::start(ObservedHost::new(host, observer), brain, cfg).await?;
    let warm = warm_start.elapsed();

    timeline.reset();
    let mut reports = controller.subscribe();
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let collector = {
        let tl = timeline.clone();
        tokio::spawn(async move {
            let mut steps = Steps::default();
            loop {
                tokio::select! {
                    r = reports.recv() => match r {
                        Ok(r) => log_report(&tl, &mut steps, &r),
                        Err(broadcast::error::RecvError::Lagged(n)) => tl.push("error", format!("{n} reports dropped")),
                        Err(broadcast::error::RecvError::Closed) => break,
                    },
                    _ = &mut stop_rx => {
                        while let Ok(r) = reports.try_recv() { log_report(&tl, &mut steps, &r); }
                        break;
                    }
                }
            }
        })
    };

    timeline.push("input", format!("final transcript \"{text}\""));
    controller.handle(Event::SpeechFinal { utterance: 1, text: text.to_owned() }).await;
    controller.settle().await;
    let _ = stop_tx.send(());
    let _ = collector.await;

    let mut entries = timeline.entries();
    entries.sort_by_key(|e| e.at); // stable: ties keep the order they were logged in
    let actions = actions.lock().unwrap().clone();
    Ok(Outcome { warm, entries, actions })
}

/// Counts fired actions against the brain's plan length, so the timeline reads "step 2 of 3" the
/// way the island does.
#[derive(Default)]
struct Steps {
    total: Option<u32>,
    fired: u32,
}

impl Steps {
    fn suffix(&mut self, kind: &ReportKind) -> String {
        match kind {
            ReportKind::Plan { total } => self.total = Some(*total),
            ReportKind::Fired { command, .. } if *command != Command::Done => {
                self.fired += 1;
                return match self.total {
                    Some(t) => format!("  [step {} of {t}]", self.fired.min(t)),
                    None => format!("  [step {}]", self.fired),
                };
            }
            _ => {}
        }
        String::new()
    }
}

fn log_report(tl: &Timeline, steps: &mut Steps, r: &Report) {
    let (lane, text) = describe_report(&r.kind);
    let suffix = steps.suffix(&r.kind);
    tl.push(lane, format!("{} {text}{suffix}", r.generation).trim_end().to_owned());
}

/// Run until `cmds` closes or says `Quit`: typed lines and island buttons go to the controller,
/// and what the controller does goes to the overlay, when there is one.
pub async fn drive<H: Host, B: Brain>(
    host: H,
    brain: &B,
    cfg: osd_core::Config,
    overlay: Option<OverlayHost>,
    mut cmds: mpsc::UnboundedReceiver<AppCommand>,
) -> Result<(), AppError> {
    let observer: Observer = {
        let overlay = overlay.clone();
        Arc::new(move |o| {
            let Some(ov) = &overlay else { return };
            match o {
                Observed::Scene(s) => ov.apply(move |m| m.set_scene(&s)),
                Observed::Notice(n) => ov.apply(move |m| m.on_notice(&n, Instant::now())),
                Observed::ActStarted(_) | Observed::ActDone { .. } => {}
            }
        })
    };
    // Open the session and warm it now, so the first command meets a hot brain.
    let controller = Controller::start(ObservedHost::new(host, observer), brain, cfg).await?;

    if let Some(ov) = overlay.clone() {
        let mut reports = controller.subscribe();
        tokio::spawn(async move {
            while let Ok(r) = reports.recv().await {
                ov.apply(move |m| m.on_report(&r, Instant::now()));
            }
        });
    }
    let mut host_events = controller.host().events();
    let forward = controller.clone();
    tokio::spawn(async move {
        while let Some(ev) = host_events.recv().await {
            forward.handle(ev).await;
        }
    });

    let utterance = AtomicU64::new(0);
    let say = |text: &str| Event::SpeechFinal { utterance: utterance.fetch_add(1, Ordering::Relaxed) + 1, text: text.to_owned() };
    // Utterance ids for the voice lane: partials share one id until its final closes it, so the
    // controller sees revisions of one utterance and bumps the generation on each.
    let mut voice_utterance: Option<u64> = None;
    while let Some(cmd) = cmds.recv().await {
        match cmd {
            AppCommand::Heard(speech) => {
                let ev = match speech {
                    Speech::Partial(text) => {
                        let utterance = *voice_utterance.get_or_insert_with(|| utterance.fetch_add(1, Ordering::Relaxed) + 1);
                        Event::SpeechPartial { utterance, text }
                    }
                    Speech::Final(text) => {
                        let utterance = voice_utterance.take().unwrap_or_else(|| utterance.fetch_add(1, Ordering::Relaxed) + 1);
                        Event::SpeechFinal { utterance, text }
                    }
                };
                if matches!(&ev, Event::SpeechFinal { text, .. } if text.trim().is_empty()) {
                    continue;
                }
                if let Some(ov) = &overlay {
                    let ev = ev.clone();
                    ov.apply(move |m| {
                        if matches!(ev, Event::SpeechFinal { .. }) {
                            m.resume();
                        }
                        m.on_event(&ev, Instant::now());
                    });
                }
                controller.handle(ev).await;
            }
            AppCommand::Type(text) if !text.trim().is_empty() => {
                let ev = say(text.trim());
                if let Some(ov) = &overlay {
                    let ev = ev.clone();
                    ov.apply(move |m| {
                        m.resume();
                        m.on_event(&ev, Instant::now());
                    });
                }
                controller.handle(ev).await;
            }
            AppCommand::Type(_) => {}
            AppCommand::Stop => controller.handle(say("stop")).await,
            AppCommand::Resume => {
                if let Some(ov) = &overlay {
                    ov.apply(|m| m.resume());
                }
            }
            AppCommand::Confirm => {
                if !controller.confirm() {
                    eprintln!("confirm: nothing is waiting for a yes");
                }
            }
            AppCommand::Undo => {
                // The controller reports what it did, or why it would not; the overlay shows it.
                let controller = controller.clone();
                tokio::spawn(async move {
                    controller.undo().await;
                });
            }
            AppCommand::OpenBar => match &overlay {
                Some(ov) => ov.open_bar(),
                None => eprintln!("command bar: no overlay here, type a command and press Return"),
            },
            AppCommand::BarClosed => {}
            AppCommand::Quit => break,
        }
    }
    controller.settle().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use osd_brain::{FakeBrain, Reply};
    use osd_core::testing::FakeHost;
    use osd_protocol::{Bounds, Element, ElementRef, Flags, Risk, Scene};

    fn el(id: &str, role: &str, name: &str) -> Element {
        Element {
            id: ElementRef::new(id),
            role: role.into(),
            name: name.into(),
            value: None,
            app: "Notes".into(),
            bounds: Bounds::default(),
            flags: Flags::default(),
            risk: Risk::None,
        }
    }

    fn desk() -> Scene {
        let mut body = el("e1", "textarea", "Note body");
        body.flags.editable = true;
        body.value = Some("old".into());
        let mut send = el("e2", "button", "Share");
        send.risk = Risk::Send;
        Scene { revision: 1, elements: vec![body, send] }
    }

    /// Spoken words reach the controller as one revisable utterance: partials, then a final.
    #[tokio::test(start_paused = true)]
    async fn heard_partials_and_a_final_drive_the_controller() {
        let brain = FakeBrain::new(vec![Reply::new().line(0, r#"type #e1 "milk""#)]);
        let host = FakeHost::new(desk());
        let cfg =
            osd_core::Config { intent_dwell: Duration::ZERO, spec_debounce: Duration::from_millis(250), ..osd_core::Config::default() };
        let (tx, rx) = mpsc::unbounded_channel();
        let run = {
            let host = host.clone();
            tokio::spawn(async move { drive(host, &brain, cfg, None, rx).await })
        };
        let pause = |ms| tokio::time::sleep(Duration::from_millis(ms));
        tx.send(AppCommand::Heard(Speech::Partial("write".into()))).unwrap();
        pause(50).await;
        tx.send(AppCommand::Heard(Speech::Partial("write milk in".into()))).unwrap();
        pause(50).await;
        tx.send(AppCommand::Heard(Speech::Final("write milk in the note".into()))).unwrap();
        pause(600).await;
        assert_eq!(host.completed().len(), 1, "the final ran the plan once");
        tx.send(AppCommand::Heard(Speech::Final("   ".into()))).unwrap(); // an empty final is ignored
        pause(50).await;
        tx.send(AppCommand::Quit).unwrap();
        run.await.unwrap().unwrap();
    }

    /// The island's Confirm skips the countdown and its Undo puts the typed text back.
    #[tokio::test(start_paused = true)]
    async fn confirm_and_undo_reach_the_controller() {
        let brain = FakeBrain::new(vec![Reply::new().line(0, r#"type #e1 "new""#).line(0, "click #e2")]);
        let host = FakeHost::new(desk());
        let cfg = osd_core::Config {
            stage_countdown: Duration::from_secs(60),
            intent_dwell: Duration::ZERO,
            spec_debounce: Duration::from_millis(250),
            ..osd_core::Config::default()
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let run = {
            let host = host.clone();
            tokio::spawn(async move { drive(host, &brain, cfg, None, rx).await })
        };
        let pause = |ms| tokio::time::sleep(Duration::from_millis(ms));
        tx.send(AppCommand::Type("write new and share".into())).unwrap();
        pause(500).await;
        assert_eq!(host.completed().len(), 1, "typed, and the share is staged for 60 s");
        tx.send(AppCommand::Confirm).unwrap();
        pause(100).await;
        assert_eq!(host.completed().len(), 2, "confirm must not wait out the countdown");
        tx.send(AppCommand::Undo).unwrap();
        pause(100).await;
        let done: Vec<String> = host.completed().iter().map(Command::to_line).collect();
        assert_eq!(done, [r#"type #e1 "new""#, "click #e2", r#"type #e1 "old""#]);
        tx.send(AppCommand::Quit).unwrap();
        run.await.unwrap().unwrap();
    }
}
