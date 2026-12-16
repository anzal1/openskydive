//! What the overlay shows, derived from what the controller says. No drawing and no windowing here:
//! the view code only reads [`OverlayModel::island`] and [`OverlayModel::ring`].
//!
//! Three streams feed it, all from `osd-protocol` / `osd-core`:
//! - [`Event`]: the user's speech (`SpeechPartial` fills the Listening transcript).
//! - [`Notice`]: what the controller wants shown (`Intent` rings a target, `Staged` starts a
//!   countdown, `Paused` is a takeover).
//! - [`Report`]: what the controller did (`Fired` is progress, a fired `Done` finishes the plan).

use osd_core::{Report, ReportKind};
use osd_protocol::{Bounds, Command, Element, ElementRef, Event, Notice, Risk, Scene};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long the Done island stays up before the overlay goes quiet.
pub const DONE_HOLD: Duration = Duration::from_secs(4);

/// After the first Esc closes the command bar, a second Esc inside this window stops the run.
pub const ESC_WINDOW: Duration = Duration::from_millis(800);

/// One run of the transcript. A correction strikes the words it replaces and keeps them in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Said(String),
    Struck(String),
    /// Words the latest partial added: drawn dimmer until the next revision settles them.
    Fresh(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcript {
    pieces: Vec<Piece>,
}

impl Transcript {
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// Words that were struck are kept; the live words are matched against the revised text.
    pub fn revise(&mut self, text: &str) {
        let new: Vec<&str> = text.split_whitespace().collect();
        let old: Vec<String> = self
            .pieces
            .iter()
            .filter(|p| !matches!(p, Piece::Struck(_)))
            .map(|p| match p {
                Piece::Said(w) | Piece::Fresh(w) | Piece::Struck(w) => w.clone(),
            })
            .collect();
        let common = old.iter().zip(&new).take_while(|(a, b)| a.as_str() == **b).count();
        let replaced = common < old.len() && common < new.len();

        let mut out: Vec<Piece> = Vec::new();
        // Earlier strikes stay where they were; walk the old pieces and keep struck ones plus the shared prefix.
        let mut live = 0;
        for p in &self.pieces {
            match p {
                Piece::Struck(w) => out.push(Piece::Struck(w.clone())),
                Piece::Said(w) | Piece::Fresh(w) => {
                    if live < common {
                        out.push(Piece::Said(w.clone()));
                    } else if replaced {
                        out.push(Piece::Struck(w.clone()));
                    }
                    live += 1;
                }
            }
        }
        for w in &new[common..] {
            out.push(Piece::Fresh((*w).to_owned()));
        }
        // Without a revision, words from the previous partial settle once a later one arrives.
        if !replaced && common < new.len() {
            let fresh_from = out.len() - (new.len() - common);
            for p in &mut out[..fresh_from] {
                if let Piece::Fresh(w) = p {
                    *p = Piece::Said(std::mem::take(w));
                }
            }
        }
        self.pieces = out;
    }

    /// The user stopped: nothing is fresh any more.
    pub fn settle(&mut self) {
        for p in &mut self.pieces {
            if let Piece::Fresh(w) = p {
                *p = Piece::Said(std::mem::take(w));
            }
        }
    }
}

/// The island's face. One at a time.
#[derive(Debug, Clone, PartialEq)]
pub enum Island {
    Hidden,
    Listening {
        transcript: Transcript,
    },
    Acting {
        title: String,
        step: u32,
        of: Option<u32>,
    },
    /// A risky action is held. It goes ahead only if the user stays quiet until `remaining` is zero.
    Waiting {
        title: String,
        detail: Option<String>,
        initials: String,
        /// What the held action does; picks the verb ("Sending", "Deleting", "Paying").
        risk: Risk,
        total: Duration,
        remaining: Duration,
    },
    Done {
        title: String,
        elapsed: Option<Duration>,
    },
    Paused,
    /// The typed command bar. The text lives in the view's state, next to its caret.
    /// `closing` is the short window after the first Esc, when a second Esc stops the run.
    Bar {
        closing: bool,
    },
    /// A one-line result that goes quiet by itself: an undo, or why one was refused.
    Note {
        text: String,
        ok: bool,
    },
}

impl Island {
    pub fn is_visible(&self) -> bool {
        !matches!(self, Island::Hidden)
    }

    /// 1.0 when the countdown starts, 0.0 when it fires. `None` outside Waiting.
    pub fn drain(&self) -> Option<f32> {
        match self {
            Island::Waiting { total, remaining, .. } if !total.is_zero() => {
                Some((remaining.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0))
            }
            Island::Waiting { .. } => Some(0.0),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingTone {
    /// The agent has the cursor.
    Acting,
    /// The agent is waiting for the user.
    Waiting,
}

/// A ring around the exact element about to be pressed, in screen points.
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    pub rect: Bounds,
    pub tone: RingTone,
    pub label: String,
}

#[derive(Debug, Default)]
pub struct OverlayModel {
    island: Option<Island>,
    ring: Option<Ring>,
    elements: HashMap<ElementRef, Element>,
    fired: u32,
    started: Option<Instant>,
    last_title: Option<String>,
    done_at: Option<Instant>,
    staged_at: Option<Instant>,
    transcript: Transcript,
    plan_total: Option<u32>,
    bar_closing_at: Option<Instant>,
}

fn verb(command: &Command) -> String {
    match command {
        Command::Click { .. } => "Clicking".to_owned(),
        Command::Type { .. } => "Writing".to_owned(),
        Command::Key { combo } => format!("Pressing {combo}"),
        Command::Open { app } => format!("Opening {app}"),
        Command::Scroll { .. } => "Scrolling".to_owned(),
        Command::Done => "Finishing".to_owned(),
    }
}

/// Avatar letters for a staged summary: the capitals that follow its first word ("Email to Priya Sharma" is PS).
pub fn initials(title: &str) -> String {
    let caps: String = title.split_whitespace().skip(1).filter_map(|w| w.chars().next().filter(|c| c.is_uppercase())).take(2).collect();
    if caps.is_empty() { title.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default() } else { caps }
}

impl OverlayModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn island(&self) -> &Island {
        self.island.as_ref().unwrap_or(&Island::Hidden)
    }

    pub fn ring(&self) -> Option<&Ring> {
        self.ring.as_ref()
    }

    /// Element rectangles come from the host's scene; rings are placed from them.
    pub fn set_scene(&mut self, scene: &Scene) {
        self.elements = scene.elements.iter().map(|e| (e.id.clone(), e.clone())).collect();
    }

    pub fn on_event(&mut self, event: &Event, now: Instant) {
        match event {
            Event::SpeechPartial { text, .. } => {
                if !matches!(self.island, Some(Island::Listening { .. })) {
                    self.transcript = Transcript::default();
                    self.fired = 0;
                    self.plan_total = None;
                    self.ring = None;
                    self.started = Some(now);
                }
                self.transcript.revise(text);
                self.island = Some(Island::Listening { transcript: self.transcript.clone() });
            }
            Event::SpeechFinal { text, .. } => {
                if !matches!(self.island, Some(Island::Listening { .. })) {
                    // typed text arrives as a final with no partials before it
                    self.transcript = Transcript::default();
                    self.fired = 0;
                    self.plan_total = None;
                    self.ring = None;
                    self.started = Some(now);
                }
                self.transcript.revise(text);
                self.transcript.settle();
                self.island = Some(Island::Listening { transcript: self.transcript.clone() });
            }
            Event::UserInput { .. } | Event::SceneChanged { .. } => {}
        }
    }

    pub fn on_notice(&mut self, notice: &Notice, now: Instant) {
        match notice {
            Notice::Intent { target, .. } => {
                let el = self.elements.get(target);
                let title = match el {
                    Some(e) if !e.name.is_empty() => e.name.clone(),
                    _ => target.to_string(),
                };
                if let Some(e) = el {
                    let tone = if self.staged_at.is_some() { RingTone::Waiting } else { RingTone::Acting };
                    self.ring = Some(Ring { rect: e.bounds, tone, label: title.clone() });
                }
                self.last_title = Some(title);
            }
            Notice::Plan { total, .. } => self.plan_total = Some(*total),
            Notice::Staged { summary, countdown_ms, risk, .. } => {
                let (title, detail) = match summary.split_once('\n') {
                    Some((t, d)) => (t.to_owned(), Some(d.to_owned())),
                    None => (summary.clone(), None),
                };
                self.staged_at = Some(now);
                if let Some(ring) = &mut self.ring {
                    ring.tone = RingTone::Waiting;
                    ring.label = "Waiting on you".to_owned();
                }
                let total = Duration::from_millis(*countdown_ms);
                self.island = Some(Island::Waiting { initials: initials(&title), title, detail, risk: *risk, total, remaining: total });
            }
            Notice::Unstaged { .. } => {
                self.staged_at = None;
                self.ring = None;
                self.island = Some(self.acting());
            }
            Notice::Paused { .. } => self.pause(),
        }
    }

    pub fn on_report(&mut self, report: &Report, now: Instant) {
        match &report.kind {
            ReportKind::Fired { command: Command::Done, .. } => {
                self.ring = None;
                self.staged_at = None;
                let elapsed = self.started.map(|s| now.saturating_duration_since(s));
                let title = self.last_title.clone().map(|t| format!("Done: {t}")).unwrap_or_else(|| "Done".to_owned());
                self.island = Some(Island::Done { title, elapsed });
                self.done_at = Some(now);
                self.plan_total = None;
            }
            ReportKind::Plan { total } => self.plan_total = Some(*total),
            ReportKind::Undone { command } => {
                let what = match command {
                    Command::Type { .. } => "Put back what I typed",
                    Command::Scroll { .. } => "Scrolled back",
                    _ => "Undone",
                };
                self.note(what.to_owned(), true, now);
            }
            ReportKind::UndoRefused { why } => {
                let mut why = why.clone();
                if let Some(first) = why.get(..1) {
                    why.replace_range(..1, &first.to_uppercase());
                }
                self.note(why, false, now);
            }
            ReportKind::Fired { command, .. } => {
                self.fired += 1;
                self.staged_at = None;
                self.ring = None;
                if let Some(t) = command.target().and_then(|t| self.elements.get(t)) {
                    self.last_title = Some(t.name.clone());
                }
                self.island = Some(self.acting_with(verb(command)));
            }
            ReportKind::Takeover { .. } => self.pause(),
            ReportKind::Stopped | ReportKind::Unstaged => {
                self.staged_at = None;
                self.ring = None;
                if matches!(report.kind, ReportKind::Stopped) {
                    self.island = None;
                } else {
                    self.island = Some(self.acting());
                }
            }
            ReportKind::Planning { .. } | ReportKind::Replan
                if !matches!(self.island, Some(Island::Listening { .. }) | Some(Island::Acting { .. })) =>
            {
                self.started = self.started.or(Some(now));
                self.island = Some(self.acting_with("Thinking".to_owned()));
            }
            _ => {}
        }
    }

    fn acting(&self) -> Island {
        self.acting_with(self.last_title.clone().map(|t| format!("Working on {t}")).unwrap_or_else(|| "Working".to_owned()))
    }

    fn acting_with(&self, title: String) -> Island {
        let name = self.last_title.as_deref().filter(|n| !n.is_empty());
        let title = match name {
            Some(n) if title == "Clicking" || title == "Writing" => format!("{title} {n}"),
            _ => title,
        };
        let step = self.fired.max(1);
        let step = self.plan_total.map_or(step, |t| step.min(t));
        Island::Acting { title, step, of: self.plan_total }
    }

    fn pause(&mut self) {
        self.island = Some(Island::Paused);
        self.ring = None;
        self.staged_at = None;
    }

    fn note(&mut self, text: String, ok: bool, now: Instant) {
        self.ring = None;
        self.staged_at = None;
        self.island = Some(Island::Note { text, ok });
        self.done_at = Some(now);
    }

    /// The hotkey: show the typed command bar.
    pub fn open_bar(&mut self) {
        self.ring = None;
        self.bar_closing_at = None;
        self.island = Some(Island::Bar { closing: false });
    }

    /// First Esc: the bar goes away, but for [`ESC_WINDOW`] it says that a second Esc stops the run.
    pub fn begin_close_bar(&mut self, now: Instant) {
        self.bar_closing_at = Some(now);
        self.island = Some(Island::Bar { closing: true });
    }

    /// Enter, a second Esc, or the window ran out.
    pub fn close_bar(&mut self) {
        self.bar_closing_at = None;
        if matches!(self.island, Some(Island::Bar { .. })) {
            self.island = None;
        }
    }

    /// Whether the bar needs the keyboard (open, or inside the double-Esc window).
    pub fn bar_active(&self) -> bool {
        matches!(self.island, Some(Island::Bar { .. }))
    }

    /// The user pressed Resume, or spoke again.
    pub fn resume(&mut self) {
        if matches!(self.island, Some(Island::Paused)) {
            self.island = None;
        }
    }

    /// Move the countdown and the Done hold on. Returns whether anything visible changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        match &mut self.island {
            Some(Island::Waiting { total, remaining, .. }) => {
                let spent = self.staged_at.map(|s| now.saturating_duration_since(s)).unwrap_or_default();
                *remaining = total.saturating_sub(spent);
                true
            }
            Some(Island::Bar { closing: true }) => {
                if self.bar_closing_at.is_some_and(|c| now.saturating_duration_since(c) >= ESC_WINDOW) {
                    self.close_bar();
                    return true;
                }
                false
            }
            Some(Island::Done { .. } | Island::Note { .. }) => {
                if self.done_at.is_some_and(|d| now.saturating_duration_since(d) >= DONE_HOLD) {
                    self.island = None;
                    self.done_at = None;
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Headless fixtures and the demo set a face directly.
    pub fn show(&mut self, island: Island, ring: Option<Ring>) {
        self.island = Some(island);
        self.ring = ring;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osd_protocol::{Flags, Gen, Risk};

    fn words(t: &Transcript) -> Vec<String> {
        t.pieces()
            .iter()
            .map(|p| match p {
                Piece::Said(w) => w.clone(),
                Piece::Struck(w) => format!("~{w}~"),
                Piece::Fresh(w) => format!("+{w}"),
            })
            .collect()
    }

    #[test]
    fn a_correction_strikes_the_replaced_word_and_keeps_going() {
        let mut t = Transcript::default();
        t.revise("email Sam");
        t.revise("email Priya that the demo works");
        assert_eq!(words(&t), ["email", "~Sam~", "+Priya", "+that", "+the", "+demo", "+works"]);
        t.revise("email Priya that the demo works and we");
        assert_eq!(words(&t), ["email", "~Sam~", "Priya", "that", "the", "demo", "works", "+and", "+we"]);
    }

    #[test]
    fn extending_the_transcript_strikes_nothing() {
        let mut t = Transcript::default();
        t.revise("open mail");
        t.revise("open mail and");
        assert!(t.pieces().iter().all(|p| !matches!(p, Piece::Struck(_))));
    }

    #[test]
    fn dropping_the_tail_strikes_nothing() {
        let mut t = Transcript::default();
        t.revise("open mail and");
        t.revise("open mail");
        assert_eq!(words(&t), ["open", "mail"]);
    }

    #[test]
    fn staged_counts_down_then_unstaged_returns_to_acting() {
        let t0 = Instant::now();
        let mut m = OverlayModel::new();
        m.on_notice(
            &Notice::Staged {
                generation: Gen(1),
                summary: "Email to Priya Sharma\nDemo works".into(),
                countdown_ms: 3000,
                risk: Risk::Send,
            },
            t0,
        );
        match m.island() {
            Island::Waiting { initials, detail, .. } => {
                assert_eq!(initials, "PS");
                assert_eq!(detail.as_deref(), Some("Demo works"));
            }
            other => panic!("{other:?}"),
        }
        assert!(m.tick(t0 + Duration::from_millis(1500)));
        let drain = m.island().drain().unwrap();
        assert!((drain - 0.5).abs() < 0.01, "{drain}");
        m.on_notice(&Notice::Unstaged { generation: Gen(1) }, t0);
        assert!(matches!(m.island(), Island::Acting { .. }));
    }

    #[test]
    fn intent_rings_the_element_from_the_scene() {
        let t0 = Instant::now();
        let mut m = OverlayModel::new();
        let e = Element {
            id: ElementRef::new("e1"),
            role: "button".into(),
            name: "Send".into(),
            value: None,
            app: "Mail".into(),
            bounds: Bounds { x: 10.0, y: 20.0, w: 60.0, h: 30.0 },
            flags: Flags::default(),
            risk: Risk::Send,
        };
        m.set_scene(&Scene { revision: 1, elements: vec![e] });
        m.on_notice(&Notice::Intent { generation: Gen(1), target: ElementRef::new("e1") }, t0);
        let ring = m.ring().unwrap();
        assert_eq!(ring.tone, RingTone::Acting);
        assert_eq!(ring.rect.w, 60.0);
        m.on_notice(&Notice::Staged { generation: Gen(1), summary: "Send".into(), countdown_ms: 3000, risk: Risk::Send }, t0);
        assert_eq!(m.ring().unwrap().tone, RingTone::Waiting);
        assert_eq!(m.ring().unwrap().label, "Waiting on you");
    }

    #[test]
    fn done_holds_then_goes_quiet() {
        let t0 = Instant::now();
        let mut m = OverlayModel::new();
        m.on_report(&Report { generation: Gen(1), kind: ReportKind::Fired { command: Command::Done, effect: Default::default() } }, t0);
        assert!(matches!(m.island(), Island::Done { .. }));
        assert!(!m.tick(t0 + Duration::from_secs(1)));
        assert!(m.tick(t0 + DONE_HOLD));
        assert_eq!(m.island(), &Island::Hidden);
    }

    #[test]
    fn the_plan_length_becomes_the_x_of_y() {
        let t0 = Instant::now();
        let mut m = OverlayModel::new();
        m.on_event(&Event::SpeechFinal { utterance: 1, text: "open notes".into() }, t0);
        m.on_report(&Report { generation: Gen(1), kind: ReportKind::Plan { total: 3 } }, t0);
        let fired = |c| Report { generation: Gen(1), kind: ReportKind::Fired { command: c, effect: Default::default() } };
        m.on_report(&fired(Command::Open { app: "Notes".into() }), t0);
        m.on_report(&fired(Command::Key { combo: "cmd+n".into() }), t0);
        assert!(matches!(m.island(), Island::Acting { step: 2, of: Some(3), .. }), "{:?}", m.island());
        // a plan that runs past its own promise never shows "4 of 3"
        m.on_report(&fired(Command::Key { combo: "a".into() }), t0);
        m.on_report(&fired(Command::Key { combo: "b".into() }), t0);
        assert!(matches!(m.island(), Island::Acting { step: 3, of: Some(3), .. }));
        // and the next typed command starts from scratch
        m.on_report(&fired(Command::Done), t0);
        m.on_event(&Event::SpeechFinal { utterance: 2, text: "scroll".into() }, t0);
        m.on_report(&fired(Command::Key { combo: "c".into() }), t0);
        assert!(matches!(m.island(), Island::Acting { step: 1, of: None, .. }), "{:?}", m.island());
    }

    #[test]
    fn the_bar_opens_closes_and_gives_a_second_esc_a_short_window() {
        let t0 = Instant::now();
        let mut m = OverlayModel::new();
        m.open_bar();
        assert!(m.bar_active());
        m.begin_close_bar(t0);
        assert_eq!(m.island(), &Island::Bar { closing: true });
        assert!(m.bar_active(), "keys stay held for the second Esc");
        assert!(!m.tick(t0 + ESC_WINDOW / 2));
        assert!(m.tick(t0 + ESC_WINDOW));
        assert!(!m.bar_active());
        assert_eq!(m.island(), &Island::Hidden);
    }

    #[test]
    fn undo_results_show_a_note_that_goes_quiet() {
        let t0 = Instant::now();
        let mut m = OverlayModel::new();
        m.on_report(
            &Report { generation: Gen(1), kind: ReportKind::UndoRefused { why: "the note changed since; left as it is".into() } },
            t0,
        );
        assert!(matches!(m.island(), Island::Note { ok: false, text } if text.starts_with("The note")));
        assert!(m.tick(t0 + DONE_HOLD));
        assert_eq!(m.island(), &Island::Hidden);
    }

    #[test]
    fn takeover_pauses_and_resume_clears() {
        let t0 = Instant::now();
        let mut m = OverlayModel::new();
        m.on_notice(&Notice::Paused { generation: Gen(2) }, t0);
        assert_eq!(m.island(), &Island::Paused);
        m.resume();
        assert_eq!(m.island(), &Island::Hidden);
    }
}
