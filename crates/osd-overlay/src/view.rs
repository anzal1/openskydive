//! The island and the target ring as Rune elements. Everything here is a pure function of
//! [`OverlayState`]; the numbers come from `docs/design/overlay.html`.

use crate::model::{Island, OverlayModel, Piece, Ring, RingTone};
use crate::theme::*;
use osd_protocol::Risk;
use rune::{Anim, BackdropBlur, Color, Curve, Cx, El, Icon, Shadow, Span, TextEdit, Transition, col, el, icon, row, text, text_input};
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

/// What the user pressed on the island, or typed into its command bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Cancel the staged action (Esc).
    Cancel,
    /// Skip the countdown and go ahead (Return).
    SendNow,
    Undo,
    Resume,
    /// Return in the command bar: this text is the user's request, as a final transcript.
    Submit(String),
    /// First Esc: the command bar closed. The app may release the keyboard after the window.
    CloseBar,
    /// Esc twice: stop the run.
    StopRun,
}

pub type ActionSink = Arc<dyn Fn(Action) + Send + Sync>;

/// Everything one overlay window draws.
pub struct OverlayState {
    pub model: OverlayModel,
    /// This display's top-left in global points, so a ring given in screen coordinates lands here.
    pub origin: (f32, f32),
    /// Only one display carries the island. Rings show on whichever display holds the element.
    pub carries_island: bool,
    /// Phase of the listening wave, seconds.
    pub wave_t: f32,
    /// Draw the wave at its resting heights (specimens, and reduced motion).
    pub wave_frozen: bool,
    pub on_action: ActionSink,
    /// What is typed in the command bar. Empty again after Return.
    pub bar: TextEdit,
    /// When the last Esc closed the bar, for the double-Esc stop.
    pub esc_at: Option<Instant>,
    /// Mirrors "the bar needs the keyboard" for the thread that hands the keys back.
    pub keys_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// A fixed canvas colour for specimens and headless renders; `None` over the real desktop.
    pub backdrop: Option<Color>,
}

impl OverlayState {
    pub fn new(on_action: ActionSink) -> Self {
        Self {
            model: OverlayModel::new(),
            origin: (0.0, 0.0),
            carries_island: true,
            wave_t: 0.0,
            wave_frozen: false,
            on_action,
            bar: TextEdit::default(),
            esc_at: None,
            keys_flag: None,
            backdrop: None,
        }
    }

    pub fn silent() -> Self {
        Self::new(Arc::new(|_| {}))
    }
}

fn enter() -> Anim {
    Anim::from(Curve::tween(ENTER_S, EASE_OUT))
}
fn exit() -> Anim {
    Anim::from(Curve::tween(EXIT_S, EASE_OUT))
}

fn label(s: impl Into<String>, style: rune::TextStyle, c: Color) -> El {
    text(s.into()).font(style).color(c).nowrap()
}

fn dot(c: Color, halo: f32) -> El {
    el().size(8.0, 8.0).radius(4.0).fill(c).box_shadow(Shadow {
        x: 0.0,
        y: 0.0,
        blur: 0.0,
        spread: 3.0,
        color: c.alpha(halo),
        inset: false,
    })
}

fn kbd(s: &str, on_light: bool) -> El {
    let (fg, bg, ring) = if on_light { (hex(0x555555), black(0.06), black(0.10)) } else { (fg2(), white(0.06), white(0.08)) };
    row()
        .min_w(20.0)
        .h(20.0)
        .px(5.0)
        .radius(5.0)
        .fill(bg)
        .box_shadow(Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: ring, inset: true })
        .center()
        .child(label(s, T_KBD, fg))
}

static CHECK: Icon = Icon {
    name: "osd-check",
    view: 16.0,
    body: r##"<circle cx="8" cy="8" r="7" fill="#45d483"/><path d="M5 8.2l2 2 4-4.4" fill="none" stroke="#0a0a0a" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"##,
};
static PAUSE: Icon = Icon {
    name: "osd-pause",
    view: 14.0,
    body: r##"<rect x="3" y="2.5" width="2.5" height="9" rx="1" fill="#ededed"/><rect x="8.5" y="2.5" width="2.5" height="9" rx="1" fill="#ededed"/>"##,
};

