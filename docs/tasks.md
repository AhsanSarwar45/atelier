# Tasks

A task is a task owned by the app, tied to the chat session that
holds it, with a type that decides what the agent must promise when it creates
the task and what it must prove when it finishes.

## Principles

- The app owns tasks. There is no separate board to keep in sync, no hooks
  that police it, and no landing step. The only way to change a task is the
  `atelier task` CLI (agents) or the Tasks screen (the user).
- Agents work in the worktree the user opened the session in. They never
  create worktrees or branches for a task.
- Agents never create a task on their own initiative. The user asks with
  `@task`, or the agent proposes one (`atelier task propose`) and the user
  answers **Create task**. The server enforces this: an agent's `create` is
  refused unless the session's latest owner message has a bare `@task`. An
  owner who turns **Require approval** off lets agents create tasks
  themselves (see Require approval).
- Each type has a plan (given at create) and a result (given at done). The
  server rejects a result that does not cover the plan.
- Tasks are test-first. Every plan item carries one or more checks, written
  before the work and approved by the user with the plan in one step. The
  server records the files they rely on, requires them to fail at start and
  pass at done, and ticks items itself. Agents cannot tick an item by
  saying so (see Checks).
- "Done" means the result is accepted, and for code-changing types that the
  named commits exist in the session's repository. Merging is separate: the
  card shows whether the commits reached the base branch, and the user asks
  for a merge with `@merge` (see Merging).

## Turning tasks off

Settings → Tasks has a **Use tasks** switch for the whole app, and each
project's settings choose **Same as app**, **On** or **Off**. A project's own
choice wins. Tasks are on until the user disables them.

The choice is saved as `{"enabled": true|false}` in `tasks.json`: in the data
folder for the app, and in the project's own folder there for a project
(`tasks::switch`). It is the user's, so it is never saved in the repository,
whatever the project's Settings location is, and every worktree follows it. A
`.atelier/tasks.json` that an older version saved is moved there; a committed
one is read once and left in place. `GET` and `PUT /api/workbench/tasks-switch[?project=ID]`
read and change it.

Where tasks are off, the whole system is hidden, so a chat cannot learn it
exists:

- A chat's guidance leaves out the Tasks rules, its open tasks and the task
  lines of the orchestrator and worker roles.
- `@task`, `@merge`, `@matrix`, `@audit` and `@grid:` add nothing to a
  message, and the `@` menu offers no tasks, grids or task lines.
- `atelier task` and `atelier grid` refuse with "Tasks are disabled" before
  they reach the app.
- The project has no Tasks tab and nothing task-related waits on the user.

Open chats pick up a change when they next connect. Existing tasks are kept,
and come back when tasks are enabled again.

## Require approval

Settings → Tasks also has a **Require approval** switch, scoped like Use
tasks: the app's choice, and per project **Same as app**, **On** or **Off**.
It is on until the user disables it. It is saved in the same `tasks.json`
as `{"approval": true|false}`, beside `enabled`
(`tasks::switch::approval`). `GET /api/workbench/tasks-switch` answers it
under `approval: {install, project, enabled}`, and `PUT` changes it with
`{"scope": …, "setting": "approval", "enabled": …}`.

Where approval is off:

- An agent's `atelier task create` needs no `@task` in the user's message.
- The chat's Tasks rules tell the agent to write the check files, run
  `atelier task create` and start the task, instead of proposing and
  waiting.
- `atelier task propose` creates the task at once, for a chat whose rules
  were given before the change. No proposal waits on the user.

Open chats are told the new rules when they next connect.

## Require merge

Settings → Tasks also has a **Require merge** switch, scoped like Require
approval, and a **Target branch** field shown while it applies. Require
merge is off until a scope turns it on. Both are saved in the same
`tasks.json`, as `{"merge": true|false, "mergeBranch": "main"}`
(`tasks::switch::merge_rule`). A project's own choice and branch win over
the app's. An empty branch means the repository's default branch (see
Merging). `GET /api/workbench/tasks-switch` answers under `merge: {install,
project, enabled}` and `mergeBranch: {install, project, branch}`; `PUT`
takes `{"scope": …, "setting": "merge", "enabled": …}` or `{"scope": …,
"setting": "mergeBranch", "branch": …}`. A name that `git check-ref-format
--branch` rejects is refused.

Where Require merge is on, a task with commits is done only once every
commit is in the target branch (an ancestor of its tip, as for the Merged
badge). Atelier never merges by itself: the agent merges, so it can resolve
conflicts and re-run the tests.

- **Tasks without review.** If any commit is missing from the target branch,
  `atelier task done` exits with an error before running the checks. The
  agent gets the merge steps and runs `done` again after merging. If Git
  cannot verify the branch or repository, the agent reports the problem.
- **Tasks with review.** The user reviews the result before merging. If
  commits still need merging when the user clicks **Approve**, the task
  returns to its chat in progress (todo if that chat has another task in
  progress). The approval stands. After merging, the agent runs `done`
  again to finish the task.
- **Uncommitted changes.** If the target checkout has local changes, both
  paths pause before giving the agent merge instructions. The task card
  names the branch and offers **Allow merge** in chat and in Tasks. The
  button authorizes this task's merge only. Atelier checks the request
  again and sends the assigned chat instructions to preserve the edits,
  merge locally, restore any saved changes and verify them. The task stays
  open until Git confirms the merge.
- **Uncommitted changes and `@merge`.** `@merge` asks the same way, with or
  without a task: the chat gets a pin with **Allow merge** and **Deny**, and
  its agent is told to wait. Allow merge covers one merge of that branch into
  that target checkout. Atelier checks the request again, then sends the
  agent the same instructions. If the branch or checkout changed, the request
  ends and `@merge` has to be sent again.
- **Rules.** The Tasks rules chats receive name Require merge and the target
  branch, and no longer leave merging to the user.
