//! Reads the real frontmost app. Run by hand:
//! `cargo test -p osd-host-mac --test live -- --ignored --nocapture`
//!
//! Needs Accessibility already granted to the terminal. It never prompts and opens no window.

#![cfg(target_os = "macos")]

use osd_host_mac::{MacHost, perm};
use osd_protocol::{Command, ElementRef, Host};
use std::time::{Duration, Instant};

/// In CI (`OSD_REQUIRE_AX=1`) a missing permission is a failure, not a skip.
fn missing_accessibility() -> bool {
    let p = perm::check();
    println!("permissions: {p:?}");
    if p.accessibility {
        return false;
    }
    assert!(std::env::var_os("OSD_REQUIRE_AX").is_none(), "Accessibility is not granted and OSD_REQUIRE_AX is set");
    eprintln!("SKIPPED: Accessibility is not granted to this process, so there is nothing to read.");
    true
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "reads the live desktop; needs Accessibility granted"]
async fn reads_the_frontmost_scene() {
    if missing_accessibility() {
        return;
    }
    let host = MacHost::new();
    let first = host.scene().await.expect("scene");
    let mut times = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let s = host.scene().await.expect("scene");
        times.push((t.elapsed().as_millis(), s.len()));
    }
    println!("first scene: {} elements, revision {}", first.len(), first.revision);
    println!("repeat reads (ms, elements): {times:?}");
    println!("{}", first.render().lines().take(25).collect::<Vec<_>>().join("\n"));
    assert!(!first.is_empty());
    assert_eq!(first.elements[0].role, "window");
}

/// Opens TextEdit on a scratch file, types through the host and reads the value back.
/// Opens a window, so it runs only when `OSD_LIVE_ACT=1` (set in CI, never on a dev Mac).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens TextEdit; CI only"]
async fn types_into_textedit_and_reads_it_back() {
    if std::env::var_os("OSD_LIVE_ACT").is_none() {
        eprintln!("SKIPPED: set OSD_LIVE_ACT=1 to let this test open TextEdit.");
        return;
    }
    if missing_accessibility() {
        return;
    }
    let file = std::env::temp_dir().join("osd-live-act.txt");
    std::fs::write(&file, "").expect("scratch file");
    let st = std::process::Command::new("open").args(["-a", "TextEdit"]).arg(&file).status().expect("open");
    assert!(st.success());

    let host = MacHost::new();
    let mut target: Option<ElementRef> = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let s = match host.scene().await {
            Ok(s) => s,
            Err(e) => {
                println!("scene not ready yet: {e}");
                continue;
            }
        };
        if let Some(w) = s.elements.first() {
            println!("front: {} {:?} ({} elements)", w.role, w.name, s.len());
        }
        if s.elements.first().is_some_and(|w| w.name.contains("TextEdit") || w.name.contains("osd-live-act")) {
            target = s.elements.iter().find(|e| e.role == "textfield").map(|e| e.id.clone());
            if target.is_some() {
                println!("{}", s.render().lines().take(15).collect::<Vec<_>>().join("\n"));
                break;
            }
        }
    }
    let target = target.expect("a TextEdit text area in the scene");

    let text = "hello from openskydive";
    let t = Instant::now();
    let r = host.act(Command::Type { target: target.clone(), text: text.into() }).await.expect("act");
    println!("type took {} ms: {r:?}", t.elapsed().as_millis());
    assert!(r.ok, "type failed: {r:?}");

    let s = host.scene().await.expect("scene");
    let value = s.elements.iter().find(|e| e.id == target).and_then(|e| e.value.clone()).unwrap_or_default();
    println!("value read back: {value:?}");
    assert!(value.contains(text), "typed text not found in the field");

    let r = host.act(Command::Key { combo: "cmd+a".into() }).await.expect("key");
    assert!(r.ok, "key failed: {r:?}");
}
