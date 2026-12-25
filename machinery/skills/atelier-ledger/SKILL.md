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
| Add, list and steer watchers | `atelier tool watcher presets`, `atelier tool watcher add PRESET [--cooldown SECONDS]`, `atelier tool watcher list`, `atelier tool watcher pause ID`, `atelier tool watcher resume ID`, `atelier tool watcher run ID`, `atelier tool watcher stop ID`, `atelier tool watcher runs ID`, `atelier tool watcher remove ID` |
| Read or change a watcher's settings | `atelier tool watcher show ID`, `atelier tool watcher set ID [--every SECONDS] [--tool-calls N] [--events LIST] [--notes-to WHERE] [--file FILE]` |
| Read this chat's watcher notes, or dismiss one | `atelier tool watcher notes`, `atelier tool watcher dismiss NOTE --reason TEXT` |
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

A new chat's first message passes through the topic picker before the turn
starts: one model call that attaches the chat to the topic its work is in,
or makes one when none fits. Workers and forks copy their parent's topics.
Check the pick with `atelier tool ledger context`, and attach or detach if
it is wrong. A topic nobody used for 14 days is removed.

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
- `needs review`: the scribe doubts it and says why, such as numbers from a
  build without the change. Check it, then contest or explain it; that clears the mark.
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
- A watcher run is one model call on this chat's account and model, unless
  the user picked others. It is told what earlier runs checked, the notes it
  and the other guards raised before, and how the chat answered them, so it
  does not check the same fact twice or repeat another guard. It reads the
  ledger one line per entry, and in full the entries the activity cites by
  number, so cite an entry as `#N` when your work rests on it. A watcher runs only when the chat did something new, and
  no more often than its cooldown.
- There are two kinds. A guard looks at each stop, and `redundancy` also
  every 30 tool calls. The scribe runs when a compaction starts, when a
  chat stops for good and every 10 minutes, and reads the whole tree.
- `scribe` records entries and asks about unexplained attempts. An entry it
  doubts, such as numbers from a build without the change, is marked needs
  review with the reason. `redundancy` warns of repeats, `drift` of work
  against what the chat was asked to do. `performance` raises a cost out of
  proportion to the work's share. `verification` raises a result its
  evidence does not support. A note cites the entry, the words of the
  request or the number; answer it with evidence, or change course.
- An urgent concern interrupts the chat. Other notes come as a message: a
  chat in a turn reads it after its current tool call. A worker's notes go
  to its orchestrator, inside the worker's report when one is held; the
  orchestrator passes on only what matters.
- A note that is wrong or not needed: `atelier tool watcher dismiss NOTE
  --reason TEXT`. The watcher raises it again only with new evidence. A
  note nobody answers expires after a day.
- Three failed runs in a row pause a watcher, with the reason. An account that cannot run it (signed out, a usage limit) does not pause it; its card shows the error.