- Tasks without commits are not affected.

Open chats are told the new rules when they next connect.

## Data

Stored in `workbench.db`.

`task`

| column | type | notes |
|---|---|---|
| `project_id` | text | with `number`, the key |
| `number` | integer | per project, from 1; shown as `#12` |
| `type` | text | one of the types below |
| `title` | text | ≤ 120 chars |
| `why` | text | one line, ≤ 300 chars |
| `status` | text | `todo`, `in_progress`, `blocked`, `review`, `done`, `cancelled` |
| `session_id` | text, null | the session that holds it; null = unassigned |
| `created_by` | text, null | session that created it |
| `plan` | json | the type's plan |
| `result` | json, null | the type's result plus shared done fields, flat: `{summary, commits, followups, ...result}` |
| `unmet criteria` | integer | 1 when done but some plan item was not met |
| `blocked` | json, null | `{cause, needed_to_resume}` |
| `cancel_reason` | text, null | |
| `pending_amend` | json, null | unused: plan changes once waited for the user here |
| `checks` | json, null | plan items checked while in progress: `{<result list>: [entry, …]}` in plan order (see Checking items) |
| `approved_hashes` | json, null | per item, per check: sha256 of each of its `files` and of the harness files, taken at approval (see Checks) |
| `check_runs` | json, null | the last run of each check: `{ITEM: {CHECK: run}}` |
| `check_flags` | json, null | flags for the user: weak checks, changed check files, added skips, deleted tests |
| `created_at`, `updated_at`, `started_at`, `finished_at` | integer ms | |

`task_proposal`: a task an agent asked to make, kept apart from tasks so it
takes no number and is in no list until the user says yes.

| column | type | notes |
|---|---|---|
| `project_id`, `id` | text, integer | the key; `id` counts from 1 per project |
| `session_id` | text | the chat that proposed it |
| `type`, `title`, `why`, `plan` | | as for a task, checked the same way |
| `status` | text | `pending`, `created`, `just_do_it`, `cancelled`, `changes_requested`, `superseded` |
| `note` | text, null | what the user asked to change (`changes_requested`) |
| `task_number` | integer, null | the task **Create task** made |
| `created_at`, `decided_at` | integer ms | |

`task_event`: `(project_id, number, seq, at, kind, session_id, actor, payload)`.
`actor` is `agent` or `owner`. Every state change appends one row. Kinds:
`created`, `started`, `checked`, `blocked`, `unblocked`, `amended`,
`amend_undone` (older histories: `amend_proposed`, `amend_approved`,
`amend_rejected`), `done`, `submitted`, `approved`,
`reopened`, `cancelled`, `taken`, `released`.

## Lifecycle

```
todo ──start──▶ in_progress ──done──▶ done
  │                │   ▲  │
  │             block unblock  done (review types) ──▶ review ──approve──▶ done
  │                ▼   │                                 └──reopen──▶ in_progress
  │              blocked
  └──────── cancel (from any state but done) ──▶ cancelled
```

- A session holds at most one `in_progress` task. `start` fails otherwise.
- `take N` moves a task to the calling session. If it was `in_progress`
  elsewhere it becomes `todo`. The old session loses it.
- When a session is deleted, its open tasks become unassigned
  (`session_id = null`). Anyone can `take` them.
- The front end shows an `in_progress` task whose session is not running as
  **paused**. This is a display state, not stored.
- Review types (`plan` and the visual types `ui_change`, `ui_feature`, `ui_bug`, `render_change`, `render_feature`, `render_bug`) go to `review` on `done`. The user
  approves (→ `done`) or reopens with a note (→ `in_progress`; → `todo` if
  the task is unassigned or its session already has another task in progress).
- `amend` applies at once: the plan is replaced and `done` is validated
  against it. The user can undo the last change (`undo_amend`).
- The user's approve, reopen and undo answers are told to the chat
  assigned the task (see Owner answers).
- Done with an unmet plan item is allowed only with a reason for that item.
  The task is then `done` with `unmet criteria = 1`.

### Checking items

For a task with checks, `atelier task check N ITEM` takes no payload: the
server runs the item's checks and ticks it when every one passes (see
Checks). The rest of this section is the rule for tasks made before checks.

`atelier task check N ITEM` records one plan item's result entry while the
task is `in_progress`, so the card ticks items as they are met instead of all
at the end. The entry is the one the type's result has for that item (its
`id` may be left out) and is checked the same way; evidence files are
uploaded as for `done`. Running it again for the same item replaces the
entry. Only the chat assigned the task may check, only while it is
`in_progress` (a blocked task is unblocked first). Each check appends a
`checked` event `{item, met, entry, reason?}` and prints the card with
`event: "check"`.

The types with items: `feature` (criteria), `general` (done_when),
`ui_change` (screens), `ui_feature` (screens), `ui_bug` (screens),
`render_change` (scenes), `render_feature` (scenes), `render_bug` (scenes),
`optimization` (targets), `investigation` (questions,
answered in answers), `refactor` (invariants), `tests` (behaviors), `qa`
(scenarios), `docs` (pages), `chore` (steps). `bug`, `plan` and `review`
have none.

