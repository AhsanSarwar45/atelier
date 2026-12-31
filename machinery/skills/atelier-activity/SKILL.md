---
name: atelier-activity
description: Chat context, inbox, search and events.
---

# Inspect activity

- For the current chat use `atelier status --json`. For project, sessions,
  pending input, accounts and tools use `atelier context --json`.
- Check `atelier inbox waiting` and `atelier inbox errors` for blocked work.
  Limit searches with `--limit N` and quote queries containing spaces.
- Before starting a job, save `atelier events cursor --json`. Wait with
  `atelier events watch --after CURSOR --type TYPE --timeout SECONDS`.
  Resume from the last cursor and verify the target's current state.

Use `atelier capabilities --json` only when you need the entire permitted command
list. For a specific action use `atelier app find TEXT`.
