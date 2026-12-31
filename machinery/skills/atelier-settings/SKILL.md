---
name: atelier-settings
description: Read before reading or changing the app's settings, such as the new chat defaults, search or updates, when a connector (Slack, Google, GitHub, an MCP server) is missing or signed out, or before showing the user one of the app's controls (a sign-in, a plugin switch, a settings page).
---

# Atelier settings

| Do | Run |
|---|---|
| List the settings an agent may read and change | `atelier settings list` |
| Print one group as JSON | `atelier settings get NAME` |
| Replace one group | `atelier settings set NAME` with the JSON on stdin or `--input FILE` |
| Find the control that does something | `atelier app find TEXT` |
| List every control | `atelier app controls` |
| Show the user a setting or a settings page, live in the chat | `atelier app show CONTROL NAME=VALUE ...` |
| List the connectors and MCP servers of this chat, and what the user can connect | `atelier connector list [WORDS]` |
| Show the user a connector or an MCP server, to connect it, sign in or turn it on | `atelier connector show NAME` |
| Show the user a sign-out | `atelier mcp logout ID` |
| List or search plugins | `atelier plugin list`, `atelier plugin find WORDS` |
| Show the user a plugin, to install it or turn it on | `atelier plugin show ID` |
| Turn an installed plugin on or off yourself | `atelier plugin enable ID`, `atelier plugin disable ID` |

- `set` replaces the whole group. Read it with `get`, change only the fields
  you mean to, and send it all back.
- Change a setting only when the user asks. Remote access is the user's to
  change in the app.

## App controls

A control is one thing the user can see or change in the app. `app find`
prints the command that shows each match, and its actions with who takes
them:

- **you may run**: run its command yourself, when the user asked for it.
- **the user does** or **the user confirms**: show the control.

Showing a control draws the app's own settings in the chat, live: the user
changes them there. A link to the page is under it already. So when the user
asks for a setting, or where one is, run the command that shows it. Never
write a link to a settings page, describe the way to one, or name a provider's
own command, such as its `mcp login`.

## Connectors, MCP servers and plugins

A connector is one sign-in to a service such as Slack, or one MCP server,
that Atelier gives to the agents of every provider. The user connects it once,
and picks its accounts and projects. A plugin belongs to one provider.

`atelier connector list` says what this chat has, by the name of each server,
what needs the user first and why, and which services the user can connect.
When you need something that is not in this chat:

1. Run `atelier connector show NAME`. `NAME` is a service or a server from the
   list, or the address or the command of any other MCP server, such as
   `atelier connector show https://mcp.example.com/mcp`. For a plugin, run
   `atelier plugin show ID`. The chat shows the one step that is missing:
   Connect, Sign in, Turn on or Install.
2. End your turn. Atelier tells you in this chat when it is ready, with the
   name of its server, and you carry on.

- Only the user gives access. Never ask for a token, and never add an MCP
  server to a provider's own files or with a provider's own command, unless
  the user names that file or command.
- If the user goes on without it, carry on without it.
- If a tool is still missing after Atelier said it is ready, run `atelier chat
  reload` once and follow its instructions.
