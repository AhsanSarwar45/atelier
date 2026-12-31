---
name: atelier-library
description: Instructions, skills, styles and agent files.
---

# Library

- Global scope reaches every project; project scope this project and its
  worktrees. Edit provider files only if the user names one.
- Find the files with `atelier tool skills locations [--project PATH]`. Never guess
  paths. Never edit `library-snapshots/` or `skill-bundles/`.
- Skill: `skills/<id>/SKILL.md` with its scripts, references and assets. Optional
  `atelier.json`: conditions, requirements, parameters, `automatic`. Edit it as a
  file.
- Baseline text: `instructions.md` for a project, `general_instructions` in
  `library.json` for global.
- Text items and output styles: copy the shape from `atelier library show ID`, then
  `atelier library save --scope global|project` with JSON on stdin. It needs `id`,
  `name`, `kind` (`instruction`, `skill`, `command`, `output_style`) and `content`,
  and replaces an existing ID.
- After editing a file run `atelier chat reload`.
- Deleting is permanent. Delete only what the user asked to remove.
