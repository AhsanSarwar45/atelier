# Watchers and topics: the redesign

Status: proposal, 2026-12-03. When it is built, it replaces the Topics,
Watchers and Presets sections of `ledgers-and-watchers.md`. Entries, their
grading and the dispatch guard stay as they are.

This document says what is wrong today, what replaces it and why, and how
the replacement behaves. The behaviour is checked with a simulation that is
calibrated on the corsetta project's live data
(`docs/designs/sim/watchers_sim.py`).

## 1. What is wrong today

The numbers come from the live database, read-only, on 2026-12-03.

### Watchers

1. **They wake chats that are not working.** A note is sent "at the end of
   the turn". When the chat is not mid-turn, the message starts a new turn.
   Each note therefore makes a worker or the main chat start work that
   nobody asked for. That turn's end is itself a stop, and a stop runs the
   watchers again.
2. **Every note reaches the main chat twice.** A concern on a worker goes
   to the worker and is also copied to the orchestrator. The orchestrator
   then learns of it from the copy and again from the worker's next report.
   It often acts on both, so the worker is told twice to fix the same thing.
3. **The report and its check race, and the report wins.** A worker's
   report reaches the main chat at once. The check runs afterwards. In the
   simulation, the orchestrator has already replied to the report, and sent
   the worker on, before 92% of the real concerns arrive.
4. **Every stop is reported.** That includes a stop to wait on a benchmark.
   Of 150 corsetta reports, the main chat answered at least 33 (22%) with
   "nothing new, still waiting". Worker reports are 6.1 of the main chat's
   9.4 incoming messages per hour, the largest share by far.
5. **The main chat is watched as if it were a worker.** A tree watcher
   covers its own chat. Each turn of the main chat ends, the guard runs,
   and a false concern starts another turn.
6. **The cooldown counts per watched chat, not per receiving chat.** Three
   workers with a 120 s cooldown can still send the main chat three notes in
   one minute.
7. **The fix to triggers never reached existing watchers.** The migration
   gave old watchers `returns` and `cooldownSeconds`, but kept their old
   triggers. The corsetta Scribe still runs on `turn-end`, `worker-report`,
   `compaction` and every 30 tool calls. On 2026-12-02 it ran 14 times in
   8 minutes, and the user paused it.
8. **The persistent side chat makes runs slow, costly and serial.** One
   side chat per watcher, shared by the whole tree, takes runs one at a time
   under a lock. Its context grows with every run. A Verification run's
   prompt is 140,000 characters (median) and costs $0.69. The Scribe costs
   $0.21 a run.
9. **Half the concerns are wrong, and nobody records which.** Of 4
   Verification concerns in the corsetta transcript, 2 were real. A
   dismissed note leaves no trace, so a watcher can raise it again, and the
   user cannot see which watchers earn their cost.
10. **The Scribe's questions go to the wrong place and too early.** "Why did
    #126 fail?" went to the main chat while the worker was still testing it.
    Its question to the worker was also copied to the orchestrator.

### Topics

1. **Nothing makes a chat attach to a topic.** The only rule is a line in
   the `atelier` skill. The Atelier project has 0 topics and an empty
   ledger. Every ledger feature is dead without a topic.
2. **Workers inherit topics through a live read of the parent.** If the
   orchestrator detaches, every worker loses the topic mid-work. A fork
   gets nothing.
3. **The Scribe writes to the chat's first topic.** A chat in two areas
   files everything under one.
4. **A topic's path is the project folder, fixed at creation.** A chat in a
   worktree records a commit that does not exist in that folder. Staleness
   and "is the method runnable" are then judged in the wrong checkout.
5. **Topics multiply or overlap.** Nothing stops "physics" next to
   "physics-engine". Nothing removes a topic left with no chats and no
   entries.

## 2. Principles

1. **A watcher looks often but speaks rarely.** Looking is cheap and
   private. Speaking interrupts someone, so every message must be worth an
   interruption.
