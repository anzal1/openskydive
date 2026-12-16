//! The event stream: focus, window and app changes through `AXObserver`, and user takeover
//! through a listen-only `CGEventTap`. Both run on one thread with its own run loop.

use crate::{apps, ax, input, perm};
use objc2_application_services::{AXError, AXObserver, AXUIElement};
use objc2_core_foundation::{CFRetained, CFRunLoop, CFString, kCFRunLoopDefaultMode};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use osd_protocol::Event;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;
use tokio::sync::mpsc;

/// State shared between the host, the observer callback and the tap callback.
pub struct Shared {
    pub revision: AtomicU64,
    pub stop: AtomicBool,
    pub tx: mpsc::Sender<Event>,
    started: Instant,
    last_scene_event: Mutex<Instant>,
    last_input_ms: AtomicU64,
}

impl Shared {
    pub fn new(tx: mpsc::Sender<Event>) -> Self {
        Self {
            revision: AtomicU64::new(1),
            stop: AtomicBool::new(false),
            tx,
            started: Instant::now(),
            last_scene_event: Mutex::new(Instant::now()),
            last_input_ms: AtomicU64::new(0),
        }
    }

    /// Note that the screen changed. Bursts closer than 25 ms collapse into one event.
    pub fn scene_changed(&self) {
        let rev = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        let mut last = self.last_scene_event.lock().unwrap();
        if last.elapsed().as_millis() >= 25 {
            *last = Instant::now();
            let _ = self.tx.try_send(Event::SceneChanged { revision: rev });
        }
    }

    fn user_input(&self) {
        let t = self.started.elapsed().as_millis() as u64;
        let prev = self.last_input_ms.swap(t, Ordering::Relaxed);
        if t == 0 || t.saturating_sub(prev) >= 10 {
            let _ = self.tx.try_send(Event::UserInput { t_ms: t });
        }
    }
}

const NOTIFICATIONS: [&str; 10] = [
    "AXFocusedUIElementChanged",
    "AXFocusedWindowChanged",
    "AXMainWindowChanged",
    "AXWindowCreated",
    "AXUIElementDestroyed",
    "AXTitleChanged",
    "AXValueChanged",
    "AXLayoutChanged",
    "AXMenuOpened",
    "AXMenuClosed",
];

unsafe extern "C-unwind" fn on_ax(_obs: NonNull<AXObserver>, _el: NonNull<AXUIElement>, _note: NonNull<CFString>, refcon: *mut c_void) {
    // SAFETY: refcon is `Arc::as_ptr` of a `Shared` that the event thread keeps alive.
    let shared = unsafe { &*(refcon as *const Shared) };
    shared.scene_changed();
}

unsafe extern "C-unwind" fn on_tap(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    refcon: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: refcon is `Arc::as_ptr` of a `Shared` that the event thread keeps alive.
    let shared = unsafe { &*(refcon as *const Shared) };
    // SAFETY: the event is valid for the duration of the callback.
    let ev = unsafe { event.as_ref() };
    let ours = CGEvent::integer_value_field(Some(ev), CGEventField::EventSourceUserData) == input::MARK;
    if !ours && kind.0 < 0xffff_fff0 {
        shared.user_input();
    }
    event.as_ptr()
}

struct Watch {
    pid: i32,
    observer: CFRetained<AXObserver>,
}

fn watch(pid: i32, shared: &Shared) -> Option<Watch> {
    let mut out: *mut AXObserver = std::ptr::null_mut();
    // SAFETY: callback matches the AXObserverCallback signature; `out` is a valid out-pointer.
    let err = unsafe { AXObserver::create(pid, Some(on_ax), NonNull::from(&mut out)) };
    if err != AXError::Success {
        return None;
    }
    // SAFETY: success gives an owned observer.
    let observer = unsafe { CFRetained::from_raw(NonNull::new(out)?) };
    let app = ax::app_element(pid);
    for n in NOTIFICATIONS {
        let name = CFString::from_static_str(n);
        // SAFETY: refcon points at `Shared`, which outlives the observer (the thread owns both).
        unsafe { observer.add_notification(&app, &name, shared as *const Shared as *mut c_void) };
    }
    // SAFETY: owned observer.
    let src = unsafe { observer.run_loop_source() };
    CFRunLoop::current()?.add_source(Some(&src), unsafe { kCFRunLoopDefaultMode });
    Some(Watch { pid, observer })
}

fn unwatch(w: Watch) {
    // SAFETY: owned observer.
    let src = unsafe { w.observer.run_loop_source() };
    if let Some(rl) = CFRunLoop::current() {
        rl.remove_source(Some(&src), unsafe { kCFRunLoopDefaultMode });
    }
}

fn install_tap(shared: &Shared) -> Option<CFRetained<objc2_core_foundation::CFMachPort>> {
    if !perm::input_monitoring_granted() {
        return None;
    }
    let bit = |t: CGEventType| 1u64 << t.0;
    let mask = bit(CGEventType::MouseMoved)
        | bit(CGEventType::LeftMouseDown)
        | bit(CGEventType::RightMouseDown)
        | bit(CGEventType::OtherMouseDown)
        | bit(CGEventType::LeftMouseDragged)
        | bit(CGEventType::KeyDown)
        | bit(CGEventType::ScrollWheel);
    // SAFETY: callback matches CGEventTapCallBack; refcon outlives the tap (the thread owns both).
    let tap = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            mask,
            Some(on_tap),
            shared as *const Shared as *mut c_void,
        )
    }?;
    let src = objc2_core_foundation::CFMachPort::new_run_loop_source(None, Some(&tap), 0)?;
    CFRunLoop::current()?.add_source(Some(&src), unsafe { kCFRunLoopDefaultMode });
    Some(tap)
}

/// Start the event thread. It ends when `shared.stop` is set.
pub fn spawn(shared: std::sync::Arc<Shared>) {
    let _ = std::thread::Builder::new().name("osd-host-mac-events".into()).spawn(move || {
        let tap = if perm::accessibility_trusted() { install_tap(&shared) } else { None };
        let mut current: Option<Watch> = None;
        while !shared.stop.load(Ordering::Relaxed) {
            if perm::accessibility_trusted() {
                let pid = apps::frontmost_pid();
                if pid != current.as_ref().map(|w| w.pid) {
                    if let Some(w) = current.take() {
                        unwatch(w);
                    }
                    current = pid.and_then(|p| watch(p, &shared));
                    shared.scene_changed();
                }
            }
            if let Some(t) = &tap
                && !CGEvent::tap_is_enabled(t)
            {
                CGEvent::tap_enable(t, true);
            }
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.05, false);
        }
        if let Some(w) = current.take() {
            unwatch(w);
        }
    });
}
