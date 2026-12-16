# osd-host-linux

The Linux host for openskydive. It implements `osd_protocol::Host` for desktop apps: it reads the focused window through AT-SPI2 and acts on it. The scene has the same shape as the macOS host's, so the controller and the brain cannot tell the two apart.

Everything that talks to the desktop sits behind `#[cfg(target_os = "linux")]`. On other systems the crate holds only the pure parts (`model`, `keys`, `desktop`, `session`), so the workspace builds on macOS and those parts are tested there.

## What it does

| Part | How |
|---|---|
| `scene()` | Finds the active top-level window on the AT-SPI bus, reads its tree with every property call of a node and of its children in flight at once (zbus pipelines them on one connection), and runs it through `model::build`: label inference, pruning, risk, stable ids. The scene starts with a `window` element, then the content, then one `app` element per other app with a window. |
| `act` click | `Action.DoAction` (a name like `click` or `toggle` first, else the first action). Text fields: `Component.GrabFocus`. If the toolkit refuses, an XTest click at the element's live centre. |
| `act` type | `EditableText.SetTextContents`, then a read back through `Text` to check it landed. If that fails: focus, Ctrl+A, then XTest key events. Password fields are refused. |
| `act` key | XTest key events (`ctrl+shift+s`, `return`, `f5`). `cmd` is mapped to Ctrl. |
| `act` open | If the app already has a window, focus it. Otherwise find its `.desktop` file (name, id or `StartupWMClass`, best match) and run `gio launch`, falling back to its `Exec` line. Then wait until it is the front app. |
| `act` scroll | XTest wheel clicks at the target's centre. |
| `events()` | `SceneChanged` from AT-SPI `object:`, `window:` and `focus:` events, bursts folded to one per 25 ms. `UserInput` from XInput2 raw events (X11 only). |

Each `act` waits for the screen to change, up to 200 ms for a click and up to 5 s for `open`, and reports `Effect::{None, Local, ScreenChanged, AppOpened}` from a cheap probe: front app, window title, window count, the AT-SPI event counter and the target's text.

## Crates compared (December 2026)

| Need | Pick | Why, and what it beat |
|---|---|---|
| AT-SPI client | `atspi` 0.30 (odilia, May 2026) with `zbus` 5.19 | The maintained, typed client. 26 M downloads, proxies for every interface, an event stream, and the same zbus our other D-Bus code can share. Raw `zbus` would mean writing every proxy by hand. |
| X11 input and monitoring | `x11rb` 0.14 (July 2026) | Pure Rust, no libX11 or libxdo to link, covers XTEST and XInput2. `xdotool` is a C dependency and a process spawn per key. |
| Wayland input (not built) | `ashpd` 0.14.3 + `reis` 0.7.1 | See below. |

## Synthetic input: the pick and its limits

AT-SPI actions need no synthetic input at all, work on X11 and Wayland, and are exact. They are tried first. Input injection is only the fallback, and it differs by display server:

| Option | Works on | Needs | Verdict |
|---|---|---|---|
| **AT-SPI actions** (`DoAction`, `SetTextContents`, `GrabFocus`) | X11 and Wayland, any toolkit that exports a tree | App accessibility support | **First choice, built.** Fails for canvases, games, apps without a tree. |
| **XTest** through `x11rb` | X11 sessions, and XWayland clients only | The X server's XTEST extension (on by default) | **Fallback on X11, built and tested.** On a Wayland session it only reaches XWayland windows, so the host does not use it there (`XDG_SESSION_TYPE=wayland` turns it off). |
| **XDG RemoteDesktop portal** (`ashpd`), with or without **libei** (`reis`) | GNOME 45+, KDE Plasma 6, other compositors with the portal | A one-time consent dialog per session (a restore token can skip it later) | **The pick for Wayland, not built yet.** It is the only route that needs no root and is sanctioned by the compositor. Cannot be tested in a container without a compositor. |
| **uinput** | X11, Wayland, console | Write access to `/dev/uinput` (root, or a udev rule) | Not used. It would work everywhere, but the setup needs root and the input is seen as a real keyboard, so takeover detection cannot tell it from the user. |
| AT-SPI `DeviceEventController` | X11 only in practice | Registry daemon with the X backend | Not used. XTest does the same job without the daemon. |