2. **A note goes to the one chat that decides, once.** For a worker, that is
   its orchestrator, because the orchestrator holds the plan. For any other
   chat, it is the chat itself. There are no copies.
3. **A watcher never starts a chat working**, with two exceptions:
   - an urgent stop, when work under way will be wasted or destroyed;
   - the Scribe's question about a missing explanation, to the chat that
     ran the attempt.
4. **A check travels with what it checks.** A worker's report and the
   guards' concerns about it arrive as one message.
5. **Everything is server-side.** Nothing depends on a provider's hooks.
   Chats of every provider behave the same way.
6. **Every note has an outcome**: acted on, or dismissed with a reason. The
   outcomes measure each watcher.

## 3. Roles

There are two kinds of watcher.

| Kind | Built-ins | Job | Sends |
|---|---|---|---|
| Scribe | `scribe` | keeps the ledger | entries; a question about a missing explanation |
| Guard | `verification`, `performance`, `redundancy`, `drift` | checks the work | notes (with the quote or entry they are about), and rarely an urgent stop |

A user's custom preset picks a kind. The kind decides when the watcher
runs and where its replies go. The user no longer picks events: a list of
events was what let a Scribe run on every tool call.

## 4. When watchers run

Every part of a watcher's behaviour is a setting. The kind (guard or
Scribe) only gives the defaults below; nothing about when a watcher runs,
where its notes go or how much it reads is fixed by its kind in code. A
preset holds the settings, and each chat's own watcher holds a copy that
can be changed without changing the preset: in Settings > Watchers, from
Settings on the watcher's card, or with `atelier tool watcher set ID`.
A setting left out takes the kind's default.

### The settings

| Group | Setting | Meaning | Guard default | Scribe default |
|---|---|---|---|---|
| `triggers` | `events` | What starts a run: `turn-end` (its own chat's turn ends), `worker-report` (a worker's turn ends, before its report reaches the chat), `compaction` (a compaction starts), `stopped` (the chat is closed for good) | `turn-end`, `worker-report` | `compaction`, `stopped` |
| | `intervalSeconds` | A run on a timer while the chat has new activity; 0 for none | 300 | 600 |
| | `toolCalls` | A run after this many tool calls since the last; 0 for none | 0 | 0 |
| | `cooldownSeconds` | The least time between two runs on one chat; an event in the cooldown is read by the next run, never lost | 180 | 180 |
| | `reportWaitSeconds` | How long a worker's report waits for a guard's notes | 180 | 180 |
| `delivery` | `notesTo` | `auto` (a worker's notes go to its orchestrator, a chat's to itself), `chat` or `orchestrator` | `auto` | `auto` |
| | `when` | `after-tool-call` or `turn-end` | `after-tool-call` | `after-tool-call` |
| | `urgent` | Whether an urgent concern stops the chat | on | on (the built-in Scribe: off) |
| `limits` | `readChars` | The most new activity one run reads | 12000 | 12000 |
| | `toolOutputChars` | The end of each tool output a run reads | 600 | 600 |
| | `askedChars` | How much of what the chat was asked a run reads | 8000 | 8000 |
| | `callTimeoutSeconds` | A longer model call counts as failed | 600 | 600 |
| | `pauseAfterFailures` | Failed runs in a row before the watcher pauses | 3 | 3 |
| | `memoryFacts`, `memoryThreads` | Facts and notes from earlier runs a run is told | 60, 12 | 60, 12 |
| | `judge` | Whether the outcome judge reads if its notes were acted on | on | on (the built-in Scribe: off) |
| | `askWhy` | Whether the Scribe asks a chat why an attempt failed | on (built-in guards: off; only the Scribe asks) | on |

The guard and Scribe defaults above are the kind defaults. The built-in
presets spell out every setting they run with:

