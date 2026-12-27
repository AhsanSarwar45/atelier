---
name: atelier-settings
description: Read before reading or changing the app's settings, such as the new chat defaults, search or updates, or before showing the user one of the app's controls (an MCP sign-in, a plugin switch, a settings page).
---

# Atelier settings

| Do | Run |
|---|---|
| List the settings an agent may read and change | `atelier settings list` |
| Print one group as JSON | `atelier settings get NAME` |
| Replace one group | `atelier settings set NAME` with the JSON on stdin or `--input FILE` |
| Find the control that does something | `atelier app find TEXT` |
| List every control | `atelier app controls` |
| Show the user a control in the chat | `atelier app show CONTROL NAME=VALUE ...` |
| List MCP servers and their sign-in state | `atelier mcp list`, or with `--provider PROVIDER` for another provider than this chat's |
| Show the user an MCP sign-in or sign-out | `atelier mcp login ID` or `atelier mcp logout ID` |
| List plugins, or turn one on or off | `atelier plugin list`, `atelier plugin enable ID`, `atelier plugin disable ID` |

- `set` replaces the whole group. Read it with `get`, change only the fields
  you mean to, and send it all back.
- Change a setting only when the user asks. Remote access is the user's to
  change in the app.

## App controls

A control is one thing the user can see or change in the app. `app find`
prints each match with its page and actions. Each action says who takes it:

- **you may run**: run its command yourself, when the user asked for it.
- **the user does** or **the user confirms**: run `atelier app show`
  with the control and its params, or the action's command. The chat shows
  the user the app's own control, live, with a link to its page.

For a server that is not signed in, run `atelier mcp login ID`. Never tell
the user to run `claude mcp login`, `codex mcp login` or another
provider command for something a control does.

After sign-in succeeds or a plugin is enabled, Atelier reloads affected
chats automatically. If the tool is still missing, run `atelier chat reload`
once and follow its instructions. If it remains unavailable, check the
server or plugin status with `atelier mcp list` or `atelier plugin list`.
