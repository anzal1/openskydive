//! Synthetic input and input monitoring on X11, with no root and no extra daemon.
//!
//! - Input is injected with the XTEST extension, which is how `xdotool` works. It reaches every X11
//!   client, including XWayland ones, but never a native Wayland client.
//! - Takeover is detected with XInput2 raw events on the root window, which any client may select.
//!   Events from the XTEST devices are ours and are ignored by device name.

use crate::keys::{self, Combo};
use osd_protocol::Event;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xinput::{self, ConnectionExt as _, XIEventMask};
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub struct X11 {
    conn: RustConnection,
    root: xproto::Window,
    min_keycode: u8,
    per: usize,
    keysyms: Vec<u32>,
}

type Res<T> = Result<T, String>;

fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

impl X11 {
    pub fn connect() -> Res<Self> {
        let (conn, screen) = RustConnection::connect(None).map_err(e)?;
        let setup = conn.setup();
        let root = setup.roots[screen].root;
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = conn.get_keyboard_mapping(min, max - min + 1).map_err(e)?.reply().map_err(e)?;
        conn.xtest_get_version(2, 2).map_err(e)?.reply().map_err(|x| format!("XTEST is not available: {x}"))?;
        Ok(Self { conn, root, min_keycode: min, per: map.keysyms_per_keycode as usize, keysyms: map.keysyms })
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Res<()> {
        self.conn.xtest_fake_input(kind, detail, 0, self.root, x, y, 0).map_err(e)?;
        Ok(())
    }

    fn flush(&self) -> Res<()> {
        self.conn.flush().map_err(e)
    }

    /// Keycode and whether Shift is needed, for a keysym, from the current layout.
    fn lookup(&self, keysym: u32) -> Option<(u8, bool)> {
        for (i, chunk) in self.keysyms.chunks(self.per.max(1)).enumerate() {
            if let Some(col) = chunk.iter().take(2).position(|k| *k == keysym) {
                return Some((self.min_keycode + i as u8, col == 1));
            }
        }
        None
    }

    fn spare_keycode(&self) -> Option<u8> {
        self.keysyms
            .chunks(self.per.max(1))
            .enumerate()
            .rev()
            .find(|(_, c)| c.iter().all(|k| *k == 0))
            .map(|(i, _)| self.min_keycode + i as u8)
    }

    fn press_key(&self, keycode: u8, down: bool) -> Res<()> {
        self.fake(if down { xproto::KEY_PRESS_EVENT } else { xproto::KEY_RELEASE_EVENT }, keycode, 0, 0)
    }

    /// Press and release one keysym, with Shift when the layout needs it. A keysym the layout lacks
    /// is bound to a spare keycode for the moment.
    fn tap_keysym(&self, keysym: u32) -> Res<()> {
        if let Some((code, shift)) = self.lookup(keysym) {
            let shift_code = self.lookup(keys::SHIFT_L).map(|(c, _)| c);
            if shift && let Some(s) = shift_code {
                self.press_key(s, true)?;
            }
            self.press_key(code, true)?;
            self.press_key(code, false)?;
            if shift && let Some(s) = shift_code {
                self.press_key(s, false)?;
            }
            return self.flush();
        }
        let code = self.spare_keycode().ok_or("no free keycode to type this character")?;
        let mut row = vec![0u32; self.per.max(1)];
        row[0] = keysym;
        self.conn.change_keyboard_mapping(1, code, self.per.max(1) as u8, &row).map_err(e)?;
        self.conn.sync().map_err(e)?;
        std::thread::sleep(Duration::from_millis(15));
        self.press_key(code, true)?;
        self.press_key(code, false)?;
        self.flush()?;
        std::thread::sleep(Duration::from_millis(15));
        let blank = vec![0u32; self.per.max(1)];
        self.conn.change_keyboard_mapping(1, code, self.per.max(1) as u8, &blank).map_err(e)?;
        self.conn.sync().map_err(e)
    }

    pub fn type_text(&self, text: &str) -> Res<()> {
        for c in text.chars() {
            self.tap_keysym(keys::char_keysym(c))?;
        }
        Ok(())
    }

    pub fn key(&self, combo: &Combo) -> Res<()> {
        let mut held = Vec::new();
        let result = (|| {
            for m in &combo.modifiers {
                let (code, _) = self.lookup(*m).ok_or("this layout has no such modifier key")?;
                self.press_key(code, true)?;
                held.push(code);
            }
            self.tap_keysym(combo.key)
        })();
        for code in held.into_iter().rev() {
            let _ = self.press_key(code, false);
        }
        self.flush()?;
        result
    }

    fn move_to(&self, x: i32, y: i32) -> Res<()> {
        self.fake(xproto::MOTION_NOTIFY_EVENT, 0, x.clamp(0, i16::MAX as i32) as i16, y.clamp(0, i16::MAX as i32) as i16)
    }

    pub fn click_at(&self, x: i32, y: i32) -> Res<()> {
        self.move_to(x, y)?;
        self.fake(xproto::BUTTON_PRESS_EVENT, 1, 0, 0)?;
        self.fake(xproto::BUTTON_RELEASE_EVENT, 1, 0, 0)?;
        self.flush()
    }

    /// Wheel clicks: positive `dy` scrolls down, positive `dx` scrolls right.
    pub fn scroll_at(&self, x: i32, y: i32, dx: i32, dy: i32) -> Res<()> {
        self.move_to(x, y)?;
        let wheel = |button: u8, n: i32| -> Res<()> {
            for _ in 0..n.abs().min(50) {
                self.fake(xproto::BUTTON_PRESS_EVENT, button, 0, 0)?;
                self.fake(xproto::BUTTON_RELEASE_EVENT, button, 0, 0)?;
            }
            Ok(())
        };
        if dy != 0 {
            wheel(if dy > 0 { 5 } else { 4 }, dy)?;
        }
        if dx != 0 {
            wheel(if dx > 0 { 7 } else { 6 }, dx)?;
        }
        self.flush()
    }
}

/// Which XInput2 devices are our own XTEST ones, by name.
fn is_ours(name: &str) -> bool {
    name.contains("XTEST")
}

/// Watch real mouse and keyboard input until `stop` is set, sending [`Event::UserInput`]. Returns
/// an error at once when the display or XInput2 is not there; the caller reports it as a limit.
pub fn watch_user_input(tx: mpsc::Sender<Event>, stop: Arc<AtomicBool>, started: Instant) -> Res<()> {
    let (conn, screen) = RustConnection::connect(None).map_err(e)?;
    let root = conn.setup().roots[screen].root;
    let v = conn.xinput_xi_query_version(2, 0).map_err(e)?.reply().map_err(|x| format!("XInput2 is not available: {x}"))?;
    if v.major_version < 2 {
        return Err("XInput2 is not available".into());
    }
    let mask = XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_MOTION;
    // Device 1 is XIAllMasterDevices; raw events then name the physical (slave) device in `sourceid`.
    conn.xinput_xi_select_events(root, &[xinput::EventMask { deviceid: 1, mask: vec![mask] }]).map_err(e)?;
    conn.flush().map_err(e)?;

    let mut ours: std::collections::HashSet<u16> = std::collections::HashSet::new();
    let mut known: std::collections::HashSet<u16> = std::collections::HashSet::new();
    let refresh = |ours: &mut std::collections::HashSet<u16>, known: &mut std::collections::HashSet<u16>| {
        if let Ok(cookie) = conn.xinput_xi_query_device(xinput::Device::ALL)
            && let Ok(reply) = cookie.reply()
        {
            for d in reply.infos {
                known.insert(d.deviceid);
                if is_ours(&String::from_utf8_lossy(&d.name)) {
                    ours.insert(d.deviceid);
                }
            }
        }
    };
    refresh(&mut ours, &mut known);
    let mut last_sent = 0u64;
    while !stop.load(Ordering::Relaxed) {
        match conn.poll_for_event().map_err(e)? {
            Some(ev) => {
                let source = match &ev {
                    XEvent::XinputRawKeyPress(r) => r.sourceid,
                    XEvent::XinputRawButtonPress(r) => r.sourceid,
                    XEvent::XinputRawMotion(r) => r.sourceid,
                    _ => continue,
                };
                if !known.contains(&source) {
                    refresh(&mut ours, &mut known);
                }
                if ours.contains(&source) {
                    continue;
                }
                let t = started.elapsed().as_millis() as u64;
                if last_sent == 0 || t.saturating_sub(last_sent) >= 10 {
                    last_sent = t.max(1);
                    let _ = tx.try_send(Event::UserInput { t_ms: t });
                }
            }
            None => std::thread::sleep(Duration::from_millis(4)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xtest_devices_are_ours() {
        assert!(is_ours("Virtual core XTEST pointer"));
        assert!(!is_ours("Logitech USB Receiver"));
    }
}