| Built-in | Events | Timer | Tool calls | Cooldown |
|---|---|---|---|---|
| Redundancy guard | turn end, worker report | 5 min | 30 | 120 s |
| Drift guard | turn end, worker report | 5 min | — | 300 s |
| Performance guard | turn end, worker report | 5 min | — | 300 s |
| Verification guard | turn end, worker report | 5 min | — | 120 s |
| Scribe | compaction, chat stopped | 10 min | — | 300 s |

A watcher needs at least one event, a timer or a tool-call count; one with
none is refused. Every run, however it starts, runs only if a covered chat
has new activity since the last.

### Guards

A guard's report stop (the chat recorded an entry, asked something, said it
finished, or ended `idle`) and quiet stop (`waiting_for_agents`, nothing
new to say) are both turn ends. Its timer checks the chat while it works,
so a chat that starts no workers is still checked. A tool-call count can
only send an urgent stop mid-turn; anything else waits for the next stop.

#### When a guard speaks

A guard stays quiet unless it has strong reason to speak: something wrong
that matters to the work in hand, with evidence it can quote from the
activity, the ledger or the output shown. Every guard, built-in or custom,
gets the same rules after its own prompt (`GUARD_RULES` in
`server/src/routes/workbench/watchers.rs`):

- An empty reply is the usual outcome of a run.
- Side facts the chat mentioned in passing (a figure quoted from memory, a
  detail of a file it read, a remark outside its task) are left alone
  unless the work rests on them.
- Once the chat has acted on a note (corrected itself, re-checked or looked
  further), its follow-up is the answer. The guard says nothing about it
  unless it shows a new problem with evidence.
- No restating a note in other words, and no asking for a check the chat
  already made.
- Before speaking, the guard asks whether a decision, the code or a result
  that is kept would change once its point is corrected. If not, it says
  nothing.
- No note whose only request is to tell the user something differently.
  The chat tells the user of a correction when a decision of theirs rests
  on it.

The verification guard's own prompt names what it looks for: a build that
does not hold the change, a wrong baseline, a pass with no run behind it, a
test made easier, a failure a report leaves out, runs spoiled by other load
on the machine, and runs picked after seeing them. It leaves alone the
wording of the chat's reports: how precise a word is, labels, rounding, how
a figure is framed, and which source it quotes. A claim the chat passes on
from a worker is checked by that worker's own guard.

These are instructions, not a filter: nothing the guard decides to say is
cut in code. A turn that answers watcher notes does not run the watchers
that sent them, even when several watchers' notes were merged into one
message.

### Scribe

By default the Scribe runs every 10 minutes, as **one run over every chat
in the tree that did something new**, and when a chat stops for good or a
compaction starts, so nothing is lost with the context. It can also be
given turn-end events or a tool-call count.

## 5. Where replies go

This table is the heart of the design.

| Situation | What happens | Starts a turn? |
|---|---|---|
| A worker's report stop | **The report gate.** The report is held while the guards covering that worker check the stop. It goes to the orchestrator as one message: the report, then any notes. It waits at most 180 s. | the orchestrator's, as reports do today |
| The gate times out | The report goes with the line "Checks still running: verification". A note that lands later follows as its own message. | yes, but only for a real note |
| A worker's quiet stop | No report is sent. The guards still check it. Its notes go to the orchestrator as a message. | yes, but only for a real note |
| A note on the orchestrator itself, or on a chat the user works in directly | It is sent to that chat as a message. A chat in a turn reads it after its current tool call. | yes, when the chat is idle |
| An urgent note | It interrupts the chat now. For a worker, the orchestrator is told in the same step. | yes |
| A missing explanation (Scribe) | A question to the chat that ran the attempt, and only that chat. One question per entry, batched with others for the same chat. Only for final attempts: the chat has started another attempt, or reported. If the chat is idle it starts a turn; that answer produces no report. | yes, the one non-urgent exception |
| The Scribe doubts an entry's evidence | It marks the entry "needs review" and does not message anyone. The flag travels with that chat's next report. | no |

