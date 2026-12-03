# Topic ledgers and watchers

Agents forget what was already tried, measured or researched, and redo it.
They forget to record results. They drift onto work that contradicts the
task. Ledgers keep a durable, structured record of an area of work, and
watchers are side agents that keep the record and warn when a chat repeats
settled work or drifts.

## Topics

A topic is a named ledger in a project (`slug`, `name`, `summary`). The
project holds topics; only chats attached to a topic see it. A worker sees
its orchestrator's topics as well as its own. A new chat is offered topics
whose words match its own (`suggest`), and never attached without asking.

A topic is a lasting area of the project, named as people name it ("Path
tracer", "Physics engine"), never one task or experiment: those are entries
in their area's topic. An agent attaches to the topic of its area and makes
one only when none covers it. Naming a topic that does not exist points the
agent at the topic list, not at making it.

The user manages topics in the project's settings, under Topics: each
topic with its entry and chat counts, and one open to change its name, ID
and summary, merge it into another, delete it, or read its ledger. Only the
owner renames, merges or deletes (`topic.update`, `topic.merge`,
`topic.delete`, with `actor: owner`). A rename carries the topic's entries
and attached chats to the new ID. A merge appends the topic's entries to the
other's, numbered after its own, with each entry's `relies_on` links
renumbered and its old `slug #N` kept in its history; its chats are attached
to the other topic, and it is removed. A delete removes the topic, its
entries and every chat's attachment to it.

## Entries

Each entry is typed and must give its type's fields; the ledger refuses one
that does not. Numbers count within a topic (#1, #2 …).

| Type | Needs | Also |
|---|---|---|
| tried | approach, expected, actual, verdict | evidence, explanation, commit, files |
| measured | metric, unit, method, commit, result {runs, warmup, min, median, max} | input, hardware, build, files |
| decided | question, options, choice, reason, decided_by | relies_on, revisit_if |
| researched | question, finding, sources, confidence, applies_to | |
| ruled-out | approach, reason | relies_on, revisit_if |
| in-progress | approach, expected | |

### Status

- tried: discarded with no explanation, or verdict unexplained → unexplained;
  no evidence → weak; otherwise settled.
- measured: fewer than two runs → noisy; a method whose first word is not a
  program on the path or a file in the project → unreproducible.
- researched: no sources, or confidence inferred → unsourced.
- ruled-out: relies on nothing → weak.
- in-progress stays so until `finish` turns it into the attempt it became,
  or its chat stops or errors (abandoned).
- An entry with a commit and files is stale when `git diff COMMIT HEAD --
  FILES` is not empty. A decision relying on a stale entry is flagged for
  review. Staleness is worked out when entries are read, outside the
  database writer.
- A contest needs a reason and evidence. A contested attempt goes back to
  unexplained; other entries become contested. The history keeps what was
  argued with, the reason and the evidence. Only the user reopens a
  decision whose decided_by is owner.

## What a chat was asked to do

Drift is judged against what the chat was asked to do, read from what
already exists rather than a form someone fills in:

- the user's own messages to the chat;
- an orchestrator's brief to a worker and its later messages;
- a workflow stage's prompt;
- the chat's open tasks (todo, in progress, blocked, in review).

Atelier tags the lines it sends into a chat with who sent them, and marks the
ones that carry a request (`asks`). Other automated lines, such as a ledger
summary or a watcher's warning, are not requests. The first request and the
latest ones are kept, up to about 8,000 characters, and a later request
replaces an earlier one it contradicts.

## What a chat is told

The ledger summary is short: each topic's entry count by type, its latest
8 entry titles (each cut to 100 characters, about 2,000 characters in all),
and the commands that read the rest. `atelier tool ledger search SLUG WORDS`
finds entries, and `atelier tool ledger context` prints the latest 30 of each
topic in full. A full dump on every compaction filled a chat's context with
entries it might never need. The summary is sent:

- when a chat attaches to a topic that has entries;
- with a worker's brief, when it starts;
- again after a compaction ends, since the summary may have been lost.

The chat needs the summary before it goes on, so one sent on attach or after
a compaction goes into a running turn at once, interrupting it, as an
orchestrator's message to a busy worker does. It is shown as one line naming
each topic and its entry count, and a newer summary takes back one still
waiting, so a chat never has more than one in its queue. Every line Atelier
sends into a chat goes through `tell_chat`, which takes when it goes in: now,
or at the end of the turn.

## The dispatch guard

`worker start` and `worker send` check the brief against the
orchestrator's ledger with a model call. A brief that repeats a settled,
non-stale entry is refused (409) with the entry's number and the reason it
was settled. `despite: {entry, reason}` (`--despite N --reason TEXT`) sends it
anyway and records the reason in the entry's history. A retry of an
unexplained or weak attempt goes, with a note telling the worker to find out
why. When the model cannot run, the brief goes unchecked.

## Watchers

A watcher belongs to a chat. With scope `tree` it reads the chat's workers
too. One engine per app follows every chat's events and keeps a short
record of each chat's recent words and tool calls, and for each watcher how
much it has read.

### Triggers

| Trigger | Runs |
|---|---|
| events: `turn-end` | a turn ends (a mid-turn state goes to idle, waiting_for_agents, stopped or errored, and no queued message continues it) |
| events: `compaction` | a compaction starts |
| events: `worker-report` | a worker's turn ends, for its orchestrator's watcher |
| `intervalSeconds` | the interval passed since the last run |
| `toolCalls` | that many tool calls since the last run |
| Run now | at once, even with nothing new |

Every trigger but Run now runs only when the chat said something since the
watcher's last run, so an idle chat costs nothing. A paused watcher does not
run.

- **Cooldown.** A watcher runs on one chat at most once per its
  `cooldownSeconds`. An event that comes while it runs or cools down is not
  lost: the watcher runs once when both are over, and that run reads all
  that happened meanwhile.
- **No self-trigger.** Every line a watcher sends names it. A turn started by
  that line, such as the chat answering the scribe's question, does not run
  that watcher; the next run reads the answer. Lines watchers send are not
  read as the chat's own activity.

Without these, a watcher's note ended the chat's turn, the turn's end ran the
watcher, and the watcher sent another note: the scribe ran about every 20
seconds across an orchestrator and two workers.

### A run

The model gets the watcher's prompt, the reply shape, what the chat was
asked to do, its ledger and its new activity, and answers with the kinds its
preset returns, out of `{"entries", "warnings", "drift", "concerns",
"asks"}`. A preset's `returns` lists them, and the user picks them under
Sends back in the preset's editor. A built-in returns only what its job
covers; a new preset returns every kind until the user turns some off.
A kind the watcher does not return is dropped from its reply, so the scribe
records and asks but never sends a review note. The new activity is
the chat's words, the tools it called, and the last 600 characters each tool
printed, where a benchmark's numbers usually are.

- Entries go to the chat's first topic, as that chat's. An unexplained
  attempt makes the watcher ask that chat why, and only that chat; its
  orchestrator sees the entry in the ledger and the answer in the report.
- Warnings cite an entry (#N).
- Drift quotes the words of the request it conflicts with.
- A concern quotes the chat's words or a tool's output it is about, such as
  a number. It is marked `urgent` when work under way will be wasted unless
  the chat stops.
- A run with nothing to say posts nothing.

A watcher that returns warnings, drift or concerns is a guard. Where its
notes go (docs/designs/watchers-and-topics.md §5):

- **Now.** An urgent concern, or a warning or drift while the chat is in a
  turn, goes into the chat at once and interrupts the turn, as an
  orchestrator's message to a busy worker does. A worker's orchestrator is
  told too.
- **A worker's notes go to its orchestrator, not the worker.** The
  orchestrator decides what the worker should hear. When a worker stops, its
  report waits at a report gate for the guards checking that stop, at most
  the longest `reportWaitSeconds` among them (180 when left out), and
  carries their notes. A report that went before a guard answered says
  which checks are still running, and their notes follow as a message of
  their own. A failed check is named in the report. A worker that stopped
  with an error, or was stopped, is reported at once.
- **Any other chat's notes wait in its tray.** The tray starts no turn. Its
  notes go with the chat's next message, whoever sends it, and the
  orchestrator's own notes go with its next worker report. A note already
  waiting is kept once, however often a guard raises it. A slash command
  carries none: the notes wait for the next ordinary message. They go as a
  block after what was typed, so the message shows only what was typed.
  The watchers route's `notes` action lists what waits.
- **Quiet stops.** A worker whose turn ends waiting on its own run, with no
  ledger entry since its last report, sends no report. A turn that answered
  a watcher's line is not reported either.
- A guard's questions wait as its notes do. The scribe's questions go to
  the chat at its turn's end.

A watcher's runs take turns in its side chat, one at a time. Runs on
several chats of a tree often start together, at the end of their turns, and
a reply read off a chat they share would otherwise go to every one of them.

Each run is recorded (at, trigger, chat, status, warnings, drift, entries,
error). The watcher list shows status (idle, checking, warned, error), last
run and the warnings so far.

### Presets

Built in:

| Preset | Does | Triggers |
|---|---|---|
| scribe | records entries; asks for missing explanations | turn-end, compaction, worker-report; intervalSeconds 600; cooldown 300 |
| redundancy | warns of repeats of the ledger | as scribe, and toolCalls 30 to catch a repeat while it is under way; cooldown 120 |
| drift | warns of work against what the chat was asked to do | turn-end; intervalSeconds 900; cooldown 300 |
| performance | raises a cost out of proportion to the work's share (grass taking 50 ms of a 16.6 ms frame), a cost that got worse unremarked, or work whose cost matters left unmeasured | turn-end, worker-report; intervalSeconds 900; cooldown 300 |
| verification | raises a result its evidence does not support: a build without the change, the wrong baseline, old numbers quoted as current, runs picked after seeing them, a report the code or output contradicts | turn-end, worker-report; cooldown 120 |

Each returns: scribe entries and asks; redundancy warnings; drift drift;
performance concerns and asks; verification concerns.

Every preset is editable in Settings → Watchers or with `atelier tool
watcher preset show|save|delete`. A preset is saved for a project or for
every project (`preset.save` / `preset.delete`, scope project or install):
the project's settings save for the project, the app settings for every
project.
One saved for the project beats one saved for every project, which beats a
built-in with the same id; deleting a saved copy brings back the one below
it, so deleting a changed built-in resets it to its default. Triggers are
checked on save: events from turn-end, compaction and worker-report,
intervalSeconds 0 or at least 60, toolCalls 0 or more, cooldownSeconds 0 or
more (180 when left out), and `returns` at least one kind. Watchers and
presets saved before `returns` and `cooldownSeconds` existed were given them
once, when the app started: a copy of a built-in got the built-in's, any
other every kind and 180 seconds. A watcher keeps the
copy it was added with, so a change reaches only watchers added afterwards,
with one exception: a watcher made from a built-in and still on one of its
earlier defaults, which the user never chose, is moved to the current
default when the app starts. One whose triggers the user changed keeps them.
Each watcher runs in a side chat of its own. It starts on the watched
chat's account, model and effort; the user can pick others on the card,
and the next run then starts a new chat on them. A run is one turn of that
chat: the check is its prompt and the reply is read as JSON. Stop ends the
turn and records the run as stopped; the watcher stays on. Deleting a
watcher deletes its chat. The chat is never a worker: it does not report to
the chat it watches, is not listed with its workers or in the sidebar, and
no watcher reads it.

## How it looks

- The chat's Agents view has a Watchers section: each watcher's name,
  status, model, effort, account, last run, entries and warnings, drawn
  with the same card and stats as a worker. Its actions are Pause or
  Resume, Run now, Stop (while it checks), Account and model, and Delete
  (after a confirmation). Opening it opens its chat. Add watcher offers the presets, and Edit presets… opens the
  project settings at Watchers.
- The Watchers section and the Ledger view say "Loading…" until their
  first read arrives, never "No watchers" or "No entries". If that read
  fails, they say so and offer Retry.
- Settings → Watchers, in the project and the app settings, lists the
  presets like workflows: name, triggers and where each comes from (Built
  in, All projects, Edited, Custom). One opens in an editor of settings
  rows: General (name, Watch workers), Prompt, Runs (one switch per
  event, Every N minutes, After N tool calls, Cooldown in minutes) and Sends
  back (one switch per kind of reply), with Duplicate, Reset to
  default and Delete under More actions.
- The Ledger tab shows the entries, filtered by type, each with its status and a
  link to the chat it came from, and topics the chat may want to attach.

## HTTP

`POST /api/workbench/ledger` and `POST /api/workbench/watchers`, with an
`action`; `atelier tool ledger` and `atelier tool watcher` post to them as
the chat they run in. The user's screens add `actor: owner`.
