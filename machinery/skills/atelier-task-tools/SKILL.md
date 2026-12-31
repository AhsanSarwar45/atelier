---
name: atelier-task-tools
description: Task commands, plans, checks and evidence.
---

# Task details

Apply the current Tasks instructions. Run each task command on its own.
Read `atelier task show N` for the approved plan and notes. Check
`atelier task evidence N` for recorded outcomes.

`atelier task review N` and `atelier task merge N` report state.
They do not grant approval. Follow the instructions on the card for the
next permitted action. Verify the current assignee before changing ownership.

## Commands

Run each alone. Never pipe or hide the task card. Use JSON on stdin per
`atelier task types TYPE`. Fix every error in the payload before retrying.
Read notes first with `atelier task show N`. Leave notes on any task.

```
atelier task list [--all]
atelier task show N
atelier task note N --text TEXT
atelier task take N
atelier task types [TYPE]
atelier task create|propose <<< '{"type":…,"title":…,"why":…,"plan":{…}}'
atelier task start N
atelier task check N ITEM
atelier task amend N <<< '{"plan":{…},"reason":…}'
atelier task block N --cause TEXT --needs TEXT
atelier task unblock N
atelier task cancel N --reason TEXT
atelier task done N <<< '{"summary":…,"commits":[…],"followups":[…],"result":{…}}'
```

## Types

- List enabled types with `atelier task types`. Use `general` only if no
  type fits. Read the skills named by `create` and `start` first.
- Cover every default item in `plan.requirements` with `{id,text,checks}`
  or `{id,text,declined}` giving a one-line reason. Tasks keep their defaults.
- Visible work requires `ui_feature`, `ui_change`, `ui_bug` or, for 3D,
  `render_feature`, `render_change`, `render_bug`. Test behaviour. The user
  judges appearance from before, after and applicable reference images.
  Reserve `feature` and `bug` for nonvisual work. If their commits touch
  visual files, `done` needs `screens: [{name,before?,after}]`.
- Change types only via CLI (`--scope install|project`, default project).
  Users can undo changes. Add types or items only on request or for repeated
  work. New types follow `general`. Only items change on built-in types.

```
atelier task types create <<< '{"name":…,"description":…,"code":true,"review":false,"items":[{"id":…,"text":…,"checks":[…]}],"skills":[…]}'
atelier task types edit TYPE <<< '{"items":[…]}'  # or '{"skills":[…]}'
atelier task types disable TYPE [--item ID]
atelier task types enable TYPE [--item ID]
atelier task types undo
```

## Checks

Write the check files before proposing or creating. Approval records their
contents. Every item needs a nonempty `checks` array. Without items use
`plan.checks`. Cover each observable behaviour with its own check.

```json
{"name":"order","kind":"test","command":"cargo test export_order",
 "given":"3 chats","when":"exported","then":"order preserved",
 "red":"export_order.*FAILED","files":["tests/export.rs"],"timeout_s":60}
```

- List dependencies in `files`. Run each check in under about two minutes.
  Kinds include `test`, `structure` (file or grep), `benchmark` with
  `bench: {value,runs,warmup,budget}`, and `characterisation`.
- Assert outcomes (DOM, files, responses, exit codes). Mock only external
  boundaries. Never assert mock calls.
- Nothing is locked. Checks run on current files. Update stale checks or
  other test files as needed. Heed `check` and `done` warnings. A check
  running fewer tests than at start fails.
- Never weaken, delete, skip or rename approved checks, harness config or
  baselines to pass. Preserve real coverage when editing shared files.
  Never branch on test inputs, special-case values, override comparisons
  or equality, or add test `exit` calls.