What is gone:

- the copy of every note to the orchestrator;
- notes sent to a worker. The orchestrator decides what the worker hears.
  A worker's own notes reach it only through its orchestrator, or by an
  urgent stop.
- a report on every stop;
- the "Ledger: why did #N fail?" message to the main chat.

### Why the orchestrator, not the worker

The worker could fix a real flaw a little sooner by itself. But half the
notes are wrong, and only the orchestrator knows whether a worker's result
matters to the plan. A worker that fixes a false concern on its own wastes
its time and the orchestrator's, which then hears about it twice. The
orchestrator answers a report in 5 s (median), so going through it costs
almost nothing.

### Why the Scribe may wake a worker

An attempt without its explanation is the most damaging gap in a ledger.
The next chat repeats the attempt because nobody knows why it failed. Only
the chat that ran it can say why, and only while it still remembers. The
ledger already refuses a discarded attempt without an explanation, unless
its verdict is `unexplained`. So the Scribe asks only for what slipped past:
an attempt it recorded itself from the chat's words, or a kept one whose
reason matters. This is about 3 to 4 questions a day per busy tree.

### Notes are messages

- A note is sent to its chat as a message, through `tell_chat`. A chat in a
  turn reads it after its current tool call; an idle chat starts a turn.
- The same note (same watcher, kind and quote) is sent only once.
- A note the chat dismissed is not raised again unless new evidence appears
  (a new quote or a new number). The chat can dismiss with
  `atelier tool watcher dismiss NOTE --reason TEXT`.
- Each sent note is kept, so its answer and outcome can be measured.
- A note shows what it is about as a quote, then the objection in its own
  paragraph: a concern quotes the chat's words, a drift note quotes
  `Asked: …`, and a repeat quotes `Repeats #12 (topic)`. Several notes in one
  message are separated by a rule, inside an `<atelier_watcher_notes>`
  block. The chat draws them as a watcher message with a watcher mark.
- In the chat's filter, watcher notes have their own **Watchers** switch,
  with one switch under it for each watcher that spoke in that chat.
- Clicking a watcher's card opens its history: every run, newest at the
  bottom, with its trigger, time, cost, status and what it raised. It uses
  the chat's virtualizer and reads older runs a page at a time as the user
  scrolls up (the `runs` action takes `before` and returns `older`).
- An earlier version held notes in a tray that went with the chat's next
  message. Findings then often never reached the chat, so the tray is gone.

## 6. How a run works

- **One call per run, with an explicit memory.** Each run is one fresh
  model call, not a turn of a persistent side chat. What the guard knew
  before is kept in the database, not in a transcript, and goes into every
  run's prompt:
  - the chat's activity since that guard last checked it (a cursor, so it
    never re-reads covered work);
  - the preset's prompt and reply shape, and what the chat was asked to do;
  - the ledger entries the stop touches, plus the topic summary;
  - **the coverage log**: the facts earlier runs on this chat checked,
    such as a build, a baseline, a measured value or a claim judged sound.
    Each run returns them as `checked: [{claim, fact}]`. The log keeps
    every fact for a claim that is still live, so a later result that
    contradicts an earlier one can be seen;
  - **a thread per note** it raised on this chat: the note, its outcome
    (open, acted, dismissed or expired), the dismissal reason, and the
    chat's reply to it, quoted. A concern the agent answered is not raised
    again unless the evidence is new.

  Runs on different chats go in parallel; there is no lock. The cost per
  run stays flat instead of growing with the side chat, and nothing is
  lost to compaction. Section 10 compares this with persistent chats.
- **One read, several guards.** The guards that check one stop share a
  prompt prefix: the ledger first, one short line per entry, then the
  chat's activity and the entries it cites by number in full, then each
  guard's own prompt. The provider's prompt cache then reads the ledger and
  the activity once. Combining the
  guards into one call would be cheaper still. That is not the default,
  because one prompt with four jobs may judge worse; it is an option to
  measure.
