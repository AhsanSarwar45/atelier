---
name: atelier-projects
description: Projects, worktrees and project settings.
---

# Atelier projects and worktrees

| Do | Run |
|---|---|
| List the projects Atelier knows | `atelier project list` |
| Read this project and its settings | `atelier project show` |
| List this project's worktrees | `atelier worktree list` |
| Delete a worktree and its folder | `atelier worktree delete PATH [--force]` |

- These act on the project of the folder the command runs in.
- `worktree delete` removes the folder for good and moves its chats to the
  project folder. It refuses the project's main checkout, a worktree whose chat
  is working, and one with uncommitted changes unless `--force` is given.
  Delete only a worktree the user asked to remove.
