//! The global hotkey. By default it opens the command bar. With voice in push-to-talk mode it is
//! the talk key: held to speak, released to send, and a quick tap still opens the bar.
//!
//! Pick: `global-hotkey` (tauri-apps), 0.11, the maintained cross-platform crate (macOS through
//! Carbon, Windows, X11). Rune's own `Shortcut` API is the alternative; it is not used because it
//! lives inside a Rune app window, and the overlay is click-through by design.

use crate::input::AppCommand;
use crate::voice::VoiceSlot;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

/// A press shorter than this is a tap, not a hold to talk.
const TAP: Duration = Duration::from_millis(250);

/// Register `spec`. Without `talk`, every press sends [`AppCommand::OpenBar`]. With `talk`, the key
/// is push-to-talk: down starts listening, up sends what was said, and a tap opens the bar.
/// Call on the main thread (the platform requires it for registration); the returned manager must
/// stay alive.
pub fn register(spec: &str, tx: UnboundedSender<AppCommand>, talk: Option<VoiceSlot>) -> Result<GlobalHotKeyManager, String> {
    let hotkey: HotKey = spec.parse().map_err(|e| format!("hotkey \"{spec}\": {e}"))?;
    let manager = GlobalHotKeyManager::new().map_err(|e| format!("hotkey manager: {e}"))?;
    manager.register(hotkey).map_err(|e| format!("cannot register \"{spec}\" (is another app using it?): {e}"))?;
    let id = hotkey.id();
    std::thread::spawn(move || {
        let rx = GlobalHotKeyEvent::receiver();
        let mut down_at: Option<Instant> = None;
        while let Ok(ev) = rx.recv() {
            if ev.id != id {
                continue;
            }
            let sent = match (&talk, ev.state) {
                (None, HotKeyState::Pressed) => tx.send(AppCommand::OpenBar).is_ok(),
                (None, HotKeyState::Released) => true,
                (Some(slot), HotKeyState::Pressed) => {
                    // Key repeat while held sends more presses: only the first starts listening.
                    if down_at.is_none() {
                        down_at = Some(Instant::now());
                        if !slot.ptt(true) {
                            eprintln!("osd-app: voice is still loading, try again in a moment");
                        }
                    }
                    true
                }
                (Some(slot), HotKeyState::Released) => {
                    let held = down_at.take().map(|t| t.elapsed());
                    slot.ptt(false);
                    held.is_some_and(|h| h < TAP).then(|| tx.send(AppCommand::OpenBar).is_ok()).unwrap_or(true)
                }
            };
            if !sent {
                break;
            }
        }
    });
    Ok(manager)
}
