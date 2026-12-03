---
name: atelier-ledger
description: Atelier ledgers and watchers. Read before recording what you tried, measured, decided or found, or adding a watcher.
---

# Atelier ledgers and watchers

A topic ledger is the record of one area of work: what was tried, measured,
decided, researched and ruled out, and what is in progress. Chats attach to
topics; a worker sees its orchestrator's. Check the ledger before you try
something, and record the result when you have one.

| Do | Run |
|---|---|
| Make a topic | `atelier tool ledger topic create SLUG --name NAME [--summary TEXT]` |
| List the project's topics | `atelier tool ledger topic list` |
| Find topics about some text | `atelier tool ledger suggest TEXT` |
| Attach this chat to a topic, or detach | `atelier tool ledger attach SLUG`, `atelier tool ledger detach SLUG` |
| Read every entry of this chat's ledger in full | `atelier tool ledger context` |
| Record an entry (JSON on stdin) | `atelier tool ledger add SLUG [--file FILE]` |
| List the fields each entry type takes | `atelier tool ledger fields [TYPE]` |
| List or search a topic | `atelier tool ledger list SLUG [--type TYPE]`, `atelier tool ledger search SLUG WORDS [--type TYPE]` |
| Dispute an entry | `atelier tool ledger contest SLUG N --reason TEXT --evidence TEXT` |
| Explain an attempt | `atelier tool ledger explain SLUG N --explanation TEXT --evidence TEXT` |
| Finish work in progress | `atelier tool ledger finish SLUG N [--file FILE]` |
| Add, list and steer watchers | `atelier tool watcher presets`, `atelier tool watcher add PRESET`, `atelier tool watcher list`, `atelier tool watcher pause ID`, `atelier tool watcher resume ID`, `atelier tool watcher run ID`, `atelier tool watcher stop ID`, `atelier tool watcher runs ID`, `atelier tool watcher remove ID` |
| Read or change a watcher preset | `atelier tool watcher preset show ID`, `atelier tool watcher preset save --scope project\|install [--file FILE]` (JSON on stdin), `atelier tool watcher preset delete ID --scope project\|install` |

## Topics

A topic is a lasting area of the project, named as people name that part
of it: "Path tracer", "Physics engine", "Sync server". It outlives every
task in it. Never make a topic for one task, bug, experiment or measure
("path-tracer-scale", "fix-bvh-leak"); record those as entries in their
area's topic.

1. Run `atelier tool ledger topic list` and attach to the topic whose area
   your work is in, even when its name is broader than your task.
2. Only when no topic covers the area, make one: a short slug of the area
   (`path-tracer`), its plain name, and a summary of what belongs in it,
   which later chats read to choose.
3. Work that spans two areas attaches to both.

The user renames, merges and deletes topics in the project's settings,
under Topics.

## Entries

Each entry is a JSON object with a `type` and the fields that type needs.
`commit` may be `HEAD`; the ledger keeps the sha. `files` are the paths the
result rests on.

| Type | Needs | Also |
|---|---|---|
| `tried` | `approach`, `expected`, `actual`, `verdict` (`kept`, `discarded`, `unexplained`) | `explanation`, `evidence`, `commit`, `files` |
| `measured` | `metric`, `unit`, `method` (the command run), `commit`, `result` {`runs`, `warmup`, `min`, `median`, `max`} | `input`, `hardware`, `build`, `files`, `evidence` |
| `decided` | `question`, `options` [{`option`, `rejected`}], `choice`, `reason`, `decided_by` (`agent`, `owner`) | `relies_on` [N], `revisit_if`, `commit`, `files`, `evidence` |
| `researched` | `question`, `finding`, `sources` [{`url`, `version`}], `confidence` (`primary`, `secondary`, `inferred`) | `applies_to`, `commit`, `files`, `evidence` |
| `ruled-out` | `approach`, `reason` | `relies_on` [N], `revisit_if`, `commit`, `files`, `evidence` |
| `in-progress` | `approach`, `expected` | `commit`, `files`, `evidence` |

The ledger refuses a field its type does not take, and names the fields it
does: the reason an attempt failed goes in `explanation`, and what shows it
in `evidence`. `atelier tool ledger fields TYPE` prints this table. When an
entry is graded below settled, its `because` says what it lacks.

```json
{"type": "tried", "approach": "Cache the tile index in a HashMap", "commit": "HEAD",
 "expected": "lookup below 2 ms", "actual": "9 ms",
 "evidence": "cargo bench tile_lookup: median 9.1 ms over 20 runs",
 "explanation": "80% of the time is spent hashing 64-byte keys; the sorted Vec did a binary search on 8-byte ids",
 "verdict": "discarded", "files": ["src/tiles.rs"]}
```

## Status

The ledger gives each entry a status from what it gives.

- `settled`: the evidence holds. Do not repeat it without a reason.
- `unexplained`: an attempt thrown away with no explanation of why the
  outcome differed from the expectation. Retry it only to find out why, then
  `explain` it.
- `weak`: an explanation with no evidence, or a rejection that relies on
  nothing.
- `noisy`: a measurement of one run. `unreproducible`: its method is not a
  command that runs here.
- `unsourced`: a finding with no source, or one only inferred.
- `stale`: a file the entry rests on changed since its commit. A decision
  that relies on a stale entry is flagged for review.
- `contested`: disputed. `in-progress`, or `abandoned` when its chat stopped.

An explanation is technical: what a profile, a measurement or a log showed,
not a guess. A contest needs evidence too; a contested attempt goes back to
unexplained and keeps the old explanation in its history. Only the user
reopens the user's decision.

## Guards and watchers

- `atelier tool worker start` and `send` check a brief against the ledger. A
  brief that repeats a settled entry is refused with the entry's number. If
  it is worth repeating, send it with `--despite N --reason TEXT`; the
  reason is kept in the entry's history. A retry of an unexplained attempt
  goes, with a note to find out why.
- Watchers are side agents the app runs on this chat and its workers: at a
  turn's end, when a compaction starts, every few minutes and after a number
  of tool calls, only when there is something new to read, and no more often
  than their cooldown. Answering a watcher's question does not run it again. `scribe` records
  entries, `redundancy` warns of repeats, `drift` warns of work against what the
  chat was asked to do: the user's messages, the brief and messages from
  the main chat, a workflow stage's prompt and the chat's open tasks.
  `performance` raises a cost out of proportion to the work's share, such as
  one effect taking most of a frame. `verification` raises a result its
  evidence does not support, such as a timing taken from a build that does
  not hold the change. A warning cites the entry, the words of
  the request or the number; answer it with evidence, or change course.
- A note that cannot wait (an urgent concern, or a repeat or drift during a
  turn) interrupts the chat. Other notes wait in the chat's tray and come
  with its next message, under "Watcher notes". A worker's notes go to its
  orchestrator instead, inside the worker's report: the orchestrator decides
  what the worker should hear, and passes on only what matters. A worker
  waiting on its own run, with nothing new in the ledger, sends no report.
- Each watcher runs in a side chat of its own, on this chat's account and
  model unless the user picked others. That chat is not one of your
  workers.
