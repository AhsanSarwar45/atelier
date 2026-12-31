---
name: atelier-task-tools
description: Task commands, plans, checks and evidence.
---

# Task details

- Run each command alone. Never pipe or hide the card. JSON goes on stdin per
  `atelier task types TYPE`. Fix every error in the payload before retrying.
- Read `atelier task show N` first. Leave notes on any task with
  `atelier task note N --text TEXT`.
- `atelier task review N`, `atelier task merge N` and `atelier task evidence N` report;
  they approve nothing. Check the assignee before `atelier task take N`.

```
atelier task create|propose <<< '{"type":…,"title":…,"why":…,"plan":{…}}'
atelier task amend N <<< '{"plan":{…},"reason":…}'
atelier task block N --cause TEXT --needs TEXT
atelier task cancel N --reason TEXT
atelier task done N <<< '{"summary":…,"commits":[…],"followups":[…],"result":{…}}'
```

## Types

- `atelier task types` lists them. `general` only if none fits. Read the skills
  named by `create` and `start` first.
- Cover every default item in `plan.requirements`: `{id,text,checks}`, or
  `{id,text,declined}` with a one-line reason.
- Visible work: `ui_feature`, `ui_change`, `ui_bug`; 3D: `render_feature`,
  `render_change`, `render_bug`. Test behaviour; the user judges appearance from
  before, after and reference images. `feature` and `bug` are for nonvisual work;
  if their commits touch visual files, `done` needs
  `screens: [{name,before?,after}]`.
- Change types only on request or for repeated work, with the CLI
  (`--scope install|project`, default project). On built-in types only items change.

```
atelier task types create <<< '{"name":…,"description":…,"code":true,"review":false,"items":[{"id":…,"text":…,"checks":[…]}],"skills":[…]}'
atelier task types edit TYPE <<< '{"items":[…]}'  # or '{"skills":[…]}'
```

## Checks

Write the check files before proposing or creating. Every item needs a nonempty
`checks` array; without items use `plan.checks`.

```json
{"name":"order","kind":"test","command":"cargo test export_order",
 "given":"3 chats","when":"exported","then":"order preserved",
 "red":"export_order.*FAILED","files":["tests/export.rs"],"timeout_s":60}
```

- `kind`: `test`, `structure` (file or grep), `benchmark` with
  `bench: {value,runs,warmup,budget}`, `characterisation`.
- `files` lists dependencies. Each check runs in under about two minutes.
- Assert outcomes: DOM, files, responses, exit codes. Never assert mock calls.
- Nothing is locked. Checks run on current files. Update stale checks or other test
  files as needed, keeping real coverage. A check running fewer tests than at start
  fails. Heed `check` and `done` warnings.
