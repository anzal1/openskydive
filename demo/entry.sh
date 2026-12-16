#!/usr/bin/env bash
# Container entrypoint: a private desktop (Xvnc + openbox + panel + AT-SPI) with osd-app running in
# it, and noVNC on :6080 so a browser tab is the screen, keyboard and mouse.
set -uo pipefail

export DISPLAY=:1 HOME=/home/sky
export XDG_RUNTIME_DIR=/tmp/xdg-sky XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=openbox
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"

# Accessibility on for every toolkit: GTK, Firefox (GNOME_ACCESSIBILITY), Qt (if one is added).
export GTK_A11Y=atspi NO_AT_BRIDGE=0 GNOME_ACCESSIBILITY=1 QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1
# Software rendering everywhere: llvmpipe for GL, lavapipe for Vulkan (what wgpu uses for the overlay).
export LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=cairo MOZ_ENABLE_WAYLAND=0
export WGPU_BACKEND=vulkan VK_ICD_FILENAMES=$(ls /usr/share/vulkan/icd.d/lvp_icd*.json 2>/dev/null | head -1)

log() { echo "[demo $(date +%T)] $*"; }

# 1. The X server and its VNC front door, 1440x900.
Xvnc :1 -geometry 1440x900 -depth 24 -SecurityTypes None -rfbport 5900 -localhost yes -AlwaysShared -ac \
  +extension Composite +extension RANDR >/tmp/xvnc.log 2>&1 &
for _ in $(seq 100); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
log "x server up"

# 2. noVNC in the browser, straight to the VNC port.
websockify --web /usr/share/novnc 6080 localhost:5900 >/tmp/websockify.log 2>&1 &

# 3. osd-app's config from the run.sh flags.
mkdir -p "$HOME/.config/openskydive"
{
  echo '[brain]'
  case "${OSD_BRAIN:-fake}" in
    openai-compatible)
      echo 'kind = "openai-compatible"'
      echo "base_url = \"${OSD_BRAIN_URL}\""
      [ -n "${OSD_KEY_ENV:-}" ] && echo "api_key_env = \"${OSD_KEY_ENV}\"" ;;
    claude-cli) echo 'kind = "claude-cli"' ;;
  esac
  echo "model = \"${OSD_MODEL:-claude}\""
  printf '\n[input]\nhotkey = "ctrl+space"\n'
} > "$HOME/.config/openskydive/config.toml"
brain_flag=()
[ "${OSD_BRAIN:-fake}" = fake ] && brain_flag=(--brain fake)

# 4. One session bus for everything below; the AT-SPI bus starts on it.
exec dbus-run-session -- bash -c '
  log() { echo "[demo $(date +%T)] $*"; }
  /usr/libexec/at-spi-bus-launcher --launch-immediately >/tmp/atspi.log 2>&1 &
  sleep 0.4
  openbox --config-file /opt/demo/rc.xml >/tmp/openbox.log 2>&1 &
  xsetroot -solid "#14161c" -cursor_name left_ptr
  picom --config /opt/demo/picom.conf >/tmp/picom.log 2>&1 &
  tint2 -c /opt/demo/tint2rc >/tmp/tint2.log 2>&1 &
  sleep 0.5
  # Open an editor and the calculator so there is something on screen to drive.
  gedit >/tmp/gedit.log 2>&1 &
  log "starting osd-app"
  osd-app '"${brain_flag[*]:-}"' >/tmp/osd-app.log 2>&1 &
  OSD=$!
  for _ in $(seq 200); do grep -q "overlay 0 created" /tmp/osd-app.log 2>/dev/null && break; sleep 0.1; done
  touch /tmp/osd-ready; log "ready"
  wait $OSD; log "osd-app exited ($?)"; tail -n 20 /tmp/osd-app.log
  # Keep the desktop up so a browser tab does not lose its screen if the agent restarts.
  exec sleep infinity
'
