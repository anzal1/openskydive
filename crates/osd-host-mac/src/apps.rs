//! Which app is in front, which apps are running, and switching between them.

use crate::ax;
use objc2_app_kit::{NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_application_services::AXUIElement;

/// Process id of the frontmost app. Asked of the accessibility system-wide element, which stays
/// current without a main run loop (NSWorkspace's property goes stale in plain command-line tools).
/// The app with keyboard focus. Falls back to the workspace's frontmost app when the
/// system-wide element reports none (no key window yet, or a session with nothing focused).
pub fn frontmost_pid() -> Option<i32> {
    focused_app_pid().or_else(window_list_front_pid).or_else(workspace_front_pid)
}

/// Owner of the frontmost normal window (layer 0). The window server list is ordered front to
/// back and is always current, unlike NSWorkspace in a process without a main run loop.
fn window_list_front_pid() -> Option<i32> {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType, CFString};
    use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowLayer, kCGWindowOwnerPID};

    let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements, 0)?;
    let me = std::process::id() as i32;
    for i in 0..list.count() {
        // SAFETY: the window list holds CFDictionary values and stays alive for this loop.
        let dict = unsafe { (list.value_at_index(i) as *const CFDictionary).as_ref() }?;
        let int = |key: &CFString| -> Option<i32> {
            // SAFETY: looked-up values are CFNumbers owned by `dict`; `out` is a valid i32 slot.
            let n = unsafe { (dict.value((key as *const CFString).cast()) as *const CFNumber).as_ref() }?;
            let mut out: i32 = 0;
            unsafe { n.value(CFNumberType::SInt32Type, (&mut out as *mut i32).cast()) }.then_some(out)
        };
        // SAFETY: framework-provided constant keys.
        let (layer_key, pid_key) = unsafe { (kCGWindowLayer, kCGWindowOwnerPID) };
        if int(layer_key) == Some(0)
            && let Some(pid) = int(pid_key).filter(|p| *p > 0 && *p != me)
        {
            return Some(pid);
        }
    }
    None
}

fn workspace_front_pid() -> Option<i32> {
    let pid = NSWorkspace::sharedWorkspace().frontmostApplication()?.processIdentifier();
    (pid > 0).then_some(pid)
}

fn focused_app_pid() -> Option<i32> {
    // SAFETY: plain constructor.
    let sys = unsafe { AXUIElement::new_system_wide() };
    ax::set_timeout(&sys, 0.25);
    let app = ax::attr_element(&sys, "AXFocusedApplication")?;
    let mut pid: i32 = 0;
    // SAFETY: valid out-pointer.
    let err = unsafe { app.pid(std::ptr::NonNull::from(&mut pid)) };
    (err == objc2_application_services::AXError::Success && pid > 0).then_some(pid)
}

pub fn app_name(pid: i32) -> String {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .and_then(|a| a.localizedName())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// Names of apps that appear in the Dock (regular activation policy).
pub fn running_apps() -> Vec<String> {
    let ws = NSWorkspace::sharedWorkspace();
    let mut names: Vec<String> = ws
        .runningApplications()
        .iter()
        .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular)
        .filter_map(|a| a.localizedName().map(|n| n.to_string()))
        .collect();
    names.sort();
    names.dedup();
    names
}

fn find_running(name: &str) -> Option<objc2::rc::Retained<NSRunningApplication>> {
    let want = name.trim().trim_end_matches(".app").to_lowercase();
    let apps: Vec<_> = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular)
        .collect();
    let nm = |a: &objc2::rc::Retained<NSRunningApplication>| a.localizedName().map(|n| n.to_string().to_lowercase()).unwrap_or_default();
    // Exact name first, then "chrome" finds "Google Chrome".
    apps.iter().find(|a| nm(a) == want).or_else(|| apps.iter().find(|a| nm(a).contains(&want))).cloned()
}

/// Bring a running app to the front. `Ok(false)` when it is not running.
pub fn activate(name: &str) -> bool {
    match find_running(name) {
        Some(app) => app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows),
        None => false,
    }
}

/// Launch with `open -a` (what Spotlight and the Dock do). Returns an error text on failure.
pub fn launch(name: &str) -> Result<(), String> {
    let out = std::process::Command::new("open").arg("-a").arg(name).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}