- **Model.** Guards default to the chat's provider and a mid-tier model. The
  user can pick another on the watcher.
- **Failure.** An error is recorded on the run. The report gate treats it
  as a timeout ("Checks failed: verification"). Three errors in a row pause
  the watcher, and its card says why. An account failure (signed out, a
  usage or rate limit, the service or network down) does not count: the
  watcher stays on, shows the error, and runs again once the account can.
- **Cost.** Watchers have no spending cap. Each run's reported cost is
  recorded and shown in the watcher's weekly stats.

## 7. Measuring watchers

Each note has an outcome:

- **acted**: the next message from that chat to the worker, or the chat's
  next action, refers to it. A model call reads this from the chat's whole
  next turn: its words, tool calls and their output. Its cost counts in the
  watcher's cost. The chat can also mark it.
- **dismissed**: with a reason.
- **expired**: not answered.

The watcher list shows, for the last 7 days: runs, cost, notes, and the
share acted on. A watcher whose notes are acted on less than 20% of the time
gets a "rarely useful" mark. The user decides what to do with it.

## 8. Settings and migration

- A built-in preset follows the code unless the user edited it. Saving a
  preset sets `edited`.
- At start, a watcher whose preset is a built-in, and whose triggers equal
  any earlier built-in default, is reset to the current built-in. This
  fixes the corsetta Scribe. A watcher the user changed keeps its settings,
  and the card notes that it differs from the built-in.
- Preset fields are: kind, prompt, sends back, scope, and every setting of
  §4 (`triggers`, `delivery`, `limits`, `judge`, `askWhy`). The kind only
  gives the defaults of the settings a preset leaves out.
- At start, every watcher and saved preset is completed: a missing setting
  is filled from the built-in of the same id, else from its kind. A chat's
  built-in watcher still on an earlier built-in's triggers moves to the
  current ones; one the user changed keeps its change.
- A prompt word for word one of its built-in's earlier prompts was never
  edited, so it moves to the current prompt. This holds for a chat's
  watcher and a saved preset alike, even when other settings were changed
  and saved (choosing a model saves the whole preset). A prompt the user
  wrote keeps its words.

## 9. Topics

### Every chat has a topic from its first message

When a chat gets its first message, a **topic picker** runs: one small model
call with the message, the chat's worktree, and the project's topics (slug,
name, summary, entry count). It returns one or more existing topics, or one
new topic (slug, name, summary). The chat is attached before its first turn
starts, and the chat sees the attachment and the ledger summary in that
turn.

Why a picker and not the chat itself: a rule in a skill is advice, and the
Atelier project shows what advice achieves. The server cannot make a Claude
or Codex chat run a command before it works. A picker runs on the server for
every provider, and costs about one cent with a small model. The chat still
judges: it can attach to more topics, or swap the picked one, at any time.

Rules:

- A chat always has at least one topic. `detach` refuses the last one and
  says to attach the right one first.
- **Workers** get a copy of the orchestrator's topics when they start, plus
  any the picker adds for the brief. It is a copy, so later changes to the
  orchestrator do not reach a worker mid-work.
- **Forks** copy their parent's topics.
- **Exempt**: watcher runs, terminal chats, and workflow helper chats with
  no prompt of their own.
- **New topics** are for areas, not tasks. The picker's prompt says so, and
  `topic create` refuses a slug or name close to an existing one (same
  stem, or a word-overlap score above a threshold). It names the existing
  topic instead. The user merges what slips through.
- **Delete.** A chat left with no topic gets the picker again before its
  next turn.
- **Unused topics.** A topic with no entries and no chats for 14 days is
  removed. A topic with entries is never removed automatically.
- The chat header does not show the topics; the rail's ledger view lists them.

### The Scribe picks the topic per entry

