"""A private Atelier instance with two scripted provider CLIs and a local usage API."""

import http.client
import http.server
import json
import os
import signal
import socket
import subprocess
import tempfile
import threading
import time
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone
from pathlib import Path

TESTS = Path(__file__).resolve().parents[2]
ADAPTERS = TESTS / "fixtures/acp-adapters"
HOST = "127.0.0.1"

# The real provider adapters call these stand-ins to identify accounts, query
# available models and run an external review. Chat turns use the ACP fixtures.
PROGRAM = r'''#!/usr/bin/python3
import json, os, sys
from pathlib import Path

args = sys.argv[1:]
account = Path(os.environ.get("CLAUDE_CONFIG_DIR", str(Path.home() / ".claude")))
if args[:1] == ["--version"]:
    print("2.1.358")
elif args[:1] in (["--atelier-fixture-models"], ["models"]):
    print('["fixture-model-one","fixture-model-two"]')
elif args[:2] == ["login", "status"]:
    print("Logged in using ChatGPT")
elif args[:2] == ["auth", "status"]:
    data = account / "identity.json"
    print(data.read_text() if data.exists() else '{"loggedIn":false}')
elif args[:2] == ["auth", "logout"]:
    (account / "identity.json").unlink(missing_ok=True)
    (account / ".credentials.json").unlink(missing_ok=True)
elif args[:2] == ["auth", "login"]:
    print("https://sign-in.example/oauth/authorize?code=true", flush=True)
    input("Paste code here: ")
elif "--agent" in args and args[args.index("--agent")+1] == "reviewer":
    if not (account / "agents/reviewer.md").is_file():
        raise RuntimeError("Reviewer unavailable")
    mode = (account / "review-mode")
    if mode.exists() and mode.read_text() == "timeout":
        import time
        time.sleep(3)
    if mode.exists() and mode.read_text() == "invalid":
        print("Provider returned a malformed verdict")
        raise RuntimeError("Missing verdict")
    result = dict(verdict="PASS", findings=[], summary="Reviewed " + account.name)
    if mode.exists() and mode.read_text() == "needs-work":
        result.update(verdict="NEEDS_WORK", findings=[dict(
            file="sample.txt", line=1, confidence=99, severity="high", title="Wrong fruit",
            evidence="Expected pears on line 1 but the file contains orchard")])
    print(json.dumps(dict(type="result", subtype="success", is_error=False,
                          result=json.dumps(result), structured_output=result)))
'''

# The standard fixture has no command menu, so the model catalogue probe
# would wait five seconds before rejecting the account. Publish commands and
# effort choices alongside the fixture's model options on the ACP wire.
ADAPTER = r'''#!/usr/bin/env node
const { spawn } = require('node:child_process');
const { createInterface } = require('node:readline');
const child = spawn(process.argv[1] + '-fixture', [], { stdio: ['pipe', 'pipe', 'inherit'] });
const settings = new Map();
const selected = { effort: 'low', verbosity: 'normal' };
createInterface({input: process.stdin}).on('line', line => {
  const {method, params, id} = JSON.parse(line);
  if (method === 'session/set_config_option' && Object.hasOwn(selected, params.configId))
    settings.set(id, params);
  child.stdin.write(line + '\n');
}).on('close', () => child.stdin.end());
createInterface({input: child.stdout}).on('line', line => {
  const msg = JSON.parse(line);
  if (settings.has(msg.id) && msg.result) {
    const {configId, value} = settings.get(msg.id);
    selected[configId] = value;
  }
  settings.delete(msg.id);
  if (msg.result?.configOptions) msg.result.configOptions.push({
    id: 'effort', category: 'thought_level', name: 'Effort', type: 'select', currentValue: selected.effort,
    options: ['low','high'].map(value => ({value, name:value}))
  });
  if (msg.result?.configOptions) msg.result.configOptions.push({
    id: 'verbosity', category: 'other', name: 'Verbosity', type: 'select', currentValue: selected.verbosity,
    options: ['normal','concise'].map(value => ({value, name:value}))
  });
  console.log(JSON.stringify(msg));
  const sessionId = msg.result?.sessionId;
  if (sessionId) console.log(JSON.stringify({jsonrpc:'2.0', method:'session/update',
    params:{sessionId, update:{sessionUpdate:'available_commands_update',
      availableCommands:[{name:'compact', description:'Compact the conversation'}]}}}));
});
'''


