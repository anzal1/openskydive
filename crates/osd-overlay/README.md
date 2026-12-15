# osd-overlay

The openskydive overlay in native Rust, on [Rune](https://github.com/anomalyco/rune) (MIT, pre-release; pinned to a dev rev in the workspace `Cargo.toml`, with its `[patch.crates-io]` block repeated there).

- `model`: view-model. `OverlayModel` takes `Event`, `Notice` and `Report` values from the controller and decides what the island and ring show. No drawing, unit tested.
- `view`: the island (Listening, Acting, Waiting on you, Done, Paused) and the target ring, as Rune elements. Numbers come from `docs/design/overlay.html`.
- `host`: one transparent, always-on-top overlay per display through `App::overlay` (non-activating `NSPanel` on macOS, layer-shell on Wayland, override-redirect on X11, `WS_EX_NOACTIVATE` on Windows). Input is `OverlayInput::Regions`: only the island's buttons take clicks. `exclude_from_capture` is on, and `OverlayHost::window_numbers()` returns the native window numbers (a CGWindowID on macOS) for a ScreenCaptureKit filter.
- `specimen`: the same views on a flat canvas for headless PNGs. `scripts/render-overlay.sh` writes them to `docs/design/rune/` at 3x. `compare-html-vs-rune.png` there lays each state beside the HTML spec.

`cargo run -p osd-overlay --example demo` cycles the states over the real desktop (it opens overlay windows; run it when you want to look).

Fonts: Geist and Geist Mono variable fonts from vercel/geist-font, bundled under SIL OFL 1.1 (`assets/fonts/OFL.txt`).
