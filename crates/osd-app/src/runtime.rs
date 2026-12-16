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
        ReportKind::Staged { summary } => ("staged", summary.replace('\n', " | ")),
        ReportKind::Unstaged => ("unstaged", String::new()),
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
        Notice::Staged { summary, countdown_ms, .. } => format!("staged: {} ({countdown_ms} ms)", summary.replace('\n', " | ")),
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
            loop {
                tokio::select! {
                    r = reports.recv() => match r {
                        Ok(r) => log_report(&tl, &r),
                        Err(broadcast::error::RecvError::Lagged(n)) => tl.push("error", format!("{n} reports dropped")),
                        Err(broadcast::error::RecvError::Closed) => break,
                    },
                    _ = &mut stop_rx => {
                        while let Ok(r) = reports.try_recv() { log_report(&tl, &r); }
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

fn log_report(tl: &Timeline, r: &Report) {
    let (lane, text) = describe_report(&r.kind);
    tl.push(lane, format!("{} {text}", r.generation).trim_end().to_owned());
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
    while let Some(cmd) = cmds.recv().await {
        match cmd {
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
            // A staged action already goes ahead when its countdown ends. Skipping the countdown
            // needs a Controller::confirm in osd-core.
            AppCommand::Confirm => eprintln!("confirm: the countdown will fire the action (no skip in the controller yet)"),
            // The controller keeps no undo journal yet.
            AppCommand::Undo => eprintln!("undo: the controller has no undo journal yet"),
            AppCommand::OpenBar => eprintln!("command bar: type your command and press Return"),
            AppCommand::Quit => break,
        }
    }
    controller.settle().await;
    Ok(())
}

/// Turn a transcript update into the app's own commands (for the voice lane).
pub fn speech_to_command(s: Speech) -> Option<AppCommand> {
    match s {
        Speech::Final(t) => Some(AppCommand::Type(t)),
        Speech::Partial(_) => None,
    }
}
