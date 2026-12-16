#!/usr/bin/env bash
# Runs inside the container: starts a private desktop (Xvfb, openbox, session bus, AT-SPI) and the
# live test against it. Called by run-live.sh.
set -euo pipefail

export DISPLAY=:99
export XDG_SESSION_TYPE=x11
export GTK_A11Y=atspi
export NO_AT_BRIDGE=0
export LIBGL_ALWAYS_SOFTWARE=1
export GSK_RENDERER=cairo
export XDG_RUNTIME_DIR=/tmp/xdg
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"

Xvfb :99 -screen 0 1280x800x24 -nolisten tcp >/tmp/xvfb.log 2>&1 &
for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
openbox >/tmp/openbox.log 2>&1 &

# One session bus for the apps, the AT-SPI bus launcher and the test.
exec dbus-run-session -- bash -c '
  set -euo pipefail
  (/usr/libexec/at-spi-bus-launcher --launch-immediately >/tmp/atspi.log 2>&1 &)
  sleep 0.5
  gnome-calculator >/tmp/calc.log 2>&1 &
  cd /work
  export CARGO_TARGET_DIR=/cache/target
  mkdir -p /work/dump && export OSD_DUMP_DIR=/work/dump
  nice -n 15 cargo test -p osd-host-linux --release --test live -- --ignored --nocapture --test-threads=1
'
