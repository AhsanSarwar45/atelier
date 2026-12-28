"""A stand-in for `claude -p` and `codex exec` in the tests of short AI runs.

`provider.py claude|codex ARGUMENTS...`, with the prompt on stdin. The prompt
names what to do, `scene:run-DO-NAME`. The call is logged to
`$WATCHER_CALLS/run-DO-NAME.runs` as one JSON line that says what the provider
was given, however it was given it; a run that reaches its end adds a line to
`run-DO-NAME.ends`.

The output copies claude 2.1.358 and codex-cli 0.178.0, recorded against a
local server on 27 December 2026.

In the tests of Sift, which set `ATELIER_SIFT_TEST_SERVER`, that server is given
the call and decides the answer.
"""
import base64
import hashlib
import json
import os
import re
import subprocess
import sys
import time
import tomllib
import urllib.request

KIND, ARGS = sys.argv[1], sys.argv[2:]
STDIN = sys.stdin.read()
RESET = {"claude": "9pm (Asia/Karachi)", "codex": "Dec 29th, 2026 9:00 PM"}
# The pages that a web search returns. The run opens those with `opened`.
PAGES = [{"title": "Stub page", "url": "https://example.com/stub", "opened": True}, {"title": "Another page", "url": "https://example.com/other"}]
GOOD = {"score": 71, "why": "Clear steps."}


def values(*names):
    """Every value given to the options `names`, `--a v` or `--a=v`."""
    found = []
    for at, arg in enumerate(ARGS):
        if arg in names and at + 1 < len(ARGS):
            found.append(ARGS[at + 1])
        for name in names:
            if name.startswith("--") and arg.startswith(name + "="):
                found.append(arg[len(name) + 1:])
    return found


def value(*names):
    return (values(*names) or [None])[-1]


def read(path):
    with open(path, encoding="utf-8") as file:
        return file.read()


def exposed(*paths):
    """The files among `paths` that other users of the computer can read."""
    return [path for path in paths if path and os.path.exists(path)
            and os.stat(path).st_mode & 0o004 and os.stat(os.path.dirname(os.path.abspath(path))).st_mode & 0o001]


def image(data):
    kind = "image/png" if data.startswith(b"\x89PNG") else "image/jpeg" if data.startswith(b"\xff\xd8") else "unknown"
    return {"type": kind, "sha256": hashlib.sha256(data).hexdigest()}


def claude():
    text, images = STDIN, []
    if value("--input-format") == "stream-json":
        text = ""
        for line in filter(str.strip, STDIN.splitlines()):
            content = json.loads(line)["message"]["content"]
            for block in [{"type": "text", "text": content}] if isinstance(content, str) else content:
                if block["type"] == "text":
                    text += block["text"]
                else:
                    images.append(image(base64.b64decode(block["source"]["data"])))
    system = value("--system-prompt", "--append-system-prompt") or ""
    file = value("--system-prompt-file", "--append-system-prompt-file")
    tools = {tool for given in values("--tools") for tool in re.split(r"[ ,]+", given) if tool}
    # `--tools A B` names more than one.
    if "--tools" in ARGS:
        for arg in ARGS[ARGS.index("--tools") + 1:]:
            if arg.startswith("-"):
                break
            tools |= {tool for tool in re.split(r"[ ,]+", arg) if tool}
    config = value("--mcp-config") or '{"mcpServers":{}}'
    servers = json.loads(config if config.lstrip().startswith("{") else read(config))["mcpServers"]
    schema = value("--json-schema")
    return {
        "text": text, "system": read(file) if file else system, "images": images,
        "schema": json.loads(schema) if schema else None,
        "web": {"WebSearch", "WebFetch"} <= tools, "tools": sorted(tools),
        "servers": [{"name": name, "url": one["url"], "token": one.get("headers", {}).get("Authorization", "").removeprefix("Bearer ")}
                    for name, one in servers.items()],
        "model": value("--model"), "effort": value("--effort"),
        "exposed": exposed(file, None if config.lstrip().startswith("{") else config),
        "account": os.environ.get("CLAUDE_CONFIG_DIR", ""), "saved": "--no-session-persistence" not in ARGS,
    }