The Scribe's reply gives a topic for each entry, from the chat's topics.
The ledger refuses one outside them.

### Paths and commits

A topic no longer has a path. Each entry records the folder it was made in
(the chat's worktree) along with its commit. Staleness and "is the method
runnable" are judged in that folder. Once the commit is reachable from the
project's main branch, they are judged in the project folder. An entry
whose folder is gone, and whose commit is not on the main branch, is
"unverifiable", not stale.

## 10. The simulation

`docs/designs/sim/watchers_sim.py` is a discrete-event simulation of 8
hours. It models:

- one orchestrator and three workers;
- a human writing to the orchestrator 2.1 times an hour, and in a separate
  direct chat with its own guard;
- a Scribe and a Verification guard.

It runs each design 300 times with different seeds.

**Calibrated on corsetta:**

- reports per worker per hour;
- the share of no-news reports (22%);
- the orchestrator's reply time (median 5 s);
- the run times (11 s median today);
- the cost per run ($0.69 and $0.21);
- the concern precision (about 50%);
- the rate of missing explanations;
- the triggers corsetta actually runs.

**Assumed, and marked in the file:**

- how often a result is flawed (12%);
- how well a guard spots a flaw (70% at first look, 25% on a second look
  at the same evidence);
- a stateless run's time (20 s) and cost (45% of today's);
- half of false concerns being seen through by the orchestrator.

### Results, mean over 300 eight-hour runs

| Per hour unless noted | Today | Redesign |
|---|---|---|
| Messages into the main chat | 13.1 | 8.9 |
| Main-chat turns | 12.7 | 8.8 |
| Watcher messages into the main chat | 2.3 | 0.04 |
| Turns started only by watcher messages | 2.1 | 0.03 |
| No-news reports | 1.9 | 0 |
| Workers woken by watchers | 0.85 | 0.06 |
| Watcher runs | 45.7 | 17.9 |
| Watcher cost | $19.9 | $4.4 |
| Most watcher messages to the main chat in 10 min (worst run) | 6 | 1 |
| Flaws caught before the orchestrator acted (per 8 h) | 0.4 | 3.7 |
| Flaws caught after it acted (per 8 h) | 4.2 | 0.9 |
| Flaws never caught (per 8 h) | 0.8 | 0.6 |
| Minutes of work built on a wrong result (per 8 h) | 202 | 171 |
| Worker minutes spent checking false concerns (per 8 h) | 22 | 16 |
| Extra wait for a report (median, p95) | 0 | 20 s, 65 s |

### Sensitivity

The ranking holds in every variant tried. The size of the gain does not.

| Variant | Minutes built on wrong results, today → redesign | Cost per hour, today → redesign |
|---|---|---|
| As above | 202 → 171 | $19.9 → $4.4 |
| A second look is as good as the first (70%) | 107 → 67 | $20.0 → $4.5 |
| Guards spot only 50% at first look | 338 → 289 | $20.0 → $4.4 |
| Twice as many flawed results (25%) | 611 → 501 | $21.2 → $4.6 |
| No guard checks at quiet stops | 202 → 190 | $19.9 → $3.8 |

### What the simulation taught the design

- **The report gate is the big win.** Today 92% of real concerns arrive
  after the orchestrator has sent the worker on. With the gate, 80% arrive
  with the report.
- **My first draft was worse than today in one way.** It ran guards only at
  report stops. A flaw the gate missed then waited for the worker's next
  report, about 37 minutes later. Over 8 hours, today's design, which looks
  far more often, wasted less work on those misses. The fix was principle
  1: guards also look at quiet stops, and a note about a result the
  orchestrator already acted on goes at once.
- **Most wasted work comes from flaws no guard ever catches.** Neither
  design fixes that. A guard is a second pair of eyes, not a test. The
  orchestrator still has to ask for evidence.
