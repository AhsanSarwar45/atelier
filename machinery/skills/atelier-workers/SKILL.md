---
name: atelier-workers
description: Delegation, worker settings and subagents.
---

# Atelier workers

An orchestrator chat hands work to worker chats in the same project. Each
worker is a full chat the user can open. Give one worker one clear job.

## Configure and delegate

- Read `atelier worker defaults`. If disabled, run `atelier worker enable`.
  Select a compatible account with `atelier-accounts`.
- Start with `atelier worker start --text "BRIEF" --provider PROVIDER --account ID --json`.
  Use a separate file scope and explicit checks for each brief.
- Inspect `atelier worker settings ID`. Use `atelier worker set ID --effort LEVEL`
  or `atelier worker switch ID --account ACCOUNT --apply after-turn`.
  Verify the final settings after any pending switch. For future workers,
  use `atelier worker defaults set`.
- Check `atelier permissions show ID` before assigning restricted work.

## Briefs and follow-ups

| Do | Run |
|---|---|
| Start a worker | `atelier tool worker start --title TITLE [--brief FILE \| --text TEXT] [--despite N --reason TEXT]` |
| Send a worker a message | `atelier tool worker send ID [--queue] [--message FILE \| --text TEXT]` |
| Cancel a queued message | `atelier tool worker cancel ID [MESSAGE_ID]` |
| List this chat's workers | `atelier tool worker list` |
| Read a worker's latest turn, or all of it | `atelier tool worker read ID [--all]` |
| Stop a worker's turn and keep its process | `atelier tool worker stop ID` |
| Close a worker and end its process | `atelier tool worker close ID` |

- With neither `--brief`/`--message` nor `--text`, the text comes from stdin.
- A brief says the goal, the files or area, what done looks like and what the
  worker must not touch. The worker does not see this chat.
- A message to a busy worker goes in after its current tool call.
  `--urgent` interrupts its turn now. `--queue` makes it wait for the end of
  the turn, and the reply gives the message's ID. `cancel` takes back your queued messages,
  never the user's.
- When a worker stops to wait for an answer, Atelier tells you what it asks.
  Reserve personal decisions for the user. Send a message to change course, or stop the worker.
- `list` shows each worker's ID, state and title. Read a worker after it
  finishes rather than polling it.
- Close each worker once you have accepted its work. A stopped or idle worker
  still uses memory; a closed one does not. A message to a closed worker
  starts it again with its context.
- Attach this chat to the work's ledger topic (`atelier-ledger` skill), so
  each worker gets what was already tried with its brief. A brief that
  repeats a settled entry is refused; `--despite N --reason TEXT` sends it
  anyway and keeps the reason.
