//! Reads the real frontmost app. Run by hand:
//! `cargo test -p osd-host-mac --test live -- --ignored --nocapture`
//!
//! Needs Accessibility already granted to the terminal. It never prompts and opens no window.

#![cfg(target_os = "macos")]

use osd_host_mac::{MacHost, perm};
use osd_protocol::Host;
use std::time::Instant;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "reads the live desktop; needs Accessibility granted"]
async fn reads_the_frontmost_scene() {
    let p = perm::check();
    println!("permissions: {p:?}");
    if !p.accessibility {
        eprintln!("SKIPPED: Accessibility is not granted to this process, so there is nothing to read.");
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
