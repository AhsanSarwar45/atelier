# Checks that run something real

Nothing here reads code. The screen checks drive a real browser at the running
server, because the ways this screen has failed could not be seen by any test
that stops at the code: it looked calm and simply showed the wrong thing.

Everything here exits non-zero when it fails and prints what it measured either
way.

## Screen checks

They need a screen already serving. Those that open a chat use the first
provider installed on this computer; `PROVIDER=<id>` picks another.

## `providers/`

What a script has to know about one provider, in a folder named by its id:

- `adapter/`: the pin and the patches of the ACP adapter bundled for it. A
  provider whose own program speaks ACP has none.
- `home.json`: where it keeps an account, so that a test server gets a folder of
  its own, and the variable that names its program. `providers/homes.py` reads it
  for every script that starts a server.
- `read-once-tests.txt`: its tests that `checks/nothing-is-read-twice.sh` runs.
- `fresh-machine.json`: the fixture that plays its program in
  `fresh-machine.sh`.

The scripts beside that folder name no provider;
`scripts/check-provider-names.py` fails when one does.

## `chat-shows-its-work.mjs`

Holds the rule that a working chat says so: it opens a chat, sends one real
prompt, and samples the screen every second. It fails when any second of a busy
turn has nothing at the foot of the transcript, and when a turn that thought said
nothing about it — neither the thinking itself nor, when the provider withholds the
words, how much of it there has been (docs/agent-workbench.md §8.2.2).

Wants a screen serving the checkout under test and an instance with its own data:

```
NEXT_PUBLIC_BACKEND_URL=http://127.0.0.1:3018 npx next dev -p 3017
BEADS_E2E_URL=http://127.0.0.1:3017 BEADS_E2E_BACKEND=http://127.0.0.1:3018 \
  node scripts/chat-shows-its-work.mjs
```

`SHOT=<path>` saves a screenshot of the first working second; `ASK=` replaces the
prompt. It spends one small turn.

## `shoot-chat-everything.mjs`

Not a check — the one screenshot the chat work is judged on, and both halves of the
claim are in it: a command opened onto what it ran and what it printed, and the
line the compact answer gave. It was two screenshots, and the named one carried
half (bw-1u1.29); it now refuses to save anything unless the command row really
is open onto its output.

```
BEADS_E2E_URL=http://127.0.0.1:3017 BEADS_E2E_BACKEND=http://127.0.0.1:3018 \
  node scripts/shoot-chat-everything.mjs tests/results/chat-shows-everything.png
```

## `fresh-machine.sh`

What a reader actually has to install, proved by running the program on a
computer that has none of it.

Every folder, name ending and fallback in the tool lookup was written from
documentation and read back by nobody: the rest of the checks all run here,
where git and the providers are installed already and on the PATH. So
"the app finds what it needs" was a claim about code that had never been put to
a computer missing any of it (bw-dwxw).

It starts the release binary in containers with nothing installed, with git
only, and with git and a fixture for each provider's program, and asks
`/api/environment` which tools it found. Then it opens a chat with each fixture:
start, stream, approve, stop and resume, on a computer with no Node or Python.

```
bash scripts/fresh-machine.sh
```

Needs docker. `ATELIER_BINARY` checks a binary you already have; `IMAGE`
changes the base, which must carry none of these and a C library no older
than the one the binary needs.

## Adding to these

A new rule gets a fault injected against it before it is trusted — switch the
fix off, watch the check name that panel or that card, switch it back on. A
check that has never been red is not known to work.

## `chat-typing-cost.mjs`

What one keystroke costs on a long conversation, and a check that it stays
cheap. Typing into the composer redraws the chat around the transcript — the
same redraw an arriving word causes, and the same one the busy clock caused once
a second while an agent worked. On two hundred messages that redraw was the
whole conversation: every message's markdown parsed again, every diff coloured
again. A quarter of a second per character, which is what made a chat feel
broken (bw-uiyz.5).

The conversation is fed to the app's own event stream rather than taken from
whatever chats the machine happens to hold, so the number means the same thing
on any machine and the run needs no agent.

