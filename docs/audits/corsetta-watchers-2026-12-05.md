# Audit: watchers in Corsetta (2026-12-05)

This was a read-only audit of the watcher tables in `workbench.db`
(`watcher_run`, `watcher_note`, `watcher_fact`) for the Corsetta project, and
of Corsetta chat transcripts. Run and note numbers are row ids. Chat IDs are
prefixes.

## Verdict

- **The budget stopped every watcher.** The $20 daily budget was spent on
  2026-12-05 at 12:40Z, and no watcher ran after that.
- **The guards were worth having.** Their notes were mostly correct.
- **The real problems** are cost (the whole ledger goes into every prompt),
  overlap between guards, and delivery. Correct notes reached the
  orchestrator after it had already told the owner something, so they
  turned into a string of corrections in front of the owner.

## Coverage

- **How the cap was hit.** The budget day starts at local midnight, 19:00Z.
  Runs 53–83 added up to $20.47. Nothing ran after run 83.
- **Skips were silent.** A skipped run leaves no row, no log line and no
  pause (`run` in `watchers.rs`).
- **Stops went unchecked.** After the cutoff, 6be56eeb had 11 replies and 7
  worker reports, and cfb65813 had 8 replies and 6 worker reports. No
  watcher ran on any of them.
- **A skip also lost the activity.** `launch()` moves the read cursor before
  `run()` checks the budget, so skipped activity is never read later.
  `finished_check(false)` makes a skipped guard look like a quiet one to the
  worker report gate.
- **Two guards were lost to an auth failure.** Redundancy and drift were
  paused on 12-01 after OAuth failures (`FAILS_MOST` = 3) and never came
  back. The owner later caught a repeat himself: "didnt you record this in
  ledger? we removed the exact solve".
- **Some runs were never counted.** 45 runs from 12-01 to 12-03 have
  `project=''` and `cost=0`, so the budget never counted them.

## Cost

- **Per run.** Guards average $0.55–0.63 a run. Prompts are 145k–220k
  characters, and the full ledger is about 80% of that. In run 63 the ledger
  is 123k of 145k characters, while the new activity is capped at 12k.
- **Most lopsided.** Run 82 read 4k characters of new activity and cost
  $0.60.
- **Prompt caching.** `check` puts the activity first and comments that the
  guards then share a cached prefix. But each guard's own prompt follows the
  activity, so the big shared ledger is never part of a common prefix.
- **Per useful note.** About 36 useful notes for $17.69 of guard spend,
  roughly $0.49 each.
- **Uncounted cost.** The model call that judges whether a chat acted on a
  note is not recorded in `watcher_run`.

## Note quality (50 notes, 12-04 onward)

- **Verification: 28 notes, 24 acted on.** About 23 were correct and useful,
  about 5 correct but pedantic, and none were clearly wrong.
  - #13 (a single-run figure) and #28 ("touching" unproven) were both
    proven right later.
  - #21 caught a worker hiding a failed run. #35 caught another worker's
    uncommitted edits in the build. #46 and #47 caught repeats of tried
    ideas, which is the redundancy guard's job.
- **Performance: 22 notes, 14 acted on.**
  - About half are an ask that repeats a concern from the same run
    (#17/#18, #23/#25, #30/#31, #32/#33).
  - It strays into verification (#48).
- **The "acted on" label is unreliable.** #30 is marked as not acted on,
  though the orchestrator did act on it.
- **No notes were dismissed,** so there are no dismissal reasons to learn
  from.

## Latency and delivery

- **Notes arrive late.** They come 15–40 s after a stop, or 2.5–4.5 min
  later when held back by cooldown. The orchestrator's next stop was often
  4–45 s after a note, so the owner had usually read the claim first.
- **6be56eeb.** Between 12:22 and 12:40, 9 of 11 turns answered guard notes,
  with 5 corrections to the owner.
- **cfb65813.** Notes #8 → #22 → #34 → #43 each corrected the last
  correction. The owner: "you have been yapping about timing for 15 minutes
  now".
- **Guards set each other off.** A reply to one guard re-triggers the
  others. A reply to performance #48 triggered verification #50 on the same
  quote 57 s later.

## Scribe

- 8 runs recorded 28 entries ($0.17 an entry). The entries are faithful.
- There was one near-duplicate (#170 vs #173).
- Questions about unexplained attempts were never sent. They go out only at
  scribe runs while the chat is idle, and the budget then stopped those
  runs.

## Design problems in the code

- Guards remember only their own notes (`memory` filters by watcher id), so
  they repeat each other.
- Each run is given the whole ledger, including stale entries.
- `asked_lines` treats ledger injections and messages from other chats as
  requests to the chat.
- Only worker reports wait for the guards. An orchestrator's message to the
  owner does not.

## Improvements, ranked

1. **Hold an orchestrator's message to the owner until its guards answer,**
   the way worker reports are held.
2. **Shrink the ledger in prompts and put it first.** Use the summary plus
   only the entries the activity cites, before the activity so it can be
   cached. Expected 3–5x cheaper per run.
3. **Remove the daily budget.** Count the judge calls in watcher cost.
4. **Share notes across guards and drop duplicates.** Give each guard the
   other guards' recent notes and the scribe's doubts.
5. **Performance prompt: send a concern or an ask, never both,** and keep to
   cost numbers.
6. **Bring back watchers paused by auth failures** once auth works again, or
   warn about them.
7. **Fix the "acted on" judge,** or make dismissing with a reason easier.
8. **Filter injected ledger and agent messages out of `asked_lines`,** and
   send the scribe's queued questions when a turn ends.

## Limits

- The UI was not checked.
- Provider-side cache billing and the judge calls' cost were not checked.
- The cause of the 12-04 gap after 18:57Z for 097bc5cb is unknown.
- Notes before 12-04 were not checked (the notes table starts then).
