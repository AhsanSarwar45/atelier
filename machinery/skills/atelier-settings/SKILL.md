---
name: atelier-settings
description: App controls, settings, permissions and undo.
---

# Settings

- The user asks for a setting, signs in or confirms: find the control with
  `atelier app find TEXT`, then `atelier app show CONTROL NAME=VALUE`. Never write a
  settings link, directions to a page or a provider's own command.
- Change one yourself:
  1. `atelier settings search TEXT --json`.
  2. `atelier settings describe KEY --json`: scope, source, allowed values. Use the
     narrowest authorized scope.
  3. `atelier settings set KEY VALUE --project ID --dry-run --json`, then without
     `--dry-run`. Verify with `atelier settings get KEY --project ID --json`.
- Back to the default: `atelier settings reset KEY`. Undo:
  `atelier history --json`, `atelier undo CHANGE_ID --json`.
- `atelier settings set NAME` with JSON on stdin replaces the whole group. Prefer a
  dotted key.
- Before delegating restricted actions: `atelier permissions show self`.
- No credentials in arguments.
