---
name: atelier-grids
description: Coverage grids, their rules, steps and commands. Read before any work on a grid, such as an @matrix, @audit or @grid request, a task with cells, or an `atelier grid` command.
---

# Atelier grids

A coverage grid lists an area's features (rows) against what each must do
(columns). A cell is proved, a gap or N/A; a proof goes stale when its
covered code or its checks change. `@matrix AREA` and `@audit SLUG` come
with their own steps, `@grid:…` with the cells it names. You may draft a
grid without `@matrix`. Nothing in a grid waits for the user: a draft,
change, checks or N/A applies at once.

## Steps

order → cases → reviewed → proved (or N/A). `grid show SLUG ROW COL` prints
`Step: STEP. Next: COMMAND`; every reply names them, and anything out of
order is refused.

1. **Order.** A grid has no default order. Before anything else, write it
   with `atelier grid order`: every row and column, in working order, each
   with a reason; `after` names only earlier entries. Until then cells show
   "Needs order".
2. **Cases.** Give each cell its cases (one scenario each) with
   `atelier grid cases`. A row's cells show "Needs cases" and cannot be
   proved until every cell of it is reviewed. No one approves cases.
3. **Review.** Run `atelier grid review`: a new agent lists missing
   scenarios as gaps. Answer each with a case (`covers`) or a dismissal
   with a reason, and review again until no gaps (after 3 rounds, answering
   the gaps finishes it). Editing cases restarts review.
4. **Prove.** `atelier grid next SLUG` (first ready cells; `--batch N` only
   for cheap cells) → make the cell's checks pass → commit →
   `atelier grid prove SLUG ROW COL` (runs the cell's checks) → repeat.

## Checks

A column's check templates apply to every row; `{row}` is their only
placeholder. Row-specific scenarios belong in the cell's cases. A cell may
add checks or replace them with `"override": true`; `watch` paths also make
a proof stale. A cell without checks shows "Needs a check"; add column
templates with `atelier grid checks SLUG`.

Every check prints exactly one line
`CASE <grid>/<row>/<col>/<case> PASS|FAIL <measured> <limit>` (`-` when
none); wrap a command in `atelier case ID -- COMMAND`. Zero or several
lines, or another id, make the run invalid; `red` must contain the case id.
Changing checks makes the proved cells they apply to stale until `verify`
or `prove` passes again.

## Tasks

- A cell needs no task. A task may list cells; then tick each with
  `atelier task check N ROW.COL` once it is proved.
- A task with `cells` ends with proof, N/A or a reason for each (`done`
  takes `"cells":[{"grid","row","col","reason"}]`).

## Branches

Grid checks, cases and cell states belong to the project, not to a branch:
every checkout sees the same grid. `prove` runs the checks in your own
checkout, the project's folder or a worktree. A proof is judged in the
checkout that has its commit, and in the project's folder once that is
merged. The latest proof of a cell counts.

## Audits and notes

- Pass cells only in an `@audit` request; reopen a cell that no longer
  meets its requirement with `atelier grid reopen`.
- Leave notes with `atelier grid note`; read those `grid next` prints.

## Commands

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
- `order`: `{rows:[{id,after,reason}],columns:[{id,after,reason}],cells?}`.
  A cell's own prerequisites:
  `"cells":[{"row":…,"col":…,"after":[["ROW","COL"]],"reason":…}]`
- `checks`: `{columns:[{id,checks}]}`
- `cases`: `{cases?:[{id,given,when,then,command,red?,covers?,files?,timeout_s?}],dismiss?:{GAP:reason}}`;
  it replaces the cell's list.
- `prove`: `{summary,commits?,evidence?}`. A cell with no checks takes
  `{summary,checks,tests?,commits?,benchmarks?,evidence?}`.
