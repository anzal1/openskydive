//! Top-level windows and the apps behind them: who is in front, who is running, switching and launching.

use std::collections::HashMap;
use std::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, MAX_PATH};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn foreground() -> Option<HWND> {
    // SAFETY: plain query.
    let h = unsafe { GetForegroundWindow() };
    (!h.0.is_null()).then_some(h)
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out-pointer.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer is valid for its length.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// `notepad` for `C:\Windows\System32\notepad.exe`.
pub fn process_name(pid: u32) -> String {
    // SAFETY: the handle is closed below; the buffer is valid for its length.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; MAX_PATH as usize * 2];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let file = path.rsplit(['\\', '/']).next().unwrap_or(&path);
        file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file).to_owned()
    }
}

/// The name a person would use for a window's app. Store apps all run inside `ApplicationFrameHost`,
/// so their title is the better name.
pub fn app_name(hwnd: HWND) -> String {
    let name = process_name(pid_of(hwnd));
    if name.eq_ignore_ascii_case("ApplicationFrameHost") {
        let t = window_title(hwnd);
        if !t.is_empty() {
            return t;
        }
    }
    name
}

fn cloaked(hwnd: HWND) -> bool {
    let mut v = 0u32;
    // SAFETY: `v` is a valid out-buffer of the size passed.
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut v as *mut u32 as *mut c_void, 4).is_ok() && v != 0 }
}

/// A top-level window a person would call "open": visible, titled, not a tool window, not cloaked.
fn is_app_window(hwnd: HWND) -> bool {
    // SAFETY: plain queries.
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && !cloaked(hwnd)
            && !window_title(hwnd).is_empty()
    }
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `Vec<HWND>` that `app_windows` passed and still owns.
    let out = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    if is_app_window(hwnd) {
        out.push(hwnd);
    }
    BOOL(1)
}

/// Open top-level windows in z-order, front first.
pub fn app_windows() -> Vec<HWND> {
    let mut out: Vec<HWND> = Vec::new();
    // SAFETY: the callback only touches the vector for the duration of the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut out as *mut Vec<HWND> as isize)) };
    out
}

/// Names of the apps with an open window, front first, each once.
pub fn running_apps() -> Vec<String> {
    let mut cache: HashMap<u32, String> = HashMap::new();
    let mut names: Vec<String> = Vec::new();
    for h in app_windows() {
        let pid = pid_of(h);
        let name = cache.entry(pid).or_insert_with(|| app_name(h)).clone();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Bring the first window of the app called `name` (process name or title, case-insensitive) to the front.
pub fn activate(name: &str) -> bool {
    let want = name.trim().trim_end_matches(".exe").to_lowercase();
    if want.is_empty() {
        return false;
    }
    for h in app_windows() {
        let app = app_name(h).to_lowercase();
        if app == want || app.contains(&want) || window_title(h).to_lowercase().contains(&want) {
            return raise(h);
        }
    }
    false
}

pub fn raise(hwnd: HWND) -> bool {
    // SAFETY: plain window calls on a handle that may have gone stale; they fail harmlessly.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd).as_bool() {
            return true;
        }
        // The foreground lock refused: a marked Alt tap makes this process the last to handle input.
        let _ = crate::input::alt_tap();
        SetForegroundWindow(hwnd).as_bool()
    }
}

/// Start an app by name or path through the shell: `notepad`, `calc`, `C:\\Tools\\x.exe`, `ms-settings:`.
pub fn launch(app: &str) -> Result<(), String> {
    let file = wide(app.trim());
    // SAFETY: both strings are NUL terminated and outlive the call.
    let h = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(file.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    // ShellExecute reports success with a value above 32.
    if h.0 as usize > 32 { Ok(()) } else { Err(format!("ShellExecute returned {}", h.0 as usize)) }
}

/// Last resort for apps the shell cannot start by name (most Store apps): the Start menu's own search.
pub fn launch_via_start(app: &str) -> Result<(), String> {
    use crate::keys::{Combo, VK_LWIN, parse_combo};
    crate::input::key(Combo { vk: VK_LWIN, mods: 0, extended: false })?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    crate::input::type_text(app.trim())?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    crate::input::key(parse_combo("return")?)
}
