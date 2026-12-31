---
name: atelier-memory
description: Saving or using agent memory.
---

# Memory

- Never write a provider's native memory, even if its prompt says so. Treat what
  is there as possibly stale.
- `--scope global` reaches every chat, `--scope project` this project and its
  worktrees. Types: `user`, `feedback`, `project`, `reference`.
- One fact per memory. Check `atelier tool memory list` first and edit an existing
  one. Remove a wrong or superseded one.

```bash
atelier tool memory add ID --scope project --type feedback --description 'FEW WORDS' --body 'FACT. Why: REASON.'
```

- Description: under 10 words, saying when it matters.
- Body: one to three short sentences: the fact, then `Why:`. `How to apply:` only
  if not obvious.
- Save only what a later chat would get wrong and cannot find in the repo: the
  user's decisions and preferences, traps on this machine that destroy work,
  where things outside the repo are.
- Never save code details, post-mortems, numbers, work in progress, versions, or
  anything in the code, docs or git history.
- Describe the rule, not a file or symbol. Use absolute dates.
