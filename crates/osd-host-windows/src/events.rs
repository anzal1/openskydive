//! The event stream: focus, window and content changes through `SetWinEventHook`, and user takeover
//! through low-level mouse and keyboard hooks. All of it runs on one thread with a message loop.
//!
//! Input we injected carries [`crate::input::MARK`] in `dwExtraInfo` and is ignored, so the host never
//! revokes its own lease.

use crate::{apps, input};
use osd_protocol::Event;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GA_ROOT, GetAncestor, HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, MsgWaitForMultipleObjects,
    PM_REMOVE, PeekMessageW, QS_ALLINPUT, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WINEVENT_OUTOFCONTEXT,
};

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MENUEND: u32 = 0x0005;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_CREATE: u32 = 0x8000;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_FOCUS: u32 = 0x8005;
const EVENT_OBJECT_SELECTION: u32 = 0x8006;
const EVENT_OBJECT_STATECHANGE: u32 = 0x800A;
const EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;
const EVENT_OBJECT_VALUECHANGE: u32 = 0x800E;
const OBJID_WINDOW: i32 = 0;
const OBJID_CLIENT: i32 = -4;
const WM_MOUSEMOVE: usize = 0x0200;
const WM_MOUSEWHEEL: usize = 0x020A;
const WM_KEYDOWN: usize = 0x0100;
const WM_SYSKEYDOWN: usize = 0x0104;

/// State shared between the host, the hook callbacks and the event thread.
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

thread_local! {
    // Hook callbacks have no context pointer, but they always run on the thread that installed them.
    static SHARED: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
}

fn with_shared(f: impl FnOnce(&Shared)) {
    SHARED.with(|s| {
        if let Some(sh) = s.borrow().as_ref() {
            f(sh);
        }
    });
}

/// Does `id_object` name the window or its client area (and not the caret, cursor or a scroll bar)?
pub fn is_window_object(id_object: i32) -> bool {
    id_object == OBJID_WINDOW || id_object == OBJID_CLIENT
}

unsafe extern "system" fn on_win_event(
    _h: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND && !is_window_object(id_object) {
        return;
    }
    // Only the front window's changes matter; everything else is background noise.
    if event != EVENT_SYSTEM_FOREGROUND {
        // SAFETY: plain queries on a handle that may be stale.
        let (root, front) = unsafe { (GetAncestor(hwnd, GA_ROOT), apps::foreground()) };
        if front.is_none_or(|f| f != root) {
            return;
        }
    }
    with_shared(|s| s.scene_changed());
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wparam.0, WM_MOUSEMOVE..=WM_MOUSEWHEEL) {
        // SAFETY: for WH_MOUSE_LL, lparam points at an MSLLHOOKSTRUCT valid during the callback.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if info.dwExtraInfo != input::MARK {
            with_shared(|s| s.user_input());
        }
    }
    // SAFETY: always pass the event on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn on_keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wparam.0, WM_KEYDOWN | WM_SYSKEYDOWN) {
        // SAFETY: for WH_KEYBOARD_LL, lparam points at a KBDLLHOOKSTRUCT valid during the callback.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if info.dwExtraInfo != input::MARK {
            with_shared(|s| s.user_input());
        }
    }
    // SAFETY: always pass the event on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

struct Hooks {
    win: Vec<HWINEVENTHOOK>,
    mouse: Option<HHOOK>,
    keyboard: Option<HHOOK>,
}

fn install() -> Hooks {
    let mut hooks = Hooks { win: Vec::new(), mouse: None, keyboard: None };
    // Contiguous ranges, chosen to skip location changes (the caret and cursor move constantly).
    for (lo, hi) in [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MENUEND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
        (EVENT_OBJECT_FOCUS, EVENT_OBJECT_SELECTION),
        (EVENT_OBJECT_STATECHANGE, EVENT_OBJECT_STATECHANGE),
        (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_VALUECHANGE),
    ] {
        // SAFETY: the callback matches WINEVENTPROC and lives for the whole program.
        let h = unsafe { SetWinEventHook(lo, hi, None, Some(on_win_event), 0, 0, WINEVENT_OUTOFCONTEXT) };
        if !h.0.is_null() {
            hooks.win.push(h);
        }
    }
    // SAFETY: low-level hooks take the module handle of the caller and thread id 0 (all threads).
    unsafe {
        let module: HMODULE = GetModuleHandleW(None).unwrap_or_default();
        hooks.mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), Some(module.into()), 0).ok();
        hooks.keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_keyboard), Some(module.into()), 0).ok();
    }
    hooks
}

fn uninstall(hooks: Hooks) {
    // SAFETY: each handle came from the matching install call on this thread.
    unsafe {
        for h in hooks.win {
            let _ = UnhookWinEvent(h);
        }
        if let Some(h) = hooks.mouse {
            let _ = UnhookWindowsHookEx(h);
        }
        if let Some(h) = hooks.keyboard {
            let _ = UnhookWindowsHookEx(h);
        }
    }
}

/// Start the event thread. It ends when `shared.stop` is set.
pub fn spawn(shared: Arc<Shared>) {
    let _ = std::thread::Builder::new().name("osd-host-windows-events".into()).spawn(move || {
        SHARED.with(|s| *s.borrow_mut() = Some(shared.clone()));
        let hooks = install();
        shared.scene_changed();
        while !shared.stop.load(Ordering::Relaxed) {
            let mut msg = MSG::default();
            // SAFETY: standard message pump; hooks are called from inside these calls.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                // Sleeps until a message arrives or 50 ms pass. Low-level hooks time out if this thread stalls.
                MsgWaitForMultipleObjects(None, false, 50, QS_ALLINPUT);
            }
        }
        uninstall(hooks);
        SHARED.with(|s| *s.borrow_mut() = None);
    });
}
