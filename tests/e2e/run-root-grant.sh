#!/usr/bin/env bash
# Runs tests/e2e/root-grant.spec.ts on its own app stack: two free ports, a
# run folder in this worktree, and the root helper's socket inside it.
#
#   tests/e2e/run-root-grant.sh [playwright arguments]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
read -r web workbench < <(python3 -I -c '
import socket
ports = []
while len(ports) < 2:
    s = socket.socket(); s.bind(("127.0.0.1", 0)); ports.append(s.getsockname()[1]); s.close()
print(*ports)')
for port in "$web" "$workbench"; do
  if (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then echo "port $port is taken" >&2; exit 1; fi
done
export BEADS_WEB_PORT="$web" ATELIER_PORT="$web" BEADS_WORKBENCH_PORT="$workbench"
export WORKBENCH_E2E_RUN="$ROOT/tests/.e2e-run-root-grant-$$"
mkdir -p "$WORKBENCH_E2E_RUN"
# A unix socket path must fit in 108 bytes, and a worktree's run folder can be
# longer than that, so the socket gets a short folder of its own.
SOCKET_DIR="$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/atelier-sudo.XXXXXX")"
export ATELIER_SUDO_SOCKET="$SOCKET_DIR/sudo.sock"
# The computer's password prompt, stood in for: it lets the command through as
# this user, and the root helper under test runs as this user too. Each time it
# opens it notes that in elevate.log, and it takes as long as password-delay
# says (seconds), the way a person typing their password does.
cat > "$WORKBENCH_E2E_RUN/elevate" <<'STUB'
#!/bin/sh
run="$(dirname "$0")"
echo "$*" >> "$run/elevate.log"
[ -f "$run/password-delay" ] && sleep "$(cat "$run/password-delay")"
exec "$@"
STUB
chmod +x "$WORKBENCH_E2E_RUN/elevate"
export ATELIER_SUDO_ELEVATE="$WORKBENCH_E2E_RUN/elevate"
export ATELIER_SUDO_PROGRAM="${ATELIER_BINARY:-$ROOT/server/target/debug/atelier}"
# The agent is scripted: it runs `atelier sudo request` when asked to.
export BEADS_E2E_ACP_ADAPTERS="$ROOT/tests/fixtures/acp-adapters"
# A failed run keeps its server log, so a failure can be read afterwards.
keep_log() {
  local status=$?
  if [ "$status" -ne 0 ] && [ -f "$WORKBENCH_E2E_RUN/server.log" ]; then
    mkdir -p "$ROOT/tests/.artifacts"
    cp "$WORKBENCH_E2E_RUN/server.log" "$ROOT/tests/.artifacts/root-grant-server-$$.log"
    echo "server log kept in tests/.artifacts/root-grant-server-$$.log" >&2
  fi
  rm -rf "$WORKBENCH_E2E_RUN" "$SOCKET_DIR"
}
trap keep_log EXIT
"$ROOT/scripts/workbench-e2e.sh" tests/e2e/root-grant.spec.ts "$@"
