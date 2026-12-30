# Chat status ownership

A chat's status is what is true now, and it is never saved. It has two parts:

1. **Process.** A chat with an agent process has one entry in the live table
   (`live_status.rs`), held by a `Lease` from before the process starts until it
   has ended. Dropping the lease removes the entry, however the agent ended:
   Close, a crash or a server restart. A chat without an entry is **Closed**
   (`dormant` on the wire). One never started, or waiting for its model to be
   picked, is **Ready**.
2. **Activity.** For a chat with a process, `status.rs::reconcile` decides what
   the agent is doing from facts that can be checked at the moment it is asked.
   The table holds the answer in memory.

The database has no state column. What the last turn came to is history, kept
with the chat's notices (`session_notice.since_state`), and no status is read
from it. Listing chats reads the table, so it costs no process check and no
extra query.

## Stop and Close

These mean the same for chats, workers and everything else that runs an agent.

- **Stop** ends the agent's work, including its subagents and background
  commands, and keeps its process. The chat reads **Stopped**, and the next
  message goes to the same process. The driver asks through
  `_atelier/session/stop-all` where the adapter has it, and `session/cancel`
  otherwise. An agent that has not stopped after five seconds is frozen: its
  process is ended, and the chat reads Closed.
- **Close** ends the process and frees its memory. The next message starts a new
  process with the same conversation.

The Workers panel lists workers that have a process and folds the closed ones
under "Show N closed". An orchestrator closes a worker with
`atelier tool worker close ID`.

## The facts

