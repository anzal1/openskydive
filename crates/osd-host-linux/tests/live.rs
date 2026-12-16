//! Live test against a real GTK desktop. Needs Linux, a display, a session bus and AT-SPI, so it is
//! `#[ignore]`d. Run it in Docker with `dev/run-live.sh`.

#![cfg(target_os = "linux")]

use osd_host_linux::LinuxHost;
use osd_protocol::{Command, Effect, ElementRef, Event, Host, Scene};
use std::time::{Duration, Instant};

async fn wait_for_app(host: &LinuxHost, app: &str, secs: u64) -> Scene {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        match host.scene().await {
            Ok(s) if s.elements.first().is_some_and(|w| w.role == "window" && w.app.to_lowercase().contains(app)) && s.len() > 3 => {
                return s;
            }
            other if Instant::now() > end => panic!("{app} never showed up in the scene: {:?}", other.map(|s| s.render())),
            _ => tokio::time::sleep(Duration::from_millis(250)).await,
        }
    }
}

fn find(scene: &Scene, role: &str, name: &str) -> ElementRef {
    scene
        .elements
        .iter()
        .find(|e| e.role == role && e.name == name)
        .unwrap_or_else(|| panic!("no {role} \"{name}\" in:\n{}", scene.render()))
        .id
        .clone()
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[tokio::test]
#[ignore = "needs a Linux desktop: run dev/run-live.sh"]
async fn reads_a_gtk_window_clicks_a_button_and_types() {
    LinuxHost::enable_session_accessibility().await.unwrap();
    let host = LinuxHost::new();
    let mut events = host.events();

    // 1. Read the real scene of GNOME Calculator (GTK 4).
    let scene = wait_for_app(&host, "calculator", 40).await;
    println!("\n=== scene of {} ({} elements) ===\n{}\n", scene.elements[0].app, scene.len(), scene.render());
    if let Ok(dir) = std::env::var("OSD_DUMP_DIR") {
        let cap = host.capture().await.unwrap();
        std::fs::write(format!("{dir}/calculator-capture.json"), serde_json::to_string_pretty(&cap).unwrap()).unwrap();
    }

    // 2. How long does a scene take? Warm, 30 reads.
    let mut ms = Vec::new();
    for _ in 0..30 {
        let t = Instant::now();
        let s = host.scene().await.unwrap();
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(s.len() > 3);
    }
    let (min, max) = (ms.iter().cloned().fold(f64::MAX, f64::min), ms.iter().cloned().fold(0.0, f64::max));
    println!(
        "SCENE TIMING calculator: {} elements, min {min:.1} ms, median {:.1} ms, max {max:.1} ms (30 reads)",
        scene.len(),
        median(&mut ms)
    );

    // 3. Click: 2 + 2, then read the result back from the display.
    let scene = host.scene().await.unwrap();
    let display = |s: &Scene| s.elements.iter().find(|e| e.flags.editable).and_then(|e| e.value.clone()).unwrap_or_default();
    let mut expect = String::new();
    for key in ["2", "+", "2"] {
        let id = find(&scene, "button", key);
        let t = Instant::now();
        let r = host.act(Command::Click { target: id }).await.unwrap();
        let acted = t.elapsed().as_secs_f64() * 1000.0;
        println!("click \"{key}\": ok={} effect={:?} act took {acted:.1} ms {:?}", r.ok, r.effect, r.error);
        assert!(r.ok, "{:?}", r.error);
        expect.push_str(key);
        // How long until the app shows it?
        let start = Instant::now();
        let mut shown = String::new();
        while start.elapsed() < Duration::from_secs(3) {
            shown = display(&host.scene().await.unwrap());
            if shown.replace(' ', "") == expect {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        println!("  display {shown:?} after {:.0} ms more", start.elapsed().as_secs_f64() * 1000.0);
    }
    let shown = display(&host.scene().await.unwrap());
    println!("display after clicking 2 + 2: {shown:?}");
    assert_eq!(shown.replace(' ', ""), "2+2", "display is {shown:?}");

    // 4. Open gedit through its .desktop file, and type into its text area through EditableText.
    let t = Instant::now();
    let r = host.act(Command::Open { app: "gedit".into() }).await.unwrap();
    println!("open gedit: ok={} effect={:?} in {:.0} ms {:?}", r.ok, r.effect, t.elapsed().as_secs_f64() * 1000.0, r.error);
    assert!(r.ok, "{:?}", r.error);
    let scene = wait_for_app(&host, "gedit", 30).await;
    println!("\n=== gedit scene ({} elements) ===\n{}\n", scene.len(), scene.render());
    let area =
        scene.elements.iter().find(|e| e.flags.editable && e.role == "textfield").expect("gedit has an editable text area").id.clone();
    let t = Instant::now();
    let r = host.act(Command::Type { target: area.clone(), text: "hello from openskydive".into() }).await.unwrap();
    println!("type: ok={} effect={:?} in {:.1} ms {:?}", r.ok, r.effect, t.elapsed().as_secs_f64() * 1000.0, r.error);
    assert!(r.ok, "{:?}", r.error);
    let after = host.scene().await.unwrap();
    let value = after.get(&area).and_then(|e| e.value.clone()).unwrap_or_default();
    println!("text area now: {value:?}");
    assert_eq!(value, "hello from openskydive");

    // 5. The XTest fallback: select all and delete with real key events, then type with them too.
    host.act(Command::Click { target: area.clone() }).await.unwrap();
    for combo in ["ctrl+a", "delete"] {
        let r = host.act(Command::Key { combo: combo.into() }).await.unwrap();
        println!("key {combo}: ok={} effect={:?} {:?}", r.ok, r.effect, r.error);
        assert!(r.ok, "{:?}", r.error);
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    let after = host.scene().await.unwrap();
    let value = after.get(&area).and_then(|e| e.value.clone()).unwrap_or_default();
    println!("after XTest ctrl+a, delete: {value:?}");
    assert_eq!(value, "", "XTest key events reached gedit");

    // 6. Events: scene changes arrived, and our own XTest input was not mistaken for the user's.
    let mut scene_changes = 0;
    let mut user_inputs = 0;
    while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
        match ev {
            Event::SceneChanged { .. } => scene_changes += 1,
            Event::UserInput { .. } => user_inputs += 1,
            _ => {}
        }
    }
    println!("events: {scene_changes} scene changes, {user_inputs} user input events (our own XTest input must not count)");
    assert!(scene_changes > 0, "no scene change events arrived");
    assert_eq!(user_inputs, 0, "our own synthetic input was reported as the user taking over");

    // 7. No effect for a no-op, and Done is fine.
    let r = host.act(Command::Done).await.unwrap();
    assert!(r.ok && r.effect == Effect::None);
}
