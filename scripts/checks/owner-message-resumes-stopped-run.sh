#!/usr/bin/env bash
# The user's own prompt to a chat (prompt.send, or prompt.push of one they
# queued) resumes that chat's stopped workflow run. Messages from other chats
# go through tell_chat, not this handler, and must not.
set -euo pipefail
file=server/src/routes/workbench.rs
body=$(awk '/^async fn command\(/,/^}/' "$file")
if grep -q "workflow_runs::resumed_by_owner" <<<"$body" \
  && grep -q "CommandKind::PromptPush" <<<"$body"; then
  echo "PASS: the command handler resumes a stopped run on the user's prompt"
else
  echo "FAIL: the command handler does not resume a stopped run on the user's prompt"
  exit 1
fi
