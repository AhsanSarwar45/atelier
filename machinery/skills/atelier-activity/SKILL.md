---
name: atelier-activity
description: Chat context, inbox, search and events.
---

# Activity

- This chat: `atelier status --json`. Project, sessions, accounts and tools:
  `atelier context --json`.
- Blocked work: `atelier inbox waiting`, `atelier inbox errors`.
- Waiting for an event: save `atelier events cursor --json` before starting the
  job, then `atelier events watch --after CURSOR --type TYPE --timeout SECONDS`.
  Verify the target's current state.
