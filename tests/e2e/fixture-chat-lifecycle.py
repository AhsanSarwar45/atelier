#!/usr/bin/env python3
"""Deterministic ACP peer for interruption lifecycle tests; never runs a model."""
import json
import os
import sys
import threading
import time
from pathlib import Path

session = "lifecycle-" + str(os.getpid())
output_lock = threading.Lock()
turn = 0
late_reply = None
# The open request of a turn that ends when it is cancelled ("obey").
obeying = None

def send(value):
    with output_lock:
        print(json.dumps({"jsonrpc": "2.0", **value}), flush=True)

def update(value, thread=None):
    send({"method": "session/update", "params": {"sessionId": thread or session, "update": value}})

def finish_child_while_parent_works(request_id, cwd, root, child):
    while not (cwd / "finish-child").exists():
        time.sleep(0.05)
    update({"sessionUpdate": "subagent_state_update", "subagentSessionId": child, "state": "completed"}, root)
    update({"sessionUpdate": "session_info_update", "title": "Child answer", "_meta": {"codex": {"threadStatus": {"type": "idle", "activeFlags": []}}}}, child)
    update({"sessionUpdate": "tool_call", "toolCallId": "parent-after-child", "title": "Parent still working", "kind": "execute", "status": "in_progress", "rawInput": {"command": "sleep 60"}}, root)
    while not (cwd / "finish-parent").exists():
        time.sleep(0.05)
    update({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "The parent turn completed."}}, root)
    send({"id": request_id, "result": {"stopReason": "end_turn"}})

for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    request_id = request.get("id")
    if method == "initialize":
        result = {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}, "authMethods": [], "agentInfo": {"name": "lifecycle-fixture", "version": "1"}}
    elif method in ("session/new", "session/load"):
        session = request.get("params", {}).get("sessionId", session)
        cwd = Path(request.get("params", {}).get("cwd", "."))
        with (cwd / "lifecycle-pids").open("a") as recorded:
            recorded.write(str(os.getpid()) + "\n")
        result = {"sessionId": session}
    elif method == "session/prompt":
        turn += 1
        update({"sessionUpdate": "tool_call", "toolCallId": "call-" + str(turn), "title": "Check the working tree", "kind": "execute", "status": "in_progress", "rawInput": {"command": "git status"}, "_meta": {"codex": {"toolName": "Bash"}, "claudeCode": {"toolName": "Bash"}}})
        words = " ".join(part.get("text", "") for part in request.get("params", {}).get("prompt", []))
        if "child-idle" in words:
            child = session + "-child"
            update({"sessionUpdate": "subagent_spawned", "subagentSessionId": child, "name": "Researcher", "task": "Check the protocol", "capabilities": {}})
            update({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "The subagent is checking the protocol."}}, child)
            threading.Thread(target=finish_child_while_parent_works, args=(request_id, cwd, session, child), daemon=True).start()
            continue
        if "native-idle" in words:
            late_reply = request_id
            update({"sessionUpdate": "session_info_update", "_meta": {"codex": {"threadStatus": {"type": "idle", "activeFlags": []}}}})
            continue
        if late_reply is not None:
            send({"id": late_reply, "result": {"stopReason": "end_turn"}})
            late_reply = None
        obeying = request_id if "obey" in words else None
        if "crash" in words:
            sys.exit(3)
        if "complete" in words:
            update({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "The new turn completed."}})
            send({"id": request_id, "result": {"stopReason": "end_turn"}})
            def late_update(call):
                time.sleep(0.15)
                update({"sessionUpdate": "tool_call_update", "toolCallId": call, "title": "Check the working tree", "status": "in_progress", "rawInput": {"command": "git status"}})
            threading.Thread(target=late_update, args=("call-" + str(turn),), daemon=True).start()
        # Otherwise never answer the prompt, even after session/cancel.
        continue
    elif method in ("session/cancel", "_atelier/session/stop-all"):
        if obeying is not None:
            update({"sessionUpdate": "tool_call_update", "toolCallId": "call-" + str(turn), "status": "failed"})
            send({"id": obeying, "result": {"stopReason": "cancelled"}})
            obeying = None
        result = {"ok": True}
    else:
        result = {}
    if request_id is not None:
        send({"id": request_id, "result": result})
