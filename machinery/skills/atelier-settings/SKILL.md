---
name: atelier-settings
description: Read before reading or changing the app's settings, such as the new chat defaults, search or updates.
---

# Atelier settings

| Do | Run |
|---|---|
| List the settings an agent may read and change | `atelier settings list` |
| Print one group as JSON | `atelier settings get NAME` |
| Replace one group | `atelier settings set NAME` with the JSON on stdin or `--input FILE` |

- `set` replaces the whole group. Read it with `get`, change only the fields
  you mean to, and send it all back.
- Change a setting only when the user asks. Remote access is the owner's to
  change in the app.
