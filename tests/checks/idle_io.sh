#!/usr/bin/env bash
# The whole app, idle, on a large chat database: what it reads and writes.
#
# Seeds a 400 MB database (30 long chats) in a run folder of its own, starts
# the real server on two free ports, lets its first round of background jobs
# finish, then measures the server's disk reads and writes over one idle
# minute, with the database dropped from the page cache every few seconds so
# every page it touches comes from the disk.
#
#   tests/checks/idle_io.sh          idle reads and writes stay under 1 MB
#   tests/checks/idle_io.sh live     the app reports each job's reads and writes
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
MODE="${1:-idle}"
LIMIT=$((1024 * 1024))
RUN="$ROOT/tests/.e2e-run-idle-io-$$"
SERVER_PID=

free_port() {
  local p
  for _ in $(seq 50); do
    p=$((20000 + RANDOM % 20000))
    ss -lntH "sport = :$p" | grep -q . || { echo "$p"; return; }
  done
  echo "no free port" >&2; exit 1
}
cleanup() {
  [ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null && wait "$SERVER_PID" 2>/dev/null || true
  rm -rf "$RUN"
  for p in "${ATELIER_PORT:-}" "${BEADS_WORKBENCH_PORT:-}"; do
    [ -z "$p" ] || ! ss -lntH "sport = :$p" | grep -q . || echo "port $p still in use" >&2
  done
}
trap cleanup EXIT

export ATELIER_PORT BEADS_WEB_PORT BEADS_WORKBENCH_PORT
ATELIER_PORT="$(free_port)"; BEADS_WEB_PORT="$ATELIER_PORT"; BEADS_WORKBENCH_PORT="$(free_port)"
export XDG_DATA_HOME="$RUN/xdg" ATELIER_DATA_DIR="$RUN/data"
export ATELIER_PRESENTATION_MEDIA_DIR="$RUN/presentation-media" ATELIER_PRESENTATION_EPHEMERAL=1
export CLAUDE_CONFIG_DIR="$RUN/claude" CODEX_HOME="$RUN/codex" HISTFILE="$RUN/bash_history"
mkdir -p "$XDG_DATA_HOME" "$ATELIER_DATA_DIR" "$CLAUDE_CONFIG_DIR" "$CODEX_HOME"
DB="$ATELIER_DATA_DIR/workbench.db"

cd "$ROOT/server"
cargo build -q --bin atelier
ATELIER_SEED_DB="$DB" cargo test -q --lib -- --ignored --exact workbench::read_cost_tests::seed_a_large_database >/dev/null
BINARY="${CARGO_TARGET_DIR:-$ROOT/server/target}/debug/atelier"
"$BINARY" >> "$RUN/server.log" 2>&1 &
SERVER_PID=$!

for _ in $(seq 120); do
  curl -sf "http://127.0.0.1:$ATELIER_PORT/api/health" >/dev/null 2>&1 && break
  sleep 1
done

evict() {
  python3 -I -c 'import os,sys
for path in sys.argv[1:]:
    try: fd = os.open(path, os.O_RDONLY)
    except OSError: continue
    os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED); os.close(fd)' "$DB" "$DB-wal" "$ATELIER_DATA_DIR"/*.db
}
io() { awk -v k="$1:" '$1 == k { print $2 }' "/proc/$SERVER_PID/io"; }

if [ "$MODE" = live ]; then
  sleep "${LIVE_WAIT:-90}"
  curl -s "http://127.0.0.1:$ATELIER_PORT/api/workbench/io" | python3 -I -c 'import json,sys
try: jobs = json.load(sys.stdin)["jobs"]
except Exception: sys.exit("live io: no per-job I/O report")
for j in jobs:
    print("live io:", j)
    assert {"name","read","written","overBudget"} <= j.keys(), j
assert any(j["read"] > 0 for j in jobs), "live io: no job reported any reads"'
  exit
fi

# The first round of background jobs runs a minute after the start and
# reads each chat once; on a busy computer it can take minutes. It is done
# once 20 seconds pass, with the cache dropped, in which the server reads and
# writes under a quarter of the limit.
sleep 150
for _ in $(seq 25); do
  evict; r="$(io read_bytes)"; w="$(io write_bytes)"
  for _ in 1 2 3 4; do sleep 5; evict; done
  [ $(( $(io read_bytes) - r )) -lt $((LIMIT / 4)) ] && [ $(( $(io write_bytes) - w )) -lt $((LIMIT / 4)) ] && break
done
evict
read0="$(io read_bytes)"; write0="$(io write_bytes)"
for _ in $(seq 12); do sleep 5; evict; done
read="$(( $(io read_bytes) - read0 ))"; written="$(( $(io write_bytes) - write0 ))"
echo "idle io: read $read bytes, wrote $written bytes in 60 s (limit $LIMIT each)"
[ "$read" -lt "$LIMIT" ] && [ "$written" -lt "$LIMIT" ]
