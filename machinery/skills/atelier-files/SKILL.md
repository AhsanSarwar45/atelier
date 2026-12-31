---
name: atelier-files
description: Project files, previews and editor tabs.
---

# Files and editor

Resolve paths from this chat's worktree. Use `atelier file list` and
`atelier file read PATH` before writing. Pass the current hash with
`--if-sha SHA` to prevent overwriting a newer edit. On conflict reread the
file and reconcile changes. Check the result with `atelier editor diff`.
Use `atelier file media PATH` for binary previews.