def codex():
    config = {}
    for given in values("-c", "--config"):
        key, _, raw = given.partition("=")
        try:
            config[key] = tomllib.loads(f"v = {raw}")["v"]
        except tomllib.TOMLDecodeError:
            config[key] = raw
    servers = {}
    for key, given in config.items():
        found = re.fullmatch(r"mcp_servers\.([^.]+)\.(.+)", key)
        if found:
            servers.setdefault(found[1], {})[found[2]] = given
    schema = value("--output-schema")
    images = []
    for path in values("-i", "--image"):
        with open(path, "rb") as file:
            images.append(image(file.read()))
    return {
        "text": STDIN, "system": "", "images": images,
        "schema": json.loads(read(schema)) if schema else None,
        # Web search is on, from its cache, unless the run turns it off.
        "web": config.get("web_search", "cached") != "disabled", "tools": [],
        "servers": [{"name": name, "url": one.get("url"), "token": os.environ.get(one.get("bearer_token_env_var", ""), "")}
                    for name, one in servers.items()],
        "model": value("-m", "--model"), "effort": config.get("model_reasoning_effort"),
        "account": os.environ.get("CODEX_HOME", ""), "saved": "--ephemeral" not in ARGS,
        "exposed": exposed(value("-o", "--output-last-message"), schema), "sandbox": value("--sandbox", "-s"),
    }


GIVEN = claude() if KIND == "claude" else codex()
SCENE = (re.search(r"scene:(run-[a-z0-9-]+)", GIVEN["text"]) or [None, "run-answer-unnamed"])[1]
DO = SCENE.split("-")[1]
WORLD = {}
if os.environ.get("ATELIER_SIFT_TEST_SERVER") and GIVEN["schema"]:
    call = json.dumps({**GIVEN, "kind_of_agent": KIND, "argv": ARGS, "pid": os.getpid()}).encode()
    WORLD = json.load(urllib.request.urlopen(urllib.request.Request(os.environ["ATELIER_SIFT_TEST_SERVER"] + "/ai", call), timeout=60))
    DO, GOOD = WORLD["does"], WORLD["answer"]
    PAGES = WORLD["sources"]
    time.sleep(WORLD["seconds"])


def log(suffix, line):
    folder = os.environ.get("WATCHER_CALLS")
    if folder:
        with open(f"{folder}/{SCENE}.{suffix}", "a", encoding="utf-8") as file:
            file.write(json.dumps(line) + "\n")


def say(event):
    print(json.dumps(event), flush=True)


def end(code):
    log("ends", {"pid": os.getpid(), "at": time.time()})
    sys.exit(code)


def claude_result(text, subtype="success", failed=False, cost=0.0125, **more):
    model = GIVEN["model"] or "claude-stand-in-5"
    result = {
        "type": "result", "subtype": subtype, "is_error": failed,
        # `usage` leaves out the search's own request; `modelUsage` has every one.
        "usage": {"input_tokens": 300, "output_tokens": 40, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0},
        "modelUsage": {model: {"inputTokens": 400, "outputTokens": 60, "cacheReadInputTokens": 0, "cacheCreationInputTokens": 0, "costUSD": cost}},
        **({} if text is None else {"result": text}), **({} if cost is None else {"total_cost_usd": cost}), **more,
    }
    say(result)
    end(1 if failed else 0)


def claude_failed(kind, status, text, **more):
    if STREAMED:
        say({"type": "assistant", "error": kind, "message": {"role": "assistant", "content": [{"type": "text", "text": text}],
             "stop_reason": more.get("stop_reason", "stop_sequence")}})
    claude_result(text, failed=True, cost=more.pop("cost", 0), api_error_status=status, terminal_reason="api_error", **more)


def codex_failed(text):
    if "--json" in ARGS:
        say({"type": "error", "message": f"Reconnecting... 1/5 ({text})"})
        say({"type": "error", "message": text})
        say({"type": "turn.failed", "error": {"message": text}})
        print("WARNING: This thread is configured to ask a human for approval.", file=sys.stderr)
    else:
        print(f"ERROR: {text}", file=sys.stderr)
    end(1)


