---
name: atelier-chats
description: Read before listing, reading, renaming or moving this project's chats, or moving this chat to another worktree.
---

# Atelier chats

| Do | Run |
|---|---|
| List this project's chats | `atelier chat list [--all]` |
| Read a whole chat | `atelier chat read ID` |
| Rename a chat | `atelier chat rename ID TITLE` |
| Move this chat to a worktree | `atelier chat move NAME\|PATH` |
| Move this chat to a new worktree | `atelier chat move --new BRANCH [--name NAME]` |

- `list` shows each chat's ID, state, provider and title for the project of the
  folder the command runs in; `--all` lists every project's chats.
- Read another chat only when the task needs what was said there.
- Rename a chat only when the user asks.
- `chat move` moves the chat it runs in, when the current turn ends. End
  your reply after running it. The app then moves the chat and tells you
  where it works, and you continue there. `NAME` is a worktree's folder name
  or branch, as `atelier worktree list` shows them.
- `--new BRANCH` makes a worktree on a new branch, beside the project's other
  worktrees, and names it after the branch unless `--name` is given.
- Uncommitted changes stay in the folder the chat left. Commit them, or copy
  the files you need, before moving.
- Move only when the user asks, or when a task is to be done in a worktree.
