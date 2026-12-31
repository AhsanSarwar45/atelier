---
name: atelier-workers
description: Delegation, worker settings and subagents.
---

# Workers

- Pick an account with `atelier-accounts`. `atelier worker defaults` says whether
  workers are enabled; `atelier worker enable` turns them on.
- Start: `atelier worker start --text "BRIEF" --provider PROVIDER --account ID --json`.
  One clear job, its own files.
- A brief says the goal, files, checks, what done looks like and what not to touch.
  The worker does not see this chat.
- Change one: `atelier worker set ID --effort LEVEL`, or
  `atelier worker switch ID --account ACCOUNT --apply after-turn`. Verify with
  `atelier worker settings ID`. Future ones: `atelier worker defaults set`.
- Restricted work: check `atelier permissions show ID` first.
- `atelier tool worker send ID` goes in after its current tool call. `--urgent`
  interrupts; `--queue` waits for the end of the turn, and
  `atelier tool worker cancel ID` takes it back.
- Read a worker when it finishes; never poll. Atelier tells you what a waiting
  worker asks. Leave personal decisions to the user.
- Close a worker once you accept its work; an idle one still uses memory. A message
  reopens it with its context.
- Attach this chat to the work's ledger topic (`atelier-ledger`): workers get it with
  the brief. A brief repeating a settled entry needs `--despite N --reason TEXT`.