On Wayland today, a command that needs input (for example `key`, or a click on an app that exposes no action) fails with an error that says so, instead of sending input to the wrong place.

## Takeover

On X11 the host selects XInput2 raw events (key press, button press, motion) on the root window. Any client may do that, with no root. Events from the `XTEST` devices are ours and are dropped by device name, so the agent's own input never counts. Real input produces `Event::UserInput` within a few milliseconds (the watcher polls every 4 ms).

What is not possible: **on Wayland there is no way for a normal client to see other clients' input**. The compositor does not deliver it, and reading `/dev/input` needs root or the `input` group. On Wayland the host prints that once and sends no `UserInput`; the controller can still stop the agent itself, but the user grabbing the mouse will not. If the portal route above is built, the portal's own session closes when the user takes over on some compositors; that is the likely path to a real answer there.

Also not covered: input that arrives through XTEST from another program (a remote desktop server, `xdotool`) looks the same as ours and is ignored.

## Layout

```
src/model.rs     raw tree -> Scene: labels, pruning, roles, risk, ids          (pure, any OS)
src/keys.rs      key combos -> X11 keysyms                                        (pure)
src/desktop.rs   .desktop parsing and app-name matching                           (pure)
src/session.rs   X11 / Wayland detection from the environment                     (pure)
src/a11y.rs      AT-SPI reads: windows, tree                                      (Linux)
src/act.rs       click, type, key, open, scroll and the effect probe              (Linux)
src/x11.rs       XTest input and XInput2 takeover                                 (Linux)
src/events.rs    AT-SPI event listener and shared state                           (Linux)
src/host.rs      LinuxHost                                                        (Linux)
tests/model.rs   fixture tests: pruning, labels, risk, ids
tests/live.rs    live test against real GTK apps (ignored; needs a desktop)
dev/             Dockerfile and scripts for the live test
```

## Tests

Fixture tests run anywhere:

```
cargo test -p osd-host-linux
```

The live test starts Xvfb, openbox, a session bus and the AT-SPI bus in a throwaway container (`--cpus 4 --memory 4g`, removed on exit), opens GNOME Calculator (GTK 4), reads its scene, clicks `2 + 2`, launches gedit through its `.desktop` file, types into it, and checks that XTest keys and takeover filtering work:

```
crates/osd-host-linux/dev/run-live.sh          # run
crates/osd-host-linux/dev/run-live.sh clean    # remove the cargo and target cache volumes
```

On a real Linux desktop, with the apps and bus already running: `cargo test -p osd-host-linux --test live -- --ignored --nocapture`.

## Known limits

- Slow apps report `Effect::None` for a click that lands late. GNOME Calculator under software rendering in the test container shows a click about 250 ms later, past the 200 ms settle window, so the click reports `None` although it worked. The controller should treat `None` as "unknown" and look at the scene, as the architecture says for an unknown outcome.
- AT-SPI must be on. Many desktops ship it off; `LinuxHost::enable_session_accessibility()` turns it on for the session, as Orca does. Apps started before that may need a restart.
- Qt apps need `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1` or an AT-SPI-aware session. Electron and Chromium apps need `--force-renderer-accessibility` (or `ACCESSIBILITY_ENABLED`).
- On Wayland, GTK reports window-relative extents for some surfaces, so click-by-coordinate fallbacks are unreliable there. AT-SPI actions are not affected.
- `open` on an app that is already running focuses its window; whether the window manager raises it is the window manager's call. On Wayland a client cannot raise another client's window at all.
- `app` elements switch with `Component.GrabFocus` on that app's first window. It does not pick a particular window of an app with several.
- The scene reads only the focused window, plus the names of other apps. Menus that live in another top-level (a popup) are not merged in.