```
node scripts/chat-typing-cost.mjs http://127.0.0.1:3008 200
```

It exits red above 40ms a keystroke. Injected against the fault it was written
for: 268ms a keystroke with the rows drawn inline in the chat, 4ms with each row
remembered against its own item.

## `chat-open-cost.mjs`

Where the wait goes when a chat is opened. Prints how long the conversation
took to arrive, how many rows it holds, how many pieces of screen they cost, and
how long the main thread stayed busy after the bytes landed — so a slow open can
be blamed on the wire, on the fold or on the drawing rather than guessed at.

A chat whose record has been read again republishes its whole transcript behind
a `transcript.reset`, and the reset throws away everything before it. Opening
the longest chat on this machine therefore sent three and three quarter
megabytes across the wire for the forty-two events still on the screen. The
sidecar folds the log itself now and sends the conversation it built
(bw-uiyz.4).

```
BEADS_E2E_URL=http://127.0.0.1:3032 node scripts/chat-open-cost.mjs <sessionId>
```

Against the four longest chats on this machine: 3.77MB arriving in 361ms became
0.09MB in 67ms, and 3.65MB and 1.83MB became 0.11MB and 0.14MB.

## The Files tab's cost — `files-*.mjs`, `files-perf-stack.sh`

Six harnesses that together say where the wait goes when a file is opened.
They were written for the audit in
`docs/files-tab-performance-audit-2026-09-19.md`, and every number in it came
from them. Run them against a BUILT instance of the worktree under test, never
against the user's app.

`files-perf-stack.sh` starts that instance: the release binary from this
worktree, on a port named by `BEADS_WEB_PORT`, with its own data directory. It
refuses a port somebody else is on.

```
BEADS_WEB_PORT=3411 scripts/files-perf-stack.sh
curl -X POST http://127.0.0.1:3411/api/projects -H 'content-type: application/json' \
  -d '{"name":"perf","path":"<a checkout>"}'
```

`files-server-cost.mjs` times the two calls opening a file makes — one level of
the tree and the text of a file — cold and warm, with the bytes each carries.
It is what showed the server is not the problem: 2 ms for a directory, 7 ms for
a 1.9 MB file.

```
BEADS_E2E_URL=http://127.0.0.1:3411 node scripts/files-server-cost.mjs <checkout>
```

`files-open-cost.mjs` clicks a file in the tree and stops the clock when its
text is on screen, then steps away and back so what the app kept shows up in
the second number. It also counts what an untouched tab costs in calls, and
what coming back to the tab costs. `CPU_SLOWER=6` slows the main thread to
something like an ordinary laptop.

```
BEADS_E2E_URL=http://127.0.0.1:3411 node scripts/files-open-cost.mjs <projectId> <checkout> README.md package-lock.json
```

`files-click-through.mjs` is the one that found the 5.6-second stall: a click
that lands while a read is in the air is dropped, and the file it asked for
waits for the next five-second poll. `SLOW_READ_MS` slows the answers so the
overlap is certain rather than lucky; the third section needs no slowing at all
and uses the tab's own re-read of the open file as the overlap.

```
BEADS_E2E_URL=http://127.0.0.1:3411 SLOW_READ_MS=600 \
  node scripts/files-click-through.mjs <projectId> package-lock.json tsconfig.json components.json
```

`files-reveal-cost.mjs` opens a deep path straight from the address — the shape
of every "open this file" link in the app — and prints the tree calls it took
and the gaps between them. Five serial journeys for a three-deep path.

```
BEADS_E2E_URL=http://127.0.0.1:3411 SLOW_TREE_MS=200 \
  node scripts/files-reveal-cost.mjs <projectId> <checkout>/server/src/routes/fs.rs
```

`files-typing-cost.mjs` times each keystroke in the editor against files of
several sizes. It is what ruled typing out as a size problem.

```
BEADS_E2E_URL=http://127.0.0.1:3411 node scripts/files-typing-cost.mjs <projectId> <file> <file>
```
