//! Drives real Notepad through the host. Run on a Windows desktop:
//! `cargo test -p osd-host-windows --test live -- --ignored --nocapture`
//!
//! It opens Notepad, reads the scene, types, reads the text back, and prints scene timing and the
//! element count. It is how the GitHub `windows-latest` runner proves the host works for real.

#![cfg(windows)]

use osd_host_windows::{WindowsHost, make_process_dpi_aware};
use osd_protocol::{Command, Event, Host, Scene};
use std::time::{Duration, Instant};

const TEXT: &str = "openskydive was here: héllo wörld 你好";

fn editor(scene: &Scene) -> Option<&osd_protocol::Element> {
    scene.elements.iter().find(|e| e.role == "textfield" && e.flags.editable && !e.flags.secure)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "drives a real desktop: opens Notepad"]
async fn notepad_scene_type_and_read_back() {
    make_process_dpi_aware();
    let host = WindowsHost::new();
    let mut events = host.events();

    // Open: switch to Notepad or start it, and wait for it to be in front.
    let opened = host.act(Command::Open { app: "notepad".into() }).await.expect("open");
    println!("open notepad: {opened:?}");
    assert!(opened.ok, "{opened:?}");

    // The window can take a moment to expose its editor; retry the scene read.
    let start = Instant::now();
    let mut scene = host.scene().await.expect("scene");
    while editor(&scene).is_none() && start.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        scene = host.scene().await.expect("scene");
    }
    println!("first scene: {} elements, revision {}", scene.len(), scene.revision);
    println!("{}", scene.render().lines().take(30).collect::<Vec<_>>().join("\n"));
    assert_eq!(scene.elements[0].role, "window");
    assert!(scene.elements[0].app.to_lowercase().contains("notepad"), "front app is {:?}", scene.elements[0].app);
    let field = editor(&scene).expect("an editable text field in Notepad").clone();

    // Timing: repeat reads once warm.
    let mut times = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        let s = host.scene().await.expect("scene");
        times.push((t.elapsed().as_millis(), s.len()));
    }
    let mut ms: Vec<u128> = times.iter().map(|t| t.0).collect();
    ms.sort_unstable();
    println!("scene() over 10 warm reads: median {} ms, max {} ms, {} elements", ms[ms.len() / 2], ms[ms.len() - 1], times[0].1);
    println!("repeat reads (ms, elements): {times:?}");

    // Type, then read it back from a fresh scene.
    let typed = host.act(Command::Type { target: field.id.clone(), text: TEXT.into() }).await.expect("type");
    println!("type: {typed:?}");
    assert!(typed.ok, "{typed:?}");
    let scene = host.scene().await.expect("scene after typing");
    let after = editor(&scene).expect("editor still there");
    println!("value after typing: {:?}", after.value);
    assert_eq!(after.value.as_deref().map(str::trim_end), Some(TEXT), "read back what was typed");

    // A key combo goes through SendInput, which is the path the takeover hooks must ignore.
    let key = host.act(Command::Key { combo: "ctrl+a".into() }).await.expect("key");
    assert!(key.ok, "{key:?}");
    let scrolled = host.act(Command::Scroll { target: None, dx: 0, dy: 3 }).await.expect("scroll");
    assert!(scrolled.ok, "{scrolled:?}");

    // Our own injected input must not look like the user taking over.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut seen = Vec::new();
    while let Ok(ev) = events.try_recv() {
        seen.push(ev);
    }
    let changes = seen.iter().filter(|e| matches!(e, Event::SceneChanged { .. })).count();
    let takeovers = seen.iter().filter(|e| matches!(e, Event::UserInput { .. })).count();
    println!("events: {changes} scene changes, {takeovers} user input");
    assert_eq!(takeovers, 0, "own input is marked and ignored: {seen:?}");
    assert!(changes > 0, "focus and window changes arrive as SceneChanged");

    // Leave nothing behind. Notepad may ask to save; killing it avoids the dialog.
    let _ = std::process::Command::new("taskkill").args(["/IM", "notepad.exe", "/F"]).output();
}
