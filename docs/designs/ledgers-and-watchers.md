# Topic ledgers and watchers

Agents forget what was already tried, measured or researched, and redo it.
They forget to record results. They drift onto work that contradicts the
task. Ledgers keep a durable, structured record of an area of work, and
watchers are model calls the app makes on a chat's activity: the scribe
keeps the record, and guards warn when a chat repeats settled work, drifts
or reports a result its evidence does not support.

## Topics

A topic is a named ledger in a project (`slug`, `name`, `summary`). The
project holds topics; only chats attached to a topic see it.

Every chat has at least one topic from its first message. Before a chat
with no topic starts its turn, the **topic picker**, one model call of at
most 30 seconds on the commit-message model, reads the message and the
project's topics and attaches the chat to the ones its work is in, or makes
a new topic when none fits. The chat reads what it was filed under as a
block after its message. When the picker fails, the chat goes under the
closest topic by its words, or else "general". Terminal chats and watchers
get no topic.

- A worker starts with a copy of its orchestrator's topics, plus any the
  picker adds for its brief. A topic the orchestrator attaches later does
  not reach a worker already working. A worker made before copies existed
  sees its orchestrator's topics while it has none of its own.
- A fork starts with a copy of its parent's topics.
- Detaching a chat's last topic is refused: attach the right one first.
- Making a topic close to an existing one (the same slug stem, or half its
  words shared) is refused, naming the existing topic to attach instead.
- A topic with no entries and no chats for 14 days is removed when the
  topics are listed.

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
- Each entry keeps the folder of the chat that made it. It is judged in
  the project's folder when its commit is on the project's branch, and in
  its own folder otherwise. Once that folder is gone, the entry is
  unverifiable.
- An entry the scribe doubts is marked needs review, with the reason,
  until a contest, an explanation or its outcome answers the doubt.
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
too. A preset has a kind: the **scribe** keeps the ledger, and a **guard**
checks the work and sends notes. Each run is one model call; no watcher has
a chat of its own (docs/designs/watchers-and-topics.md §6).

### When a watcher runs

| Kind | Runs |
|---|---|
| guard | at a stop: a turn ends (a mid-turn state goes to idle, waiting_for_agents, stopped, errored or dormant, and no queued message continues it), or a worker stops, for its orchestrator's guards |
| guard that warns of repeats (`redundancy`) | also after 30 tool calls, to catch a repeat while it is under way |
| scribe | when a compaction starts, when a chat stops for good, and every 600 seconds, reading the whole tree in one call |
| any | Run now, at once, even with nothing new |

- **Only with something new.** Every trigger but Run now runs only when a
  chat said or printed something since the watcher's last run, so an idle
  chat costs nothing. A paused watcher does not run.
- **Cooldown.** A watcher runs on one chat at most once per its
  `cooldownSeconds` (`atelier tool watcher add PRESET --cooldown
  SECONDS`). A stop that comes while it runs or cools down is not lost: the
  watcher runs once when both are over and reads all that happened
  meanwhile.
- **No self-trigger.** Every line a watcher sends names it. A turn started
  by that line, such as the chat answering the scribe's question, does not
  run that watcher; the next run reads the answer. Lines watchers send are
  not read as the chat's own activity.

### A run

A run is one model call on the watched chat's provider, account and model,
unless the user picked others on the watcher's card. Runs on different
chats go at once. A prompt starts with the ledger, one short line per
entry, then the chat's new activity, then the entries the activity cites
by number in full, then the watcher's own prompt. Every watcher of a chat
shares the ledger as a prefix, the guards checking one stop share the
activity too, and the provider's prompt cache reads them once. Stop ends a run and
records it as stopped; the watcher stays on.

A watcher remembers between runs in the database, not in a chat. Each run
is told:

- the notes it raised on this chat before, and why each dismissed one was
  dismissed;
- what earlier runs on this chat checked (the coverage log), so it does not
  check the same fact twice;
- how the chat answered each note.

The model gets the watcher's prompt, the reply shape, what the chat was
asked to do, its ledger and that activity, and answers with the kinds its
preset returns, out of `{"entries", "warnings", "drift", "concerns",
"asks"}`. A preset's `returns` lists them, and the user picks them under
Sends back in the preset's editor. A kind the watcher does not return is
dropped from its reply, and a guard never returns entries. The scribe's
reply also lists the entries it doubts. The new activity is the chat's words, the
tools it called, and the last 600 characters each tool printed, where a
benchmark's numbers usually are.

- Entries go to a topic of the chat they came from, as that chat's, with
  that chat's folder.
- The scribe asks a chat at most one question per run, about all its
  unexplained attempts at once, and never about an attempt still under way.
- An entry the scribe doubts, such as numbers from a build without the
  change, is marked **needs review** with the reason. The scribe does not
  message the worker about it; the flag goes with the worker's next report.