- `done` merges the recorded entries into its result; an entry in the done
  payload wins for the same item, so done only has to give the missing ones
  (and the type's other fields). It is refused while any item has no entry,
  naming the open ones. Once done, the result holds them and `checks` is
  cleared.
- An amend drops the entries of items the new plan no longer has and keeps
  the rest; an undo brings them back.

### Proposals

```
propose ──▶ pending ──Create task──────▶ created (a todo task in the proposing chat)
               ├──Work without a task──▶ just_do_it
               ├──────Cancel───────────▶ cancelled
               ├──────Request changes──▶ changes_requested (with the user's note)
               └──────the chat proposes again──▶ superseded
```

- `atelier task propose` checks the draft like `create`, stores it, and prints
  a `task` widget with `event: "propose"`. The agent then stops.
- The card offers the user **Create task**, **Work without a task**, **Request
  changes** and **Cancel**. Create task makes a `todo` task (actor `owner`,
  event payload `{proposal: id}`) assigned to the proposing chat. Request
  changes asks for a note and stores it; the agent is told `Owner asked for
  changes to proposal "T": <note>` and to propose again. The others only
  record the answer.
- A chat that proposes while one of its proposals still waits replaces it:
  the older one becomes `superseded`, leaves the pins, and its card
  folds to one line, "Replaced by a newer proposal".
- Whichever is chosen, the chat's agent is told as a prompt, e.g. `Owner
  chose Create task for proposal "T": task #N created. Start it with …`. If
  the chat is mid-turn the prompt is queued and sent when the turn ends; if it
  is not running it is started.
- Deleting the chat cancels its pending proposals.

### Owner answers

When the user approves or reopens a task in review, or undoes its plan
change, and the action succeeds, the chat assigned the task is told
as a prompt, queued like a proposal's answer (queued while the chat is
mid-turn, started if it is not running). A task assigned to no chat tells nobody;
the user's other actions (`cancel`, `release`) tell nobody.

- **approve** sends `Owner approved task #N "T".` or
  `The workflow approved task #N "T".` for a workflow. With Require merge
  on, the message includes any remaining merge steps. If the target has
  uncommitted changes, the card asks for permission first.
- **approve_merge** sends merge instructions to the assigned chat once the
  user allows the merge. A workflow cannot grant this permission.
- **reopen**: `Owner reopened task #N "T": NOTE. Continue the work and run
  done again.` (no `: NOTE` when the note is empty). A reopened task left
  `todo` says ``Start it again with `atelier task start N`, continue the
  work and run done again.`` instead.
- **undo_amend**: `Owner undid the plan change for task #N "T": continue
  with the plan as it was before.`

### Reconnect

When a chat connects (opened, resumed or restarted), its session instructions
end with its open tasks and pending proposals, so a resumed agent knows what
it was doing:

```
Your open tasks in this chat:
#4 [in_progress] bug: Export drops the last line
#6 [blocked] feature: CSV export
proposal [awaiting the user's answer] docs: Document the export
```

Nothing is added when there are none. Open means `todo`, `in_progress`,
`blocked` or `review`.

## Checks

Every plan item and grid cell is defined by one or more checks: shell
commands written before the work that fail now and pass once the item is
met. The user approves them, the server runs them, and only the server
ticks an item. This is what keeps an agent from declaring an item met, or
from editing a test until it passes.

### A check

```json
{
  "name": "repro",
  "command": "cargo test -p app export_keeps_order",
  "kind": "test",
  "given": "a project with 3 chats", "when": "it is exported", "then": "the chats keep their order",
  "red": "export_keeps_order.*FAILED|assertion",
  "timeout_s": 600,
  "files": ["server/tests/export.rs"],
  "bench": {"value": "p50_ms=([0-9.]+)", "runs": 10, "warmup": 2, "budget": {"max": 0.4, "unit": "ms"}}
}
```

| field | notes |
|---|---|
| `name` | unique within its item, `[a-z0-9-]+` |
| `command` | run with `sh -c` in the task's folder; exit 0 is a pass |
| `kind` | `test`, `benchmark`, `structure` (a grep or file check) or `characterisation` (behaviour that must not change) |
| `given`, `when`, `then` | the behaviour in words; shown on the card |
| `red` | regex the failing output must match at start; not used for `characterisation` |
| `timeout_s` | default 600, at most 3600 |
| `files` | the files the check relies on: its test file, a script, a baseline image. Recorded at approval |
| `bench` | only for `benchmark`: `value` is a regex with one group read from each run's output; `runs` (at least 10) and `warmup`; `budget` is `{max, unit}` (absolute) or `{improve_pct, unit}` (p50 at least that much under the start-of-task baseline) |

Each plan item, under whatever key its type uses (`criteria`, `done_when`,
`screens`, `scenes`, `targets`, `questions`, `invariants`, `behaviors`,
`scenarios`, `pages`, `steps`), has `checks: [Check, …]`, one or more, and
all must pass for the item to be met. A type with no item list (`bug`,
`plan`, `review`) puts them in the plan's own `checks`. `create` and
`propose` refuse an item without a check, or a malformed check.

`atelier task types TYPE` prints, after the plan and result shape, the
type's check recipe: what to check for that kind of work, with one to three
example checks. The recipes live in `server/src/workbench/tasks/recipes.md`.

What makes a good check, in short (the tasks skill says the same to
agents): one observable behaviour per check and as many checks as the item
needs; assert outcomes (return values, DOM, files, HTTP, exit codes), never
that a mock was called, and mock only external boundaries; fail for one
stated reason, the one in `red`; run in under about two minutes.

### Project settings

In the project's manifest:

```toml
[tasks]
harness = ["vitest.config.ts", "package.json", "server/Cargo.toml"]
test_command = "npm test && cargo test"
```

- `harness`: test configuration the checks depend on. It is recorded with
  every check, so the user sees at done when a task changed the runner
  (excluded a file, changed a timeout, swapped the test script).
- `test_command`: the project's whole suite, run at `done` on top of the
  task's checks. Optional.

### Approval and review

The user approves every check in one step: **Create task** on a proposal,
an agent's create after the user's `@task`, approving a grid, or approving
an amend. At that moment the server stores, per item and per check, the
sha256 of each file in `files` and of every harness file
(`approved_hashes`). The check files must therefore exist when the task is
proposed or created; an agent writes them first.

A check file inside a test folder (the topmost ancestor named `tests`,
`test`, `__tests__`, `spec` or `e2e`) also records the other tracked files
in that folder: shared test helpers, fixtures, tolerances and baselines. The
other test files there (`*.test.*`, `*.spec.*`, `test_*.py`, `*_test.*`,
`*_spec.*`) are left out: they are other tests, which a task's change may
make out of date.

