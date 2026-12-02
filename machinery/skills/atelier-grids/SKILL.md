---
name: atelier-grids
description: Every coverage grid command. Read before drafting, changing or auditing a grid, or using a grid command the Tasks rules do not show.
---

# Atelier grids

The Tasks rules explain grids and their steps. This is every grid command.

| Do | Run |
|---|---|
| List grids | `atelier grid list [--rows]` |
| Read a grid, or one cell with its step and next command | `atelier grid show SLUG [ROW COL]` |
| Read the next cells to work on | `atelier grid next SLUG [--row ROW \| --col COL] [--batch N]` |
| List grid templates | `atelier grid template list` |
| Save a grid template | `atelier grid template set NAME`, JSON on stdin |
| Draft a grid | `atelier grid draft`, JSON on stdin |
| Add or remove rows and columns | `atelier grid change SLUG`, JSON on stdin |
| Rerun the row search | `atelier grid discover SLUG` |
| Set the working order | `atelier grid order SLUG`, JSON on stdin |
| Set column checks | `atelier grid checks SLUG`, JSON on stdin |
| Set a cell's cases | `atelier grid cases SLUG ROW COL`, JSON on stdin |
| Ask a new agent to find missing test cases for a cell | `atelier grid review SLUG ROW COL` |
| Run a cell's checks and mark it proved when they pass | `atelier grid prove SLUG ROW COL`, JSON on stdin |
| Rerun the checks of proved cells | `atelier grid verify SLUG [ROW COL]` |
| Mark a cell N/A | `atelier grid na SLUG ROW COL --reason TEXT` |
| Pass a cell, only in an `@audit` request | `atelier grid pass SLUG ROW COL [--note TEXT]` |
| Reopen a cell | `atelier grid reopen SLUG ROW COL --reason TEXT` |
| Leave a note | `atelier grid note SLUG [--row ROW] [--col COL] --text TEXT` |
| List the proved cells to audit | `atelier grid audit SLUG [--done]` |
| Run a check and print its one CASE line | `atelier case SLUG/ROW/COL/CASE -- COMMAND` |

## JSON shapes

JSON goes on stdin or in `--input FILE`.

- `template set`: `{columns:[{id,name,proof_rule,checks?}]}`
- `draft`: `{slug,title,area,template?,row_search,columns,rows,cells?}`. A
  column's `checks` are check templates (`{row}` is the row ID); `cells` is
  `[{row,col,checks,override?}]`. Drafting an existing slug redrafts the whole
  grid; use `change` to add or remove a few rows or columns.
- `change`: `{addColumns?:[{id,name,proof_rule?,checks?,after?}],removeColumns?:[id],addRows?:[{id,name,paths?}],removeRows?:[id]}`.
  Kept cells keep their proofs.
- `order`: `{rows:[{id,after,reason}],columns:[{id,after,reason}],cells?:[{row,col,after,reason}]}`
- `checks`: `{columns:[{id,checks}]}`
- `cases`: `{cases?:[{id,given,when,then,command,red?,covers?,files?,timeout_s?}],dismiss?:{GAP:reason}}`;
  it replaces the cell's list.
- `prove`: `{summary,commits?,evidence?}`. A cell with no checks takes
  `{summary,checks,tests?,commits?,benchmarks?,evidence?}`.
