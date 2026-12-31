---
name: atelier-browser
description: Screen checks and manual Chrome setup.
---

# Browser

- Read [the screen-check guide](references/screen-check.md) before the first
  `atelier tool screen-check`. It uses its own throwaway Chrome.
- No `chrome` server: `atelier tools` says why. Then start Chrome with
  `atelier tool chrome up --headless` and stop it with
  `atelier tool chrome down`; `atelier tool chrome down --wipe` also deletes the
  profile.
- Never stop Chrome by name, attach to a port or profile outside this worktree,
  use another browser MCP server that shares a profile, or run
  `atelier tool chrome mcp` yourself.
