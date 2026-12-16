//! Cycles the island through its five states over the real desktop, driven by the same protocol
//! values the controller sends (`Event`, `Notice`, `Report`).
//!
//! `cargo run -p osd-overlay --example demo`
//!
//! The overlay is click-through except for its buttons, and is excluded from screen capture.
//! Ctrl-C ends it. For pictures without opening a window use the `specimen` example.

use osd_core::{Report, ReportKind};
use osd_overlay::{Action, OverlayHost};
use osd_protocol::{Bounds, Command, Effect, Element, ElementRef, Event, Flags, Gen, Notice, Risk, Scene};
use std::thread::sleep;
use std::time::{Duration, Instant};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn send_button() -> Element {
    Element {
        id: ElementRef::new("e7"),
        role: "button".into(),
        name: "Send".into(),
        value: None,
        app: "Mail".into(),
        // Screen points. Move this to wherever a real window has its Send button.
        bounds: Bounds { x: 760.0, y: 420.0, w: 74.0, h: 34.0 },
        flags: Flags::default(),
        risk: Risk::Send,
    }
}

fn say(host: &OverlayHost, text: &'static str, final_: bool) {
    host.apply(move |m| {
        let event = if final_ {
            Event::SpeechFinal { utterance: 1, text: text.into() }
        } else {
            Event::SpeechPartial { utterance: 1, text: text.into() }
        };
        m.on_event(&event, Instant::now());
    });
}

fn notice(host: &OverlayHost, n: Notice) {
    host.apply(move |m| m.on_notice(&n, Instant::now()));
}

fn report(host: &OverlayHost, kind: ReportKind) {
    host.apply(move |m| m.on_report(&Report { generation: Gen(1), kind: kind.clone() }, Instant::now()));
}

fn script(host: OverlayHost) {
    let target = ElementRef::new("e7");
    host.apply(|m| m.set_scene(&Scene { revision: 1, elements: vec![send_button()] }));
    loop {
        // Listening, with a correction.
        for (t, wait) in
            [("email", 500), ("email Sam", 600), ("email Priya that the demo", 700), ("email Priya that the demo works and we", 900)]
        {
            say(&host, t, false);
            sleep(ms(wait));
        }
        say(&host, "email Priya that the demo works and we ship Friday", true);
        sleep(ms(700));

        // Acting: blue ring on the field, then the button.
        report(&host, ReportKind::Planning { mode: osd_core::Mode::Final, pass: 1 });
        sleep(ms(500));
        notice(&host, Notice::Intent { generation: Gen(1), target: target.clone() });
        report(&host, ReportKind::Fired { command: Command::Click { target: target.clone() }, effect: Effect::Local });
        sleep(ms(1400));

        // Waiting on you: amber ring, countdown drains, buttons are clickable.
        notice(&host, Notice::Intent { generation: Gen(1), target: target.clone() });
        notice(
            &host,
            Notice::Staged {
                generation: Gen(1),
                summary: "Email to Priya Sharma\nDemo works \u{b7} The demo works end to end. We ship\u{2026}".into(),
                countdown_ms: 3000,
                risk: Risk::Send,
            },
        );
        sleep(ms(3200));

        // Done, with Undo.
        notice(&host, Notice::Unstaged { generation: Gen(1) });
        report(&host, ReportKind::Fired { command: Command::Done, effect: Effect::None });
        sleep(ms(4500));

        // You're driving.
        notice(&host, Notice::Paused { generation: Gen(2) });
        sleep(ms(2500));
        host.apply(|m| m.resume());
        sleep(ms(1500));
    }
}

fn main() {
    osd_overlay::run(
        |action: Action| eprintln!("island button: {action:?}"),
        |host| {
            eprintln!("capture-exclusion window numbers (once registered): {:?}", host.window_numbers());
            std::thread::spawn(move || script(host));
        },
    );
}
