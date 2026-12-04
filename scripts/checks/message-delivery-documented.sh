#!/bin/sh
# The three ways a message reaches a chat in a turn (after its current tool
# call by default, --urgent now, --queue at the turn's end) are documented
# for the user and for agents, and the command list offers both flags.
missing=""
has() { grep -q -- "$2" "$1" 2>/dev/null || missing="$missing\n  $1 lacks \"$2\""; }
lacks() { ! grep -q -- "$2" "$1" 2>/dev/null || missing="$missing\n  $1 still says \"$2\""; }
for file in docs/designs/team-chats.md docs/designs/orchestrator-workers.md docs/designs/watchers-and-topics.md \
  machinery/skills/atelier/SKILL.md machinery/skills/atelier-chats/SKILL.md machinery/skills/atelier-workers/SKILL.md \
  server/src/workbench/session_policy.rs; do
  has "$file" 'after its current tool call'
done
has server/src/commands.rs '"chat send", "ID \[--urgent | --queue\]'
has server/src/commands.rs '"tool worker send", "ID \[--urgent | --queue\]'
has server/src/workbench/cli.rs 'worker send ID \[--urgent | --queue\]'
has server/src/workbench/app_cli.rs 'chat send ID \[--urgent | --queue\]'
lacks machinery/skills/atelier-chats/SKILL.md 'waits until the turn ends. Use `--urgent`'
# One name for each choice everywhere: --urgent and --queue, never --now.
for file in server/src/workbench/cli.rs server/src/commands.rs server/src/workbench/session_policy.rs \
  machinery/skills/atelier-workers/SKILL.md docs/designs/orchestrator-workers.md; do
  lacks "$file" 'send ID \[--now'
  lacks "$file" '--now |'
done
lacks server/src/workbench/cli.rs '"--queue" | "--now"'
lacks server/src/routes/workbench/watchers.rs "the rest wait for the chat's turn to end"
if [ -n "$missing" ]; then printf "message delivery FAILED: not documented:$missing\n"; exit 1; fi
echo "message delivery documented"