/// The surface every face sits on: one dark material, hairline, top highlight, layered shadow.
fn surface(radius: f32, solid: bool) -> El {
    let shadow = |x, y, blur, spread, color, inset| Shadow { x, y, blur, spread, color, inset };
    col()
        .radius(radius)
        .fill(if solid { island_bg_solid() } else { island_bg() })
        .backdrop_blur(BackdropBlur::new(if solid { 0.0 } else { 24.0 }))
        .box_shadow(shadow(0.0, 0.0, 0.0, 1.0, white(0.08), true))
        .box_shadow(shadow(0.0, 1.0, 0.0, 0.0, white(0.07), true))
        .box_shadow(shadow(0.0, 0.0, 0.0, 1.0, black(0.4), false))
        .box_shadow(shadow(0.0, 2.0, 4.0, 0.0, black(0.12), false))
        .box_shadow(shadow(0.0, 12.0, 32.0, -8.0, black(0.35), false))
}

fn compact_row() -> El {
    row().h(ROW_H).pl(14.0).pr(16.0).gap(10.0).center_y()
}

fn wave(t: f32, still: bool) -> El {
    const H: [f32; 5] = [6.0, 12.0, 16.0, 9.0, 13.0];
    let mut w = row().h(16.0).gap(2.0).center_y();
    for (i, h) in H.iter().enumerate() {
        let k = if still { 1.0 } else { 0.62 + 0.38 * (t * 7.0 + i as f32 * 1.7).sin().abs() };
        w = w.child(el().w(2.5).h(h * k).radius(2.0).fill(fg()));
    }
    w
}

fn transcript(pieces: &[Piece]) -> El {
    let mut s = String::new();
    let mut spans = Vec::new();
    let mut strikes = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        let a = s.len();
        let (word, c, strike) = match p {
            Piece::Said(w) => (w, None, false),
            Piece::Struck(w) => (w, Some(fg3()), true),
            Piece::Fresh(w) => (w, Some(fg3()), false),
        };
        s.push_str(word);
        if let Some(c) = c {
            spans.push(Span::new(a, s.len()).color(c));
        }
        if strike {
            strikes.push((a, s.len(), Some(white(0.45))));
        }
    }
    // The newest words are the ones that matter: when the line is too long the head is cut, not the tail.
    let mut t = text(s).font(T_BODY).color(fg()).truncate_head().shrink().spans(spans);
    if !strikes.is_empty() {
        t = t.strikes(strikes);
    }
    t
}

fn text_button(s: &str, key: &'static str, kbd_s: &str, solid: bool, on: impl Fn(&mut OverlayState) + 'static) -> El {
    let (bg, hover, fg_c) = if solid { (hex(0xededed), hex(0xffffff), ink()) } else { (white(0.08), white(0.12), fg()) };
    row()
        .key(key)
        .grow(1.0)
        .h(36.0)
        .radius(10.0)
        .fill(bg)
        .hover_fill(hover)
        .gap(8.0)
        .center()
        .child(label(s, T_TITLE.lh(20.0), fg_c))
        .child(kbd(kbd_s, solid))
        .press_scale(PRESS_SCALE)
        .press_motion(Anim::from(Curve::tween(PRESS_S, EASE_OUT)), Anim::from(Curve::tween(PRESS_S, EASE_OUT)))
        .hit()
        .on_press(on)
}

fn seconds_left(d: Duration) -> u64 {
    d.as_secs() + u64::from(d.subsec_nanos() > 0)
}

/// What a held action is doing as it goes ahead. The staged notice carries the risk; when a host
/// sent none, fall back to the first word of the summary ("Email to Priya" goes ahead as "Sending").
pub fn head_verb(risk: Risk, title: &str) -> &'static str {
    match risk {
        Risk::Send => return "Sending",
        Risk::Delete => return "Deleting",
        Risk::Pay => return "Paying",
        Risk::None => {}
    }
    match title.split_whitespace().next().unwrap_or("").to_lowercase().as_str() {
        "email" | "send" | "message" | "reply" | "forward" => "Sending",
        "delete" | "remove" | "trash" => "Deleting",
        "pay" | "buy" | "purchase" | "order" => "Paying",
        _ => "Going ahead",
    }
}