- **The runtime's own objects**: attachment liveness, the outstanding prompt
  request (`RequestLease`), whether the agent says that it is at work (see "Who
  ends a turn"), open permission and question receivers, the activity the
  normalizer read off provider signals (including a signal's own label, such as
  Retrying), and the last terminal outcome.
- **The provider's record on disk** (`liveness.rs`). For Claude, the JSONL
  record says when the agent's reply ended: its last assistant row carries a
  `stop_reason` other than `tool_use`, with no user row after it. The adapter
  holds the prompt request open for as long as it believes tasks are live, so
  the request alone is the adapter's belief, not proof of work. An ending is
  believed once it is at least two seconds old (the row is written slightly
  before the wire finishes delivering) and not older than the latest message.
  An agent that says it is at work is believed for longer, unless all that is
  left is background work. Before it answers, the limit is 11 minutes, because
  the user's `Stop` hooks run between the end of the reply and the answer, and a
  hook may run for ten. After it answers, the limit is ten seconds from the
  answer.
- **The machine**. A backgrounded command's shell holds its output file open for
  as long as it runs, and nothing holds it afterwards. The file is named in the
  command's own tool result ("Output is being written to: PATH").

`resolve` is a pure function of those facts. A connected chat waiting on the
person reads Needs input. A reply still going reads its activity.
A reply that is over, with a task it started still alive, reads
`waiting_for_agents`, drawn as **Running in background**. Otherwise it reads its
outcome.

## Background tasks

`settle_background` runs inside every reconciliation and closes each open
panel task that is shown to have ended:
- by the notice the provider wrote in its record;
- by a command's output file that no process holds any more;
- by a subagent's own record ending its reply, whose last words become the
  answer;
- by the chat's process being gone.

Work that nothing shows has ended stays open. A chat started from a terminal
runs outside the app, so its process not being attached here says nothing
about its tasks. The panel, the chat bar and the sidebar therefore read the
same settled record.

Provider notices of a task's end arrive late or never. In bw-1fw6 a command
finished at 10:08 and its notice was written at 15:03, when its process died.
Two others were never written. The adapter kept the turn open throughout, and
the chat read Running · Terminal for hours. Reloading asked the same wrong
question again. The decision no longer waits on those messages.

## Browser proof

`tests/e2e/fixture-background-task.py` is a deterministic Claude-shaped ACP peer
for the bw-1fw6 shape. It holds the prompt open. It starts a real shell that
holds its output file open until the test creates `finish-bg-N` for turn N. It writes a Claude
record ending the reply, and it never sends a notice that the command ended.
Run `chat-background-settles.spec.ts` through `scripts/workbench-e2e.sh` with
`CHAT_BACKGROUND_TASK_FIXTURE=1` and `ATELIER_ACP_CLAUDE_PATH` set to the
fixture. `CHAT_BACKGROUND_BASELINE=1`, with `ATELIER_BINARY` set to a build from
before bw-1fw6, expects the old behaviour: still working, with the shell
Running, fifteen seconds after the command ended. The fixed app reads
Running in background while the command runs, then Ready with the shell done,
after a reload too. A message sent while the prompt's turn is still open is steered
into that turn, as the real adapter expects, and settles the same way.

Evidence: `tests/results/bw-1fw6-before.png`, `tests/results/bw-1fw6-after.png`
and `tests/results/bw-1fw6-background-working.png`.

## When it runs

`WorkbenchRegistry::reconcile_status` applies the decision on open, snapshots,
commands (including sending and stopping), every event of an attached chat,
and a five-second sweep. The sweep covers the chats the live table has in the
middle of a turn.

Live signals take the same route. The client removes `session.state` from what
the normalizer produced on the update, prompt-completion and reconciler paths.
The normalizer keeps the signal as a runtime fact, and the client asks the
decision straight away. A permission or question being asked sets it deciding
through its own event. Changes go out as ordinary `session.state` events, which
the live table takes in, so the sidebar, the Workers panel and a restored screen
share the result. An unchanged status creates no event and no clock reset.
While a reply is going, tasks are looked at no more than every three seconds.

Prompt membership follows the actual future's lifetime through a `RequestLease`,
including a failed spawn, cancellation, or unwinding. Generation IDs prevent an
old request from representing a newer turn. A missing request causes the
runtime reconciliation to settle stale message/tool activity and orphaned
questions even if its final status callback was missed. Sending chooses prompt
versus steering from these same runtime request facts, never the saved status.

Live reconciliation holds the activity lock through publication, and registry
reconciliation holds attachment identity stable. An older activity reading or
retired driver cannot publish over a newer transition or attachment. Provider
notices remain transcript evidence; an informational notice cannot keep an
activity clock alive once its turn is finished.

Activity belongs to a turn. Finishing a turn clears its running-call list and
settles tools that never returned. A late update of a finished turn, such as the
end of one of its calls, does not open another. An explicit provider idle
notification also ends a turn when its prompt RPC never resolves. Each prompt
has a generation: an old RPC response can report usage, but cannot finish or
fail a newer turn.
A rendered tool call can name the status only while the chat is running a tool;
stopped, failed and closed states have no activity detail or clock.

Session metadata belongs to the session that sent it. The shared normalizer
uses the same subagent ownership lookup as messages and tools before interpreting
status, cycle, phase, failure, title or timestamp metadata. A subagent's idle
notification cannot finish its parent's turn, including when the subagent has
already completed and its last metadata arrives late. Subagent lifecycle updates
still populate the subagent panel; the parent's own terminal signals still settle
its turn. `a-child-finishing-does-not-idle-its-parent.spec.ts` reproduces this
boundary through the ACP fixture for both provider labels, across a status
sweep and reload, then checks the parent's actual completion.

Stop does not wait for the outstanding prompt to acknowledge it before the chat
answers. Close, and a Stop the agent never answers, close the connection and the
process group the driver owns, then drop the lease. An agent whose commands go
on without its process says `_meta.atelier.commandsOutliveAgent` when it starts.
Before its process is ended it gets `session/close` and up to 4 seconds to end
them. The registry rejects closed senders and only removes the exact attachment
it retired. Stopping a chat without a process does nothing.

An unexpected transport exit uses the same turn cleanup. The failure stays in
the transcript as a notice, and the chat reads Closed.

The deterministic ACP peer in `tests/e2e/fixture-chat-lifecycle.py` deliberately
withholds prompt replies and sends a late update of a finished call. The browser
test in `chat-stop-settles.spec.ts` covers Stop, provider-process exit, reload,
another turn, repeated Stop, and a provider crash for every adapter it is given.
It must run only against an isolated app with that peer configured for those
providers. A prompt containing "obey" gets a turn that ends when it is
cancelled. `stop-and-close.spec.ts` uses it to check that Stop keeps the process
and that only a closed worker is folded away. Run both with
`CHAT_LIFECYCLE_FIXTURE=1` and `BEADS_E2E_ACP_ADAPTERS` naming a bundle whose
adapters are copies of the peer.
Evidence: `tests/results/stop-and-close-before/` and `tests/results/stop-and-close/`.

The browser regression also holds an old prompt response until the next turn
starts, proving that its delayed completion cannot clear the new activity.

## Parent completion while subagents work

Claude ACP 0.73.0 deliberately holds its prompt response after the parent's SDK
result while a background subagent is live (upstream issues 864/866). The hold
keeps subagent output and permission requests inside a valid ACP turn. Therefore
an SDK `end_turn` in the native transcript is not necessarily an ACP prompt
completion. The reported Mobile app critical issues chat reached this hold:
its root answer ended and usage arrived, while a subagent kept running.

The bundled adapter now emits `_meta.atelier.turnPhase=waiting_for_agents`
when it defers settlement. The normalizer closes only the parent's message
lanes and publishes the canonical `waiting_for_agents` state. All screens draw
“Running in background” and retain Stop. Child output cannot replace that phase;
fresh root output can. The final ACP response uses the usual turn cleanup and
Idle. Permission and question answers update their pending-request facts; the shared
reconciler then derives the current activity. They contain no separate status
restoration rule that could overwrite the subagent phase or revive a finished turn.

## Who ends a turn

An agent does not only work on prompts. When a background command ends or a
scheduled wakeup fires, it starts a turn of its own, with no request of ours
behind it. The answer to a prompt therefore says that the prompt is done, not
that the agent is.

The agent's own word decides. Claude's CLI says `running` and `idle`, which the
bundled adapter passes on as `_meta.atelier.cycle`. Codex says `active` and
`idle` in its thread status. `Said::at_work` reads both, and the normalizer keeps
the last one it heard (`at_work`). Providers need nothing else for this, and no
adapter has a rule about turns.

It is kept as a level because **each word is said only when it changes**. If
something already waits when a turn ends, such as a background command that ended
during the last sentence, the CLI answers the prompt and goes straight on. It
says neither `idle` nor a new `running` in between (measured with Claude 2.1.358
on 2026-12-30). The chat read Idle for the whole of such a turn while the answer
closed it.

- **The answer** (`prompt_answered`) completes the message and counts its usage.
  If the agent says that it is at work, the turn goes on without its request
  until the agent says that it rests. That is within a tenth of a second when
  nothing waits. An answer that failed or was cancelled ends the turn at once.
- **`running` or `active` with no turn open** starts a turn of the agent's own.
  It is dated, so a record ending written before it is about the turn before.
  Such words inside a prompt of ours, including the followups of a turn that
  waits for its subagents, change nothing.
- **`idle`** ends a turn that has no request.
- **Work with no turn open** (`notice_work`) opens one. After an answer that
  failed or was cancelled, an agent that has not said that it rests begins the
  next turn with its first words or its first call. An agent that says it rests,
  or says nothing of its turns, begins one with a new call or a compaction. That
  turn ends once the agent has been quiet, and it is logged, because no CLI was
  seen to do that. Words alone do not begin it, since they can be the last of the
  turn before.
- **A lost `idle`** is made up for by the record (see "The facts").

A prompt sent during a turn of the agent's own makes the turn the prompt's. A
message steered into a running turn does not (`begin_steer`): it has no answer
that ends a turn, so the turn stays whose it was. If the turn ended while the
message was on its way, the adapter is asked to hand the message back
(`idleBehavior: promptRequired`), and it is sent as a prompt.

An adapter can outlive the agent it started, and Claude's then answers as if the
turn had ended like any other. The last word of a dead agent would stand for
good. The connection therefore ends once the agent's process is missing in three
looks, five seconds apart (`liveness::agent_ended`), as it does with an agent
that speaks ACP itself.

`server/tests/it/working_never_idle.rs` plays the orders that the real CLIs of
Claude and Codex were seen to send, with a scripted agent in the real app.

`claude-background-query.mjs` plays the woken shape for the prompt containing
"wake by itself", and `a-chat-claude-wakes-says-it-is-working.spec.ts` checks it
through the real adapter. `CLAUDE_WAKE_BASELINE=1` with an adapter built from the
previous patch expects the old reading, Idle.

The phase patch is a release build input and participates in the adapter cache
fingerprint. Updating the app without rebuilding its adapter bundle would omit
the provider-side signal; the changed fingerprint forces that rebuild.

`tests/fixtures/claude-background-query.mjs` uses the actual pinned adapter's
`runAcp`, prompt consumer, and cancellation implementation. It replaces only
provider session creation and the SDK Query generator, following upstream's
session test double. It needs no credentials or live model. Compile revision
`ea7076c0bc324603e65d8c124b7573f158749969`, apply `patchTurnPhase` from
`scripts/providers/claude/adapter/turn-phase.mjs` before compilation, and set
`CLAUDE_ACP_TEST_SOURCE` to that checkout and `ATELIER_ACP_CLAUDE_PATH` to the
fixture executable in an isolated app. Run `claude-background-turn.spec.ts`
with `BEADS_E2E_URL`, `WORKBENCH_E2E_RUN`, and `CLAUDE_ACP_TEST_SOURCE` set.
`CLAUDE_PHASE_BASELINE=1` with the unpatched adapter reproduces Answering after
the parent's final answer. The patched test covers subagent work, reload,
permission/question answers, natural Idle, Stop/process exit, and a new turn.

Before/after browser evidence: `tests/results/bw-b0m4-subagent-before.png` and
`tests/results/bw-b0m4-subagent-after.png`. These use the real adapter with a fake
provider stream; they do not claim to be captures of the user's running chat.
