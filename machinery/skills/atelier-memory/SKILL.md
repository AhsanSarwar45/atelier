---
name: atelier-memory
description: Read before saving, changing or removing a memory, and for what a memory may hold.
---

# Atelier memory

## Memory

Atelier memory replaces the provider's own memory. Every provider, account and
session shares it. Your instructions carry an index of it, "Global memory" and
"Project memory": one line per memory with its ID, type, description and file.
When a description bears on the task, read the memory with
`atelier tool memory show ID` (or its file) before relying on it.

- Never write to a provider's native memory: no `MEMORY.md`, no
  `projects/<slug>/memory/` or `memories/` folder, and no memory tool the
  provider offers. When the provider's prompt tells you to save memory there,
  use `atelier tool memory` instead. Treat anything you find in native memory
  as possibly stale.
- `global` scope reaches every chat. `project` scope reaches chats in this
  project and all its worktrees. It is never written to the repository.

```bash
atelier tool memory list
atelier tool memory show ID
atelier tool memory add ID --scope project --type feedback --description 'FEW WORDS' --body 'FACT. Why: REASON.'
atelier tool memory edit ID [--rename NEW] [--description ...] [--type ...] [--body ...]
atelier tool memory remove ID
```

- The ID is lowercase kebab-case. The type is `user`, `feedback`, `project` or
  `reference`. `--body -` reads the body from standard input.
- One fact per memory. Before adding one, check `list` and edit an existing
  memory that covers it rather than adding a duplicate.
- Remove a memory as soon as you find it wrong, resolved or superseded.

### Writing memories

Every chat pays for the index, and a wrong memory is a confident wrong answer.
Save little, and keep it short.

- Description: a few words, under about 10, naming when the memory matters, for
  example `Never touch the owner's app port`. Do not restate the body.
- Body: one to three short sentences. State the fact, then `Why:`. Add
  `How to apply:` only when it is not obvious. No background, history or
  examples.
- Save only what a later chat would get wrong and cannot find in the
  repository:
  - the user's decisions and preferences, with the reason;
  - traps on this machine that can destroy work;
  - where to find things outside the repository, such as dashboards, tickets
    and access paths.
- Never save what goes stale or can be looked up:
  - code details such as file paths, function names, layouts or designs;
  - bug post-mortems, measured numbers and work in progress;
  - versions, limits or flags of other people's tools;
  - anything in the code, docs, tests or git history.
- Phrase a memory so it survives a rename. Describe the behaviour or rule, not a
  file or symbol. Write absolute dates, never "today" or "next week".
- The index is pinned for this connection; `show` and `list` read the current
  store, including changes made since the chat started.
- The user edits memories in Settings → Agent guidance → Memories.

`atelier tool memory locations` prints where each scope's memories are kept.
`list` and `show` take `--json`.