fn face(state: &OverlayState, cx: &Cx<OverlayState>) -> Option<(&'static str, El)> {
    let solid = cx.system_reduced_transparency();
    let still = cx.is_reduced_motion();
    let actions = state.on_action.clone();
    Some(match state.model.island() {
        Island::Hidden => return None,
        Island::Listening { transcript: tr } => (
            "listening",
            // Capped at the wide width so a long sentence is cut at its head, not the island grown off-screen.
            surface(R_COMPACT, solid)
                .max_w(WIDE_W)
                .child(compact_row().child(wave(state.wave_t, still || state.wave_frozen)).child(transcript(tr.pieces()))),
        ),
        Island::Acting { title, step, of } => {
            let n = match of {
                Some(of) => format!("{step} of {of}"),
                None => format!("step {step}"),
            };
            (
                "acting",
                surface(R_COMPACT, solid).child(
                    compact_row().child(dot(blue(), 0.22)).child(label(title.clone(), T_TITLE, fg())).child(el().w(2.0)).child(label(
                        n,
                        T_NUM,
                        fg3(),
                    )),
                ),
            )
        }
        Island::Waiting { title, detail, initials, risk, remaining, .. } => {
            let a = actions.clone();
            let b = actions.clone();
            let head = row()
                .px(16.0)
                .pt(14.0)
                .gap(8.0)
                .center_y()
                .child(dot(amber(), 0.2))
                .child(label(format!("{} in {} s", head_verb(*risk, title), seconds_left(*remaining)), T_HEAD, amber()))
                .child(el().grow(1.0))
                .child(label("say \u{201c}no\u{201d} to stop", T_HEAD_R, fg3()));
            let avatar = row().size(36.0, 36.0).radius(18.0).fill(hex(0xd6c8ff)).center().child(label(initials.clone(), T_AVATAR, ink()));
            let mut words = col().gap(2.0).shrink().child(text(title.clone()).font(T_TITLE.lh(18.0)).color(fg()).truncate().shrink());
            if let Some(d) = detail {
                words = words.child(text(d.clone()).font(T_SMALL.lh(17.0)).color(fg2()).truncate().shrink());
            }
            let body = row().px(16.0).pt(12.0).pb(14.0).gap(12.0).center_y().child(avatar).child(words.min_w(0.0));
            let buttons = row()
                .px(12.0)
                .pb(12.0)
                .gap(8.0)
                .child(text_button("Cancel", "cancel", "esc", false, move |_| a(Action::Cancel)))
                .child(text_button("Send now", "send-now", "\u{21b5}", true, move |_| b(Action::SendNow)));
            let frac = state.model.island().drain().unwrap_or(0.0);
            let drain = el().h(2.0).w_full().fill(amber().alpha(0.18)).child(el().h(2.0).w(WIDE_W * frac).fill(amber()));
            ("waiting", surface(R_WIDE, solid).w(WIDE_W).clip_rounded(R_WIDE).child(head).child(body).child(buttons).child(drain))
        }
        Island::Done { title, elapsed } => {
            let a = actions.clone();
            let mut r = compact_row().child(icon(&CHECK, 16.0)).child(label(title.clone(), T_TITLE, fg()));
            if let Some(e) = elapsed {
                r = r.child(label(format!("{:.1} s", e.as_secs_f32()), T_NUM, fg2()));
            }
            r = r.child(el().w(2.0)).child(
                row()
                    .key("undo")
                    .px(8.0)
                    .py(4.0)
                    .radius(6.0)
                    .fill(white(0.08))
                    .hover_fill(white(0.12))
                    .press_scale(PRESS_SCALE)
                    .hit()
                    .on_press(move |_: &mut OverlayState| a(Action::Undo))
                    .child(label("Undo", T_SMALL_MED.lh(20.0), fg())),
            );
            ("done", surface(R_COMPACT, solid).child(r))
        }
        Island::Note { text, ok } => (
            "note",
            surface(R_COMPACT, solid).child(
                compact_row()
                    .child(if *ok { icon(&CHECK, 16.0) } else { dot(amber(), 0.2) })
                    .child(text_label(text.clone(), T_TITLE, fg()).truncate().shrink()),
            ),
        ),
        Island::Bar { closing } => ("bar", bar(state, *closing, solid)),
        Island::Paused => {
            let a = actions.clone();
            (
                "paused",
                surface(R_COMPACT, solid).child(
                    compact_row().child(icon(&PAUSE, 14.0)).child(label("Paused", T_TITLE, fg())).child(el().w(2.0)).child(
                        row()
                            .key("resume")
                            .gap(8.0)
                            .center_y()
                            .hit()
                            .on_press(move |_: &mut OverlayState| a(Action::Resume))
                            .child(label("Resume", T_SMALL, fg3()))
                            .child(kbd("\u{2303} Space", false)),
                    ),
                ),
            )
        }
    })
}

/// A fresh command-bar field holding `text`, caret at the end.
pub fn bar_edit(text: &str, focused: bool) -> TextEdit {
    let mut e = TextEdit::default();
    e.text = text.to_owned();
    e.anchor = text.len();
    e.focus = text.len();
    e.focused = focused;
    e
}

