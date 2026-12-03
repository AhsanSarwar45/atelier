#!/usr/bin/env bash
# Runs tests/e2e/watcher-tray-and-topics.spec.ts on a disposable app stack of
# its own: two free ports, probed before startup and checked free afterwards,
# with the scripted ACP agent and the watcher stand-in.
#   tests/checks/watcher_tray_e2e.sh [playwright arguments, e.g. -g 'tray']
set -u
cd "$(dirname "$0")/../.."
free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()'; }
busy() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }
web=$(free_port); bench=$(free_port)
while [ "$bench" = "$web" ]; do bench=$(free_port); done
for port in "$web" "$bench"; do
  if busy "$port"; then echo "port $port is in use"; exit 1; fi
done
export BEADS_WEB_PORT="$web" ATELIER_PORT="$web" BEADS_WORKBENCH_PORT="$bench"
export WORKBENCH_E2E_RUN="$PWD/tests/.e2e-run-watcher-tray-$web"
export BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters"
export CLAUDE_PATH="$PWD/server/tests/fixtures/watchers/claude"
scripts/workbench-e2e.sh tests/e2e/watcher-tray-and-topics.spec.ts "$@"
status=$?
for port in "$web" "$bench"; do
  if busy "$port"; then echo "port $port is still in use after the run"; status=1; fi
done
rm -rf "$WORKBENCH_E2E_RUN"
exit "$status"