Nothing is locked. An agent may edit any file while it works, including a
check's own file: a Rust test often lives in the same file as the code it
tests. Checks always run as the files are now. The protection is review,
as in SWE-bench and Anthropic's agent guidance, not a lock:

- At done, every recorded file that changed since approval gets a
  `check-file-changed` flag on the review card, naming the file, so the
  owner sees each edit to a check, a test helper or the harness.
- When an item's check files changed, `task check` and `done` end with a
  warning to the agent: "Warning: you edited tests/x.rs, which the checks
  use. Make sure each check still tests the real behaviour and was not
  weakened to pass."
- A check cannot pass by running fewer tests. At start the server records
  how many tests each check's output reports (cargo, vitest and pytest
  summaries). A later run that reports fewer fails with, for example,
  "ran 1 test, 3 at start".

Tasks approved under the old lock keep their recorded hashes; those are
now only used for the flags.


### Amend

When a check is wrong or cannot be met, the agent runs `atelier task amend
N` with the whole new plan and a `reason` (what it ran, what it printed).
It applies at once; the user does not approve it. Once it applies, the
changed checks' files are recorded anew and the changed items are unmet.

A change that may weaken what the user approved still applies, since the
test can be wrong. The server compares the plans: an item removed, a check
removed, or an approved check changed (its command, files, red pattern or
kind) may weaken it. The reply names each one and asks the agent to make
sure it doesn't, and to amend it back if it does. A change that only adds
says nothing of weakening.

The chat line shows the change and what may weaken, with **Undo change**.
`undo_amend` restores the plan, the stored runs and the recorded entries as
they were before the last change, while the plan is still the one that
change made. It is refused with `no plan change to undo` otherwise.

### Agent rules for checks

The tasks skill tells agents: read the approved checks first; never edit,
delete, skip or rename approved check files, the harness config or
baselines (the server rejects it); implement the behaviour generally, never
branch on test inputs or override equality; make the smallest change to
green and refactor in separate commits; unit-level red-green inside an item
is recommended, not required; file an amend with evidence when a check is
wrong or impossible.

### Grids

Grid columns carry check templates where `{row}` is replaced by the row id.
A cell may add its own checks, or replace the column's with `override:
true`. Approving the grid approves them. A cell with no check is shown as
"Needs a check" and cannot be claimed. Claiming runs the cell's checks red,
and `atelier grid prove` runs them green. See docs/grids.md.

### Notes

The user or any agent can leave a note on any task in the project, in any
state, done and cancelled included: `atelier task note N --text TEXT`, or
**Add note** on the task card. The agent need not hold the task. A note is a
`note` event (`{text}` payload) and changes nothing else; the text is
required and at most 4000 characters. The task's JSON lists them as `notes:
[{actor, sessionId, at, text}]`, oldest first, and `atelier task show N` and
the task card show them.

### Migration

A task created before checks (no `checks` key anywhere in its plan) keeps
the old rules entirely: `task check` takes the agent's result entry, `done`
takes the item entries, nothing is locked or run. Tasks already started or
in review, and cells already proved, are untouched. New tasks and open cells
use checks.

## Task types

The built-in types are below. The install and each project can add their
own and give any type default items, in `task-types.json`: in the data
folder for the install, and next to the project's manifest for a project.
A project inherits the install's types and items, adds its own, and can turn
a type or an item off (`disabled`, `disabled_items`). The file:

```json
{"types": [{"name": "api_change", "description": "…", "code": true, "review": false}],
 "items": {"ui_change": [{"id": "phone", "text": "Works on a phone screen", "checks": []}]},
 "skills": {"ui_feature": ["standard-wording", "web-qa"]},
 "disabled": ["render_change"], "disabled_items": {"ui_change": ["long-text"]}}
```

A type's `skills` are ids of library skills (as `atelier tool skills list`
shows) that an agent reads before working a task of the type. A project's
list for a type replaces the install's; an empty list names none. The
built-in types name none: the install sets them, from settings (**Task
types**: each type's skills, **Add a skill** and remove) or with
`atelier task types edit TYPE <<< '{"skills": ["standard-wording"]}'`. The reply to
`create` and to `start` names the type's skills to read.
`GET /api/workbench/task-types` gives each type's `skills` and the
library's skills as `library: [{id, name, description}]`.

Agents change it with `atelier task types create|edit|disable|enable`; each
change keeps the file as it was in `task-types.history.json` under an id,
and `atelier task types undo` (or the user) puts it back. A change prints a
`taskTypes` card in the chat with **Undo** for that change; the server
refuses it once a later change was made to the scope (`a later change was
made …; undo that first`). Built-in types keep
their shape; only their items change. A custom type is planned and checked
like `general`; its `code` and `review` are kept on each task (`typeDef`)
as they were at create.

Each built-in type has a description that says when to use it (and what
to use instead), and default items (`types.rs`, `TYPES`):

| Type | Default items |
|---|---|
| `bug` | `repro-test`, `same-bug-elsewhere` |
| `feature` | `edge-cases`, `docs-updated` |
| `ui_change`, `ui_feature` | `existing-components`, `screen-sizes`, `standard-wording`, `edge-cases`, `keyboard` |
| `ui_bug` | `repro-test` and the five above |
| `render_change`, `render_feature` | `same-view`, `frame-time`, `artifacts` |
| `render_bug` | `repro-scene`, `same-view`, `frame-time` |
| `optimization` | `measured-runs`, `behaviour-unchanged` |
| `refactor` | `behaviour-unchanged` |
| `tests` | `not-flaky` |
| `docs` | `commands-work` |
| `plan` | `options-weighed` |
| `investigation`, `review`, `qa`, `chore`, `general` | none |

The install or a project turns any of them off with `disabled_items`.

A type's default items are answered in `plan.requirements`, each
`{id, text, checks}` or `{id, text, declined}` (a reason it does not apply).
Agents' creates are refused while one is missing or unanswered. Items with
checks are checked like the plan's own items. A task the user makes from grid
cells gets the type's items, with their checks copied in; `start` waits
until every other item has checks or a declined reason (`amend`). A task
keeps the items it was created with.

## CLI

All subcommands read the session from `ATELIER_CHAT_SESSION_ID` and the server
from `ATELIER_PORT`. Payloads are JSON on stdin or `--input FILE`. Every
mutating call prints an `atelier-widget` block of type `task` (the card) and a
one-line summary. Errors exit non-zero and name the field that is wrong.

```
atelier task types [TYPE]          list the project's types and default items, or print one type's payloads and check recipe
atelier task types create          {name, description, code, review, items?, skills?}   a new type (planned like general)
atelier task types edit TYPE       {items?, skills?, description?, code?, review?}   items and skills replace the scope's own
atelier task types disable|enable TYPE [--item ID]
atelier task types undo            put the scope's types back as they were before its last change
                                   (every types change takes --scope install|project; project is the default)