fn text_label(s: impl Into<String>, style: rune::TextStyle, c: Color) -> El {
    text(s.into()).font(style).color(c)
}

static PROMPT: Icon = Icon {
    name: "osd-prompt",
    view: 16.0,
    body: r##"<path d="M5.5 3.5L10 8l-4.5 4.5" fill="none" stroke="#a1a1a1" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"##,
};

/// The typed command bar: the island's own surface with a one-line Geist field. Return sends the
/// text as a final transcript; Esc closes it and a second Esc inside [`crate::model::ESC_WINDOW`]
/// stops the run.
fn bar(state: &OverlayState, closing: bool, solid: bool) -> El {
    let body = if closing {
        row().h(ROW_H + 8.0).px(16.0).gap(10.0).center_y().child(dot(amber(), 0.2)).child(label("Esc again to stop the run", T_TITLE, fg()))
    } else {
        let field = text_input(&state.bar, T_BODY)
            .key("bar-input")
            .single_line()
            .color(fg())
            .placeholder("Tell it what to do", fg3())
            .grow(1.0)
            .min_w(0.0)
            .on_edit(|s: &mut OverlayState| &mut s.bar)
            .on_submit(|s: &mut OverlayState, _| {
                let line = s.bar.text.trim().to_owned();
                if line.is_empty() {
                    return;
                }
                s.bar = TextEdit::default();
                s.esc_at = None;
                s.model.close_bar();
                (s.on_action)(Action::Submit(line));
            });
        let hint = if state.bar.text.trim().is_empty() { kbd("esc", false) } else { kbd("\u{21b5}", false) };
        row().h(ROW_H + 8.0).px(16.0).gap(10.0).center_y().child(icon(&PROMPT, 16.0)).child(field).child(hint)
    };
    surface(R_WIDE, solid).w(WIDE_W).child(body).on_escape(|s: &mut OverlayState, _| {
        let now = Instant::now();
        if s.esc_at.is_some_and(|t| now.saturating_duration_since(t) < crate::model::ESC_WINDOW) {
            s.esc_at = None;
            s.bar = TextEdit::default();
            s.model.close_bar();
            (s.on_action)(Action::StopRun);
        } else {
            s.esc_at = Some(now);
            s.bar = TextEdit::default();
            s.model.begin_close_bar(now);
            (s.on_action)(Action::CloseBar);
        }
    })
}

/// The island, wrapped so each face arrives (scale 0.96 and fade, 180 ms) and leaves (120 ms).
/// Reduced motion keeps only the opacity.
pub fn island(state: &OverlayState, cx: &Cx<OverlayState>) -> El {
    let Some((key, body)) = face(state, cx) else { return el() };
    let t = if cx.is_reduced_motion() { Transition::opacity() } else { Transition::scale(ENTER_SCALE) };
    body.key(key).transition(t).transition_motion(enter(), exit())
}

/// A 2 px ring with a 3 px gap around `ring.rect`, and a small label above it.
pub fn ring(ring: &Ring, origin: (f32, f32)) -> El {
    const GAP: f32 = 3.0;
    const WIDTH: f32 = 2.0;
    const OUT: f32 = GAP + WIDTH;
    let (c, fg_c) = match ring.tone {
        RingTone::Waiting => (amber(), hex(0x2a1b00)),
        RingTone::Acting => (blue(), hex(0x04122b)),
    };
    let r = ring.rect;
    let (w, h) = (r.w + 2.0 * OUT, r.h + 2.0 * OUT);
    let tag = row().h(22.0).px(8.0).radius(6.0).fill(c).center_y().nowrap().pin(None, None, Some(0.0), Some(h + 7.0)).child(label(
        ring.label.clone(),
        T_LABEL,
        fg_c,
    ));
    el().key("ring")
        .pin(Some(r.x - origin.0 - OUT), Some(r.y - origin.1 - OUT), None, None)
        .size(w, h)
        .radius(8.0 + OUT)
        .border(WIDTH, c)
        .transition(Transition::opacity())
        .transition_motion(enter(), exit())
        .child(tag)
}

/// The whole overlay window: transparent, island at the bottom centre, ring where the target is.
pub fn view(state: &OverlayState, cx: &mut Cx<OverlayState>) -> El {
    let mut root = el().w_full().h_full();
    if let Some(c) = state.backdrop {
        root = root.fill(c);
    }
    if let Some(r) = state.model.ring() {
        root = root.child(ring(r, state.origin));
    }
    if state.carries_island {
        root = root.child(col().w_full().h_full().justify_end().items_center().pb(BOTTOM_GAP).child(island(state, cx)));
    }
    root
}
