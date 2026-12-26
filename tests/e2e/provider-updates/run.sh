#!/usr/bin/env bash
# Runs tests/e2e/provider-cli-updates.spec.ts on an isolated stack whose
# provider CLIs and npm registry are stand-ins of this run's own, so the test
# can update "claude" and "codex" without touching the real ones or the network.
#
#   tests/e2e/provider-updates/run.sh [-g <grep>]
#
# Ports: BEADS_WEB_PORT and BEADS_WORKBENCH_PORT if set, otherwise two free
# ones picked now. workbench-e2e.sh refuses them if they are taken.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }

export BEADS_WEB_PORT="${BEADS_WEB_PORT:-$(free_port)}"
export ATELIER_PORT="$BEADS_WEB_PORT"
export BEADS_WORKBENCH_PORT="${BEADS_WORKBENCH_PORT:-$(free_port)}"
export WORKBENCH_E2E_RUN="${WORKBENCH_E2E_RUN:-$ROOT/tests/.e2e-run-provider-updates}"

FAKES="$WORKBENCH_E2E_RUN/provider-fakes"
[ ! -d "$FAKES/bin" ] || chmod u+w "$FAKES/bin"
rm -rf "$FAKES"
mkdir -p "$FAKES/bin" "$FAKES/registry/-/package/@anthropic-ai/claude-code" "$FAKES/registry/-/package/@openai/codex"
echo '{"latest":"2.0.0","stable":"1.9.0"}' > "$FAKES/registry/-/package/@anthropic-ai/claude-code/dist-tags"
echo '{"latest":"0.6.0"}' > "$FAKES/registry/-/package/@openai/codex/dist-tags"

# A stand-in CLI: `--version` prints the version in <name>.version the way the
# real one does and `models` the list in <name>.models; `update` takes two
# seconds, then installs <name>.next and <name>.models.next, or fails with the
# line in <name>.failure.
fake() {
  local name="$1" banner="$2"
  cat > "$FAKES/bin/$name" <<SCRIPT
#!/bin/sh
dir="\$(dirname "\$0")"
case "\$1" in
  --version) v="\$(cat "\$dir/$name.version")"; echo "$banner" ;;
  models) cat "\$dir/$name.models" ;;
  update) sleep 2; echo "Checking for updates"
    [ -w "\$dir" ] || { echo "npm error EACCES: permission denied, rename '\$dir/$name'" >&2; exit 1; }
    if [ -s "\$dir/$name.failure" ]; then cat "\$dir/$name.failure" >&2; exit 1; fi
    cp "\$dir/$name.next" "\$dir/$name.version"; cp "\$dir/$name.models.next" "\$dir/$name.models"
    # Installing replaces the program, as a real update does.
    cp "\$0" "\$0.fresh"; mv "\$0.fresh" "\$0"; echo "Updated" ;;
  *) exit 2 ;;
esac
SCRIPT
  chmod +x "$FAKES/bin/$name"
}
# The system's password window, which a test cannot type into: it stays open
# for three seconds, then runs the command as this same user, with the right to
# write to the CLIs' folder.
cat > "$FAKES/elevate" <<'SCRIPT'
#!/bin/sh
sleep 3
chmod u+w "$(dirname "$0")/bin"
exec "$@"
SCRIPT
chmod +x "$FAKES/elevate"
export ATELIER_SUDO_ELEVATE="$FAKES/elevate"
ATELIER_SUDO_OWNER="$(id -u)"
export ATELIER_SUDO_OWNER
fake claude '$v (Claude Code)'
fake codex 'codex-cli $v'

REGISTRY_PORT="$(free_port)"
python3 -m http.server "$REGISTRY_PORT" --bind 127.0.0.1 --directory "$FAKES/registry" >/dev/null 2>&1 &
REGISTRY_PID=$!
trap 'kill "$REGISTRY_PID" 2>/dev/null || true; wait "$REGISTRY_PID" 2>/dev/null || true' EXIT
for _ in $(seq 1 50); do
  curl -sf "http://127.0.0.1:$REGISTRY_PORT/-/package/@openai/codex/dist-tags" >/dev/null && break
  sleep 0.1
done

export ATELIER_NPM_REGISTRY="http://127.0.0.1:$REGISTRY_PORT"
export CLAUDE_PATH="$FAKES/bin/claude"
export CODEX_PATH="$FAKES/bin/codex"
export PROVIDER_FAKES="$FAKES"
# Chats run a stand-in agent that offers the models of the stand-in CLI.
export ATELIER_ACP_CLAUDE_PATH="$ROOT/server/tests/fixtures/provider-models/agent"
export ATELIER_ACP_CODEX_PATH="$ATELIER_ACP_CLAUDE_PATH"
unset CLAUDE_CODE_EXECUTABLE ANTHROPIC_MODEL

"$ROOT/scripts/workbench-e2e.sh" "$ROOT/tests/e2e/provider-cli-updates.spec.ts" "$@"
