---
name: atelier-workers
description: Read before starting, messaging, reading or stopping worker chats from an orchestrator chat.
---

# Atelier workers

An orchestrator chat hands work to worker chats in the same project. Each
worker is a full chat the owner can open. Give one worker one clear job.

| Do | Run |
|---|---|
| Start a worker | `atelier tool worker start --title TITLE [--brief FILE \| --text TEXT]` |
| Send a worker a message | `atelier tool worker send ID [--now] [--message FILE \| --text TEXT]` |
| List this chat's workers | `atelier tool worker list` |
| Read a worker's latest turn, or all of it | `atelier tool worker read ID [--all]` |
| Stop a worker's turn | `atelier tool worker stop ID` |

- With neither `--brief`/`--message` nor `--text`, the text comes from stdin.
- A brief says the goal, the files or area, what done looks like and what the
  worker must not touch. The worker does not see this chat.
- A message to a busy worker waits until its turn ends; `--now` interrupts
  the turn instead.
- `list` shows each worker's ID, state and title. Read a worker after it
  finishes rather than polling it.
