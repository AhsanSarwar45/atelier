---
name: atelier-recovery
description: Blocked chats, workers and workflow retries.
---

# Recover a session

Inspect `atelier doctor --chat ID --json` first. Use `--worker ID` for a worker,
`--workflow RUN` for a workflow or `--connector ID` for a connection.

- Check queued prompts before sending another copy.
- For expired sign-in or a usage limit, read `atelier-accounts`. Use compatible
  alternatives unless the caller requires a particular identity.
- Once the cause is clear, use `atelier doctor --chat ID --fix --json`.
  Verify the same chat, account and pending messages after recovery.
- `atelier doctor --workflow RUN --fix` retries in the original worktree.
  It can copy a newly supplied missing input from the project root without
  overwriting an existing file. Approval stages still require the user.
