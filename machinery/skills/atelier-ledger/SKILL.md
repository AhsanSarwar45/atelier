---
name: atelier-ledger
description: Topics, findings and watchers.
---

# Ledger

Check it before trying something: `atelier tool ledger search SLUG WORDS`. Record
the result: `atelier tool ledger add SLUG`, JSON on stdin.

## Topics

- A topic is a lasting area, such as "Path tracer". Never one task, bug or
  experiment.
- `atelier tool ledger topic list`, then `atelier tool ledger attach SLUG`, even if
  the topic is broader than the task. Two areas: attach to both. None fits:
  `atelier tool ledger topic create SLUG --name NAME --summary TEXT`.
- The topic picker attaches a new chat. If it is wrong, attach and detach.
- Workers and forks copy their parent's topics. A topic unused for 14 days is
  removed.

## Entries

| Type | Needs | Also |
|---|---|---|
| `tried` | `approach`, `expected`, `actual`, `verdict` (`kept`, `discarded`, `unexplained`) | `explanation`, `evidence`, `commit`, `files` |
| `measured` | `metric`, `unit`, `method` (the command run), `commit`, `result` {`runs`, `warmup`, `min`, `median`, `max`} | `input`, `hardware`, `build`, `files`, `evidence` |
| `decided` | `question`, `options` [{`option`, `rejected`}], `choice`, `reason`, `decided_by` (`agent`, `owner`) | `relies_on` [N], `revisit_if`, `commit`, `files`, `evidence` |
| `researched` | `question`, `finding`, `sources` [{`url`, `version`}], `confidence` (`primary`, `secondary`, `inferred`) | `applies_to`, `commit`, `files`, `evidence` |
| `ruled-out` | `approach`, `reason` | `relies_on` [N], `revisit_if`, `commit`, `files`, `evidence` |
| `in-progress` | `approach`, `expected` | `commit`, `files`, `evidence` |

```json
{"type": "tried", "approach": "Cache the tile index in a HashMap", "commit": "HEAD",
 "expected": "lookup below 2 ms", "actual": "9 ms",
 "evidence": "cargo bench tile_lookup: median 9.1 ms over 20 runs",
 "explanation": "80% of the time is spent hashing 64-byte keys",
 "verdict": "discarded", "files": ["src/tiles.rs"]}
```

- `commit` may be `HEAD`. `files` are what the result rests on.
- An explanation says what a profile, measurement or log showed, not a guess.
- Finish `in-progress` with `atelier tool ledger finish SLUG N`.

## Status

- `settled`: do not repeat without a reason.
- `unexplained`: discarded without a cause. Retry only to find out why, then
  `atelier tool ledger explain`.
- `weak`: no evidence. `noisy`: one run. `unreproducible`: the method does not run
  here. `unsourced`: no source, or inferred.
- `stale`: a file it rests on changed.
- `needs review`: the scribe doubts it. Check it, then explain or contest it.
- `contested`: disputed with evidence, by `atelier tool ledger contest`. Only the
  user reopens the user's decision.

## Guards and watchers

- A worker brief that repeats a settled entry is refused. Send it anyway with
  `--despite N --reason TEXT`.
- Cite an entry as `#N` when your work rests on it.
- The scribe records entries. A guard checks each stop: `redundancy`, `drift`,
  `performance`, `verification`. Answer its note with evidence or change course.
  Wrong note: `atelier tool watcher dismiss NOTE --reason TEXT`.
- `atelier tool watcher list` shows this chat's watchers;
  `atelier tool watcher add PRESET` adds one. Three failed runs pause it.
- A worker's notes go to its orchestrator, which passes on what matters.
