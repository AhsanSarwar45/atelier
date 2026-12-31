---
name: atelier-connectors
description: Connectors (Slack, Google, GitHub and others), MCP servers, plugins and marketplaces. Read when one is missing, off or signed out.
---

# Connectors, MCP servers and plugins

A connector is one sign-in or MCP server shared by every provider. A plugin
belongs to one provider.

- Use Atelier's connectors. Never use your own MCP server, connector search or
  sign-in for the same service.
- This chat's connectors and the services to connect:
  `atelier connector list [WORDS]`. Plugins: `atelier plugin list`,
  `atelier plugin find WORDS`.
- Missing, off or signed out: `atelier connector show NAME|ADDRESS|COMMAND` or
  `atelier plugin show ID` draws the step in the chat. End your turn; Atelier
  tells you when it is ready. Tool still missing: `atelier chat reload` once.
- Use a provider's own server in other accounts: `atelier connector import NAME`.
- Only the user gives access: `add`, `import`, `login`, `enable`, `logout` and
  `remove` show the control and change nothing.
- Never ask for a password or token. Never edit a provider's MCP configuration
  unless the user names it.
- On request, do these yourself: `atelier connector disable NAME`
  (`--all-projects` for the whole account), `atelier connector configure NAME --data JSON`
  (`label`, `"access": "read"`), `atelier connector cancel NAME`,
  `atelier mcp enable|disable ID --source SOURCE`, `atelier plugin enable|disable ID`.
- Failing: `atelier doctor --connector NAME`.
