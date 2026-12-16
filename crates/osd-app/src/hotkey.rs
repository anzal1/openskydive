//! The global hotkey that opens the command bar.
//!
//! Pick: `global-hotkey` (tauri-apps), 0.11, the maintained cross-platform crate (macOS through
//! Carbon, Windows, X11). Rune's own `Shortcut` API is the alternative; it is not used because it
//! lives inside a Rune app window, and the overlay is click-through by design.

use crate::input::AppCommand;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tokio::sync::mpsc::UnboundedSender;

/// Register `spec` and send [`AppCommand::OpenBar`] on every press. Call on the main thread (the
/// platform requires it for registration); the returned manager must stay alive.
pub fn register(spec: &str, tx: UnboundedSender<AppCommand>) -> Result<GlobalHotKeyManager, String> {
    let hotkey: HotKey = spec.parse().map_err(|e| format!("hotkey \"{spec}\": {e}"))?;
    let manager = GlobalHotKeyManager::new().map_err(|e| format!("hotkey manager: {e}"))?;
    manager.register(hotkey).map_err(|e| format!("cannot register \"{spec}\" (is another app using it?): {e}"))?;
    let id = hotkey.id();
    std::thread::spawn(move || {
        let rx = GlobalHotKeyEvent::receiver();
        while let Ok(ev) = rx.recv() {
            if ev.id == id && ev.state == HotKeyState::Pressed && tx.send(AppCommand::OpenBar).is_err() {
                break;
            }
        }
    });
    Ok(manager)
}
