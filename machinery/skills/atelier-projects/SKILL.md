---
name: atelier-projects
description: Projects, worktrees and project settings.
---

# Atelier projects and worktrees

| Do | Run |
|---|---|
| List the projects Atelier knows | `atelier project list` |
| Read this project and its settings | `atelier project show` |
| Change this project's settings | `atelier project set < changes.json` |
| List this project's worktrees | `atelier worktree list` |
| Delete a worktree and its folder | `atelier worktree delete PATH [--force]` |

- In a chat, `show` and `set` default to that chat’s project. To target another
  project, use `atelier project show ID --json` or `atelier project set ID --input FILE`.
  Workers can only access their own project.
- Send only the fields to change, in the shape of the `settings` object from
  `atelier project show --json`. Text and lists replace the previous value.
  Use `null` to clear an optional field. Verify with `project show`.

```json
{
  "manifest": {
    "project": {"summary": "…"},
    "tasks": {"visual_files": [".tsx"], "harness": ["vitest.config.ts"], "test_command": "npm test"}
  },
  "instructions": "…"
}
```

- Every worktree shares the project’s settings in Atelier’s data folder.
  Atelier imports an existing `.atelier` folder once from the main checkout.
  Use the CLI for later changes.
- Skills, commands and styles change with `atelier library save --scope
  project`, task types with `atelier task types`, workflows with `atelier
  workflow save`.
- `worktree delete` removes the folder for good and moves its chats to the
  project folder. It refuses the project's main checkout, a worktree whose chat
  is working, and one with uncommitted changes unless `--force` is given.
  Delete only a worktree the user asked to remove.
