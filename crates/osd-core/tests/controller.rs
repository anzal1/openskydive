use osd_brain::{FakeBrain, Reply};
use osd_core::testing::FakeHost;
use osd_core::{Config, Controller, DefaultPolicy, Policy, PolicyError, ReportKind, Request, Verdict};
use osd_protocol::{Bounds, Command, Effect, Element, ElementRef, Event, Flags, Notice, Risk, Scene};
use std::time::Duration;
use tokio::sync::broadcast::Receiver;
use tokio::time::sleep;

const MS: fn(u64) -> Duration = Duration::from_millis;

fn el(id: &str, role: &str, name: &str, app: &str) -> Element {
    Element {
        id: ElementRef::new(id),
        role: role.into(),
        name: name.into(),
        value: None,
        app: app.into(),
        bounds: Bounds::default(),
        flags: Flags::default(),
        risk: Risk::None,
    }
}

fn compose() -> Scene {
    let mut to = el("e1", "textfield", "To", "Mail");
    to.flags.editable = true;
    let mut send = el("e2", "button", "Send", "Mail");
    send.risk = Risk::Send;
    Scene { revision: 1, elements: vec![to, send, el("e3", "dock_item", "Mail", "Dock")] }
}

fn cfg() -> Config {
    Config { spec_min_words: 2, intent_dwell: Duration::ZERO, ..Config::default() }
}

fn click(id: &str) -> Command {
    Command::Click { target: ElementRef::new(id) }
}

fn type_(id: &str, text: &str) -> Command {
    Command::Type { target: ElementRef::new(id), text: text.into() }
}

fn partial(text: &str) -> Event {
    Event::SpeechPartial { utterance: 1, text: text.into() }
}

fn fin(text: &str) -> Event {
    Event::SpeechFinal { utterance: 1, text: text.into() }
}

fn drain(rx: &mut Receiver<osd_core::Report>) -> Vec<ReportKind> {
    std::iter::from_fn(|| rx.try_recv().ok()).map(|r| r.kind).collect()
}

#[tokio::test(start_paused = true)]
async fn correction_bumps_the_generation_and_the_stale_plan_never_acts() {
    // "email Sam" is being planned when the user corrects herself: "Sam, no, Priya".
    let brain = FakeBrain::new(vec![
        Reply::new().line(300, r#"type #e1 "Sam""#),
        Reply::new().line(300, r#"type #e1 "Sam""#),
        Reply::new().line(100, r#"type #e1 "Priya""#),
    ]);
    let host = FakeHost::new(compose());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    let mut rx = ctl.subscribe();

    ctl.handle(partial("email Sam")).await;
    sleep(MS(400)).await; // speculation started at 250 ms; its reply is due at 550 ms
    ctl.handle(partial("email Sam, no, Priya")).await;
    sleep(MS(300)).await;
    ctl.handle(fin("email Sam, no, Priya")).await;
    ctl.settle().await;
    sleep(MS(2000)).await;

    assert_eq!(host.completed(), vec![type_("e1", "Priya")], "Sam was typed or Priya was not");
    assert_eq!(drain(&mut rx).iter().filter(|k| matches!(k, ReportKind::Fired { .. })).count(), 1);
    assert_eq!(ctl.generation().0, 3);
}

#[tokio::test(start_paused = true)]
async fn user_takeover_cancels_the_action_in_flight() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, r#"type #e1 "a long message the agent is still typing""#)]);
    let host = FakeHost::new(compose()).act_delay(MS(500));
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    let mut rx = ctl.subscribe();

    ctl.handle(fin("write Sam a note")).await;
    sleep(MS(100)).await;
    assert_eq!(host.started().len(), 1, "the agent was typing");
    ctl.handle(Event::UserInput { t_ms: 100 }).await;
    sleep(MS(2000)).await;

    assert!(host.completed().is_empty(), "the typing finished after the user took over");
    assert!(ctl.is_paused());
    assert!(host.notices().iter().any(|n| matches!(n, Notice::Paused { .. })));
    let takeover = drain(&mut rx).into_iter().find_map(|k| if let ReportKind::Takeover { elapsed } = k { Some(elapsed) } else { None });
    assert!(takeover.unwrap() < MS(20), "takeover must be near instant");
}

async fn send_scenario(cancel: bool) -> FakeHost {
    let brain = FakeBrain::new(vec![Reply::new().line(0, "click #e2")]);
    let host = FakeHost::new(compose());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    ctl.handle(fin("send it")).await;
    sleep(MS(1000)).await;
    assert!(matches!(host.notices().last(), Some(Notice::Staged { countdown_ms: 2000, summary, .. }) if summary.contains("send")));
    assert!(host.completed().is_empty(), "a risky action fired before its countdown ended");
    if cancel {
        ctl.handle(partial("no")).await; // "no" alone is a stop
    }
    sleep(MS(5000)).await;
    host
}

#[tokio::test(start_paused = true)]
async fn staged_send_is_cancelled_by_saying_no() {
    let host = send_scenario(true).await;
    assert!(host.completed().is_empty());
    assert!(matches!(host.notices().last(), Some(Notice::Unstaged { .. })));
}

#[tokio::test(start_paused = true)]
async fn staged_send_fires_when_nobody_cancels() {
    let host = send_scenario(false).await;
    assert_eq!(host.completed(), vec![click("e2")]);
}

#[tokio::test(start_paused = true)]
async fn speculation_refuses_risky_steps_but_runs_safe_ones() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, "click #e2").line(0, "key cmd+return").line(0, "open Mail")]);
    let host = FakeHost::new(compose());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    let mut rx = ctl.subscribe();

    ctl.handle(partial("send the mail to Sam")).await; // still talking
    sleep(MS(1000)).await;

    assert_eq!(host.completed(), vec![Command::Open { app: "Mail".into() }]);
    let held = drain(&mut rx).into_iter().filter(|k| matches!(k, ReportKind::Held { .. })).count();
    assert_eq!(held, 2, "the send click and the key press");
    assert!(!host.notices().iter().any(|n| matches!(n, Notice::Staged { .. })), "speculation must not even stage a send");
}

