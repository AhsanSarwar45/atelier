---
name: atelier-workflows
description: Read before listing, reading, editing, starting or stopping workflows, or when a workflow run's chat reports its stage.
---

# Atelier workflows

A workflow is a project's set of stages a run's chat works through. Each
stage ends with an outcome, and each outcome leads to the next stage.

## Inside a run

A run's chat reports its stage with these commands. They name the chat from
`ATELIER_CHAT_SESSION_ID`, so they work only inside a run.

| Do | Run |
|---|---|
| Read the workflow, its routes and the current stage | `atelier workflow show` |
| Finish the current stage with one of its outcomes | `atelier workflow done OUTCOME` |
| Wait up to 60 minutes inside the stage (CI, a review bot) | `atelier workflow wait --minutes N --for TEXT` |
| Stop for the user, saying what you need | `atelier workflow block --needs TEXT` |

The run moves on when your reply ends. Use only an outcome `show` lists.

## Managing workflows

These act on the project of the folder the command runs in.

| Do | Run |
|---|---|
| List the project's workflows | `atelier workflow list` |
| Read one workflow | `atelier workflow show ID` |
| Read it as the JSON `save` takes | `atelier workflow show ID --json` |
| Add or replace a workflow | `atelier workflow save` with the JSON on stdin or `--input FILE` |
| Delete a workflow | `atelier workflow delete ID` |
| Start a run | `atelier workflow start ID [--item JSON]` |
| List the project's runs | `atelier workflow runs` |
| Stop a run | `atelier workflow stop RUN` |

- A workflow's Items command prints a JSON list of objects. Each item is
  keyed by its `identifier`, `id`, `key`, `branchName` or `url`, and shows its
  `title`. An optional `group` string (for example a Linear cycle) lists the
  items under collapsible headings in the Run dialog. Print the group to open
  first as the first group.
- To edit a workflow, read it with `show ID --json`, change the JSON and
  `save` it. Saving an existing ID replaces the whole workflow, so keep the
  fields you did not mean to change.
- The app checks a saved workflow: every route must lead to a stage of the
  same workflow. A refused save changes nothing.
- Delete or stop only what the user asked for.
