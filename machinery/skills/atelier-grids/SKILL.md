---
name: atelier-grids
description: Coverage grids, audits and cells.
---

# Grids

Rows are features, columns are requirements. A cell is proved, a gap or N/A.
Nothing waits for the user: a draft, change, check or N/A applies at once.

## Steps

order → cases → reviewed → proved (or N/A). `atelier grid show SLUG ROW COL` names the
`Step:` and the next command. Anything out of order is refused.

1. `atelier grid order`: every row and column in working order, each with a reason.
   `after` names only earlier entries.
2. `atelier grid cases`: one scenario per case. "Needs cases" until every cell of the
   row is reviewed.
3. `atelier grid review`: a new agent lists missing scenarios as gaps. Answer each with
   a case (`covers`) or a dismissal with a reason, and review again until none is left
   (at most 3 rounds). Editing cases restarts review.
4. `atelier grid next SLUG` (`--batch N` only for cheap cells), make the checks pass,
   commit, `atelier grid prove SLUG ROW COL`, repeat.

## Checks

- A column's templates (`atelier grid checks SLUG`) apply to every row; `{row}` is the
  only placeholder. A cell adds its own, or replaces them with `"override": true`.
  Row-specific scenarios are cases.
- Each check prints exactly one line
  `CASE <grid>/<row>/<col>/<case> PASS|FAIL <measured> <limit>` (`-` when none). Wrap a
  command in `atelier case ID -- COMMAND`. `red` must contain the case ID.
- A proof goes stale when its code, checks or `watch` paths change. Rerun with
  `atelier grid verify`.
- Checks, cases and states belong to the project, not to a branch. `prove` runs in
  your checkout.

## Tasks, audits and notes

- A cell needs no task. In a task with `cells`, tick each proved one with
  `atelier task check N ROW.COL`. `done` takes a reason for the rest:
  `"cells":[{"grid","row","col","reason"}]`.
- `atelier grid pass` only in an `@audit` request. `atelier grid reopen` a cell that no
  longer meets its requirement.
- Leave notes with `atelier grid note`; read those `grid next` prints.

## JSON

On stdin or `--input FILE`.

- `template set`: `{columns:[{id,name,proof_rule,checks?}]}`
- `draft`: `{slug,title,area,template?,row_search,columns,rows,cells?}`, `cells` as
  `[{row,col,checks,override?}]`. An existing slug is redrafted whole.
- `change`: `{addColumns?:[{id,name,proof_rule?,checks?,after?}],removeColumns?:[id],addRows?:[{id,name,paths?}],removeRows?:[id]}`.
  Kept cells keep their proofs.
- `order`: `{rows:[{id,after,reason}],columns:[{id,after,reason}],cells?}`, a cell's
  own prerequisites as `"cells":[{"row":…,"col":…,"after":[["ROW","COL"]],"reason":…}]`
- `checks`: `{columns:[{id,checks}]}`
- `cases`: `{cases?:[{id,given,when,then,command,red?,covers?,files?,timeout_s?}],dismiss?:{GAP:reason}}`;
  replaces the cell's list.
- `prove`: `{summary,commits?,evidence?}`; without checks
  `{summary,checks,tests?,commits?,benchmarks?,evidence?}`.
