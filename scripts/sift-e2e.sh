#!/usr/bin/env bash
# Runs one file of Sift's browser tests on an instance of its own, with
# server/tests/fixtures/sift/world.py as YouTube, Bilibili, RuTube, the
# download server, the AI and the speech program.
#
# Usage: scripts/sift-e2e.sh NAME [playwright arguments]
#        scripts/sift-e2e.sh player -g "a skip segment"
#
# It builds Atelier only when its sources changed since the last build, because
# every check of a task runs this script again.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
spec="tests/e2e/sift/$1.spec.ts"
shift
[ -f "$spec" ] || { echo "no such test file: $spec"; exit 1; }
[ -f src/app/sift/page.tsx ] || { echo "Sift has no pages yet"; exit 1; }

target="${CARGO_TARGET_DIR:-$ROOT/server/target}"
export ATELIER_BINARY="${ATELIER_BINARY:-$target/sift-e2e/atelier}"
(
  flock 9
  sources="$(git ls-files -co --exclude-standard -- src public server/src server/build.rs server/Cargo.toml server/Cargo.lock package.json next.config.js \
    | while read -r file; do [ -f "$file" ] && sha256sum "$file"; done | sha256sum)"
  if [ "$ATELIER_BINARY" = "$target/sift-e2e/atelier" ] && [ "$(cat "$ATELIER_BINARY.sources" 2>/dev/null)" != "$sources" ]; then
    # A compiler cache that a build starts keeps running. It must not inherit the lock.
    npm run build 9>&-
    cargo build --manifest-path server/Cargo.toml 9>&-
    mkdir -p "$target/sift-e2e"
    cp "$target/debug/atelier" "$ATELIER_BINARY.new"
    mv "$ATELIER_BINARY.new" "$ATELIER_BINARY"
    printf '%s' "$sources" > "$ATELIER_BINARY.sources"
  fi
) 9>"$ROOT/.e2e-build.lock"

# Not in tests/: Playwright looks for tests in there, and fails on a folder that
# another run is deleting.
mkdir -p "$target/sift-e2e/runs"
run="$(mktemp -d "$target/sift-e2e/runs/XXXXXX")"
mkdir "$run/media"
read -r web workbench world < <(python3 -I -c '
import socket
open_ones = [socket.socket() for _ in range(3)]
for one in open_ones: one.bind(("127.0.0.1", 0))
print(*(one.getsockname()[1] for one in open_ones))')
stubs="$ROOT/server/tests/fixtures/sift"
python3 -I "$stubs/world.py" "$world" "$run/media" > "$run/world.log" 2>&1 &
world_pid=$!
finish() {
  code=$?
  kill "$world_pid" 2>/dev/null || true
  if [ "$code" -ne 0 ]; then tail -20 "$run/server.log" "$run/world.log" 2>/dev/null || true; fi
  rm -rf "$run"
  exit "$code"
}
trap finish EXIT

# A Firefox that ended badly leaves a lock in its folder, on which Playwright's
# search for missing libraries fails.
export PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS=1
export WORKBENCH_E2E_RUN="$run" BEADS_WEB_PORT="$web" BEADS_WORKBENCH_PORT="$workbench" BEADS_E2E_ACP_ADAPTERS=none
export ATELIER_SIFT_TEST_SERVER="http://127.0.0.1:$world" ATELIER_SIFT_CLOCK="$run/clock"
export ATELIER_CLAUDE_API_URL="http://127.0.0.1:$world/api.anthropic.com"
# No provider's program of this computer: a notice about its update would lie over the page.
eval "$(scripts/providers/homes.py no-programs "$run")"
export CLAUDE_PATH="$stubs/agent/claude" CODEX_PATH="$stubs/agent/codex" ATELIER_ACP_CLAUDE_PATH="$stubs/agent/claude-acp" ATELIER_ACP_CODEX_PATH="$stubs/agent/claude-acp"
printf '0 1 %s' "$(date +%s)" > "$run/clock"
scripts/workbench-e2e.sh "$spec" --workers=1 --reporter=list "$@"