#[tokio::test(start_paused = true)]
async fn opening_an_app_drops_the_rest_of_the_reply_and_replans_on_a_scene_diff() {
    let mail_open = Scene { revision: 2, elements: compose().elements.into_iter().filter(|e| e.id.as_str() != "e3").collect() };
    let host = FakeHost::new(compose()).on_act(click("e3"), Effect::AppOpened, Some(mail_open));
    // The first reply was written against the old screen: its second line must never run.
    let brain = FakeBrain::persistent(vec![
        Reply::new().line(0, "click #e3").line(0, "click #e2"),
        Reply::new().line(0, r#"type #e1 "Sam""#).line(0, "done"),
    ]);
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();

    ctl.handle(fin("email Sam")).await;
    ctl.settle().await;

    assert_eq!(host.completed(), vec![click("e3"), type_("e1", "Sam")]);
    let turns = brain.turns();
    assert_eq!(turns.len(), 2);
    // cache-friendly order: scene, then history, then the ask
    let (scene_at, said_at) = (turns[0].find("#e3 dock_item").unwrap(), turns[0].find("User said").unwrap());
    assert!(scene_at < said_at);
    // the second turn carries only what changed
    assert!(turns[1].starts_with("Screen changes since rev 1, now rev 2"), "{}", turns[1]);
    assert!(turns[1].contains("- #e3") && !turns[1].contains("dock_item") && turns[1].contains("Done so far: click #e3"));
}

struct Broken;
impl Policy for Broken {
    fn check(&self, _: &Request<'_>) -> Result<Verdict, PolicyError> {
        Err(PolicyError("rule failed to evaluate".into()))
    }
}

#[tokio::test(start_paused = true)]
async fn a_policy_error_holds_and_never_falls_through_to_allow() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, r#"type #e1 "Sam""#).line(0, "open Mail")]);
    let host = FakeHost::new(compose());
    let ctl = Controller::start_with_policy(host.clone(), &brain, cfg(), Box::new(Broken)).await.unwrap();
    let mut rx = ctl.subscribe();
    ctl.handle(fin("email Sam")).await;
    ctl.settle().await;
    assert!(host.completed().is_empty());
    assert!(drain(&mut rx).iter().any(|k| matches!(k, ReportKind::Held { reason, .. } if reason.contains("rule failed"))));
    let _ = DefaultPolicy; // the default policy stays public for hosts that wrap it
}

#[tokio::test(start_paused = true)]
async fn reflexes_run_locally_without_asking_the_brain() {
    let brain = FakeBrain::new(vec![]);
    let host = FakeHost::new(compose()).with_reflex("open mail", click("e3"));
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    ctl.handle(partial("Open mail")).await;
    sleep(MS(50)).await;
    ctl.handle(fin("Open mail.")).await;
    ctl.settle().await;
    sleep(MS(500)).await;
    assert_eq!(host.completed(), vec![click("e3")]);
    assert!(brain.turns().is_empty(), "a reflex must not call the model");
}

fn notes() -> Scene {
    let mut body = el("e2", "textarea", "Note body", "Notes");
    body.flags.editable = true;
    body.value = Some("old text".into());
    Scene { revision: 1, elements: vec![body] }
}

fn scroll(dx: i32, dy: i32) -> Command {
    Command::Scroll { target: None, dx, dy }
}

