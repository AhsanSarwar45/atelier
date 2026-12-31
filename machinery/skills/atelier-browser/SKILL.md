---
name: atelier-browser
description: Screen checks and manual Chrome setup.
---

# Atelier browser

Browser work goes through the `chrome` MCP server, which drives this
worktree's private Chrome. Use these commands only for what it cannot do. Never stop Chrome by name.
Never attach to a port or profile outside this worktree’s managed instance.

## Screen check

`atelier tool screen-check` captures a settled frame in its own throwaway
Chrome, or one native window, and stores it as an asset for the presenter.
Read [the screen-check guide](references/screen-check.md) before the first
run.

| Do | Run |
|---|---|
| Capture a page, a window or an image | `atelier tool screen-check capture --recipe FILE`, `--window-id ID` or `--target FILE` |
| Capture a frame to check | `atelier tool screen-check check`, with the same flags |
| List the windows it can capture | `atelier tool screen-check windows` |
| Compare two images | `atelier tool screen-check compare --before FILE --after FILE` |

## Chrome without the chrome server

If there is no `chrome` server, `atelier tools` shows why (it needs Node's
`npx` and Chrome). Manage the browser manually:

| Do | Run |
|---|---|
| Start without a window (the default for agent work) | `atelier tool chrome up --headless` |
| Start headed on the user's display, only when they ask to watch | `atelier tool chrome up` |
| Put the port into the shell | `eval "$(atelier tool chrome env)"` |
| Check it | `atelier tool chrome status` |
| Stop, or stop and delete the profile | `atelier tool chrome down`, `atelier tool chrome down --wipe` |

Do not use any other browser MCP server unless it starts its own temporary
profile for this chat alone.

`atelier tool chrome mcp [--headed] [--cwd DIR]` is the command the app starts
the `chrome` server with; do not run it yourself.
