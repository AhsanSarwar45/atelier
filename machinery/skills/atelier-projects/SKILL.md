---
name: atelier-projects
description: Projects, worktrees and project settings.
---

# Projects and worktrees

- `atelier project show` and `atelier project set` act on this chat's project;
  pass an ID for another. Workers reach only their own.
- `project set` takes only the changed fields, in the shape of `settings` from
  `atelier project show --json`. Text and lists replace the old value; `null`
  clears. Verify with `project show`.

```json
{"manifest": {"project": {"summary": "…"},
  "tasks": {"visual_files": [".tsx"], "harness": ["vitest.config.ts"], "test_command": "npm test"}},
 "instructions": "…"}
```

- Every worktree shares the project's settings. An existing `.atelier` folder is
  imported once.
- `atelier worktree delete` removes the folder for good and moves its chats to the
  project folder. Delete only what the user asked to remove; `--force` drops
  uncommitted changes.
