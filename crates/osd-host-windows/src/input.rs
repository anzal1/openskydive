//! Synthetic input through `SendInput`. Every event we post carries [`MARK`] in `dwExtraInfo`, so the
//! takeover hooks can tell our own input from the user's.

use crate::keys::Combo;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_RETURN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// "OSDK" in ASCII: the tag on every event this crate injects.
pub const MARK: usize = 0x4f53_444b;

/// One notch of the mouse wheel.
const WHEEL_DELTA: i32 = 120;

fn key_event(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MARK } },
    }
}

fn mouse_event(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: MARK } },
    }
}

fn send(events: &[INPUT]) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    // SAFETY: `events` is a valid slice of fully initialised INPUT structs.
    let sent = unsafe { SendInput(events, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == events.len() {
        Ok(())
    } else {
        Err(format!("SendInput injected {sent} of {} events (a higher-integrity window may be in front)", events.len()))
    }
}

/// A point in screen pixels as the 0..65535 range `SendInput` wants over the whole virtual desktop.
fn absolute(x: f64, y: f64) -> (i32, i32) {
    // SAFETY: plain system metrics reads.
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
        )
    };
    let nx = ((x - vx as f64) * 65535.0 / vw as f64).round() as i32;
    let ny = ((y - vy as f64) * 65535.0 / vh as f64).round() as i32;
    (nx.clamp(0, 65535), ny.clamp(0, 65535))
}

const MOVE: MOUSE_EVENT_FLAGS = MOUSE_EVENT_FLAGS(MOUSEEVENTF_MOVE.0 | MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0);

pub fn click_at(x: f64, y: f64) -> Result<(), String> {
    let (nx, ny) = absolute(x, y);
    send(&[mouse_event(nx, ny, 0, MOVE), mouse_event(0, 0, 0, MOUSEEVENTF_LEFTDOWN), mouse_event(0, 0, 0, MOUSEEVENTF_LEFTUP)])
}

pub fn key(combo: Combo) -> Result<(), String> {
    let ext = |extended: bool| if extended { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
    let mods = combo.modifier_keys();
    let mut events: Vec<INPUT> = mods.iter().map(|&m| key_event(m, 0, KEYBD_EVENT_FLAGS(0))).collect();
    events.push(key_event(combo.vk, 0, ext(combo.extended)));
    events.push(key_event(combo.vk, 0, KEYBD_EVENT_FLAGS(ext(combo.extended).0 | KEYEVENTF_KEYUP.0)));
    events.extend(mods.iter().rev().map(|&m| key_event(m, 0, KEYEVENTF_KEYUP)));
    send(&events)
}

/// Type text as unicode key events: works for any layout and any character. `\n` is Enter and `\t` is Tab.
pub fn type_text(text: &str) -> Result<(), String> {
    let mut events = Vec::with_capacity(text.len() * 2);
    for ch in text.chars() {
        match ch {
            '\r' => {}
            '\n' => {
                events.push(key_event(VK_RETURN.0, 0, KEYBD_EVENT_FLAGS(0)));
                events.push(key_event(VK_RETURN.0, 0, KEYEVENTF_KEYUP));
            }
            '\t' => {
                events.push(key_event(VK_TAB.0, 0, KEYBD_EVENT_FLAGS(0)));
                events.push(key_event(VK_TAB.0, 0, KEYEVENTF_KEYUP));
            }
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    events.push(key_event(0, *unit, KEYEVENTF_UNICODE));
                    events.push(key_event(0, *unit, KEYBD_EVENT_FLAGS(KEYEVENTF_UNICODE.0 | KEYEVENTF_KEYUP.0)));
                }
            }
        }
    }
    // Chunks keep each call small, so a slow app never sees one enormous burst.
    for chunk in events.chunks(256) {
        send(chunk)?;
    }
    Ok(())
}

/// Scroll by notches at a screen point. Positive `dy` scrolls content up towards the end (down the page).
pub fn scroll_at(x: f64, y: f64, dx: i32, dy: i32) -> Result<(), String> {
    let mut events = vec![];
    let (nx, ny) = absolute(x, y);
    events.push(mouse_event(nx, ny, 0, MOVE));
    if dy != 0 {
        events.push(mouse_event(0, 0, -dy * WHEEL_DELTA, MOUSEEVENTF_WHEEL));
    }
    if dx != 0 {
        events.push(mouse_event(0, 0, dx * WHEEL_DELTA, MOUSEEVENTF_HWHEEL));
    }
    send(&events)
}

/// A bare Alt tap. Windows only lets a process take the foreground if it just handled input; this
/// satisfies that rule before `SetForegroundWindow`.
pub fn alt_tap() -> Result<(), String> {
    use crate::keys::VK_MENU;
    send(&[key_event(VK_MENU, 0, KEYBD_EVENT_FLAGS(0)), key_event(VK_MENU, 0, KEYEVENTF_KEYUP)])
}