- **The gate makes almost nobody wait.** The worker is idle anyway, waiting
  for the orchestrator. The orchestrator gets the report 20 s later
  (median), with its check attached.

### How much a guard remembers

`docs/designs/sim/memory_sim.py` feeds the same worker activity to four
ways of running a guard, 1000 seeds each:

- **shared**: today's persistent side chat, one per watcher, shared by the
  tree, one run at a time;
- **per-chat**: one persistent chat per guard per watched chat;
- **bare**: one call with the new activity, open notes and dismissed
  notes only (this design's first draft);
- **memory**: one call plus the coverage log and the note threads.

It is calibrated so that the shared design costs about what corsetta
measured ($0.54 against $0.69 a run, 13 s against 11 s). What it adds is
assumed: 30% of flaws are visible only against earlier activity; a long
context lowers recall by up to 20%; compaction keeps half of what it
summarises; a guard that does not know a concern was answered raises it
again half the time it reads the same claim.

| Per 8 hours unless noted | shared | per-chat | bare | memory |
|---|---|---|---|---|
| Cost per hour | $6.69 | $8.69 | $2.36 | $2.77 |
| Report wait, p95 | 24 s | 25 s | 18 s | 19 s |
| Compactions | 16 | 14 | 0 | 0 |
| Flaws caught with the report | 5.3 | 5.8 | 5.3 | 6.0 |
| Flaws never caught | 4.1 | 3.6 | 4.0 | 3.3 |
| Minutes built on wrong results | 983 | 857 | 972 | 812 |
| Repeated concerns | 1.4 | 0.6 | 1.1 | 0.2 |

- **The first draft was worse.** With only open and dismissed notes, a
  run cannot see that a result contradicts an earlier one, and it raises
  again a concern the agent answered in prose. It catches no more flaws
  than today, and when such flaws are half of all, it is the worst design
  (1193 minutes).
- **Persistent chats remember, but compact.** A chat per guard per chat
  catches flaws about as well as the memory design, costs three times as
  much, and compacts 14 times in 8 hours, losing some of its memory each
  time.
- **The memory design is best or tied in 11 of 13 variants**
  (`--sweep`), and has the fewest repeated concerns in all of them.
- **It depends on what the coverage log keeps.** It beats persistent
  chats per guard when the log keeps at least 90% of the facts later
  checks need, even if a long context does not hurt judging at all; at 70%
  it wins once a long context costs 20% of recall. That is why the log
  stores structured facts for every live claim rather than a prose
  summary, and why "flaws found later that contradict a dropped fact" is
  the signal to revisit this.

### Traces

Seed 7, minutes 38 to 56. The two designs draw random numbers in a
different order, so the same seed gives different events; the traces show
the shape of each design, not one world played twice.

```
=== today ===
   41.5 min  W1      stops with a result (FLAWED)
   41.6 min  main    turn on W1 report          <- replies, sends W1 on
   41.8 min  guard   concern on W1 -> W1 and a copy -> main
   42.6 min  guard   concern about the main chat -> main   (false)
   42.6 min  main    turn on copy(W1), note_self
   44.5 min  guard   concern about the main chat -> main   (false)
   44.5 min  main    turn on note_self
   49.7 min  W3      stops to wait on a run
   49.7 min  main    turn on W3 report (no news)
   50.3 min  main    turn on human
   50.7 min  W1      stops with a result (FLAWED)
   50.9 min  guard   concern on W1 -> W1 and a copy -> main
   51.6 min  W2      stops with a result (FLAWED)
   51.8 min  guard   concern on W2 -> W2 and a copy -> main
   53.2 min  main    turn on W1 report, copy(W1), W2 report, copy(W2)
=== redesign ===
   40.9 min  W1      stops with a result
   40.9 min  gate    holds W1's report; guard checks it
   41.1 min  gate    W1's report -> main with 1 concern     (false)
   41.1 min  main    turn on W1 report + concern  <- sends W1 to check
   42.5 min  W1      stops with a result          <- checked, it was fine
   42.8 min  gate    W1's report -> main
   51.7 min  W3      stops to wait on a run       <- no report, guard looks quietly
```

**Three workers stop within 15 s, and W2's result is flawed** (scenario
`pileup`). Today, W2's report and the copy of its concern reach the main
chat together. That works by luck of timing, and the worker is also told
directly. With the gate, W3's and W1's reports arrive at 30.4 min, and W2's
at 31.9 min with its concern attached. Nothing is copied.