- Warnings cite an entry (#N). Drift quotes the words of the request it
  conflicts with. A concern quotes the chat's words or a tool's output it is
  about, such as a number, and is marked `urgent` when work under way will
  be wasted unless the chat stops.
- A run with nothing to say posts nothing.

### Where notes go

- **Now.** An urgent concern, or a warning or drift while the chat is in a
  turn, goes into the chat at once and interrupts the turn. A worker's
  orchestrator is told too.
- **A worker's notes go to its orchestrator, not the worker.** The
  orchestrator decides what the worker should hear. When a worker stops, its
  report waits at a report gate for the guards checking that stop, at most
  the longest `reportWaitSeconds` among them (180 when left out), and
  carries their notes. A report that went before a guard answered says
  which checks are still running, and their notes follow as a message of
  their own. A failed check is named in the report. A worker that stopped
  with an error, or was stopped, is reported at once.
- **Any other chat's notes wait in its tray.** The tray starts no turn. Its
  notes go with the chat's next message, whoever sends it, at most once
  every two minutes; notes raised in between wait for the next one. A note
  already waiting is kept once, however often a guard raises it. A slash
  command carries none. The notes go as a block after what was typed, so
  the message shows only what was typed.
- **Quiet stops.** A worker whose turn ends waiting on its own run, with no
  ledger entry since its last report, sends no report. Its guards still
  look. With new entries it is reported as "is waiting on a background
  job", never as "finished": it goes on by itself when the job ends.

### Note outcomes

Each note ends **acted**, **dismissed** or **expired**:

- acted: the chat's next turn acts on it, as a model call reads from that
  whole turn: its words, its tool calls and their output. The call's cost
  counts in the watcher's cost;
- dismissed: with a reason, by the user in the tray or by an agent with
  `atelier tool watcher dismiss NOTE --reason TEXT`. A watcher raises a
  dismissed note again only with new evidence: different quoted words;
- expired: nobody answered it for a day.

`atelier tool watcher notes [--all]` lists the notes waiting for this chat,
or every note with its outcome.

### Failures

- A failed run is recorded with its error. The report gate treats it as a
  check that did not answer. Three failures in a row pause the watcher, and
  its card says why.
- A run the account cannot make (signed out, usage or rate limit, service
  down, no network) is recorded as unavailable. It never counts toward the
  pause: the watcher runs again once the account can. Its card shows the
  error. Watchers an older build paused for such a failure resume at start.
- Watchers have no spending cap. Each run's cost is recorded and shown in
  the watcher's weekly stats.

Each run is recorded (at, trigger, chat, status, cost, and what it
returned). The watcher list shows status (idle, checking, warned, error),
last run, warnings so far, and the last 7 days: runs, cost, notes and the
share acted on. A watcher with at least two notes in the week, fewer than
20% of them acted on, is marked "Rarely useful". The user decides what to
do with it.

### Presets

Built in:

| Preset | Kind | Does | Returns |
|---|---|---|---|
| scribe | scribe | records entries, asks for missing explanations, marks doubted entries for review | entries, asks |
| redundancy | guard | warns of repeats of the ledger; also checks after 30 tool calls | warnings |
| drift | guard | warns of work against what the chat was asked to do | drift |
| performance | guard | raises a cost out of proportion to the work's share (grass taking 50 ms of a 16.6 ms frame), a cost that got worse unremarked, or work whose cost matters left unmeasured | concerns, asks |
| verification | guard | raises a result its evidence does not support: a build without the change, the wrong baseline, old numbers quoted as current, runs picked after seeing them, a report the code or output contradicts | concerns |

Every preset is editable in Settings → Watchers or with `atelier tool
watcher preset show|save|delete`. A preset is saved for a project or for
every project (`preset.save` / `preset.delete`, scope project or install).
One saved for the project beats one saved for every project, which beats a
built-in with the same id; deleting a saved copy brings back the one below
it. A built-in follows the code until it is saved; a saved one is marked
edited. A preset without a kind takes the built-in's of the same id, or is
a guard when it returns warnings, drift or concerns and a scribe otherwise.
On save, `cooldownSeconds` is 0 or more (180 when left out) and `returns`
has at least one kind. A watcher made from a built-in and still on one of
its earlier defaults is moved to the current default when the app starts;
one the user changed keeps its settings.

Deleting a watcher deletes it and its coverage log.

## How it looks

- The chat's Agents view has a Watchers section: each watcher's name,
  status, model, account, last run, warnings, its week's stats, a "Rarely
  useful" mark and why a paused watcher was paused, drawn with the same card
  and stats as a worker. Its actions are Pause or Resume, Run now, Stop
  (while it checks), Account and model, and Delete (after a confirmation).
  Add watcher offers the presets, and Edit presets… opens the project
  settings at Watchers.
- The tray is a card above the message box, like the queued messages: each
  waiting note with the watcher's name and the words it quotes. Dismiss
  opens a reason box; the note leaves the tray once a reason is given.
- The chat's header shows a chip for each topic the chat is filed under. A
  click opens the Ledger tab narrowed to that topic, under its name, with
  All topics to go back.
- The Watchers section and the Ledger view say "Loading…" until their
  first read arrives, never "No watchers" or "No entries". If that read
  fails, they say so and offer Retry.
- Settings → Watchers, in the project and the app settings, lists the
  presets like workflows: name, kind and where each comes from (Built in,
  All projects, Edited, Custom). One opens in an editor of settings rows:
  General (name, Watch workers), Prompt, Runs (Cooldown in minutes) and
  Sends back (one switch per kind of reply), with Duplicate, Reset to
  default and Delete under More actions.
- The Ledger tab shows the entries, filtered by type, each with its status,
  a Needs review mark when the scribe doubts it, and a link to the chat it
  came from, and topics the chat may want to attach.

## HTTP

`POST /api/workbench/ledger` and `POST /api/workbench/watchers`, with an
`action`; `atelier tool ledger` and `atelier tool watcher` post to them as
the chat they run in. The user's screens add `actor: owner`.
