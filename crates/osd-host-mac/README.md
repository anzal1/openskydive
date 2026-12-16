# osd-host-mac

The macOS host for openskydive. `MacHost` implements `osd_protocol::Host` and drives any app through the Accessibility API, not only mail.

## What it does

- `scene()`: reads the frontmost app's focused window with `AXUIElement` and returns a pruned `Scene`.
  - The first element is the `window` (app name and window title). Then the window's controls and text. Then one `app` element per other running app, so `click #app` switches to it.
  - Ids are stable: a hash of app, the chain of ancestor roles, role, label and an occurrence number. Values and sibling inserts do not change an id. An `AXIdentifier` set by the developer wins over the label.
  - Labels come from title, description, the linked `AXTitleUIElement`, placeholder, then value (only where the value is the content, such as text). When all are empty it uses text inside the control, then the nearest static text to the left or above.
  - `Risk` is inferred from the label (`Send`, `Delete`, `Pay`); `flags.secure` marks password fields, whose value is never read.
  - One IPC call per node (`AXUIElementCopyMultipleAttributeValues`), a node cap, a 40 ms soft budget, and subtrees outside the window are skipped.
- `act()`:
  - `Click`: `AXPress`, falling back to a `CGEvent` click at the element centre. Text fields get `AXFocused`.
  - `Type`: sets `AXValue` and reads it back; if the app refuses, focuses, selects all and types unicode `CGEvent`s. Secure fields are refused.
  - `Key`: `cmd+shift+s` style combos through `CGEvent`.
  - `Open`: activates a running app (`NSRunningApplication`), else `open -a`, then waits for it to be in front.
  - `scroll()` is a method on `MacHost` (the protocol has no scroll command yet): `CGEvent` scroll wheel at an element or the window.
  - Each result reports an observed `Effect`, from a before and after probe of the front app, windows, focused element and the target's value.
- `events()`: an `AXObserver` on the frontmost app (focus, window, title, value, layout, menu changes; app switches re-attach it) gives `SceneChanged`. A listen-only `CGEventTap` gives `UserInput` for physical mouse and keyboard input. Our own events carry a marker in `EventSourceUserData` and are ignored, so the host never revokes its own lease.
- `perm`: `accessibility_trusted()`, `screen_recording_granted()` and `input_monitoring_granted()`. They only preflight and never show a prompt. Without Input Monitoring the tap is not installed and takeover events do not fire; `permissions()` tells the app so it can ask the user.

## Layout

`model.rs` and `keys.rs` are plain data and compile everywhere. They hold the pruning, labels, risk, ids and key parsing, and are tested on recorded trees in `tests/fixtures`. The rest (`ax`, `act`, `input`, `events`, `apps`, `perm`, `host`) is macOS only.

## Crates compared (December 2026)

| Option | State | Verdict |
|---|---|---|
| `objc2-application-services` 0.3 (AXUIElement, AXObserver, AXValue), `objc2-core-graphics` 0.3 (CGEvent, tap, preflight), `objc2-core-foundation` 0.3, `objc2-app-kit` 0.3 | Generated from the SDK headers by the `objc2` project, all released together, same CF types across the lot, covers every call we need | **Chosen** |
| `accessibility` / `accessibility-sys` 0.2 | Last release March 2025, 160k downloads, hand-written bindings, no `AXObserver` run loop helpers beyond the basics, built on `core-foundation` | Skipped: stale, and mixing it with objc2 types needs conversions |
| `core-graphics` 0.25 + `core-foundation` 0.10 (servo) | Maintained, but a second CF type system next to objc2's; no AX | Skipped: one family is simpler than two |
| `cidre`, `accessibility-ng` | Smaller audience, bigger surface than needed | Skipped |

The one cost of objc2: functions are marked `unsafe` where the SDK says a pointer must be valid, so the unsafe blocks in `ax.rs` and `events.rs` each carry a `SAFETY` note.

## Tests

```
cargo test -p osd-host-mac
```

Fixture tests cover pruning, label inference, risk and id stability. The live test is `#[ignore]` and only reads the real frontmost app when Accessibility is already granted (it prints a skip otherwise). It opens no window and never prompts:

```
cargo test -p osd-host-mac --test live -- --ignored --nocapture
```

## Known limits

- The terminal or app that runs the host needs Accessibility (and Input Monitoring for takeover) in System Settings, Privacy and Security.
- `NSWorkspace.runningApplications` can be stale in a process with no main run loop; the front app is read through the accessibility system-wide element instead, which does not have that problem. A full app (osd-app) has the run loop, so the list is live there.
- No menu bar items yet, and web content depends on the browser exposing its accessibility tree.