class Usage(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        name = self.headers.get("Authorization", "").removeprefix("Bearer test-secret-")
        if not self.path.startswith("/api/oauth/usage") or name not in self.server.usage:
            self.send_error(403)
            return
        short, week = self.server.usage[name]
        now = datetime.now(timezone.utc)

        def window(percent, hours):
            return {"utilization": percent, "resets_at": (now + timedelta(hours=hours)).isoformat()}

        body = json.dumps({"five_hour": window(short, 2), "seven_day": window(week, 48),
                           "extra_usage": {"is_enabled": False}}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def probe(port=0):
    with socket.socket() as sock:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind((HOST, port))
        sock.listen(1)
        return sock.getsockname()[1]


def identity(folder, name):
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "identity.json").write_text(json.dumps({
        "loggedIn": True, "email": f"{name}@example.invalid", "subscriptionType": "max",
    }))
    (folder / ".credentials.json").write_text(json.dumps({
        "claudeAiOauth": {"accessToken": f"test-secret-{name}", "subscriptionType": "max"},
    }))


class Instance:
    provider = "claude"
    other = "codex"
    model = "fixture-model-one"

    def __init__(self, root, web, usage):
        self.root = root
        self.project = root / "project"
        self.project.mkdir()
        self.usage = {"system": [75, 100], "orchard": [20, 35]}
        self.port = web
        programs = root / "bin"
        programs.mkdir()
        for name in [self.provider, self.other]:
            path = programs / name
            path.write_text(PROGRAM)
            path.chmod(0o700)
            adapter = programs / (name + "-acp")
            adapter.write_text(ADAPTER)
            adapter.chmod(0o700)
            (programs / (name + "-acp-fixture")).symlink_to(ADAPTERS / "claude-acp")
        self.system = root / ".claude"
        identity(self.system, "system")
        (root / ".codex").mkdir()
        # Only the two loopback listeners are reachable through the test
        # client's HTTP configuration. Never inherit the caller's auth or paths.
        base = f"http://{HOST}:{usage}"
        self.env = {
            "HOME": str(root), "XDG_DATA_HOME": str(root / "data"),
            "XDG_CONFIG_HOME": str(root / "config"), "XDG_CACHE_HOME": str(root / "cache"),
            "TMPDIR": str(root), "PATH": f"{programs}:/usr/bin:/bin",
            "SHELL": "/bin/bash", "HISTFILE": str(root / "history"), "LANG": "C.UTF-8",
            "ATELIER_HOST": HOST, "BEADS_WEB_HOST": HOST, "ATELIER_PORT": str(web),
            "BEADS_WEB_PORT": str(web), "BEADS_WORKBENCH_PORT": str(usage),
            "WORKBENCH_E2E_RUN": str(root), "CLAUDE_CONFIG_DIR": str(self.system),
            "CODEX_HOME": str(root / ".codex"), "ATELIER_CLAUDE_API_URL": base,
            "ATELIER_ACP_CLAUDE_PATH": str(programs / "claude-acp"),
            "ATELIER_ACP_CODEX_PATH": str(programs / "codex-acp"),
            "BEADS_E2E_ACP_HOLD_MB": "1",
            "HTTP_PROXY": base, "HTTPS_PROXY": base, "NO_PROXY": HOST + ",localhost",
            "http_proxy": base, "https_proxy": base, "no_proxy": HOST + ",localhost",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
        }
        subprocess.run(["git", "init", "-q", "-b", "main"], cwd=self.project, env=self.env, check=True)
        (self.project / "sample.txt").write_text("orchard\n")

    def api(self, path, data=None, *, method=None):
        if not path.startswith("/api/"):
            raise ValueError(path)
        conn = http.client.HTTPConnection(HOST, self.port, timeout=4)
        try:
            conn.request(method or ("POST" if data is not None else "GET"), path,
                         body=json.dumps(data) if data is not None else None,
                         headers={"Content-Type": "application/json"})
            response = conn.getresponse()
            body = response.read()
            if not 200 <= response.status < 300:
                raise RuntimeError(f"{path}: HTTP {response.status} {body[:500]!r}")
            return json.loads(body) if body else None
        finally:
            conn.close()

    def seed(self):
        self.project_id = self.api("/api/projects", {
            "name": "Orchard", "path": str(self.project), "isTest": True,
        })["id"]
        git = ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
               "-c", "commit.gpgSign=false"]
        for text, title in [("seed\n", "Add sample"), ("orchard\n", "Update sample")]:
            (self.project / "sample.txt").write_text(text)
            for args in [["add", "."], ["commit", "-qm", title]]:
                subprocess.run(git + args, cwd=self.project, env=self.env, check=True)

        def create(name):
            return self.api("/api/workbench/command", {
                "type": "profile.create", "provider": self.provider, "name": name,
            })["profile"]["id"]

        self.account = create("Orchard")
        self.signed_out = create("Offline")
        self.profile = next((self.root / "data").glob(f"*/profiles/{self.provider}/{self.account}"))
        identity(self.profile, self.account)
        (self.profile / "agents").mkdir()
        (self.profile / "agents/reviewer.md").write_text(
            "---\nname: reviewer\ndescription: Independent review\ntools: Read\n"
            f"model: {self.model}\n---\nReview the requested commits.\n")
        self.chat = self.api("/api/workbench/command", {
            "type": "session.start", "projectId": self.project_id,
            "projectPath": str(self.project), "provider": self.provider,
            "profileId": "system", "model": self.model,
        })["id"]
        self.env["ATELIER_CHAT_SESSION_ID"] = self.chat


