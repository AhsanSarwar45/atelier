#!/usr/bin/env bash
# Runs tests/e2e/root-grant.spec.ts on its own app stack: two free ports, a
# run folder in this worktree, and the helper's socket inside it.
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
export ATELIER_SUDO_SOCKET="$WORKBENCH_E2E_RUN/sudo.sock"
trap 'rm -rf "$WORKBENCH_E2E_RUN"' EXIT
"$ROOT/scripts/workbench-e2e.sh" tests/e2e/root-grant.spec.ts "$@"
