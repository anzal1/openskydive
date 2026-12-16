# osd-host-windows

The Windows host for openskydive. `WindowsHost` implements `osd_protocol::Host` on Windows 10 and 11 and drives any app through UI Automation, not only one program.

Everything that touches Windows is behind `#[cfg(windows)]`. On macOS and Linux the crate builds with only the platform-free parts (`model`, `keys`, `effect`), which is what the fixture tests use.

## What it does

- `scene()`: reads the foreground window and returns a pruned `Scene` in the same shape as the Mac host.
  - One `CacheRequest` with `TreeScope_Subtree` and the control-view filter, so `ElementFromHandleBuildCache` returns the whole tree in one cross-process call. Everything after that (`GetCachedChildren`, cached properties, cached patterns) is in-process. The elements stay live (`AutomationElementMode_Full`) for acting.
  - Cached: control type, name, automation id, class, help text, bounding rectangle, enabled, keyboard focus, offscreen, password, and the Invoke, Value, Toggle, ExpandCollapse, SelectionItem, Scroll and Text patterns.
  - The first element is the `window` (app and title), then its controls and text, then one `app` element per other open app, so `click` on an app switches to it.
  - Ids are stable: a hash of app, the chain of ancestor control types, role, label and an occurrence number. Values and sibling inserts do not change an id. An `AutomationId` wins over the label.
  - Labels come from `Name`, then help text, then (for content roles) the value. When all are empty it uses text inside the control, then the nearest text to the left or above.
  - `Risk` is inferred from the label (`Send`, `Delete`, `Pay`). Password fields set `flags.secure` and their value is never read.
  - A document that only has a Text pattern (new Notepad, Word) counts as a text field when its class says so, and its text is read through the Text pattern while it has focus.
  - Capped at 3000 nodes and depth 60.
- `act()`:
  - `Click`: Invoke, then Toggle, SelectionItem, ExpandCollapse, then a `SendInput` click at the element centre. Text fields get focus. `Invoke` runs on a helper thread with a 400 ms limit, because a button that opens a modal dialog does not return until the dialog closes.
  - `Type`: sets the Value pattern and reads it back; if the app refuses, focuses, selects all and types unicode key events. Password fields are refused.
  - `Key`: `ctrl+shift+s` style combos through `SendInput`. `cmd` means Ctrl (what a brain means by `cmd+s`), `win` is the Windows key.
  - `Open`: switches to a running app by process name or title, else starts it with `ShellExecuteW`, else types the name into the Start menu (Store apps), then waits for it to be in front.
  - `Scroll`: the Scroll pattern on the element or its nearest scrollable ancestor, else the mouse wheel at its centre.
  - Each result reports an observed `Effect` from a before and after probe of the front window, window count, focused element and the target's value.
- `events()`: `SetWinEventHook` (out of context) on the foreground window gives `SceneChanged` for foreground, focus, name, value, state, show and hide events. Caret and cursor location events are skipped. Low-level mouse and keyboard hooks give `UserInput`.
- Takeover safety: every `SendInput` event carries `dwExtraInfo = 0x4f53444b`. The hooks skip anything with that mark, so the host never revokes its own lease.

## Crates compared (December 2026)

| Option | State | Verdict |
|---|---|---|
| `windows` 0.101 (Microsoft) | Released 30 Nov 2026, about 467M downloads, generated from the Win32 metadata, covers `IUIAutomation` with `CacheRequest`, every pattern, `SendInput`, hooks and `ShellExecute` | **Chosen** |
| `uiautomation` 0.26 (leexgone) | Released 12 Dec 2026, 1.2M downloads, a friendly wrapper that sits on `windows` ^0.101 | Skipped: we need one `CacheRequest` over the whole subtree and exact control of live handles, and a wrapper adds a layer between us and those calls. Worth a look if the raw calls become a burden. |
| `windows-sys` 0.101 | Raw bindings, no COM helpers | Skipped: UI Automation is COM, and `windows` gives the interfaces and `Result` types |
| `winapi` | Unmaintained for years | Skipped |

`windows` is pre-1.0 and renames things between minor releases, so the version is pinned by minor in `Cargo.toml`.

## Layout

`model.rs`, `keys.rs` and `effect.rs` are plain data and compile everywhere. `model` holds the pruning, labels, risk and ids; `keys` parses combos to virtual-key codes; `effect` compares probes. They are tested on recorded trees in `tests/fixtures`.

The rest is Windows only: `uia` (COM worker thread, cached tree read), `act`, `input` (`SendInput`), `events` (hooks), `apps` (windows, processes, `ShellExecute`) and `host`.

All COM objects live on one worker thread in the multithreaded apartment. Each call is a job sent to it, so no COM pointer crosses a thread (the one exception, `Invoke`, is documented in `act.rs`).

## Tests

```
cargo test -p osd-host-windows            # fixtures, any OS
cargo check -p osd-host-windows --target x86_64-pc-windows-msvc
cargo clippy -p osd-host-windows --target x86_64-pc-windows-msvc --all-targets -- -D warnings
```

The live test is `#[ignore]` and drives real Notepad: it opens it, reads the scene, types, reads the text back, presses a key, scrolls, and checks that its own input raised no takeover event. It prints the scene time and element count. It runs on a `windows-latest` runner through `.github/workflows/windows-host.yml`, or by hand on a Windows desktop:

```
cargo test -p osd-host-windows --test live -- --ignored --nocapture
```

## Known limits

- Call `make_process_dpi_aware()` once at start (the app does). Without it, UI Automation reports scaled rectangles while `SendInput` wants real pixels, and clicks miss on scaled displays.
- `SendInput` cannot reach windows of a higher integrity level (an elevated app, or the UAC prompt) unless the agent runs elevated too. UIA patterns on those windows fail the same way. The host reports that as a failed action.
- The 50 ms scene target holds for ordinary native apps. Browsers and Electron apps build their accessibility tree on first use, so the first read is slow and a very large page hits the node cap.
- No menu popups of other processes yet: the scene is the foreground window's tree.
- Secure desktop (lock screen, UAC) is out of reach by design.
