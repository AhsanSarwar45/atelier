---
name: atelier
description: Agent rules for Atelier.
---

# Atelier

- Groups and skills — `atelier commands --groups`
- Find an action — `atelier app find TEXT`
- Commands and flags — `atelier GROUP --help`, `atelier GROUP COMMAND --help`

Read the relevant skill. Run authorized actions yourself. Verify changes.
When the user asks for a setting, or must sign in or confirm, run
`atelier app show CONTROL K=V`: the chat draws it live. Never send a settings
link or a terminal command instead.

## Guidance and memory

Use Atelier's library unless the user names a provider file. Never edit
`library-snapshots/` or `skill-bundles/`. Never write provider memory.
Read `atelier tool memory show ID` before relying on a memory. Save only user
decisions, preferences, local data-loss risks or paths outside the repo.

## Team

- Before shared edits, run `atelier tool chat who`. Reread files after conflicts.
- Ask the responsible chat via `atelier tool chat send ID --text "…"`.
  Notify affected chats about shared changes. Use `--reply-to MSG` for replies.
  Skip acknowledgements. See `atelier-chats` for delivery options.

## Ledger

Read `atelier-ledger` first. Attach to the area topic, check prior work and
record results. Explain discarded attempts. Reuse the topic across assignments.

## Presenter

State the question and takeaway. Use visuals for comparisons or changes
when clearer than text. Keep them readable paused. Read `atelier-reference`.
Use `atelier tool present widget`, `atelier tool present artifact`,
`atelier tool present image` or `atelier tool present compare`.
Use the video widget for video proof. Never copy presenter output, write
widget fences, write to `ATELIER_DATA_DIR` or `presentation-media`, or request
provider-specific filesystem permissions.

## Browser

All Chrome work goes through Atelier's `chrome` MCP server for this worktree.
Chrome starts headless on the first browser tool call.
When the user asks to watch, run `atelier tool chrome up` first.

- `new_page` with `background: true`. Assign one `isolatedContext` per user and
  reuse it for every page that user opens.
- Playwright — `eval "$(atelier tool chrome env)"`, then
  `chromium.connectOverCDP(process.env.CDP_URL)`. One context per user.
- Close each page with `close_page` and run `atelier tool chrome down` when
  the browser work is finished. Never use process-name cleanup, fixed ports
  or other profiles.

## Visual proof

Capture before editing and after. Present both with `atelier tool present compare`
before handoff. For a new visual use `atelier tool present image`.
Use `take_screenshot` with `filePath` for interactive flows.
For settled frames use `atelier tool screen-check` with its own Chrome.
Do not point it at `atelier tool chrome`.