**Every check takes 4 to 6 minutes** (scenario `slow-guard`, such as a model
outage). The gate times out after 3 minutes. The report goes with "Checks
still running", and late notes follow as their own messages. This is today's
behaviour plus a 3-minute delay. That is the honest worst case, and the
reason the timeout exists.

**A human works in a direct chat whose guard is noisy** (scenario `direct`,
15% false notes, 4 messages an hour). Today the chat starts 4.3 turns per
8 hours that nobody asked for. With the tray it starts none, and the human
sees each note as a card at once.

### Edge cases walked through

- **A worker is about to destroy work.** For example, `git reset --hard`
  over uncommitted results, or deleting a run's output. `redundancy` and
  the guards may mark a note urgent. It interrupts the worker now, and the
  orchestrator gets the same note. This is one of the two allowed wakes.
- **The human writes to a worker directly.** The worker's stop still goes
  through the gate. Its report still goes to the orchestrator, with the
  notes. A note never goes to the human's message thread in the worker.
- **The orchestrator is mid-turn when a gated report is released.** The
  report queues like any message, and the notes travel inside it. If two
  reports queue, they arrive together in one turn.
- **A worker stops for good** (stopped, errored, closed or deleted) with a report
  held in the gate. The report goes at once, with whatever checks finished.
- **The Scribe asks a worker why, while the worker waits on a run.** The
  question waits and goes in with the worker's next message, so it starts
  no turn. If the worker is idle and waiting for the orchestrator, the
  question starts a short turn. Its answer updates the entry, and produces
  no report.
- **The orchestrator detaches from a topic while workers run.** The workers
  keep their copy. The dispatch guard checks new briefs against the
  orchestrator's current topics.
- **A topic is deleted while a chat works in it.** The chat keeps working.
  Before its next turn, the picker gives it a topic again. Its entries went
  with the topic, as delete says today.
- **A Codex worker.** Nothing in this design uses hooks. The gate, the tray
  and the picker all run in the server, so a Codex worker behaves like a
  Claude one.

## 11. What this does not solve

- **Guard recall.** A guard misses about a third of the flaws it could see.
  Nothing here changes that; only better prompts, better evidence in the
  activity, or tests do.
- **Wrong picks.** The topic picker will sometimes pick the wrong topic, or
  make one that should have been an existing one. The rail's ledger view
  makes it visible, the chat can fix it, and the user can merge.
- **"Acted on" is inferred.** Reading it from the orchestrator's reply is a
  model judgement. Explicit dismissals are the reliable signal.
- **The numbers are a model.** The rates of flaws and how well guards spot
  them are guesses. The sensitivity table shows the ranking does not depend
  on them; the size of the gain does.

## 12. Build order

1. The migration and the `edited` flag, which stop today's barrage.
2. No copies; notes to the orchestrator only; the tray; the cooldown per
   receiving chat.
3. Quiet stops: no report, and guards still look.
4. The report gate with its timeout.
5. One-call runs with the coverage log, note threads and a shared prefix.
6. Scribe batching and its single question rule; "needs review".
7. Note outcomes and the watcher stats.
8. Topics: the picker, the at-least-one rule, copies for workers and forks,
   the overlap check, per-entry folders, chips, and removing unused topics.
9. Rewrite `ledgers-and-watchers.md` and the `atelier` and `atelier-ledger`
   skills to match.
