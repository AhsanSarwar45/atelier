---
name: atelier-projects
description: Read before listing projects or worktrees, reading or changing a project's settings, or deleting a worktree.
---

# Atelier projects and worktrees

| Do | Run |
|---|---|
| List the projects Atelier knows | `atelier project list` |
| Read this project and its settings | `atelier project show` |
| Change this project's settings | `atelier project set < changes.json` |
| List this project's worktrees | `atelier worktree list` |
| Delete a worktree and its folder | `atelier worktree delete PATH [--force]` |

- These act on the project of the folder the command runs in. A project has one
  set of settings, in Atelier's data folder, the same for every worktree.
- `project set` takes the JSON `project show` prints, with only the fields to
  change: `{"manifest": {"project": {"summary": "…"}, "tasks": {"visual_files":
  [".tsx"], "harness": ["vitest.config.ts"], "test_command": "npm test"}},
  "instructions": "…"}`. Text and lists are replaced whole; `null` clears one.
- Skills, commands and styles change with `atelier library save --scope
  project`, task types with `atelier task types`, workflows with `atelier
  workflow save`.
- Never write settings to an `.atelier` folder in a repository or worktree:
  Atelier does not read it.
- `worktree delete` removes the folder for good and moves its chats to the
  project folder. It refuses the project's main checkout, a worktree whose chat
  is working, and one with uncommitted changes unless `--force` is given.
  Delete only a worktree the user asked to remove.
