#!/usr/bin/env bash
# openskydive demo: a tiny Linux desktop in your browser with the agent running in it.
#
#   ./demo/run.sh                      build (cached), start, print the URL        (brain: openai-compatible)
#   ./demo/run.sh --brain fake         no bridge needed: a built-in rule brain
#   ./demo/run.sh --url http://host.docker.internal:8787/v1 --model claude
#   ./demo/run.sh stop                 stop and remove this demo's container
#   ./demo/run.sh status | logs | shot out.png
#
# Flags: --brain fake|openai-compatible|claude-cli  --url BASE_URL  --model NAME  --key-env VAR
#        --port 6080  --rebuild (ignore the image cache)  --binary PATH (a local Linux osd-app)
# Never touches Colima's settings. Only a container named osd-demo is started or removed.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/.." && pwd)"
image=osd-demo
name=osd-demo
ctx="$repo/../openskydive.noindex/demo-ctx" # under $HOME: Colima shares only $HOME with its VM

brain=openai-compatible url="http://host.docker.internal:8787/v1" model="claude" key_env="" port=6080 rebuild=0 cmd=start shotfile="" binary=""
while [ $# -gt 0 ]; do
  case "$1" in
    start|stop|status|logs|stage) cmd="$1" ;;
    shot) cmd=shot; shotfile="${2:?usage: run.sh shot FILE.png}"; shift ;;
    --brain) brain="${2:?}"; shift ;;
    --url) url="${2:?}"; shift ;;
    --model) model="${2:?}"; shift ;;
    --key-env) key_env="${2:?}"; shift ;;
    --port) port="${2:?}"; shift ;;
    --rebuild) rebuild=1 ;;
    --binary) binary="${2:?}"; shift ;;
    -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1 (try --help)" >&2; exit 2 ;;
  esac
  shift
done
case "$brain" in fake|openai-compatible|claude-cli) ;; *) echo "--brain must be fake, openai-compatible or claude-cli" >&2; exit 2 ;; esac

# The Linux osd-app comes from CI (linux-demo-binary workflow): the newest successful run on this
# branch. --binary PATH uses a local build instead.
fetch_binary() {
  mkdir -p "$ctx/bin"
  if [ -n "$binary" ]; then install -m 755 "$binary" "$ctx/bin/osd-app"; return; fi
  local arch; arch=$(docker info --format '{{.Architecture}}' 2>/dev/null || uname -m)
  case "$arch" in aarch64|arm64) arch=arm64 ;; *) arch=x64 ;; esac
  command -v gh >/dev/null || { echo "gh (GitHub CLI) is needed to fetch the prebuilt agent, or pass --binary PATH" >&2; exit 1; }
  local branch; branch=$(git -C "$repo" rev-parse --abbrev-ref HEAD)
  local run; run=$(gh run list -R anzal1/openskydive -w linux-demo-binary.yml -b "$branch" -s success -L 1 --json databaseId -q '.[0].databaseId')
  [ -n "$run" ] || { echo "no successful linux-demo-binary build for $branch yet" >&2; exit 1; }
  if [ "$(cat "$ctx/bin/.run" 2>/dev/null)" != "$run-$arch" ]; then
    echo "fetching the Linux agent from CI run $run ($arch)"
    local tmp; tmp=$(mktemp -d "$ctx/dl.XXXX")
    gh run download "$run" -R anzal1/openskydive -n "osd-app-linux-$arch" -D "$tmp"
    install -m 755 "$tmp/osd-app" "$ctx/bin/osd-app"
    echo "$run-$arch" > "$ctx/bin/.run"
  fi
}

need_docker() { docker info >/dev/null 2>&1 || { echo "Docker is not reachable. Start Colima (colima start) and try again." >&2; exit 1; }; }