#[tokio::test(start_paused = true)]
async fn scroll_line_reaches_the_host_and_is_allowed_while_speculating() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, "scroll down 5"), Reply::new().line(0, "scroll down 5")]);
    let host = FakeHost::new(notes());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    ctl.handle(partial("scroll down a bit please")).await;
    sleep(MS(600)).await;
    assert_eq!(host.completed(), vec![scroll(0, 5)], "scrolling is reversible navigation and may start on partial speech");
}

#[tokio::test(start_paused = true)]
async fn plan_line_gives_the_step_total_to_reports_and_the_host() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, "plan 3").line(0, r#"type #e2 "hi""#).line(0, "done")]);
    let host = FakeHost::new(notes());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    let mut rx = ctl.subscribe();
    ctl.handle(fin("write hi")).await;
    ctl.settle().await;
    assert!(drain(&mut rx).contains(&ReportKind::Plan { total: 3 }));
    assert!(host.notices().iter().any(|n| matches!(n, Notice::Plan { total: 3, .. })));
}

#[tokio::test(start_paused = true)]
async fn staged_notice_carries_the_risk() {
    let host = send_scenario(true).await;
    assert!(host.notices().iter().any(|n| matches!(n, Notice::Staged { risk: Risk::Send, .. })));
}

#[tokio::test(start_paused = true)]
async fn confirm_fires_a_staged_action_before_its_countdown_ends() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, "click #e2")]);
    let host = FakeHost::new(compose());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    let mut rx = ctl.subscribe();
    assert!(!ctl.confirm(), "nothing staged yet: confirm does nothing");
    ctl.handle(fin("send it")).await;
    sleep(MS(500)).await; // staged, 1.5 s of the 2 s countdown still to run
    assert!(host.completed().is_empty());
    assert!(ctl.confirm());
    sleep(MS(50)).await;
    assert_eq!(host.completed(), vec![click("e2")], "confirm must not wait out the countdown");
    assert!(drain(&mut rx).contains(&ReportKind::Confirmed));
    assert!(!ctl.confirm(), "a second confirm has nothing to confirm");
}

#[tokio::test(start_paused = true)]
async fn undo_puts_the_old_value_back_when_the_field_is_unchanged() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, r#"type #e2 "hello""#)]);
    let host = FakeHost::new(notes());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    let mut rx = ctl.subscribe();
    ctl.handle(fin("write hello")).await;
    ctl.settle().await;
    assert_eq!(ctl.undoable(), 1);
    assert!(ctl.undo().await);
    assert_eq!(host.completed(), vec![type_("e2", "hello"), type_("e2", "old text")]);
    assert!(drain(&mut rx).iter().any(|k| matches!(k, ReportKind::Undone { command } if *command == type_("e2", "hello"))));
    assert!(!ctl.undo().await, "the journal is empty now");
}

#[tokio::test(start_paused = true)]
async fn undo_refuses_when_someone_changed_the_field_since() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, r#"type #e2 "hello""#)]);
    let host = FakeHost::new(notes());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    let mut rx = ctl.subscribe();
    ctl.handle(fin("write hello")).await;
    ctl.settle().await;
    // the user kept typing after the agent
    let mut scene = notes();
    scene.revision = 2;
    scene.elements[0].value = Some("hello and my own words".into());
    host.set_scene(scene);

    assert!(!ctl.undo().await);
    assert_eq!(host.completed(), vec![type_("e2", "hello")], "nothing may be written over the user's text");
    let why = drain(&mut rx).into_iter().find_map(|k| if let ReportKind::UndoRefused { why } = k { Some(why) } else { None });
    assert!(why.unwrap().contains("changed since"));
}

#[tokio::test(start_paused = true)]
async fn undo_refuses_when_the_field_is_gone_and_for_actions_with_no_inverse() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, "click #e3").line(0, r#"type #e1 "Sam""#)]);
    let host = FakeHost::new(compose());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    let mut rx = ctl.subscribe();
    ctl.handle(fin("open mail and write Sam")).await;
    ctl.settle().await;
    assert_eq!(ctl.undoable(), 1, "a click is not journalled, the typing is");
    host.set_scene(Scene { revision: 2, elements: vec![el("e3", "dock_item", "Mail", "Dock")] });
    assert!(!ctl.undo().await);
    let why = drain(&mut rx).into_iter().find_map(|k| if let ReportKind::UndoRefused { why } = k { Some(why) } else { None });
    assert!(why.unwrap().contains("no longer on screen"));
}

#[tokio::test(start_paused = true)]
async fn undo_of_a_scroll_scrolls_back() {
    let brain = FakeBrain::new(vec![Reply::new().line(0, "scroll down 4")]);
    let host = FakeHost::new(notes());
    let ctl = Controller::start(host.clone(), &brain, cfg()).await.unwrap();
    ctl.handle(fin("scroll down")).await;
    ctl.settle().await;
    assert!(ctl.undo().await);
    assert_eq!(host.completed(), vec![scroll(0, 4), scroll(0, -4)]);
}
