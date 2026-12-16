#!/usr/bin/env bash
# Headless PNG renders of the overlay at 3x into docs/design/rune/. Opens no window.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}"
nice -n 15 cargo build -p osd-overlay --example specimen
bin="${CARGO_TARGET_DIR:-target}/debug/examples/specimen"
out=docs/design/rune
mkdir -p "$out"
for s in listening listening-long acting done paused note; do
  nice -n 15 "$bin" --scene "$s" --size 520x100 --scale 3 --snap "$out/island-$s.png" 2>/dev/null
done
nice -n 15 "$bin" --scene waiting --size 520x230 --scale 3 --snap "$out/island-waiting.png" 2>/dev/null
nice -n 15 "$bin" --scene ring --size 260x160 --scale 3 --snap "$out/ring.png" 2>/dev/null
nice -n 15 "$bin" --scene ring-acting --size 260x160 --scale 3 --snap "$out/ring-acting.png" 2>/dev/null
# The typed command bar (hotkey): empty, typed, and the second-Esc window.
for s in bar-empty bar-typed bar-closing; do
  nice -n 15 "$bin" --scene "$s" --size 520x110 --scale 3 --snap "$out/$s.png" 2>/dev/null
done
