# osd-app

The openskydive app in one binary: config, a warm brain, a host, a global hotkey, a typed command bar and the overlay, around the `osd-core` controller.

```sh
# acceptance path: no window, prints the event timeline with timings
cargo run -p osd-app -- --fake-host --brain fake --script "open notes and type hello"

# the app (overlay windows, hotkey, real brain); needs the macOS host
cargo run -p osd-app --features mac
```

## Config

`~/.config/openskydive/config.toml` (or `$XDG_CONFIG_HOME/openskydive/`, or `--config PATH`). When it is missing, a commented default is written there on launch.

```toml
[brain]
kind = "claude-cli"          # or "openai-compatible"
model = "haiku"
# base_url = "https://api.openai.com/v1"
# api_key_env = "OPENAI_API_KEY"   # the NAME of the variable; keys are never read from a file

[input]
hotkey = "ctrl+space"

[policy]
stage_countdown_ms = 2000
speculate_debounce_ms = 250
speculate_min_words = 3
max_passes = 3
intent_dwell_ms = 120
```

Unknown keys are errors, so a typo cannot silently fall back to a default, and `api_key = "..."` is rejected on purpose.

## How it is wired

- **Brain.** `claude-cli` opens the `claude` session at launch and warms it before the first command is accepted (`Controller::start` runs `Session::warm_up`), so the 4 s cold turn is paid at startup, not on the user's first command. `openai-compatible` uses `osd-brain`'s OpenAI adapter with the key read from the named environment variable.
- **Host.** Everything is coded against `osd_protocol::Host`. `--fake-host` uses `osd_core::testing::FakeHost` with a small scripted desktop. The real host plugs in at one function, `real_host()` in `src/main.rs`, behind the cargo feature `mac` (off by default), which pulls in `osd_host_mac::MacHost`.
- **Observed host.** `ObservedHost` wraps any host and tells the overlay and the timeline about every notice and action. No host needs to know either exists.
- **Overlay.** Controller reports and notices drive the `osd-overlay` view-model (island states, target ring). The island's Stop, Resume, Confirm and Undo buttons and the command bar route back as controller input.
- **Voice.** `input::VoiceInput` is the seam for the voice lane: a source of partial and final transcripts. `NoVoice` is the placeholder. Nothing is downloaded.

## Hotkey: why `global-hotkey`

`global-hotkey` 0.11 (tauri-apps, MIT/Apache-2.0): maintained, registers system-wide on macOS (Carbon), Windows and X11, parses `ctrl+alt+space` style strings, no account or key. Rune's own `Shortcut` API was the other candidate, but it only fires inside a Rune window and the overlay is click-through by design. Wayland has no global shortcut grab, so the hotkey is unavailable there and the app says so and continues.

## Typed command bar

The hotkey (default `ctrl+space`) opens a one-line field on the island: Geist, the dark surface, the 180 ms enter. It is the overlay's own `text_input`, on a `KeyPolicy::OnDemand` panel, so the app you were in stays active and the keyboard is handed back the moment the bar closes.

- Return sends the text to the controller as a final transcript.
- Esc closes it. The island then says "Esc again to stop the run" for 800 ms; a second Esc in that window stops the run.
- `--stdin` is the headless version: no window and no hotkey, one command per line on stdin.

Renders: `docs/design/rune/bar-empty.png`, `bar-typed.png`, `bar-closing.png` (`scripts/render-overlay.sh`).

## Confirm, Undo, step total

- **Confirm** (island button) calls `Controller::confirm`, which ends a staged countdown early; the same pre-fire check still runs.
- **Undo** (island button) calls `Controller::undo`. The controller journals typing (old value kept, new value read back) and scrolling. Undo puts a typed value back only if the field is still the same element holding exactly what the agent left; otherwise it refuses and says why, and the island shows the reason. Clicks, keys and `open` have effects the controller cannot see, so they are never offered for undo. Scroll position cannot be read, so scroll undo is a plain scroll back.
- **Step total**: a brain may write `plan 3` as its first line. The island then reads "2 of 3" and the headless timeline prints `[step 2 of 3]`. Without it the island says "step 2".
- **Risk**: staged notices carry the risk (`send`, `delete`, `pay`), and the island's head line uses it ("Sending in 3 s").

## Known gaps

- **Real-window check.** The bar, Esc and double Esc are covered by view-model tests and headless renders; nobody has driven them in a live overlay window yet.
- **Voice.** `NoVoice` is still the placeholder for the speech lane.
- **Real host.** `real_host()` plugs `osd_host_mac::MacHost::new()` in behind `--features mac`.
