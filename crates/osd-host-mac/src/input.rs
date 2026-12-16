//! Synthetic input through CGEvent. Every event we post carries [`MARK`] in its user-data field,
//! so the takeover tap can tell our own input from the user's.

use crate::keys::Combo;
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType, CGMouseButton,
    CGScrollEventUnit,
};

/// "OSDK" in ASCII: the tag on every event this crate injects.
pub const MARK: i64 = 0x4f53_444b;

fn source() -> Option<objc2_core_foundation::CFRetained<CGEventSource>> {
    CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
}

fn post(ev: &CGEvent) {
    CGEvent::set_integer_value_field(Some(ev), CGEventField::EventSourceUserData, MARK);
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(ev));
}

pub fn click_at(x: f64, y: f64) -> Result<(), String> {
    let src = source();
    let p = CGPoint { x, y };
    for t in [CGEventType::MouseMoved, CGEventType::LeftMouseDown, CGEventType::LeftMouseUp] {
        let ev = CGEvent::new_mouse_event(src.as_deref(), t, p, CGMouseButton::Left).ok_or("could not create mouse event")?;
        if t != CGEventType::MouseMoved {
            CGEvent::set_integer_value_field(Some(&ev), CGEventField::MouseEventClickState, 1);
        }
        post(&ev);
    }
    Ok(())
}

pub fn key(combo: Combo) -> Result<(), String> {
    let src = source();
    for down in [true, false] {
        let ev = CGEvent::new_keyboard_event(src.as_deref(), combo.code, down).ok_or("could not create key event")?;
        CGEvent::set_flags(Some(&ev), CGEventFlags(combo.flags));
        post(&ev);
    }
    Ok(())
}

/// Type text as unicode, in chunks the event API accepts. Works for any layout and any character.
pub fn type_text(text: &str) -> Result<(), String> {
    let src = source();
    let units: Vec<u16> = text.encode_utf16().collect();
    for chunk in units.chunks(16) {
        for down in [true, false] {
            let ev = CGEvent::new_keyboard_event(src.as_deref(), 0, down).ok_or("could not create key event")?;
            // SAFETY: the pointer and length describe `chunk`.
            unsafe { CGEvent::keyboard_set_unicode_string(Some(&ev), chunk.len() as _, chunk.as_ptr()) };
            post(&ev);
        }
    }
    Ok(())
}

/// Scroll by lines at a screen point. Positive `dy` scrolls content up (towards the end).
pub fn scroll_at(x: f64, y: f64, dx: i32, dy: i32) -> Result<(), String> {
    let src = source();
    let ev =
        CGEvent::new_scroll_wheel_event2(src.as_deref(), CGScrollEventUnit::Line, 2, -dy, -dx, 0).ok_or("could not create scroll event")?;
    CGEvent::set_location(Some(&ev), CGPoint { x, y });
    post(&ev);
    Ok(())
}