atelier task create                {type, title, why, plan}   only after the user's @task
atelier task propose               {type, title, why, plan}   ask the user instead
atelier task start N
atelier task check N ITEM          run the item's checks and tick it when all pass (old tasks: its result entry)
atelier task block N --cause TEXT --needs TEXT
atelier task unblock N
atelier task amend N               {plan, reason?}
atelier task done N                {summary, commits?, followups?, result}
atelier task cancel N --reason TEXT
atelier task take N
atelier task note N --text TEXT    a note on any task in the project, in any state
atelier task list [--all]          this session's tasks (or the project's)
atelier task show N
```

### Errors in a payload

`propose`, `create`, `amend` and `done` validate the whole payload before
they refuse it. The refusal lists every error in the payload, one line each,
so the agent corrects them together:

```
The payload has 2 errors:
- title is 130 characters; the limit is 120
- plan.criteria[] (id "save") has no checks: …
```

- One error is given on its own, without the list.
- The errors include unknown fields, missing check files, and grid cells and
  commits that do not exist.
- An error that only follows from another is left out. With an unknown type,
  for example, the plan's fields are not checked, because they depend on the
  type.
- A `decisions` field is accepted and ignored. Agents once gave a reason
  there for every type they did not choose, and a chat opened at that time
  still sends it. Tasks made then keep their reasons, and the card shows them.

The validators add what they find to an `Errors`
(`server/src/workbench/tasks/errors.rs`).

Shared done fields:

- `summary`: string, required.
- `commits`: array of commit SHAs. Required for types marked *code* below.
  Each must exist in the session's repository.
- `followups`: array of `{type, title, why}`. Suggestions only; the user can
  turn one into a task from the card.

Evidence fields hold text, `file:line`, a test name, or a path to an image or
video. Paths to images and videos are uploaded like the presenter does and
shown inline: in the stored result the path is replaced by its served
address, `/api/presentation-assets/<sha256>.<ext>`.

## HTTP

JSON is camelCase. A task:

```json
{
  "projectId": "…", "number": 12, "type": "optimization", "title": "…", "why": "…",
  "status": "in_progress", "sessionId": "…", "sessionTitle": "…", "createdBy": "…",
  "plan": {}, "result": null, "unmet criteria": false, "blocked": null,
  "cancelReason": null, "pendingAmend": null, "checks": null,
  "createdAt": 0, "updatedAt": 0, "startedAt": null, "finishedAt": null,
  "merged": null,
  "checked": true, "checkRuns": {}, "checkFlags": []
}
```

`checked` is true for a task under the check rules. `checkRuns` is
`{ITEM: {CHECK: {exit, passed, outputTail, commit, at, samples?, value?}}}`;
`checkFlags` is `[{item?, check?, kind, text}]` with `kind` one of `weak`,
`proves-nothing`, `skip-added`, `test-deleted`, `exit-in-test`,
`check-file-changed` (with `path`). Plan items carry their `checks`.

`merged` is only in list and detail responses: `true` when every commit of a
done task is in the base branch, `false` when one is not, `null` when there
are no commits or git could not tell (see Merging).

`review` holds the latest submission's event number and approval status as
`{submission, approved}`. This keeps the review attached to the same card
even if the final summary changes after the merge. A pending request for
permission to merge with local changes appears as `mergePermission: {id, branch}`.
It is null otherwise.

- `GET /api/workbench/tasks?project=ID[&session=ID]` → `{projectId, tasks: Task[]}`.
  `session` alone gives that session's tasks; `session` with `all=1` gives
  its whole project's (the CLI's `list` and `list --all`).
- `GET /api/workbench/tasks/:project/:number` → `{task, events: TaskEvent[]}`
  (`TaskEvent = {seq, at, kind, sessionId, actor, payload}`)
- `GET /api/workbench/task-types[?session=ID|project=ID]` → `{types: [{name, code, review, custom,
  description, plan, result, items}], off, offInstall}`: the types on for the chat's (or
  the project's) project, or the install's alone, and the types disabled (`offInstall`:
  by the install, which a project cannot turn back on). `plan` and `result` are short
  field descriptions.
- `POST /api/workbench/task-types` with `{session?|project?, change}` → `{summary, widget?}`: a
  types change (`change.action` `create edit disable enable`, or `undo` with `scope` and,
  from a card, the change's `id`). `widget` is the `taskTypes` card
  (`{projectId, scope, summary, change}`) for a change made in a project.
  The change feed names it as `{kind: "taskTypes", key: projectId or "*"}`.
- `POST /api/workbench/task` with `{action, actor, session?, project?, number?, payload?}`
  → `{task, widget, summary}` or `400 {error}`. `actor` is `agent` (the CLI; `session`
  required, project comes from the session) or `owner` (the UI; `project`
  required). Agent actions: `create propose start check block unblock amend done cancel take`.
  `check` takes `{item, entry}` and, like `done`, `files`.
  Owner actions: `approve approve_merge reopen undo_amend cancel release answer_proposal`.
  `approve_merge` takes `{requestId}` from the pending request. A request
  expires when its task, commits, branches or checkouts no longer match.
  `widget` is the fenced `atelier-widget` text the CLI prints.
  The server also keeps an agent's card (task, proposal, grid and task types)
  for its chat and puts it on that chat's next completed tool call
  (`wire::printed_card`), so a command whose output was piped away
  (`| grep`, `> /dev/null`) still shows its card. A call whose output kept
  the card draws it once.
  `propose` answers `{proposal, widget, summary}`. `answer_proposal` takes
  the proposal id as `number` and `{choice: create|just_do_it|cancel}`, or
  `{choice: changes, note}`, as `payload`, and answers `{proposal, task, summary}` (`task` is null unless
  the choice was `create`); answering one already answered is a 400.
- `GET /api/workbench/task-proposals/:project/:id` → `{proposal}`, where a
  proposal is `{projectId, id, sessionId, type, title, why, plan, status,
  taskNumber, createdAt, decidedAt, note}`.
- Every change is named on the change feed (below). Clients read again.

### What needs the user

`GET /api/workbench/waiting` is the one list of everything that needs the
user (`server/src/workbench/waiting.rs`): a task to review, a merge
permission request, a proposal, a plan change, a tool permission, a question,
a proposed plan, root access. An item says only how important it is, and one rule
(`Importance::shows`) turns that into where it is shown:

| Importance | Means | Pinned | Counted | Announced |
|---|---|---|---|---|
| `blocking` | an agent is stopped until the user answers | yes | yes | yes |
| `important` | finished work the user has to decide on | yes | yes | yes |
| `ongoing` | live now, and the user can end it | yes | no | no |
| `low` | worth listing | no | no | no |

Pinned items are the bar above the composer (`waiting-bar.tsx`), blocking
ones first. Counted ones make the badges. Announced ones are sent as
notifications. A new kind of request is added to the list with its importance and
to `PINS` in `decisions.tsx` with its answers; nothing else decides
whether it shows. `server/tests/fixtures/pins.json` holds the rule and one
item of every kind, and both sides are tested against it.

### The change feed

Every write the app's screens copy is recorded in `workbench.db` by
triggers (`server/src/workbench/changes.rs`): a single revision counter and
one `change_topic` row per thing changed, at the revision of its last
change. Writes kept in files (task types, the tasks switch) record theirs
the same way. Kinds: `tasks` (key: project, also proposals), `grids` (key:
project, detail: slug), `runs` (key: project folder), `asks` (key: project,
a chat started or stopped asking the user something), `rootAccess` (key: the
chat whose root grant changed), `models` (key: provider), `taskTypes` and
`tasksSwitch` (key: project, or `*` for the install).

A window asks the live feed for `changes=1&changes_from=REV`, where REV is
the last revision it heard. The feed answers `{rev, changed: [...]}` with
everything since REV, each thing once, then again after each write. With no
REV, or one the server never reached, it answers `{rev, reset: true}` and
the window reads every copy again. Nothing is lost to a slow or closed
connection: it is caught up from its revision when it reads again.

The feed also names the server's version each time it connects. A window that
hears a different one than it started with reloads itself once, so an old
front end never keeps reading a newer server.

The window keeps each copy in `src/workbench/synced.ts`, which reads it
again when the feed names it, retries a failed read with backoff, and reads
again after a refused write.

The `task` widget is `{type: "task", event, task, detail?}`, where `event`
is the action that produced it and `task` is the snapshot after it.
`detail` is what the change recorded: its event payload without the plans
and the full entry, e.g. a check's `{item, met, reason?}`, a block's
`{cause, needed_to_resume}`, a cancel's `{reason}`. It is left out when
empty (and on cards printed before it existed). A proposal's
widget is `{type: "task", event: "propose", proposal}`, with no `task`.

## Merging

The base branch is the target branch set in Settings → Tasks (see Require
merge), whether or not Require merge is on. Without one it is the branch
`origin/HEAD` points at, else `main`, else `master`.

- **Merged badge.** A done task with commits shows **Merged** or **Not
  merged**: whether every commit is an ancestor of the base branch
  (`git merge-base --is-ancestor`), asked in the assigned (or creating)
  chat's folder, else the project's folder. Answers are cached by
  repository, base tip and commit, so a moved base is asked again.
- **`@merge`** in the composer (the `@` menu's "Merge branch" line) is the
  owner asking the agent to merge the chat's branch into the base branch.
  Like `@task` it is a bare word; `@merge:…` is nothing. When the message is
  sent the server adds what git says about the chat's folder (repository,
  current branch, base branch, the worktree that has the base checked out
  and whether it is clean) and the steps: commit this chat's own uncommitted
  work, merge the base into the branch (never rebase: tasks name their
  commits, and merged is read from ancestry) and re-run the tests,
  fast-forward the base (`git -C <base checkout> merge --ff-only <branch>`,
  or `git fetch . <branch>:<base>` when the base is not checked out), never
  push, and report where the base now points. If the folder is not a repository, has no base branch, is on a
  detached HEAD or on the base itself, it says so and tells the agent to stop
  and tell the user. If the base checkout has uncommitted changes, the user is
  asked for permission first ("Uncommitted changes and `@merge`" above). Only
  the user's message, or a request passed on to the chat, is read this way: a
  notice Atelier sends that quotes `@merge` asks for nothing.

## Types

Lists in a plan have an `id` (string, unique in the list). Each result list
must have exactly one entry per plan id.

Anything you can see on screen or in a render uses a visual type:
`ui_change`, `ui_feature`, `ui_bug`, `render_change`, `render_feature` or
`render_bug`. New work you can see is `ui_feature` or `render_feature`,
not `feature`. A bug you see in the app's interface is `ui_bug`; a bug in
what a 3D scene renders is `render_bug`; neither is `bug`.

The old visual-bug type was split into those two. The server renames its
stored tasks and proposals to `ui_bug` at start (they were all bugs on a
screen), and the front end draws one of its cards saved in a chat as a
`ui_bug` (`LEGACY_TYPES`).

### `bug` (code)
- plan: `symptom`, `repro_steps[]`, `expected`, `actual`, `suspected_area?`
- result: `root_cause`, `fix`, `proof` (evidence that it failed before and passes after), `regression_checked[]`, `screens[]? {name, before?, after}` (see Visual files)

### `feature` (code)
- plan: `outcome`, `criteria[] {id, text}`
- result: `criteria[] {id, met, evidence, reason?}` (`reason` required when not met), `screens[]? {name, before?, after}` (see Visual files)

### `ui_change` (code, review)
- plan: `screens[] {id, name, how_to_reach, change}`
- result: `screens[] {id, before, after, notes?}` (`before` and `after` are images, see below)

### `ui_feature` (code, review)
- plan: `outcome`, `screens[] {id, name, how_to_reach, shows, existed?}`
  (`shows`: what the screen must show; `existed: true`: the screen was
  already there)
- result: `screens[] {id, after, before?, notes?}`. `before` is required for
  a screen whose plan item says `existed: true`; a new screen has only an
  `after`.

### `ui_bug` (code, review)
- plan: the `bug` fields (`symptom`, `repro_steps[]`, `expected`, `actual`, `suspected_area?`) and `screens[] {id, name, how_to_reach}`
- result: `root_cause`, `fix`, `screens[] {id, before, after, notes?}`

### `render_bug` (code, review)
- plan: the `bug` fields and `scenes[] {id, scene, camera, reference?}`
- result: `root_cause`, `fix`, `scenes[] {id, before, after, reference?, notes?}`
  (`before` renders the bug, `after` the same scene and camera fixed)

### `render_change` (code, review)
- plan: `scenes[] {id, scene, camera, change, reference?}` (`reference: true` asks for a reference image of that scene)
- result: `scenes[] {id, before, after, reference?, notes?}`. `reference` is
  optional, and required for a scene whose plan item says `reference: true`.

### `render_feature` (code, review)
- plan: `outcome`, `scenes[] {id, name, scene, camera, shows, existed?, reference?}`
- result: `scenes[] {id, after, before?, reference?, notes?}`. `before` is
  required where the plan item says `existed: true`, `reference` where it
  says `reference: true`.

### Before and after images

For the visual types, `check` and `done` are refused unless each item's
`after`, its `before` (always for `ui_change`, `ui_bug`,
`render_change` and `render_bug`; where the screen or scene existed for `ui_feature` and
`render_feature`) and a `reference` (where given or asked for) are images
uploaded as presentation assets: the CLI uploads files named in the
payload, and the server stores them as
`/api/presentation-assets/<sha256>.<ext>`. A path that is missing or not a
PNG, JPEG, GIF or WebP is refused, and so are a `before` and `after` with
the same contents (the same hash). The same rule holds for the screenshots
on a `feature` or `bug` result.

### Visual files

The safety net under `feature` and `bug`: `done` is refused when any of its
commits change a visual file, unless the result has `screens[] {name,
before?, after}` (screenshots, subject to the image rule above; `before` where
the screen existed). The error names the files, the `screens` field and the
visual types to use instead. The changed files are read with git
(`git diff-tree --name-only -r --root <sha>`) in the session's folder.

Visual files are, by default, `.tsx .jsx .css .scss .html .vue .svelte` and
shaders (`.wgsl .glsl .hlsl .frag .vert .comp .metal .slang`). Tests never
count: anything under `__tests__` or named `*.test.*` or `*.spec.*`. A
project replaces the list in its manifest (`.atelier/project.toml` or its
personal one), with extensions or globs over the path from the repository's
root:

```toml
[tasks]
visual_files = [".tsx", ".css", "assets/**/*.svg"]
```

### `optimization` (code)
- plan: `targets[] {id, name, metric, unit, baseline, target, how_measured, environment, higher_is_better?}`. `baseline` and `target` are numbers; lower is better unless `higher_is_better` is true.
- result: `method`, `targets[] {id, before, after, runs, why_faster?, failure_reason?}`. The server works out `met` from `after` and `target`; `why_faster` is required when met, `failure_reason` when not.

### `plan` (review)
- plan: `question`, `scope`, `constraints[]`
- result: `document` (markdown), `decisions[]`, `open_questions[]`, `proposed_tasks[] {type, title, why}`

### `investigation`
- plan: `questions[] {id, text}`
- result: `answers[] {id, answer, evidence[], confidence: low|medium|high, recommendation?}`

### `refactor` (code)
- plan: `change`, `reason`, `invariants[] {id, text}`
- result: `invariants[] {id, how_verified}`, `files_changed`, `net_lines`, `deviations[]`

### `tests` (code)
- plan: `behaviors[] {id, text}`
- result: `behaviors[] {id, test_path, test_name, fails_without_code, reason?}` (`reason` required when `fails_without_code` is false)

### `review`
- plan: `target` (diff, branch or commit range), `focus[]`
- result: `verdict: approve|changes_needed`, `findings[] {severity: high|medium|low, location, summary, failure_scenario}`

### `qa`
- plan: `scenarios[] {id, steps[], expected}`
- result: `scenarios[] {id, passed, evidence, notes?}` (`notes` required when not passed)

### `docs` (code)
- plan: `audience`, `pages[] {id, path, change}`
- result: `pages[] {id, path, what_changed}`

### `chore` (code)
- plan: `steps[] {id, text}`
- result: `steps[] {id, done, output?, reason?}` (`reason` required when not done)

### `general`
- plan: `outcome`, `done_when[] {id, text}`
- result: `done_when[] {id, met, evidence, reason?}`

## Agent rules (go in the session instructions)

1. Questions, explanations and single small edits never need a task. Work
   that changes several files or takes several steps does. If such a request
   is not already a task, run `atelier task propose` and stop; continue when
   the user's choice arrives.
2. `@task <text>` from the user means: pick the type, draft the plan, run
   `atelier task create`. Don't ask again.
3. Plans are test-first: every item carries checks written before the
   work. Start the task before working on it; start runs the checks red.
   Run `atelier task check` for each item as its checks turn green, not all
   at the end. Block only for a cause outside your control. Finish it with
   `done`. Never leave it in progress at the end of the work.
4. Plan and check changes go through `amend`. Never change scope silently,
   and never edit an approved check file.
   The user's approve, reopen and undo answers arrive as messages;
   after an approval, ask before merging and never merge without the
   owner's yes.
5. Follow-ups are suggestions on the result, not new tasks.

## Front end

- **Task card in a chat** (widget type `task`, `event: "create"`): the one
  card a task prints. Header with `#N`, type, title, status and a met count;
  the plan's items one line each, truncated with an ellipsis (the whole text
  is the tooltip and is in the detail), five at most until **Show all N**.
  Ticked live as items are checked; an item under the check rules shows
  `2 of 3 checks pass` until all do, and its checks (Given/When/Then and the
  command, with the last run) unfold under it. A type without plan items (`bug`,
  `plan`, `review`) shows its short plan. Clicking the title opens the detail.