stage() {
  # A trimmed workspace: only the crates osd-app needs on Linux, so the build never sees other
  # work in progress (the Windows and macOS hosts) and the context stays small.
  local crates="osd-protocol osd-core osd-brain osd-overlay osd-app osd-host-linux"
  grep -q 'osd-voice' "$repo/crates/osd-app/Cargo.toml" && crates="$crates osd-voice"
  mkdir -p "$ctx/ws/crates" "$ctx/files"
  # osd-app lists the other hosts as optional path dependencies, and cargo wants their manifests
  # to exist even when the feature is off. They are copied but not built.
  for c in osd-host-mac osd-host-windows; do
    rsync -a --delete --exclude target "$repo/crates/$c/" "$ctx/ws/crates/$c/"
  done
  local members=""
  for c in $crates; do
    rsync -a --delete --exclude target --exclude dev "$repo/crates/$c/" "$ctx/ws/crates/$c/"
    members="$members\"crates/$c\", "
  done
  python3 - "$repo/Cargo.toml" "$ctx/ws/Cargo.toml" "${members%, }" <<'PY'
import re, sys
src = open(sys.argv[1]).read()
src = re.sub(r'^members = \[.*\]$', 'members = [' + sys.argv[3] + ']', src, flags=re.M)
open(sys.argv[2], "w").write(src)
PY
  cp "$repo/Cargo.lock" "$repo/rust-toolchain.toml" "$ctx/ws/"
  [ -f "$repo/rustfmt.toml" ] && cp "$repo/rustfmt.toml" "$ctx/ws/"
  cp "$here/Dockerfile" "$here/entry.sh" "$ctx/"
  fetch_binary
  rsync -a --delete "$here/files/" "$ctx/files/"
}

case "$cmd" in
  stop)
    need_docker
    if docker container inspect "$name" >/dev/null 2>&1; then
      docker stop -t 3 "$name" >/dev/null 2>&1 || true
      docker rm -f "$name" >/dev/null
      echo "stopped and removed $name"
    else
      echo "$name is not running"
    fi
    exit 0 ;;
  stage) stage; echo "$ctx"; exit 0 ;;
  status) need_docker; docker ps --filter "name=^${name}$" --format '{{.Names}}  {{.Status}}  {{.Ports}}'; exit 0 ;;
  logs) need_docker; docker logs "$name" 2>&1 | tail -n 80; exit 0 ;;
  shot)
    need_docker
    docker exec "$name" bash -c 'DISPLAY=:1 scrot -o /tmp/shot.png' && docker cp "$name:/tmp/shot.png" "$shotfile"
    echo "$shotfile"; exit 0 ;;
esac

need_docker
t0=$(date +%s)
stage
args=(build -t "$image" -f "$ctx/Dockerfile")
[ "$rebuild" = 1 ] && args+=(--no-cache)
DOCKER_BUILDKIT=1 docker "${args[@]}" "$ctx" ${OSD_DEMO_VERBOSE:+--progress=plain} 2>&1 | { if [ -n "${OSD_DEMO_VERBOSE:-}" ]; then cat; else tail -n 3; fi; }
t1=$(date +%s)

docker rm -f "$name" >/dev/null 2>&1 || true
docker run -d --name "$name" --cpus 4 --memory 4g --shm-size 1g \
  --add-host host.docker.internal:host-gateway \
  -p "127.0.0.1:${port}:6080" \
  -e OSD_BRAIN="$brain" -e OSD_BRAIN_URL="$url" -e OSD_MODEL="$model" -e OSD_KEY_ENV="$key_env" \
  ${key_env:+-e "$key_env"} \
  "$image" >/dev/null

# Ready = the noVNC page answers and the agent has opened its overlay.
for _ in $(seq 120); do
  if curl -fsS "http://localhost:${port}/vnc.html" >/dev/null 2>&1 && docker exec "$name" test -f /tmp/osd-ready 2>/dev/null; then break; fi
  sleep 0.5
done
t2=$(date +%s)
echo
echo "openskydive demo is up (build ${t1}-${t0}s, start $((t2 - t1))s)" | sed "s/\${t1}-\${t0}/$((t1 - t0))/"
echo "  open:   http://localhost:${port}/vnc.html?autoconnect=1&resize=scale"
echo "  brain:  $brain${url:+ ($url)}" | sed 's/ ()//'
echo "  agent:  click the desktop, press Ctrl+Space (or the 'Ask' button in the panel), type a command, Return"
echo "  stop:   ./demo/run.sh stop"
