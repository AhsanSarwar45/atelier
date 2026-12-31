---
name: atelier-chats
description: Chat creation, settings, messages and files.
---

# Chats

## Create and change

- Pick an account with `atelier-accounts`, then
  `atelier chat create --provider PROVIDER --account ID --selection preferred --text "BRIEF" --json`.
  Reuse `--request-id KEY` when retrying.
- Verify account, model and state with `atelier chat show ID --json`. A queued
  chat has not started.
- One setting: `atelier chat set ID --effort LEVEL`. During a turn:
  `atelier chat switch ID --account ACCOUNT --apply after-turn`.
- Stop ends the turn. Close ends the process and keeps history;
  `atelier chat resume ID` reopens it.
- Rename or move a chat only when the user asks, or when a task belongs in a
  worktree.
- `atelier chat reload` and `atelier chat move` act when the turn ends: end your
  turn, and Atelier continues this chat. Do not reload twice for one change.
- Uncommitted changes stay in the folder a chat leaves. Commit or copy them first.

## Messages

- `atelier chat send ID` goes in after its current tool call. `--urgent`
  interrupts; `--queue` waits for the end of the turn. Limit: 10 messages in 10
  minutes per chat.
- Answer an `<atelier_chat_message>` with `--reply-to` its message ID, only if it
  needs an answer.
- Another chat edited your file: same folder, reread it before editing; another
  worktree, expect a merge conflict.
