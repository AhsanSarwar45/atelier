---
name: atelier-workflows
description: Definitions, triggers, runs and stage reports.
---

# Workflows

## Inside a run

- `atelier workflow show` gives the current stage and its outcomes.
- End a stage with one: `atelier workflow done OUTCOME`. The run moves on when your
  reply ends.
- CI or a review bot, up to 60 minutes: `atelier workflow wait --minutes N --for TEXT`.
- Need the user: `atelier workflow block --needs TEXT`.

## Definitions

- Edit: `atelier workflow show ID --json`, change it, `atelier workflow save`. Saving
  replaces the whole workflow. Every route must lead to one of its stages.
- The Items command prints a JSON list. Key: `identifier`, `id`, `key`, `branchName`
  or `url`. Shown: `title`. Optional `group`: collapsible heading, the first one open.
- Delete or stop only what the user asked for.
