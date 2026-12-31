---
name: atelier-settings
description: App controls, settings, permissions and undo.
---

# Settings

1. Find the key with `atelier settings search TEXT --json`.
2. Inspect `atelier settings describe KEY --json` for scope, source,
   allowed values and activation time. Use the narrowest authorized scope.
3. Preview `atelier settings set KEY VALUE --project ID --dry-run --json`.
   Apply without `--dry-run` and verify with `atelier settings get KEY --project ID --json`.
   For another scope substitute the relevant flag throughout.
4. To inherit defaults, use `atelier settings reset KEY` with the same scope.
   For a reversible edit use `atelier history --json` and `atelier undo CHANGE_ID --json`.
   If a revision changed, reread it before retrying.

`atelier settings set NAME` with JSON on stdin replaces a whole group.
Read `atelier settings get NAME` first and preserve unrelated fields.
Prefer a single dotted key when available.

## Controls

Use `atelier app find TEXT` to find a control. Run authorized agent actions directly.
When the user asks for a setting or where one is, signs in or confirms, run
`atelier app show CONTROL NAME=VALUE`. The chat draws the app's own settings there,
live, with a link to the page under it. Never write a settings link, describe the
way to a page, or name a provider's own command such as its `mcp login`.
Read `atelier-connectors` for connectors, MCP servers and plugins. Check
`atelier permissions show self` before delegating restricted actions. Keep
credentials out of command arguments.
