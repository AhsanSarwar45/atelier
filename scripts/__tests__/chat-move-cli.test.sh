#!/usr/bin/env bash
# `atelier chat move` asks the running app to move this chat, after its turn.
# A stand-in app on a free port records what the command sends; the real app
# is never reached. Run: bash scripts/__tests__/chat-move-cli.test.sh
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
(cd "$ROOT/server" && cargo build -q --bin atelier)
BIN="$ROOT/server/target/debug/atelier"
WORK="$(mktemp -d)"
trap 'kill "$APP" 2>/dev/null || true; rm -rf "$WORK"' EXIT
cat > "$WORK/app.py" <<'PY'
import http.server, json, sys
out = sys.argv[2]
class App(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get('content-length', 0)))
        with open(out, 'ab') as f: f.write(body + b'\n')
        answer = json.dumps({"ok": True, "pending": True, "cwd": "/somewhere/fix-it"}).encode()
        self.send_response(200); self.send_header('content-type', 'application/json'); self.end_headers(); self.wfile.write(answer)
    def log_message(self, *a): pass
server = http.server.HTTPServer(('127.0.0.1', 0), App)
open(sys.argv[1], 'w').write(str(server.server_address[1]))
server.serve_forever()
PY
python3 -I "$WORK/app.py" "$WORK/port" "$WORK/sent" & APP=$!
for _ in $(seq 50); do [ -s "$WORK/port" ] && break; sleep 0.1; done
PORT="$(cat "$WORK/port")"
run() { ATELIER_PORT="$PORT" BEADS_WEB_PORT="$PORT" ATELIER_CHAT_SESSION_ID=s1 "$BIN" "$@"; }

fail() { echo "CHAT_MOVE_CLI FAILED: $*"; exit 1; }
run chat move --new fix/it > "$WORK/said" 2>&1 || fail "chat move --new exited $(cat "$WORK/said")"
python3 -I - "$WORK/sent" <<'PY' || fail "sent $(cat "$WORK/sent" 2>/dev/null)"
import json, sys
sent = [json.loads(line) for line in open(sys.argv[1]) if line.strip()]
assert {"type": "session.move", "sessionId": "s1", "newWorktree": {"branch": "fix/it"}, "whenIdle": True} in sent, sent
PY
grep -qi "when this turn ends" "$WORK/said" || fail "it said: $(cat "$WORK/said")"
: > "$WORK/sent"
run chat move > "$WORK/said" 2>&1 && fail "a bare chat move was accepted"
grep -q "usage: atelier chat move" "$WORK/said" || fail "no usage line: $(cat "$WORK/said")"
run commands | grep -q "atelier chat move" || fail "atelier commands does not list chat move"
echo "CHAT_MOVE_CLI ok"
