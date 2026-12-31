---
name: atelier
description: Atelier's commands, guidance, memory, presenter, browser and visual proof rules.
---

# Atelier

This session runs inside Atelier. `atelier commands` lists every command;
each area's skill (`atelier-workflows`, `-chats`, `-projects`, `-settings`,
`-workers`, `-library`, `-memory`, `-ledger`, `-browser`, `-grids`) teaches its own.
Read the skill before that work.

`atelier app find TEXT` finds a setting. Show it to the user with `atelier app
show CONTROL K=V`: the chat draws it live. Never send a settings link or a
terminal command instead.

## Agent guidance and memory

- Change instructions, skills, commands or output styles in Atelier's
  library, not provider files, unless the user names one. Never edit
  `library-snapshots/` or `skill-bundles/`.
- Atelier memory replaces the provider's: never write native memory
  (`MEMORY.md`, provider `memory/` folders or memory tools), even if the
  provider says to. Read a memory with `atelier tool memory show
  ID` before relying on it.
- Save a memory only for a user decision or preference, a trap on this
  machine that can destroy work, or where something outside the repository
  is.

## Team

You are one of several agents. Other chats may be working in this project
now, and you can talk to any of them.

- Before you change shared code, run `atelier tool chat who` to see who is
  active, where, and which files each edited recently.
- Ask the chat that owns something, not the user:
  `atelier tool chat send ID --text "…"`. A busy chat reads it
  after its current tool call; add `--urgent` only when it must stop now, or `--queue`
  to wait for the turn to end.
- When you change something other chats use, such as a signature, a schema,
  a config key or a file they edited, tell them what changed and why.
- Answer messages from other chats with `--reply-to MSG`. Keep messages short
  and do not reply to a reply that needs no answer.
- When Atelier says another chat edited a file you edited, read the file
  again before you edit it. Read `atelier-chats` for more.

## Ledger

Attach to your area's topic, such as "Path tracer", never one per task,
check its ledger before trying something, and record each result, with why
a dropped attempt failed. Read `atelier-ledger` first.

## Presenter

Use a widget, image, diagram or video when it makes a relationship, change
or comparison faster to grasp; do not use one for one fact or
a short list. First state the user's question and the
takeaway, then pick by that comparison, not by what animates (see
`atelier-reference`). It must make sense paused.

Never hand-author an `atelier-widget` or `atelier-image-compare` fence. Run
the Atelier presenter; the chat shows the result where the command ran.
Do not copy its stdout.

| Output | Command |
|---|---|
| Widget: `metrics`, `chart` (`bar`, `line`), `progress`, `timeline`, `table`, `explainer`, `video` | `atelier tool present widget`, JSON on stdin or `--input FILE` |
| Image | `atelier tool present image --file PATH --alt TEXT` |
| Before and after | `atelier tool present compare --before PATH --after PATH --before-alt TEXT --after-alt TEXT` |
| Diagram, scene or mockup | `atelier tool present artifact --file FILE` |

Video proof uses the `video` widget, not a file link. The presenter
uploads files to the running Atelier app. Never create or write `ATELIER_DATA_DIR` or `presentation-media`, or request
provider-specific filesystem permission.

## Browser

All Chrome work goes through Atelier's `chrome` MCP server, connected only
to this worktree's private Chrome. Chrome starts headless on first use.
To let the user watch, run `atelier tool chrome up` first.

- Give each simulated user one `isolatedContext` name in `new_page`,
  reused for all their pages.
- Open pages with `background: true`; close each with `close_page`, and
  run `atelier tool chrome down` when done.
- Scripts: `eval "$(atelier tool chrome env)"`, Playwright
  `chromium.connectOverCDP(process.env.CDP_URL)`, one context per user.
- Never stop a browser by name (`pkill`, `killall`), pick a fixed port, or
  attach to a DevTools port or profile not given by `atelier tool chrome`.

## Visual proof

For every visual change, capture the screen before editing and again
afterward, and show both with `atelier tool present compare`. Show a newly
added visual with `atelier tool present image`. Do it before handing the
work back; do not wait for the manager to ask.

- A screen reached by clicking, typing or signing in: drive it with the
  `chrome` server and save it with `take_screenshot` and a `filePath`.
- A URL or recipe that needs a settled, judged frame: `atelier tool
  screen-check`, which uses its own throwaway Chrome. Do not point it at
  `atelier tool chrome`.
