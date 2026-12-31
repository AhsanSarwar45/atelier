---
name: atelier-recovery
description: Blocked chats, workers and workflow retries.
---

# Recovery

- Inspect first: `atelier doctor --chat ID --json`, or `--worker ID`,
  `--workflow RUN`, `--connector ID`.
- Check queued prompts before sending another copy.
- Sign-in expired or usage limit: read `atelier-accounts`.
- Fix: `atelier doctor --chat ID --fix --json`. Verify the same chat, account and
  pending messages.
- `atelier doctor --workflow RUN --fix` retries in the original worktree and copies a
  missing input from the project root. Approval stages still need the user.
