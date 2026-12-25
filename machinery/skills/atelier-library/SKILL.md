---
name: atelier-library
description: Read before changing instructions, skills, commands or output styles, or reading a pinned skill.
---

# Atelier library

The library holds the instructions, skills, commands and output styles every
chat gets. Global scope reaches every project; project scope reaches this
project and its worktrees.

## Editing agent guidance

When asked to change instructions, skills, commands or output styles, edit
Atelier's library, not provider files, unless the user names a provider file.
Project-specific guidance goes in project scope. Reusable conditional rules go
in global scope.

- Find the real files with `atelier tool skills locations [--project PATH]`.
  Never guess paths or use provider folders.
- A skill is `skills/<id>/SKILL.md` under the returned scope, with its scripts,
  references and assets beside it. An optional `atelier.json` sets conditions,
  requirements, parameters and `automatic` (false for commands).
- Project baseline text goes in `instructions.md`. Global baseline text is
  `general_instructions` in `library.json`. Text-only items and output styles
  (`kind: "output_style"`) also live in `library.json`.
- The user can edit in Settings → Agent guidance. To edit by API, GET and then
  PUT `/api/settings/library` on the running Atelier. Add
  `?path=<URL-encoded absolute project folder>` for project scope. Keep
  unrelated fields and send back `{library, revision, source_revision}` from the
  GET, so a stale write is refused.
- Never edit `library-snapshots/` or `skill-bundles/`; they are pinned copies.
  Saving guidance in Settings reloads affected chats automatically. After
  a direct file edit, run `atelier chat reload` to refresh this chat.

## Commands

| Do | Run |
|---|---|
| Find the library's files | `atelier tool skills locations [--project PATH]` |
| See the library as this folder resolves it, as JSON | `atelier tool skills list` |
| Read a skill pinned for this chat, or one of its resources | `atelier tool skills read REVISION ID [RESOURCE]` |
| Serve pinned skills to an MCP client (the app does this) | `atelier tool skills mcp REVISION` |
| List one scope's items | `atelier library list [--scope global\|project]` |
| Read one item, with its resources | `atelier library show ID` |
| Add or replace an item | `atelier library save --scope global\|project` with the item as JSON on stdin or `--input FILE` |
| Delete an item | `atelier library delete ID --scope global\|project` |

- `library save` needs `id`, `name`, `kind` (`instruction`, `skill`,
  `command` or `output_style`) and `content`. Copy the shape of an existing
  item from `atelier library show ID`. Saving an existing ID replaces it.
- A skill kept as a folder (`skills/<id>/SKILL.md`) is edited as a file, not
  with `library save`.
- Deleting is permanent. Delete only an item the user asked to remove.
