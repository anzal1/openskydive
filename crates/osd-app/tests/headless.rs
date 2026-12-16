//! The acceptance path: a typed sentence runs end to end with no window.

use osd_app::fake::{parse_script, script_brain, script_host};
use osd_app::input::AppCommand;
use osd_app::{drive, run_headless};
use osd_protocol::{Command, ElementRef};
use tokio::sync::mpsc;

fn fast() -> osd_core::Config {
    osd_core::Config { intent_dwell: std::time::Duration::from_millis(20), ..osd_core::Config::default() }
}

#[tokio::test]
async fn open_notes_and_type_hello_runs_in_order() {
    let steps = parse_script("open notes and type hello");
    let out = run_headless(script_host(&steps), &script_brain(&steps), fast(), "open notes and type hello").await.unwrap();

    assert_eq!(
        out.actions,
        vec![Command::Open { app: "Notes".into() }, Command::Type { target: ElementRef::new("e2"), text: "hello".into() }]
    );

    let lanes: Vec<String> = out.entries.iter().map(|e| format!("{} {}", e.lane, e.text)).collect();
    let at = |needle: &str| lanes.iter().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("no `{needle}` in {lanes:#?}"));
    // input, then pass 0, open, replan, pass 1, outline on the field, type, timing
    assert!(at("final transcript") < at("pass 0"));
    assert!(at("act open Notes") < at("done open Notes"));
    assert!(at("done open Notes") < at("replan"));
    assert!(at("replan") < at("pass 1"));
    assert!(at("pass 1") < at("intent: outline #e2"));
    assert!(at("intent: outline #e2") < at("act type #e2"));
    assert!(at("act type #e2") < at("timing"));
    assert!(out.entries.windows(2).all(|w| w[0].at <= w[1].at), "timeline is in time order");
}

#[tokio::test]
async fn a_target_that_never_appears_is_dropped_not_injected() {
    let steps = parse_script("type hi");
    let host = script_host(&steps);
    let probe = host.clone();
    let (tx, rx) = mpsc::unbounded_channel();
    tx.send(AppCommand::Type("type hi".into())).unwrap();
    tx.send(AppCommand::Confirm).unwrap(); // noted, not an error
    tx.send(AppCommand::Undo).unwrap();
    tx.send(AppCommand::Quit).unwrap();
    drive(host, &script_brain(&steps), fast(), None, rx).await.unwrap();
    // the scripted reply types into e2, which the fake desktop only has after an app opens: the
    // controller drops the stale target instead of acting, so nothing was injected blind.
    assert!(probe.completed().is_empty());
}

#[tokio::test]
async fn the_live_loop_acts_on_a_typed_command() {
    let steps = parse_script("open notes and type hello");
    let host = script_host(&steps);
    let probe = host.clone();
    let (tx, rx) = mpsc::unbounded_channel();
    tx.send(AppCommand::Type("open notes and type hello".into())).unwrap();
    drop(tx); // closing the channel ends the loop after the plan settles
    drive(host, &script_brain(&steps), fast(), None, rx).await.unwrap();
    assert_eq!(probe.completed().len(), 2, "open then type: {:?}", probe.completed());
}
