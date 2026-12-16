#!/usr/bin/env bash
# Build the dev image, then run the live test in a throwaway container.
#
#   crates/osd-host-linux/dev/run-live.sh          run the live test
#   crates/osd-host-linux/dev/run-live.sh clean    remove the cache volumes
#
# The container is capped at 4 CPUs and 4 GB and removed when it ends (`--rm`). Two named volumes keep
# the cargo registry and the build folder between runs; `clean` removes them.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
image=osd-host-linux-dev

if [ "${1:-}" = clean ]; then
  docker volume rm osd-host-linux-cargo osd-host-linux-target 2>/dev/null || true
  exit 0
fi

docker build -q -t "$image" "$here" >/dev/null

# A minimal workspace with only what the host needs, so the build does not fetch the overlay's
# GPU dependencies. It lives under $HOME (next to the build folders) because Colima shares only
# $HOME with its VM, and it is synced fresh on every run.
ws="$repo/../openskydive.noindex/linux-ws"
mkdir -p "$ws/crates"
rsync -a --delete --exclude dev --exclude target "$repo/crates/osd-protocol/" "$ws/crates/osd-protocol/"
rsync -a --delete --exclude dev --exclude target "$repo/crates/osd-host-linux/" "$ws/crates/osd-host-linux/"
python3 - "$repo/Cargo.toml" "$ws/Cargo.toml" <<'PY'
import re, sys
src = open(sys.argv[1]).read()
src = re.sub(r'^members = \[.*\]$', 'members = ["crates/osd-protocol", "crates/osd-host-linux"]', src, flags=re.M)
src = src.split("# Rune is pre-release")[0]
open(sys.argv[2], "w").write(src)
PY
cp "$here/in-container.sh" "$ws/in-container.sh"
cp "$repo/Cargo.lock" "$ws/Cargo.lock"

docker run --rm --cpus 4 --memory 4g --shm-size 512m \
  -v "$ws:/work" \
  -v osd-host-linux-cargo:/usr/local/cargo/registry \
  -v osd-host-linux-target:/cache \
  -e CARGO_BUILD_JOBS=4 \
  "$image" bash /work/in-container.sh
