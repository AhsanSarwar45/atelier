---
name: atelier-connectors
description: Connectors (Slack, Google, GitHub and others), MCP servers, plugins and marketplaces. Read when one is missing, off or signed out.
---

# Connectors, MCP servers and plugins

A connector is one sign-in to a service, or one MCP server, that Atelier gives
to the agents of every provider. The user connects it once and picks its accounts
and projects. A plugin belongs to one provider.

`atelier connector list` says what this chat has, what needs the user first and
why, and which services the user can connect. `atelier plugin list` and
`atelier plugin find WORDS` do so for plugins.

## Something is not in this chat

1. Run `atelier connector show NAME`. `NAME` is from the list, or the address or
   the command of any other MCP server. For a plugin run `atelier plugin show ID`.
   The chat draws the missing step: Connect, Sign in, Turn on or Install.
2. End your turn. Atelier tells you in this chat when it is ready, with the name
   of its server. Then carry on. If the user goes on without it, so do you.
3. If a tool is still missing then, run `atelier chat reload` once.

- Only the user gives access. `add`, `login`, `enable`, `logout` and `remove` show
  the control in the chat and change nothing themselves.
- Never ask for a password or a token. Never add an MCP server to a provider's own
  files or with its own command, unless the user names that file or command.

## Direct changes

When the user asks, do these yourself and verify with `atelier connector list`:

- `atelier connector disable NAME` takes it from this project, or from the whole
  account with `--all-projects`.
- `atelier connector configure NAME --data JSON` sets its `label`, or `"access": "read"`.
- `atelier connector cancel NAME` ends a sign-in that is waiting.
- `atelier connector tools NAME` lists its tools.
- `atelier mcp enable ID --source SOURCE` and `disable` switch an account's own
  server. `SOURCE` is in `atelier connector list --json`.
- `atelier plugin enable ID` and `disable` switch an installed plugin.

If a connector fails, run `atelier doctor --connector NAME`.