STREAMED = KIND == "codex" or value("--output-format") == "stream-json"
CHILD = subprocess.Popen(["sleep", "30"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) if DO == "hang" else None
log("runs", {**GIVEN, "kind": KIND, "argv": ARGS, "pid": os.getpid(), "child": CHILD and CHILD.pid, "cwd": os.getcwd(), "at": time.time()})

if DO == "hang":
    time.sleep(30)
    end(0)
if DO == "slow":
    time.sleep(0.8)

if KIND == "claude":
    if STREAMED:
        say({"type": "system", "subtype": "init", "model": GIVEN["model"] or "claude-stand-in-5", "tools": GIVEN["tools"]})
    if DO == "limit":
        claude_failed("rate_limit", 429, f"You've hit your session limit · resets {RESET['claude']}")
    if DO == "signedout":
        claude_failed("authentication_failed", 401, "Failed to authenticate: OAuth session expired and could not be refreshed")
    if DO == "model":
        claude_failed("model_not_found", 404, f"There's an issue with the selected model ({GIVEN['model']}). It may not exist or you may not have access to it.")
    if DO == "offline":
        claude_failed("server_error", None, "API Error: Connection refused — a firewall or proxy may be blocking it (ECONNREFUSED)")
    if DO == "refusal":
        claude_failed("invalid_request", None, "API Error: Haiku 4.5 can't help with this. Start a new session to continue.", stop_reason="refusal", cost=0.00022)
    if DO == "retries":
        claude_result(None, "error_max_structured_output_retries", True, terminal_reason="structured_output_retry_exhausted",
                      errors=["Failed to provide valid structured output after 5 attempts"])
    if GIVEN["web"] and STREAMED:
        results = [{"title": page["title"], "url": page["url"]} for page in PAGES]
        say({"type": "user", "message": {"role": "user", "content": [{"tool_use_id": "t1", "type": "tool_result", "content": f"Links: {json.dumps(results)}"}]},
             "tool_use_result": {"query": "stub", "results": [{"tool_use_id": "s1", "content": results}, "found"]}})
        for at, page in enumerate(page for page in PAGES if page.get("opened")):
            say({"type": "user", "message": {"role": "user", "content": [{"tool_use_id": f"f{at}", "type": "tool_result", "content": "What the page says."}]},
                 "tool_use_result": {"bytes": 2048, "code": 200, "codeText": "OK", "result": "What the page says.", "durationMs": 12, "url": page["url"]}})
else:
    say({"type": "thread.started", "thread_id": "t1"}) if "--json" in ARGS else None
    if DO == "limit":
        codex_failed(f"You’ve hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit https://chatgpt.com/settings/usage to purchase more credits or try again at {RESET['codex']}.")
    if DO == "signedout":
        codex_failed("unexpected status 401 Unauthorized: Incorrect API key provided, url: https://api.openai.com/v1/responses")
    if DO == "model":
        codex_failed(f"The requested model '{GIVEN['model']}' does not exist.")
    if DO == "offline":
        # Codex never gives up on a missing network by itself.
        for _ in range(100):
            if "--json" in ARGS:
                say({"type": "error", "message": "Reconnecting... waiting for network (Connection failed: error sending request)"})
            time.sleep(0.3)
        end(1)
    if GIVEN["web"] and "--json" in ARGS:
        for page in [page for page in PAGES if page.get("opened")]:
            say({"type": "item.completed", "item": {"id": "i1", "type": "web_search", "call_id": "w1", "query": page["url"], "action": {"type": "open_page", "url": page["url"]}}})

ANSWERS = {"mismatch": {"score": 500, "why": "Too high."}, "partial": {"score": 71}}
answer = ANSWERS.get(DO, GOOD)
text = "This is not JSON." if DO == "prose" else "" if DO == "empty" else "```\nFix the thing\n\nBody.\n```" if DO == "fence" else None
if DO == "watch":
    text = json.dumps({"entries": [], "warnings": [], "drift": [], "asks": []})
if DO == "grid":
    text = json.dumps({"gaps": [{"scenario": "the sun low on the horizon"}]})
if text is None:
    text = json.dumps(answer) if GIVEN["schema"] else "The answer."

if KIND == "claude":
    more = {"structured_output": answer} if GIVEN["schema"] and DO != "prose" else {}
    if STREAMED:
        say({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}], "stop_reason": "end_turn"}})
    claude_result(text, cost=None if DO == "nocost" else 0.0125, **more)
if "--json" in ARGS:
    say({"type": "item.completed", "item": {"id": "i2", "type": "agent_message", "text": text}})
    say({"type": "turn.completed", "usage": {"input_tokens": 400, "cached_input_tokens": 0, "cache_write_input_tokens": 0, "output_tokens": 60, "reasoning_output_tokens": 5}})
else:
    print(text)
if value("-o", "--output-last-message"):
    with open(value("-o", "--output-last-message"), "w", encoding="utf-8") as file:
        file.write(text)
end(0)
