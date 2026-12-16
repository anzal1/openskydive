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
hotkey = "ctrl+alt+space"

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
- **Overlay.** Controller reports and notices drive the `osd-overlay` view-model (island states, target ring). The island's Stop and Resume buttons route back as controller input.
- **Voice.** `input::VoiceInput` is the seam for the voice lane: a source of partial and final transcripts. `NoVoice` is the placeholder. Nothing is downloaded.

## Hotkey: why `global-hotkey`

`global-hotkey` 0.11 (tauri-apps, MIT/Apache-2.0): maintained, registers system-wide on macOS (Carbon), Windows and X11, parses `ctrl+alt+space` style strings, no account or key. Rune's own `Shortcut` API was the other candidate, but it only fires inside a Rune window and the overlay is click-through by design. Wayland has no global shortcut grab, so the hotkey is unavailable there and the app says so and continues.

## Known gaps

- **Typed command bar.** `osd-overlay` has no text field yet. Until it grows one (a `KeyPolicy::OnDemand` overlay with Rune's `text_input`), the bar is a line on stdin: the hotkey is registered and logs, and typed lines go to the controller as a final transcript.
- **Confirm and Undo.** `osd-core` has no `confirm()` to skip a countdown (a staged action already fires when it ends) and no undo journal, so those two buttons are logged and do nothing else.
- **Real host.** `real_host()` assumes `osd_host_mac::MacHost::new()`; adjust when that crate lands.