def stop(server):
    # The ACP subprocess may have a process group of its own. Record only
    # descendants of this instance and signal those exact PIDs.
    def children(pid):
        for task in Path(f"/proc/{pid}/task").glob("*/children"):
            try:
                pids = task.read_text().split()
            except FileNotFoundError:
                continue
            for child in map(int, pids):
                yield from children(child)
                yield child

    owned = list(children(server.pid))
    for pid in owned:
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    server.terminate()
    try:
        server.wait(timeout=1)
    except subprocess.TimeoutExpired:
        server.kill()
        server.wait()


@contextmanager
def checked_ports(web, other):
    probe(web)
    probe(other)
    try:
        yield
    finally:
        probe(web)
        probe(other)


@contextmanager
def sandbox(binary):
    """Keep projects, credentials, provider processes and both ports local to a check."""
    with tempfile.TemporaryDirectory(dir=TESTS, prefix=".e2e-run-agent-cli-") as folder:
        web = probe()
        other = probe()
        while web == other:
            other = probe()
        app = Instance(Path(folder), web, other)
        with checked_ports(web, other), http.server.HTTPServer((HOST, other), Usage) as api:
            api.usage = app.usage
            thread = threading.Thread(target=api.serve_forever, args=(0.01,), daemon=True)
            thread.start()
            try:
                with (app.root / "server.log").open("w+") as log:
                    server = subprocess.Popen([str(binary), "run", "--no-browser"],
                                              cwd=app.root, env=app.env, stdout=log,
                                              stderr=subprocess.STDOUT, start_new_session=True)
                    try:
                        for _ in range(160):
                            if server.poll() is not None:
                                break
                            try:
                                app.api("/api/workbench/health")
                                break
                            except ConnectionRefusedError:
                                time.sleep(0.01)
                        else:
                            raise TimeoutError("Atelier startup timed out")
                        if server.poll() is not None:
                            log.seek(0)
                            raise RuntimeError(log.read()[-2000:])
                        app.seed()
                        yield app
                    finally:
                        stop(server)
            finally:
                api.shutdown()
                thread.join()