- **Event lines**: every later change (`start`, `check`, `block`, `unblock`,
  `take`, `amend`, `done`, `cancel`, `approve`, `reopen`, `undo_amend`,
  `release`) is one line: an icon, `#N` and what happened,
  e.g. `Checked “Button works” — met`, `Blocked: <cause>`,
  `Plan changed: +1 criterion “…”`, `Done · 6 of 7 met · 1 missed`. While the
  task (live) still waits on the user for a done, its buttons sit on
  the line (Approve / Reopen); once answered they go and the line says how
  it was answered. A plan change unfolds to its diff, its reason and what it
  may weaken, with **Undo change** while the plan is still the one it made;
  once undone the line says `Undone`. A done line unfolds to the done summary; a done line starts folded
  unless it waits for review. A visual type's check unfolds to its images.
  Clicking the line (not its buttons) opens the task's detail in the Tasks
  tab as a new history entry, so Back returns to the chat.
- **Plan change diff**: only the items added, removed and changed (matched
  by id in the type's plan list) and the other top-level fields that
  changed, never both whole plans. The same in an event line and in the
  detail's pending change panel.
- **Done summary**: met and missed counts, the check flags (proves
  nothing, added skips, deleted tests, exit calls in tests), only the missed items with their
  reasons, root cause and fix for `bug`, `ui_bug` and `render_bug`, the summary, and
  the commits with the Merged badge, and a `feature` or `bug` result's
  screenshots behind their toggles. The whole result per type
  (optimization as a before/after/target table, the visual types as image
  compares, plan as rendered markdown) is behind **Show all**. Used in the
  done line and the detail.
- **Images**: a visual type's before and after images sit side by side
  behind a toggle (with the reference for `render_change` and
  `render_feature`), so they take no room until opened. An item with no
  before (a new screen or scene) shows its after alone.
- **Pins above the composer**: everything in the chat that needs the user
  (see "What needs the user"), with the same answers as its card. Every pin
  has the same layout (`pin-row.tsx`): what it says on the left, its answers
  on the right with the main one first, or underneath when the bar is
  narrow. Two or more fold to a count. Longer ones, a question or root
  access, open to their answers.
- **Checklist panel**: the current session's tasks with live statuses and,
  for a task with plan items, how many are met (`3/7`); an active task lists
  its plan items ticked, missed or open. A task's row opens its detail on
  the Tasks tab.
- **Tasks tab** on the project screen, on every project: tasks grouped by
  status, filters for session and unassigned, a detail panel with history,
  and owner actions: approve or reopen (review),
  cancel, release (unassign), and turn a follow-up into a task (this puts
  `@task <type>: <title> — <why>` in the composer of a chat).
- **`@task`** in the composer: a menu entry that inserts `@task `. `@task:N`
  references an existing task.
- **Proposal card** (a `task` widget with `event: "propose"`): the draft and
  its plan, each item's checks folded under it with any weak-check flags, with **Create task**, **Work without a task**, **Request changes**
  (a note box and Send) and **Cancel** while it waits, and what became of
  it once answered: a note sent back shows as "Changes requested: <note>",
  and a proposal replaced by a newer one folds to one line. It rereads the proposal when
  the change feed names the project's tasks, so an answer given elsewhere shows.
- **Merged badge** on a done task's card, next to its commits.
- **Why this type**: a fold under a task's or proposal's header with the
  agent's reason for each type, its own type's first.
- **Custom types and default items**: a custom type's plan is drawn like
  the type it is planned as (`shape`). A type's default items
  (`plan.requirements`) are listed after the plan's own: those with checks
  tick like any item, declined ones show their reason and are not counted.
- **Types change card** (widget type `taskTypes`): one line saying what
  changed, with **Undo** for that change, `Undone` once undone, or the
  server's reason when it is refused.
- **Settings > Tasks > Types**, and the same tab in a project's settings:
  one row per type, custom types marked, with a switch that enables or
  disables it for all projects or the project. Clicking a row shows its
  description, skills and default items.
  `general` stays on; a type the install disabled shows `Off for all
  projects` in a project.
- **`@merge`** in the composer: "Merge branch" in the `@` menu, offered
  while what is typed after `@` starts "merge".
