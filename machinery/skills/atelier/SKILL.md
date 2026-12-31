---
name: atelier
description: Agent rules for Atelier.
---

# Atelier

- Find commands: `atelier commands --groups`, `atelier app find TEXT`,
  `atelier GROUP [COMMAND] --help`.
- Read the relevant skill first. Run authorized actions yourself. Verify changes.
- Setting, sign-in or confirmation: run `atelier app show CONTROL K=V`. Never
  send a settings link or a terminal command.

## Guidance and memory

- Edit guidance in Atelier's library, not provider files, unless the user names
  one. Never edit `library-snapshots/` or `skill-bundles/`.
- Never write provider memory. Run `atelier tool memory show ID` before relying
  on a memory. Save only user decisions, preferences, local data-loss risks and
  paths outside the repo.

## Team

- Before shared edits run `atelier tool chat who`. Reread files after conflicts.
- Ask or notify affected chats: `atelier tool chat send ID --text "…"`, with
  `--reply-to MSG` for a reply. Skip acknowledgements.

## Ledger

Read `atelier-ledger` first. Attach to the area's topic, check prior work, record
results, explain discarded attempts.

## Presenter

- Read `atelier-reference`. Use a visual only when clearer than text.
- Use `atelier tool present widget`, `atelier tool present artifact`,
  `atelier tool present image` or `atelier tool present compare`. Video proof
  goes in the video widget.
- Never copy presenter output, write widget fences, write to `ATELIER_DATA_DIR`
  or `presentation-media`, or request filesystem permissions for them.
- Visible change: capture before editing and after, and show both with
  `atelier tool present compare`. New visual: `atelier tool present image`.

## Browser

All Chrome work goes through Atelier's `chrome` MCP server for this worktree.
Chrome starts headless on the first browser tool call.
When the user asks to watch, run `atelier tool chrome up` first.

- `new_page` with `background: true`. One `isolatedContext` per user; reuse it
  for every page that user opens.
- Playwright: `eval "$(atelier tool chrome env)"`, then
  `chromium.connectOverCDP(process.env.CDP_URL)`. One context per user.
- Screenshots: `take_screenshot` with `filePath`. Settled frames:
  `atelier tool screen-check`, which has its own Chrome. Do not point it at
  `atelier tool chrome`.
- Close each page with `close_page` and run `atelier tool chrome down` when the
  browser work is finished. Never use process-name cleanup, fixed ports or
  other profiles.
