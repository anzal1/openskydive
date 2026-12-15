//! The same views on a flat canvas, so headless renders (`--snap`) can be laid beside the HTML spec.
//! Nothing here runs on a real desktop.

use crate::model::{Island, OverlayModel, Ring, RingTone, Transcript};
use crate::theme::*;
use crate::view::{OverlayState, view};
use osd_protocol::Bounds;
use rune::AppSpec;
use std::time::Duration;

/// The spec page's canvas.
const CANVAS: u32 = 0xfafafa;

pub fn listening() -> Island {
    let mut t = Transcript::default();
    t.revise("email Sam");
    t.revise("email Priya that the demo works");
    t.revise("email Priya that the demo works and we");
    Island::Listening { transcript: t }
}

pub fn acting() -> Island {
    Island::Acting { title: "Writing the message".into(), step: 2, of: Some(3) }
}

pub fn waiting() -> Island {
    Island::Waiting {
        title: "Email to Priya Sharma".into(),
        detail: Some("Demo works \u{b7} The demo works end to end. We ship\u{2026}".into()),
        initials: "PS".into(),
        total: Duration::from_secs(5),
        remaining: Duration::from_millis(2900),
    }
}

pub fn done() -> Island {
    Island::Done { title: "Sent to Priya".into(), elapsed: Some(Duration::from_millis(1900)) }
}

pub fn ring() -> Ring {
    Ring { rect: Bounds { x: 60.0, y: 52.0, w: 74.0, h: 34.0 }, tone: RingTone::Waiting, label: "Waiting on you".into() }
}

fn state(island: Island, ring: Option<Ring>) -> OverlayState {
    let mut s = OverlayState::silent();
    s.model = OverlayModel::new();
    s.model.show(island, ring);
    s.backdrop = Some(hex(CANVAS));
    s.carries_island = true;
    s.wave_frozen = true;
    s
}

/// `--scene listening|acting|waiting|done|paused|ring|ring-acting` with `--size 520x140 --scale 3`.
pub fn spec() -> AppSpec<OverlayState> {
    AppSpec {
        fonts: FONTS,
        families: FAMILIES,
        scenes: &[
            ("listening", |s| *s = state(listening(), None)),
            ("acting", |s| *s = state(acting(), None)),
            ("waiting", |s| *s = state(waiting(), None)),
            ("done", |s| *s = state(done(), None)),
            ("paused", |s| *s = state(Island::Paused, None)),
            ("ring", |s| {
                *s = state(Island::Hidden, Some(ring()));
                s.carries_island = false;
            }),
            ("ring-acting", |s| {
                let mut r = ring();
                r.tone = RingTone::Acting;
                r.label = "Send".into();
                *s = state(Island::Hidden, Some(r));
                s.carries_island = false;
            }),
        ],
        ..AppSpec::new("openskydive specimen", (520.0, 140.0), || state(listening(), None), view)
    }
}
