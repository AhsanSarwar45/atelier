---
name: tasks
description: Track work as Atelier tasks with the atelier task CLI, test-first.
---

# Tasks

One task in progress per chat, in this chat's folder. Never create branches or
worktrees for tasks.

- No task: questions, explanations, a small single-file edit. Any other edit
  needs one. If no task of this chat covers the work, write only the check
  files, run `atelier task propose`, and stop. The user answers **Create task**
  (start it), **Work without a task**, **Cancel** (remove the check files) or
  **Request changes** (revise, propose again).
- `@task TEXT`: write the plan and checks, then run `atelier task create`.
  `create` is refused unless the user's latest message has `@task`.
- `@merge`: follow the supplied git state and steps exactly.
- Suggest deferred work as a follow-up. Never create a task to postpone it.

## Commands and checks

- Read `atelier-task-tools` before planning, writing checks or using task
  commands. Read notes first with `atelier task show N`.
- Run each command alone. Never pipe or hide the card. JSON goes on stdin per
  `atelier task types TYPE`. Visible changes take a visual type and screenshots.
- Write the checks first: one per observable outcome of every item. Mock only
  external boundaries. Never weaken, delete, skip or rename approved checks,
  harnesses or baselines. Never special-case test inputs, override comparisons
  or add exits to tests.

## Workflow

1. `atelier task start N` before work. Each check must fail for its stated reason
   and print `red`; characterisation checks must pass. Fix refused checks with
   `amend`.
2. Read the approved checks as the spec. Make the smallest general fix. Commit
   refactoring separately.
3. `atelier task check N ITEM` for each item: it marks the item complete only if
   all checks pass. Never report unseen passes.
4. `atelier task done N` with summary, commit SHAs and required result fields. It
   reruns all checks and the project test command,
   refuses while any fails, and shows the user added skips and deleted tests.

- Change scope, plan or checks only via `amend`, with command and output in
  `reason`. It applies at once; users can undo it. If warned it may weaken
  approved checks, verify or revert.
- Impossible item: amend or block. Block only for causes you cannot resolve and
  state what resumes work. Finish, block or cancel when stopping.
- **Owner approved task #N**: it is finished. Leave its commits and branch;
  merging is the user's call, with `@merge`.
- Reopened: address the note and run `done` again. Undone amendment: resume the
  earlier plan.

## Grids

Read `atelier-grids` before any grid work: `@matrix`, `@audit`, `@grid:…`, tasks
with `cells`, `atelier grid`. Cells need no task. Drafts need no `@matrix`.
