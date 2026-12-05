# Audit: worker chats in Corsetta (2026-12-05)

This audit sampled 24 worker chats and 4 orchestrators in the Corsetta project
(`/home/ahsan/dev/corsetta`). It was read-only. Chat IDs below are prefixes
of Corsetta chat IDs.

## Verdict

The workers do good, honest work. They measure carefully (paired A/B runs,
bit-identical frame checks, fault injection) and stop when a check is wrong
instead of weakening it. Most of the waste comes from three places:

1. **Orchestrators.** Briefs pointed workers at the wrong code. Numbers were
   passed to the owner without reading the worker's code. Design choices
   were made without the owner.
2. **Atelier noise.** False "Worker finished" notes, and ledger summaries
   sent as interrupting messages.
3. **A crowded machine.** Several workers in one folder, out-of-memory kills,
   GPU-lock contention, and permission prompts nobody answered.

## Findings

### Outcomes
- Workers block correctly when a check is wrong (b4cd61e1: "The
  narrow-phase reference I wrote is incorrect. Stopped as instructed.").
- In the physics orchestrator (6be56eeb), the mass and collider work was
  redone about 8 times. The orchestrator admitted it "pointed workers at the
  wrong code … trusted reports without reading the code".
- A Codex worker (7eb073a4) hit its usage limit, which lasts until Dec 29.
  The orchestrator sent "continue" into it anyway.

### Verification
- Mostly strong. e704097b: "24.288 → 24.038 ms… raw frame is
  bit-identical". 968eade2 refused its own commit when four pixels differed.
- One false result shipped. 3da0188e presented an NVIDIA frame with almost
  no bounce light. The orchestrator caught it from the worker's log
  ("0.999 rpp, 2% hits").
- A worker discarded a 1.5 ms gain without approval (60151346).

### Efficiency
- Ledger summaries interrupt workers. 713d5490 got 45 summary messages out
  of 129 incoming messages, and workers spend turns acknowledging them.
- Restarts are frequent: memory-limit stops, turns ended by errors, app
  restarts, and workers going dormant mid-check.
- Settled work gets repeated. Grass orchestrator (1523d47d), the owner: "we
  have already done all those measurements".

### Brief quality
- Good brief: d3446596. It names the files the worker owns, a separate build
  folder, ledger entries to read first, and keep/revert rules.
- Bad brief: ef361436. It pointed at `build/physical.rs derived()`, the
  central code the owner had rejected.
- One brief allowed a per-tile table of 1.6 GB, storage that grows with the
  world size (1523d47d).
- Orchestrators decided without the owner. 6be56eeb: "i asked you to
  discuss with me".

### Coordination
- Up to four workers shared one folder (cor-0x9d). Commits got mixed, one
  uncommitted `storage.rs` edit had no known owner, timings were
  contaminated by another worker's load, and ledger explanations went onto
  the wrong entry.
- A hung engine held the GPU lock for 43 minutes (d329f983).
- The orchestrator edited a worker's folder itself (fb05042e).

### Watchers and guards
- The verification guard found a real hole in d329f983: a script compared
  the reference with itself.
- In 6be56eeb, guard notes drove six corrections in a row. The orchestrator
  relayed them to the owner.
- `atelier chat read` shows only "Verification guard notes", not the note
  text.

### Tooling friction
- Permission prompts nobody answers stalled workers for hours (10b6253b,
  1769aaf0, 6be56eeb).
- Codex's automatic approval review rejected Atelier screenshot uploads and
  task notes as an "unauthorized export" (479210b0, 499529b9, b4cd61e1).
- False "finished" notes: 13 in 6be56eeb and 23 in cfb65813, sent when a
  turn was interrupted or the worker was waiting on a background job.
- A stop hook for dead doc links blocked every chat in the folder
  (fb05042e). Builds inside Atelier's memory group got the app killed for
  using too much memory (51d7398f, 1523d47d).

## Improvements

### Atelier, ranked
1. Send "finished" only when a worker files its final report, not when a
   turn ends, is interrupted, or waits on a background job.
2. Show a worker's waiting permission prompt to its orchestrator after about
   2 minutes, so the orchestrator can answer or deny it.
3. Give workers ledger summaries as context at their next turn, with no
   reply expected, instead of as interrupting messages.
4. Give each worker its own worktree by default, with a merge step back.
5. Give each worker its own memory cap, and time out GPU-lock holders.
6. Let guards address the worker directly, and include guard note text in
   transcripts.

### How Corsetta orchestrators work
1. Briefs name the exact files and functions to change, and the paths not to
   touch. Agree the first small change with the owner before scaling.
2. Read the diff and rerun one check before reporting numbers to the owner.
3. Record owner decisions in the ledger first, and brief workers from it.
4. Run one heavy worker per folder or GPU. Don't send "continue" into a
   usage limit.

## Limits

- Transcripts have no timestamps, so the time window is approximate.
- Deleted worker chats could not be read.
- The largest orchestrator transcripts (e0379830, most of cfb65813) were not
  read in full.
